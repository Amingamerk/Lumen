//! The end of a song: the next stream handed to the engine before its turn, and
//! what a pause during loading leaves behind. The watcher's own loop over a fake
//! resolver and a fake engine. Nothing here contacts YouTube.

use std::time::Duration;

use uuid::Uuid;

use super::super::lock;
use super::ahead_tests::*;
use crate::audio::{EngineEvent, FakeTracks, Media, Placement, PlaybackStatus};
use crate::queue::Repeat;
use crate::resolver::{ResolveError, StreamInfo};

/// Where a song of 200 seconds is within its last 15.
const NEAR: Duration = Duration::from_secs(186);
const END: Duration = Duration::from_secs(200);

#[tokio::test]
async fn a_pause_during_loading_and_a_failure_worth_a_retry_leaves_loading() {
    let rig = rig();
    rig.resolver.answer(Err(ResolveError::TimedOut));
    rig.resolver.answer(Ok(stream()));

    rig.watching(async {
        let list = FakeTracks::ids(1);
        rig.act(|p| p.play_list(list, 0).unwrap()).await;
        rig.act(|p| p.toggle_play()).await;
        rig.current_resolves().await;
        assert_eq!(status(&rig), PlaybackStatus::Paused);

        rig.act(|p| p.toggle_play()).await;
        // It is being tried again, and says so.
        assert_eq!(status(&rig), PlaybackStatus::Reconnecting);
        rig.pass(2 * SECOND).await;
        rig.current_arrives().await;

        assert_eq!(status(&rig), PlaybackStatus::Playing);
        assert_eq!(rig.asked(), ["v1", "v1"]);
    })
    .await;
}

