//! The engine and its driver over a fake page and a clock moved by hand.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc;

use super::super::page::{Action, Location, Media as PageMedia, PageState, Reading};
use super::super::{AdCounts, Gate, Paused, StopReason, WebEngine, web_engine};
use super::*;
use crate::audio::{Engine, EngineError, EngineEvent, Media};
use crate::sources::spotify::MemoryGate;
use crate::sources::spotify::safety::{Endpoint, Seen};
use crate::sources::youtube::GateClock;
use crate::sources::youtube::testing::FakeClock;

const ID: &str = "4uLU6hMCjMI75M1A2tKUQC";
const NEXT: &str = "7ouMYWpwJ422jRcDASZB7P";

#[derive(Default)]
struct Window {
    /// Every call but the reads, in order.
    calls: Vec<String>,
    reading: Option<Reading>,
    open: bool,
    muted: bool,
    refuses_open: bool,
    refuses_mute: bool,
    refuses_leave: bool,
    /// An unmute reports a failure and is carried out all the same.
    late_unmute: bool,
    volumes: Vec<u8>,
    /// Each time the page was told it may be heard: the song, its title and
    /// the epoch of the read.
    heard: Vec<(String, String, u64)>,
    /// Runs while a page is opened, as a new window takes a while.
    on_open: Option<Box<dyn FnOnce() + Send>>,
    /// Runs while the window gives up memory, as if the UI thread stalled there.
    on_save: Option<Box<dyn FnOnce() + Send>>,
    /// Runs while a button is pressed, as if the UI thread stalled there.
    on_press: Option<Box<dyn FnOnce() + Send>>,
    /// The call that panics the next time it is made, as if the window fell
    /// over in it.
    falls_over_in: Option<&'static str>,
}

/// A page the test shows what it likes on.
#[derive(Clone, Default)]
struct FakePage(Arc<Mutex<Window>>);

impl FakePage {
    /// Panics if `call` is the one the window falls over in. The lock is let go
    /// of first, so the window can still be read afterwards.
    fn falls_over(&self, call: &str) {
        let fell = {
            let mut window = self.0.lock().unwrap();
            window.falls_over_in.take_if(|name| *name == call).is_some()
        };
        assert!(!fell, "the window fell over in {call}");
    }
}

impl Page for FakePage {
    async fn open(&mut self, track: &str) -> Result<(), PageError> {
        self.falls_over("open");
        let mut window = self.0.lock().unwrap();
        window.calls.push(format!("open {track}"));
        if let Some(on_open) = window.on_open.take() {
            on_open();
        }
        if window.refuses_open {
            return Err(PageError);
        }
        if !window.open {
            // A new window is created muted.
            window.open = true;
            window.muted = true;
        }
        Ok(())
    }

    async fn read(&mut self, volume: u8) -> Option<Reading> {
        self.falls_over("read");
        let mut window = self.0.lock().unwrap();
        window.volumes.push(volume);
        window.reading.clone().filter(|_| window.open)
    }

    async fn press(&mut self, action: &Action, track: &str) {
        let on_press = {
            let mut window = self.0.lock().unwrap();
            window.calls.push(format!("press {action:?} {track}"));
            window.on_press.take()
        };
        if let Some(on_press) = on_press {
            on_press();
        }
    }

    async fn hear(&mut self, track: &str, title: &str, epoch: u64) {
        let told = (track.to_owned(), title.to_owned(), epoch);
        self.0.lock().unwrap().heard.push(told);
    }

    async fn mute(&mut self, muted: bool) -> Result<(), PageError> {
        self.falls_over("mute");
        let mut window = self.0.lock().unwrap();
        window.calls.push(format!("mute {muted}"));
        if window.refuses_mute {
            return Err(PageError);
        }
        window.muted = muted;
        if window.late_unmute && !muted {
            return Err(PageError);
        }
        Ok(())
    }

    async fn leave(&mut self) -> Result<(), PageError> {
        let mut window = self.0.lock().unwrap();
        window.calls.push("leave".to_owned());
        if window.refuses_leave {
            return Err(PageError);
        }
        window.reading = None;
        Ok(())
    }

    async fn save_memory(&mut self) {
        let on_save = {
            let mut window = self.0.lock().unwrap();
            window.calls.push("save memory".to_owned());
            window.on_save.take()
        };
        if let Some(on_save) = on_save {
            on_save();
        }
    }

    async fn close(&mut self) {
        self.falls_over("close");
        let mut window = self.0.lock().unwrap();
        window.calls.push("close".to_owned());
        window.open = false;
        window.reading = None;
    }
}

type Events = Arc<Mutex<Vec<(u64, EngineEvent)>>>;
type Queued = Arc<Mutex<Option<(mpsc::UnboundedSender<Command>, Command)>>>;
type Emit = Box<dyn FnMut(u64, EngineEvent) + Send>;

struct Rig {
    engine: WebEngine,
    driver: Driver<FakePage, Emit>,
    page: FakePage,
    gate: Arc<Gate>,
    store: MemoryGate,
    clock: FakeClock,
    events: Events,
    connected: Arc<Mutex<bool>>,
    /// How often an ad made Lumen leave a song.
    ad_stops: Arc<Mutex<usize>>,
    /// Sent as soon as a song is reported to have ended, as the player would.
    next: Queued,
}

fn spotify(id: &str) -> Media {
    Media::Spotify {
        track_id: id.to_owned(),
        title: "Song".to_owned(),
    }
}

fn shown(id: &str, playing: bool, position: u64) -> Reading {
    Reading {
        location: Location::Player,
        page: Some(PageState {
            path: format!("/track/{id}"),
            track_id: Some(id.to_owned()),
            music_link: true,
            title: Some("Song".to_owned()),
            shown_position: Some(position as f64),
            shown_duration: Some(200.0),
            media: Some(PageMedia {
                paused: !playing,
                current_time: position as f64,
                error_code: None,
            }),
            ..PageState::default()
        }),
    }
}

fn advert() -> Reading {
    let mut reading = shown(NEXT, true, 1);
    reading.page.as_mut().unwrap().ad.testids = vec!["ad-link".to_owned()];
    reading
}

