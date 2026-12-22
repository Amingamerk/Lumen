//! The play order. Pure logic: no clock, no Tauri, no catalog.

use std::collections::HashSet;

use uuid::Uuid;

mod modes;

use modes::Dice;
pub use modes::Repeat;

/// One place in the Queue. The same Track queued twice has two entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Unique per insertion and never reused, so the UI can name one entry.
    pub key: u32,
    pub track: Uuid,
    /// Whether the Recommender picked it, rather than the user.
    pub autoplay: bool,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum QueueError {
    #[error("there is no track at position {index} in a list of {len}")]
    OutOfRange { index: usize, len: usize },
    #[error("no queue entry has the key {key}")]
    UnknownEntry { key: u32 },
    #[error("the entry {key} is playing or has played, so it cannot be removed")]
    NotUpcoming { key: u32 },
}

/// What clearing the upcoming entries dropped, enough to put them back.
#[derive(Debug, Clone)]
pub struct Cleared {
    /// The key of the entry they waited behind.
    current: u32,
    upcoming: Vec<Entry>,
    list: Vec<Entry>,
    shuffled: bool,
    ordered: usize,
}

impl Cleared {
    /// The keys of the dropped entries, in the order they were to play.
    pub fn keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.upcoming.iter().map(|entry| entry.key)
    }
}

/// Entries in play order with one of them current. History is the entries before
/// the current one. The list order is kept beside the play order, which differs
/// from it once shuffle has been on.
#[derive(Debug, Default)]
pub struct Queue {
    entries: Vec<Entry>,
    /// Index of the current entry; 0 while the Queue is empty.
    current: usize,
    next_key: u32,
    revision: u64,
    repeat: Repeat,
    /// Every entry in list order, which shuffle leaves alone. Without shuffle,
    /// the Queue starts over in this order.
    list: Vec<Entry>,
    shuffled: bool,
    /// While shuffled: how many entries at the front of the play order were
    /// there before shuffle was turned on. They are shuffled when the Queue
    /// starts over.
    ordered: usize,
    dice: Dice,
    /// The keys, in play order, of the pass before this one, which going back
    /// from the first entry returns to.
    pass_before: Option<Vec<u32>>,
    /// The same for the pass that going back left, so that a shuffled Queue
    /// goes on to it again.
    pass_after: Option<Vec<u32>>,
}

impl Queue {
    /// Replaces the whole Queue and makes `tracks[start]` current.
    pub fn replace(&mut self, tracks: Vec<Uuid>, start: usize) -> Result<(), QueueError> {
        let entries = tracks.into_iter().map(|track| (track, false)).collect();
        self.replace_inner(entries, start, true)
    }

    /// Restores a saved play order without reshuffling it, even when shuffle is
    /// on. The saved order is the one the user was already listening to.
    /// Each comes with whether the Recommender picked it.
    pub fn restore_saved(
        &mut self,
        entries: Vec<(Uuid, bool)>,
        start: usize,
    ) -> Result<(), QueueError> {
        self.replace_inner(entries, start, false)
    }

