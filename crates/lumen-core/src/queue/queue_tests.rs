use super::*;

fn id(n: u32) -> Uuid {
    Uuid::from_u128(u128::from(n))
}

fn queue(tracks: &[u32], start: usize) -> Queue {
    let mut queue = Queue::default();
    queue
        .replace(tracks.iter().copied().map(id).collect(), start)
        .unwrap();
    queue
}

/// Tracks 1..=5, starting at the given index.
fn five(start: usize) -> Queue {
    queue(&[1, 2, 3, 4, 5], start)
}

#[test]
fn only_the_oldest_played_picks_beyond_the_cap_are_forgotten() {
    let mut queue = queue(&[1], 0);
    for n in 2..=8 {
        queue.append_autoplay(id(n));
    }
    let at = queue.entries[6].key;
    queue.jump_to(at).unwrap();
    let kept = queue.history()[1].key;

    assert!(queue.forget_played_picks(3, Some(kept)));

    assert_eq!(numbers(queue.history()), [1, 2, 5, 6]);
    assert_eq!(queue.current().unwrap().track, id(7));
    assert_eq!(numbers(queue.upcoming()), [8]);
    assert_eq!(queue.list.len(), 6);
    assert!(!queue.forget_played_picks(3, Some(kept)));
}

#[test]
fn a_queue_that_repeats_forgets_no_picks() {
    let mut queue = queue(&[1], 0);
    for n in 2..=8 {
        queue.append_autoplay(id(n));
    }
    let at = queue.entries[7].key;
    queue.jump_to(at).unwrap();
    queue.set_repeat(Repeat::All);

    assert!(!queue.forget_played_picks(3, None));
    assert_eq!(queue.history().len(), 7);
}

fn numbers(entries: &[Entry]) -> Vec<u128> {
    entries.iter().map(|e| e.track.as_u128()).collect()
}

fn current(queue: &Queue) -> u128 {
    queue.current().unwrap().track.as_u128()
}

/// The key of the first entry holding track `n`.
fn key(queue: &Queue, n: u32) -> u32 {
    queue.entries.iter().find(|e| e.track == id(n)).unwrap().key
}

#[test]
fn a_new_queue_is_empty() {
    let mut queue = Queue::default();

    assert_eq!(queue.current(), None);
    assert!(queue.upcoming().is_empty());
    assert!(queue.history().is_empty());
    assert!(!queue.advance());
    assert!(!queue.retreat());
    assert_eq!(queue.revision(), 0);
}

#[test]
fn replace_starts_at_the_chosen_track() {
    let mut queue = five(2);

    assert_eq!(current(&queue), 3);
    assert_eq!(numbers(queue.upcoming()), [4, 5]);
    assert_eq!(numbers(queue.history()), [1, 2]);
    assert!(queue.retreat());
    assert_eq!(current(&queue), 2);
}

#[test]
fn restoring_a_shuffled_queue_keeps_its_saved_play_order() {
    let mut queue = Queue::default();
    queue.set_shuffle(true);

    let saved = vec![(id(1), false), (id(2), false), (id(3), false)];
    queue.restore_saved(saved, 1).unwrap();

    assert_eq!(current(&queue), 2);
    assert_eq!(numbers(queue.history()), [1]);
    assert_eq!(numbers(queue.upcoming()), [3]);
    assert!(queue.shuffled());
    queue.set_shuffle(false);
    assert_eq!(numbers(&queue.entries), [1, 2, 3]);
}

#[test]
fn replace_past_the_end_keeps_the_old_queue() {
    let mut queue = five(1);
    let revision = queue.revision();

    let result = queue.replace((1..=5).map(id).collect(), 5);

    assert_eq!(result, Err(QueueError::OutOfRange { index: 5, len: 5 }));
    assert_eq!(current(&queue), 2);
    assert_eq!(queue.revision(), revision);
}

#[test]
fn replace_rejects_an_empty_list() {
    assert_eq!(
        Queue::default().replace(Vec::new(), 0),
        Err(QueueError::OutOfRange { index: 0, len: 0 })
    );
}

#[test]
fn keys_are_never_reused_across_replacements() {
    let mut queue = five(0);
    let old: Vec<u32> = queue.entries.iter().map(|e| e.key).collect();

    queue.replace((1..=5).map(id).collect(), 0).unwrap();

    assert!(queue.entries.iter().all(|e| !old.contains(&e.key)));
}