fn rig() -> Rig {
    let store = MemoryGate::default();
    let clock = FakeClock::at(1_700_000_000_000);
    let gate = Arc::new(Gate::open(store.clone(), clock.clone(), || {}));
    let connected = Arc::new(Mutex::new(true));
    let account = Arc::clone(&connected);
    let pressed = clock.clone();
    let (engine, handle, commands) = web_engine(
        Arc::clone(&gate),
        move || *account.lock().unwrap(),
        move || pressed.monotonic(),
    );
    let events = Events::default();
    let heard = Arc::clone(&events);
    let next = Queued::default();
    let queued = Arc::clone(&next);
    let emit: Emit = Box::new(move |generation, event| {
        heard.lock().unwrap().push((generation, event));
        if event == EngineEvent::Ended
            && let Some((commands, mut command)) = queued.lock().unwrap().take()
        {
            if let Command::Load {
                generation: named, ..
            } = &mut command
            {
                *named = generation + 1;
            }
            commands.send(command).unwrap();
        }
    });
    let page = FakePage::default();
    let time = clock.clone();
    let ad_stops: Arc<Mutex<usize>> = Arc::default();
    let stops = Arc::clone(&ad_stops);
    let driver = Driver::new(page.clone(), handle, commands, emit, move || {
        time.monotonic()
    })
    .on_ad_stop(move || *stops.lock().unwrap() += 1);
    Rig {
        engine,
        driver,
        page,
        gate,
        store,
        clock,
        events,
        connected,
        ad_stops,
        next,
    }
}

impl Rig {
    async fn load(&mut self, id: &str) {
        self.engine.load(&spotify(id), Duration::ZERO).unwrap();
        self.engine.set_playing(true);
        self.settle().await;
    }

    /// The driver takes what the engine asked.
    async fn settle(&mut self) {
        self.driver.take_commands().await;
    }

    /// Half a second passes and the driver looks at `reading`.
    async fn look(&mut self, reading: Reading) {
        self.page.0.lock().unwrap().reading = Some(reading);
        self.clock.advance(Duration::from_millis(500));
        self.driver.tick().await;
    }

    async fn play(&mut self, id: &str, to: u64) {
        for position in 0..=to {
            self.look(shown(id, true, position)).await;
        }
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.page.0.lock().unwrap().calls)
    }

    fn open(&self) -> bool {
        self.page.0.lock().unwrap().open
    }

    fn muted(&self) -> bool {
        self.page.0.lock().unwrap().muted
    }

    fn events(&self) -> Vec<EngineEvent> {
        let mut events = self.events.lock().unwrap();
        std::mem::take(&mut *events)
            .into_iter()
            .map(|(_, event)| event)
            .filter(|event| *event != EngineEvent::Opening)
            .collect()
    }

    fn driver_commands(&self) -> mpsc::UnboundedSender<Command> {
        self.engine.commands()
    }

    fn wait(&self, secs: u64) {
        self.clock.advance(Duration::from_secs(secs));
    }
}

#[tokio::test]
async fn a_load_opens_the_window_muted_before_anything_is_read() {
    let mut rig = rig();

    rig.load(ID).await;

    assert_eq!(rig.calls(), [format!("open {ID}"), "mute true".to_owned()]);
    assert!(rig.open() && rig.muted());
}

#[tokio::test]
async fn it_is_heard_only_while_the_requested_song_plays_without_an_ad() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.look(advert()).await;
    assert!(rig.muted());

    rig.look(shown(ID, true, 0)).await;
    assert!(!rig.muted());
    rig.look(advert()).await;
    assert!(rig.muted());
    rig.look(shown(ID, true, 1)).await;
    assert!(!rig.muted());
    rig.look(shown(NEXT, true, 1)).await;
    assert!(rig.muted());
    rig.look(shown(ID, true, 2)).await;
    // No answer from the page is not a clear page.
    rig.page.0.lock().unwrap().reading = None;
    rig.driver.tick().await;
    assert!(rig.muted());
}

#[tokio::test]
async fn the_page_is_looked_at_more_often_until_the_song_starts() {
    let mut rig = rig();
    rig.load(ID).await;
    assert_eq!(rig.driver.interval(), Duration::from_millis(200));

    rig.look(shown(ID, true, 0)).await;

    assert_eq!(rig.driver.interval(), LOOK_EVERY);
}

#[tokio::test]
async fn a_pause_mutes_at_once() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.look(shown(ID, true, 0)).await;

    rig.engine.set_playing(false);
    rig.settle().await;

    assert!(rig.muted());
}

#[tokio::test]
async fn an_open_page_is_told_before_the_song_is_heard() {
    let mut rig = rig();

    rig.load(ID).await;

    let told = rig.events.lock().unwrap().clone();
    assert!(matches!(told[..], [(_, EngineEvent::Opening)]), "{told:?}");
}

#[tokio::test]
async fn the_position_and_length_reach_the_engine_with_the_events() {
    let mut rig = rig();
    rig.load(ID).await;
    assert_eq!(rig.engine.duration(), Duration::ZERO);

    rig.play(ID, 3).await;

    assert_eq!(rig.engine.position(), Duration::from_secs(3));
    assert_eq!(rig.engine.duration(), Duration::from_secs(200));
    let events = rig.events();
    assert_eq!(events[..2], [EngineEvent::Loaded, EngineEvent::Duration]);
    assert!(events[2..].iter().all(|e| *e == EngineEvent::Progress));
}

#[tokio::test]
async fn the_volume_set_before_or_during_a_song_goes_to_the_page() {
    let mut rig = rig();
    rig.engine.set_volume(40);
    rig.load(ID).await;
    rig.look(shown(ID, true, 0)).await;
    rig.engine.set_volume(70);
    rig.settle().await;
    rig.look(shown(ID, true, 1)).await;

    assert_eq!(rig.page.0.lock().unwrap().volumes, [40, 70]);
}

#[tokio::test]
async fn a_press_that_starts_a_song_trims_the_window_first_and_names_the_song() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.calls();

    for _ in 0..12 {
        rig.look(shown(ID, false, 0)).await;
    }

    // A window nobody sees loads a song and does not start it.
    assert_eq!(
        rig.calls(),
        ["save memory".to_owned(), format!("press Resume {ID}")]
    );
}

#[tokio::test]
async fn a_song_replaced_while_the_window_is_trimmed_is_not_started() {
    let Rig {
        engine,
        mut driver,
        page,
        clock,
        ..
    } = rig();
    let engine = Arc::new(Mutex::new(engine));
    {
        let mut engine = engine.lock().unwrap();
        engine.load(&spotify(ID), Duration::ZERO).unwrap();
        engine.set_playing(true);
    }
    driver.take_commands().await;
    let stopper = Arc::clone(&engine);
    {
        let mut window = page.0.lock().unwrap();
        window.calls.clear();
        window.reading = Some(shown(ID, false, 0));
        // The engine moves on while the window is trimmed.
        window.on_save = Some(Box::new(move || stopper.lock().unwrap().stop()));
    }

    for _ in 0..12 {
        clock.advance(Duration::from_millis(500));
        driver.tick().await;
    }

    let window = page.0.lock().unwrap();
    assert_eq!(
        window.calls.first().map(String::as_str),
        Some("save memory")
    );
    assert!(
        !window.calls.iter().any(|c| c.starts_with("press")),
        "{:?}",
        window.calls
    );
}

