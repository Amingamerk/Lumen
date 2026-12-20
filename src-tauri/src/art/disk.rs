//! The pictures kept on disk, under a cap. When the cap is passed, the picture
//! used longest ago goes first.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError, RwLock};

use super::{Size, lock};

pub struct Disk {
    dir: PathBuf,
    cap: u64,
    state: Mutex<State>,
    /// Shared while a picture is put in place, held alone while evicted ones
    /// are deleted, so that a new picture is never deleted for the old one of
    /// its name. Reads do not take it. Taken before `state`, never after.
    files: RwLock<()>,
}

#[derive(Default)]
struct State {
    files: HashMap<String, Entry>,
    total: u64,
    /// Counts every use, so the smallest `used` is the longest unused.
    clock: u64,
}

struct Entry {
    len: u64,
    used: u64,
}

const EXTENSION: &str = "jpg";
const UNFINISHED: &str = "tmp";
/// A picture's color sits next to its thumbnails, outside the cap: it is a few
/// bytes, and goes when the small thumbnail it was taken from goes.
const COLOR: &str = "color";

/// The file a picture is kept in. Keys are hex digests, so a name never holds a
/// separator or a dot.
fn file_name(key: &str, size: Size) -> String {
    format!("{key}-{}.{EXTENSION}", size.name())
}

fn color_name(key: &str) -> String {
    format!("{key}.{COLOR}")
}

/// How often a rename is tried while another write holds the target.
const RENAME_TRIES: u32 = 5;

/// Writes `bytes` to `name` in `dir`, whole or not at all. Each write has an
/// unfinished file of its own, so two of them for one name do not take each
/// other's away.
fn put(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let nth = WRITES.fetch_add(1, Ordering::Relaxed);
    let unfinished = dir.join(format!("{name}.{nth}.{UNFINISHED}"));
    let target = dir.join(name);
    let written = fs::write(&unfinished, bytes).and_then(|()| {
        let mut tried = 1;
        loop {
            match fs::rename(&unfinished, &target) {
                // Windows refuses while another rename replaces the target.
                Err(error)
                    if error.kind() == io::ErrorKind::PermissionDenied && tried < RENAME_TRIES =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(u64::from(tried) * 5));
                    tried += 1;
                }
                outcome => return outcome,
            }
        }
    });
    written.inspect_err(|_| {
        let _ = fs::remove_file(&unfinished);
    })
}

