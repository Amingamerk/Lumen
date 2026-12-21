//! The real `libmpv-2.dll`, playing to a null audio output: no device, no sound.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::mpv::{Heard, MpvEngine, MpvEvents, Step};
use super::{Engine, EngineError, EngineEvent, Equalizer, Media};

const MARKER: &str = "SECRET-MARKER";
/// Generous: a loaded CI machine must not fail a test that works.
const PATIENCE: Duration = Duration::from_secs(60);

/// A directory of this test's own, removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lumen-mpv-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// A quiet 440 Hz tone: 16-bit mono PCM in a WAV file.
    fn tone(&self, name: &str, length: Duration) -> PathBuf {
        const RATE: u32 = 8_000;
        let samples = u32::try_from(length.as_millis()).unwrap() * (RATE / 1_000);
        let data = samples * 2;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + data).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes()); // PCM
        wav.extend(1u16.to_le_bytes()); // mono
        wav.extend(RATE.to_le_bytes());
        wav.extend((RATE * 2).to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(data.to_le_bytes());
        for n in 0..samples {
            let angle = f64::from(n) * 440.0 * std::f64::consts::TAU / f64::from(RATE);
            wav.extend(((angle.sin() * 300.0) as i16).to_le_bytes());
        }
        self.write(name, &wav)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Left behind in the temp directory if mpv still holds a file.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn engine() -> (MpvEngine, MpvEvents) {
    MpvEngine::silent().expect("libmpv-2.dll starts")
}

fn play(engine: &mut MpvEngine, path: &Path) {
    engine
        .load(&Media::File(path.to_owned()), Duration::ZERO)
        .unwrap();
    engine.set_playing(true);
}

/// Events up to and including the first `wanted` one.
fn until(events: &mut MpvEvents, wanted: EngineEvent) -> Vec<EngineEvent> {
    let started = Instant::now();
    let mut seen = Vec::new();
    while started.elapsed() < PATIENCE {
        if let Step::Event(Heard { event, .. }) = events.step(Duration::from_millis(100)) {
            seen.push(event);
            if event == wanted {
                return seen;
            }
        }
    }
    panic!("no {wanted:?} after {PATIENCE:?}; saw {seen:?}");
}

/// Whatever arrives during `quiet`.
fn during(events: &mut MpvEvents, quiet: Duration) -> Vec<EngineEvent> {
    let started = Instant::now();
    let mut seen = Vec::new();
    while started.elapsed() < quiet {
        if let Step::Event(Heard { event, .. }) = events.step(Duration::from_millis(50)) {
            seen.push(event);
        }
    }
    seen
}

/// Waits for `what` itself, not a guessed sleep, and fails naming it.
fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let started = Instant::now();
    while started.elapsed() < PATIENCE {
        if condition() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("{what} did not happen within {PATIENCE:?}");
}

fn near(time: Duration, millis: u64) -> bool {
    time.abs_diff(Duration::from_millis(millis)) < Duration::from_millis(150)
}

#[test]
fn is_set_up_lean_and_cut_off_from_user_files() {
    let (engine, _events) = engine();

    for (option, value) in [
        ("vid", "no"),
        ("audio-display", "no"),
        ("config", "no"),
        ("load-scripts", "no"),
        ("ytdl", "no"),
        ("tls-verify", "yes"),
        ("terminal", "no"),
    ] {
        assert_eq!(engine.option_text(option), value, "{option}");
    }
    assert_eq!(engine.option_number("demuxer-max-bytes"), 8.0 * 1_048_576.0);
    assert_eq!(engine.option_number("demuxer-max-back-bytes"), 1_048_576.0);
    assert_eq!(engine.option_number("cache-secs"), 20.0);
    assert_eq!(engine.option_text("prefetch-playlist"), "yes");
}

#[test]
fn plays_a_generated_file_to_its_end() {
    let scratch = Scratch::new("plays");
    let (mut engine, mut events) = engine();

    play(
        &mut engine,
        &scratch.tone("tone.wav", Duration::from_millis(1_500)),
    );
    until(&mut events, EngineEvent::Loaded);
    assert!(near(engine.duration(), 1_500), "{:?}", engine.duration());
    let rest = until(&mut events, EngineEvent::Ended);

    assert!(rest.contains(&EngineEvent::Progress), "{rest:?}");
    assert!(!rest.contains(&EngineEvent::Failed), "{rest:?}");
    // At most four a second.
    let progress = rest.iter().filter(|e| **e == EngineEvent::Progress).count();
    assert!(progress <= 7, "{progress} in 1.5 s");
    // Still known once mpv has let the file go.
    assert!(near(engine.duration(), 1_500));
    assert!(engine.position() > Duration::from_millis(900));
}

#[test]
fn a_paused_load_waits_where_it_was_asked_to_start() {
    let scratch = Scratch::new("paused");
    let tone = scratch.tone("tone.wav", Duration::from_secs(3));
    let (mut engine, mut events) = engine();

    engine
        .load(&Media::File(tone), Duration::from_secs(2))
        .unwrap();
    until(&mut events, EngineEvent::Loaded);
    let waiting = during(&mut events, Duration::from_millis(600));

    assert!(near(engine.position(), 2_000), "{:?}", engine.position());
    assert!(!waiting.contains(&EngineEvent::Ended), "{waiting:?}");
}

#[test]
fn seeking_and_volume_reach_mpv() {
    let scratch = Scratch::new("seek");
    let tone = scratch.tone("tone.wav", Duration::from_secs(5));
    let (mut engine, mut events) = engine();
    engine.load(&Media::File(tone), Duration::ZERO).unwrap();
    until(&mut events, EngineEvent::Loaded);

    engine.set_volume(35);
    engine.seek(Duration::from_secs(4));
    assert!(near(engine.position(), 4_000));
    during(&mut events, Duration::from_millis(400));

    assert!(near(engine.position(), 4_000), "{:?}", engine.position());
    assert_eq!(engine.option_number("volume"), 35.0);
    engine.set_playing(true);
    until(&mut events, EngineEvent::Ended);
}

#[test]
fn the_same_file_can_be_opened_again_after_its_end() {
    let scratch = Scratch::new("again");
    let tone = scratch.tone("tone.wav", Duration::from_millis(500));
    let (mut engine, mut events) = engine();
    play(&mut engine, &tone);
    until(&mut events, EngineEvent::Ended);

    play(&mut engine, &tone);

    until(&mut events, EngineEvent::Loaded);
    assert!(near(engine.duration(), 500), "{:?}", engine.duration());
    until(&mut events, EngineEvent::Ended);
}

#[test]
fn a_replaced_file_reports_nothing_more() {
    let scratch = Scratch::new("replace");
    let (mut engine, mut events) = engine();
    play(
        &mut engine,
        &scratch.tone("long.wav", Duration::from_secs(30)),
    );
    until(&mut events, EngineEvent::Loaded);

    play(
        &mut engine,
        &scratch.tone("short.wav", Duration::from_millis(700)),
    );
    assert_eq!(engine.duration(), Duration::ZERO);
    let seen = until(&mut events, EngineEvent::Loaded);

    assert!(!seen.contains(&EngineEvent::Ended), "{seen:?}");
    assert!(!seen.contains(&EngineEvent::Failed), "{seen:?}");
    assert!(near(engine.duration(), 700), "{:?}", engine.duration());
}

#[test]
fn a_file_that_is_not_audio_fails() {
    let scratch = Scratch::new("garbage");
    let path = scratch.write("broken.mp3", b"this is not audio at all");
    let (mut engine, mut events) = engine();

    play(&mut engine, &path);

    let seen = until(&mut events, EngineEvent::Failed);
    assert!(!seen.contains(&EngineEvent::Ended), "{seen:?}");
}

#[test]
fn refuses_what_is_not_a_file_on_this_computer() {
    let scratch = Scratch::new("refused");
    let (mut engine, _events) = engine();
    let mut load = |path: PathBuf| engine.load(&Media::File(path), Duration::ZERO);

    for path in [
        scratch.0.join("missing.wav"),
        scratch.0.clone(),
        PathBuf::from("https://media.invalid/a.mp3"),
        PathBuf::from(r"\\server\share\a.mp3"),
    ] {
        assert_eq!(load(path.clone()), Err(EngineError::NotFound), "{path:?}");
    }
}

#[test]
fn a_refused_load_stops_what_was_playing() {
    let scratch = Scratch::new("stops");
    let (mut engine, mut events) = engine();
    play(
        &mut engine,
        &scratch.tone("tone.wav", Duration::from_secs(30)),
    );
    until(&mut events, EngineEvent::Loaded);

    let refused = engine.load(&Media::File(scratch.0.join("gone.wav")), Duration::ZERO);

    assert_eq!(refused, Err(EngineError::NotFound));
    wait_for("mpv to go idle after the refused load", || {
        engine.option_text_of("idle-active") == "yes"
    });
}

#[test]
fn a_stream_gets_its_headers_and_a_failure_names_no_url() {
    let scratch = Scratch::new("stream");
    let (mut engine, mut events) = engine();
    let plain_agent = engine.option_text("user-agent");
    let stream = Media::Stream {
        // Nothing listens on port 1, and nothing leaves this machine.
        url: format!("http://127.0.0.1:1/{MARKER}"),
        headers: vec![
            ("User-Agent".to_owned(), "Lumen-Test/1.0".to_owned()),
            ("Accept".to_owned(), "audio/webm, audio/mp4".to_owned()),
            ("X-Marker".to_owned(), MARKER.to_owned()),
        ],
        expires_at: None,
    };

    engine.load(&stream, Duration::ZERO).unwrap();
    assert_eq!(engine.option_text("user-agent"), "Lumen-Test/1.0");
    let fields = engine.option_text("http-header-fields");
    assert!(fields.contains("webm"), "{fields}");
    assert!(fields.contains(&format!("X-Marker: {MARKER}")), "{fields}");
    let seen = until(&mut events, EngineEvent::Failed);
    assert!(!format!("{seen:?}").contains(MARKER));

    // The next load carries none of it.
    play(
        &mut engine,
        &scratch.tone("tone.wav", Duration::from_millis(500)),
    );
    assert_eq!(engine.option_text("user-agent"), plain_agent);
    assert_eq!(engine.option_text("http-header-fields"), "");
    until(&mut events, EngineEvent::Ended);
}

#[test]
fn refuses_headers_that_could_smuggle_in_more() {
    let (mut engine, _events) = engine();

    for (name, value) in [("X-A", "b\r\nCookie: c"), ("X-A\nB", "c"), ("", "c")] {
        let stream = Media::Stream {
            url: "http://127.0.0.1:1/a".to_owned(),
            headers: vec![(name.to_owned(), value.to_owned())],
            expires_at: None,
        };
        assert_eq!(
            engine.load(&stream, Duration::ZERO),
            Err(EngineError::Unplayable)
        );
    }
}

/// Plays `first` and takes `next` to follow it.
fn playing_before(engine: &mut MpvEngine, events: &mut MpvEvents, first: &Path, next: &Media) {
    play(engine, first);
    until(events, EngineEvent::Loaded);
    assert!(engine.set_next(Some(next)));
}

#[test]
fn goes_on_to_the_next_file_by_itself() {
    let scratch = Scratch::new("gapless");
    let first = scratch.tone("first.wav", Duration::from_millis(1_000));
    let next = scratch.tone("next.wav", Duration::from_millis(1_500));
    let (mut engine, mut events) = engine();
    playing_before(&mut engine, &mut events, &first, &Media::File(next));

    until(&mut events, EngineEvent::Ended);
    // The last file's length is still known when its end is heard of.
    assert!(near(engine.duration(), 1_000), "{:?}", engine.duration());

    assert!(engine.follow_next());
    assert_eq!(
        (engine.position(), engine.duration()),
        (Duration::ZERO, Duration::ZERO)
    );
    until(&mut events, EngineEvent::Loaded);
    // Whether mpv fetched the next file ahead of time is checked where that
    // fetch can be seen: `the_next_stream_is_fetched_with_its_own_headers_
    // before_the_current_one_ends`. A local file shows no clock to read.
    assert!(near(engine.duration(), 1_500), "{:?}", engine.duration());
    let rest = until(&mut events, EngineEvent::Ended);
    assert!(!rest.contains(&EngineEvent::Failed), "{rest:?}");
    // There was only the one.
    assert!(!engine.follow_next());
}

#[test]
fn a_next_file_that_was_taken_back_is_not_played() {
    let scratch = Scratch::new("takenback");
    let first = scratch.tone("first.wav", Duration::from_millis(1_000));
    let next = scratch.tone("next.wav", Duration::from_millis(1_500));
    let (mut engine, mut events) = engine();
    playing_before(&mut engine, &mut events, &first, &Media::File(next));

    assert!(!engine.set_next(None));

    until(&mut events, EngineEvent::Ended);
    assert!(!engine.follow_next());
    assert_eq!(during(&mut events, Duration::from_millis(500)), []);
    wait_for("mpv to go idle after the taken-back file", || {
        engine.option_text_of("idle-active") == "yes"
    });
}

#[test]
fn the_latest_next_file_is_the_one_that_follows() {
    let scratch = Scratch::new("latest");
    let first = scratch.tone("first.wav", Duration::from_millis(1_000));
    let old = scratch.tone("old.wav", Duration::from_millis(1_500));
    let new = scratch.tone("new.wav", Duration::from_millis(2_500));
    let (mut engine, mut events) = engine();
    playing_before(&mut engine, &mut events, &first, &Media::File(old));
    // Whether a first choice that was already fetched is replaced is told by
    // `a_next_stream_that_replaces_a_fetched_one_is_opened_at_the_change`: a
    // local file gives no fetch to see, so no sleep is guessed here.

    assert!(engine.set_next(Some(&Media::File(new))));

    until(&mut events, EngineEvent::Ended);
    assert!(engine.follow_next());
    until(&mut events, EngineEvent::Loaded);
    assert!(near(engine.duration(), 2_500), "{:?}", engine.duration());
}

#[test]
fn a_load_or_a_stop_takes_the_next_file_back() {
    let scratch = Scratch::new("loadover");
    let first = scratch.tone("first.wav", Duration::from_secs(30));
    let next = scratch.tone("next.wav", Duration::from_millis(1_500));
    let other = scratch.tone("other.wav", Duration::from_millis(600));
    let (mut engine, mut events) = engine();
    playing_before(&mut engine, &mut events, &first, &Media::File(next.clone()));

    play(&mut engine, &other);

    until(&mut events, EngineEvent::Ended);
    assert!(!engine.follow_next());
    assert_eq!(during(&mut events, Duration::from_millis(400)), []);

    playing_before(&mut engine, &mut events, &first, &Media::File(next));
    engine.stop();
    assert!(!engine.follow_next());
}

#[test]
fn takes_no_next_media_it_could_not_play() {
    let scratch = Scratch::new("nonext");
    let tone = scratch.tone("tone.wav", Duration::from_secs(30));
    let (mut engine, mut events) = engine();
    // Nothing is playing, so there is nothing to follow.
    assert!(!engine.set_next(Some(&Media::File(tone.clone()))));
    play(&mut engine, &tone);
    until(&mut events, EngineEvent::Loaded);

    for refused in [
        Media::File(scratch.0.join("gone.wav")),
        Media::Stream {
            url: "http://127.0.0.1:1/a".to_owned(),
            headers: vec![("X-A".to_owned(), "b\r\nCookie: c".to_owned())],
            expires_at: None,
        },
    ] {
        assert!(!engine.set_next(Some(&refused)), "{refused:?}");
    }
}

/// Serves `bodies` by request path on this computer only, and tells when each
/// request came.
fn serve(bodies: Vec<(&'static str, Vec<u8>)>) -> (u16, mpsc::Receiver<(String, Instant)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, requests) = mpsc::channel();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let Ok(mut connection) = connection else {
                return;
            };
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") && connection.read_exact(&mut byte).is_ok() {
                request.push(byte[0]);
            }
            let request = String::from_utf8_lossy(&request).into_owned();
            let body = bodies
                .iter()
                .find(|(path, _)| request.starts_with(&format!("GET {path} ")))
                .map(|(_, body)| body.clone());
            if tell.send((request, Instant::now())).is_err() {
                return;
            }
            let Some(body) = body else {
                continue;
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            // mpv may close early: that is its choice.
            let _ = connection
                .write_all(head.as_bytes())
                .and_then(|()| connection.write_all(&body));
        }
    });
    (port, requests)
}

