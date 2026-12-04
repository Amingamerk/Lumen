//! A log file of bounded size: when it is full it becomes the next older file,
//! and the oldest file is removed.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Writes `lumen.log`, and keeps the files it has rotated out as `lumen.1.log`
/// (the newest of them) up to `lumen.<keep - 1>.log`. Together they never hold
/// more than `keep * max_bytes`.
pub struct RotatingFile {
    /// While set, a full file is appended to instead of rotated.
    held: Arc<AtomicBool>,
    dir: PathBuf,
    max_bytes: u64,
    keep: usize,
    file: File,
    size: u64,
}

impl RotatingFile {
    /// Opens the newest file, appending to it if it is there already, and makes
    /// the folder if it is missing.
    pub fn open(dir: &Path, max_bytes: u64, keep: usize) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let (file, size) = open_newest(dir)?;
        Ok(Self {
            held: Arc::new(AtomicBool::new(false)),
            dir: dir.to_owned(),
            max_bytes,
            keep: keep.max(1),
            file,
            size,
        })
    }

    /// As `open`, but the files are not rotated until the returned handle
    /// releases them. The app opens the log before it knows it is the only
    /// instance, and a second launch must not push the live log aside.
    pub fn open_held(dir: &Path, max_bytes: u64, keep: usize) -> io::Result<(Self, Release)> {
        let file = Self::open(dir, max_bytes, keep)?;
        file.held.store(true, Ordering::SeqCst);
        let release = Release(Arc::clone(&file.held));
        Ok((file, release))
    }

    fn path(&self, age: usize) -> PathBuf {
        file_path(&self.dir, age)
    }

    /// `lumen.log` becomes `lumen.1.log`, each older one moves up, and the
    /// oldest is removed.
    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        let oldest = self.keep - 1;
        if oldest > 0 {
            remove_if_there(&self.path(oldest))?;
            for age in (0..oldest).rev() {
                let from = self.path(age);
                if from.exists() {
                    std::fs::rename(from, self.path(age + 1))?;
                }
            }
        }
        // With one file only, the new file replaces the old one.
        let (file, size) = fresh(&self.dir)?;
        self.file = file;
        self.size = size;
        Ok(())
    }
}

/// Lets a held file rotate.
#[derive(Clone)]
pub struct Release(Arc<AtomicBool>);

impl Release {
    pub fn release(&self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// `lumen.log` for age 0, then `lumen.1.log`, `lumen.2.log`.
fn file_path(dir: &Path, age: usize) -> PathBuf {
    if age == 0 {
        dir.join("lumen.log")
    } else {
        dir.join(format!("lumen.{age}.log"))
    }
}

fn open_newest(dir: &Path) -> io::Result<(File, u64)> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(file_path(dir, 0))?;
    let size = file.metadata()?.len();
    Ok((file, size))
}

fn fresh(dir: &Path) -> io::Result<(File, u64)> {
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(file_path(dir, 0))?;
    Ok((file, 0))
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

impl Write for RotatingFile {
    /// A write is never split between two files. One longer than a whole file
    /// is cut to it, so the bound holds. If the files cannot be rotated, the
    /// newest one is emptied instead of the log going quiet.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let room = usize::try_from(self.max_bytes).unwrap_or(usize::MAX);
        let data = &buf[..buf.len().min(room)];
        let length = data.len() as u64;
        let full = self.size > 0 && self.size + length > self.max_bytes;
        if full && !self.held.load(Ordering::SeqCst) && self.rotate().is_err() {
            // A file the explorer, a virus scanner or an indexer holds cannot
            // be moved. The newest file starts over instead, so the log goes on.
            let (file, size) = fresh(&self.dir)?;
            self.file = file;
            self.size = size;
        }
        self.file.write_all(data)?;
        self.size += length;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn size(dir: &Path, name: &str) -> u64 {
        std::fs::metadata(dir.join(name)).unwrap().len()
    }

    #[test]
    fn a_full_file_becomes_the_next_older_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RotatingFile::open(dir.path(), 20, 3).unwrap();

        log.write_all(b"first line....\n").unwrap();
        log.write_all(b"second line...\n").unwrap();

        assert_eq!(names(dir.path()), ["lumen.1.log", "lumen.log"]);
        assert_eq!(
            std::fs::read(dir.path().join("lumen.1.log")).unwrap(),
            b"first line....\n"
        );
        assert_eq!(
            std::fs::read(dir.path().join("lumen.log")).unwrap(),
            b"second line...\n"
        );
    }

    #[test]
    fn the_files_stay_within_their_count_and_size() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RotatingFile::open(dir.path(), 100, 3).unwrap();

        for number in 0..200 {
            log.write_all(format!("line {number:04} of the log\n").as_bytes())
                .unwrap();
        }
        log.flush().unwrap();

        assert_eq!(
            names(dir.path()),
            ["lumen.1.log", "lumen.2.log", "lumen.log"]
        );
        for name in names(dir.path()) {
            assert!(size(dir.path(), &name) <= 100, "{name} is too large");
        }
        // The newest lines survive, the oldest were removed.
        let newest = std::fs::read_to_string(dir.path().join("lumen.log")).unwrap();
        assert!(newest.contains("line 0199"));
        let all: String = names(dir.path())
            .iter()
            .map(|name| std::fs::read_to_string(dir.path().join(name)).unwrap())
            .collect();
        assert!(!all.contains("line 0000"));
    }

