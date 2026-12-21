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
    let windows =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);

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
    let paths = AppPaths::from_data_dir(PathBuf::from("Local").join("dev.lumen.player"));

    let dir = folder(false, Some(&paths), Path::new("T"));

    assert_eq!(
        dir,
        Some(Path::new("Local").join("dev.lumen.player").join("logs"))
    );
}

#[test]
fn a_list_run_logs_in_the_temp_folder_not_in_the_apps() {
    let paths = AppPaths::from_data_dir(PathBuf::from("Local").join("dev.lumen.player"));

    let dir = folder(true, Some(&paths), Path::new("T"));

    assert_eq!(dir, Some(Path::new("T").join("lumen-list-logs")));
}

#[test]
fn with_no_local_app_data_the_log_goes_to_a_relative_folder() {
    assert_eq!(folder(false, None, Path::new("T")), None);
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
    let before = std::fs::read_to_string(dir.path().join(format!("crash-{stamp}.txt"))).unwrap();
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