/// Requests made so far, waiting until `wanted` paths have each been asked for.
/// mpv fetches ahead on its own schedule, so this waits for the fetch instead
/// of guessing at it with a sleep.
fn requests_until(
    requests: &mpsc::Receiver<(String, Instant)>,
    seen: &mut Vec<(String, Instant)>,
    wanted: &[&str],
) {
    let started = Instant::now();
    loop {
        seen.extend(requests.try_iter());
        let asked = |path: &&str| {
            seen.iter()
                .any(|(request, _)| request.starts_with(&format!("GET {path} ")))
        };
        if wanted.iter().all(asked) {
            return;
        }
        if started.elapsed() >= PATIENCE {
            let paths: Vec<&str> = seen
                .iter()
                .filter_map(|(request, _)| request.split(' ').nth(1))
                .collect();
            panic!("mpv never asked for {wanted:?} within {PATIENCE:?}; saw {paths:?}");
        }
        thread::sleep(Duration::from_millis(25));
    }
}

/// Waits for mpv's next-stream request without letting a paused current stream end.
fn requests_until_while_paused(
    requests: &mpsc::Receiver<(String, Instant)>,
    seen: &mut Vec<(String, Instant)>,
    wanted: &[&str],
    events: &mut MpvEvents,
    engine: &MpvEngine,
) {
    let started = Instant::now();
    loop {
        if let Step::Event(Heard { event, .. }) = events.step(Duration::from_millis(25)) {
            assert_ne!(
                event,
                EngineEvent::Ended,
                "the current stream ended while paused"
            );
        }
        seen.extend(requests.try_iter());
        let asked = |path: &&str| {
            seen.iter()
                .any(|(request, _)| request.starts_with(&format!("GET {path} ")))
        };
        if wanted.iter().all(asked) {
            assert!(
                engine.position() < engine.duration(),
                "the current stream reached its end while paused"
            );
            while let Step::Event(Heard { event, .. }) = events.step(Duration::ZERO) {
                assert_ne!(
                    event,
                    EngineEvent::Ended,
                    "the current stream ended while paused"
                );
            }
            return;
        }
        if started.elapsed() >= PATIENCE {
            let paths: Vec<&str> = seen
                .iter()
                .filter_map(|(request, _)| request.split(' ').nth(1))
                .collect();
            panic!("mpv never asked for {wanted:?} within {PATIENCE:?}; saw {paths:?}");
        }
    }
}

