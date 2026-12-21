//! Unpacks a release archive. Its checksum has been checked already, but it
//! still writes nothing outside its own folder, no links and no more than a
//! yt-dlp build could need.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use zip::ZipArchive;

use super::UpdateError;

/// About three times what a build unpacks to.
const MAX_UNPACKED: u64 = 128 * 1024 * 1024;
/// A build holds under 200 files.
const MAX_ENTRIES: usize = 4_096;

/// Unpacks `archive` into the folder `into`, which must not hold its files yet.
pub fn unpack(archive: &Path, into: &Path) -> Result<(), UpdateError> {
    unpack_within(archive, into, MAX_UNPACKED)
}

/// [`unpack`], refused once the files together grow past `limit` bytes. What
/// the archive says about their size is not trusted.
fn unpack_within(archive: &Path, into: &Path, limit: u64) -> Result<(), UpdateError> {
    let file = File::open(archive).map_err(|_| UpdateError::Disk)?;
    let mut archive = ZipArchive::new(file).map_err(|_| UpdateError::Unexpected)?;
    if archive.len() > MAX_ENTRIES {
        return Err(UpdateError::Unexpected);
    }
    std::fs::create_dir_all(into).map_err(|_| UpdateError::Disk)?;
    let mut left = limit;
    let mut buffer = vec![0; 64 * 1024];
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|_| UpdateError::Unexpected)?;
        // `enclosed_name` would quietly turn a rooted or drive name into a
        // relative one. A `:` can also name a hidden stream.
        let raw = entry.name_raw();
        let odd = matches!(raw.first(), Some(b'/' | b'\\')) || raw.contains(&b':');
        let name = entry.enclosed_name().ok_or(UpdateError::Unexpected)?;
        if odd || entry.is_symlink() {
            return Err(UpdateError::Unexpected);
        }
        let path = into.join(name);
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(|_| UpdateError::Disk)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| UpdateError::Disk)?;
        }
        let mut file = File::create_new(&path).map_err(|_| UpdateError::Disk)?;
        loop {
            let read = entry
                .read(&mut buffer)
                .map_err(|_| UpdateError::Unexpected)?;
            if read == 0 {
                break;
            }
            left = left
                .checked_sub(read as u64)
                .ok_or(UpdateError::Unexpected)?;
            file.write_all(&buffer[..read])
                .map_err(|_| UpdateError::Disk)?;
        }
    }
    Ok(())
}

/// An archive of `files`, for the tests here and of the updater.
#[cfg(test)]
pub(super) fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    use zip::write::SimpleFileOptions;

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use zip::write::SimpleFileOptions;

    use super::*;

    /// A temporary folder holding `bytes` as an archive, and where to unpack.
    fn setup(bytes: &[u8]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("release.zip");
        std::fs::write(&archive, bytes).unwrap();
        let into = dir.path().join("out").join("version");
        (dir, archive, into)
    }

    #[test]
    fn unpacks_files_and_their_folders() {
        let (_dir, archive, into) = setup(&zip_of(&[
            ("yt-dlp.exe", b"exe"),
            ("_internal/sub/lib.dll", b"lib"),
        ]));

        unpack(&archive, &into).unwrap();

        assert_eq!(std::fs::read(into.join("yt-dlp.exe")).unwrap(), b"exe");
        assert_eq!(
            std::fs::read(into.join("_internal/sub/lib.dll")).unwrap(),
            b"lib"
        );
    }

    #[test]
    fn refuses_a_name_that_leaves_the_folder() {
        for name in [
            "../escaped",
            "_internal/../../escaped",
            "..\\escaped",
            "/escaped",
            "C:/escaped",
            "yt-dlp.exe:stream",
        ] {
            let (dir, archive, into) = setup(&zip_of(&[(name, b"x")]));

            assert_eq!(
                unpack(&archive, &into),
                Err(UpdateError::Unexpected),
                "{name}"
            );
            assert!(!dir.path().join("escaped").exists(), "{name}");
            assert!(!dir.path().join("out/escaped").exists(), "{name}");
        }
    }

    #[test]
    fn refuses_a_link() {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.add_symlink("link", "../escaped", SimpleFileOptions::default())
            .unwrap();
        let (_dir, archive, into) = setup(&zip.finish().unwrap().into_inner());

        assert_eq!(unpack(&archive, &into), Err(UpdateError::Unexpected));
        assert!(!into.join("link").exists());
    }

    #[test]
    fn refuses_files_that_unpack_past_the_limit() {
        let zip = zip_of(&[("a", &[0; 600]), ("b", &[0; 600])]);
        let (_dir, archive, into) = setup(&zip);

        assert_eq!(
            unpack_within(&archive, &into, 1_199),
            Err(UpdateError::Unexpected)
        );
        std::fs::remove_dir_all(&into).unwrap();
        assert_eq!(unpack_within(&archive, &into, 1_200), Ok(()));
    }

    #[test]
    fn refuses_what_is_not_an_archive() {
        let (_dir, archive, into) = setup(b"not a zip");

        assert_eq!(unpack(&archive, &into), Err(UpdateError::Unexpected));
    }
}