    #[test]
    fn one_line_longer_than_the_bound_is_cut_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = RotatingFile::open(dir.path(), 50, 2).unwrap();

        log.write_all(&[b'x'; 500]).unwrap();
        log.flush().unwrap();

        assert!(size(dir.path(), "lumen.log") <= 50);
    }

    #[test]
    fn a_new_start_adds_to_the_newest_file() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut log = RotatingFile::open(dir.path(), 100, 2).unwrap();
            log.write_all(b"before\n").unwrap();
        }
        let mut log = RotatingFile::open(dir.path(), 100, 2).unwrap();
        log.write_all(b"after\n").unwrap();
        log.flush().unwrap();

        assert_eq!(names(dir.path()), ["lumen.log"]);
        assert_eq!(
            std::fs::read(dir.path().join("lumen.log")).unwrap(),
            b"before\nafter\n"
        );
    }

    #[test]
    fn logging_goes_on_when_a_file_cannot_be_rotated() {
        let dir = tempfile::tempdir().unwrap();
        // Something that cannot be removed or replaced, as a locked file would be.
        let stuck = dir.path().join("lumen.1.log");
        std::fs::create_dir(&stuck).unwrap();
        std::fs::write(stuck.join("keep"), b"x").unwrap();
        let mut log = RotatingFile::open(dir.path(), 40, 2).unwrap();

        for number in 0..20 {
            log.write_all(
                format!(
                    "line {number:02} of the log
"
                )
                .as_bytes(),
            )
            .unwrap();
        }
        log.flush().unwrap();

        let newest = std::fs::read_to_string(dir.path().join("lumen.log")).unwrap();
        assert!(newest.contains("line 19"), "{newest}");
        assert!(size(dir.path(), "lumen.log") <= 40);
    }

    #[test]
    fn a_held_file_is_not_rotated_until_it_is_released() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("lumen.log"), [b'o'; 30]).unwrap();
        let (mut log, release) = RotatingFile::open_held(dir.path(), 40, 3).unwrap();

        // As a second launch does: it writes, and exits before it is released.
        log.write_all(
            b"second launch ....
",
        )
        .unwrap();
        log.flush().unwrap();

        assert_eq!(names(dir.path()), ["lumen.log"]);
        assert!(size(dir.path(), "lumen.log") > 40);

        release.release();
        log.write_all(
            b"first launch .....
",
        )
        .unwrap();
        log.flush().unwrap();

        assert_eq!(names(dir.path()), ["lumen.1.log", "lumen.log"]);
        assert_eq!(size(dir.path(), "lumen.log"), 19);
    }

    #[test]
    fn the_folder_is_made_when_it_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a").join("logs");

        let mut log = RotatingFile::open(&nested, 100, 2).unwrap();
        log.write_all(b"hello\n").unwrap();
        log.flush().unwrap();

        assert_eq!(size(&nested, "lumen.log"), 6);
    }
}
