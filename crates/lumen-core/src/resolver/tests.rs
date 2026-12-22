//! The resolver over a fake yt-dlp. Nothing here contacts YouTube.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use tokio::sync::oneshot;
use tokio::task::yield_now;

use super::process::ProcessOutput;
use super::*;
use crate::audio::Media;
use crate::library::testing::reopen;
use crate::secrets::fake::MemoryStore;
use crate::sources::youtube::testing::{
    FakeClock, FakeTransport, TempDir, music_page, signed_in_cookies,
};
use crate::sources::youtube::{Account, Cookie, GateError, GateView};

const NOW_S: u64 = 1_700_000_000;
const VIDEO: &str = "dQw4w9WgXcQ";
const STREAM: &str = "https://rr1---sn-fake.googlevideo.com/videoplayback?expire=1700021600&ip=MARKER-IP&sig=MARKER-SIG";

type Service = YouTube<MemoryStore, FakeTransport, FakeClock>;
type TestResolver = YtDlpResolver<Arc<Fake>, FakeClock, MemoryStore, FakeTransport, FakeClock>;

fn song(video: &str) -> SourceRef {
    SourceRef {
        kind: SourceKind::YouTube,
        id: video.to_owned(),
    }
}

/// Answers every run the same way and records what it was given.
#[derive(Default)]
struct Fake {
    success: bool,
    stdout: String,
    stderr: String,
    missing: Option<ResolveError>,
    /// The arguments and the cookie file of each run.
    runs: Mutex<Vec<(Vec<OsString>, String)>>,
    /// Taken by the next run, which then waits for it.
    hold: Mutex<Option<oneshot::Receiver<()>>>,
    /// Runs in progress now, and the most there were at once.
    alive: AtomicUsize,
    most_alive: AtomicUsize,
    /// What the resolver told about each run.
    reports: Mutex<Vec<(Option<PathBuf>, Health)>>,
}

/// Counts one run for as long as its future lives.
struct Alive<'a>(&'a AtomicUsize);

impl Drop for Alive<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl YtDlp for Arc<Fake> {
    fn deno(&self) -> Result<PathBuf, ResolveError> {
        self.missing.map_or(Ok("deno.exe".into()), Err)
    }

    async fn run(&self, args: Vec<OsString>) -> Result<ProcessOutput, ResolveError> {
        let flag = args.iter().position(|a| a == "--cookies").unwrap();
        let jar = std::fs::read_to_string(&args[flag + 1]).unwrap();
        self.runs.lock().unwrap().push((args, jar));
        let alive = self.alive.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_alive.fetch_max(alive, Ordering::SeqCst);
        let _alive = Alive(&self.alive);
        let hold = self.hold.lock().unwrap().take();
        if let Some(hold) = hold {
            hold.await.unwrap();
        }
        Ok(ProcessOutput {
            success: self.success,
            stdout: self.stdout.clone().into_bytes(),
            stderr: self.stderr.clone().into_bytes(),
            ran: Some("yt-dlp.exe".into()),
        })
    }

    fn report(&self, ran: Option<&Path>, health: Health) {
        self.reports
            .lock()
            .unwrap()
            .push((ran.map(Path::to_owned), health));
    }

    fn shut_down(&self) {}
}

fn answer(url: &str, available_at: Option<f64>) -> String {
    json!({
        "url": url, "available_at": available_at,
        "http_headers": {
            "User-Agent": "FakeAgent/1.0",
            "Accept": "*/*",
            "Cookie": "SAPISID=MARKER-COOKIE",
            "authorization": "MARKER-AUTH",
            "Range": "bytes=0-"
        }
    })
    .to_string()
}

fn printing(stdout: String) -> Fake {
    Fake {
        success: true,
        stdout,
        ..Fake::default()
    }
}

fn failing(stderr: &str) -> Fake {
    Fake {
        stderr: stderr.to_owned(),
        ..Fake::default()
    }
}

struct Fixture {
    _gate: TempDir,
    jars: tempfile::TempDir,
    clock: FakeClock,
    ytdlp: Arc<Fake>,
    youtube: Arc<Service>,
    resolver: Arc<TestResolver>,
}

fn fixture(ytdlp: Fake) -> Fixture {
    build(ytdlp, None, signed_in_cookies())
}

/// A run of the app over the library file at `path`, signed in as `cookies`.
fn app_run(ytdlp: Fake, path: &Path, cookies: Vec<Cookie>) -> Fixture {
    build(ytdlp, Some(Arc::new(reopen(path))), cookies)
}