/// The paths among `seen`, in the order they were asked for.
fn paths(seen: &[(String, Instant)]) -> Vec<&str> {
    seen.iter()
        .filter_map(|(request, _)| request.split(' ').nth(1))
        .collect()
}

#[test]
fn the_next_stream_is_fetched_with_its_own_headers_before_the_current_one_ends() {
    let scratch = Scratch::new("prefetch");
    let tone = |name, length| std::fs::read(scratch.tone(name, length)).unwrap();
    let (port, requests) = serve(vec![
        ("/first", tone("first.wav", Duration::from_secs(3))),
        ("/next", tone("next.wav", Duration::from_secs(1))),
    ]);
    let stream = |path: &str, agent: &str| Media::Stream {
        url: format!("http://127.0.0.1:{port}{path}"),
        headers: vec![("User-Agent".to_owned(), agent.to_owned())],
        expires_at: None,
    };
    let (mut engine, mut events) = engine();
    engine
        .load(&stream("/first", "Lumen-First"), Duration::ZERO)
        .unwrap();
    engine.set_playing(true);
    until(&mut events, EngineEvent::Loaded);
    engine.set_playing(false);

    let mut seen = Vec::new();
    requests_until(&requests, &mut seen, &["/first"]);
    assert!(engine.set_next(Some(&stream("/next", "Lumen-Next"))));
    requests_until_while_paused(
        &requests,
        &mut seen,
        &["/first", "/next"],
        &mut events,
        &engine,
    );
    assert_eq!(seen.len(), 2, "{} requests", seen.len());
    let (request, _) = &seen[1];
    assert!(request.starts_with("GET /next "), "{request}");
    assert!(request.contains("Lumen-Next"), "{request}");

    engine.set_playing(true);
    until(&mut events, EngineEvent::Ended);

    assert!(engine.follow_next());
    let loaded = until(&mut events, EngineEvent::Loaded);
    assert!(!loaded.contains(&EngineEvent::Failed), "{loaded:?}");
    // Opened from what mpv already fetched: it asks for nothing a second time.
    // A stream loaded only at the change would have to be asked for here.
    assert_eq!(
        requests.try_iter().count(),
        0,
        "the next stream was fetched again when it started"
    );
    assert!(near(engine.duration(), 1_000), "{:?}", engine.duration());
}

