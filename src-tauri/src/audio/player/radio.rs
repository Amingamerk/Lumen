//! Start radio: the seed plays at once, or goes on, and the songs picked for it
//! take the place of the upcoming entries when they arrive. A newer radio or a
//! new list replaces one that still waits, which then changes nothing.

use tokio::sync::oneshot;

use super::*;

/// One press of Start radio, while its songs are awaited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadioTicket {
    number: u64,
    /// The press of this radio, and the presses of play and pause before it.
    /// A later one of either keeps the seed from starting.
    press: u64,
    toggles: u64,
    /// The key the first entry added after the press gets.
    mark: u32,
}

/// What of the Queue a radio's songs are picked after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadioContext {
    /// Recent autoplay entries to hold back unless nothing else is left.
    pub recently_played: Vec<Uuid>,
    /// The full entries before the current one, for artist spacing.
    pub history: Vec<Uuid>,
    pub current: Uuid,
    /// The upcoming entries that stay: those queued since the press.
    pub upcoming: Vec<Uuid>,
}

/// A radio request that stands behind the current song's run.
pub(super) type Behind = (RadioTicket, oneshot::Sender<()>);

impl<E: Engine> Player<E> {
    /// Told once the current song's first run for its stream has ended, whatever
    /// came of it, or none is needed, or the radio of `ticket` has been
    /// replaced. A radio's request waits for it, so that the song's run takes
    /// the gate first.
    pub fn song_served(&mut self, ticket: RadioTicket) -> oneshot::Receiver<()> {
        let (tell, told) = oneshot::channel();
        self.behind_song.push((ticket, tell));
        let state = self.state();
        self.release_behind_song(&state);
        told
    }

    /// Lets go of the radio requests nothing holds back any more.
    pub(super) fn release_behind_song(&mut self, state: &PlayerState) {
        // Its first run only: a song that is tried again, after waits and
        // further runs, would keep the radio empty for minutes.
        let resolving = state.status != PlaybackStatus::Reconnecting
            && state.loading_stage == Some(LoadingStage::Resolving);
        for (ticket, tell) in std::mem::take(&mut self.behind_song) {
            if resolving && self.awaits_radio(ticket) {
                self.behind_song.push((ticket, tell));
            } else {
                // Nobody may be listening.
                let _ = tell.send(());
            }
        }
    }

    /// A radio has been asked for: any that still waits is replaced by it.
    pub fn claim_radio(&mut self) -> RadioTicket {
        let press = self.claim_press();
        self.drop_radio();
        self.await_radio();
        RadioTicket {
            number: self.radio,
            press,
            toggles: self.toggles,
            mark: self.queue.next_key(),
        }
    }

    /// Ends a radio that still waits, as a new list does.
    pub(super) fn drop_radio(&mut self) {
        self.radio += 1;
    }

    /// Whether the radio of `ticket` is still the one to come.
    pub fn awaits_radio(&self, ticket: RadioTicket) -> bool {
        ticket.number == self.radio
    }

    /// The seed plays: it goes on if it is current, as a stand-alone song does
    /// too, which becomes the Queue's first entry. Any other seed replaces the
    /// Queue. `shown` is the id its row showed, where the library keeps the
    /// song as `seed`. `None` for a radio that has been replaced, or that Next,
    /// Previous, play or pause overtook while its seed was looked up.
    pub fn start_radio(
        &mut self,
        ticket: RadioTicket,
        seed: Uuid,
        shown: Uuid,
    ) -> Option<PlayerState> {
        let overtaken = !self.is_latest_press(ticket.press) || self.toggles != ticket.toggles;
        if !self.awaits_radio(ticket) || overtaken {
            return None;
        }
        let is_seed = |id: Uuid| id == seed || id == shown;
        // The radio runs from the seed's entry.
        let seeds = |player: &mut Self| {
            player.refills.seed = player.queue.current().map(|entry| entry.key);
            player.refills.seeds = vec![seed];
        };
        match self.queue.current().map(|entry| entry.track) {
            Some(current) if is_seed(current) => {}
            None if self.direct.as_ref().is_some_and(|d| is_seed(d.row.id)) => {
                self.adopt_alone(seed);
            }
            // `seed` alone is never out of range.
            _ => {
                self.start_list(vec![seed], 0, None).ok()?;
                // The new list forgot that this radio's songs are awaited.
                self.await_radio();
                seeds(self);
                return Some(self.commit());
            }
        }
        seeds(self);
        let stopped = matches!(self.phase, Phase::Ended | Phase::Failed(_));
        if (stopped || !self.playing)
            && let Some(state) = self.toggle_play()
        {
            return Some(state);
        }
        Some(self.commit())
    }

    /// What the songs of `ticket`'s radio are picked after. `None` once it has
    /// been replaced.
    pub fn radio_context(&self, ticket: RadioTicket) -> Option<RadioContext> {
        let current = self.queue.current()?.track;
        self.awaits_radio(ticket).then(|| RadioContext {
            recently_played: self.recent_autoplay_history(),
            history: self.queue.history().iter().map(|e| e.track).collect(),
            current,
            upcoming: self
                .queue
                .upcoming()
                .iter()
                .filter(|e| e.key >= ticket.mark && !e.autoplay)
                .map(|e| e.track)
                .collect(),
        })
    }

    /// Makes `songs` the upcoming entries, behind those queued since the press.
    /// `None` if the radio has been replaced, or there is nothing but the
    /// current song: the Queue stays as it is.
    pub fn finish_radio(
        &mut self,
        ticket: RadioTicket,
        mut songs: Vec<Uuid>,
    ) -> Option<PlayerState> {
        if !self.awaits_radio(ticket) {
            return None;
        }
        let current = self.queue.current()?.track;
        songs.retain(|&song| song != current);
        if songs.is_empty() {
            return None;
        }
        self.drop_radio();
        let first = self.queue.next_key();
        self.queue.replace_upcoming(songs, ticket.mark);
        self.note_radio_picks(first);
        self.serve_radio_seed();
        self.settle_radio();
        // The picked song was given up on for want of a song after it. Unless
        // it has been tried again since, the songs are what to go on to.
        if let Some((key, reason)) = self.stranded.take()
            && matches!(self.phase, Phase::Failed(_))
            && self.direct.as_ref().is_some_and(|direct| direct.key == key)
        {
            self.set_playing(true);
            self.skip_entry(&reason);
        }
        Some(self.commit())
    }
}

#[cfg(test)]
mod tests;
