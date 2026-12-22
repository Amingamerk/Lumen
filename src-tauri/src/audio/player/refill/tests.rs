//! When the Queue asks for a refill, which song seeds it and what its songs may
//! still change.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::audio::{FakeEngine, FakeTracks, Placement};
use crate::catalog::{SourceKind, SourceRef, TrackRow};
use crate::sources::youtube::testing::FakeClock;

/// Offers nothing, so the Queue holds only what a test puts there.
struct Silent;

impl Recommender for Silent {
    fn recommend(&self, _: &[Uuid], _: Uuid, _: &[Uuid]) -> Option<Uuid> {
        None
    }
}

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

struct Rig {
    player: Player<FakeEngine>,
    engine: FakeEngine,
    clock: FakeClock,
}

/// Picks from the songs 11 on, as autoplay does from the library while a
/// refill is awaited.
struct Shelf;

impl Recommender for Shelf {
    fn recommend(&self, history: &[Uuid], current: Uuid, upcoming: &[Uuid]) -> Option<Uuid> {
        let taken = |song| song == current || upcoming.contains(&song) || history.contains(&song);
        (11..20).map(id).find(|&song| !taken(song))
    }
}

fn rig() -> Rig {
    rig_picking(Silent)
}

fn rig_picking(picks: impl Recommender + 'static) -> Rig {
    let engine = FakeEngine::default();
    let clock = FakeClock::at(1_700_000_000_000);
    let mut player = Player::new(engine.clone(), Box::new(picks)).with_clock(clock.clone());
    player.set_tracks(Box::new(FakeTracks::of(30)));
    Rig {
        player,
        engine,
        clock,
    }
}

impl Rig {
    /// The song that waits for its stream gets one and starts.
    fn open(&mut self) {
        let fetch = self.player.due_fetch().expect("a fetch is due");
        let media = Media::Stream {
            url: "https://a.googlevideo.com/x".to_owned(),
            headers: Vec::new(),
            expires_at: None,
        };
        self.player.finish_fetch(fetch.ticket, Ok(media)).unwrap();
        self.player.on_engine_event(EngineEvent::Loaded).unwrap();
    }

    /// Plays the songs `1..=count`, from the first, and starts it.
    fn play(&mut self, count: u128) {
        self.player.play_list(FakeTracks::ids(count), 0).unwrap();
        self.open();
    }

    /// Moves on after `heard` of the current song, and starts the next one.
    fn next_after(&mut self, heard: Duration) {
        self.clock.advance(heard);
        self.player.next_track().unwrap();
        self.open();
    }

    fn due(&mut self) -> Option<Refill> {
        self.player.due_refill()
    }

    /// Answers the refill with `songs`.
    fn finish(&mut self, ticket: RefillTicket, songs: &[u128]) -> Option<PlayerState> {
        let context = self.player.refill_context(ticket)?;
        let songs = songs.iter().copied().map(id).collect();
        self.player.finish_refill(ticket, &context, songs)
    }

    fn upcoming(&self) -> Vec<(u128, bool)> {
        let slice = self.player.queue_slice(0, 100);
        slice
            .items
            .into_iter()
            .map(|item| (item.track.id.as_u128(), item.autoplay))
            .collect()
    }

    /// A radio on song `seed` whose songs have arrived.
    fn radio(&mut self, seed: u128, songs: &[u128]) {
        let ticket = self.player.claim_radio();
        self.player.start_radio(ticket, id(seed), id(seed)).unwrap();
        self.open();
        let songs = songs.iter().copied().map(id).collect();
        self.player.finish_radio(ticket, songs).unwrap();
    }
}

const SHORT: Duration = Duration::from_secs(5);
const LONG: Duration = Duration::from_secs(40);

#[test]
fn a_queue_about_to_run_out_asks_once_for_the_playing_song() {
    let mut rig = rig();
    rig.play(3);

    let refill = rig.due().expect("two songs are left");

    assert_eq!(refill.seed, id(3), "the last song the user queued");
    assert_eq!(rig.due(), None, "the same song asks once");
    rig.next_after(SHORT);
    assert!(rig.due().is_some(), "the next song asks again");
}

#[test]
fn a_queue_with_enough_to_come_asks_nothing() {
    let mut rig = rig();
    rig.play(u128::try_from(AUTOPLAY_AHEAD).unwrap() + 2);

    assert_eq!(rig.due(), None);
    rig.next_after(SHORT);
    assert!(rig.due().is_some());
}