/// mpv cannot be told to cancel what it is fetching ahead: it holds that one,
/// and starts no other, until it opens a file.
#[test]
fn a_next_stream_that_replaces_a_fetched_one_is_opened_at_the_change() {
    let scratch = Scratch::new("refetch");
    let tone = |name, length| std::fs::read(scratch.tone(name, length)).unwrap();
    let (port, requests) = serve(vec![
        ("/first", tone("first.wav", Duration::from_secs(2))),
        ("/old", tone("old.wav", Duration::from_secs(1))),
        ("/new", tone("new.wav", Duration::from_millis(1_500))),
    ]);
    let stream = |path: &str| Media::Stream {
        url: format!("http://127.0.0.1:{port}{path}"),
        headers: Vec::new(),
        expires_at: None,
    };
    let (mut engine, mut events) = engine();
    engine.load(&stream("/first"), Duration::ZERO).unwrap();
    engine.set_playing(true);
    until(&mut events, EngineEvent::Loaded);
    let mut seen = Vec::new();
    requests_until(&requests, &mut seen, &["/first"]);
    assert!(engine.set_next(Some(&stream("/old"))));
    // Wait for the first choice to be fetched; a sleep would only guess.
    requests_until(&requests, &mut seen, &["/first", "/old"]);
    assert_eq!(paths(&seen), ["/first", "/old"]);

    assert!(engine.set_next(Some(&stream("/new"))));
    until(&mut events, EngineEvent::Ended);

    // Nothing beside the one already fetched.
    seen.extend(requests.try_iter());
    assert_eq!(paths(&seen), ["/first", "/old"]);
    assert!(engine.follow_next());
    until(&mut events, EngineEvent::Loaded);
    assert!(near(engine.duration(), 1_500), "{:?}", engine.duration());
    // Only the change itself asked for the new stream.
    requests_until(&requests, &mut seen, &["/first", "/old", "/new"]);
    assert_eq!(paths(&seen), ["/first", "/old", "/new"]);
}