impl Disk {
    /// Opens `dir`, making it if needed, and counts what is already there.
    pub fn open(dir: PathBuf, cap: u64) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let mut found = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            match path.extension().and_then(|e| e.to_str()) {
                // A write that never finished.
                Some(UNFINISHED) => {
                    let _ = fs::remove_file(&path);
                }
                Some(EXTENSION) => {
                    let meta = entry.metadata()?;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    found.push((meta.modified().ok(), name, meta.len()));
                }
                _ => {}
            }
        }
        // The oldest write counts as the longest unused.
        found.sort();
        let mut state = State::default();
        for (_, name, len) in found {
            state.clock += 1;
            state.total += len;
            state.files.insert(
                name,
                Entry {
                    len,
                    used: state.clock,
                },
            );
        }
        let disk = Self {
            dir,
            cap,
            state: Mutex::new(state),
            files: RwLock::new(()),
        };
        disk.evict(None);
        Ok(disk)
    }

    /// Where a picture is kept, whether or not it is there.
    pub fn path(&self, key: &str, size: Size) -> PathBuf {
        self.dir.join(file_name(key, size))
    }

    /// The kept picture, if there is one.
    pub fn read(&self, key: &str, size: Size) -> Option<Vec<u8>> {
        let name = file_name(key, size);
        {
            let mut state = lock(&self.state);
            state.clock += 1;
            let clock = state.clock;
            state.files.get_mut(&name)?.used = clock;
        }
        match fs::read(self.dir.join(&name)) {
            Ok(bytes) => Some(bytes),
            Err(_) => {
                // Gone from under us: forget it, so it is fetched again.
                self.forget(&name);
                None
            }
        }
    }

    /// Keeps a picture, then drops the oldest ones until the cap holds.
    pub fn write(&self, key: &str, size: Size, bytes: &[u8]) -> io::Result<()> {
        let name = file_name(key, size);
        let len = bytes.len() as u64;
        {
            let _placing = self.files.read().unwrap_or_else(PoisonError::into_inner);
            put(&self.dir, &name, bytes)?;
            let mut state = lock(&self.state);
            state.clock += 1;
            let used = state.clock;
            if let Some(old) = state.files.insert(name.clone(), Entry { len, used }) {
                state.total -= old.len;
            }
            state.total += len;
        }
        self.evict(Some(&name));
        Ok(())
    }

    /// The kept color: `Some(None)` when the picture was found to have none,
    /// `None` when no color was kept.
    pub fn read_color(&self, key: &str) -> Option<Option<String>> {
        let text = fs::read_to_string(self.dir.join(color_name(key))).ok()?;
        Some(Some(text).filter(|text| !text.is_empty()))
    }

    /// Keeps a picture's color, or that it has none.
    pub fn write_color(&self, key: &str, color: Option<&str>) -> io::Result<()> {
        put(
            &self.dir,
            &color_name(key),
            color.unwrap_or_default().as_bytes(),
        )
    }

    fn forget(&self, name: &str) {
        let mut state = lock(&self.state);
        if let Some(entry) = state.files.remove(name) {
            state.total -= entry.len;
        }
    }

    /// Drops the longest unused files, never `keep`, until the cap holds.
    fn evict(&self, keep: Option<&str>) {
        self.evict_with(keep, |path| {
            // A file that cannot be removed is forgotten anyway; the next
            // start counts it again.
            let _ = fs::remove_file(path);
        });
    }

    /// [`Self::evict`], deleting with `remove`, which is called without the
    /// lock that reads take.
    fn evict_with(&self, keep: Option<&str>, remove: impl FnMut(&Path)) {
        if lock(&self.state).total <= self.cap {
            return;
        }
        let _alone = self.files.write().unwrap_or_else(PoisonError::into_inner);
        let victims = self.take_victims(keep);
        victims.iter().map(PathBuf::as_path).for_each(remove);
    }

    /// Forgets the files that have to go, and says where they are.
    fn take_victims(&self, keep: Option<&str>) -> Vec<PathBuf> {
        let mut state = lock(&self.state);
        let mut victims = Vec::new();
        while state.total > self.cap {
            let oldest = state
                .files
                .iter()
                .filter(|(name, _)| Some(name.as_str()) != keep)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(name, _)| name.clone());
            let Some(name) = oldest else { break };
            if let Some(entry) = state.files.remove(&name) {
                state.total -= entry.len;
            }
            victims.push(self.dir.join(&name));
            if let Some(key) = name.strip_suffix(&format!("-{}.{EXTENSION}", Size::Small.name())) {
                victims.push(self.dir.join(color_name(key)));
            }
        }
        victims
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_is_not_locked_while_evicted_files_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let mut disk = Disk::open(dir.path().to_path_buf(), 1_024).unwrap();
        disk.write("old", Size::Large, b"old picture").unwrap();
        disk.write("new", Size::Large, b"new picture").unwrap();
        disk.cap = 11;
        let mut deleted = Vec::new();

        disk.evict_with(None, |path| {
            assert!(disk.state.try_lock().is_ok(), "a read would have to wait");
            deleted.push(path.to_path_buf());
        });

        assert_eq!(deleted, [disk.path("old", Size::Large)]);
        assert!(disk.read("old", Size::Large).is_none());
    }

    #[test]
    fn a_picture_written_while_others_are_evicted_stays_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        // Room for four pictures, so writers keep evicting each other's.
        let disk = Disk::open(dir.path().to_path_buf(), 32).unwrap();
        std::thread::scope(|scope| {
            for writer in 0..8 {
                let disk = &disk;
                scope.spawn(move || {
                    for round in 0..50 {
                        let key = format!("key{}", (writer + round) % 6);
                        disk.write(&key, Size::Large, b"8 bytes!").unwrap();
                    }
                });
            }
        });

        let state = lock(&disk.state);
        assert!(state.total <= 32);
        for name in state.files.keys() {
            assert!(disk.dir.join(name).exists(), "{name} is counted but gone");
        }
        assert_eq!(fs::read_dir(&disk.dir).unwrap().count(), state.files.len());
    }

    #[test]
    fn writers_of_one_color_at_once_do_not_trip_over_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let disk = Disk::open(dir.path().to_path_buf(), 1_024).unwrap();
        for round in 0..40 {
            let key = format!("key{round}");
            let start = std::sync::Barrier::new(16);
            std::thread::scope(|scope| {
                let writers: Vec<_> = (0..16)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            disk.write_color(&key, Some("#c81e1e"))
                        })
                    })
                    .collect();
                for writer in writers {
                    writer.join().unwrap().expect("the color is kept");
                }
            });
            assert_eq!(disk.read_color(&key), Some(Some("#c81e1e".to_owned())));
        }
    }
}