#[test]
fn replaced_entries_are_not_autoplay() {
    assert!(five(0).entries.iter().all(|e| !e.autoplay));
}

#[test]
fn an_autoplay_pick_goes_to_the_end_marked_and_with_a_new_key() {
    let mut queue = five(4);
    let revision = queue.revision();

    queue.append_autoplay(id(1));

    let added = *queue.upcoming().last().unwrap();
    assert_eq!((added.track, added.autoplay), (id(1), true));
    assert!(queue.history().iter().all(|e| e.key != added.key));
    assert_ne!(added.key, queue.current().unwrap().key);
    assert_eq!(queue.revision(), revision + 1);
    assert_eq!(current(&queue), 5);
}

#[test]
fn the_same_track_twice_gets_two_entries_that_move_separately() {
    let mut queue = queue(&[9, 1, 2, 1], 0);
    let first = queue.upcoming()[0].key;
    let second = queue.upcoming()[2].key;
    assert_ne!(first, second);

    assert_eq!(queue.move_before(second, Some(first)), Ok(true));

    let keys: Vec<u32> = queue.upcoming().iter().map(|e| e.key).collect();
    assert_eq!(keys[..2], [second, first]);
    assert_eq!(numbers(queue.upcoming()), [1, 1, 2]);
}

#[test]
fn advance_stops_at_the_last_entry() {
    let mut queue = five(4);

    assert!(!queue.advance());

    assert_eq!(current(&queue), 5);
    assert!(queue.upcoming().is_empty());
}

#[test]
fn retreat_stops_at_the_first_entry() {
    let mut queue = five(0);

    assert!(!queue.retreat());

    assert_eq!(current(&queue), 1);
}

#[test]
fn jumping_to_an_upcoming_entry_leaves_the_ones_before_it_in_the_history() {
    let mut queue = five(0);
    let revision = queue.revision();

    assert_eq!(queue.jump_to(key(&queue, 4)), Ok(true));

    assert_eq!(current(&queue), 4);
    assert_eq!(numbers(queue.history()), [1, 2, 3]);
    assert_eq!(numbers(queue.upcoming()), [5]);
    assert_eq!(queue.revision(), revision + 1);
}

#[test]
fn jumping_to_a_played_entry_moves_back_and_keeps_every_entry_after_it() {
    let mut queue = five(3);

    assert_eq!(queue.jump_to(key(&queue, 2)), Ok(true));

    assert_eq!(current(&queue), 2);
    assert_eq!(numbers(queue.history()), [1]);
    assert_eq!(numbers(queue.upcoming()), [3, 4, 5]);
}

#[test]
fn jumping_to_the_current_entry_changes_nothing() {
    let mut queue = five(2);
    let revision = queue.revision();

    assert_eq!(queue.jump_to(key(&queue, 3)), Ok(false));

    assert_eq!(current(&queue), 3);
    assert_eq!(queue.revision(), revision);
}

#[test]
fn jumping_to_an_unknown_entry_is_refused_and_changes_nothing() {
    let mut queue = five(1);
    let revision = queue.revision();

    assert_eq!(
        queue.jump_to(999),
        Err(QueueError::UnknownEntry { key: 999 })
    );

    assert_eq!(current(&queue), 2);
    assert_eq!(queue.revision(), revision);
}

#[test]
fn a_jump_keeps_the_autoplay_marks_and_the_keys() {
    let mut queue = five(0);
    queue.append_autoplay(id(9));
    let pick = queue.upcoming().last().unwrap().key;

    assert_eq!(queue.jump_to(pick), Ok(true));

    let now = queue.current().unwrap();
    assert_eq!((now.key, now.track, now.autoplay), (pick, id(9), true));
    assert_eq!(numbers(queue.history()), [1, 2, 3, 4, 5]);
    assert!(queue.upcoming().is_empty());
}

#[test]
fn moves_an_upcoming_entry_before_another() {
    let mut queue = five(0);

    let moved = queue.move_before(key(&queue, 5), Some(key(&queue, 3)));

    assert_eq!(moved, Ok(true));
    assert_eq!(current(&queue), 1);
    assert_eq!(numbers(queue.upcoming()), [2, 5, 3, 4]);
}