#[tokio::test]
async fn a_song_replaced_while_a_press_is_made_is_not_unmuted() {
    let Rig {
        engine,
        mut driver,
        page,
        clock,
        ..
    } = rig();
    let engine = Arc::new(Mutex::new(engine));
    {
        let mut engine = engine.lock().unwrap();
        engine.load(&spotify(ID), Duration::ZERO).unwrap();
        engine.set_playing(true);
    }
    driver.take_commands().await;
    for position in 0..=3 {
        page.0.lock().unwrap().reading = Some(shown(ID, true, position));
        clock.advance(Duration::from_millis(500));
        driver.tick().await;
    }
    assert!(!page.0.lock().unwrap().muted);
    // A pause mutes; a seek and a play wait for the next look.
    engine.lock().unwrap().set_playing(false);
    driver.take_commands().await;
    {
        let mut engine = engine.lock().unwrap();
        engine.seek(Duration::from_secs(60));
        engine.set_playing(true);
    }
    driver.take_commands().await;
    let stopper = Arc::clone(&engine);
    {
        let mut window = page.0.lock().unwrap();
        assert!(window.muted);
        window.calls.clear();
        // The engine moves on while the seek is pressed.
        window.on_press = Some(Box::new(move || stopper.lock().unwrap().stop()));
    }

    clock.advance(Duration::from_millis(500));
    driver.tick().await;

    let window = page.0.lock().unwrap();
    assert!(
        window.calls.iter().any(|c| c.starts_with("press Seek")),
        "{:?}",
        window.calls
    );
    assert!(
        !window.calls.iter().any(|c| c == "mute false"),
        "{:?}",
        window.calls
    );
    assert!(window.muted);
}

#[tokio::test]
async fn the_window_gives_up_memory_before_its_next_page_and_once_each_song_plays() {
    let mut rig = rig();
    let asked = |calls: Vec<String>| calls.iter().filter(|c| *c == "save memory").count();
    rig.load(ID).await;
    rig.look(shown(ID, false, 0)).await;
    assert_eq!(asked(rig.calls()), 0);

    rig.play(ID, 3).await;
    assert_eq!(asked(rig.calls()), 1);

    // What the last song left is given up before the next page loads.
    rig.wait(90);
    rig.load(NEXT).await;
    assert_eq!(asked(rig.calls()), 1);
    rig.play(NEXT, 3).await;
    assert_eq!(asked(rig.calls()), 1);
}

#[tokio::test]
async fn a_press_in_a_song_that_has_started_trims_nothing() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 3).await;
    rig.engine.set_playing(false);
    rig.settle().await;
    rig.look(shown(ID, true, 3)).await;
    rig.engine.set_playing(true);
    rig.settle().await;
    rig.calls();

    for _ in 0..6 {
        rig.look(shown(ID, false, 3)).await;
    }

    let calls = rig.calls();
    assert!(calls.contains(&format!("press Resume {ID}")), "{calls:?}");
    assert!(!calls.contains(&"save memory".to_owned()), "{calls:?}");
}

#[tokio::test]
async fn the_start_is_recorded_when_the_page_reports_the_song_playing() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.look(shown(ID, false, 0)).await;
    assert_eq!(rig.gate.starts(), Some(0));

    rig.look(shown(ID, true, 0)).await;
    rig.look(shown(ID, true, 1)).await;

    assert_eq!(rig.gate.starts(), Some(1));
}

#[tokio::test]
async fn a_load_left_before_it_played_counts_as_a_start_too() {
    let mut rig = rig();
    rig.load(ID).await;
    assert_eq!(rig.gate.starts(), Some(0));

    rig.engine.stop();

    assert_eq!(rig.gate.starts(), Some(1));
}

#[tokio::test]
async fn no_number_of_starts_keeps_a_song_out() {
    let mut rig = rig();
    for _ in 0..20 {
        rig.gate.record_start();
    }

    rig.load(ID).await;

    assert!(rig.open());
}

#[tokio::test]
async fn a_song_the_gate_refuses_closes_the_window() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.gate.stop(StopReason::Challenge);

    let refused = rig.engine.load(&spotify(NEXT), Duration::ZERO);
    rig.settle().await;

    assert_eq!(refused, Err(EngineError::Unplayable));
    assert!(!rig.open());
}

#[tokio::test]
async fn a_second_song_right_after_the_first_is_allowed() {
    let mut rig = rig();
    rig.load(ID).await;

    let allowed = rig.engine.load(&spotify(NEXT), Duration::ZERO);
    rig.settle().await;

    assert_eq!(allowed, Ok(()));
    assert!(rig.open());
}

#[tokio::test]
async fn nothing_is_loaded_without_the_account_or_for_a_bad_id_or_other_media() {
    let mut rig = rig();
    let file = Media::File("a.mp3".into());
    for media in [spotify("not-an-id"), file] {
        let refused = rig.engine.load(&media, Duration::ZERO);
        assert_eq!(refused, Err(EngineError::Unplayable), "{media:?}");
    }
    *rig.connected.lock().unwrap() = false;
    let refused = rig.engine.load(&spotify(ID), Duration::ZERO);
    rig.settle().await;

    assert_eq!(refused, Err(EngineError::Unplayable));
    assert_eq!(rig.calls(), Vec::<String>::new());
    assert!(rig.gate.allows_start(), "nothing was started");
}

#[tokio::test]
async fn a_stop_closes_the_window_and_silences_the_engine() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 3).await;
    rig.calls();

    rig.engine.stop();
    rig.settle().await;
    rig.look(shown(ID, true, 4)).await;

    assert_eq!(rig.calls(), ["mute true", "close"]);
    assert_eq!(rig.engine.position(), Duration::ZERO);
    assert_eq!(rig.engine.duration(), Duration::ZERO);
}

#[tokio::test]
async fn the_next_spotify_song_reuses_the_window_and_is_muted_first() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 2).await;
    rig.wait(90);
    rig.calls();

    rig.load(NEXT).await;

    assert_eq!(
        rig.calls(),
        [
            "mute true".to_owned(),
            "save memory".to_owned(),
            format!("open {NEXT}")
        ]
    );
}

#[tokio::test]
async fn at_the_end_the_window_closes_if_no_spotify_song_follows() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 3).await;
    rig.look(shown(ID, true, 198)).await;
    rig.events();
    rig.calls();

    rig.look(advert()).await;

    assert_eq!(rig.events(), [EngineEvent::Ended]);
    assert_eq!(rig.calls(), ["mute true", "close"]);
    // The player bar keeps what it showed.
    assert_eq!(rig.engine.duration(), Duration::from_secs(200));
}

