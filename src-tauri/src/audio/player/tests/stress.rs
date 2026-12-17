//! The player under more input than a person gives it: random interleavings,
//! presses faster than any resolver, and a Queue far longer than any playlist.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use uuid::Uuid;

use super::super::entries::SNAPSHOTS;
use super::super::*;
use super::Silent;
use crate::audio::{FakeEngine, FakeTracks};
use crate::catalog::{SourceKind, SourceRef, Track};
use crate::sources::youtube::testing::FakeClock;

fn stream_for(ticket: u32) -> Media {
    Media::Stream {
        url: format!("https://stream.invalid/{ticket}"),
        headers: Vec::new(),
        expires_at: None,
    }
}

fn refusal(retry: bool, skip: bool) -> NoStream {
    NoStream {
        reason: "no stream".to_owned(),
        retry,
        skip,
        counts: false,
    }
}

/// splitmix64: the same walk on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % sides
    }
}

/// Library songs of which every fifth has no match until one is found.
#[derive(Clone)]
struct Matching(FakeTracks);

impl Matching {
    fn of(count: u128) -> Self {
        let tracks = FakeTracks::default();
        for n in 1..=count {
            let mut track = FakeTracks::track(n);
            if n % 5 == 0 {
                track.sources.clear();
            }
            tracks.add(track);
        }
        Self(tracks)
    }

    fn found(&self, id: Uuid) {
        self.0.add(FakeTracks::track(id.as_u128()));
    }
}

impl TrackLookup for Matching {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.track(id)
    }

    fn waiting(&self, id: Uuid) -> bool {
        self.track(id).is_some_and(|t| t.sources.is_empty())
    }

    fn web_connected(&self) -> bool {
        true
    }
}

/// A player with random things done to it, and what has to hold after each.
struct Model {
    player: Player<FakeEngine>,
    engine: FakeEngine,
    clock: FakeClock,
    tracks: Matching,
    dice: Dice,
    /// Every fetch ticket handed out, answered or not.
    tickets: Vec<u32>,
    searches: Vec<MatchRequest>,
}

impl Model {
    const SONGS: u128 = 24;

    fn new(seed: u64) -> Self {
        let engine = FakeEngine::default();
        let clock = FakeClock::at(1_000_000);
        let tracks = Matching::of(Self::SONGS);
        let mut player = Player::new(engine.clone(), Box::new(Silent)).with_clock(clock.clone());
        player.set_tracks(Box::new(tracks.clone()));
        player.play_list(FakeTracks::ids(Self::SONGS), 0).unwrap();
        Self {
            player,
            engine,
            clock,
            tracks,
            dice: Dice(seed),
            tickets: Vec::new(),
            searches: Vec::new(),
        }
    }

    /// Something the user does, which may start playback.
    fn press(&mut self) {
        match self.dice.roll(6) {
            0 | 1 => {
                self.player.toggle_play();
            }
            2 => {
                self.player.next_track();
            }
            3 => {
                self.player.previous_track();
            }
            4 => {
                let at = i64::try_from(self.dice.roll(220_000)).unwrap();
                self.player.seek(at);
            }
            _ => {
                let start = usize::try_from(self.dice.roll(Self::SONGS as u64)).unwrap();
                self.player
                    .play_list(FakeTracks::ids(Self::SONGS), start)
                    .unwrap();
            }
        }
    }

    /// Something that happens by itself, which must never start playback.
    fn happen(&mut self) {
        match self.dice.roll(9) {
            0..=2 => {
                let Some(&ticket) = self.tickets.last() else {
                    return;
                };
                let outcome = match self.dice.roll(4) {
                    0 | 1 => Ok(stream_for(ticket)),
                    2 => Err(refusal(true, true)),
                    _ => Err(refusal(false, true)),
                };
                self.player.finish_fetch(ticket, outcome);
            }
            3 => {
                if let Some(search) = self.searches.pop() {
                    if self.dice.roll(2) == 0 {
                        self.tracks.found(search.track);
                    }
                    self.player.finish_match(search.ticket);
                }
            }
            4 => {
                self.player.on_engine_event(EngineEvent::Loaded);
            }
            5 => {
                self.engine.fake().duration = Duration::from_secs(200);
                self.player.on_engine_event(EngineEvent::Duration);
            }
            6 => {
                self.engine.fake().position += Duration::from_secs(1);
                self.player.on_engine_event(EngineEvent::Progress);
            }
            7 => {
                self.player.on_engine_event(EngineEvent::Failed);
            }
            _ => {
                self.clock.advance(Duration::from_secs(self.dice.roll(15)));
                self.player.check_stall();
            }
        }
    }

    /// A song plays to its end. An engine that is paused reaches none.
    fn end(&mut self) {
        if !self.player.playing || self.player.phase != Phase::Open {
            return;
        }
        {
            let mut fake = self.engine.fake();
            fake.duration = Duration::from_secs(200);
            fake.position = Duration::from_secs(200);
        }
        self.player.on_engine_event(EngineEvent::Ended);
    }

    /// Takes what is due, and checks that it is handed out once only.
    fn collect(&mut self) {
        if let Some(fetch) = self.player.due_fetch() {
            assert!(self.player.awaits_fetch(fetch.ticket));
            assert_eq!(self.player.due_fetch(), None, "a second fetch for one song");
            assert!(!self.tickets.contains(&fetch.ticket), "a ticket came back");
            self.tickets.push(fetch.ticket);
        }
        if let Some(search) = self.player.due_match() {
            assert_eq!(
                self.player.due_match(),
                None,
                "a second search for one song"
            );
            self.searches.push(search);
        }
        let awaited = self
            .tickets
            .iter()
            .filter(|&&t| self.player.awaits_fetch(t));
        assert!(awaited.count() <= 1, "two fetches wanted at once");
    }

