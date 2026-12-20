//! A mark that the last run closed the library well, so the next start need not
//! read the whole file to check it. It names the size and time of the file it
//! was left for, and is taken up by the next open: a run that ends badly leaves
//! none.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The file beside `path` whose name ends in `suffix`.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    PathBuf::from(name)
}

fn stamp(path: &Path) -> Option<String> {
    let file = fs::metadata(path).ok()?;
    let written = file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("{} {}", file.len(), written.as_nanos()))
}

/// Whether the file at `path` is still as a clean close left it, with nothing
/// waiting in its write-ahead log. Takes the mark away. Asked before the file
/// is opened, as reading it can make the log.
pub(super) fn take(path: &Path) -> bool {
    let mark = beside(path, "-clean");
    let Ok(left) = fs::read_to_string(&mark) else {
        return false;
    };
    if fs::remove_file(&mark).is_err() {
        return false;
    }
    let log_empty = match fs::metadata(beside(path, "-wal")) {
        Ok(log) => log.len() == 0,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    };
    log_empty && stamp(path) == Some(left)
}

/// Marks the file at `path` as it stands now.
pub(super) fn leave(path: &Path) -> io::Result<()> {
    let stamp = stamp(path).ok_or(io::ErrorKind::NotFound)?;
    fs::write(beside(path, "-clean"), stamp)
}
