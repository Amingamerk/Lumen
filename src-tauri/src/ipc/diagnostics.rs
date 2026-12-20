//! The plain-text report behind "Copy diagnostics" in Settings -> About: the
//! versions, the state of each service and the end of the log. It goes into bug
//! reports, so it names no account and carries no secret.

use std::io;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use tauri::{AppHandle, Manager, Runtime, State};
use windows::System::Profile::AnalyticsInfo;

use super::IpcError;
use super::about::{AboutInfo, YtDlpSource, make_info};
use super::account::AccountHandle;
use super::playback::AppResolver;
use super::soundcloud::SoundCloudHandle;
use super::spotify::SpotifyHandle;
use super::spotify_playback::SpotifyPlaybackHandle;
use crate::logging::{Logs, scrub};
use crate::sources::spotify::{ImportState, ImportStatus};
use crate::sources::youtube::{AccountStatus, GateView};

/// How many lines from the end of the log the report carries.
const LOG_LINES: usize = 200;
/// The newest of the rotating log files.
const NEWEST_LOG: &str = "lumen.log";

/// The folder after `Users` is the Windows user name. Debug output doubles the
/// separators. A name may hold an apostrophe, so one does not end it: a single-quoted
/// path with nothing after the name loses the rest of its line instead.
static USER_FOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?P<users>[\\/]+users[\\/]+)[^\\/\r\n":]+"#)
        .expect("the user folder pattern is valid")
});

static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\w.+\-]+@[\w\-]+(?:\.[\w\-]+)+").expect("the email pattern is valid")
});

/// Shows the log folder. The webview only asks; it never opens a path itself.
#[tauri::command]
pub fn open_logs_folder(logs: State<'_, Logs>) -> Result<(), IpcError> {
    Ok(logs.open_folder()?)
}

/// All the report says about a service.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ServiceState {
    Connected,
    Expired,
    Paused,
    Disconnected,
    Unknown,
}

impl ServiceState {
    fn label(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Expired => "expired",
            Self::Paused => "paused",
            Self::Disconnected => "disconnected",
            Self::Unknown => "unknown",
        }
    }
}

/// A service with an account and a safety gate: YouTube Music and SoundCloud.
fn gated_state(account: AccountStatus, gate: GateView) -> ServiceState {
    match account {
        AccountStatus::Expired => ServiceState::Expired,
        AccountStatus::Disconnected => ServiceState::Disconnected,
        AccountStatus::Connected if gate == GateView::Ready => ServiceState::Connected,
        AccountStatus::Connected => ServiceState::Paused,
    }
}

/// `signed_in`: whether a sign-in is stored. An import can stop without one.
fn import_state(status: &ImportStatus, signed_in: bool) -> ServiceState {
    match status.state {
        ImportState::Expired => ServiceState::Expired,
        ImportState::Paused | ImportState::CoolingDown { .. } => ServiceState::Paused,
        ImportState::Importing => ServiceState::Connected,
        ImportState::Stopped { .. } if signed_in => ServiceState::Connected,
        ImportState::Stopped { .. } => ServiceState::Disconnected,
        ImportState::Idle | ImportState::Done if status.sign_in_kept => ServiceState::Connected,
        ImportState::Idle | ImportState::Done => ServiceState::Disconnected,
    }
}

fn playback_state(connected: bool, paused: bool) -> ServiceState {
    match (connected, paused) {
        (false, _) => ServiceState::Disconnected,
        (true, true) => ServiceState::Paused,
        (true, false) => ServiceState::Connected,
    }
}

/// `DeviceFamilyVersion` packs the four parts of the version into one number.
fn windows_version(packed: &str) -> Option<String> {
    let packed: u64 = packed.parse().ok()?;
    let part = |shift: u32| (packed >> shift) & 0xFFFF;
    let (major, minor, build, revision) = (part(48), part(32), part(16), part(0));
    // Windows 11 still calls itself 10.0; only the build tells them apart.
    let name = if major == 10 && build >= 22_000 {
        "Windows 11"
    } else {
        "Windows"
    };
    Some(format!("{name} ({major}.{minor}.{build}.{revision})"))
}

fn os_version() -> String {
    AnalyticsInfo::VersionInfo()
        .and_then(|info| info.DeviceFamilyVersion())
        .ok()
        .and_then(|packed| windows_version(&packed.to_string()))
        .unwrap_or_else(|| "Windows (version unknown)".to_owned())
}