    /// An answer nobody waits for changes nothing at all.
    fn answer_late(&mut self) -> bool {
        let stale: Vec<u32> = self
            .tickets
            .iter()
            .copied()
            .filter(|&ticket| !self.player.awaits_fetch(ticket))
            .collect();
        if stale.is_empty() {
            return false;
        }
        let at = usize::try_from(self.dice.roll(stale.len() as u64)).unwrap();
        let before = self.player.state();
        let loads = self.engine.fake().loads.len();
        let outcome = match self.dice.roll(2) {
            0 => Ok(stream_for(stale[at])),
            _ => Err(refusal(false, true)),
        };
        assert_eq!(self.player.finish_fetch(stale[at], outcome), None);
        assert_eq!(self.player.state(), before);
        assert_eq!(self.engine.fake().loads.len(), loads);
        true
    }
}

#[test]
fn random_interleavings_keep_pause_fetches_and_tickets_in_order() {
    let (mut paused_events, mut late, mut loads, mut searches) = (0, 0, 0, 0);
    for seed in 0..120 {
        let mut model = Model::new(seed);
        for _ in 0..600 {
            model.collect();
            match model.dice.roll(10) {
                0 | 1 => model.press(),
                2 => model.end(),
                3 => late += usize::from(model.answer_late()),
                _ => {
                    let paused = !model.player.playing;
                    searches += model.searches.len().min(1);
                    model.happen();
                    if paused {
                        paused_events += 1;
                        assert!(!model.player.playing, "seed {seed}: started while paused");
                        assert!(!model.engine.fake().playing, "seed {seed}: engine started");
                    }
                }
            }
        }
        loads += model.engine.fake().loads.len();
    }
    // The walk has to have been where the invariants are about.
    assert!(paused_events > 1_000, "{paused_events}");
    assert!(late > 500, "{late}");
    assert!(loads > 500, "{loads}");
    assert!(searches > 0);
}

#[test]
fn of_a_thousand_presses_only_the_last_loads_however_late_the_others_resolve() {
    let engine = FakeEngine::default();
    let mut player = Player::new(engine.clone(), Box::new(Silent));
    player.set_tracks(Box::new(FakeTracks::of(1_000)));
    let ids = FakeTracks::ids(1_000);
    let mut fetches = Vec::new();
    for row in 0..1_000 {
        player.play_list(ids.clone(), row).unwrap();
        let fetch = player.due_fetch().expect("each press asks for its song");
        assert_eq!(fetch.source.id, format!("v{}", row + 1));
        fetches.push(fetch.ticket);
    }
    let last = fetches.pop().unwrap();

    for &ticket in fetches.iter().rev() {
        assert_eq!(player.finish_fetch(ticket, Ok(stream_for(ticket))), None);
    }
    assert!(engine.fake().loads.is_empty());

    assert!(player.finish_fetch(last, Ok(stream_for(last))).is_some());
    for &ticket in fetches.iter().rev() {
        assert_eq!(player.finish_fetch(ticket, Err(refusal(false, true))), None);
    }

    assert_eq!(engine.fake().loads, [(stream_for(last), Duration::ZERO)]);
    assert_eq!(player.state().current.unwrap().track.id, ids[999]);
}

/// Songs that exist as soon as they are asked about, and count the asking.
#[derive(Clone, Default)]
struct Counted(Arc<AtomicUsize>);

impl Counted {
    /// How often it was asked since this was last read.
    fn take(&self) -> usize {
        self.0.swap(0, Ordering::SeqCst)
    }
}

impl TrackLookup for Counted {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Some(Track {
            sources: vec![SourceRef {
                kind: SourceKind::YouTube,
                id: format!("v{}", id.as_u128()),
            }],
            ..FakeTracks::track(id.as_u128())
        })
    }
}

#[test]
fn a_queue_of_fifty_thousand_is_worked_on_by_the_row_not_by_the_entry() {
    const ENTRIES: usize = 50_000;
    // A handful of lookups: the current song, and those next to its turn.
    const FEW: usize = 16;
    let asked = Counted::default();
    let mut player = Player::new(FakeEngine::default(), Box::new(Silent));
    player.set_tracks(Box::new(asked.clone()));

    player
        .play_list(FakeTracks::ids(ENTRIES as u128), 0)
        .unwrap();
    assert!(asked.take() <= FEW, "starting the list");

    let state = player.state();
    assert_eq!(state.upcoming, ENTRIES - 1);
    assert!(asked.take() <= FEW, "state");

    player.commit();
    assert!(asked.take() <= FEW, "commit");

    assert_eq!(player.queue.coming(3).len(), 3);
    player.review_ahead();
    if let Some(lookup) = player.due_lookup() {
        player.learn(lookup.run());
    }
    assert!(asked.take() <= FEW, "coming");

    let slice = player.queue_slice(40_000, usize::MAX);
    assert_eq!((slice.total, slice.items.len()), (ENTRIES - 1, MAX_SLICE));
    assert_eq!(asked.take(), MAX_SLICE);

    player.next_track().unwrap();
    assert!(asked.take() <= FEW, "next");

    // A wake with nothing to save copies no entry out.
    let revision = player.queue_revision();
    let copies = SNAPSHOTS.get();
    for _ in 0..1_000 {
        let taken = player.queue_persistence_snapshot_if(|now, playing| now != revision || playing);
        assert!(taken.is_none());
    }
    assert_eq!(SNAPSHOTS.get(), copies);
    assert_eq!(asked.take(), 0, "no-op save wake");
}
