//! Where the server's library lives: the same file the desktop app uses, so a
//! library copied over is the one that is served.

use std::path::Path;

use anyhow::Context;
use lumen_core::library::Library;
use lumen_core::sources::youtube::SystemClock;

/// The library in the data folder. The desktop app, the backup job
/// (`deploy/homelab/lumen-backup.service`) and the setup guide use this name.
const LIBRARY_FILE: &str = "library.db";
/// What the first servers called it.
const EARLIER_FILE: &str = "lumen.db";

/// Opens the library in `data_dir`. One that an earlier server made is taken
/// over, unless there is a `library.db` already.
pub fn open_in(data_dir: &Path) -> anyhow::Result<Library> {
    take_over_earlier(data_dir).context("renaming the earlier lumen.db to library.db")?;
    Library::open(&data_dir.join(LIBRARY_FILE), SystemClock::default())
        .map_err(|err| anyhow::anyhow!("opening the library: {err}"))
}

fn take_over_earlier(data_dir: &Path) -> std::io::Result<()> {
    let (from, to) = (data_dir.join(EARLIER_FILE), data_dir.join(LIBRARY_FILE));
    if to.exists() || !from.exists() {
        return Ok(());
    }
    // SQLite's own files go first: they can hold changes that are not in the
    // library file yet, and should this stop halfway, the next start goes on.
    for suffix in ["-wal", "-shm"] {
        let (from, to) = (
            format!("{EARLIER_FILE}{suffix}"),
            format!("{LIBRARY_FILE}{suffix}"),
        );
        if data_dir.join(&from).exists() {
            std::fs::rename(data_dir.join(from), data_dir.join(to))?;
        }
    }
    std::fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use lumen_core::library::testing::{library_at, song};

    use super::*;

    /// Puts a library with `songs` liked songs at `name`.
    fn library_with(dir: &Path, name: &str, songs: u128) {
        let (library, _) = library_at(&dir.join(name));
        for n in 1..=songs {
            library.like(&song(n)).unwrap();
        }
    }

    #[test]
    fn it_opens_a_library_copied_over_from_the_desktop_app() {
        let dir = tempfile::tempdir().unwrap();
        library_with(dir.path(), "library.db", 2);

        let library = open_in(dir.path()).unwrap();

        assert_eq!(library.liked_count().unwrap(), 2);
        assert!(!dir.path().join("lumen.db").exists());
    }

    #[test]
    fn it_takes_over_the_library_an_earlier_server_made() {
        let dir = tempfile::tempdir().unwrap();
        library_with(dir.path(), "lumen.db", 3);

        let library = open_in(dir.path()).unwrap();

        assert_eq!(library.liked_count().unwrap(), 3);
        assert!(dir.path().join("library.db").exists());
        assert!(!dir.path().join("lumen.db").exists());
    }

    #[test]
    fn changes_not_yet_written_into_the_earlier_library_come_along() {
        let (live, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (library, _) = library_at(&live.path().join("lumen.db"));
        library.like(&song(1)).unwrap();
        // As a server that was killed leaves them: the like is in the -wal only.
        for name in ["lumen.db", "lumen.db-wal"] {
            std::fs::copy(live.path().join(name), dir.path().join(name)).unwrap();
        }

        let library = open_in(dir.path()).unwrap();

        assert_eq!(library.liked_count().unwrap(), 1);
        assert!(!dir.path().join("lumen.db-wal").exists());
    }

    #[test]
    fn it_leaves_the_earlier_library_alone_beside_a_copied_one() {
        let dir = tempfile::tempdir().unwrap();
        library_with(dir.path(), "library.db", 2);
        library_with(dir.path(), "lumen.db", 3);

        let library = open_in(dir.path()).unwrap();

        assert_eq!(library.liked_count().unwrap(), 2);
        assert!(dir.path().join("lumen.db").exists());
    }
}
