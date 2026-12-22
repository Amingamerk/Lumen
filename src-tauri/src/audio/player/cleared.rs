//! Clear queue, and its undo. What was dropped is kept here until the next
//! clear, with the radio that ran and the sources the user had picked.

use super::*;
use crate::queue::Cleared;

/// What a Clear queue dropped.
pub(super) struct ClearedQueue {
    /// What its undo is asked for under.
    number: u64,
    queue: Cleared,
    /// The radio that ran: its seed, its seeds so far, and the picks it gave.
    seed: Option<u32>,
    seeds: Vec<Uuid>,
    picks: HashSet<u32>,
    picks_for: Option<u32>,
    /// The sources picked for dropped entries, and those the web player failed.
    picked: Vec<(u32, SourceKind)>,
    web_failed: Vec<u32>,
}

impl<E: Engine> Player<E> {
    /// Drops every upcoming entry, if there are any.
    pub fn clear_queue(&mut self) -> Option<PlayerState> {
        // A radio whose songs are still awaited is ended for good.
        let awaited = self.refills.awaited == Some(self.radio);
        self.drop_radio();
        // The user asked for an empty Queue: no radio runs on, and this song
        // asks for nothing.
        let seed = self.refills.seed.take().filter(|_| !awaited);
        let seeds = std::mem::take(&mut self.refills.seeds);
        let picks = std::mem::take(&mut self.refills.picks);
        let picks_for = self.refills.picks_for.take();
        let cleared = self.queue.clear_upcoming();
        self.settle_radio();
        let queue = cleared?;
        self.clears += 1;
        let keys: HashSet<u32> = queue.keys().collect();
        let picked = self.picked.iter().filter(|(key, _)| keys.contains(key));
        let failed = self.web_failed.iter().filter(|key| keys.contains(key));
        self.cleared = Some(ClearedQueue {
            number: self.clears,
            seed,
            seeds,
            picks,
            picks_for,
            picked: picked.map(|(&key, &kind)| (key, kind)).collect(),
            web_failed: failed.copied().collect(),
            queue,
        });
        Some(self.commit())
    }

    /// The number the latest Clear queue is undone by, until it has been.
    pub fn cleared_number(&self) -> Option<u64> {
        self.cleared.as_ref().map(|cleared| cleared.number)
    }

    /// Puts back what the clear `number` dropped, behind the song it left, which
    /// goes on untouched. `None`, and nothing changes, if it is not the latest
    /// clear, or the user has since queued a song, gone to another, or started
    /// a list or a radio. Nothing is asked of any service.
    pub fn undo_clear_queue(&mut self, number: u64) -> Option<PlayerState> {
        // A radio started since is the newer choice, also one still awaited.
        let radio = self.refills.awaited == Some(self.radio) || self.refills.seed.is_some();
        if radio || self.cleared_number() != Some(number) {
            return None;
        }
        let cleared = self.cleared.as_ref()?;
        if !self.queue.put_back(&cleared.queue) {
            return None;
        }
        let cleared = self.cleared.take()?;
        self.refills.seed = cleared.seed;
        self.refills.seeds = cleared.seeds;
        self.refills.picks = cleared.picks;
        self.refills.picks_for = cleared.picks_for;
        self.picked.extend(cleared.picked);
        self.web_failed.extend(cleared.web_failed);
        Some(self.commit())
    }
}