/// One line without secrets, Windows user names or email addresses.
fn clean(line: &str) -> String {
    let line = scrub(line);
    let line = USER_FOLDER.replace_all(&line, "${users}[user]");
    EMAIL.replace_all(&line, "[email]").into_owned()
}

/// The last [`LOG_LINES`] lines of the newest log file, cleaned.
fn log_tail(dir: &Path) -> Vec<String> {
    match std::fs::read(dir.join(NEWEST_LOG)) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().collect();
            let start = lines.len().saturating_sub(LOG_LINES);
            lines[start..].iter().map(|line| clean(line)).collect()
        }
        // The kind only: the message of an I/O error can name a path.
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            vec![format!("(the log could not be read: {})", error.kind())]
        }
        Err(_) => Vec::new(),
    }
}

fn report(
    about: &AboutInfo,
    os: &str,
    services: &[(&str, ServiceState)],
    log: &[String],
) -> String {
    let source = match about.ytdlp_source {
        YtDlpSource::Bundled => "bundled",
        YtDlpSource::Updated => "updated",
    };
    let mut lines = vec![
        "Lumen diagnostics".to_owned(),
        format!("Lumen: {}", about.lumen_version),
        format!("OS: {os}"),
        format!("yt-dlp: {} ({source})", about.ytdlp_version),
    ];
    if about.ytdlp_update_rejected {
        lines.push("yt-dlp update: rejected, the bundled copy is in use".to_owned());
    }
    lines.push(format!(
        "Deno: {}",
        about.deno_version.as_deref().unwrap_or("unknown")
    ));
    lines.push(String::new());
    lines.push("Services".to_owned());
    lines.extend(
        services
            .iter()
            .map(|(name, state)| format!("{name}: {}", state.label())),
    );
    lines.push(String::new());
    if log.is_empty() {
        lines.push("Log: empty".to_owned());
    } else {
        lines.push(format!("Log (last {} lines)", log.len()));
        lines.extend_from_slice(log);
    }
    lines.join("\n")
}