#[tokio::test]
async fn at_the_end_the_window_stays_for_a_spotify_song_that_follows() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 3).await;
    rig.look(shown(ID, true, 198)).await;
    rig.calls();
    let load = Command::Load {
        generation: 0,
        track: NEXT.to_owned(),
        title: "Song".to_owned(),
        start: Duration::ZERO,
        at: Duration::ZERO,
    };
    *rig.next.lock().unwrap() = Some((rig.driver_commands(), load));

    rig.look(advert()).await;

    assert_eq!(
        rig.calls(),
        [
            "mute true".to_owned(),
            "save memory".to_owned(),
            format!("open {NEXT}")
        ]
    );
    assert!(rig.open() && rig.muted());
}

/// A song is playing, and a Spotify song comes after what is to play instead.
async fn playing_with_one_to_come() -> Rig {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 3).await;
    rig.engine.keep_web(true);
    rig.settle().await;
    rig.events();
    rig.calls();
    rig
}

/// As [`playing_with_one_to_come`], once the other song has taken over.
async fn waiting() -> Rig {
    let mut rig = playing_with_one_to_come().await;
    rig.engine.stop();
    rig.settle().await;
    rig
}

#[tokio::test]
async fn a_window_with_a_spotify_song_to_come_leaves_its_page_and_stays() {
    let mut rig = waiting().await;

    assert_eq!(rig.calls(), ["mute true", "leave"]);
    assert!(rig.open() && rig.muted());
    // Nothing more is read, pressed or reported.
    rig.look(advert()).await;
    assert_eq!(rig.calls(), Vec::<String>::new());
    assert_eq!(rig.events(), []);
}

#[tokio::test]
async fn the_song_that_was_to_come_takes_the_window_that_stayed() {
    let mut rig = waiting().await;
    rig.wait(90);
    rig.calls();

    rig.load(NEXT).await;

    assert_eq!(
        rig.calls(),
        ["save memory".to_owned(), format!("open {NEXT}")]
    );
    assert!(rig.muted());
    rig.play(NEXT, 2).await;
    assert!(!rig.muted());
}

#[tokio::test]
async fn the_window_that_stayed_goes_once_no_spotify_song_comes_next() {
    let mut rig = waiting().await;
    rig.calls();

    rig.engine.keep_web(true);
    rig.settle().await;
    assert_eq!(rig.calls(), Vec::<String>::new());
    rig.engine.keep_web(false);
    rig.settle().await;

    assert_eq!(rig.calls(), ["close"]);
    assert!(!rig.open());
}

#[tokio::test]
async fn what_comes_next_leaves_a_loaded_song_alone() {
    let mut rig = playing_with_one_to_come().await;

    rig.engine.keep_web(false);
    rig.settle().await;
    assert_eq!(rig.calls(), Vec::<String>::new());
    rig.engine.stop();
    rig.settle().await;

    assert_eq!(rig.calls(), ["mute true", "close"]);
}

#[tokio::test]
async fn no_window_is_made_for_a_song_to_come() {
    let mut rig = rig();

    rig.engine.keep_web(true);
    rig.engine.stop();
    rig.settle().await;

    assert_eq!(rig.calls(), Vec::<String>::new());
}

#[tokio::test]
async fn a_page_that_cannot_be_left_is_closed() {
    let mut rig = playing_with_one_to_come().await;
    rig.page.0.lock().unwrap().refuses_leave = true;

    rig.engine.stop();
    rig.settle().await;

    assert_eq!(rig.calls(), ["mute true", "leave", "close"]);
}

#[tokio::test]
async fn at_the_end_the_page_is_left_when_a_spotify_song_comes_after_the_next() {
    let mut rig = playing_with_one_to_come().await;
    rig.look(shown(ID, true, 198)).await;
    rig.calls();
    // What the player asks as it goes on to a song from elsewhere.
    *rig.next.lock().unwrap() = Some((rig.driver_commands(), Command::Stop));

    rig.look(shown(NEXT, true, 0)).await;

    assert_eq!(rig.calls(), ["mute true", "leave"]);
    assert!(rig.open() && rig.muted());
}

#[tokio::test]
async fn a_failure_closes_the_window_whatever_comes_next() {
    let mut rig = playing_with_one_to_come().await;

    for _ in 0..40 {
        rig.look(advert()).await;
    }

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
}

#[tokio::test]
async fn a_stop_for_the_account_closes_the_window_that_stayed() {
    let mut rig = waiting().await;
    rig.calls();

    rig.driver
        .heard(Seen {
            endpoint: Endpoint::Licence,
            status: 429,
            licence_request: true,
            stop: Some(StopReason::RateLimited {
                retry_after_secs: None,
            }),
        })
        .await;

    assert_eq!(rig.calls(), ["close"]);
    assert_eq!(rig.events(), []);
}

#[tokio::test]
async fn a_paused_account_keeps_no_window() {
    let mut rig = playing_with_one_to_come().await;
    rig.gate.stop(StopReason::Challenge);

    rig.engine.stop();
    rig.settle().await;

    assert_eq!(rig.calls(), ["mute true", "close"]);
}

#[tokio::test]
async fn forgetting_the_account_closes_the_window_that_stayed() {
    let mut rig = waiting().await;
    rig.calls();

    rig.driver.handle().abort();
    rig.settle().await;

    assert_eq!(rig.calls(), ["close"]);
}

#[tokio::test]
async fn a_failed_song_closes_the_window_and_is_reported_once() {
    let mut rig = rig();
    rig.load(ID).await;

    for _ in 0..40 {
        rig.look(advert()).await;
    }

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    // A page that failed does not stop the account.
    assert_eq!(rig.gate.paused(), None);
}

#[tokio::test]
async fn a_window_that_cannot_be_opened_fails_the_song() {
    let mut rig = rig();
    rig.page.0.lock().unwrap().refuses_open = true;

    rig.load(ID).await;

    assert_eq!(rig.events(), [EngineEvent::Failed]);
    assert_eq!(rig.calls().last().unwrap(), "close");
}

#[tokio::test]
async fn a_window_that_cannot_be_muted_is_closed() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.look(shown(ID, true, 0)).await;
    rig.page.0.lock().unwrap().refuses_mute = true;
    rig.events();

    rig.calls();
    rig.look(advert()).await;

    assert!(!rig.open());
    // The mute that failed is not waited for a second time.
    assert_eq!(rig.calls(), ["mute true", "close"]);
    assert_eq!(rig.events(), [EngineEvent::Failed]);
}

