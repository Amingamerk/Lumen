//! The copy the Recommender and the pages share.

use std::sync::Arc;

use super::*;
use crate::library::testing::{memory, song};
use crate::recs::{LibraryRecommender, Logins, home_rows};

#[test]
fn a_copy_is_reused_until_what_it_was_read_from_changes() {
    let (library, _) = memory();
    library.keep(&song(1)).unwrap();
    let shared = SharedCopy::default();

    let first = shared.current(&library).unwrap();
    library.create_playlist("Mix").unwrap();
    assert!(Arc::ptr_eq(&first, &shared.current(&library).unwrap()));

    library.like(&song(1)).unwrap();
    let after = shared.current(&library).unwrap();
    assert!(!Arc::ptr_eq(&first, &after));
    assert!(after.listening.songs[0].liked);
}

#[test]
fn the_recommender_and_the_pages_read_the_library_once() {
    let (library, _) = memory();
    library.keep(&song(1)).unwrap();
    let library = Arc::new(library);
    let shared = SharedCopy::default();
    let recommender = LibraryRecommender::new(Arc::clone(&library), shared.clone());

    recommender.refresh();
    let read = shared.held().expect("the recommender has read");
    let page = shared.current(&library).unwrap();
    home_rows(&library, &page, &Logins::default()).unwrap();

    assert!(Arc::ptr_eq(&read, &shared.current(&library).unwrap()));
}
