//! The log file. Release builds have no console, so what goes wrong is written
//! to `logs/lumen.log` in the app's local data folder, a few small files of
//! which the oldest is removed. Nothing secret is written: events carry none,
//! and [`scrub`] is the last line of defence for text that might.
//!
//! Lines are written by a thread of their own, so a log call never waits for
//! the disk. Nothing logs per frame or per poll.

mod rotate;
mod scrub;

use std::ffi::OsString;
use std::fmt::Display;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, Runtime, State};
use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::fmt::writer::MakeWriterExt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{Layer, registry};

use crate::ipc::IpcError;
use rotate::{Release, RotatingFile};
pub use scrub::scrub;

/// Each file holds up to this much.
const MAX_BYTES: u64 = 512 * 1024;
/// The newest file and the older ones kept beside it, 2 MiB in all.
const FILES: usize = 4;

/// Where the log is, and the thread that writes it until the app exits.
#[derive(Clone)]
pub struct Logs(Arc<Inner>);

struct Inner {
    dir: PathBuf,
    guard: Mutex<Option<WorkerGuard>>,
    release: Option<Release>,
}

impl Logs {
    /// Writes what is still waiting. The event loop ends the process, so the
    /// guard would never be dropped otherwise.
    pub fn flush(&self) {
        let guard = self
            .0
            .guard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        drop(guard);
    }
}

/// The folder the log goes in: `logs` in the app's local data folder, where
/// Tauri puts it as well. A `--list` run uses a folder of its own in the temp
/// folder (not the library's, which that run empties), so it never rotates the
/// real log.
fn folder(identifier: &str, list: bool, local: Option<OsString>, temp: &Path) -> Option<PathBuf> {
    if list {
        return Some(temp.join("lumen-list-logs"));
    }
    Some(PathBuf::from(local?).join(identifier).join("logs"))
}

/// Starts the log at the top of `run`, so a failure while starting is written
/// down too. The files are not rotated yet: a second launch would push the live
/// log aside before it finds out it is not the only instance, so [`rotate_from_now`]
/// lets them rotate once the single-instance check is past. Without a folder to
/// write to the app still runs, with no log.
pub fn start(identifier: &str, list: bool) -> Logs {
    let dir = folder(
        identifier,
        list,
        std::env::var_os("LOCALAPPDATA"),
        &std::env::temp_dir(),
    )
    .unwrap_or_else(|| PathBuf::from("logs"));
    let opened = open_log(&dir).and_then(|(writer, guard, release)| {
        // Development runs also print, as the app did before it had a log.
        let installed = if cfg!(debug_assertions) {
            tracing::subscriber::set_global_default(subscriber(
                writer.and(io::stderr),
                LevelFilter::DEBUG,
            ))
        } else {
            tracing::subscriber::set_global_default(subscriber(writer, LevelFilter::INFO))
        };
        installed.ok()?;
        log_panics();
        Some((guard, release))
    });
    let (guard, release) = opened.unzip();
    Logs(Arc::new(Inner {
        dir,
        guard: Mutex::new(guard),
        release,
    }))
}

/// The file in `dir`, written by a thread of its own, and what lets it rotate.
fn open_log(dir: &Path) -> Option<(NonBlocking, WorkerGuard, Release)> {
    let (file, release) = RotatingFile::open_held(dir, MAX_BYTES, FILES).ok()?;
    let (writer, guard) = tracing_appender::non_blocking(file);
    Some((writer, guard, release))
}

/// Called once this is known to be the only instance: from here the files rotate.
pub fn rotate_from_now<R: Runtime>(app: &AppHandle<R>) {
    if let Some(release) = app
        .try_state::<Logs>()
        .and_then(|logs| logs.0.release.clone())
    {
        release.release();
    }
}

/// Writes down that the app could not start; release builds have no console to
/// show it on.
pub fn start_failed(error: &dyn Display) {
    tracing::error!("Lumen failed to start: {error}");
}

/// Writes what is still waiting, when the app exits.
pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(logs) = app.try_state::<Logs>() {
        logs.flush();
    }
}

/// Lumen's own events from `own` up, the libraries it uses only when they warn.
fn subscriber<M>(writer: M, own: LevelFilter) -> impl Subscriber + Send + Sync
where
    M: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let filter = Targets::new()
        .with_default(LevelFilter::WARN)
        .with_target("lumen_lib", own)
        .with_target("lumen", own);
    registry().with(
        tracing_subscriber::fmt::layer()
            .with_writer(Scrubbed(writer))
            .with_ansi(false)
            .with_filter(filter),
    )
}

/// A panic is the failure that most needs a trace.
fn log_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        previous(info);
    }));
}

/// Passes each line through [`scrub`] on its way to `M`. The formatter writes
/// one event in one piece, so no secret is split between two writes.
struct Scrubbed<M>(M);

struct ScrubbingWriter<W>(W);

impl<'a, M: MakeWriter<'a>> MakeWriter<'a> for Scrubbed<M> {
    type Writer = ScrubbingWriter<M::Writer>;

    fn make_writer(&'a self) -> Self::Writer {
        ScrubbingWriter(self.0.make_writer())
    }
}

