//! Who Windows takes Lumen to be. The overlay names the app after the Start
//! menu shortcut that carries the process's AppUserModelID, which an installer
//! makes; without one Windows calls it unknown.

use std::path::{Path, PathBuf};
use std::{fs, io};

use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::core::HSTRING;

/// The app's icon, as built into the exe.
const ICON: &[u8] = include_bytes!("../../icons/icon.png");

/// Gives this process the AppUserModelID `id`. Windows wants it before the
/// first window.
pub fn name_process(id: &str) -> windows::core::Result<()> {
    // SAFETY: the string is nul-terminated and outlives the call.
    unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(id)) }
}

/// Puts the icon in `dir`, for the overlay to read as a file. A copy that is
/// already right is left alone.
pub fn keep_icon(dir: &Path) -> io::Result<PathBuf> {
    let file = dir.join("icon.png");
    if fs::read(&file).is_ok_and(|kept| kept == ICON) {
        return Ok(file);
    }
    fs::create_dir_all(dir)?;
    fs::write(&file, ICON)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_kept_as_a_file_and_mended_if_it_differs() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");

        let file = keep_icon(&cache).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), ICON);

        std::fs::write(&file, b"half").unwrap();
        assert_eq!(keep_icon(&cache).unwrap(), file);
        assert_eq!(std::fs::read(&file).unwrap(), ICON);
    }
}
