//! The log file. Release builds have no console, so what goes wrong is written
//! to `logs/lumen.log` in the app's local data folder, a few small files of
//! which the oldest is removed. Nothing secret is written: events carry none,
//! and [`scrub`] is the last line of defence for text that might.
//!
//! Lines are written by a thread of their own, so a log call never waits for
//! the disk. Nothing logs per frame or per poll. A panic also leaves its
//! message and place in a small `crash-<UTC time>.txt`; only the newest few
//! are kept.

mod rotate;
mod scrub;

use std::ffi::OsString;
use std::fmt::Display;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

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
/// The crash reports of a run: a panic is rare, so five say enough.
const CRASH_FILES: usize = 5;
/// How many names `crash_path` tries after the plain one before it gives up:
/// far more panics than one second holds.
const CRASH_SUFFIXES: u32 = 999;

/// Where the log is, and the thread that writes it until the app exits.
#[derive(Clone)]
pub struct Logs(Arc<Inner>);

struct Inner {
    dir: PathBuf,
    guard: Mutex<Option<WorkerGuard>>,
    release: Option<Release>,
}

impl Logs {
    /// The folder the log files are in.
    pub fn dir(&self) -> &Path {
        &self.0.dir
    }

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
        log_panics(&dir);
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

/// A panic is the failure that most needs a trace: its message and where it
/// rose are logged, and it is kept in a `crash-<UTC time>.txt` beside the log,
/// scrubbed the same way, so it can be read weeks after the fact.
fn log_panics(dir: &Path) {
    let dir = dir.to_owned();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = info.to_string();
        tracing::error!("panic: {text}");
        // Best effort: the crash file is a second opinion, never a reason for
        // a second failure in here.
        let _ = write_crash_file(&dir, &text);
        previous(info);
    }));
}

/// Writes `text` — a panic's message and where it rose — as
/// `crash-<UTC time>.txt` in `dir`, scrubbed like the log, and removes the
/// oldest of the folder's crash reports past [`CRASH_FILES`]. Returns the file
/// written.
fn write_crash_file(dir: &Path, text: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let now = SystemTime::now();
    let path = crash_path(dir, &utc_stamp(now))?;
    let mut file = std::fs::File::create(&path)?;
    file.write_all(scrub(text).as_bytes())?;
    remove_excess_crash_files(dir)?;
    Ok(path)
}

/// The file a crash is written to, without taking one over: `crash-<stamp>.txt`,
/// then `crash-<stamp>-001.txt` and so on. Two panics in one second each keep
/// their file, and the stamp sorts as time order all the same.
fn crash_path(dir: &Path, stamp: &str) -> std::io::Result<PathBuf> {
    crash_path_within(dir, stamp, CRASH_SUFFIXES)
}

/// [`crash_path`] with up to `suffixes` names after the plain one. This runs in
/// the panic hook, where a second panic aborts the app, so the search is
/// bounded and an exhausted one is an error, never a panic.
fn crash_path_within(dir: &Path, stamp: &str, suffixes: u32) -> std::io::Result<PathBuf> {
    let names = std::iter::once(format!("crash-{stamp}.txt"))
        .chain((1..=suffixes).map(|n| format!("crash-{stamp}-{n:03}.txt")));
    for name in names {
        // `create_new` is the guard against a file from the same second.
        let opened = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(&name));
        match opened {
            Ok(_) => return Ok(dir.join(name)),
            // A file the second has already seen: the next name does.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// Drops the oldest of the crash reports past [`CRASH_FILES`]. The stamp in a
/// name sorts as time order, so no parsing is needed to find them. A report
/// past the limit that resists removal is left: it costs none of the rest.
fn remove_excess_crash_files(dir: &Path) -> std::io::Result<()> {
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("crash-"))
        .collect();
    // Without the extension, `crash-<stamp>` sorts before `crash-<stamp>-001`.
    names.sort_by(|a, b| a.trim_end_matches(".txt").cmp(b.trim_end_matches(".txt")));
    let keep = names.len().saturating_sub(CRASH_FILES);
    for name in &names[..keep] {
        // Best effort, as the crash files themselves are.
        let _ = std::fs::remove_file(dir.join(name));
    }
    Ok(())
}

/// The UTC stamp in a crash file's name, `2026-12-04T14-34-05`: it sorts as
/// time order, and an RFC 3339 colon would not survive a Windows file name.
fn utc_stamp(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    // Days as the i64 this era holds, and seconds since midnight.
    let days = i64::try_from(secs.div_euclid(86_400)).unwrap_or(0);
    let secs_of_day = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant), the first day of the year being March 1.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let (hour, min, sec) = (
        secs_of_day / 3_600,
        secs_of_day % 3_600 / 60,
        secs_of_day % 60,
    );
    format!(
        "{:04}-{:02}-{:02}T{:02}-{:02}-{:02}",
        y + i64::from(m <= 2),
        m,
        d,
        hour,
        min,
        sec
    )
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
        logs_folder_command(dir).spawn().map(drop)
    })?;
    Ok(())
}

