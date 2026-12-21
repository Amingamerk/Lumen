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

use std::fmt::Display;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::fmt::writer::MakeWriterExt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{Layer, registry};

use rotate::{Release, RotatingFile};
pub use scrub::scrub;

use crate::paths::AppPaths;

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

    /// Makes the folder if it is missing and shows it in the file explorer.
    pub fn open_folder(&self) -> io::Result<()> {
        show_folder(&self.0.dir, |dir| {
            // Not waited for: the explorer's exit code says nothing about success.
            logs_folder_command(dir).spawn().map(drop)
        })
    }

    /// Called once this is known to be the only instance: from here the files
    /// rotate.
    pub fn rotate_from_now(&self) {
        if let Some(release) = &self.0.release {
            release.clone().release();
        }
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
fn folder(list: bool, paths: Option<&AppPaths>, temp: &Path) -> Option<PathBuf> {
    if list {
        return Some(temp.join("lumen-list-logs"));
    }
    Some(paths?.data_dir.join("logs"))
}

/// Starts the log at the top of `run`, so a failure while starting is written
/// down too. The files are not rotated yet: a second launch would push the live
/// log aside before it finds out it is not the only instance, so [`rotate_from_now`]
/// lets them rotate once the single-instance check is past. Without a folder to
/// write to the app still runs, with no log.
pub fn start(list: bool, paths: Option<&AppPaths>) -> Logs {
    let dir = folder(list, paths, &std::env::temp_dir()).unwrap_or_else(|| PathBuf::from("logs"));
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

/// Writes down that the app could not start; release builds have no console to
/// show it on.
pub fn start_failed(error: &dyn Display) {
    tracing::error!("Lumen failed to start: {error}");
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
mod tests;