fn build(ytdlp: Fake, library: Option<Arc<Library>>, cookies: Vec<Cookie>) -> Fixture {
    let gate = TempDir::new();
    let jars = tempfile::tempdir().unwrap();
    let clock = FakeClock::at(NOW_S * 1_000);
    let youtube = Arc::new(Service::new(
        Account::new(MemoryStore::default()),
        FakeTransport::default(),
        clock.clone(),
        gate.path().join("youtube-gate.json"),
        |_| {},
    ));
    sign_in_with(&youtube, cookies);
    let ytdlp = Arc::new(ytdlp);
    let mut resolver = YtDlpResolver::new(
        ytdlp.clone(),
        clock.clone(),
        youtube.clone(),
        jars.path().to_owned(),
        "cache".into(),
    );
    if let Some(library) = library {
        resolver = resolver.keeping_in(library);
    }
    let resolver = Arc::new(resolver);
    Fixture {
        _gate: gate,
        jars,
        clock,
        ytdlp,
        youtube,
        resolver,
    }
}

fn sign_in(youtube: &Service) {
    sign_in_with(youtube, signed_in_cookies());
}

fn sign_in_with(youtube: &Service, cookies: Vec<Cookie>) {
    let session = Session::capture(music_page(), cookies).unwrap();
    let attempt = youtube.account().begin_login();
    youtube.complete_login(attempt, &session, |_| {}).unwrap();
}

impl Fixture {
    async fn resolve(&self) -> Result<Media, ResolveError> {
        let stream = self.resolver.resolve(&song(VIDEO), || true).await;
        stream.map(|stream| stream.media())
    }

    fn runs(&self) -> usize {
        self.ytdlp.runs.lock().unwrap().len()
    }

    fn jars_left(&self) -> usize {
        std::fs::read_dir(self.jars.path()).unwrap().count()
    }
}

async fn settle() {
    for _ in 0..20 {
        yield_now().await;
    }
}

#[tokio::test]
async fn gives_the_stream_without_the_secret_headers() {
    let f = fixture(printing(answer(STREAM, None)));

    let media = f.resolve().await.unwrap();

    assert!(
        media
            == Media::Stream {
                url: STREAM.to_owned(),
                headers: vec![
                    ("Accept".to_owned(), "*/*".to_owned()),
                    ("User-Agent".to_owned(), "FakeAgent/1.0".to_owned()),
                ],
                expires_at: Some(1_700_021_600),
            }
    );
    let runs = f.ytdlp.runs.lock().unwrap();
    let (args, jar) = &runs[0];
    let agent = args.iter().position(|a| a == "--user-agent").unwrap();
    assert_eq!(args[agent + 1], "FakeAgent/1.0");
    assert!(jar.contains("\tSAPISID\tfake-SAPISID"), "{jar}");
    assert_eq!(f.jars_left(), 0);
}

#[test]
fn debug_output_never_shows_the_url_or_a_header() {
    let output = ProcessOutput {
        success: true,
        stdout: answer(STREAM, None).into_bytes(),
        stderr: Vec::new(),
        ran: None,
    };
    let info = stream::read(&output, NOW_S * 1_000).unwrap();

    let shown = format!("{info:?}{:?}{:?}", info.media(), info.to_stored());

    assert!(!shown.contains("MARKER"), "{shown}");
    assert!(!shown.contains("googlevideo"), "{shown}");
    assert_eq!(info.expires_at, Some(1_700_021_600));
}

#[tokio::test]
async fn nothing_is_handed_out_before_available_at() {
    let f = fixture(printing(answer(STREAM, Some(NOW_S as f64 + 5.5))));

    f.resolve().await.unwrap();

    assert_eq!(f.clock.wall_ms(), NOW_S * 1_000 + 5_500);
    assert_eq!(f.clock.slept(), [Duration::from_millis(5_500)]);
}

#[tokio::test]
async fn a_wait_for_available_at_is_told_with_the_time_it_ends() {
    for (available_at, told) in [
        (Some(NOW_S as f64 + 5.5), Some(NOW_S * 1_000 + 5_500)),
        (None, None),
    ] {
        let f = fixture(printing(answer(STREAM, available_at)));
        let (tell, heard) = oneshot::channel();

        f.resolver
            .resolve_telling(&song(VIDEO), || true, tell)
            .await
            .unwrap();

        assert_eq!(heard.await.ok(), told);
    }
}

#[tokio::test]
async fn a_stream_prepared_ahead_waits_only_when_it_is_asked_for() {
    let f = fixture(printing(answer(STREAM, Some(NOW_S as f64 + 5.5))));

    let prepared = f.resolver.prepare(&song(VIDEO), || true).await.unwrap();

    assert_eq!(prepared.available_at_ms, Some(NOW_S * 1_000 + 5_500));
    assert!(f.clock.slept().is_empty());
    f.resolve().await.unwrap();
    assert_eq!(f.clock.slept(), [Duration::from_millis(5_500)]);
    assert_eq!(f.runs(), 1);
}

