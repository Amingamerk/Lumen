//! A queued song matching has yet to reach, at its turn to play with no way
//! into the web player: its one match is asked for at once. As with recovery,
//! the player only decides: whoever watches it searches, keeps what is found in
//! the library and says so.

use super::entries::MAX_SKIPS;
use super::*;

/// What playback says of a song it asked about to no avail.
const UNFOUND: &str = "it has no match yet";

/// The one search asked for a song at its turn to play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchRequest {
    /// Names this request: an answer to another one is stale.
    pub ticket: u32,
    pub track: Uuid,
    /// The user asked to try again: it is searched whatever a search before
    /// found.
    pub again: bool,
}

#[derive(Debug)]
pub(super) struct Wanted {
    request: MatchRequest,
    /// The Queue entry that waits for it.
    key: u32,
    started: bool,
    /// Whether the entry was reached by going back.
    back: bool,
}

impl<E: Engine> Player<E> {
    /// Shows the entry `key` as loading until its match has been asked for.
    pub(super) fn want_match(&mut self, key: u32, track: Uuid, back: bool) {
        self.tickets = self.tickets.wrapping_add(1);
        let request = MatchRequest {
            ticket: self.tickets,
            track,
            again: false,
        };
        self.wanted = Some(Wanted {
            request,
            key,
            started: false,
            back,
        });
    }

    /// The user tries the entry `key` again: a search now wanted for it says so.
    pub(super) fn ask_again(&mut self, key: u32) {
        if let Some(wanted) = self.wanted.as_mut().filter(|wanted| wanted.key == key) {
            wanted.request.again = true;
        }
    }

    /// Whether the current song is waiting to hear of its match.
    pub(super) fn awaiting_match(&self) -> bool {
        let Some(wanted) = &self.wanted else {
            return false;
        };
        self.phase == Phase::Loading
            && self.direct.as_ref().is_some_and(|direct| {
                direct.key == wanted.key && direct.source.is_none() && direct.media.is_none()
            })
    }

    /// A song plays, or the user asked for something: the songs passed over
    /// from here on are counted, and asked about, afresh.
    pub(super) fn end_skips(&mut self) {
        self.skips = 0;
        self.unfound.clear();
        self.web_failures = 0;
    }

    /// The search to make, handed out once.
    pub fn due_match(&mut self) -> Option<MatchRequest> {
        if !self.awaiting_match() {
            return None;
        }
        let wanted = self.wanted.as_mut().filter(|wanted| !wanted.started)?;
        wanted.started = true;
        Some(wanted.request)
    }

    /// Whether the answer to the search `ticket` is still wanted.
    pub fn awaits_match(&self, ticket: u32) -> bool {
        let asked = self.wanted.as_ref();
        asked.is_some_and(|w| w.started && w.request.ticket == ticket) && self.awaiting_match()
    }

    /// The search `ticket` is over, and the library holds what it found: the
    /// match is played, or the song is passed over. A stale one changes nothing.
    pub fn finish_match(&mut self, ticket: u32) -> Option<PlayerState> {
        if !self.awaits_match(ticket) {
            return None;
        }
        let wanted = self.wanted.take()?;
        let track = self.tracks.track(wanted.request.track);
        let found = track
            .as_ref()
            .filter(|track| self.tracks.unplayable(track).is_none())
            .and_then(|track| Some((track.playable_source()?.clone(), TrackRow::from(track))));
        match found {
            Some((source, row)) => {
                if let Some(direct) = &mut self.direct {
                    direct.source = Some(source);
                    direct.web = false;
                    direct.row = row;
                }
                self.plan_replacement();
            }
            None => {
                self.unfound.push(wanted.request.track);
                self.pass_over_unfound(wanted.back);
            }
        }
        Some(self.commit())
    }

    fn pass_over_unfound(&mut self, back: bool) {
        let skipped = self.direct.as_ref().map(|direct| {
            Box::new(Skipped {
                key: direct.key,
                message: format!("Lumen skipped “{}”: {UNFOUND}.", direct.row.title),
            })
        });
        // Reached by going back, it is passed over the same way.
        if back && self.playing && self.skips < MAX_SKIPS && self.queue.retreat() {
            self.skips += 1;
            self.skipped = skipped;
            self.start_entry_going_back();
        } else {
            self.give_up_on_entry(UNFOUND);
        }
    }
}