#[test]
fn nothing_is_asked_while_loading_or_paused() {
    let mut rig = rig();
    rig.player.play_list(FakeTracks::ids(2), 0).unwrap();
    assert_eq!(rig.due(), None, "loading");
    rig.open();
    rig.player.toggle_play().unwrap();

    assert_eq!(rig.due(), None, "paused");
    rig.player.toggle_play().unwrap();
    assert!(rig.due().is_some());
}

#[test]
fn nothing_is_asked_with_repeat_on() {
    for repeat in [Repeat::All, Repeat::One] {
        let mut rig = rig();
        rig.player.set_repeat(repeat);
        rig.play(2);

        assert_eq!(rig.due(), None, "{repeat:?}");
    }
}

#[test]
fn a_song_that_plays_by_itself_asks_nothing() {
    let mut rig = rig();
    let source = SourceRef {
        kind: SourceKind::YouTube,
        id: "v1".to_owned(),
    };
    let (key, _) = rig
        .player
        .begin_stream(source, TrackRow::untagged("Track 1".to_owned()));
    let media = Media::Stream {
        url: "https://a.googlevideo.com/x".to_owned(),
        headers: Vec::new(),
        expires_at: None,
    };
    rig.player.finish_stream(key, Ok(media)).unwrap();
    rig.player.on_engine_event(EngineEvent::Loaded);

    assert_eq!(rig.due(), None);
}

#[test]
fn nothing_is_asked_while_a_radio_is_awaited_nor_for_its_seed_after_it() {
    let mut rig = rig();
    rig.play(2);
    let ticket = rig.player.claim_radio();
    rig.player.start_radio(ticket, id(1), id(1)).unwrap();
    assert_eq!(rig.due(), None, "its songs are awaited");

    // Nothing came of it: the same song asks nothing more.
    rig.player.end_radio(ticket);

    assert_eq!(rig.due(), None);
    rig.next_after(SHORT);
    assert!(rig.due().is_some());
}

#[test]
fn the_songs_of_a_refill_are_appended_as_picks() {
    let mut rig = rig();
    rig.play(2);
    let refill = rig.due().unwrap();
    let before = rig.player.state();

    let state = rig.finish(refill.ticket, &[9, 10]).unwrap();

    assert_eq!(state.current, before.current);
    assert!(state.queue_revision > before.queue_revision);
    assert_eq!(rig.upcoming(), [(2, false), (9, true), (10, true)]);
}

#[test]
fn a_refill_never_appends_a_song_that_is_queued() {
    let mut rig = rig();
    rig.play(2);
    let ticket = rig.due().unwrap().ticket;

    rig.finish(ticket, &[1, 2, 9]).unwrap();

    assert_eq!(rig.upcoming(), [(2, false), (9, true)]);
}

#[test]
fn songs_picked_before_the_queue_moved_are_picked_again() {
    let mut rig = rig();
    rig.play(2);
    let ticket = rig.due().unwrap().ticket;
    let context = rig.player.refill_context(ticket).unwrap();
    rig.player.enqueue(id(5), Placement::Last).unwrap();

    assert_eq!(
        rig.player.finish_refill(ticket, &context, vec![id(9)]),
        None
    );

    assert!(rig.player.wants_refill(ticket));
    assert_eq!(rig.upcoming(), [(2, false), (5, false)]);
    rig.finish(ticket, &[9]).unwrap();
    assert_eq!(rig.upcoming(), [(2, false), (5, false), (9, true)]);
}

#[test]
fn a_refill_of_a_replaced_queue_changes_nothing() {
    type Replace = fn(&mut Player<FakeEngine>);
    let replacements: [(&str, Replace); 4] = [
        ("a list", |p| {
            p.play_list(FakeTracks::ids(3), 0).unwrap();
        }),
        ("a radio", |p| {
            let ticket = p.claim_radio();
            p.start_radio(ticket, Uuid::from_u128(7), Uuid::from_u128(7))
                .unwrap();
        }),
        ("a file", |p| {
            let media = Media::File("song.mp3".into());
            p.play_media(media, TrackRow::untagged("A file".to_owned()));
        }),
        ("a cleared queue", |p| {
            p.clear_queue().unwrap();
        }),
    ];
    for (name, replace) in replacements {
        let mut rig = rig();
        rig.play(2);
        let ticket = rig.due().unwrap().ticket;
        let context = rig.player.refill_context(ticket).unwrap();

        replace(&mut rig.player);
        let before = rig.player.state();

        assert!(!rig.player.wants_refill(ticket), "{name}");
        assert!(rig.player.refill_context(ticket).is_none(), "{name}");
        let late = rig.player.finish_refill(ticket, &context, vec![id(9)]);
        assert_eq!(late, None, "{name}");
        assert_eq!(rig.player.state(), before, "{name}");
    }
}