#[tokio::test]
async fn a_fraction_of_a_second_in_available_at_is_kept() {
    let f = fixture(printing(answer(STREAM, Some(NOW_S as f64 + 5.25))));
    let (tell, heard) = oneshot::channel();

    f.resolver
        .resolve_telling(&song(VIDEO), || true, tell)
        .await
        .unwrap();

    assert_eq!(f.clock.slept(), [Duration::from_millis(5_250)]);
    assert_eq!(heard.await.ok(), Some(NOW_S * 1_000 + 5_250));
}

#[tokio::test]
async fn a_wait_never_ends_before_available_at() {
    // Less than a millisecond past a whole one.
    let f = fixture(printing(answer(STREAM, Some(NOW_S as f64 + 5.000_4))));

    f.resolve().await.unwrap();

    assert_eq!(f.clock.slept(), [Duration::from_millis(5_001)]);
}

#[tokio::test]
async fn a_clock_change_neither_lengthens_nor_shortens_the_wait() {
    for set in [NOW_S - 30, NOW_S + 3] {
        let f = fixture(printing(answer(STREAM, Some(NOW_S as f64 + 5.5))));
        f.resolver.prepare(&song(VIDEO), || true).await.unwrap();
        f.clock.set_wall(set * 1_000);
        let (tell, heard) = oneshot::channel();

        f.resolver
            .resolve_telling(&song(VIDEO), || true, tell)
            .await
            .unwrap();

        assert_eq!(f.clock.slept(), [Duration::from_millis(5_500)], "{set}");
        // Told on the clock as it now reads, for a countdown that is right.
        assert_eq!(heard.await.ok(), Some(set * 1_000 + 5_500), "{set}");
    }
}

#[tokio::test]
async fn a_kept_stream_still_waits_up_to_the_whole_second_after_a_restart() {
    let (_dir, path) = library_path();
    let stdout = answer(STREAM, Some(NOW_S as f64 + 5.25));
    let first = app_run(printing(stdout), &path, signed_in_cookies());
    first.resolver.prepare(&song(VIDEO), || true).await.unwrap();
    let second = app_run(Fake::default(), &path, signed_in_cookies());

    second.resolve().await.unwrap();

    assert_eq!(second.runs(), 0);
    assert_eq!(second.clock.slept(), [Duration::from_secs(6)]);
}

#[tokio::test]
async fn a_kept_stream_recovers_once_a_clock_that_was_far_behind_is_put_right() {
    let (_dir, path) = library_path();
    let stdout = answer(STREAM, Some(NOW_S as f64 + 5.0));
    let first = app_run(printing(stdout), &path, signed_in_cookies());
    first.resolver.prepare(&song(VIDEO), || true).await.unwrap();
    let second = app_run(Fake::default(), &path, signed_in_cookies());

    second.clock.set_wall((NOW_S - 3_600) * 1_000);
    assert!(second.resolve().await == Err(ResolveError::AvailableTooLate));
    second.clock.set_wall((NOW_S + 10) * 1_000);
    second.resolve().await.unwrap();

    assert_eq!(second.runs(), 0);
    assert!(second.clock.slept().is_empty());
}

#[tokio::test]
async fn a_wait_over_a_minute_is_an_error() {
    let f = fixture(printing(answer(STREAM, Some(NOW_S as f64 + 60.5))));

    assert!(f.resolve().await == Err(ResolveError::AvailableTooLate));
    assert!(f.clock.slept().is_empty());
}

#[tokio::test]
async fn only_https_googlevideo_is_loaded() {
    for url in [
        "https://example.org/videoplayback",
        "http://rr1.googlevideo.com/videoplayback",
        "https://googlevideo.com.example.org/videoplayback",
        "https://user@rr1.googlevideo.com/videoplayback",
        "https://rr1.googlevideo.com:8443/videoplayback",
        "file:///c:/x",
    ] {
        let f = fixture(printing(answer(url, None)));

        assert!(
            f.resolve().await == Err(ResolveError::UnexpectedHost),
            "{url}"
        );
    }
}

#[tokio::test]
async fn a_fresh_url_is_used_again_without_a_run() {
    let f = fixture(printing(answer(STREAM, None)));
    f.resolve().await.unwrap();

    // Exactly ten minutes left.
    f.clock.advance(Duration::from_secs(21_000));
    f.resolve().await.unwrap();
    assert_eq!(f.runs(), 1);

    f.clock.advance(Duration::from_secs(1));
    f.resolve().await.unwrap();
    assert_eq!(f.runs(), 2);
}

#[tokio::test]
async fn an_account_change_or_a_forget_drops_the_cache() {
    let f = fixture(printing(answer(STREAM, None)));
    f.resolve().await.unwrap();

    sign_in(&f.youtube);
    f.resolve().await.unwrap();
    f.resolver.forget(&song(VIDEO));
    f.resolve().await.unwrap();
    f.resolver.forget_all();
    f.resolve().await.unwrap();

    assert_eq!(f.runs(), 4);
}