/// The report as text. Reading the stored sign-in, the updated yt-dlp and the
/// log runs off the async executor.
#[tauri::command]
pub async fn get_diagnostics<R: Runtime>(
    app: AppHandle<R>,
    resolver: State<'_, Arc<AppResolver>>,
    account: State<'_, AccountHandle>,
    soundcloud: State<'_, SoundCloudHandle>,
    spotify: State<'_, SpotifyHandle>,
    playback: State<'_, SpotifyPlaybackHandle>,
    logs: State<'_, Logs>,
) -> Result<String, String> {
    let update_dir = app
        .path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join(super::ytdlp_update::FOLDER));
    let resolver_prefers_updated = resolver.youtube.ytdlp().chosen_is_updated().await;
    let lumen_version = app.package_info().version.to_string();
    let youtube = Arc::clone(account.youtube());
    let soundcloud = soundcloud.shared();
    let import = spotify.shared();
    let playback = playback.shared();
    let logs = logs.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let about = make_info(
            lumen_version,
            update_dir.as_deref(),
            None,
            resolver_prefers_updated,
        );
        let youtube_state = youtube
            .account()
            .status()
            .map_or(ServiceState::Unknown, |account| {
                gated_state(account, youtube.status().gate)
            });
        let soundcloud = soundcloud.status();
        let playback = playback.status();
        let services = [
            ("YouTube Music", youtube_state),
            (
                "SoundCloud",
                gated_state(soundcloud.account, soundcloud.gate),
            ),
            (
                "Spotify import",
                import.map_or(ServiceState::Unknown, |service| {
                    import_state(&service.status(), service.signed_in())
                }),
            ),
            (
                "Spotify playback",
                playback_state(playback.connected, playback.paused.is_some()),
            ),
        ];
        report(&about, &os_version(), &services, &log_tail(logs.dir()))
    })
    .await
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about(rejected: bool) -> AboutInfo {
        AboutInfo {
            lumen_version: "1.2.3".to_owned(),
            ytdlp_version: "2099.1.1".to_owned(),
            ytdlp_source: YtDlpSource::Bundled,
            ytdlp_update_rejected: rejected,
            deno_version: Some("v2.9.8".to_owned()),
            licenses_available: false,
        }
    }

    #[test]
    fn the_report_names_the_versions_and_the_service_states() {
        let services = [
            ("YouTube Music", ServiceState::Connected),
            ("SoundCloud", ServiceState::Expired),
            ("Spotify import", ServiceState::Paused),
            ("Spotify playback", ServiceState::Disconnected),
        ];

        let text = report(&about(false), "Windows 11 (10.0.26100.1)", &services, &[]);

        for line in [
            "Lumen: 1.2.3",
            "OS: Windows 11 (10.0.26100.1)",
            "yt-dlp: 2099.1.1 (bundled)",
            "Deno: v2.9.8",
            "YouTube Music: connected",
            "SoundCloud: expired",
            "Spotify import: paused",
            "Spotify playback: disconnected",
            "Log: empty",
        ] {
            assert!(text.lines().any(|found| found == line), "{line}: {text}");
        }
        assert!(!text.contains("rejected"));
    }

    #[test]
    fn the_report_says_when_an_update_was_rejected() {
        let text = report(&about(true), "Windows", &[], &[]);

        assert!(text.contains("yt-dlp update: rejected"));
    }

    #[test]
    fn the_log_tail_is_the_last_two_hundred_lines() {
        let dir = tempfile::tempdir().unwrap();
        let log: String = (1..=250).map(|n| format!("line {n}\n")).collect();
        std::fs::write(dir.path().join(NEWEST_LOG), log).unwrap();
        std::fs::write(dir.path().join("lumen.1.log"), "older file\n").unwrap();

        let tail = log_tail(dir.path());

        assert_eq!(tail.len(), 200);
        assert_eq!(tail.first().map(String::as_str), Some("line 51"));
        assert_eq!(tail.last().map(String::as_str), Some("line 250"));
    }

    #[test]
    fn the_log_tail_hides_secrets_user_names_and_emails() {
        let dir = tempfile::tempdir().unwrap();
        let log = [
            "sent Cookie: SID=cookie123; SAPISID=cookie456",
            "header was Bearer bearer789",
            "body access_token=token000",
            "get https://example.com/path?sig=signed111 failed",
            r"open C:\Users\Night Owl\AppData\Local\lumen failed",
            r#"path "C:\\Users\\nightowl\\library.db""#,
            "account owl@example.com refused",
        ]
        .join("\n");
        std::fs::write(dir.path().join(NEWEST_LOG), log).unwrap();

        let text = log_tail(dir.path()).join("\n");

        for secret in [
            "cookie123",
            "cookie456",
            "bearer789",
            "token000",
            "signed111",
            "Night Owl",
            "nightowl",
            "owl@example.com",
        ] {
            assert!(!text.contains(secret), "{secret} survived: {text}");
        }
        assert!(text.contains(r"C:\Users\[user]\AppData"));
    }

    #[test]
    fn a_user_name_with_an_apostrophe_is_hidden_whole() {
        assert_eq!(
            clean(r"open C:\Users\O'Brien\AppData failed"),
            r"open C:\Users\[user]\AppData failed"
        );
        assert_eq!(
            clean(r#"path "C:\Users\O'Brien" refused"#),
            r#"path "C:\Users\[user]" refused"#
        );
        assert_eq!(
            clean(r"folder 'C:\Users\O'Brien'."),
            r"folder 'C:\Users\[user]"
        );
    }

    #[test]
    fn a_stopped_import_is_connected_only_with_a_stored_sign_in() {
        let stopped = ImportStatus {
            revision: 1,
            state: ImportState::Stopped {
                message: "why".to_owned(),
            },
            imported: 0,
            read: 0,
            total: None,
            playlists: None,
            sign_in_kept: false,
            update: false,
            updatable: false,
            changes: None,
        };

        assert_eq!(import_state(&stopped, true), ServiceState::Connected);
        assert_eq!(import_state(&stopped, false), ServiceState::Disconnected);
    }

    #[test]
    fn a_missing_log_gives_an_empty_tail() {
        let dir = tempfile::tempdir().unwrap();

        assert!(log_tail(dir.path()).is_empty());
    }

    #[test]
    fn a_paused_gate_shows_only_for_a_connected_account() {
        let paused = GateView::CoolingDown { until_ms: 1 };

        assert_eq!(
            gated_state(AccountStatus::Connected, paused),
            ServiceState::Paused
        );
        assert_eq!(
            gated_state(AccountStatus::Disconnected, paused),
            ServiceState::Disconnected
        );
        assert_eq!(
            gated_state(AccountStatus::Connected, GateView::Ready),
            ServiceState::Connected
        );
    }

    #[test]
    fn the_windows_version_is_unpacked() {
        let packed = (10_u64 << 48) | (26_100 << 16) | 1;

        assert_eq!(
            windows_version(&packed.to_string()).as_deref(),
            Some("Windows 11 (10.0.26100.1)")
        );
        assert_eq!(windows_version("not a number"), None);
    }
}