#[test]
fn a_cleared_queue_is_not_refilled_for_the_same_song() {
    let mut rig = rig();
    rig.play(3);

    rig.player.clear_queue().unwrap();

    assert_eq!(rig.due(), None);
}

#[test]
fn an_answer_while_paused_or_repeating_waits_for_the_song_to_play_on() {
    type Switch = fn(&mut Player<FakeEngine>);
    let switches: [(&str, Switch, Switch); 2] = [
        (
            "paused",
            |p| {
                p.toggle_play().unwrap();
            },
            |p| {
                p.toggle_play().unwrap();
            },
        ),
        (
            "repeat",
            |p| {
                p.set_repeat(Repeat::All).unwrap();
            },
            |p| {
                p.set_repeat(Repeat::Off).unwrap();
            },
        ),
    ];
    for (name, off, on) in switches {
        let mut rig = rig();
        rig.play(2);
        let ticket = rig.due().unwrap().ticket;
        let context = rig.player.refill_context(ticket).unwrap();
        off(&mut rig.player);

        assert!(!rig.player.wants_refill(ticket), "{name}");
        let late = rig.player.finish_refill(ticket, &context, vec![id(9)]);
        assert_eq!(late, None, "{name}");
        assert!(rig.player.refill_context(ticket).is_none(), "{name}");
        assert_eq!(rig.upcoming(), [(2, false)], "{name}");

        on(&mut rig.player);
        assert!(rig.due().is_some(), "{name}");
    }
}

#[test]
fn a_song_that_loads_still_takes_the_songs_of_a_refill() {
    let mut rig = rig();
    rig.play(2);
    let ticket = rig.due().unwrap().ticket;
    rig.player.next_track().unwrap();

    assert!(rig.finish(ticket, &[9]).is_some());
}

#[test]
fn the_seed_is_the_last_song_the_user_queued() {
    let mut rig = rig();
    rig.play(2);
    rig.player.enqueue(id(8), Placement::Next).unwrap();
    assert_eq!(rig.due().unwrap().seed, id(2), "the last in play order");

    // On into picks: the user's last song stays the seed.
    rig.next_after(LONG);
    let ticket = rig.due().unwrap().ticket;
    rig.finish(ticket, &[9, 10]).unwrap();
    rig.next_after(LONG);
    rig.next_after(LONG);
    assert!(rig.player.state().current.unwrap().autoplay);

    assert_eq!(rig.due().unwrap().seed, id(2));
}

#[test]
fn a_song_of_the_users_asks_however_many_picks_wait_and_takes_their_place() {
    let mut rig = rig();
    rig.play(1);
    let first = rig.due().unwrap();
    rig.finish(first.ticket, &[2, 3, 4, 5, 6, 7, 8]).unwrap();
    rig.player.serve_refill(first.ticket);
    rig.player.enqueue(id(20), Placement::Next).unwrap();
    rig.next_after(LONG);

    let refill = rig.due().expect("a new song of the user's");
    assert_eq!((refill.seed, refill.chosen), (id(20), true));
    rig.finish(refill.ticket, &[21, 22]).unwrap();

    assert_eq!(rig.upcoming(), [(21, true), (22, true)]);
}

#[test]
fn a_later_refill_of_one_song_leaves_its_earlier_songs_waiting() {
    let mut rig = rig();
    rig.play(1);
    let first = rig.due().unwrap();
    assert!(first.chosen);
    rig.finish(first.ticket, &[9, 10]).unwrap();
    rig.player.serve_refill(first.ticket);
    rig.next_after(LONG);

    let second = rig.due().unwrap();
    assert_eq!((second.seed, second.chosen), (id(1), false));
    rig.finish(second.ticket, &[11]).unwrap();

    assert_eq!(rig.upcoming(), [(10, true), (11, true)]);
}