#[tokio::test]
async fn the_next_stream_is_handed_over_only_in_the_last_seconds() {
    let rig = rig();
    answer_by_video(&rig, &[1, 2, 3, 2]);

    rig.watching(async {
        rig.start(4).await;
        rig.reach(100 * SECOND).await;
        assert_eq!(rig.engine.fake().next, None);
        assert_eq!(rig.asked(), ["v1", "v2", "v3"]);

        rig.reach(NEAR).await;

        // Only the one that plays next.
        assert_eq!(rig.engine.fake().next, Some(media(2)));
        assert_eq!(rig.asked(), ["v1", "v2", "v3", "v2"]);
        rig.pass(SECOND).await;
        assert_eq!(rig.engine.fake().handed, [media(2)]);
        assert_eq!(rig.engine.fake().loads.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn the_watcher_wakes_as_the_last_seconds_begin() {
    let rig = rig();
    rig.answer_all();

    rig.watching(async {
        rig.start(3).await;
        rig.engine.fake().position = 183 * SECOND;
        rig.act(|p| p.on_engine_event(EngineEvent::Progress)).await;

        assert_eq!(lock(&rig.player).recovery_wake(), Some(2 * SECOND));
    })
    .await;
}

#[tokio::test]
async fn a_paused_song_hands_nothing_over() {
    let rig = rig();
    rig.answer_all();

    rig.watching(async {
        rig.start(3).await;
        rig.act(|p| p.toggle_play()).await;

        rig.reach(NEAR).await;

        assert_eq!(rig.engine.fake().next, None);
    })
    .await;
}

#[tokio::test]
async fn a_natural_end_goes_on_to_the_handed_stream() {
    let rig = rig();
    rig.answer_all();

    rig.watching(async {
        rig.start(3).await;
        rig.reach(NEAR).await;
        let asked = rig.asked().len();

        rig.end_at(END).await;

        // Nothing was loaded or asked for: the engine is on it already.
        assert_eq!(rig.engine.fake().loads.len(), 1);
        assert_eq!(rig.waiting(), 0);
        assert_eq!(rig.asked().len(), asked);
        assert_eq!(current(&rig), "Track 2");
        assert!(rig.engine.fake().playing);

        rig.open().await;
        assert_eq!(status(&rig), PlaybackStatus::Playing);
        assert_eq!(lock(&rig.player).state().position_ms, 0);
        assert_eq!(lock(&rig.player).state().history, 1);
    })
    .await;
}

#[tokio::test]
async fn a_followed_stream_that_fails_is_resolved_again() {
    let rig = rig();
    rig.answer_all();

    rig.watching(async {
        rig.start(2).await;
        rig.reach(NEAR).await;
        rig.end_at(END).await;
        rig.open().await;

        rig.act(|p| p.on_engine_event(EngineEvent::Failed)).await;

        assert_eq!(status(&rig), PlaybackStatus::Reconnecting);
        rig.pass(2 * SECOND).await;
        rig.current_arrives().await;
        assert_eq!(status(&rig), PlaybackStatus::Playing);
        assert_eq!(rig.resolver.forgotten().len(), 1);
    })
    .await;
}

#[tokio::test]
async fn an_end_that_came_early_does_not_go_on() {
    let rig = rig();
    rig.answer_all();

    rig.watching(async {
        rig.start(2).await;
        rig.reach(NEAR).await;

        rig.end_at(NEAR).await;

        assert_eq!(current(&rig), "Track 1");
        assert_eq!(status(&rig), PlaybackStatus::Reconnecting);
        assert_eq!(rig.engine.fake().next, None);
    })
    .await;
}

#[tokio::test]
async fn an_engine_that_holds_nothing_loads_the_next_song_as_usual() {
    let rig = rig();
    rig.answer_all();
    rig.engine.fake().refuses_next = true;

    rig.watching(async {
        rig.start(3).await;
        rig.reach(NEAR).await;
        let asked = rig.asked().len();
        // A refusal is not asked about again and again.
        rig.pass(SECOND).await;
        rig.pass(SECOND).await;
        assert_eq!(rig.asked().len(), asked);

        rig.end_at(END).await;
        rig.current_arrives().await;

        assert_eq!(rig.engine.fake().loads.len(), 2);
        assert_eq!(current(&rig), "Track 2");
    })
    .await;
}

/// When shuffle is turned on, if at all.
#[derive(Clone, Copy, PartialEq)]
enum Shuffle {
    Off,
    FromTheStart,
    AtTheLastEntry,
}

/// Plays the last entry of a repeating Queue of three to its end, and expects
/// the engine to go on to the first entry of the next pass.
async fn goes_round(shuffle: Shuffle) {
    let rig = rig();
    rig.answer_all();
    rig.answer_all();

    rig.watching(async {
        let from_the_start = shuffle == Shuffle::FromTheStart;
        rig.act(|p| {
            p.set_repeat(Repeat::All);
            p.set_shuffle(from_the_start);
        })
        .await;
        rig.start(3).await;
        for _ in 0..2 {
            rig.act(|p| p.next_track()).await;
            rig.current_arrives().await;
        }
        if shuffle == Shuffle::AtTheLastEntry {
            rig.act(|p| p.set_shuffle(true)).await;
        }
        assert_eq!(lock(&rig.player).state().upcoming, 0);
        let asked = rig.asked().len();
        rig.reach(NEAR).await;
        // The one request is for what is handed over.
        assert_eq!(rig.asked().len(), asked + 1);
        let next = rig.asked()[asked].replace('v', "Track ");
        assert!(rig.engine.fake().next.is_some());
        let loads = rig.engine.fake().loads.len();

        rig.end_at(END).await;

        assert_eq!(rig.engine.fake().loads.len(), loads);
        assert_eq!(rig.waiting(), 0);
        assert_eq!(current(&rig), next);
        let state = lock(&rig.player).state();
        assert_eq!((state.history, state.upcoming), (0, 2));
        rig.open().await;
        assert_eq!(status(&rig), PlaybackStatus::Playing);
    })
    .await;
}

#[tokio::test]
async fn a_repeating_queue_goes_on_into_its_next_pass() {
    goes_round(Shuffle::Off).await;
}

#[tokio::test]
async fn a_shuffled_repeating_queue_goes_on_into_its_next_pass() {
    goes_round(Shuffle::FromTheStart).await;
    goes_round(Shuffle::AtTheLastEntry).await;
}

/// Hands Track 2 over, then does `change`, and expects it dropped at once.
async fn dropped_by(change: impl FnOnce(&mut crate::ipc::player::AppPlayer)) {
    let rig = rig();
    rig.answer_all();

    rig.watching(async {
        rig.start(4).await;
        rig.reach(NEAR).await;
        assert!(rig.engine.fake().next.is_some());
        let engine = rig.engine.clone();

        rig.act(|p| {
            change(p);
            assert_eq!(engine.fake().next, None);
        })
        .await;
    })
    .await;
}

/// The key of the `n`th entry to come, from 0.
fn key(player: &crate::ipc::player::AppPlayer, n: usize) -> u32 {
    player.queue_slice(0, 10).items[n].key
}

#[tokio::test]
async fn a_song_queued_next_drops_the_handed_stream() {
    dropped_by(|p| {
        p.enqueue(Uuid::from_u128(5), Placement::Next).unwrap();
    })
    .await;
}

#[tokio::test]
async fn any_other_queue_edit_drops_the_handed_stream() {
    dropped_by(|p| {
        p.enqueue(Uuid::from_u128(5), Placement::Last).unwrap();
    })
    .await;
    dropped_by(|p| {
        let last = key(p, 2);
        p.remove_queue_entry(last).unwrap();
    })
    .await;
    dropped_by(|p| {
        let (first, last) = (key(p, 0), key(p, 2));
        p.move_queue_entry(last, Some(first)).unwrap();
    })
    .await;
    dropped_by(|p| {
        p.clear_queue();
    })
    .await;
}

#[tokio::test]
async fn skips_drop_the_handed_stream() {
    dropped_by(|p| {
        p.next_track();
    })
    .await;
    dropped_by(|p| {
        p.previous_track();
    })
    .await;
}

#[tokio::test]
async fn shuffle_and_repeat_drop_the_handed_stream() {
    dropped_by(|p| {
        p.toggle_shuffle();
    })
    .await;
    dropped_by(|p| {
        p.set_repeat(Repeat::One);
    })
    .await;
}

#[tokio::test]
async fn a_seek_out_of_the_last_seconds_drops_the_handed_stream() {
    dropped_by(|p| {
        p.seek(60_000);
    })
    .await;
}

#[tokio::test]
async fn a_pause_or_a_seek_within_the_last_seconds_keeps_the_handed_stream() {
    let rig = rig();
    rig.answer_all();

    rig.watching(async {
        rig.start(3).await;
        rig.reach(NEAR).await;

        rig.act(|p| p.seek(190_000)).await;
        rig.act(|p| p.toggle_play()).await;
        rig.act(|p| p.set_volume(10)).await;

        assert!(rig.engine.fake().next.is_some());
        assert_eq!(rig.engine.fake().handed.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn the_new_next_entry_is_handed_over_after_a_change() {
    let rig = rig();
    answer_by_video(&rig, &[1, 2, 3, 2, 5, 5]);

    rig.watching(async {
        rig.start(3).await;
        rig.reach(NEAR).await;

        rig.act(|p| p.enqueue(Uuid::from_u128(5), Placement::Next).unwrap())
            .await;
        rig.pass(SECOND).await;

        assert_eq!(rig.engine.fake().next, Some(media(5)));
    })
    .await;
}

#[tokio::test]
async fn an_answer_that_comes_after_a_change_is_not_handed_over() {
    let rig = rig();
    answer_by_video(&rig, &[1, 2, 3]);
    let late = rig.resolver.answer_later();

    rig.watching(async {
        rig.start(3).await;
        rig.reach(NEAR).await;

        rig.act(|p| p.set_repeat(Repeat::One)).await;
        // The wait for it may have been given up already.
        let _ = late.send(Ok(info(2)));
        rig.settle().await;

        assert!(rig.engine.fake().handed.is_empty());
    })
    .await;
}

#[tokio::test]
async fn a_paused_gate_drops_the_handed_stream() {
    let rig = rig();
    rig.answer_all();

    rig.watching(async {
        rig.start(3).await;
        rig.reach(NEAR).await;

        for _ in 0..3 {
            rig.youtube.count_failure();
        }
        rig.settle().await;

        assert_eq!(rig.engine.fake().next, None);
        rig.pass(SECOND).await;
        assert_eq!(rig.engine.fake().next, None);
    })
    .await;
}

#[tokio::test]
async fn another_login_drops_the_handed_stream_and_asks_again() {
    let rig = rig();
    rig.answer_all();

    rig.watching(async {
        rig.start(3).await;
        rig.reach(NEAR).await;

        sign_in(&rig.youtube);
        rig.pass(SECOND).await;

        // Dropped, and handed over again as the new session resolved it.
        assert_eq!(rig.engine.fake().handed.len(), 2);
    })
    .await;
}

#[tokio::test]
async fn a_handed_stream_that_expired_is_dropped() {
    let rig = rig();
    answer_by_video(&rig, &[1]);
    // Good for just over the ten minutes a stream needs to be reused.
    let short = StreamInfo::fake(&url(2), NOW_MS / 1_000 + 700);
    rig.resolver.answer(Ok(short.clone()));
    rig.resolver.answer(Ok(info(3)));
    rig.resolver.answer(Ok(short));

    rig.watching(async {
        rig.start(3).await;
        rig.reach(NEAR).await;
        assert!(rig.engine.fake().next.is_some());
        rig.act(|p| p.toggle_play()).await;

        rig.clock.advance(800 * SECOND);
        rig.act(|p| p.set_volume(10)).await;

        assert_eq!(rig.engine.fake().next, None);
    })
    .await;
}

#[tokio::test]
async fn the_next_song_is_handed_over_with_no_run() {
    let (rig, ytdlp, _jars) = real();

    rig.watching(async {
        // Two entries, so the gate's spacing stays short of a stall.
        rig.start(2).await;
        let runs = ytdlp.run_count();

        // The song has played on, so it does not count as stalled.
        rig.engine.fake().position = NEAR;
        rig.act(|p| p.on_engine_event(EngineEvent::Progress)).await;
        rig.pass(SECOND).await;

        assert!(matches!(rig.engine.fake().next, Some(Media::Stream { .. })));
        assert_eq!(ytdlp.run_count(), runs);
    })
    .await;
}

fn url(n: u128) -> String {
    format!("https://a.googlevideo.com/v{n}")
}

/// Six hours of stream for Track `n`.
fn info(n: u128) -> StreamInfo {
    StreamInfo::fake(&url(n), NOW_MS / 1_000 + 21_600)
}

fn media(n: u128) -> Media {
    info(n).media()
}

/// Answers the next resolves with the streams of these Tracks, in order.
fn answer_by_video(rig: &Rig, tracks: &[u128]) {
    for &n in tracks {
        rig.resolver.answer(Ok(info(n)));
    }
}

fn status(rig: &Rig) -> PlaybackStatus {
    lock(&rig.player).state().status
}

fn current(rig: &Rig) -> String {
    lock(&rig.player).state().current.unwrap().track.title
}

impl<R: crate::resolver::Resolver> Rig<R> {
    /// The song comes to `position`, and the watcher looks.
    async fn reach(&self, position: Duration) {
        self.engine.fake().position = position;
        self.pass(SECOND).await;
    }

    /// The engine says the song ended at `position`.
    async fn end_at(&self, position: Duration) {
        self.engine.fake().position = position;
        self.act(|p| p.on_engine_event(EngineEvent::Ended)).await;
    }
}
