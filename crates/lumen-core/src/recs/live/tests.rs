//! The Recommender over a real library, on its own. Behind the player it is
//! tested in the app crate, where the player lives.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::*;
use crate::catalog::Track;
use crate::library::testing::{START_MS, memory, song};
use crate::recs::SharedCopy;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// The songs 1 to `count`, each by an artist of its own.
fn library(count: u128) -> Arc<Library> {
    let (library, _) = memory();
    for n in 1..=count {
        let track = Track {
            artists: vec![format!("Artist {n}")],
            ..song(n)
        };
        library.keep(&track).unwrap();
    }
    Arc::new(library)
}

fn ready(library: &Arc<Library>) -> LibraryRecommender {
    let recommender = LibraryRecommender::new(Arc::clone(library), SharedCopy::default());
    recommender.refresh();
    recommender
}

/// Waits for the pick the recommender's own thread should come to.
fn picks(recommender: &LibraryRecommender, wanted: Option<Uuid>) {
    let started = Instant::now();
    while recommender.recommend(&[], id(999_999), &[]) != wanted {
        assert!(started.elapsed() < Duration::from_secs(20), "never picked");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn it_reads_the_library_when_it_starts_and_again_after_a_change() {
    let library = library(1);
    let interval = Duration::from_millis(100);
    let recommender =
        LibraryRecommender::start_every(Arc::clone(&library), SharedCopy::default(), interval)
            .unwrap();
    picks(&recommender, Some(id(1)));

    let liked = Track {
        artists: vec!["New".to_owned()],
        ..song(2)
    };
    library.like(&liked).unwrap();

    picks(&recommender, Some(id(2)));
}

#[test]
fn continuous_changes_do_not_read_the_library_more_often_than_the_minimum_interval() {
    let gather = Duration::from_millis(10);
    let interval = Duration::from_millis(80);
    let (changed, changes) = mpsc::sync_channel(1);
    let (read, reads) = mpsc::channel();
    let worker = thread::spawn(move || {
        keep_up_with(&changes, gather, interval, || {
            let _ = read.send(Instant::now());
            true
        });
    });
    let first = reads.recv_timeout(Duration::from_secs(1)).unwrap();
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(250) {
        let _ = changed.try_send(());
        thread::sleep(Duration::from_millis(2));
    }
    drop(changed);
    worker.join().unwrap();
    let times = std::iter::once(first)
        .chain(reads.try_iter())
        .collect::<Vec<_>>();
    assert!(times.len() >= 3, "only read at {times:?}");
    let sustained = times.len().saturating_sub(2);
    let too_soon = times
        .windows(2)
        .take(sustained)
        .filter(|pair| pair[1].duration_since(pair[0]) < interval - Duration::from_millis(10))
        .collect::<Vec<_>>();
    assert!(
        too_soon.is_empty(),
        "read too often while changes continued: {too_soon:?} of {times:?}"
    );
}

/// Changes at set times on a clock that only a wait moves.
struct Scripted {
    start: Instant,
    /// How long after `start` it is.
    at: Cell<Duration>,
    /// When each change still to come lands, the next first.
    to_come: RefCell<VecDeque<Duration>>,
}

impl Scripted {
    fn new(changes: impl IntoIterator<Item = Duration>) -> Self {
        Self {
            start: Instant::now(),
            at: Cell::default(),
            to_come: RefCell::new(changes.into_iter().collect()),
        }
    }

    /// When each read starts, with the timing the app runs with.
    fn reads(&self) -> Vec<Duration> {
        let mut reads = Vec::new();
        keep_up_with(self, GATHER, MIN_READ_INTERVAL, || {
            reads.push(self.at.get());
            true
        });
        reads
    }
}

impl Changes for Scripted {
    fn now(&self) -> Instant {
        self.start + self.at.get()
    }

    fn next(&self, limit: Duration) -> Result<(), RecvTimeoutError> {
        let until = self.at.get().saturating_add(limit);
        let mut to_come = self.to_come.borrow_mut();
        match to_come.front() {
            Some(&change) if change <= until => {
                to_come.pop_front();
                self.at.set(self.at.get().max(change));
                Ok(())
            }
            // Nothing will come: the library is gone.
            None if limit == Duration::MAX => Err(RecvTimeoutError::Disconnected),
            _ => {
                self.at.set(until);
                Err(RecvTimeoutError::Timeout)
            }
        }
    }
}

#[test]
fn changes_that_come_one_by_one_are_read_once_in_each_interval() {
    // 60 changes over 5 minutes.
    let changes: Vec<Duration> = (1..=60).map(|n| Duration::from_secs(n * 5)).collect();
    let last = changes[59];

    let reads = Scripted::new(changes).reads();

    let most = 1 + (last.as_secs() / MIN_READ_INTERVAL.as_secs()) as usize + 1;
    assert!(reads.len() <= most, "{} reads: {reads:?}", reads.len());
    assert!(
        reads
            .windows(2)
            .all(|pair| pair[1] - pair[0] >= MIN_READ_INTERVAL),
        "{reads:?}"
    );
    assert!(*reads.last().unwrap() >= last, "lost the last: {reads:?}");
}

#[test]
fn a_change_told_during_a_read_is_read_too() {
    let changes = Scripted::new([Duration::from_secs(60)]);
    let mut reads = Vec::new();

    keep_up_with(&changes, GATHER, MIN_READ_INTERVAL, || {
        reads.push(changes.at.get());
        // The second read is under way when one more change is told.
        if reads.len() == 2 {
            changes.to_come.borrow_mut().push_back(changes.at.get());
        }
        true
    });

    let second = Duration::from_secs(60) + GATHER;
    assert_eq!(reads, [Duration::ZERO, second, second + MIN_READ_INTERVAL]);
}

#[test]
fn a_change_told_as_the_wait_ends_is_in_that_read() {
    let changes = Scripted::new([Duration::from_secs(5), MIN_READ_INTERVAL]);

    assert_eq!(changes.reads(), [Duration::ZERO, MIN_READ_INTERVAL]);
}

#[test]
fn a_song_played_since_the_copy_was_read_does_not_come_straight_back() {
    let library = library(3);
    for n in 1..=3 {
        let track = library.track(id(n.into())).unwrap().unwrap();
        library.begin_play(n, &track, START_MS + n * 1_000).unwrap();
    }
    let recommender = ready(&library);

    // Song 1 is played again and skipped, then song 2 starts, and the copy has
    // neither. All were played lately: 3 is the one heard longest ago.
    recommender.heard(id(1));
    recommender.heard(id(2));
    assert_eq!(recommender.recommend(&[id(1)], id(2), &[]), Some(id(3)));
}

#[test]
fn after_a_restart_a_queued_pick_keeps_the_place_the_copy_gives_it() {
    let library = library(3);
    for n in 1..=3 {
        let track = library.track(id(n.into())).unwrap().unwrap();
        library.begin_play(n, &track, START_MS + n * 1_000).unwrap();
    }
    let recommender = ready(&library);

    // Nothing has sounded yet: the restored Queue still passes 1, its pick.
    assert_eq!(recommender.recommend(&[id(1)], id(3), &[]), Some(id(1)));
}

#[test]
fn a_failed_pick_is_not_repeated_in_the_session() {
    let library = library(2);
    let recommender = ready(&library);
    assert_eq!(recommender.recommend(&[], id(999_999), &[]), Some(id(1)));

    recommender.failed_pick(id(1));

    assert_eq!(recommender.recommend(&[], id(999_999), &[]), Some(id(2)));
}

#[test]
fn a_pick_does_not_wait_for_the_library() {
    let library = library(1);
    let recommender = ready(&library);
    let (done, heard) = mpsc::channel();
    let busy = library.hold();

    thread::scope(|scope| {
        scope.spawn(|| {
            let pick = recommender.recommend(&[], id(999_999), &[]);
            done.send(pick).unwrap();
        });
        let pick = heard.recv_timeout(Duration::from_secs(10));
        // Let go before the check, so a pick that waits cannot hang the test.
        drop(busy);
        assert_eq!(pick, Ok(Some(id(1))));
    });
}