#[test]
fn a_song_whose_songs_were_not_had_yet_stays_chosen() {
    let mut rig = rig();
    rig.play(1);
    let first = rig.due().unwrap();
    assert_eq!(rig.due(), None);

    rig.player.reopen_refill(first.ticket);

    let again = rig.due().unwrap();
    assert_eq!((again.seed, again.chosen), (first.seed, true));
}

#[test]
fn an_answer_for_a_song_the_user_has_moved_on_from_is_not_wanted() {
    let mut rig = rig();
    rig.play(1);
    let first = rig.due().unwrap();
    rig.player.enqueue(id(20), Placement::Next).unwrap();
    rig.next_after(LONG);

    assert!(!rig.player.wants_refill(first.ticket));
    assert_eq!(rig.finish(first.ticket, &[9]), None);
    assert_eq!(rig.due().unwrap().seed, id(20));
}

#[test]
fn a_radio_tells_the_songs_it_has_been_seeded_by() {
    let mut rig = rig();
    rig.radio(1, &[2, 3, 4, 5, 6, 7]);
    rig.next_after(LONG);
    rig.clock.advance(LONG);
    rig.due().unwrap();

    assert_eq!(rig.player.radio_seeds(), [id(1), id(2)]);
    rig.play(2);
    assert!(rig.player.radio_seeds().is_empty());
}

#[test]
fn a_running_radio_is_seeded_by_its_latest_song_that_was_not_skipped() {
    let mut rig = rig();
    rig.radio(1, &[2, 3, 4, 5, 6, 7]);
    // Enough to come: nothing is asked yet.
    assert_eq!(rig.due(), None);
    rig.next_after(SHORT);
    assert_eq!(
        rig.due().unwrap().seed,
        id(1),
        "only the seed, skipped or not"
    );

    rig.next_after(LONG);
    assert_eq!(rig.due().unwrap().seed, id(2), "heard past half a minute");
    rig.next_after(SHORT);
    assert_eq!(rig.due().unwrap().seed, id(2), "3 was skipped");
    rig.next_after(SHORT);
    assert_eq!(rig.due().unwrap().seed, id(2), "and so was 4");
}

#[test]
fn a_song_that_finished_was_not_skipped_however_short() {
    let mut rig = rig();
    rig.radio(1, &[2, 3, 4]);
    rig.next_after(SHORT);
    rig.due();

    rig.engine.fake().position = Duration::from_secs(200);
    rig.engine.fake().duration = Duration::from_secs(200);
    rig.player.on_engine_event(EngineEvent::Ended).unwrap();
    rig.open();

    assert_eq!(rig.due().unwrap().seed, id(2));
}

#[test]
fn the_current_song_counts_once_it_has_played_half_a_minute() {
    let mut rig = rig();
    rig.radio(1, &[2, 3, 4]);
    rig.next_after(LONG);
    rig.clock.advance(LONG);

    assert_eq!(rig.due().unwrap().seed, id(2));
}

#[test]
fn a_radio_ends_with_its_queue_or_when_cleared() {
    let mut rig = rig();
    rig.radio(1, &[2, 3]);
    rig.next_after(LONG);
    rig.player.clear_queue();
    rig.player.enqueue(id(8), Placement::Last).unwrap();
    rig.next_after(LONG);

    assert_eq!(rig.due().unwrap().seed, id(8), "ordinary autoplay again");

    rig.play(2);
    assert_eq!(rig.due().unwrap().seed, id(2));
}

#[test]
fn a_library_pick_that_played_stays_when_it_waits_again() {
    let mut rig = rig_picking(Shelf);
    rig.play(1);
    let ticket = rig.due().unwrap().ticket;
    // A library pick plays while the answer is awaited, and Previous goes back.
    rig.next_after(SHORT);
    assert!(rig.upcoming().len() > 1, "more picks wait behind it");
    rig.player.previous_track().unwrap();
    rig.open();

    rig.finish(ticket, &[9]).unwrap();

    assert_eq!(rig.upcoming(), [(11, true), (9, true)]);
}