#[test]
fn moves_an_entry_further_back() {
    let mut queue = five(0);

    queue
        .move_before(key(&queue, 2), Some(key(&queue, 5)))
        .unwrap();

    assert_eq!(numbers(queue.upcoming()), [3, 4, 2, 5]);
}

#[test]
fn no_anchor_moves_to_the_end() {
    let mut queue = five(0);

    assert_eq!(queue.move_before(key(&queue, 2), None), Ok(true));

    assert_eq!(numbers(queue.upcoming()), [3, 4, 5, 2]);
}

#[test]
fn dropping_in_place_changes_nothing() {
    let mut queue = five(0);
    let revision = queue.revision();
    let (three, four, five) = (key(&queue, 3), key(&queue, 4), key(&queue, 5));

    assert_eq!(queue.move_before(three, Some(three)), Ok(false));
    assert_eq!(queue.move_before(three, Some(four)), Ok(false));
    assert_eq!(queue.move_before(five, None), Ok(false));

    assert_eq!(numbers(queue.upcoming()), [2, 3, 4, 5]);
    assert_eq!(queue.revision(), revision);
}

#[test]
fn a_played_or_current_entry_does_not_move() {
    let mut queue = five(2);

    assert_eq!(queue.move_before(key(&queue, 1), None), Ok(false));
    assert_eq!(queue.move_before(key(&queue, 3), None), Ok(false));

    assert_eq!(numbers(&queue.entries), [1, 2, 3, 4, 5]);
}

#[test]
fn a_played_anchor_means_the_front() {
    let mut queue = five(0);
    queue.advance();
    queue.advance();

    let moved = queue.move_before(key(&queue, 5), Some(key(&queue, 2)));

    assert_eq!(moved, Ok(true));
    assert_eq!(current(&queue), 3);
    assert_eq!(numbers(queue.upcoming()), [5, 4]);
    assert_eq!(numbers(queue.history()), [1, 2]);
}

#[test]
fn unknown_keys_are_rejected() {
    let mut queue = five(0);
    let unknown = Err(QueueError::UnknownEntry { key: 999 });

    assert_eq!(queue.move_before(999, None), unknown);
    assert_eq!(queue.move_before(key(&queue, 3), Some(999)), unknown);

    assert_eq!(numbers(queue.upcoming()), [2, 3, 4, 5]);
}

#[test]
fn revision_bumps_only_on_change() {
    let mut queue = five(0);
    assert_eq!(queue.revision(), 1);

    queue.advance();
    assert_eq!(queue.revision(), 2);
    queue.retreat();
    assert_eq!(queue.revision(), 3);
    queue.retreat();
    assert_eq!(queue.revision(), 3);
    queue
        .move_before(key(&queue, 5), Some(key(&queue, 2)))
        .unwrap();
    assert_eq!(queue.revision(), 4);
    queue
        .move_before(key(&queue, 5), Some(key(&queue, 2)))
        .unwrap();
    assert_eq!(queue.revision(), 4);
}

#[test]
fn play_next_on_an_empty_upcoming_list_goes_right_after_current() {
    let mut queue = five(4);
    let revision = queue.revision();

    let key = queue.insert_next(id(9));

    assert_eq!(numbers(queue.upcoming()), [9]);
    assert_eq!(queue.upcoming()[0].key, key);
    assert!(!queue.upcoming()[0].autoplay);
    assert_eq!(current(&queue), 5);
    assert_eq!(queue.revision(), revision + 1);
}

#[test]
fn two_play_nexts_keep_the_last_one_first() {
    let mut queue = five(0);

    queue.insert_next(id(8));
    queue.insert_next(id(9));

    assert_eq!(numbers(queue.upcoming()), [9, 8, 2, 3, 4, 5]);
    assert_eq!(current(&queue), 1);
}

#[test]
fn add_to_queue_goes_after_the_users_entries_and_before_the_picks() {
    let mut queue = five(3);
    queue.append_autoplay(id(7));

    queue.insert_last(id(8));
    queue.insert_last(id(9));

    assert_eq!(numbers(queue.upcoming()), [5, 8, 9, 7]);
}

#[test]
fn the_same_track_queued_twice_is_two_entries_with_unique_keys() {
    let mut queue = five(0);

    let first = queue.insert_next(id(2));
    let second = queue.insert_last(id(2));

    assert_ne!(first, second);
    let keys: Vec<u32> = queue.entries.iter().map(|e| e.key).collect();
    let mut unique = keys.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), keys.len());
}