#[tokio::test]
async fn a_cached_url_is_not_given_without_a_session() {
    let f = fixture(printing(answer(STREAM, None)));
    f.resolve().await.unwrap();

    f.youtube.disconnect(|_| {}).unwrap();

    assert!(f.resolve().await == Err(ServiceError::Disconnected.into()));
    assert_eq!(f.runs(), 1);
}

#[tokio::test]
async fn a_missing_sidecar_runs_nothing_and_counts_nothing() {
    for missing in [ResolveError::MissingYtDlp, ResolveError::MissingDeno] {
        let f = fixture(Fake {
            missing: Some(missing),
            ..Fake::default()
        });

        for _ in 0..4 {
            assert!(f.resolve().await == Err(missing));
        }
        assert_eq!(f.runs(), 0);
        assert_eq!(f.youtube.status().gate, GateView::Ready);
        assert_eq!(f.jars_left(), 0);
    }
}

#[tokio::test]
async fn a_bad_video_id_runs_nothing() {
    let f = fixture(Fake::default());

    let outcome = f.resolver.resolve(&song("--exec=calc"), || true).await;

    assert!(outcome == Err(ResolveError::BadVideo));
    assert_eq!(f.runs(), 0);
}

#[tokio::test]
async fn three_quick_choices_run_twice_at_most_and_only_the_last_is_wanted() {
    let f = fixture(printing(answer(STREAM, None)));
    let (release, hold) = oneshot::channel();
    *f.ytdlp.hold.lock().unwrap() = Some(hold);
    let newest = Arc::new(Mutex::new(0));
    let mut choices = Vec::new();
    for (number, video) in ["aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc"]
        .into_iter()
        .enumerate()
    {
        *newest.lock().unwrap() = number;
        let (resolver, newest) = (f.resolver.clone(), newest.clone());
        choices.push(tokio::spawn(async move {
            let wanted = move || *newest.lock().unwrap() == number;
            resolver.resolve(&song(video), wanted).await
        }));
        settle().await;
    }
    assert_eq!(f.runs(), 1);

    release.send(()).unwrap();

    let mut outcomes = Vec::new();
    for choice in choices {
        outcomes.push(choice.await.unwrap());
    }
    assert!(outcomes[1] == Err(ServiceError::Gate(GateError::Superseded).into()));
    assert!(outcomes[2].is_ok());
    let runs = f.ytdlp.runs.lock().unwrap();
    assert_eq!(runs.len(), 2);
    let last = runs[1].0.last().unwrap().to_str().unwrap();
    assert!(last.ends_with("ccccccccccc"));
}

/// A run is a yt-dlp and Deno process tree, which ends when its future does.
/// A pre-resolve that is given up must be gone before the next run starts.
#[tokio::test]
async fn never_more_than_one_run_is_alive() {
    let f = fixture(printing(answer(STREAM, None)));
    let (_never_released, hold) = oneshot::channel();
    *f.ytdlp.hold.lock().unwrap() = Some(hold);
    let ask = |video: &'static str| {
        let resolver = f.resolver.clone();
        tokio::spawn(async move { resolver.resolve(&song(video), || true).await })
    };
    let given_up = ask("aaaaaaaaaaa");
    settle().await;
    let waiting = [ask("bbbbbbbbbbb"), ask("ccccccccccc")];
    settle().await;
    assert_eq!(f.runs(), 1);

    given_up.abort();

    for run in waiting {
        assert!(run.await.unwrap().is_ok());
    }
    assert_eq!(f.runs(), 3);
    assert_eq!(f.ytdlp.most_alive.load(Ordering::SeqCst), 1);
}

/// Printed by yt-dlp on successful runs too. It must not count as a 403.
const PO_TOKEN_WARNING: &str = "WARNING: [youtube] x: web_music client https formats require a GVS PO Token which was not provided. They will be skipped as they may yield HTTP Error 403.";