#[tokio::test]
async fn an_unmute_that_was_given_up_on_does_not_keep_a_later_mute_back() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.page.0.lock().unwrap().late_unmute = true;
    rig.look(shown(ID, true, 0)).await;
    assert!(!rig.muted());

    rig.look(advert()).await;

    assert!(rig.muted());
}

#[tokio::test]
async fn a_stop_an_abort_and_a_watcher_stop_mute_the_window_before_closing_it() {
    for way in ["stop", "abort", "watcher"] {
        let mut rig = rig();
        rig.load(ID).await;
        rig.play(ID, 2).await;
        assert!(!rig.muted());
        rig.calls();

        match way {
            "stop" => rig.engine.stop(),
            "abort" => rig.driver.handle().abort(),
            _ => {
                let seen = Seen {
                    endpoint: Endpoint::Api,
                    status: 401,
                    licence_request: false,
                    stop: Some(StopReason::SessionRejected),
                };
                rig.driver.heard(seen).await;
            }
        }
        rig.settle().await;

        assert_eq!(rig.calls(), ["mute true", "close"], "{way}");
    }
}

#[tokio::test]
async fn a_history_lost_on_a_licence_request_ends_the_song_as_failed() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 2).await;
    rig.events();
    *rig.store.unwritable.lock().unwrap() = true;
    let licence = Seen {
        endpoint: Endpoint::Licence,
        status: 200,
        licence_request: true,
        stop: None,
    };

    rig.driver.heard(licence).await;

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    assert_eq!(rig.gate.paused(), Some(Paused::History));
}

#[tokio::test]
async fn a_history_lost_elsewhere_ends_the_song_at_the_next_look() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 2).await;
    rig.events();
    *rig.store.unwritable.lock().unwrap() = true;
    rig.gate.record_start();

    rig.look(shown(ID, true, 3)).await;

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
}

#[tokio::test]
async fn a_challenge_stops_the_gate_and_closes_the_window() {
    let mut rig = rig();
    rig.load(ID).await;
    let mut reading = shown(ID, true, 0);
    reading.location = Location::Challenge;

    rig.look(reading).await;

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    assert_eq!(rig.gate.paused(), Some(Paused::Login));
}

#[tokio::test]
async fn a_refusal_the_watcher_sees_stops_the_gate_and_closes_the_window() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 2).await;
    rig.events();
    let stop = StopReason::LicenceRefused { status: 403 };
    let seen = Seen {
        endpoint: Endpoint::Licence,
        status: 403,
        licence_request: true,
        stop: Some(stop),
    };

    rig.driver.heard(seen).await;

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    assert_eq!(rig.gate.paused(), Some(Paused::Login));
    rig.wait(3_600);
    let refused = rig.engine.load(&spotify(NEXT), Duration::ZERO);
    assert_eq!(refused, Err(EngineError::Unplayable));
}

#[tokio::test]
async fn an_unwritable_history_ends_playback_as_soon_as_it_shows() {
    let mut rig = rig();
    rig.load(ID).await;
    *rig.store.unwritable.lock().unwrap() = true;

    rig.look(shown(ID, true, 0)).await;

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    assert_eq!(rig.gate.paused(), Some(Paused::History));
}

#[tokio::test]
async fn forgetting_the_account_ends_the_song_as_failed_and_closes_the_window() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 2).await;
    rig.events();

    rig.driver.handle().abort();
    rig.settle().await;

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
}

#[tokio::test]
async fn an_event_of_a_song_that_was_replaced_is_told_apart() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.look(shown(ID, true, 0)).await;
    let first = rig.events.lock().unwrap()[0].0;
    assert!(rig.driver.handle().is_current(first));

    rig.engine.stop();

    assert!(!rig.driver.handle().is_current(first));
}

#[tokio::test]
async fn a_reading_of_a_replaced_song_is_not_heard() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.look(shown(ID, true, 0)).await;
    rig.look(advert()).await;
    rig.events();

    // The engine moved on; the driver has not taken that yet.
    rig.engine.stop();
    rig.look(shown(ID, true, 1)).await;

    assert!(rig.muted());
    assert_eq!(rig.events(), []);
}

#[tokio::test]
async fn it_runs_on_its_own_until_the_engine_is_gone() {
    let Rig {
        mut engine,
        driver,
        page,
        events,
        ..
    } = rig();
    page.0.lock().unwrap().reading = Some(shown(ID, true, 0));
    let (_seen, responses) = mpsc::unbounded_channel();
    let running = tokio::spawn(driver.run(responses));

    engine.load(&spotify(ID), Duration::ZERO).unwrap();
    engine.set_playing(true);
    tokio::time::timeout(Duration::from_secs(5), async {
        let looked = |events: &Events| {
            let events = events.lock().unwrap();
            events
                .iter()
                .any(|(_, event)| *event != EngineEvent::Opening)
        };
        while !looked(&events) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("an event");
    drop(engine);

    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("the driver ends")
        .unwrap();
    assert!(!page.0.lock().unwrap().open);
}

#[tokio::test]
async fn the_page_is_told_it_may_be_heard_only_while_the_window_is() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.look(advert()).await;
    rig.look(shown(ID, false, 0)).await;
    assert_eq!(rig.page.0.lock().unwrap().heard, []);

    // Every such look says it again: the page may have muted itself since.
    rig.look(shown(ID, true, 0)).await;
    let mut later = shown(ID, true, 1);
    later.page.as_mut().unwrap().epoch = 3;
    rig.look(later).await;
    rig.look(advert()).await;

    // Each word names the read it rests on.
    let told = |epoch| (ID.to_owned(), "Song".to_owned(), epoch);
    assert_eq!(rig.page.0.lock().unwrap().heard, [told(0), told(3)]);
}

#[tokio::test]
async fn an_ad_is_skipped_once_and_never_heard() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 3).await;
    rig.calls();

    rig.look(advert()).await;
    assert!(rig.muted());
    rig.look(advert()).await;
    rig.look(shown(ID, true, 4)).await;

    assert!(!rig.muted() && rig.open());
    assert_eq!(
        rig.calls(),
        [
            "mute true".to_owned(),
            format!("press SkipAd {ID}"),
            "mute false".to_owned()
        ]
    );
    let counted = AdCounts {
        seen: 1,
        skipped: 1,
        fell_back: 0,
    };
    assert_eq!(rig.gate.ads(), Some(counted));
    assert_eq!(*rig.ad_stops.lock().unwrap(), 0);
}

#[tokio::test]
async fn an_ad_that_stays_closes_the_window_and_leaves_the_song_to_its_match() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 3).await;
    rig.events();
    rig.calls();

    for _ in 0..10 {
        rig.look(advert()).await;
        assert!(rig.muted() || !rig.open());
    }

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    assert_eq!(
        rig.calls(),
        [
            "mute true".to_owned(),
            format!("press SkipAd {ID}"),
            "close".to_owned()
        ]
    );
    let counted = AdCounts {
        seen: 1,
        skipped: 0,
        fell_back: 1,
    };
    assert_eq!(rig.gate.ads(), Some(counted));
    assert_eq!(*rig.ad_stops.lock().unwrap(), 1);
    assert_eq!(rig.gate.paused(), None);
}