    fn replace_inner(
        &mut self,
        tracks: Vec<(Uuid, bool)>,
        start: usize,
        reshuffle: bool,
    ) -> Result<(), QueueError> {
        if start >= tracks.len() {
            return Err(QueueError::OutOfRange {
                index: start,
                len: tracks.len(),
            });
        }
        self.entries.clear();
        for (track, autoplay) in tracks {
            let entry = self.entry(track, autoplay);
            self.entries.push(entry);
        }
        self.current = start;
        self.list.clone_from(&self.entries);
        self.forget_passes();
        self.ordered = if self.shuffled { self.current + 1 } else { 0 };
        if reshuffle {
            self.shuffle_replaced();
        }
        self.revision += 1;
        Ok(())
    }

    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.current)
    }

    /// The entries before the current one, oldest first.
    pub fn history(&self) -> &[Entry] {
        &self.entries[..self.current]
    }

    /// The entries after the current one.
    pub fn upcoming(&self) -> &[Entry] {
        self.entries.get(self.current + 1..).unwrap_or_default()
    }

    /// Puts a Recommender pick at the end.
    pub fn append_autoplay(&mut self, track: Uuid) {
        let entry = self.entry(track, true);
        self.entries.push(entry);
        self.list.push(entry);
        self.revision += 1;
    }

    /// Puts a song right after the current entry, ahead of what was queued
    /// before. On an empty Queue it becomes the only entry. Returns its key.
    pub fn insert_next(&mut self, track: Uuid) -> u32 {
        let entry = self.entry(track, false);
        let key = entry.key;
        let at = if self.entries.is_empty() {
            0
        } else {
            self.current + 1
        };
        self.list.insert(self.after_current_in_list(), entry);
        self.entries.insert(at, entry);
        self.revision += 1;
        key
    }

    /// Puts a song after the entries the user queued and ahead of the
    /// Recommender's picks. Returns its key.
    pub fn insert_last(&mut self, track: Uuid) -> u32 {
        let entry = self.entry(track, false);
        let key = entry.key;
        let start = if self.entries.is_empty() {
            0
        } else {
            self.current + 1
        };
        let in_list = before_picks(&self.list, self.after_current_in_list());
        self.list.insert(in_list, entry);
        let at = before_picks(&self.entries, start);
        self.entries.insert(at, entry);
        self.revision += 1;
        key
    }

    /// Makes `track` the current entry of an empty Queue under a key that
    /// `clear` handed out, for the song that is already playing.
    pub fn adopt(&mut self, key: u32, track: Uuid) {
        let entry = Entry {
            key,
            track,
            autoplay: false,
        };
        self.entries = vec![entry];
        self.list = vec![entry];
        self.forget_passes();
        self.current = 0;
        self.revision += 1;
    }

    /// The key the next entry added gets: every entry added from now on has it
    /// or a higher one.
    pub fn next_key(&self) -> u32 {
        self.next_key
    }

    /// Makes `tracks` the upcoming entries, as picks. The upcoming entries the
    /// user added since `keep_from`, a [`Self::next_key`], stay ahead of them.
    pub fn replace_upcoming(&mut self, tracks: Vec<Uuid>, keep_from: u32) {
        let from = (self.current + 1).min(self.entries.len());
        let mut dropped = HashSet::new();
        for entry in self.entries.split_off(from) {
            if entry.key >= keep_from && !entry.autoplay {
                self.entries.push(entry);
            } else {
                dropped.insert(entry.key);
            }
        }
        self.list.retain(|entry| !dropped.contains(&entry.key));
        for track in tracks {
            let entry = self.entry(track, true);
            self.entries.push(entry);
            self.list.push(entry);
        }
        self.revision += 1;
    }

    /// Takes one upcoming entry out.
    pub fn remove(&mut self, key: u32) -> Result<(), QueueError> {
        let at = self.index_of(key)?;
        if at <= self.current {
            return Err(QueueError::NotUpcoming { key });
        }
        self.entries.remove(at);
        self.list.retain(|entry| entry.key != key);
        self.revision += 1;
        Ok(())
    }

    /// Drops every upcoming entry. Returns what there was, if anything, so
    /// that [`Self::put_back`] can undo it.
    pub fn clear_upcoming(&mut self) -> Option<Cleared> {
        let current = self.current()?.key;
        let keep = self.current + 1;
        if self.entries.len() == keep {
            return None;
        }
        let list = self.list.clone();
        let upcoming = self.entries.split_off(keep);
        let dropped: HashSet<u32> = upcoming.iter().map(|e| e.key).collect();
        self.list.retain(|entry| !dropped.contains(&entry.key));
        self.revision += 1;
        Some(Cleared {
            current,
            upcoming,
            list,
            shuffled: self.shuffled,
            ordered: self.ordered,
        })
    }

    /// Puts cleared entries back behind the entry they waited behind, if it is
    /// still current and nothing waits behind it now. They take the shuffle
    /// setting there is now. Returns whether they went back.
    pub fn put_back(&mut self, cleared: &Cleared) -> bool {
        let current = self.current().map(|entry| entry.key);
        if current != Some(cleared.current) || !self.upcoming().is_empty() {
            return false;
        }
        let shuffled = self.shuffled;
        self.entries.extend_from_slice(&cleared.upcoming);
        // Played picks may have been forgotten since: they stay forgotten.
        let held: HashSet<u32> = self.entries.iter().map(|e| e.key).collect();
        self.list.clone_from(&cleared.list);
        self.list.retain(|entry| held.contains(&entry.key));
        self.shuffled = cleared.shuffled;
        self.ordered = cleared.ordered;
        self.set_shuffle(shuffled);
        self.revision += 1;
        true
    }

    /// Empties the Queue and returns a key no entry has had, for what plays
    /// outside it.
    pub fn clear(&mut self) -> u32 {
        self.entries.clear();
        self.list.clear();
        self.forget_passes();
        self.current = 0;
        self.revision += 1;
        let key = self.next_key;
        self.next_key += 1;
        key
    }

    /// Makes the next entry current, starting over after the last one when the
    /// whole Queue repeats. `false` when there is none.
    pub fn advance(&mut self) -> bool {
        if !self.upcoming().is_empty() {
            self.current += 1;
        } else if self.repeat == Repeat::All && !self.entries.is_empty() {
            self.wrap();
        } else {
            return false;
        }
        self.revision += 1;
        true
    }

    /// Makes the entry that played before current. From the first entry of a
    /// Queue that started over, that is the one the pass before ended on, one
    /// pass back at most. `false` when there is none.
    pub fn retreat(&mut self) -> bool {
        if self.current > 0 {
            self.current -= 1;
        } else if !self.return_to_pass_before() {
            return false;
        }
        self.revision += 1;
        true
    }

    /// Makes the entry `key`, upcoming or played, current. An upcoming one
    /// leaves those before it in the history, as pressing Next that often
    /// would; a played one puts everything after it back to waiting, as
    /// pressing Previous would. No entry is added, removed or moved, so the
    /// order of what waits is the one it had. Returns whether the current
    /// entry changed.
    pub fn jump_to(&mut self, key: u32) -> Result<bool, QueueError> {
        let at = self.index_of(key)?;
        if at == self.current {
            return Ok(false);
        }
        self.current = at;
        self.revision += 1;
        Ok(true)
    }

    /// Moves the upcoming entry `key` in front of `before`, or to the end when
    /// that is `None`. A played or current anchor means the front of the
    /// upcoming entries, and a played or current `key` stays where it is.
    /// Returns whether the order changed.
    pub fn move_before(&mut self, key: u32, before: Option<u32>) -> Result<bool, QueueError> {
        let from = self.index_of(key)?;
        let anchor = before.map(|key| self.index_of(key)).transpose()?;
        if from <= self.current {
            return Ok(false);
        }
        // The index the entry goes in front of, never ahead of the current one.
        let gap = anchor.map_or(self.entries.len(), |at| at.max(self.current + 1));
        if gap == from || gap == from + 1 {
            return Ok(false);
        }
        let entry = self.entries.remove(from);
        let to = if gap > from { gap - 1 } else { gap };
        self.entries.insert(to, entry);
        // A drag made while shuffled changes the play order only. Without
        // shuffle, the list order takes it too: behind the same song.
        if !self.shuffled {
            let behind = self.entries[to - 1].key;
            self.list.retain(|e| e.key != entry.key);
            let at = self.list.iter().position(|e| e.key == behind);
            self.list.insert(at.map_or(0, |at| at + 1), entry);
        }
        self.revision += 1;
        Ok(true)
    }

    /// The place in the list right after the current entry.
    fn after_current_in_list(&self) -> usize {
        let current = self.current().map(|entry| entry.key);
        let at = self.list.iter().position(|e| Some(e.key) == current);
        at.map_or(0, |at| at + 1)
    }

    fn entry(&mut self, track: Uuid, autoplay: bool) -> Entry {
        let key = self.next_key;
        self.next_key += 1;
        Entry {
            key,
            track,
            autoplay,
        }
    }

    fn index_of(&self, key: u32) -> Result<usize, QueueError> {
        self.entries
            .iter()
            .position(|entry| entry.key == key)
            .ok_or(QueueError::UnknownEntry { key })
    }

    /// Forgets the oldest of the Recommender's picks in the history beyond
    /// `cap`, but never the entry `keep`. A Queue that repeats plays its
    /// history again, so it forgets nothing. Returns whether any went.
    pub fn forget_played_picks(&mut self, cap: usize, keep: Option<u32>) -> bool {
        if self.repeat != Repeat::Off {
            return false;
        }
        let picks = self.history().iter().filter(|e| e.autoplay).count();
        let gone: HashSet<u32> = self
            .history()
            .iter()
            .filter(|e| e.autoplay && Some(e.key) != keep)
            .take(picks.saturating_sub(cap))
            .map(|e| e.key)
            .collect();
        if gone.is_empty() {
            return false;
        }
        let front = &self.entries[..self.ordered.min(self.entries.len())];
        self.ordered -= front.iter().filter(|e| gone.contains(&e.key)).count();
        self.entries.retain(|e| !gone.contains(&e.key));
        self.list.retain(|e| !gone.contains(&e.key));
        self.current -= gone.len();
        self.forget_passes();
        self.revision += 1;
        true
    }

    /// Grows with every change.
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

/// Where a song the user adds goes: ahead of the first pick from `start` on, or
/// at the end.
fn before_picks(entries: &[Entry], start: usize) -> usize {
    entries[start..]
        .iter()
        .position(|e| e.autoplay)
        .map_or(entries.len(), |n| start + n)
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