#[test]
fn the_events_end_on_shutdown_while_the_engine_lives() {
    let (engine, mut events) = engine();
    let shutdown = engine.shutdown_handle();

    shutdown.shut_down();

    let waiter = std::thread::spawn(move || while events.wait().is_some() {});
    let started = Instant::now();
    while !waiter.is_finished() {
        assert!(started.elapsed() < PATIENCE, "mpv never shut down");
        std::thread::sleep(Duration::from_millis(20));
    }
    waiter.join().unwrap();
    drop(engine);
}

#[test]
fn the_events_end_when_the_engine_is_dropped() {
    let (engine, mut events) = engine();

    drop(engine);

    let waiter = std::thread::spawn(move || while events.wait().is_some() {});
    let started = Instant::now();
    while !waiter.is_finished() {
        assert!(started.elapsed() < PATIENCE, "mpv never shut down");
        std::thread::sleep(Duration::from_millis(20));
    }
    waiter.join().unwrap();
}

#[test]
fn loudness_normalization_toggles_cleanly_with_seeking_and_gapless() {
    let scratch = Scratch::new("loudnorm");
    let first = scratch.tone("first.wav", Duration::from_secs(3));
    let next = scratch.tone("next.wav", Duration::from_millis(800));
    let (mut engine, mut events) = engine();

    // Off by default.
    assert_eq!(engine.option_text_of("af"), "");

    engine.set_loudness_normalization(true);
    assert!(
        engine.option_text_of("af").contains("dynaudnorm"),
        "expected dynaudnorm filter, got {:?}",
        engine.option_text_of("af")
    );

    play(&mut engine, &first);
    until(&mut events, EngineEvent::Loaded);
    assert!(engine.set_next(Some(&Media::File(next))));

    // Seeking near the end with normalization enabled must not stall.
    engine.seek(Duration::from_millis(2_400));
    until(&mut events, EngineEvent::Ended);

    // Gapless handover continues cleanly with the filter active.
    assert!(engine.follow_next());
    until(&mut events, EngineEvent::Loaded);
    // Toggling off mid-playback clears the filter and finishes cleanly.
    engine.set_loudness_normalization(false);
    assert_eq!(engine.option_text_of("af"), "");
    let rest = until(&mut events, EngineEvent::Ended);
    assert!(!rest.contains(&EngineEvent::Failed), "{rest:?}");
}