#[tokio::test]
async fn a_song_that_fails_without_an_ad_says_nothing_of_one() {
    let mut rig = rig();
    rig.load(ID).await;

    for _ in 0..40 {
        rig.look(shown(NEXT, false, 0)).await;
    }

    assert_eq!(rig.events(), [EngineEvent::Failed]);
    assert_eq!(rig.gate.ads(), Some(AdCounts::default()));
    assert_eq!(*rig.ad_stops.lock().unwrap(), 0);
}

#[tokio::test]
async fn an_ad_that_cannot_be_counted_ends_the_song() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 2).await;
    rig.events();
    rig.calls();
    *rig.store.unwritable.lock().unwrap() = true;

    rig.look(advert()).await;

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    // Nothing is pressed once nothing can be counted.
    assert_eq!(rig.calls(), ["mute true", "close"]);
}

#[tokio::test]
async fn a_fall_back_that_cannot_be_counted_still_tells_the_player() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.play(ID, 2).await;
    for _ in 0..6 {
        rig.look(advert()).await;
    }
    rig.events();
    *rig.store.unwritable.lock().unwrap() = true;

    // The look that gives the song up.
    rig.look(advert()).await;

    assert!(!rig.open());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
}

/// Waits, for as long as a test may, until `done` holds.
async fn until(mut done: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("it happens");
}

fn load_of(generation: u64, id: &str) -> Command {
    Command::Load {
        generation,
        track: id.to_owned(),
        title: "Song".to_owned(),
        start: Duration::ZERO,
        at: Duration::ZERO,
    }
}

fn failures(events: &Events) -> usize {
    let events = events.lock().unwrap();
    events
        .iter()
        .filter(|(_, event)| *event == EngineEvent::Failed)
        .count()
}

/// The window falls over once in `call`, while the driver runs on its own: the
/// song is told it failed, once, and the next load is carried out all the same.
async fn a_step_that_panics_is_caught_and_the_loop_goes_on(call: &'static str) {
    let Rig {
        engine,
        driver,
        page,
        events,
        ..
    } = rig();
    {
        let mut window = page.0.lock().unwrap();
        window.reading = Some(shown(ID, true, 0));
        window.falls_over_in = Some(call);
    }
    let commands = engine.commands();
    let (_seen, responses) = mpsc::unbounded_channel();
    let running = tokio::spawn(driver.run(responses));

    commands.send(load_of(0, ID)).unwrap();
    until(|| failures(&events) == 1).await;
    let first_outcome = events
        .lock()
        .unwrap()
        .iter()
        .find(|(_, event)| *event != EngineEvent::Opening)
        .copied();
    assert_eq!(first_outcome, Some((0, EngineEvent::Failed)));
    assert!(
        !page.0.lock().unwrap().open,
        "the window went with the song"
    );

    // The next load is a next event of the same loop.
    commands.send(load_of(1, NEXT)).unwrap();
    until(|| {
        page.0
            .lock()
            .unwrap()
            .calls
            .contains(&format!("open {NEXT}"))
    })
    .await;
    assert_eq!(failures(&events), 1, "the failure is told once");

    drop(commands);
    drop(engine);
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("the driver ends")
        .unwrap();
}

#[tokio::test]
async fn a_panic_while_a_load_opens_the_page_is_caught_and_reported_once() {
    a_step_that_panics_is_caught_and_the_loop_goes_on("open").await;
}

#[tokio::test]
async fn a_panic_while_the_page_is_read_is_caught_and_reported_once() {
    a_step_that_panics_is_caught_and_the_loop_goes_on("read").await;
}

#[tokio::test]
async fn a_panic_while_a_load_mutes_the_last_song_fails_the_new_one() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.look(shown(ID, true, 0)).await;
    assert!(!rig.muted());
    rig.events();
    rig.page.0.lock().unwrap().falls_over_in = Some("mute");
    rig.engine.load(&spotify(NEXT), Duration::ZERO).unwrap();

    // As `run` does with a command.
    let step = guard::caught(rig.driver.take_commands()).await;
    assert!(step.is_err());
    rig.driver.recover().await;

    let told = rig.events.lock().unwrap().clone();
    let [(generation, EngineEvent::Failed)] = told[..] else {
        panic!("one failure, not {told:?}");
    };
    assert!(
        rig.driver.handle().is_current(generation),
        "the new load is the one that failed"
    );
    assert!(!rig.open());
}

#[tokio::test]
async fn a_panic_between_the_guarded_steps_does_not_kill_the_driver() {
    let Rig {
        engine,
        driver,
        page,
        ..
    } = rig();
    let commands = engine.commands();
    let (_seen, responses) = mpsc::unbounded_channel();
    let running = tokio::spawn(driver.run(responses));
    commands.send(load_of(0, ID)).unwrap();
    until(|| page.0.lock().unwrap().calls.contains(&format!("open {ID}"))).await;

    // The close as the loop ends is in none of the steps.
    page.0.lock().unwrap().falls_over_in = Some("close");
    drop(commands);
    drop(engine);

    tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("the driver ends")
        .expect("it ends by itself, not by the panic");
}

#[tokio::test]
async fn an_abort_queued_behind_a_load_leaves_no_window() {
    let mut rig = rig();
    let commands = rig.driver_commands();
    commands
        .send(Command::Load {
            generation: 1,
            track: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            title: "Song".to_owned(),
            start: Duration::ZERO,
            at: Duration::ZERO,
        })
        .unwrap();
    commands.send(Command::Abort).unwrap();

    rig.settle().await;

    assert!(!rig.open());
}

const THIRD: &str = "1301WleyT98MSxVHPZCA6M";
const FOURTH: &str = "6rqhFgbbKwnb9MLmUQDhG6";
const FIFTH: &str = "3n3Ppam7vgaVa1iaRUc9Lp";

impl Rig {
    /// `millis` pass and the driver has its turn, the page showing what it did.
    async fn pass(&mut self, millis: u64) {
        self.clock.advance(Duration::from_millis(millis));
        self.driver.tick().await;
    }

    /// The pages asked for since the last call of this or [`Self::calls`].
    fn opened(&self) -> Vec<String> {
        let calls = self.calls().into_iter();
        calls
            .filter_map(|call| call.strip_prefix("open ").map(str::to_owned))
            .collect()
    }
}

