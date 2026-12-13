//! Refills from the playing song to the Queue, over a real library on a clock
//! the test moves, a fake engine and fake sources.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio::task::yield_now;

use super::*;
use crate::audio::TrackLookup;
use crate::catalog::{Results, SearchKind, SourceKind, SourceRef, TrackRow};
use crate::library::testing::{memory, song};
use crate::queue::Repeat;
use crate::recs::RECENT_HISTORY;
use crate::secrets::fake::MemoryStore;
use crate::sources::youtube::testing::{
    FakeClock, FakeTransport, TempDir, music_page, signed_in_cookies,
};
use crate::sources::youtube::{Account, Response, Session, YouTube};

use super::super::super::tests::RecordingSink;

const MINUTE: Duration = Duration::from_secs(60);
const SKIPPED: Duration = Duration::from_secs(1);

struct Kept(Arc<Library>);

impl TrackLookup for Kept {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.track(id).unwrap()
    }
}

/// A song with one of five artists.
fn other(n: u128) -> Track {
    Track {
        artists: vec![format!("Artist {}", n % 5)],
        ..song(n)
    }
}

/// A service that answers each new seed with eight songs nobody has heard of,
/// and keeps its answers.
struct Fake {
    library: Arc<Library>,
    /// When each request was sent, and about which song.
    sent: Mutex<Vec<(u64, String)>>,
    kept: Mutex<HashMap<String, Vec<Track>>>,
    kept_threads: Mutex<Vec<thread::ThreadId>>,
    made: AtomicU32,
    /// Takes a permit for each answer.
    answers: Semaphore,
    failing: Mutex<Option<SourceError>>,
}

impl Fake {
    fn new(library: Arc<Library>) -> Self {
        Self {
            library,
            sent: Mutex::default(),
            kept: Mutex::default(),
            kept_threads: Mutex::default(),
            made: AtomicU32::new(1_000),
            answers: Semaphore::new(Semaphore::MAX_PERMITS),
            failing: Mutex::default(),
        }
    }

    fn sent(&self) -> usize {
        self.sent.lock().unwrap().len()
    }

    fn asked_about(&self) -> Vec<String> {
        let sent = self.sent.lock().unwrap();
        sent.iter().map(|(_, seed)| seed.clone()).collect()
    }

    fn keep(&self, seed: &str, songs: &[u128]) {
        let songs = songs.iter().copied().map(other).collect();
        self.kept.lock().unwrap().insert(seed.to_owned(), songs);
    }
}

impl Source for Fake {
    async fn search(
        &self,
        _: &str,
        _: SearchKind,
        _: usize,
        _: impl Fn() -> bool + Send + Sync,
    ) -> Result<Results, SourceError> {
        Err(SourceError::Unsupported)
    }

    async fn related(
        &self,
        reference: &SourceRef,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Vec<Track>, SourceError> {
        if let Some(songs) = self.kept_related(reference) {
            return Ok(songs);
        }
        if !wanted() {
            return Err(ServiceError::Gate(GateError::Superseded).into());
        }
        let now = self.library.now_ms();
        let seed = reference.id.clone();
        self.sent.lock().unwrap().push((now, seed.clone()));
        self.answers.acquire().await.unwrap().forget();
        if let Some(error) = *self.failing.lock().unwrap() {
            return Err(error);
        }
        let first = u128::from(self.made.fetch_add(8, Ordering::Relaxed));
        let songs: Vec<Track> = (first..first + 8).map(other).collect();
        self.kept.lock().unwrap().insert(seed, songs.clone());
        Ok(songs)
    }

    fn kept_related(&self, reference: &SourceRef) -> Option<Vec<Track>> {
        self.kept_threads
            .lock()
            .unwrap()
            .push(thread::current().id());
        if reference.kind != SourceKind::YouTube {
            return None;
        }
        self.kept.lock().unwrap().get(&reference.id).cloned()
    }
}

struct Rig {
    clock: FakeClock,
    library: Arc<Library>,
    youtube: Arc<Fake>,
    soundcloud: Arc<Fake>,
    player: PlayerHandle,
    sink: RecordingSink,
}

/// A library holding the songs 1 to `count`, and autoplay that picks from it.
fn rig(count: u128) -> Rig {
    let (library, clock) = memory();
    let library = Arc::new(library);
    for n in 1..=count {
        library.keep(&other(n)).unwrap();
    }
    let fake = || Arc::new(Fake::new(Arc::clone(&library)));
    let player = PlayerHandle::picking_from(
        Arc::clone(&library),
        Box::new(Kept(Arc::clone(&library))),
        clock.clone(),
    );
    Rig {
        youtube: fake(),
        soundcloud: fake(),
        clock,
        library,
        player,
        sink: RecordingSink::default(),
    }
}

impl Rig {
    fn services(&self) -> Services<Fake, Fake> {
        Services {
            youtube: Arc::clone(&self.youtube),
            soundcloud: Arc::clone(&self.soundcloud),
            grace: Duration::from_millis(30),
        }
    }