impl<W: Write> Write for ScrubbingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        self.0.write_all(scrub(&text).as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Makes the folder if it is missing and shows it in the file explorer. The
/// webview only asks; it never opens a path itself.
#[tauri::command]
pub fn open_logs_folder(logs: State<'_, Logs>) -> Result<(), IpcError> {
    show_folder(&logs.0.dir, |dir| {
        // Not waited for: the explorer's exit code says nothing about success.
        std::process::Command::new("explorer.exe")
            .arg(dir)
            .spawn()
            .map(drop)
    })?;
    Ok(())
}

fn show_folder(dir: &Path, show: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    show(dir)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// Collects what the log would write.
    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);

    impl Lines {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl Write for Lines {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Lines {
        type Writer = Lines;

        fn make_writer(&'a self) -> Lines {
            self.clone()
        }
    }

    fn logged(own: LevelFilter, events: impl FnOnce()) -> String {
        let lines = Lines::default();
        tracing::subscriber::with_default(subscriber(lines.clone(), own), events);
        lines.text()
    }

    #[test]
    fn an_event_is_written_with_its_level_and_message() {
        let text = logged(LevelFilter::INFO, || {
            tracing::warn!("could not keep the volume: the library is not open");
        });

        assert!(text.contains("WARN"), "{text}");
        assert!(
            text.contains("could not keep the volume: the library is not open"),
            "{text}"
        );
    }

    #[test]
    fn no_secret_reaches_the_file() {
        let text = logged(LevelFilter::INFO, || {
            tracing::error!(
                "stream failed: https://rr1.googlevideo.com/videoplayback?expire=9&sig=SECRETSIG"
            );
            tracing::error!("session lost, Cookie: SAPISID=SECRETCOOKIE; SID=other");
            tracing::warn!("login answered {{\"access_token\":\"SECRETTOKEN\"}}");
        });

        for secret in ["SECRETSIG", "SECRETCOOKIE", "SECRETTOKEN", "expire=9"] {
            assert!(!text.contains(secret), "{secret} was written: {text}");
        }
        assert!(text.contains("rr1.googlevideo.com"), "{text}");
    }

    #[test]
    fn debug_events_are_left_out_unless_asked_for() {
        let quiet = logged(LevelFilter::INFO, || tracing::debug!("a request"));
        let loud = logged(LevelFilter::DEBUG, || tracing::debug!("a request"));

        assert!(quiet.is_empty(), "{quiet}");
        assert!(loud.contains("a request"), "{loud}");
    }

    #[test]
    fn libraries_are_heard_only_when_they_warn() {
        let text = logged(LevelFilter::DEBUG, || {
            tracing::info!(target: "hyper_util::client", "connected to a host");
            tracing::warn!(target: "hyper_util::client", "the connection broke");
        });

        assert!(!text.contains("connected to a host"), "{text}");
        assert!(text.contains("the connection broke"), "{text}");
    }

    #[test]
    fn a_start_failure_is_written_to_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let (writer, guard, _release) = open_log(dir.path()).unwrap();

        tracing::subscriber::with_default(subscriber(writer, LevelFilter::INFO), || {
            start_failed(&"the webview could not be created");
        });
        drop(guard);

        let text = std::fs::read_to_string(dir.path().join("lumen.log")).unwrap();
        assert!(text.contains("ERROR"), "{text}");
        assert!(
            text.contains("Lumen failed to start: the webview could not be created"),
            "{text}"
        );
    }

    #[test]
    fn a_launch_that_has_not_been_released_leaves_the_live_log_alone() {
        let dir = tempfile::tempdir().unwrap();
        let live = vec![b'x'; usize::try_from(MAX_BYTES).unwrap()];
        std::fs::write(dir.path().join("lumen.log"), &live).unwrap();
        let (writer, guard, _release) = open_log(dir.path()).unwrap();

        tracing::subscriber::with_default(subscriber(writer, LevelFilter::INFO), || {
            tracing::warn!("a second launch");
        });
        drop(guard);

        assert!(!dir.path().join("lumen.1.log").exists());
        let text = std::fs::read(dir.path().join("lumen.log")).unwrap();
        assert!(text.starts_with(&live));
    }

    #[test]
    fn the_folder_is_made_and_shown() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        let mut shown = None;

        show_folder(&logs, |path| {
            shown = Some(path.to_owned());
            Ok(())
        })
        .unwrap();

        assert_eq!(shown.as_deref(), Some(logs.as_path()));
        assert!(logs.is_dir());
    }

    #[test]
    fn the_log_folder_is_in_the_apps_local_data() {
        let dir = folder(
            "dev.lumen.player",
            false,
            Some("Local".into()),
            Path::new("T"),
        );

        assert_eq!(
            dir,
            Some(Path::new("Local").join("dev.lumen.player").join("logs"))
        );
    }

    #[test]
    fn a_list_run_logs_in_the_temp_folder_not_in_the_apps() {
        let dir = folder(
            "dev.lumen.player",
            true,
            Some("Local".into()),
            Path::new("T"),
        );

        assert_eq!(dir, Some(Path::new("T").join("lumen-list-logs")));
    }
}