#[tokio::test]
async fn failures_become_fixed_categories_that_quote_nothing() {
    use ResolveError::*;
    let cases = [
        ("ERROR: x: HTTP Error 429: Too Many Requests", RateLimited),
        ("ERROR: x: Sign in to confirm you're not a bot.", BotCheck),
        (
            "ERROR: [youtube] x: Unable to download API page: HTTP Error 401: Unauthorized",
            AuthRejected,
        ),
        (
            "ERROR: [youtube] x: Unable to download API page: HTTP Error 403: Forbidden",
            AuthRejected,
        ),
        (
            "ERROR: [youtube] x: Sign in to view this video",
            AuthRejected,
        ),
        (
            "ERROR: unable to download video data: HTTP Error 403: Forbidden",
            Failed,
        ),
        (
            "ERROR: [youtube] x: HTTP Error 403: Forbidden (https://rr1.googlevideo.com/videoplayback?ip=MARKER-IP)",
            Failed,
        ),
        ("ERROR: x: HTTP Error 403: Forbidden", Failed),
        ("ERROR: x: HTTP Error 401: Unauthorized", Failed),
        ("ERROR: x: Requested format is not available.", NoFormat),
        ("ERROR: x: Video unavailable", Unavailable),
        (
            "ERROR: x: Private video. Sign in if you have access",
            Unavailable,
        ),
        (
            "ERROR: x: Sign in to confirm your age. This video may be inappropriate for some users.",
            Unavailable,
        ),
        (
            "ERROR: MARKER https://rr1.googlevideo.com/?ip=MARKER-IP",
            Failed,
        ),
        // The network is down or the route to it is: nothing reached YouTube,
        // so the song told nothing.
        (
            "ERROR: [youtube] x: Unable to download webpage: <urlopen error [Errno -2] Name or service not known>",
            Offline,
        ),
        (
            "ERROR: [youtube] x: Failed to establish a new connection: [Errno 8] nodename nor servname provided, or not known",
            Offline,
        ),
        (
            "ERROR: [youtube] x: Unable to download API page: getaddrinfo failed",
            Offline,
        ),
        (
            "ERROR: [youtube] x: Unable to download webpage: <urlopen error [WinError 11001] No such host is known>",
            Offline,
        ),
        (
            "ERROR: [youtube] x: New connection failed: [Errno -3] Temporary failure in name resolution",
            Offline,
        ),
        (
            "ERROR: [youtube] x: Failed to establish a new connection: [Errno 111] Connection refused",
            Offline,
        ),
        (
            "ERROR: [youtube] x: Failed to parse header 'Date': [WinError 10054] An existing connection was forcibly closed by the remote host",
            Offline,
        ),
        (
            "ERROR: [youtube] x: Failed to download mhtml: Read timed out. (read timeout=20)",
            Offline,
        ),
        (
            "ERROR: [youtube] x: Failed to establish a new connection: [Errno 101] Network is unreachable",
            Offline,
        ),
        (
            "ERROR: [youtube] x: New connection failed: [Errno 113] No route to host",
            Offline,
        ),
        // Warning signs end a run even though yt-dlp carried on.
        (
            "WARNING: The provided YouTube account cookies are no longer valid.",
            AuthRejected,
        ),
        (
            "WARNING: HTTP Error 429: Too Many Requests. Retrying",
            RateLimited,
        ),
        (
            "WARNING: Our systems have detected unusual traffic",
            BotCheck,
        ),
    ];
    for (line, expected) in cases {
        let f = fixture(Fake {
            success: line.starts_with("WARNING"),
            stdout: answer(STREAM, None),
            stderr: format!("{PO_TOKEN_WARNING}\n{line}\n"),
            ..Fake::default()
        });

        let error = f.resolve().await.err().unwrap();

        assert_eq!(error, expected, "{line}");
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("MARKER"), "{shown}");
        assert_eq!(f.jars_left(), 0);
    }
}

#[tokio::test]
async fn output_without_a_direct_url_is_refused() {
    for stdout in ["", "MARKER not json", r#"{"format_id": "251"}"#] {
        let f = fixture(printing(stdout.into()));

        assert!(
            f.resolve().await == Err(ResolveError::UnexpectedOutput),
            "{stdout}"
        );
    }
}

#[tokio::test]
async fn unavailable_songs_never_pause_but_three_failures_do() {
    let unavailable = fixture(failing("ERROR: x: Video unavailable"));
    let broken = fixture(failing("ERROR: something new"));

    for _ in 0..3 {
        let _ = unavailable.resolve().await;
        let _ = broken.resolve().await;
    }

    assert_eq!(unavailable.youtube.status().gate, GateView::Ready);
    assert_ne!(broken.youtube.status().gate, GateView::Ready);
}

#[tokio::test]
async fn a_network_failure_is_neutral_and_keeps_its_song() {
    let offline = fixture(failing(
        "ERROR: [youtube] x: Unable to download webpage: <urlopen error [Errno -2] Name or service not known>",
    ));

    for _ in 0..4 {
        let error = offline.resolve().await.err().unwrap();
        assert_eq!(error, ResolveError::Offline);
        assert!(!error.is_about_the_song());
        assert!(error.worth_retrying());
    }

    assert_eq!(offline.youtube.status().gate, GateView::Ready);
}

#[tokio::test]
async fn a_network_error_mixed_into_a_song_error_is_the_song_error() {
    let mixed = fixture(failing(
        "ERROR: [youtube] x: timed out\nERROR: [youtube] x: Video unavailable",
    ));

    let error = mixed.resolve().await.err().unwrap();

    assert_eq!(error, ResolveError::Unavailable);
}