    /// Plays the songs `1..=count` from the first.
    fn play(&self, count: u128) {
        let ids = (1..=count).map(Uuid::from_u128).collect();
        self.player.play_list(&self.sink, ids, 0, None).unwrap();
        self.player.open_song();
    }

    /// Plays the song `n` as a list of its own.
    fn play_one(&self, n: u128) {
        let ids = vec![Uuid::from_u128(n)];
        self.player.play_list(&self.sink, ids, 0, None).unwrap();
        self.player.open_song();
    }

    fn next_after(&self, listened: Duration) {
        self.clock.advance(listened);
        self.player.next(&self.sink).unwrap();
        self.player.open_song();
    }

    /// What the watcher does after a change: whether a refill was due.
    async fn turn(&self) -> bool {
        let Some(due) = self.player.due_refill() else {
            return false;
        };
        self.fill(due).await;
        true
    }

    async fn fill(&self, due: Refill) {
        let (player, library) = (&self.player, &self.library);
        fill(&self.services(), player, library, due, &self.sink)
            .await
            .unwrap();
    }

    fn upcoming(&self) -> Vec<(u128, bool)> {
        let slice = self.player.queue_slice(0, 100);
        let items = slice.items.into_iter();
        items
            .map(|item| (item.track.id.as_u128(), item.autoplay))
            .collect()
    }

    /// The times at which anything was sent, in order, one for each refill.
    fn sent_at(&self) -> Vec<u64> {
        let mut at: Vec<u64> = [&self.youtube, &self.soundcloud]
            .iter()
            .flat_map(|fake| fake.sent.lock().unwrap().clone())
            .map(|(at, _)| at)
            .collect();
        at.sort_unstable();
        at.dedup();
        at
    }
}

#[tokio::test]
async fn a_short_list_goes_on_with_the_radio_of_its_last_song() {
    let rig = rig(2);
    rig.play(2);

    assert!(rig.turn().await);

    assert_eq!(rig.youtube.asked_about(), ["video000002"]);
    let upcoming = rig.upcoming();
    assert_eq!(upcoming[0], (2, false));
    assert!(upcoming.len() > 8, "{upcoming:?}");
    assert!(upcoming[1..].iter().all(|&(_, autoplay)| autoplay));
    assert!(upcoming.contains(&(1_000, true)));
}

#[tokio::test]
async fn a_kept_answer_is_used_without_a_request() {
    let rig = rig(2);
    rig.youtube.keep("video000002", &[50, 51]);
    rig.play(2);

    rig.turn().await;

    assert_eq!(rig.upcoming(), [(2, false), (50, true), (51, true)]);
    assert_eq!(rig.youtube.sent(), 0);
    // It took nothing off the pace: a new seed may still be asked about.
    rig.play(1);
    rig.turn().await;
    assert_eq!(rig.youtube.sent(), 1);
}

#[tokio::test]
async fn kept_radio_answers_are_read_on_a_blocking_thread() {
    let rig = rig(2);
    rig.youtube.keep("video000002", &[50, 51]);
    rig.play(2);
    let due = rig.player.due_refill().expect("refill due");
    let seed = rig.library.track(due.seed).unwrap().unwrap();
    let caller = thread::current().id();

    offered(&rig.services(), &rig.player, &rig.library, &seed, due)
        .await
        .unwrap();

    let worker = rig.youtube.kept_threads.lock().unwrap()[0];
    assert_ne!(worker, caller);
}

#[tokio::test]
async fn claiming_a_refill_does_not_block_the_async_worker() {
    let rig = rig(2);
    rig.play(2);
    let due = rig.player.due_refill().expect("refill due");
    let seed = rig.library.track(due.seed).unwrap().unwrap();
    let library = Arc::clone(&rig.library);
    let (ready, is_ready) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let holder = thread::spawn(move || {
        let _busy = library.hold();
        ready.send(()).unwrap();
        let _ = wait.recv();
    });
    is_ready.recv_timeout(Duration::from_secs(1)).unwrap();

    let awake = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let pulse = Arc::clone(&awake);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(5)).await;
        pulse.store(true, Ordering::SeqCst);
    });
    let pulse = Arc::clone(&awake);
    let (observed, before_release) = std::sync::mpsc::channel();
    let watcher = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        let _ = observed.send(pulse.load(Ordering::SeqCst));
        let _ = release.send(());
    });

    let result = offered(&rig.services(), &rig.player, &rig.library, &seed, due).await;

    watcher.join().unwrap();
    holder.join().unwrap();
    assert!(before_release.recv().unwrap());
    assert!(!result.unwrap().0.youtube.is_empty());
}

