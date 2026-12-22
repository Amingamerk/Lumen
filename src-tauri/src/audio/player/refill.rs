//! Refills: when the Queue is about to run out, it asks for songs to go on with,
//! seeded by the last song the user queued, or by a running radio's latest song
//! that was not skipped. A song of the user's own with nothing of theirs behind
//! it asks at once. Its songs take the place of the library picks that wait, and
//! of the picks that followed another song, but not of a pick the user has
//! reached or moved. A new list ends a refill that waits, which then changes
//! nothing. A running radio's new seed is asked about as soon as a song the
//! user chose is.

use std::collections::HashSet;
use std::time::Duration;

use super::*;
use crate::recs::skip_under;

/// One refill, while its songs are awaited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefillTicket {
    /// The radio count when it was asked for: a new list moves it on.
    radio: u64,
    /// The entry of its seed.
    seed: u32,
}

/// The refill the Queue asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refill {
    pub ticket: RefillTicket,
    /// The song the next picks are to be like.
    pub seed: Uuid,
    /// No service has had its say about the seed yet, and the user chose it
    /// with nothing of theirs after it, or a running radio has come to it:
    /// asking may not wait as long as a refill that keeps a Queue going.
    pub chosen: bool,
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
    pub(super) awaited: Option<u64>,
    /// The seed entry of the radio that runs, while the Queue holds it.
    pub(super) seed: Option<u32>,
    /// The entries whose play was not a skip.
    heard: HashSet<u32>,
    /// The seed entries whose songs were to be had.
    served: HashSet<u32>,
    /// The picks a service's songs gave, which the next ones leave waiting.
    pub(super) picks: HashSet<u32>,
    /// The seed entry those followed.
    pub(super) picks_for: Option<u32>,
    /// The entries that have been current or that the user moved, which no
    /// refill drops.
    kept: HashSet<u32>,
    /// The songs a running radio has been seeded by, the first first.
    pub(super) seeds: Vec<Uuid>,
}

impl Refills {
    /// Another Queue has taken the place of the one these were about.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Lets go of what is remembered about entries other than those `queued`.
    pub(super) fn retain(&mut self, queued: &HashSet<u32>) {
        for keys in [
            &mut self.heard,
            &mut self.served,
            &mut self.picks,
            &mut self.kept,
        ] {
            keys.retain(|key| queued.contains(key));
        }
    }

    /// The user has reached or placed the entry `key`: it stays.
    pub(super) fn keep(&mut self, key: u32) {
        self.kept.insert(key);
    }
}

impl<E: Engine> Player<E> {
    /// The refill the playing song asks for, if it asks for one now.
    pub fn due_refill(&mut self) -> Option<Refill> {
        let key = self.queue.current()?.key;
        let sounding = self.playing && self.phase == Phase::Open;
        if !sounding || !self.takes_picks() || self.refills.asked == Some(key) {
            return None;
        }
        let (seed, track) = self.refill_seed()?;
        let new = !self.refills.served.contains(&seed);
        let follows = new && self.follows_the_user();
        if !follows && self.queue.upcoming().len() > REFILL_AT {
            return None;
        }
        let chosen = follows || (new && self.radio_runs());
        self.refills.asked = Some(key);
        if self.radio_runs() && !self.refills.seeds.contains(&track) {
            self.refills.seeds.push(track);
        }
        Some(Refill {
            ticket: RefillTicket {
                radio: self.radio,
                seed,
            },
            seed: track,
            chosen,
        })
    }

    /// The songs of `ticket`'s seed are to be had: its later refills keep a
    /// Queue going.
    pub fn serve_refill(&mut self, ticket: RefillTicket) {
        if ticket.radio == self.radio {
            self.refills.served.insert(ticket.seed);
        }
    }

    /// The current song may ask again, as what `ticket` asked could not be sent
    /// yet. Not once its Queue was cleared or replaced.
    pub fn reopen_refill(&mut self, ticket: RefillTicket) {
        if ticket.radio == self.radio {
            self.refills.asked = None;
        }
    }

    /// The songs a running radio has been seeded by so far.
    pub fn radio_seeds(&self) -> Vec<Uuid> {
        if self.radio_runs() {
            self.refills.seeds.clone()
        } else {
            Vec::new()
        }
    }

    /// Whether the songs of `ticket`'s refill are still to come: its Queue is
    /// the one there is, it goes on playing and repeat is off.
    pub fn wants_refill(&self, ticket: RefillTicket) -> bool {
        // Not once the user has moved on to a song of theirs that picks are to
        // follow instead.
        let passed_over = self.follows_the_user()
            && self
                .refill_seed()
                .is_some_and(|(seed, _)| seed != ticket.seed);
        ticket.radio == self.radio && self.playing && self.takes_picks() && !passed_over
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
        Some(RadioContext {
            recently_played: self.recent_autoplay_history(),
            history: self.queue.history().iter().map(|e| e.track).collect(),
            current: self.queue.current()?.track,
            upcoming: self
                .queue
                .upcoming()
                .iter()
                .filter(|entry| !self.gives_way(entry, ticket))
                .map(|e| e.track)
                .collect(),
        })
    }

