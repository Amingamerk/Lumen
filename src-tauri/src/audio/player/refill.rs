//! Refills: when the Queue is about to run out, it asks for songs to go on with,
//! seeded by the last song the user queued, or by a running radio's latest song
//! that was not skipped. A new list ends a refill that waits, which then changes
//! nothing.

use std::collections::HashSet;
use std::time::Duration;

use super::*;
use crate::recs::skip_under;

/// One refill, while its songs are awaited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefillTicket {
    /// The radio count when it was asked for: a new list moves it on.
    radio: u64,
}

/// The refill the Queue asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refill {
    pub ticket: RefillTicket,
    /// The song the next picks are to be like.
    pub seed: Uuid,
}

/// A Queue with no more than this many songs to come is about to run out.
const REFILL_AT: usize = AUTOPLAY_AHEAD;

/// What the player remembers between refills.
#[derive(Default)]
pub(super) struct Refills {
    /// The entry that has asked: each asks once.
    asked: Option<u32>,
    /// The radio whose songs are awaited, by its number. A newer radio count
    /// ends the wait.
    awaited: Option<u64>,
    /// The seed entry of the radio that runs, while the Queue holds it.
    pub(super) seed: Option<u32>,
    /// The entries whose play was not a skip.
    heard: HashSet<u32>,
}

impl<E: Engine> Player<E> {
    /// The refill the playing song asks for, if it asks for one now.
    pub fn due_refill(&mut self) -> Option<Refill> {
        let key = self.queue.current()?.key;
        let sounding = self.playing && self.phase == Phase::Open;
        if !sounding
            || !self.takes_picks()
            || self.queue.upcoming().len() > REFILL_AT
            || self.refills.asked == Some(key)
        {
            return None;
        }
        let seed = self.refill_seed()?;
        self.refills.asked = Some(key);
        Some(Refill {
            ticket: RefillTicket { radio: self.radio },
            seed,
        })
    }

    /// Whether the songs of `ticket`'s refill are still to come: its Queue is
    /// the one there is, it goes on playing and repeat is off.
    pub fn wants_refill(&self, ticket: RefillTicket) -> bool {
        ticket.radio == self.radio && self.playing && self.takes_picks()
    }

    /// What the songs of `ticket`'s refill are picked after. `None` once they
    /// are not wanted; the song that plays next on that Queue may ask again.
    pub fn refill_context(&mut self, ticket: RefillTicket) -> Option<RadioContext> {
        if !self.wants_refill(ticket) {
            if ticket.radio == self.radio {
                self.refills.asked = None;
            }
            return None;
        }
        let ids = |entries: &[Entry]| entries.iter().map(|e| e.track).collect();
        Some(RadioContext {
            recently_played: self.recent_autoplay_history(),
            history: ids(self.queue.history()),
            current: self.queue.current()?.track,
            upcoming: ids(self.queue.upcoming()),
        })
    }

    /// Appends `songs`, picked after `context`, as picks. `None`, and nothing
    /// changes, if they are not wanted any more, if the Queue has moved since,
    /// so they must be picked again, or if each is queued already.
    pub fn finish_refill(
        &mut self,
        ticket: RefillTicket,
        context: &RadioContext,
        mut songs: Vec<Uuid>,
    ) -> Option<PlayerState> {
        if self.refill_context(ticket).as_ref() != Some(context) {
            return None;
        }
        songs.retain(|song| *song != context.current && !context.upcoming.contains(song));
        if songs.is_empty() {
            return None;
        }
        for song in songs {
            self.queue.append_autoplay(song);
        }
        Some(self.commit())
    }

    /// The radio of `ticket` has had its say, with songs or without. Its seed
    /// asks for no refill: that would ask the services a second time.
    pub fn end_radio(&mut self, ticket: RadioTicket) {
        if !self.awaits_radio(ticket) {
            return;
        }
        self.settle_radio();
        if let Some(wake) = &self.wake {
            wake();
        }
    }

    /// The current song needs no refill of its own.
    pub(super) fn settle_radio(&mut self) {
        self.refills.awaited = None;
        self.refills.asked = self.queue.current().map(|entry| entry.key);
    }

    /// A radio has been asked for: nothing is refilled until its songs are in.
    pub(super) fn await_radio(&mut self) {
        self.refills.awaited = Some(self.radio);
    }

    /// A play that was not a skip, which may seed a running radio.
    pub(super) fn note_heard(&mut self, key: u32, listened: Duration, finished: bool) {
        if finished || listened >= skip_under() {
            self.refills.heard.insert(key);
        }
    }

    /// Whether picks may be added to the Queue.
    fn takes_picks(&self) -> bool {
        self.queue.repeat() == Repeat::Off
            && self.queue.current().is_some()
            && self.refills.awaited != Some(self.radio)
    }

    /// A running radio goes by its latest song, the seed or a pick, that was
    /// not skipped, and by its seed until there is one. Otherwise it is the
    /// last of the user's own songs, in play order.
    fn refill_seed(&self) -> Option<Uuid> {
        let current = self.queue.current()?;
        let passed = || self.queue.history().iter().chain([current]);
        if let Some(seed) = passed().position(|e| Some(e.key) == self.refills.seed) {
            let radio: Vec<&Entry> = passed().skip(seed).collect();
            let heard = radio.iter().rev().find(|entry| {
                let of_radio = entry.autoplay || Some(entry.key) == self.refills.seed;
                of_radio && self.was_heard(entry.key)
            });
            return heard.or_else(|| radio.first()).map(|entry| entry.track);
        }
        let mut all = passed().chain(self.queue.upcoming());
        let own = all.rfind(|entry| !entry.autoplay);
        Some(own.unwrap_or(current).track)
    }

    fn was_heard(&self, key: u32) -> bool {
        self.refills.heard.contains(&key)
            || self
                .listened(key)
                .is_some_and(|listened| listened >= skip_under())
    }
}

#[cfg(test)]
mod tests;