#[tokio::test]
async fn a_cached_answer_gives_the_other_service_only_grace_to_answer() {
    let rig = rig(2);
    let mut seed = other(2);
    seed.sources.push(SourceRef {
        kind: SourceKind::SoundCloud,
        id: "sc-seed-2".to_owned(),
    });
    rig.library.keep(&seed).unwrap();
    rig.youtube.keep("video000002", &[50, 51]);
    rig.soundcloud
        .answers
        .forget_permits(Semaphore::MAX_PERMITS);
    rig.play(2);
    let due = rig.player.due_refill().expect("refill due");

    let completed = tokio::time::timeout(Duration::from_millis(500), rig.fill(due)).await;

    assert!(
        completed.is_ok(),
        "a cached answer should bound the other ask"
    );
    assert!(rig.upcoming().iter().any(|&(id, _)| id == 50));
}

#[tokio::test]
async fn refills_that_send_are_ten_minutes_apart() {
    let rig = rig(3);
    rig.play(1);
    rig.turn().await;
    assert_eq!(rig.youtube.sent(), 1);

    rig.clock.advance(9 * MINUTE);
    rig.play(2);
    assert!(rig.turn().await);
    assert_eq!(rig.youtube.sent(), 1, "too soon");

    rig.clock.advance(MINUTE);
    rig.play(3);
    rig.turn().await;
    assert_eq!(rig.youtube.sent(), 2);
}

#[tokio::test]
async fn a_long_run_with_rapid_skipping_stays_within_the_pace() {
    let rig = rig(60);
    let ticket = rig.player.claim_radio();
    rig.player
        .start_radio(&rig.sink, ticket, Uuid::from_u128(1), Uuid::from_u128(1))
        .unwrap();
    rig.player.open_song();
    rig.player.end_radio(ticket);
    let started = rig.library.now_ms();

    // Songs heard, with a burst of skips between, for well over an hour.
    for round in 0..12 {
        for _ in 0..12 {
            rig.next_after(Duration::from_secs(50));
            rig.turn().await;
        }
        let before = rig.sent_at().len();
        for _ in 0..25 {
            rig.next_after(SKIPPED);
            rig.turn().await;
        }
        assert!(rig.sent_at().len() <= before + 1, "round {round}");
    }

    let sent = rig.sent_at();
    let lasted = rig.library.now_ms() - started;
    assert!(sent.len() > 5, "the radio went on: {sent:?}");
    assert!(sent.len() as u64 <= lasted / 600_000 + 1, "{sent:?}");
    assert!(sent.windows(2).all(|pair| pair[1] - pair[0] >= 600_000));
}