    /// Appends `songs`, picked after `context`, as picks, in place of those
    /// that give way to them. `None`, and nothing changes, if they are not
    /// wanted any more, if the Queue has moved since, so they must be picked
    /// again, or if each is queued already.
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
        let given_way: Vec<u32> = self
            .queue
            .upcoming()
            .iter()
            .filter(|entry| self.gives_way(entry, ticket))
            .map(|entry| entry.key)
            .collect();
        for key in given_way {
            // Only upcoming entries are listed, so each can be removed.
            let _ = self.queue.remove(key);
        }
        if !self.radio_runs() && self.refills.picks_for != Some(ticket.seed) {
            self.refills.picks.clear();
        }
        self.refills.picks_for = Some(ticket.seed);
        for song in songs {
            self.refills.picks.insert(self.queue.next_key());
            self.queue.append_autoplay(song);
        }
        Some(self.commit())
    }

    /// Remembers the picks a radio from `seed` has queued from the entry key
    /// `first` on.
    pub(super) fn note_radio_picks(&mut self, first: u32) {
        let seed = self.refills.seed;
        self.refills.picks = self
            .queue
            .upcoming()
            .iter()
            .filter(|entry| entry.autoplay && entry.key >= first)
            .map(|entry| entry.key)
            .collect();
        self.refills.picks_for = seed;
    }

    /// Whether the waiting `entry` makes way for the songs of `ticket`'s refill:
    /// a pick from the library alone, or one that followed another song, that
    /// the user has neither reached nor moved.
    fn gives_way(&self, entry: &Entry, ticket: RefillTicket) -> bool {
        let stays = self.refills.picks.contains(&entry.key)
            && (self.radio_runs() || self.refills.picks_for == Some(ticket.seed));
        entry.autoplay && !stays && !self.refills.kept.contains(&entry.key)
    }

    /// Whether the Queue holds the seed of the radio that was started, so it
    /// runs on.
    fn radio_runs(&self) -> bool {
        let passed = self.queue.history().iter().chain(self.queue.current());
        self.refills.seed.is_some() && passed.map(|e| Some(e.key)).any(|k| k == self.refills.seed)
    }

    /// Whether what comes next follows a song of the user's: none of theirs
    /// waits, and no radio runs.
    fn follows_the_user(&self) -> bool {
        !self.radio_runs() && self.queue.upcoming().iter().all(|entry| entry.autoplay)
    }

    /// The radio of `ticket` has had its say, with songs or without. Its seed
    /// asks for no refill: that would ask the services a second time.
    pub fn end_radio(&mut self, ticket: RadioTicket) {
        if !self.awaits_radio(ticket) {
            return;
        }
        self.serve_radio_seed();
        self.settle_radio();
        if let Some(wake) = &self.wake {
            wake();
        }
    }

    /// The radio's own seed has been asked about, as the radio started.
    pub(super) fn serve_radio_seed(&mut self) {
        self.refills.served.extend(self.refills.seed);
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

    /// A play that was not a skip, which may seed a running radio. Says
    /// whether it was one.
    pub(super) fn note_heard(&mut self, key: u32, listened: Duration, finished: bool) -> bool {
        let heard = finished || listened >= skip_under();
        if heard {
            self.refills.heard.insert(key);
        }
        heard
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
    fn refill_seed(&self) -> Option<(u32, Uuid)> {
        let current = self.queue.current()?;
        let passed = || self.queue.history().iter().chain([current]);
        if let Some(seed) = passed().position(|e| Some(e.key) == self.refills.seed) {
            let radio: Vec<&Entry> = passed().skip(seed).collect();
            let heard = radio.iter().rev().find(|entry| {
                let of_radio = entry.autoplay || Some(entry.key) == self.refills.seed;
                of_radio && self.was_heard(entry.key)
            });
            return heard
                .or_else(|| radio.first())
                .map(|entry| (entry.key, entry.track));
        }
        let mut all = passed().chain(self.queue.upcoming());
        let own = all.rfind(|entry| !entry.autoplay);
        let seed = own.unwrap_or(current);
        Some((seed.key, seed.track))
    }

    pub(super) fn was_heard(&self, key: u32) -> bool {
        self.refills.heard.contains(&key)
            || self
                .listened(key)
                .is_some_and(|listened| listened >= skip_under())
    }
}

#[cfg(test)]
mod tests;