#[test]
fn removing_an_unknown_key_errors_and_changes_nothing() {
    let mut queue = five(0);
    let revision = queue.revision();

    assert_eq!(
        queue.remove(999),
        Err(QueueError::UnknownEntry { key: 999 })
    );

    assert_eq!(queue.revision(), revision);
    assert_eq!(numbers(&queue.entries), [1, 2, 3, 4, 5]);
}

#[test]
fn the_current_and_played_entries_cannot_be_removed() {
    let mut queue = five(2);

    assert_eq!(
        queue.remove(key(&queue, 3)),
        Err(QueueError::NotUpcoming {
            key: key(&queue, 3)
        })
    );
    assert_eq!(
        queue.remove(key(&queue, 1)),
        Err(QueueError::NotUpcoming {
            key: key(&queue, 1)
        })
    );
    assert_eq!(numbers(&queue.entries), [1, 2, 3, 4, 5]);
}

#[test]
fn removing_an_upcoming_entry_keeps_the_rest_and_never_reuses_its_key() {
    let mut queue = five(0);
    let gone = key(&queue, 3);
    let revision = queue.revision();

    queue.remove(gone).unwrap();

    assert_eq!(numbers(queue.upcoming()), [2, 4, 5]);
    assert_eq!(queue.revision(), revision + 1);
    assert!(queue.insert_next(id(3)) != gone);
}

#[test]
fn clearing_keeps_the_current_entry_and_the_history() {
    let mut queue = five(2);

    assert!(queue.clear_upcoming().is_some());

    assert_eq!(current(&queue), 3);
    assert_eq!(numbers(queue.history()), [1, 2]);
    assert!(queue.upcoming().is_empty());
}

#[test]
fn clearing_nothing_changes_nothing() {
    let mut queue = five(4);
    let revision = queue.revision();

    assert!(queue.clear_upcoming().is_none());

    assert_eq!(queue.revision(), revision);
}

#[test]
fn reordering_by_key_works_after_an_insert() {
    let mut queue = five(0);
    let added = queue.insert_next(id(9));

    queue.move_before(key(&queue, 5), Some(added)).unwrap();
    queue.move_before(added, None).unwrap();

    assert_eq!(numbers(queue.upcoming()), [5, 2, 3, 4, 9]);
}

#[test]
fn an_adopted_song_is_current_under_its_old_key() {
    let mut queue = Queue::default();
    let key = queue.clear();

    queue.adopt(key, id(4));
    let next = queue.insert_next(id(5));

    assert_eq!((queue.current().unwrap().key, current(&queue)), (key, 4));
    assert_ne!(next, key);
    assert_eq!(numbers(queue.upcoming()), [5]);
}

#[test]
fn replacing_the_upcoming_keeps_the_current_entry_and_the_history() {
    let mut queue = five(2);
    queue.append_autoplay(id(6));
    let (current_key, mark) = (queue.current().unwrap().key, queue.next_key());
    let revision = queue.revision();

    queue.replace_upcoming(vec![id(8), id(9)], mark);

    assert_eq!(numbers(queue.history()), [1, 2]);
    assert_eq!(queue.current().unwrap().key, current_key);
    assert_eq!(numbers(queue.upcoming()), [8, 9]);
    assert!(queue.upcoming().iter().all(|e| e.autoplay && e.key >= mark));
    assert_eq!(queue.revision(), revision + 1);
}

#[test]
fn songs_queued_since_the_mark_stay_ahead_of_the_new_ones() {
    let mut queue = five(0);
    let before = queue.insert_next(id(6));
    let mark = queue.next_key();
    let next = queue.insert_next(id(7));
    let last = queue.insert_last(id(8));
    queue.append_autoplay(id(9));

    queue.replace_upcoming(vec![id(10)], mark);

    let upcoming = queue.upcoming();
    assert_eq!(numbers(upcoming), [7, 8, 10]);
    assert_eq!([upcoming[0].key, upcoming[1].key], [next, last]);
    assert!(upcoming.iter().all(|e| e.key != before));
    // A song added now still goes ahead of the new picks.
    queue.insert_last(id(11));
    assert_eq!(numbers(queue.upcoming()), [7, 8, 11, 10]);
}

