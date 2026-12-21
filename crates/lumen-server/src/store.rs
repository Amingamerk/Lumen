//! Where the server's library lives: the same file the desktop app uses, so a
//! library copied over is the one that is served.

use std::path::Path;

use lumen_core::library::Library;
use lumen_core::sources::youtube::SystemClock;

/// The library in the data folder. The desktop app, the backup job
/// (`deploy/homelab/lumen-backup.service`) and the setup guide use this name.
const LIBRARY_FILE: &str = "library.db";
/// What the first servers called it.
const EARLIER_FILE: &str = "lumen.db";

/// Opens the library in `data_dir`, making one if there is none. Refuses when
/// only an earlier server's `lumen.db` is there: renaming it, with SQLite's own
/// files beside it, is left to the user.
pub fn open_in(data_dir: &Path) -> anyhow::Result<Library> {
    let library = data_dir.join(LIBRARY_FILE);
    if !library.exists() && data_dir.join(EARLIER_FILE).exists() {
        anyhow::bail!(
            "found {EARLIER_FILE} but no {LIBRARY_FILE} in {}: stop the server and rename \
             {EARLIER_FILE} to {LIBRARY_FILE}, together with its -wal and -shm files if present",
            data_dir.display()
        );
    }
    Library::open(&library, SystemClock::default())
        .map_err(|err| anyhow::anyhow!("opening the library: {err}"))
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
    fn it_refuses_to_start_on_an_earlier_library_and_touches_nothing() {
        let (live, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (library, _) = library_at(&live.path().join("lumen.db"));
        library.like(&song(1)).unwrap();
        // As a server that was killed leaves them: the like is in the -wal only.
        let names = ["lumen.db", "lumen.db-wal"];
        for name in names {
            std::fs::copy(live.path().join(name), dir.path().join(name)).unwrap();
        }
        let bytes = || names.map(|name| std::fs::read(dir.path().join(name)).unwrap());
        let before = bytes();

        let message = open_in(dir.path()).err().expect("an error").to_string();

        let folder = dir.path().display().to_string();
        for part in ["lumen.db", "library.db", "-wal", "-shm", "stop", &folder] {
            assert!(message.contains(part), "{part} is missing from: {message}");
        }
        assert_eq!(bytes(), before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), names.len());
    }

    #[test]
    fn it_creates_a_library_where_there_is_none() {
        let dir = tempfile::tempdir().unwrap();

        let library = open_in(dir.path()).unwrap();

        assert_eq!(library.liked_count().unwrap(), 0);
        assert!(dir.path().join("library.db").exists());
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