#[test]
fn a_library_pick_the_user_moved_stays() {
    let mut rig = rig_picking(Shelf);
    rig.play(1);
    let ticket = rig.due().unwrap().ticket;
    rig.next_after(SHORT);
    let waiting = rig.player.queue_slice(0, 100).items;
    let (first, moved) = (waiting[0].key, waiting[1].key);
    let song = waiting[1].track.id.as_u128();

    // The user drags the second waiting pick to play next.
    rig.player.move_queue_entry(moved, Some(first)).unwrap();
    rig.finish(ticket, &[9]).unwrap();

    assert_eq!(rig.upcoming(), [(song, true), (9, true)]);
}

#[test]
fn a_running_radio_asks_quickly_about_a_seed_it_has_not_asked_about() {
    let mut rig = rig();
    rig.radio(1, &[2, 3, 4, 5, 6]);

    // The radio's own seed was asked about as it started.
    rig.next_after(SHORT);
    let own = rig.due().unwrap();
    assert_eq!((own.seed, own.chosen), (id(1), false));

    rig.next_after(LONG);
    rig.next_after(SHORT);
    let new = rig.due().unwrap();
    assert_eq!((new.seed, new.chosen), (id(2), true));

    rig.player.serve_refill(new.ticket);
    rig.next_after(SHORT);
    let served = rig.due().unwrap();
    assert_eq!((served.seed, served.chosen), (id(2), false));
}

/// Tells which songs each pick was asked to stay near, and picks as
/// [`Shelf`] does.
struct Near(Arc<Mutex<Vec<u128>>>);

impl Recommender for Near {
    fn recommend(&self, history: &[Uuid], current: Uuid, upcoming: &[Uuid]) -> Option<Uuid> {
        Shelf.recommend(history, current, upcoming)
    }

    fn recommend_with_tail(
        &self,
        _: &[Uuid],
        tail: &[Uuid],
        current: Uuid,
        upcoming: &[Uuid],
        near: crate::recs::Near<'_>,
    ) -> Option<Uuid> {
        let mut songs: Vec<u128> = near.songs.iter().map(|id| id.as_u128()).collect();
        songs.sort_unstable();
        songs.dedup();
        *self.0.lock().unwrap() = songs;
        self.recommend(tail, current, upcoming)
    }
}

#[test]
fn a_pick_stays_near_the_users_songs_and_the_offered_ones_heard_lately() {
    let near = Arc::new(Mutex::new(Vec::new()));
    let mut rig = rig_picking(Near(Arc::clone(&near)));
    rig.play(1);
    let due = rig.due().unwrap();
    rig.player.note_offered(&[id(5), id(6)]);
    rig.finish(due.ticket, &[5]).unwrap();

    // The user's song ends before it is written down.
    rig.next_after(LONG);
    assert_eq!(*near.lock().unwrap(), [1, 5]);

    // A pick from the library alone does not count, heard or playing. An
    // offered one that was skipped does not either.
    for _ in 0..3 {
        rig.next_after(SHORT);
    }
    assert_eq!(*near.lock().unwrap(), [1]);
}

// A Queue that replaces another starts with nothing remembered of its refills.

/// A radio that runs and has asked for a refill, and one more that is awaited,
/// so that every part of what a refill remembers is set.
fn rig_with_refills_remembered() -> Rig {
    let mut rig = rig();
    rig.radio(1, &[2, 3, 4, 5, 6, 7]);
    rig.next_after(LONG);
    rig.clock.advance(LONG);
    rig.due().unwrap();
    rig.player.claim_radio();
    let refills = &rig.player.refills;
    assert!(refills.seed.is_some() && !refills.seeds.is_empty());
    assert!(!refills.picks.is_empty() && refills.picks_for.is_some());
    assert!(refills.asked.is_some() && refills.awaited.is_some());
    rig
}

fn assert_forgotten(player: &Player<FakeEngine>, name: &str) {
    let refills = &player.refills;
    assert_eq!(refills.seed, None, "{name}");
    assert!(refills.seeds.is_empty(), "{name}");
    assert!(refills.picks.is_empty(), "{name}");
    assert_eq!(refills.picks_for, None, "{name}");
    assert_eq!(refills.asked, None, "{name}");
    assert_eq!(refills.awaited, None, "{name}");
}

#[test]
fn a_new_list_forgets_the_refills_of_the_one_before_it() {
    let mut rig = rig_with_refills_remembered();

    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();

    assert_forgotten(&rig.player, "play_list");
}