/// A song is heard and, right after its press, another one is asked for.
async fn held_back() -> Rig {
    let mut rig = rig();
    rig.load(ID).await;
    rig.page.0.lock().unwrap().reading = Some(shown(ID, true, 0));
    rig.pass(100).await;
    assert!(!rig.muted());
    rig.calls();
    rig.events();
    rig.load(NEXT).await;
    rig
}

#[tokio::test]
async fn five_quick_presses_load_the_first_page_and_the_last() {
    let mut rig = rig();
    for id in [ID, NEXT, THIRD, FOURTH, FIFTH] {
        rig.load(id).await;
        rig.pass(100).await;
    }
    assert_eq!(rig.opened(), [ID]);

    rig.pass(299).await;
    assert_eq!(rig.opened(), Vec::<String>::new());
    rig.pass(1).await;
    assert_eq!(rig.opened(), [FIFTH]);
    rig.pass(1_000).await;
    assert_eq!(rig.opened(), Vec::<String>::new());
}

#[tokio::test]
async fn a_press_after_a_pause_is_loaded_at_once() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.pass(400).await;
    rig.calls();

    rig.load(NEXT).await;

    assert_eq!(rig.opened(), [NEXT]);
}

#[tokio::test]
async fn the_old_song_stops_at_once_on_a_press_that_is_held_back() {
    let rig = held_back().await;

    assert_eq!(rig.calls(), ["mute true", "leave"]);
    assert!(rig.open() && rig.muted());
    assert_eq!(rig.engine.position(), Duration::ZERO);
    assert_eq!(rig.engine.duration(), Duration::ZERO);
}

#[tokio::test]
async fn a_held_back_song_takes_the_window_that_is_open() {
    let mut rig = held_back().await;
    rig.calls();

    rig.pass(400).await;

    assert_eq!(
        rig.calls(),
        ["save memory".to_owned(), format!("open {NEXT}")]
    );
    assert!(rig.muted());
}

#[tokio::test]
async fn a_page_that_cannot_be_left_is_closed_and_the_held_back_song_gets_a_new_one() {
    let mut rig = rig();
    rig.load(ID).await;
    rig.page.0.lock().unwrap().refuses_leave = true;

    rig.load(NEXT).await;
    assert!(!rig.open());
    rig.calls();
    rig.pass(400).await;

    assert_eq!(
        rig.calls(),
        [format!("open {NEXT}"), "mute true".to_owned()]
    );
}

#[tokio::test]
async fn nothing_is_said_of_a_song_until_its_page_is_asked_for() {
    let mut rig = held_back().await;
    assert_eq!(*rig.events.lock().unwrap(), []);

    rig.pass(400).await;

    let told = rig.events.lock().unwrap().clone();
    assert!(matches!(told[..], [(_, EngineEvent::Opening)]), "{told:?}");
}

#[tokio::test]
async fn a_pause_keeps_a_held_back_page_unasked_until_play() {
    let mut rig = held_back().await;

    rig.engine.set_playing(false);
    rig.settle().await;
    rig.pass(60_000).await;
    assert_eq!(rig.opened(), Vec::<String>::new());
    rig.engine.set_playing(true);
    rig.settle().await;

    assert_eq!(rig.opened(), [NEXT]);
    // Its time to load counts from the asking, not from the press.
    rig.pass(500).await;
    assert_eq!(rig.events(), []);
    assert!(rig.open());
}

#[tokio::test]
async fn a_held_back_song_has_its_whole_time_to_load() {
    let mut rig = held_back().await;
    rig.pass(400).await;

    rig.pass(14_999).await;
    assert_eq!(rig.events(), []);
    rig.pass(1).await;

    assert_eq!(rig.events(), [EngineEvent::Failed]);
}

#[tokio::test]
async fn a_stop_drops_a_held_back_page() {
    for keep in [false, true] {
        let mut rig = held_back().await;
        rig.engine.keep_web(keep);
        rig.engine.stop();
        rig.settle().await;
        rig.pass(1_000).await;

        assert_eq!(rig.opened(), Vec::<String>::new(), "keep {keep}");
        assert_eq!(rig.open(), keep);
    }
}

#[tokio::test]
async fn an_abort_drops_a_held_back_page_and_says_it_failed() {
    let mut rig = held_back().await;

    rig.driver_commands().send(Command::Abort).unwrap();
    rig.settle().await;
    rig.pass(1_000).await;

    assert_eq!(rig.opened(), Vec::<String>::new());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    assert!(!rig.open());
}

#[tokio::test]
async fn a_page_the_engine_has_left_is_not_asked_for() {
    let mut rig = held_back().await;

    // The stop waits in the channel when the time comes.
    rig.engine.stop();
    rig.pass(1_000).await;

    assert_eq!(rig.opened(), Vec::<String>::new());
}

#[tokio::test]
async fn a_gate_stopped_meanwhile_drops_a_held_back_page() {
    let mut rig = held_back().await;
    rig.gate.stop(StopReason::Challenge);

    rig.pass(400).await;

    assert_eq!(rig.opened(), Vec::<String>::new());
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    assert!(!rig.open());
}

#[tokio::test]
async fn a_page_never_asked_for_is_not_a_start() {
    let mut rig = held_back().await;
    let before = rig.gate.starts();

    rig.engine.stop();

    assert_eq!(rig.gate.starts(), before);
}

#[tokio::test]
async fn neither_the_song_after_an_end_nor_a_press_right_after_it_waits() {
    let mut rig = rig();
    rig.load(ID).await;
    // All within the settle time of the press.
    for reading in [shown(ID, true, 3), shown(ID, true, 198), advert()] {
        if reading == advert() {
            rig.calls();
            let load = Command::Load {
                generation: 0,
                track: NEXT.to_owned(),
                title: "Song".to_owned(),
                start: Duration::ZERO,
                at: Duration::ZERO,
            };
            *rig.next.lock().unwrap() = Some((rig.driver_commands(), load));
        }
        rig.page.0.lock().unwrap().reading = Some(reading);
        rig.driver.tick().await;
    }
    assert_eq!(rig.opened(), [NEXT]);

    rig.load(THIRD).await;

    assert_eq!(rig.opened(), [THIRD]);
}

#[tokio::test]
async fn the_song_after_a_failed_one_does_not_wait() {
    let mut rig = rig();
    rig.load(ID).await;
    let mut broken = shown(ID, true, 0);
    broken
        .page
        .as_mut()
        .unwrap()
        .media
        .as_mut()
        .unwrap()
        .error_code = Some(3);
    rig.page.0.lock().unwrap().reading = Some(broken);
    rig.driver.tick().await;
    assert_eq!(rig.events(), [EngineEvent::Failed]);
    rig.calls();

    rig.load(NEXT).await;

    assert_eq!(rig.opened(), [NEXT]);
}