#[tokio::test]
async fn the_rules_hold_across_refills() {
    let rig = rig(60);
    rig.play(1);
    let mut played = vec![1];

    for _ in 0..80 {
        rig.turn().await;
        let upcoming = rig.upcoming();
        let mut queued: HashSet<u128> = upcoming.iter().map(|&(n, _)| n).collect();
        assert_eq!(queued.len(), upcoming.len(), "twice: {upcoming:?}");
        let current = rig.player.state().current.unwrap().track.id.as_u128();
        assert!(queued.insert(current), "the current song again");
        // Never a third in a row by one artist, history included.
        let line: Vec<u128> = played
            .iter()
            .copied()
            .chain(upcoming.iter().map(|&(n, _)| n))
            .collect();
        for three in line.windows(3) {
            let artist = three[0] % 5;
            assert!(three.iter().any(|n| n % 5 != artist), "{three:?}");
        }
        rig.next_after(4 * MINUTE);
        played.push(rig.player.state().current.unwrap().track.id.as_u128());
    }

    // No song comes back while it is among the latest ones played.
    for recent in played.windows(RECENT_HISTORY) {
        let once: HashSet<&u128> = recent.iter().collect();
        assert_eq!(once.len(), recent.len(), "early again: {recent:?}");
    }
    assert!(rig.youtube.sent() >= 1);
}

#[tokio::test]
async fn a_late_answer_for_a_replaced_queue_changes_nothing() {
    let rig = rig(3);
    rig.youtube.answers.forget_permits(Semaphore::MAX_PERMITS);
    rig.play(1);
    let due = rig.player.due_refill().unwrap();

    let ((), (queue, state)) = tokio::join!(rig.fill(due), async {
        while rig.youtube.sent() == 0 {
            yield_now().await;
        }
        rig.play(3);
        let before = (rig.upcoming(), rig.player.state());
        rig.youtube.answers.add_permits(1);
        before
    });

    assert_eq!((rig.upcoming(), rig.player.state()), (queue, state));
    assert_eq!(rig.library.track(Uuid::from_u128(1_000)).unwrap(), None);
}

#[tokio::test]
async fn a_refill_no_longer_wanted_before_its_turn_sends_nothing() {
    type Change = fn(&Rig);
    let changes: [(&str, Change); 3] = [
        ("paused", |rig| {
            rig.player.toggle(&rig.sink).unwrap();
        }),
        ("repeat", |rig| {
            rig.player.set_repeat(Repeat::All);
        }),
        ("replaced", |rig| rig.play(3)),
    ];
    for (name, change) in changes {
        let rig = rig(3);
        rig.play(1);
        let due = rig.player.due_refill().unwrap();

        change(&rig);
        let before = rig.upcoming();
        rig.fill(due).await;

        assert_eq!(rig.youtube.sent(), 0, "{name}");
        assert_eq!(rig.upcoming(), before, "{name}");
    }
}

#[tokio::test]
async fn a_service_that_fails_is_left_to_autoplay_and_not_asked_again() {
    let rig = rig(4);
    let limited = ServiceError::RateLimited.into();
    *rig.youtube.failing.lock().unwrap() = Some(limited);
    rig.play(1);

    rig.turn().await;

    assert!(rig.upcoming().is_empty());
    for _ in 0..5 {
        rig.next_after(MINUTE);
        let state = rig.player.state();
        assert!(state.current.unwrap().autoplay, "autoplay goes on");
        rig.turn().await;
    }
    assert_eq!(rig.youtube.sent(), 1);
}

#[tokio::test]
async fn a_cooling_or_paused_gate_is_sent_nothing_and_playback_goes_on() {
    for reply in [429, 403] {
        let rig = rig(4);
        let dir = TempDir::new();
        let transport = FakeTransport::default();
        let youtube = Arc::new(YouTube::new(
            Account::new(MemoryStore::default()),
            transport.clone(),
            rig.clock.clone(),
            dir.path().join("youtube-gate.json"),
            |_| {},
        ));
        let session = Session::capture(music_page(), signed_in_cookies()).unwrap();
        let attempt = youtube.account().begin_login();
        youtube.complete_login(attempt, &session, |_| {}).unwrap();
        youtube.keep_radios_in(Arc::clone(&rig.library));
        transport.answer(Ok(Response {
            status: reply,
            retry_after: Some("7200".to_owned()),
            ..Response::default()
        }));
        let services = Services {
            youtube,
            soundcloud: Arc::clone(&rig.soundcloud),
            grace: Duration::from_millis(30),
        };
        rig.play(1);

        for _ in 0..6 {
            if let Some(due) = rig.player.due_refill() {
                fill(&services, &rig.player, &rig.library, due, &rig.sink)
                    .await
                    .unwrap();
            }
            rig.next_after(11 * MINUTE);
            assert!(rig.player.state().current.unwrap().autoplay, "{reply}");
        }

        assert_eq!(transport.sent(), 1, "{reply}");
    }
}

