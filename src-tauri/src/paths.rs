//! The folders Lumen reads and writes, in one place. On Windows they are
//! derived from the app's local data folder, the same place Tauri's
//! `app_local_data_dir()` points at; a headless server can derive them from its
//! own configuration. Nothing here depends on Tauri.

use std::ffi::OsString;
use std::path::PathBuf;

/// The folder names the Windows app has always used, kept so the paths do not
/// move when they stop being looked up in each module.
const CACHE_FOLDER: &str = "yt-dlp-cache";
const BACKUP_FOLDER: &str = "backups";
const BIN_FOLDER: &str = "yt-dlp-update";

/// Every folder Lumen keeps a file in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    /// The library, gate state and saved login profiles.
    pub data_dir: PathBuf,
    /// yt-dlp's stream cache.
    pub cache_dir: PathBuf,
    /// Copies of the library.
    pub backup_dir: PathBuf,
    /// The updated yt-dlp binary and the record of its version.
    pub bin_dir: PathBuf,
}

impl AppPaths {
    /// Derives every folder from the app's local data folder.
    pub fn from_data_dir(data_dir: PathBuf) -> Self {
        Self {
            cache_dir: data_dir.join(CACHE_FOLDER),
            backup_dir: data_dir.join(BACKUP_FOLDER),
            bin_dir: data_dir.join(BIN_FOLDER),
            data_dir,
        }
    }

    /// The Windows desktop folders: `%LOCALAPPDATA%\<identifier>`, where Tauri
    /// also puts the app's local data. `None` when there is no local data folder
    /// to derive them from.
    pub fn from_env(identifier: &str) -> Option<Self> {
        Self::from_local(identifier, std::env::var_os("LOCALAPPDATA"))
    }

    fn from_local(identifier: &str, local: Option<OsString>) -> Option<Self> {
        let local = local?;
        Some(Self::from_data_dir(PathBuf::from(local).join(identifier)))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn data_dir() -> PathBuf {
        Path::new("Local").join("dev.lumen.player")
    }

    #[test]
    fn every_folder_is_derived_from_the_data_dir() {
        let paths = AppPaths::from_data_dir(data_dir());

        assert_eq!(paths.data_dir, data_dir());
        assert_eq!(
            paths.cache_dir,
            data_dir().join("yt-dlp-cache"),
            "the yt-dlp cache stays where it has always been"
        );
        assert_eq!(paths.backup_dir, data_dir().join("backups"));
        assert_eq!(paths.bin_dir, data_dir().join("yt-dlp-update"));
    }

    #[test]
    fn the_windows_folders_come_from_local_app_data_and_the_identifier() {
        let paths = AppPaths::from_local("dev.lumen.player", Some("Local".into())).unwrap();

        assert_eq!(paths.data_dir, data_dir());
        assert_eq!(paths.cache_dir, data_dir().join("yt-dlp-cache"));
    }

    #[test]
    fn no_local_app_data_means_no_folders() {
        assert_eq!(AppPaths::from_local("dev.lumen.player", None), None);
    }
}