#[test]
fn media_played_by_itself_forgets_the_refills_of_the_queue() {
    let mut rig = rig_with_refills_remembered();

    let media = Media::File("song.mp3".into());
    rig.player
        .play_media(media, TrackRow::untagged("A file".to_owned()));

    assert_forgotten(&rig.player, "play_media");
}

#[test]
fn a_stream_played_by_itself_forgets_the_refills_of_the_queue() {
    let mut rig = rig_with_refills_remembered();

    rig.player.begin_stream(
        SourceRef::youtube("v1"),
        TrackRow::untagged("Track 1".to_owned()),
    );

    assert_forgotten(&rig.player, "begin_stream");
}

/// Every song has a Spotify version the web player can start.
struct OnSpotify(FakeTracks);

impl TrackLookup for OnSpotify {
    fn track(&self, id: Uuid) -> Option<crate::catalog::Track> {
        self.0.track(id)
    }

    fn web_media(&self, track: &crate::catalog::Track) -> Option<Media> {
        Some(Media::Spotify {
            track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            title: track.title.clone(),
        })
    }

    fn web_ready(&self) -> bool {
        true
    }
}

#[test]
fn a_spotify_song_played_by_itself_forgets_the_refills_of_the_queue() {
    let mut rig = rig_with_refills_remembered();
    rig.player
        .set_tracks(Box::new(OnSpotify(FakeTracks::of(30))));

    rig.player.play_spotify(id(9)).unwrap();

    assert_forgotten(&rig.player, "play_spotify");
}

#[test]
fn a_radio_on_another_song_is_still_awaited_once_its_seed_plays() {
    let mut rig = rig();
    rig.play(2);
    let ticket = rig.player.claim_radio();

    rig.player.start_radio(ticket, id(7), id(7)).unwrap();
    rig.open();

    assert_eq!(rig.player.refills.awaited, Some(rig.player.radio));
    assert_eq!(rig.due(), None, "its songs are awaited");
    assert_eq!(rig.player.radio_seeds(), [id(7)]);
}

#[test]
fn a_list_that_is_refused_leaves_the_refills_as_they_were() {
    let mut rig = rig_with_refills_remembered();
    let before = {
        let r = &rig.player.refills;
        (
            r.seed,
            r.seeds.clone(),
            r.picks.clone(),
            r.picks_for,
            r.asked,
            r.awaited,
        )
    };

    assert!(rig.player.play_list(FakeTracks::ids(3), 3).is_err());

    let r = &rig.player.refills;
    let after = (
        r.seed,
        r.seeds.clone(),
        r.picks.clone(),
        r.picks_for,
        r.asked,
        r.awaited,
    );
    assert_eq!(after, before);
}

#[test]
fn a_restored_queue_forgets_the_refills_of_the_one_before_it() {
    let mut rig = rig_with_refills_remembered();
    let saved = rig.player.saved_queue().unwrap();

    rig.player.restore_queue(saved).unwrap();

    assert_forgotten(&rig.player, "restore_queue");
}

#[test]
fn a_cleared_queue_forgets_the_radios_seeds_and_picks() {
    let mut rig = rig();
    rig.radio(1, &[2, 3, 4]);

    rig.player.clear_queue().unwrap();

    let refills = &rig.player.refills;
    assert_eq!((refills.seed, refills.picks_for), (None, None));
    assert!(refills.seeds.is_empty() && refills.picks.is_empty());
}

/// Never runs out: songs that have played are picked again.
struct Endless;

impl Recommender for Endless {
    fn recommend(&self, _: &[Uuid], current: Uuid, upcoming: &[Uuid]) -> Option<Uuid> {
        (11..30)
            .map(id)
            .find(|&song| song != current && !upcoming.contains(&song))
    }
}

