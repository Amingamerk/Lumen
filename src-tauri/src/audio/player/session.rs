//! What autoplay's library picks stay close to until the app closes: the songs
//! heard lately that the user queued or a service offered, and every song a
//! service offered for a seed. A pick from the library alone that had to play
//! does not count, so one unrelated favourite does not pull the rest after it.

use std::collections::{HashSet, VecDeque};

use super::*;

#[derive(Default)]
pub(super) struct Session {
    /// The latest songs heard, each once, the latest last, and whether the
    /// user queued it.
    heard: Vec<(Uuid, bool)>,
    /// Library ids of the songs a service offered for a seed.
    offered: HashSet<Uuid>,
    /// The same songs, the first offered first.
    offers: VecDeque<Uuid>,
}

impl Session {
    pub(super) fn hear(&mut self, track: Uuid, mut own: bool) {
        if let Some(at) = self.heard.iter().position(|&(heard, _)| heard == track) {
            own |= self.heard.remove(at).1;
        }
        self.heard.push((track, own));
        if self.heard.len() > RECENT_HISTORY {
            self.heard.remove(0);
        }
    }

    fn offer(&mut self, songs: &[Uuid]) {
        for &song in songs {
            if self.offered.insert(song) {
                self.offers.push_back(song);
            }
        }
        while self.offers.len() > RETAINED_OFFERS {
            if let Some(oldest) = self.offers.pop_front() {
                self.offered.remove(&oldest);
            }
        }
    }

    pub(super) fn offered(&self) -> &HashSet<Uuid> {
        &self.offered
    }
}

impl<E: Engine> Player<E> {
    /// A service offered `songs`, library ids, for a seed.
    pub fn note_offered(&mut self, songs: &[Uuid]) {
        self.session.offer(songs);
    }

    /// The songs heard lately, and the one that plays, that a pick may follow.
    pub(super) fn close_songs(&self) -> Vec<Uuid> {
        // A song that is ending has not been written down yet.
        let playing = self
            .listen
            .as_ref()
            .filter(|listen| self.was_heard(listen.key))
            .map(|listen| (listen.track, listen.own));
        let current = self.queue.current().map(|e| (e.track, !e.autoplay));
        let all = self.session.heard.iter().copied();
        all.chain(playing)
            .chain(current)
            .filter(|&(track, own)| own || self.session.offered.contains(&track))
            .map(|(track, _)| track)
            .collect()
    }
}

#[cfg(test)]
mod retention_tests {
    use super::*;

    #[test]
    fn only_the_latest_offered_songs_are_remembered() {
        let mut session = Session::default();
        let songs: Vec<Uuid> = (1..=RETAINED_OFFERS as u128 + 10)
            .map(Uuid::from_u128)
            .collect();

        session.offer(&songs);
        session.offer(&songs[songs.len() - 3..]);

        assert_eq!(session.offered().len(), RETAINED_OFFERS);
        assert!(!session.offered().contains(&songs[9]));
        assert!(session.offered().contains(&songs[10]));
        assert!(session.offered().contains(songs.last().unwrap()));
    }
}