#[tokio::test]
async fn the_watcher_refills_after_a_change() {
    let rig = rig(2);
    rig.youtube.keep("video000002", &[50]);
    rig.play(2);
    let wake = Arc::new(Notify::new());
    wake.notify_one();

    tokio::select! {
        () = watch(
            rig.services(),
            rig.player.clone(),
            Arc::clone(&rig.library),
            Arc::clone(&wake),
            RecordingSink::default(),
        ) => unreachable!("it goes on for good"),
        () = async {
            while rig.upcoming().len() < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        } => {}
    }

    assert_eq!(rig.upcoming(), [(2, false), (50, true)]);
}

/// Whether each of `songs` waits in the Queue, and none of `others`.
fn assert_waiting(rig: &Rig, songs: std::ops::Range<u128>, others: std::ops::Range<u128>) {
    let upcoming: HashSet<u128> = rig.upcoming().iter().map(|&(n, _)| n).collect();
    assert!(songs.clone().all(|n| upcoming.contains(&n)), "{upcoming:?}");
    assert!(
        !others.clone().any(|n| upcoming.contains(&n)),
        "{upcoming:?}"
    );
}

#[tokio::test]
async fn two_songs_in_a_row_queue_the_songs_of_each_ones_radio() {
    let rig = rig(60);
    rig.play_one(1);
    rig.turn().await;
    assert_waiting(&rig, 1_000..1_008, 1_008..1_016);

    rig.clock.advance(MINUTE);
    rig.play_one(2);
    rig.turn().await;

    assert_eq!(rig.youtube.asked_about(), ["video000001", "video000002"]);
    assert_waiting(&rig, 1_008..1_016, 1_000..1_008);
}

#[tokio::test]
async fn radio_songs_take_the_place_of_library_picks_not_yet_reached() {
    let rig = rig(60);
    rig.youtube.answers.forget_permits(Semaphore::MAX_PERMITS);
    rig.play_one(1);
    let due = rig.player.due_refill().expect("refill due");

    let ((), reached) = tokio::join!(rig.fill(due), async {
        while rig.youtube.sent() == 0 {
            yield_now().await;
        }
        // The song ends before the answer: a library pick plays meanwhile.
        rig.next_after(MINUTE);
        assert!(!rig.upcoming().is_empty(), "more picks wait behind it");
        let reached = rig.player.state().current;
        assert!(rig.player.state().can_next, "playback does not stop");
        rig.youtube.answers.add_permits(1);
        reached
    });

    assert_eq!(rig.player.state().current, reached);
    let upcoming = rig.upcoming();
    let waiting: HashSet<u128> = upcoming.iter().map(|&(n, _)| n).collect();
    assert_eq!(waiting, (1_000..1_008).collect(), "{upcoming:?}");
}

#[tokio::test]
async fn a_seeded_refill_queues_no_unrelated_favourite() {
    let rig = rig(20);
    // Of the artist of the song 1, and of two others.
    for n in [11, 10, 12] {
        rig.library.like(&other(n)).unwrap();
    }
    rig.youtube.keep("video000001", &[50, 52]);
    rig.play_one(1);

    rig.turn().await;

    let upcoming: HashSet<u128> = rig.upcoming().iter().map(|&(n, _)| n).collect();
    assert_eq!(upcoming, HashSet::from([50, 52, 11]));
}

/// The song `n`, which SoundCloud has too.
fn on_both(n: u128) -> Track {
    let mut track = other(n);
    track.sources.push(SourceRef {
        kind: SourceKind::SoundCloud,
        id: n.to_string(),
    });
    track
}

