//! A panic in a look of the watcher: it is caught, the player is shown as failed
//! once, and the loop handles the next change. Nothing here contacts YouTube.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

use uuid::Uuid;

use super::super::player::PANIC_NOTICE;
use super::super::tests::RecordingSink;
use super::ahead_tests::{SlowLibrary, rig, rig_with};
use super::*;
use crate::audio::FakeTracks;
use crate::resolver::testing::FakeResolver;

/// How often the UI was told that playback stopped after an error.
fn notices(sink: &RecordingSink) -> usize {
    let states = sink.states.borrow();
    states
        .iter()
        .filter(|state| state.error.as_deref() == Some(PANIC_NOTICE))
        .count()
}

#[tokio::test]
async fn a_panicking_look_is_caught_and_reported_once_and_the_next_change_is_handled() {
    let rig = rig();
    let sink = RecordingSink::default();
    let starts = AtomicUsize::new(0);
    let started = Mutex::new(Vec::new());
    let services = Services {
        youtube: &rig.youtube,
        soundcloud: &rig.soundcloud,
    };
    let watcher = look_after(
        &rig.player,
        services,
        &rig.resolver,
        &sink,
        &rig.wake,
        |request| {
            // The first fetch the watcher starts is the one that panics.
            if starts.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("the start of a fetch fell over");
            }
            started.lock().unwrap().push(request);
        },
        |_| {},
    );
    let script = async {
        let list = FakeTracks::ids(2);
        rig.act(|p| p.play_list(list, 0).unwrap()).await;

        assert!(starts.load(Ordering::SeqCst) >= 1, "the look ran");
        assert_eq!(notices(&sink), 1, "the failure is told once");
        let error = lock(&rig.player).state().error;
        assert_eq!(error.as_deref(), Some(PANIC_NOTICE));

        // The watcher still looks after the player: a new song gets its fetch.
        let list = FakeTracks::ids(2);
        rig.act(|p| p.play_list(list, 0).unwrap()).await;

        assert!(
            !started.lock().unwrap().is_empty(),
            "the next change was handled"
        );
        assert_eq!(notices(&sink), 1, "the failure is still told once");
    };
    tokio::select! {
        () = watcher => panic!("the watcher ended"),
        () = script => {}
    }
}

#[tokio::test]
async fn a_panic_while_a_lookup_is_out_does_not_stop_later_lookups() {
    let library = SlowLibrary::new();
    let (release, slow) = mpsc::channel();
    *library.slow.lock().unwrap() = Some((Uuid::from_u128(3), slow));
    let rig = rig_with(library, |_, _| FakeResolver::default());
    rig.answer_all();
    let sink = RecordingSink::default();
    let falls_over = AtomicBool::new(false);
    let started = Mutex::new(Vec::new());
    let services = Services {
        youtube: &rig.youtube,
        soundcloud: &rig.soundcloud,
    };
    let watcher = look_after(
        &rig.player,
        services,
        &rig.resolver,
        &sink,
        &rig.wake,
        |request| {
            if falls_over.swap(false, Ordering::SeqCst) {
                panic!("the start of a fetch fell over");
            }
            started.lock().unwrap().push(request);
        },
        |_| {},
    );
    let script = async {
        rig.act(|p| p.play_list(FakeTracks::ids(3), 0).unwrap())
            .await;
        assert!(lock(&rig.player).looking_up(), "a lookup is out");

        falls_over.store(true, Ordering::SeqCst);
        rig.act(|p| p.play_list(FakeTracks::ids(3), 0).unwrap())
            .await;
        assert_eq!(notices(&sink), 1, "the look fell over");
        // The read that was dropped ends, and nobody takes its answer.
        release.send(()).unwrap();

        rig.act(|p| p.play_list(FakeTracks::ids(3), 0).unwrap())
            .await;
        let request = started.lock().unwrap().pop();
        let request = request.expect("the current song asks for its stream");
        fetch(&rig.player, &rig.resolver, &sink, request).await;
        rig.open().await;

        assert_eq!(rig.asked(), ["v1", "v2", "v3"]);
    };
    tokio::select! {
        () = watcher => panic!("the watcher ended"),
        () = script => {}
    }
}