#[tokio::test]
async fn the_song_after_a_window_that_would_not_open_does_not_wait() {
    let mut rig = rig();
    rig.page.0.lock().unwrap().refuses_open = true;
    rig.load(ID).await;
    rig.page.0.lock().unwrap().refuses_open = false;
    rig.calls();

    rig.load(NEXT).await;

    assert_eq!(rig.opened(), [NEXT]);
}

/// The next window takes `millis` to open.
fn slow_window(rig: &Rig, millis: u64) {
    let clock = rig.clock.clone();
    rig.page.0.lock().unwrap().on_open = Some(Box::new(move || {
        clock.advance(Duration::from_millis(millis));
    }));
}

#[tokio::test]
async fn a_single_press_after_a_slow_window_is_not_delayed() {
    let mut rig = rig();
    slow_window(&rig, 1_500);
    rig.load(ID).await;
    rig.pass(200).await;
    rig.calls();

    rig.load(NEXT).await;

    assert_eq!(rig.opened(), [NEXT]);
}

/// The first song is pressed and its window is slow to open. Four more are
/// pressed meanwhile, `apart` milliseconds from each other, and `then` is done:
/// the driver gets to all of it once the window is open.
fn pressed_while_opening(rig: &mut Rig, apart: u64, then: fn(&mut WebEngine)) {
    rig.engine.load(&spotify(ID), Duration::ZERO).unwrap();
    rig.engine.set_playing(true);
    let (spare, ..) = web_engine(Arc::clone(&rig.gate), || false, || Duration::ZERO);
    let mut engine = std::mem::replace(&mut rig.engine, spare);
    let clock = rig.clock.clone();
    rig.page.0.lock().unwrap().on_open = Some(Box::new(move || {
        for id in [NEXT, THIRD, FOURTH, FIFTH] {
            clock.advance(Duration::from_millis(apart));
            engine.load(&spotify(id), Duration::ZERO).unwrap();
            engine.set_playing(true);
        }
        then(&mut engine);
        clock.advance(Duration::from_millis(2_500));
    }));
}

#[tokio::test]
async fn five_quick_presses_while_a_new_window_opens_load_two_pages() {
    let mut rig = rig();
    pressed_while_opening(&mut rig, 100, |_| {});
    rig.settle().await;
    assert_eq!(rig.opened(), [ID]);

    rig.pass(400).await;

    assert_eq!(rig.opened(), [FIFTH]);
}

#[tokio::test]
async fn a_song_already_left_when_the_driver_gets_to_it_is_not_asked_for() {
    let mut rig = rig();
    pressed_while_opening(&mut rig, 400, |_| {});

    rig.settle().await;

    assert_eq!(rig.opened(), [ID, FIFTH]);
    // Nothing is counted or said of the songs in between.
    assert_eq!(rig.gate.starts(), Some(1));
    let told = rig.events.lock().unwrap().clone();
    assert_eq!(told, [(1, EngineEvent::Opening), (5, EngineEvent::Opening)]);
}

#[tokio::test]
async fn a_stop_behind_songs_already_left_wins() {
    let mut rig = rig();
    pressed_while_opening(&mut rig, 400, |engine| engine.stop());

    rig.settle().await;
    rig.pass(1_000).await;

    assert_eq!(rig.opened(), [ID]);
    assert!(!rig.open());
}

#[tokio::test]
async fn the_song_after_one_whose_window_would_not_mute_does_not_wait() {
    // A new window refuses the mute, or the one that plays refuses a pause.
    for new in [true, false] {
        let mut rig = rig();
        if new {
            rig.page.0.lock().unwrap().refuses_mute = true;
            rig.load(ID).await;
        } else {
            rig.load(ID).await;
            rig.page.0.lock().unwrap().reading = Some(shown(ID, true, 0));
            rig.driver.tick().await;
            rig.page.0.lock().unwrap().refuses_mute = true;
            rig.engine.set_playing(false);
            rig.settle().await;
        }
        assert_eq!(rig.events().last(), Some(&EngineEvent::Failed), "new {new}");
        rig.page.0.lock().unwrap().refuses_mute = false;
        rig.calls();

        rig.load(NEXT).await;

        assert_eq!(rig.opened(), [NEXT], "new {new}");
    }
}

#[tokio::test]
async fn a_page_asked_for_while_the_next_song_is_loaded_is_still_counted() {
    let clock = FakeClock::at(1_700_000_000_000);
    let gate = Arc::new(Gate::open(MemoryGate::default(), clock, || {}));
    let asks: Arc<Mutex<Option<WebHandle>>> = Arc::default();
    let driver = Arc::clone(&asks);
    // The account is checked in the middle of a load: the driver's thread may
    // ask for the song before at that moment.
    let account = move || {
        if let Some(handle) = driver.lock().unwrap().take() {
            handle.asked(1);
        }
        true
    };
    let (mut engine, handle, _commands) = web_engine(Arc::clone(&gate), account, || Duration::ZERO);
    engine.load(&spotify(ID), Duration::ZERO).unwrap();
    *asks.lock().unwrap() = Some(handle);

    engine.load(&spotify(NEXT), Duration::ZERO).unwrap();

    assert_eq!(gate.starts(), Some(1));
}

/// The driver's own loop wakes for a held back page, on a paused clock.
#[tokio::test(start_paused = true)]
async fn the_loop_asks_for_a_held_back_page_when_the_presses_stop() {
    let gate = Arc::new(Gate::open(
        MemoryGate::default(),
        FakeClock::at(1_700_000_000_000),
        || {},
    ));
    let from = tokio::time::Instant::now();
    let (mut engine, handle, commands) = web_engine(gate, || true, move || from.elapsed());
    let page = FakePage::default();
    let driver = Driver::new(
        page.clone(),
        handle,
        commands,
        |_, _| {},
        move || from.elapsed(),
    );
    let (_seen, responses) = mpsc::unbounded_channel();
    tokio::spawn(driver.run(responses));
    let opened = || {
        let window = page.0.lock().unwrap();
        let calls = window.calls.iter();
        calls
            .filter_map(|call| call.strip_prefix("open ").map(str::to_owned))
            .collect::<Vec<_>>()
    };

    for id in [ID, NEXT] {
        engine.load(&spotify(id), Duration::ZERO).unwrap();
        engine.set_playing(true);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(opened(), [ID]);
    // 400 ms after the second press, to the millisecond.
    tokio::time::sleep(Duration::from_millis(299)).await;
    assert_eq!(opened(), [ID]);
    tokio::time::sleep(Duration::from_millis(2)).await;
    assert_eq!(opened(), [ID, NEXT]);
}