#[test]
fn replaced_entries_are_gone_from_the_next_pass_too() {
    let mut queue = five(1);
    queue.set_repeat(Repeat::All);
    let mark = queue.next_key();
    queue.replace_upcoming(vec![id(8)], mark);

    assert!(queue.advance());
    assert!(queue.advance());

    assert_eq!(current(&queue), 1);
    assert_eq!(numbers(queue.upcoming()), [2, 8]);
}

#[test]
fn turning_shuffle_off_after_replacing_the_upcoming_brings_nothing_back() {
    let mut queue = five(1);
    queue.set_shuffle(true);
    let mark = queue.next_key();
    queue.replace_upcoming(vec![id(8), id(9)], mark);

    queue.set_shuffle(false);

    assert_eq!(numbers(queue.upcoming()), [8, 9]);
    assert_eq!(current(&queue), 2);
}

#[test]
fn moves_across_a_5000_entry_queue() {
    let tracks: Vec<u32> = (1..=5_000).collect();
    let mut queue = queue(&tracks, 0);

    queue
        .move_before(key(&queue, 5_000), Some(key(&queue, 2)))
        .unwrap();

    let upcoming = numbers(queue.upcoming());
    assert_eq!(upcoming.len(), 4_999);
    assert_eq!(upcoming[..3], [5_000, 2, 3]);
    assert_eq!(upcoming.last(), Some(&4_999));
}

/// The entries as they play and as they are listed.
fn orders(queue: &Queue) -> (Vec<Entry>, Vec<Entry>) {
    (queue.entries.clone(), queue.list.clone())
}

/// Tracks 1..=5 at the second, shuffled, with a pick behind them.
fn shuffled_five() -> Queue {
    let mut queue = Queue::seeded(7);
    queue.replace((1..=5).map(id).collect(), 1).unwrap();
    queue.set_shuffle(true);
    queue.append_autoplay(id(6));
    queue
}

#[test]
fn what_was_cleared_goes_back_as_it_was() {
    let mut queue = shuffled_five();
    let before = orders(&queue);
    let cleared = queue.clear_upcoming().unwrap();
    let revision = queue.revision();

    assert!(queue.put_back(&cleared));

    assert_eq!(orders(&queue), before);
    assert!(queue.revision() > revision);
    // Turning shuffle off still finds the list order.
    queue.set_shuffle(false);
    assert_eq!(numbers(queue.upcoming()), [3, 4, 5, 1, 6]);
}

#[test]
fn nothing_goes_back_over_what_came_since() {
    let mut queue = five(1);
    let cleared = queue.clear_upcoming().unwrap();
    let added = queue.insert_next(id(9));
    assert!(!queue.put_back(&cleared));
    assert_eq!(numbers(queue.upcoming()), [9]);

    // The new song has been taken out again: nothing of the user's is in the way.
    queue.remove(added).unwrap();
    assert!(queue.put_back(&cleared));
    assert_eq!(numbers(queue.upcoming()), [3, 4, 5]);
}

#[test]
fn nothing_goes_back_behind_another_song() {
    let mut queue = five(1);
    let cleared = queue.clear_upcoming().unwrap();
    queue.retreat();
    queue.remove(queue.upcoming()[0].key).unwrap();

    assert!(!queue.put_back(&cleared));

    queue.replace(vec![id(8)], 0).unwrap();
    assert!(!queue.put_back(&cleared));
    queue.clear();
    assert!(!queue.put_back(&cleared));
}

#[test]
fn what_goes_back_takes_the_shuffle_the_user_has_now() {
    let mut queue = shuffled_five();
    let cleared = queue.clear_upcoming().unwrap();
    queue.set_shuffle(false);

    assert!(queue.put_back(&cleared));

    assert!(!queue.shuffled());
    assert_eq!(numbers(queue.upcoming()), [3, 4, 5, 1, 6]);

    let cleared = queue.clear_upcoming().unwrap();
    queue.set_shuffle(true);
    assert!(queue.put_back(&cleared));
    let mut waiting = numbers(queue.upcoming());
    assert_eq!(waiting.pop(), Some(6));
    waiting.sort_unstable();
    assert_eq!(waiting, [1, 3, 4, 5]);
    queue.set_shuffle(false);
    assert_eq!(numbers(queue.upcoming()), [3, 4, 5, 1, 6]);
}