#[tokio::test]
async fn each_serious_answer_gets_the_gates_reaction() {
    let limited = fixture(failing("ERROR: x: HTTP Error 429: Too Many Requests"));
    let rejected = fixture(failing(
        "ERROR: [youtube] x: Unable to download API page: HTTP Error 401: Unauthorized",
    ));

    let _ = limited.resolve().await;
    let _ = rejected.resolve().await;

    let gate = limited.youtube.status().gate;
    assert!(matches!(gate, GateView::CoolingDown { .. }));
    assert!(rejected.resolve().await == Err(ServiceError::Expired.into()));
    assert_eq!(rejected.runs(), 1);
}

/// What yt-dlp says when YouTube limits the account.
const ACCOUNT_LIMITED: &str = "ERROR: [youtube] x: Video unavailable. This content isn't available, try again later. Your account has been rate-limited by YouTube for up to an hour. It is recommended to use `-t sleep` to add a delay between video requests to avoid exceeding the rate limit.";

fn cooling_for(secs: u64) -> GateView {
    GateView::CoolingDown {
        until_ms: (NOW_S + secs) * 1_000,
    }
}

#[tokio::test]
async fn youtubes_account_limit_cools_the_gate_down_for_an_hour() {
    let warning = ACCOUNT_LIMITED.replacen("ERROR", "WARNING", 1);
    let both = format!("ERROR: x: HTTP Error 429: Too Many Requests\n{ACCOUNT_LIMITED}");
    let shouted = ACCOUNT_LIMITED.to_uppercase();
    for (success, stderr) in [
        (false, ACCOUNT_LIMITED.to_owned()),
        // A warning on a run that otherwise worked counts too.
        (true, warning),
        (false, both),
        (false, shouted),
    ] {
        let f = fixture(Fake {
            success,
            stdout: answer(STREAM, None),
            stderr: stderr.clone(),
            ..Fake::default()
        });

        let error = f.resolve().await.err().unwrap();

        assert!(!error.is_about_the_song(), "{stderr}");
        assert!(!error.worth_retrying(), "{stderr}");
        assert_eq!(f.youtube.status().gate, cooling_for(3_600), "{stderr}");
        assert!(f.resolve().await.is_err());
        assert_eq!(f.runs(), 1, "{stderr}");
    }
}

#[tokio::test]
async fn the_hour_holds_after_a_restart() {
    let f = fixture(failing(ACCOUNT_LIMITED));
    let _ = f.resolve().await;

    let restarted = Service::new(
        Account::new(MemoryStore::default()),
        FakeTransport::default(),
        f.clock.clone(),
        f._gate.path().join("youtube-gate.json"),
        |_| {},
    );

    assert_eq!(restarted.status().gate, cooling_for(3_600));
}

#[tokio::test]
async fn a_plain_429_keeps_the_usual_backoff() {
    for stderr in [
        "ERROR: x: HTTP Error 429: Too Many Requests",
        "ERROR: x: Too Many Requests",
    ] {
        let f = fixture(failing(stderr));

        let error = f.resolve().await.err().unwrap();

        assert_eq!(error, ResolveError::RateLimited, "{stderr}");
        assert_eq!(f.youtube.status().gate, cooling_for(60), "{stderr}");
    }
}

#[test]
fn a_new_resolver_and_a_shutdown_sweep_leftover_jars() {
    let f = fixture(Fake::default());
    let leftover = f.jars.path().join("jar-leftover.txt");
    std::fs::write(&leftover, "x").unwrap();
    f.resolver.shut_down();
    assert!(!leftover.exists());

    std::fs::write(&leftover, "x").unwrap();
    YtDlpResolver::new(
        f.ytdlp.clone(),
        f.clock.clone(),
        f.youtube.clone(),
        f.jars.path().to_owned(),
        "cache".into(),
    );
    assert!(!leftover.exists());
}

#[test]
fn only_answers_that_could_change_are_worth_asking_again() {
    use ResolveError::*;
    for error in [TimedOut, Failed, NoFormat, UnexpectedOutput, Spawn, Offline] {
        assert!(error.worth_retrying(), "{error}");
    }
    for error in [
        AuthRejected,
        RateLimited,
        AccountLimited,
        BotCheck,
        Unavailable,
        MissingYtDlp,
        MissingDeno,
        AvailableTooLate,
        AccountChanged,
        BadVideo,
        Closed,
        Service(ServiceError::Gate(GateError::Paused)),
        Service(ServiceError::Expired),
    ] {
        assert!(!error.worth_retrying(), "{error}");
    }
}

/// Another person's login: no cookie value is the same.
fn other_login() -> Vec<Cookie> {
    let mut cookies = signed_in_cookies();
    for cookie in &mut cookies {
        cookie.value.push_str("-other");
    }
    cookies
}