#[test]
fn equalizer_and_loudness_share_one_filter_chain_without_overwriting_each_other() {
    // mpv restarts the audio chain for every change; reading it back in the middle
    // of that restart can leave a short file waiting, so each change settles first.
    let settle = || thread::sleep(Duration::from_millis(250));
    let scratch = Scratch::new("equalizer");
    let first = scratch.tone("first.wav", Duration::from_secs(2));
    let (mut engine, mut events) = engine();
    let rock = Equalizer {
        enabled: true,
        preset: "Rock".to_owned(),
        bands: [5.0, 0.0, 0.0, 0.0, 0.0, -3.0],
    };

    assert_eq!(engine.option_text_of("af"), "");
    play(&mut engine, &first);
    until(&mut events, EngineEvent::Loaded);
    // Once audio flows: mpv restarts the audio chain on every change, which in
    // the first milliseconds of a file can leave it waiting.
    until(&mut events, EngineEvent::Progress);

    // Live, with something playing.
    engine.set_equalizer(&rock);
    settle();
    let eq_only = engine.option_text_of("af");
    assert!(eq_only.contains("equalizer"), "{eq_only}");
    assert!(eq_only.contains("f=60"), "{eq_only}");
    assert!(eq_only.contains("f=15000"), "{eq_only}");
    assert!(!eq_only.contains("dynaudnorm"), "{eq_only}");

    engine.set_loudness_normalization(true);
    settle();
    let both = engine.option_text_of("af");
    assert!(both.contains("equalizer"), "{both}");
    assert!(both.contains("dynaudnorm"), "{both}");

    engine.set_equalizer(&Equalizer::default());
    settle();
    let loud_only = engine.option_text_of("af");
    assert!(!loud_only.contains("equalizer"), "{loud_only}");
    assert!(loud_only.contains("dynaudnorm"), "{loud_only}");

    engine.set_equalizer(&rock);
    settle();
    engine.set_loudness_normalization(false);
    settle();
    let eq_again = engine.option_text_of("af");
    assert!(eq_again.contains("equalizer"), "{eq_again}");
    assert!(!eq_again.contains("dynaudnorm"), "{eq_again}");

    engine.set_equalizer(&Equalizer::default());
    settle();
    assert_eq!(engine.option_text_of("af"), "");
    let rest = until(&mut events, EngineEvent::Ended);
    assert!(!rest.contains(&EngineEvent::Failed), "{rest:?}");
}

#[test]
fn lists_audio_devices_and_sets_audio_device_property() {
    let (mut engine, _events) = engine();

    let devices = engine.audio_devices();
    assert!(
        devices.iter().any(|d| d.name == "auto"),
        "expected 'auto' in audio-device-list, got {devices:?}"
    );
    assert!(
        devices.iter().all(|d| !d.description.is_empty()),
        "every device needs a description: {devices:?}"
    );

    engine.set_audio_device("auto").unwrap();
    assert_eq!(engine.option_text_of("audio-device"), "auto");
    assert_eq!(engine.set_audio_device(""), Err(EngineError::Unplayable));
    assert_eq!(
        engine.set_audio_device("bad\ndevice"),
        Err(EngineError::Unplayable)
    );
}