fn logs_folder_command(dir: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(crate::shell::explorer());
    command.arg(dir);
    command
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
    fn the_logs_folder_opener_uses_explorer_from_system_root() {
        let command = logs_folder_command(Path::new("logs"));
        let program = Path::new(command.get_program());
        let windows = std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);

        assert!(program.is_absolute(), "{program:?}");
        assert_eq!(program, windows.join("explorer.exe"));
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

    /// The only crash file in `dir`, as a path.
    fn only_crash(dir: &Path) -> PathBuf {
        let names: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("crash-"))
            })
            .collect();
        assert_eq!(names.len(), 1, "expected one crash file: {names:?}");
        names.into_iter().next().unwrap()
    }

    #[test]
    fn a_crash_file_has_the_message_and_where_the_panic_rose() {
        let dir = tempfile::tempdir().unwrap();
        let message = "an index was out of bounds";
        let text = format!("panicked at lumen/src/audio/mpv.rs:42:12:\n{message}");

        let path = write_crash_file(dir.path(), &text).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();

        assert!(
            name.starts_with("crash-") && name.ends_with(".txt"),
            "{name}"
        );
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains(message), "{written}");
        assert!(
            written.contains("lumen/src/audio/mpv.rs:42:12"),
            "{written}"
        );
    }

    #[test]
    fn a_burst_in_one_second_drops_its_first_report_not_its_last() {
        let dir = tempfile::tempdir().unwrap();
        let stamp = "2026-12-04T14-34-05";
        std::fs::write(dir.path().join(format!("crash-{stamp}.txt")), b"x").unwrap();
        for n in 1..=CRASH_FILES {
            std::fs::write(dir.path().join(format!("crash-{stamp}-{n:03}.txt")), b"x").unwrap();
        }

        remove_excess_crash_files(dir.path()).unwrap();

        assert!(!dir.path().join(format!("crash-{stamp}.txt")).exists());
        let last = format!("crash-{stamp}-{CRASH_FILES:03}.txt");
        assert!(dir.path().join(last).exists());
    }

    #[test]
    fn a_crash_report_keeps_the_folder_within_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        // Oldest first in the folder's order.
        for second in 0..9u32 {
            std::fs::write(
                dir.path()
                    .join(format!("crash-2000-01-01T00-00-{second:02}.txt")),
                b"x",
            )
            .unwrap();
        }

        write_crash_file(dir.path(), "the recent one").unwrap();

        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("crash-"))
            .collect();
        assert_eq!(names.len(), CRASH_FILES, "{names:?}");
        // The five oldest went; the four newest of the old ones stayed, with
        // the new file the fifth.
        for gone in 0..5 {
            assert!(
                !dir.path()
                    .join(format!("crash-2000-01-01T00-00-{gone:02}.txt"))
                    .exists()
            );
        }
        for kept in 5..9 {
            assert!(
                dir.path()
                    .join(format!("crash-2000-01-01T00-00-{kept:02}.txt"))
                    .exists()
            );
        }
    }

    #[test]
    fn a_second_crash_in_one_second_keeps_its_own_file_and_stays_in_its_second() {
        let dir = tempfile::tempdir().unwrap();
        let stamp = "2026-12-04T14-34-05";
        // The folder already holds a crash from this very second.
        std::fs::write(dir.path().join(format!("crash-{stamp}.txt")), b"first").unwrap();
        std::fs::write(dir.path().join("crash-2026-01-01T00-00-00.txt"), b"").unwrap();
        std::fs::write(dir.path().join("crash-2027-01-01T00-00-00.txt"), b"").unwrap();

        let first = crash_path(dir.path(), stamp).unwrap();
        let second = crash_path(dir.path(), stamp).unwrap();

        assert_eq!(first, dir.path().join(format!("crash-{stamp}-001.txt")));
        assert_eq!(second, dir.path().join(format!("crash-{stamp}-002.txt")));
        let before =
            std::fs::read_to_string(dir.path().join(format!("crash-{stamp}.txt"))).unwrap();
        assert_eq!(before, "first", "the first crash is not taken over");
        // The stamp still sorts as time order: each file joins its second.
        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names[0], "crash-2026-01-01T00-00-00.txt");
        assert_eq!(names[4], "crash-2027-01-01T00-00-00.txt");
        for name in &names[1..4] {
            assert!(name.starts_with(&format!("crash-{stamp}")), "{name}");
        }
    }

    #[test]
    fn crash_path_gives_an_error_when_every_suffix_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let stamp = "2026-12-04T14-34-05";
        std::fs::write(dir.path().join(format!("crash-{stamp}.txt")), b"x").unwrap();
        for n in 1..=CRASH_SUFFIXES {
            std::fs::write(dir.path().join(format!("crash-{stamp}-{n:03}.txt")), b"x").unwrap();
        }

        let error = crash_path(dir.path(), stamp).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        let files = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(files, usize::try_from(CRASH_SUFFIXES).unwrap() + 1);
    }

    #[test]
    fn the_last_suffix_of_the_search_is_still_used() {
        let dir = tempfile::tempdir().unwrap();
        let stamp = "2026-12-04T14-34-05";
        std::fs::write(dir.path().join(format!("crash-{stamp}.txt")), b"x").unwrap();
        std::fs::write(dir.path().join(format!("crash-{stamp}-001.txt")), b"x").unwrap();
        std::fs::write(dir.path().join(format!("crash-{stamp}-002.txt")), b"x").unwrap();

        let path = crash_path_within(dir.path(), stamp, 3).unwrap();

        assert_eq!(path, dir.path().join(format!("crash-{stamp}-003.txt")));
        let error = crash_path_within(dir.path(), stamp, 3).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn a_crash_path_in_a_folder_that_is_missing_is_an_error_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone");

        let result = crash_path(&missing, "2026-12-04T14-34-05");

        assert!(result.is_err());
    }

    #[test]
    fn a_crash_past_the_limit_that_cannot_be_removed_leaves_the_rest_removable() {
        let dir = tempfile::tempdir().unwrap();
        // Oldest first in the folder's order, one of them a directory.
        for second in 0..9u32 {
            let path = dir
                .path()
                .join(format!("crash-2000-01-01T00-00-{second:02}.txt"));
            if second == 0 {
                std::fs::create_dir(&path).unwrap();
            } else {
                std::fs::write(&path, b"x").unwrap();
            }
        }

        write_crash_file(dir.path(), "the recent one").unwrap();

        for gone in 1..5 {
            assert!(
                !dir.path()
                    .join(format!("crash-2000-01-01T00-00-{gone:02}.txt"))
                    .exists()
            );
        }
        for kept in 5..9 {
            assert!(
                dir.path()
                    .join(format!("crash-2000-01-01T00-00-{kept:02}.txt"))
                    .exists()
            );
        }
        // Past the limit and held on to: the directory stays as it was.
        assert!(dir.path().join("crash-2000-01-01T00-00-00.txt").is_dir());
    }

    #[test]
    fn no_secret_is_kept_in_a_crash_file() {
        let dir = tempfile::tempdir().unwrap();

        write_crash_file(
            dir.path(),
            "panicked at lumen/src/lib.rs:1:1:\nCookie: SAPISID=SECRETSIG sig=ABCDE token=tok123",
        )
        .unwrap();

        let written = std::fs::read_to_string(only_crash(dir.path())).unwrap();
        for secret in ["SECRETSIG", "ABCDE", "tok123"] {
            assert!(!written.contains(secret), "{secret} survived: {written}");
        }
        assert!(written.contains("lumen/src/lib.rs:1:1"), "{written}");
    }

    #[test]
    fn the_stamp_is_pinned_to_utc() {
        let stamp = utc_stamp(UNIX_EPOCH + std::time::Duration::from_secs(1_767_225_600));

        assert_eq!(stamp, "2026-01-01T00-00-00");
    }

    #[test]
    fn the_stamp_falls_on_a_leap_day() {
        let stamp = utc_stamp(UNIX_EPOCH + std::time::Duration::from_secs(1_709_164_800));

        assert_eq!(stamp, "2024-02-29T00-00-00");
    }
}
