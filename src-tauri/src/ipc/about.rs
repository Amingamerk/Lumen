//! Version details and bundled third-party licences for Settings.

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime};

use super::IpcError;
use super::playback::AppResolver;
use crate::resolver::update::{bundled_deno_version, bundled_version, version_in_use};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AboutInfo {
    pub lumen_version: String,
    pub ytdlp_version: String,
    pub ytdlp_source: YtDlpSource,
    pub ytdlp_update_rejected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deno_version: Option<String>,
    pub licenses_available: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum YtDlpSource {
    Bundled,
    Updated,
}

pub(super) fn make_info(
    lumen_version: String,
    update_dir: Option<&Path>,
    resource_dir: Option<&Path>,
    resolver_prefers_updated: bool,
) -> AboutInfo {
    let bundled = bundled_version();
    let current = version_in_use(update_dir, &bundled, resolver_prefers_updated);
    AboutInfo {
        lumen_version,
        ytdlp_version: current.version,
        ytdlp_source: if current.updated {
            YtDlpSource::Updated
        } else {
            YtDlpSource::Bundled
        },
        ytdlp_update_rejected: current.rejected,
        deno_version: nonempty(bundled_deno_version()),
        licenses_available: resource_dir.is_some_and(|dir| dir.join("licenses").is_dir()),
    }
}

fn nonempty(version: String) -> Option<String> {
    (!version.is_empty()).then_some(version)
}

/// The versions and availability of bundled licence notices, without starting
/// either sidecar. Hashing the candidate update runs off the async executor.
#[tauri::command]
pub async fn get_about_info<R: Runtime>(
    app: AppHandle<R>,
    resolver: tauri::State<'_, Arc<AppResolver>>,
) -> Result<AboutInfo, String> {
    let update_dir = app
        .path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join(super::ytdlp_update::FOLDER));
    let resource_dir = app.path().resource_dir().ok();
    let resolver_prefers_updated = resolver.youtube.ytdlp().chosen_is_updated().await;
    let lumen_version = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        make_info(
            lumen_version,
            update_dir.as_deref(),
            resource_dir.as_deref(),
            resolver_prefers_updated,
        )
    })
    .await
    .map_err(|error| error.to_string())
}

/// Opens the bundled third-party notices folder by an absolute Explorer path.
#[tauri::command]
pub fn open_licenses_folder<R: Runtime>(app: AppHandle<R>) -> Result<(), IpcError> {
    let resource_dir = app
        .path()
        .resource_dir()
        .map_err(|error| IpcError::Licenses(error.to_string()))?;
    let folder = resource_dir.join("licenses");
    if !folder.is_dir() {
        return Err(IpcError::Licenses(
            "the bundled third-party licences folder is not available".to_owned(),
        ));
    }
    std::process::Command::new(crate::shell::explorer())
        .arg(folder)
        .spawn()
        .map_err(|error| IpcError::Licenses(error.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::update::{sha256_for_test, write_test_record};

    fn write_record(dir: &Path, installed: Option<(&str, &str)>, rejected: Option<&str>) {
        std::fs::create_dir_all(dir).unwrap();
        write_test_record(dir, installed, rejected);
    }

    /// The program of an updated copy of 2099.1.1 in `data`, holding `bytes`.
    fn updated_program(data: &Path, bytes: &[u8]) -> std::path::PathBuf {
        let folder = data.join("versions").join("2099.1.1");
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("yt-dlp.exe");
        std::fs::write(&program, bytes).unwrap();
        program
    }

    #[test]
    fn about_reports_the_bundled_version_when_no_update_is_installed() {
        let data = tempfile::tempdir().unwrap();

        let info = make_info("1.2.3".to_owned(), Some(data.path()), None, false);

        assert_eq!(info.lumen_version, "1.2.3");
        assert_eq!(info.ytdlp_version, bundled_version());
        assert_eq!(info.ytdlp_source, YtDlpSource::Bundled);
        assert!(!info.ytdlp_update_rejected);
        assert!(!info.licenses_available);
    }

    #[test]
    fn about_reports_a_valid_updated_copy() {
        let data = tempfile::tempdir().unwrap();
        let program = updated_program(data.path(), b"fake updated yt-dlp");
        write_record(
            data.path(),
            Some(("2099.1.1", &sha256_for_test(&program))),
            None,
        );

        let info = make_info("1.2.3".to_owned(), Some(data.path()), None, true);

        assert_eq!(info.ytdlp_version, "2099.1.1");
        assert_eq!(info.ytdlp_source, YtDlpSource::Updated);
        assert!(!info.ytdlp_update_rejected);
    }

    #[test]
    fn about_reports_the_bundled_copy_when_the_updated_file_checksum_differs() {
        let data = tempfile::tempdir().unwrap();
        updated_program(data.path(), b"changed updated yt-dlp");
        write_record(data.path(), Some(("2099.1.1", &"0".repeat(64))), None);

        let info = make_info("1.2.3".to_owned(), Some(data.path()), None, true);

        assert_eq!(info.ytdlp_version, bundled_version());
        assert_eq!(info.ytdlp_source, YtDlpSource::Bundled);
    }

    #[test]
    fn about_explains_a_rejected_update_when_using_the_bundled_copy() {
        let data = tempfile::tempdir().unwrap();
        write_record(data.path(), None, Some("2099.1.1"));

        let info = make_info("1.2.3".to_owned(), Some(data.path()), None, false);

        assert_eq!(info.ytdlp_source, YtDlpSource::Bundled);
        assert!(info.ytdlp_update_rejected);
    }

    #[test]
    fn about_only_offers_licences_when_the_bundled_folder_exists() {
        let resource = tempfile::tempdir().unwrap();
        assert!(!make_info("1".to_owned(), None, Some(resource.path()), false).licenses_available);

        std::fs::create_dir(resource.path().join("licenses")).unwrap();
        assert!(make_info("1".to_owned(), None, Some(resource.path()), false).licenses_available);
    }
}
