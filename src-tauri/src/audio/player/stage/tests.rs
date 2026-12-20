//! The loading stage through each way a song gets to sound.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::audio::{FakeEngine, LoadingStage::*};
use crate::recs::StaticRecommender;
use crate::sources::youtube::testing::FakeClock;

const NOW_MS: u64 = 1_700_000_000_000;
const READY_AT_MS: u64 = NOW_MS + 6_000;

fn stream() -> Media {
    Media::Stream {
        url: "https://a.googlevideo.com/x".to_owned(),
        headers: Vec::new(),
        expires_at: None,
    }
}

fn player() -> (Player<FakeEngine>, FakeClock) {
    let clock = FakeClock::at(NOW_MS);
    let recommender = Box::new(StaticRecommender::new(Arc::default()));
    let player = Player::new(FakeEngine::default(), recommender).with_clock(clock.clone());
    (player, clock)
}

fn resolving() -> (Player<FakeEngine>, FakeClock, u32) {
    let (mut player, clock) = player();
    let source = SourceRef::youtube("dQw4w9WgXcQ");
    let row = TrackRow::untagged("Paper".to_owned());
    let (key, _) = player.begin_stream(source, row);
    (player, clock, key)
}

fn stage(player: &Player<FakeEngine>) -> Option<LoadingStage> {
    player.state().loading_stage
}

#[test]
fn a_song_goes_from_resolving_over_waiting_and_opening_to_no_stage() {
    let (mut player, _, key) = resolving();
    assert_eq!(stage(&player), Some(Resolving));
    let before = player.state().revision;

    let waiting = player.stream_waits(key, READY_AT_MS).unwrap();

    let ready_at_ms = READY_AT_MS;
    assert_eq!(waiting.loading_stage, Some(Waiting { ready_at_ms }));
    assert!(waiting.revision > before);
    let opening = player.finish_stream(key, Ok(stream())).unwrap();
    assert_eq!(opening.loading_stage, Some(Opening));
    player.on_engine_event(EngineEvent::Loaded);
    assert_eq!(player.state().status, PlaybackStatus::Playing);
    assert_eq!(stage(&player), None);
}

#[test]
fn idle_paused_failed_and_ended_songs_have_no_stage() {
    let (idle, _) = player();
    assert_eq!(stage(&idle), None);

    let (mut paused, _, _) = resolving();
    paused.toggle_play();
    assert_eq!(paused.state().status, PlaybackStatus::Paused);
    assert_eq!(stage(&paused), None);
    paused.toggle_play();
    assert_eq!(stage(&paused), Some(Resolving));

    let (mut failed, _, key) = resolving();
    failed.finish_stream(key, Err("no".to_owned()));
    assert_eq!(stage(&failed), None);

    let (mut ended, _, key) = resolving();
    ended.finish_stream(key, Ok(stream()));
    ended.on_engine_event(EngineEvent::Loaded);
    ended.on_engine_event(EngineEvent::Ended);
    assert_eq!(stage(&ended), None);
}

#[test]
fn a_wait_nobody_asked_about_changes_nothing() {
    let (mut player, _, key) = resolving();

    assert_eq!(player.stream_waits(key + 1, READY_AT_MS), None);
    assert_eq!(player.fetch_waits(1, READY_AT_MS), None);
    assert_eq!(stage(&player), Some(Resolving));
}

#[test]
fn a_reconnect_goes_through_the_stages_afresh() {
    let (mut player, clock, key) = resolving();
    player.stream_waits(key, READY_AT_MS);
    player.finish_stream(key, Ok(stream()));
    player.on_engine_event(EngineEvent::Loaded);

    player.on_engine_event(EngineEvent::Failed);

    assert_eq!(player.state().status, PlaybackStatus::Reconnecting);
    assert_eq!(stage(&player), Some(Resolving));
    clock.advance(Duration::from_secs(2));
    let fetch = player.due_fetch().unwrap();
    let waiting = player.fetch_waits(fetch.ticket, READY_AT_MS).unwrap();
    let ready_at_ms = READY_AT_MS;
    assert_eq!(waiting.loading_stage, Some(Waiting { ready_at_ms }));
    let opening = player.finish_fetch(fetch.ticket, Ok(stream())).unwrap();
    assert_eq!(opening.status, PlaybackStatus::Reconnecting);
    assert_eq!(opening.loading_stage, Some(Opening));
    player.on_engine_event(EngineEvent::Loaded);
    assert_eq!(stage(&player), None);
}

#[test]
fn the_web_player_resolves_until_its_page_is_open() {
    let (mut player, _, key) = resolving();
    let song = Media::Spotify {
        track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
        title: "Paper".to_owned(),
    };
    let starting = player.finish_stream(key, Ok(song)).unwrap();
    assert_eq!(starting.loading_stage, Some(Resolving));

    let change = player.on_engine_event(EngineEvent::Opening);

    assert!(matches!(change, Some(PlayerEvent::Changed(s)) if s.loading_stage == Some(Opening)));
    assert_eq!(player.on_engine_event(EngineEvent::Opening), None);
    player.on_engine_event(EngineEvent::Loaded);
    assert_eq!(stage(&player), None);
}

#[test]
fn the_stage_is_sent_in_the_shape_the_ui_reads() {
    let json = |stage: LoadingStage| serde_json::to_value(stage).unwrap();

    assert_eq!(json(Resolving), serde_json::json!({"stage": "resolving"}));
    assert_eq!(json(Opening), serde_json::json!({"stage": "opening"}));
    assert_eq!(
        json(Waiting { ready_at_ms: 5 }),
        serde_json::json!({"stage": "waiting", "readyAtMs": 5})
    );
}