/// A new run of the app finds the song at the same place.
fn library_path() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    (dir, path)
}

fn kept_headers(path: &Path) -> Vec<String> {
    let conn = rusqlite::Connection::open(path).unwrap();
    let mut rows = conn
        .prepare("SELECT url || headers || login FROM streams")
        .unwrap();
    rows.query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[tokio::test]
async fn a_stream_is_used_again_after_a_restart_without_a_run() {
    let (_dir, path) = library_path();
    let first = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    let before = first.resolve().await.unwrap();
    assert_eq!(first.runs(), 1);
    drop(first);

    let second = app_run(Fake::default(), &path, signed_in_cookies());
    let after = second.resolve().await.unwrap();

    assert_eq!(second.runs(), 0);
    assert!(after == before);
}

#[tokio::test]
async fn a_kept_stream_is_used_only_with_ten_minutes_left() {
    let (_dir, path) = library_path();
    let first = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    first.resolve().await.unwrap();
    drop(first);

    let enough = app_run(Fake::default(), &path, signed_in_cookies());
    enough.clock.advance(Duration::from_secs(21_000));
    enough.resolve().await.unwrap();
    assert_eq!(enough.runs(), 0);

    let short = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    short.clock.advance(Duration::from_secs(21_001));
    short.resolve().await.unwrap();
    assert_eq!(short.runs(), 1);
}

#[tokio::test]
async fn another_login_does_not_get_a_kept_stream() {
    let (_dir, path) = library_path();
    let first = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    first.resolve().await.unwrap();
    drop(first);

    let other = app_run(printing(answer(STREAM, None)), &path, other_login());
    other.resolve().await.unwrap();

    assert_eq!(other.runs(), 1);
}

#[tokio::test]
async fn disconnecting_and_signing_in_again_does_not_get_a_kept_stream() {
    let (_dir, path) = library_path();
    let f = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    f.resolve().await.unwrap();

    f.youtube.disconnect(|_| {}).unwrap();
    sign_in(&f.youtube);
    f.resolve().await.unwrap();

    assert_eq!(f.runs(), 2);
}

#[tokio::test]
async fn forgetting_everything_clears_what_is_kept() {
    let (_dir, path) = library_path();
    let first = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    first.resolve().await.unwrap();
    first.resolver.forget_all();
    drop(first);

    let second = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    second.resolve().await.unwrap();

    assert_eq!(second.runs(), 1);
}

#[tokio::test]
async fn forgetting_a_song_clears_it_from_what_is_kept() {
    let (_dir, path) = library_path();
    let first = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    first.resolve().await.unwrap();
    first.resolver.forget(&song(VIDEO));
    drop(first);

    let second = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    second.resolve().await.unwrap();

    assert_eq!(second.runs(), 1);
}

#[tokio::test]
async fn nothing_secret_is_kept_beside_the_stream() {
    let (_dir, path) = library_path();
    let f = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    f.resolve().await.unwrap();

    let rows = kept_headers(&path);

    assert_eq!(rows.len(), 1);
    for secret in [
        "MARKER-COOKIE",
        "MARKER-AUTH",
        "fake-SAPISID",
        "fake-LOGIN_INFO",
    ] {
        assert!(!rows[0].contains(secret), "{secret} in {}", rows[0]);
    }
    assert!(rows[0].contains("FakeAgent/1.0"));
}

#[tokio::test]
async fn a_failing_library_never_stops_playback() {
    let (_dir, path) = library_path();
    let f = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    let sabotage = rusqlite::Connection::open(&path).unwrap();
    sabotage.execute_batch("DROP TABLE streams").unwrap();

    assert!(f.resolve().await.is_ok());
    assert!(f.resolve().await.is_ok());
    f.resolver.forget(&song(VIDEO));
    f.resolver.forget_all();
}

#[tokio::test]
async fn a_spotify_song_is_never_resolved() {
    let f = fixture(printing(answer(STREAM, None)));
    let spotify = SourceRef {
        kind: SourceKind::Spotify,
        id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
    };

    let outcome = f.resolver.resolve(&spotify, || true).await;

    assert!(outcome == Err(ResolveError::Unsupported));
    assert_eq!(f.runs(), 0);
}

#[tokio::test]
async fn a_kept_url_on_another_host_is_not_loaded() {
    let (_dir, path) = library_path();
    let f = app_run(printing(answer(STREAM, None)), &path, signed_in_cookies());
    let login = Session::capture(music_page(), signed_in_cookies())
        .unwrap()
        .login_id();
    reopen(&path)
        .keep_stream(
            &login,
            &song(VIDEO),
            &crate::library::StoredStream {
                url: "https://example.org/videoplayback".to_owned(),
                headers: Vec::new(),
                available_at: None,
                expires_at: NOW_S + 21_600,
            },
        )
        .unwrap();

    let media = f.resolve().await.unwrap();

    assert_eq!(f.runs(), 1);
    assert!(matches!(media, Media::Stream { url, .. } if url == STREAM));
}

/// What the resolver reported about a run whose output was `ytdlp`'s.
async fn reported(ytdlp: Fake) -> Vec<Health> {
    let f = fixture(ytdlp);
    let _ = f.resolve().await;
    let reports = f.ytdlp.reports.lock().unwrap();
    reports.iter().map(|(_, health)| *health).collect()
}

#[tokio::test]
async fn a_run_that_gave_a_stream_is_reported_as_working() {
    assert_eq!(
        reported(printing(answer(STREAM, None))).await,
        [Health::Worked]
    );
}

#[tokio::test]
async fn a_report_names_the_program_that_ran() {
    let f = fixture(printing(answer(STREAM, None)));
    f.resolve().await.unwrap();

    let reports = f.ytdlp.reports.lock().unwrap();
    assert_eq!(reports[0].0.as_deref(), Some(Path::new("yt-dlp.exe")));
}

#[tokio::test]
async fn failures_with_positive_evidence_against_yt_dlp_are_reported_as_broken() {
    for ytdlp in [
        failing(""),
        failing(
            "Traceback (most recent call last):
  boom",
        ),
        failing(
            "WARNING: HTTP Error 403: Forbidden. Retrying
Traceback (most recent call last):",
        ),
        failing("ERROR: [youtube] x: Unable to extract yt initial data; please report this issue"),
        failing("ERROR: Unsupported URL: https://music.youtube.com/x"),
        failing("ERROR: [youtube] x: Signature extraction failed: boom"),
        failing("ERROR: [jsc:deno] Solving JS challenges using deno failed"),
        failing("ERROR: [youtube] x: n challenge solving failed"),
        failing(
            "WARNING: [youtube] n challenge solving failed: boom
ERROR: x: Requested format is not available.",
        ),
        printing("not json".into()),
    ] {
        assert_eq!(reported(ytdlp).await, [Health::Broke]);
    }
}

#[tokio::test]
async fn failures_without_positive_evidence_are_not_reported() {
    for line in [
        "ERROR: something new",
        "ERROR: x: Requested format is not available.",
        "ERROR: [youtube] x: The uploader has not made this video available in your country",
        "ERROR: [youtube] x: This video is available to Music Premium members only",
        "ERROR: [youtube] x: This content isn't available, try again later.",
        "ERROR: [youtube] x: This video requires payment to watch",
        "ERROR: [youtube] x: This live event will begin in 2 hours",
        "ERROR: [youtube] x: Join this channel to get access to members-only content",
        "ERROR: [youtube] x: This video is DRM protected",
        "ERROR: x: HTTP Error 403: Forbidden",
        "ERROR: [youtube] x: Unable to download webpage: <urlopen error [Errno 11001] getaddrinfo failed>",
        "ERROR: [youtube] x: Unable to download API page: The read operation timed out",
        "ERROR: [youtube] x: Unable to download API page: HTTP Error 401: Unauthorized",
        "ERROR: [youtube] x: Sign in to view this video",
        "ERROR: x: Sign in to confirm you're not a bot.",
        "ERROR: x: HTTP Error 429: Too Many Requests",
        "ERROR: x: Video unavailable",
    ] {
        assert_eq!(reported(failing(line)).await, [], "{line}");
    }
}

#[tokio::test]
async fn a_stream_from_the_cache_runs_nothing_and_reports_nothing() {
    let f = fixture(printing(answer(STREAM, None)));
    f.resolve().await.unwrap();
    f.resolve().await.unwrap();

    assert_eq!(f.runs(), 1);
    assert_eq!(f.ytdlp.reports.lock().unwrap().len(), 1);
}

#[test]
fn a_yt_dlp_that_cannot_start_points_at_the_antivirus() {
    for error in [ResolveError::MissingYtDlp, ResolveError::Spawn] {
        let text = error.to_string().to_lowercase();
        for hint in ["antivirus", "quarantined", "blocked", "yt-dlp.exe"] {
            assert!(text.contains(hint), "{text}");
        }
    }
}

#[test]
fn a_yt_dlp_that_cannot_start_is_classified_as_before() {
    let missing = ResolveError::MissingYtDlp;
    assert!(!missing.worth_retrying());
    assert!(!missing.is_about_the_song());
    assert!(matches!(missing.verdict(), Verdict::Failure));

    let spawn = ResolveError::Spawn;
    assert!(spawn.worth_retrying());
    assert!(spawn.is_about_the_song());
    assert!(matches!(spawn.verdict(), Verdict::Neutral));
}
