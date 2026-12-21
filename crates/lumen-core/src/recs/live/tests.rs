//! The Recommender over a real library, on its own. Behind the player it is
//! tested in the app crate, where the player lives.

use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::*;
use crate::catalog::Track;
use crate::library::testing::{memory, song};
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
    let recommender =
        LibraryRecommender::start(Arc::clone(&library), SharedCopy::default()).unwrap();
    picks(&recommender, Some(id(1)));

    let liked = Track {
        artists: vec!["New".to_owned()],
        ..song(2)
    };
    library.like(&liked).unwrap();

    picks(&recommender, Some(id(2)));
}

/// Two reads may come closer than the minimum interval only after no change
/// came for a whole gather time: then `keep_up_with` either times out waiting
/// for quiet, or starts a fresh gather that the interval does not apply to. A
/// loaded machine can cause such a pause by starving the sending thread, so
/// pairs with a send gap of at least the gather time between them are left
/// out; every other pair must keep the interval.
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
    let mut sent = Vec::new();
    while started.elapsed() < Duration::from_millis(250) {
        let before = Instant::now();
        let _ = changed.try_send(());
        sent.push((before, Instant::now()));
        thread::sleep(Duration::from_millis(2));
    }
    drop(changed);
    worker.join().unwrap();
    let times = std::iter::once(first)
        .chain(reads.try_iter())
        .collect::<Vec<_>>();
    // A send happened somewhere between its two times, so the widest gap two
    // sends can have had runs from the first's start to the second's end.
    let paused_between = |from: Instant, to: Instant| {
        sent.windows(2).any(|pair| {
            let ((left, _), (_, right)) = (pair[0], pair[1]);
            right > from && left < to && right - left >= gather
        })
    };

    assert!(times.len() >= 3, "only read at {times:?}");
    let sustained = times.len().saturating_sub(2);
    let too_soon = times
        .windows(2)
        .take(sustained)
        .filter(|pair| pair[1].duration_since(pair[0]) < interval - Duration::from_millis(10))
        .filter(|pair| !paused_between(pair[0], pair[1]))
        .collect::<Vec<_>>();
    assert!(
        too_soon.is_empty(),
        "read too often while changes continued: {too_soon:?} of {times:?}"
    );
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