impl Rig {
    /// What the watcher does after a change, giving how long it is to wait.
    async fn attempt(&self) -> Option<Duration> {
        let due = self.player.due_refill().expect("refill due");
        let (player, library) = (&self.player, &self.library);
        fill(&self.services(), player, library, due, &self.sink)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn two_quick_plays_send_each_service_one_request_until_the_minute_is_over() {
    let rig = rig(20);
    for n in [1, 2] {
        rig.library.keep(&on_both(n)).unwrap();
    }
    rig.play_one(1);
    assert_eq!(rig.attempt().await, None);

    rig.clock.advance(Duration::from_secs(1));
    rig.play_one(2);
    let due = rig.player.due_refill().expect("refill due");
    let (player, library) = (&rig.player, &rig.library);
    let wait = fill(&rig.services(), player, library, due, &rig.sink)
        .await
        .unwrap();

    assert_eq!(wait, Some(Duration::from_secs(59)));
    assert_eq!((rig.youtube.sent(), rig.soundcloud.sent()), (1, 1));
    assert!(rig.player.state().can_next, "the library fills in");
    assert!(!rig.turn().await, "asked once until the wait is over");

    rig.clock.advance(Duration::from_secs(59));
    rig.player.reopen_refill(due.ticket);
    assert_eq!(rig.attempt().await, None);

    assert_eq!((rig.youtube.sent(), rig.soundcloud.sent()), (2, 2));
}

#[tokio::test]
async fn a_chosen_song_holds_back_the_refills_that_keep_a_queue_going() {
    let rig = rig(20);
    rig.clock.advance(20 * MINUTE);
    rig.play_one(1);
    rig.turn().await;

    rig.clock.advance(9 * MINUTE);
    // A list whose last song is not the one playing.
    rig.play(2);
    rig.turn().await;

    assert_eq!(rig.youtube.sent(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_song_the_pace_held_back_is_asked_about_once_it_may() {
    let rig = rig(20);
    rig.play_one(1);
    rig.turn().await;
    // All but 200 ms of the minute passes.
    rig.clock.advance(Duration::from_millis(59_800));
    rig.play_one(2);
    let wake = Arc::new(Notify::new());
    wake.notify_one();

    tokio::select! {
        () = watch(
            rig.services(),
            rig.player.clone(),
            Arc::clone(&rig.library),
            Arc::clone(&wake),
            RecordingSink::default(),
        ) => unreachable!("it goes on for good"),
        () = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            rig.clock.advance(Duration::from_millis(200));
            while rig.youtube.sent() < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        } => {}
    }

    assert_eq!(rig.youtube.asked_about(), ["video000001", "video000002"]);
}

#[tokio::test(start_paused = true)]
async fn a_retry_that_waits_leaves_a_cleared_queue_empty() {
    let rig = rig(20);
    rig.play_one(1);
    rig.turn().await;
    // All but 200 ms of the minute passes.
    rig.clock.advance(Duration::from_millis(59_800));
    rig.play_one(2);
    let wake = Arc::new(Notify::new());
    wake.notify_one();

    tokio::select! {
        () = watch(
            rig.services(),
            rig.player.clone(),
            Arc::clone(&rig.library),
            Arc::clone(&wake),
            RecordingSink::default(),
        ) => unreachable!("it goes on for good"),
        () = async {
            // The retry is waiting when the user clears the Queue.
            tokio::time::sleep(Duration::from_millis(50)).await;
            rig.player.clear_queue(&rig.sink).unwrap();
            rig.clock.advance(Duration::from_millis(200));
            tokio::time::sleep(Duration::from_millis(400)).await;
        } => {}
    }

    assert_eq!(rig.youtube.asked_about(), ["video000001"]);
    assert_eq!(rig.upcoming(), []);
}

#[tokio::test]
async fn a_song_played_by_itself_is_queued_and_followed_by_its_radio() {
    let rig = rig(20);
    let track = other(3);
    let press = rig.player.claim_press();
    let source = track.sources[0].clone();
    let row = TrackRow::from(&track);
    let pending = rig.player.begin_stream(&rig.sink, press, source, row);
    rig.player.open_stream(&pending.unwrap().unwrap());

    rig.player
        .follow_alone(&rig.sink, &rig.library, &track, press);
    rig.turn().await;

    assert_eq!(rig.youtube.asked_about(), ["video000003"]);
    assert!(rig.upcoming().contains(&(1_000, true)));
    assert!(!rig.player.state().current.unwrap().alone);
}

#[tokio::test]
async fn a_replaced_song_played_by_itself_is_not_queued() {
    let rig = rig(20);
    let track = other(3);
    let press = rig.player.claim_press();
    rig.play(2);
    let before = rig.upcoming();

    rig.player
        .follow_alone(&rig.sink, &rig.library, &track, press);

    assert_eq!(rig.upcoming(), before);
}
