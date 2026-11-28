//! The name and icon Windows shows for Lumen in the media overlay. An exe that
//! was never installed has none, so Lumen gives its process an AppUserModelID
//! and describes that ID for the current user.

use std::path::{Path, PathBuf};
use std::{fs, io};

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::core::HSTRING;

/// The app's icon, as built into the exe.
const ICON: &[u8] = include_bytes!("../../icons/icon.png");

/// A registry key of the current user, and the text values it holds.
#[derive(Debug, PartialEq, Eq)]
pub struct Registration {
    pub key: String,
    pub values: [(&'static str, String); 2],
}

/// What is written for the app `id`.
pub fn registration(id: &str, icon: &Path) -> Registration {
    Registration {
        key: format!(r"Software\Classes\AppUserModelId\{id}"),
        values: [
            ("DisplayName", "Lumen".to_owned()),
            ("IconUri", icon.display().to_string()),
        ],
    }
}

/// Gives this process the AppUserModelID `id`. Windows wants it before the
/// first window.
pub fn name_process(id: &str) -> windows::core::Result<()> {
    // SAFETY: the string is nul-terminated and outlives the call.
    unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(id)) }
}

/// Describes the app `id` to Windows for the current user, and returns its
/// icon's file. Writing the same again changes nothing.
pub fn register(id: &str, dir: &Path) -> anyhow::Result<PathBuf> {
    let icon = keep_icon(dir)?;
    let written = registration(id, &icon);
    let key = HSTRING::from(written.key);
    for (name, value) in written.values {
        let text: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let bytes = u32::try_from(size_of_val(text.as_slice()))?;
        // SAFETY: the names are nul-terminated, and `text` holds `bytes` bytes
        // for as long as the call runs.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &HSTRING::from(name),
                REG_SZ.0,
                Some(text.as_ptr().cast()),
                bytes,
            )
        }
        .ok()?;
    }
    Ok(icon)
}

/// Puts the icon in `dir`, for Windows to read as a file. A copy that is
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
    fn only_the_apps_own_key_gets_a_name_and_an_icon() {
        let written = registration("dev.lumen.player", Path::new(r"C:\cache\icon.png"));

        assert_eq!(
            written,
            Registration {
                key: r"Software\Classes\AppUserModelId\dev.lumen.player".to_owned(),
                values: [
                    ("DisplayName", "Lumen".to_owned()),
                    ("IconUri", r"C:\cache\icon.png".to_owned()),
                ],
            }
        );
    }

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