#[test]
fn a_long_run_of_autoplay_keeps_the_history_and_its_bookkeeping_under_the_cap() {
    let mut rig = rig_picking(Endless);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    for _ in 0..3 * RETAINED_PICKS {
        rig.player.next_track().unwrap();
        let key = rig.player.queue.current().unwrap().key;
        rig.player.refills.heard.insert(key);
        rig.player.refills.served.insert(key);
        rig.player.refills.picks.insert(key);
    }

    let history = rig.player.queue.history();
    assert_eq!(
        history.iter().filter(|e| e.autoplay).count(),
        RETAINED_PICKS
    );
    let own: Vec<u128> = history
        .iter()
        .filter(|e| !e.autoplay)
        .map(|e| e.track.as_u128())
        .collect();
    assert_eq!(own, [1, 2, 3], "the user's own songs all stay");
    let most = history.len() + 1 + rig.player.queue.upcoming().len();
    let refills = &rig.player.refills;
    for (name, set) in [
        ("kept", &refills.kept),
        ("heard", &refills.heard),
        ("served", &refills.served),
        ("picks", &refills.picks),
    ] {
        assert!(set.len() <= most + 1, "{name} holds {} keys", set.len());
    }
}

#[test]
fn undoing_a_clear_puts_the_queue_back_while_the_song_plays_on() {
    let mut rig = rig();
    rig.play(4);
    rig.player.enqueue(id(9), Placement::Last).unwrap().unwrap();
    let before = rig.upcoming();
    let loads = rig.engine.fake().loads.len();
    rig.player.clear_queue().unwrap();
    let number = rig.player.cleared_number().unwrap();

    let state = rig.player.undo_clear_queue(number).unwrap();

    assert_eq!(rig.upcoming(), before);
    assert_eq!(state.status, PlaybackStatus::Playing);
    assert_eq!(rig.engine.fake().loads.len(), loads);
    assert_eq!(rig.due(), None, "the undo asks no service anything");
    assert_eq!(rig.player.undo_clear_queue(number), None, "once");
}

#[test]
fn an_undone_clear_brings_the_radio_back_with_its_picks() {
    let mut rig = rig();
    rig.radio(1, &[5, 6]);
    rig.player.clear_queue().unwrap();
    let number = rig.player.cleared_number().unwrap();

    rig.player.undo_clear_queue(number).unwrap();

    assert_eq!(rig.upcoming(), [(5, true), (6, true)]);
    assert!(!rig.player.radio_seeds().is_empty());
    rig.next_after(LONG);
    let ticket = rig.due().expect("the radio runs on").ticket;
    rig.finish(ticket, &[20]).unwrap();
    assert_eq!(rig.upcoming(), [(6, true), (20, true)]);
}

#[test]
fn a_clear_is_not_undone_over_a_newer_choice() {
    type Since = fn(&mut Player<FakeEngine>);
    let choices: [(&str, Since); 5] = [
        ("a queued song", |p| {
            p.enqueue(Uuid::from_u128(9), Placement::Next).unwrap();
        }),
        ("a list", |p| {
            p.play_list(FakeTracks::ids(1), 0).unwrap();
        }),
        ("a radio", |p| {
            let ticket = p.claim_radio();
            p.start_radio(ticket, Uuid::from_u128(1), Uuid::from_u128(1))
                .unwrap();
        }),
        ("an autoplay pick", |p| {
            p.next_track().unwrap();
        }),
        ("a file", |p| {
            let media = Media::File("song.mp3".into());
            p.play_media(media, TrackRow::untagged("A file".to_owned()));
        }),
    ];
    for (name, choose) in choices {
        let mut rig = rig_picking(Shelf);
        rig.play(3);
        rig.player.clear_queue().unwrap();
        let number = rig.player.cleared_number().unwrap();

        choose(&mut rig.player);
        let before = (rig.upcoming(), rig.player.state());

        assert_eq!(rig.player.undo_clear_queue(number), None, "{name}");
        assert_eq!((rig.upcoming(), rig.player.state()), before, "{name}");
    }
}

#[test]
fn only_the_newest_clear_is_undone() {
    let mut rig = rig();
    rig.play(3);
    rig.player.clear_queue().unwrap();
    let older = rig.player.cleared_number().unwrap();
    // A second press finds nothing to clear, and keeps the first one's undo.
    assert_eq!(rig.player.clear_queue(), None);
    assert_eq!(rig.player.cleared_number(), Some(older));
    rig.player.enqueue(id(9), Placement::Last).unwrap();
    rig.player.clear_queue().unwrap();

    assert_eq!(rig.player.undo_clear_queue(older), None);
    let newer = rig.player.cleared_number().unwrap();
    rig.player.undo_clear_queue(newer).unwrap();

    assert_eq!(rig.upcoming(), [(9, false)]);
}