/// Falls over instead of resolving.
struct FallsOver;

impl Resolver for FallsOver {
    async fn resolve(
        &self,
        _: &crate::catalog::SourceRef,
        _: impl Fn() -> bool + Send + Sync,
    ) -> Result<crate::resolver::StreamInfo, ResolveError> {
        tokio::task::yield_now().await;
        panic!("the resolver fell over")
    }

    fn forget(&self, _: &crate::catalog::SourceRef) {}

    fn forget_all(&self) {}
}

#[tokio::test]
async fn a_fetch_that_panics_does_not_leave_its_song_loading() {
    let rig = rig();
    let sink = RecordingSink::default();
    lock(&rig.player).play_list(FakeTracks::ids(2), 0).unwrap();
    let request = lock(&rig.player).due_fetch().expect("a fetch is due");

    fetch_to_the_end(&rig.player, &FallsOver, &sink, request).await;

    let state = lock(&rig.player).state();
    assert_eq!(state.status, crate::audio::PlaybackStatus::Error);
    assert!(state.error.unwrap().contains(TASK_PANICKED));
    assert!(!lock(&rig.player).fetch_pending());
    assert_eq!(sink.states.borrow().len(), 1, "the UI is told once");
}

/// One song that matching has yet to reach, with a web player account
/// connected, so it is searched for at its turn.
struct Unmatched;

impl crate::audio::TrackLookup for Unmatched {
    fn track(&self, id: Uuid) -> Option<crate::catalog::Track> {
        let track = FakeTracks::track(id.as_u128());
        Some(crate::catalog::Track {
            sources: Vec::new(),
            ..track
        })
    }

    fn waiting(&self, _: Uuid) -> bool {
        true
    }

    fn web_connected(&self) -> bool {
        true
    }
}

#[tokio::test]
async fn a_match_search_that_panics_does_not_leave_its_song_loading() {
    let rig = rig();
    let sink = RecordingSink::default();
    let request = {
        let mut player = lock(&rig.player);
        player.set_tracks(Box::new(Unmatched));
        player.play_list(FakeTracks::ids(1), 0).unwrap();
        player.due_match().expect("a search is due")
    };

    search_to_the_end(&rig.player, &sink, request.ticket, async {
        tokio::task::yield_now().await;
        panic!("the search fell over")
    })
    .await;

    let state = lock(&rig.player).state();
    assert_eq!(state.status, crate::audio::PlaybackStatus::Error);
    assert!(!lock(&rig.player).awaits_match(request.ticket));
    assert_eq!(sink.states.borrow().len(), 1, "the UI is told once");
}

#[tokio::test]
async fn a_look_that_panics_every_time_does_not_spin_or_repeat_its_notice() {
    let rig = rig();
    let sink = RecordingSink::default();
    let starts = AtomicUsize::new(0);
    let services = Services {
        youtube: &rig.youtube,
        soundcloud: &rig.soundcloud,
    };
    let watcher = look_after(
        &rig.player,
        services,
        &rig.resolver,
        &sink,
        &rig.wake,
        |_| {
            starts.fetch_add(1, Ordering::SeqCst);
            panic!("every start of a fetch falls over");
        },
        |_| {},
    );
    let script = async {
        let list = FakeTracks::ids(2);
        rig.act(|p| p.play_list(list, 0).unwrap()).await;
        let after_one_change = starts.load(Ordering::SeqCst);

        // Nothing changes meanwhile: the watcher does not look again by itself.
        rig.settle().await;

        assert!(after_one_change >= 1, "the look ran");
        assert_eq!(starts.load(Ordering::SeqCst), after_one_change);
        assert_eq!(notices(&sink), 1, "the failure is told once");
    };
    tokio::select! {
        () = watcher => panic!("the watcher ended"),
        () = script => {}
    }
}
