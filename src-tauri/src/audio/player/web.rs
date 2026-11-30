//! Spotify songs played in Spotify's own web player (ADR 0004), and the way
//! back to their matches when it will not play them. The player does not judge
//! the page: the engine refuses or fails a song, and this takes it from there.

use std::time::Duration;

use super::*;
use crate::catalog::Track;

/// Why a song with nothing else to play from stops.
const STOPPED: &str = "Spotify's player stopped and it has no match";

impl<E: Engine> Player<E> {
    /// Whether the current song is one for the web player.
    pub(super) fn on_web(&self) -> bool {
        let media = self.direct.as_ref().and_then(|d| d.media.as_ref());
        matches!(media, Some(Media::Spotify { .. }))
    }

    /// Plays the entry `key` in the web player, if its song has one and it may
    /// start now. False leaves the entry to its match.
    pub(super) fn try_web(&mut self, key: u32, track: &Track) -> bool {
        let Some(media) = self.tracks.web_media(track) else {
            return false;
        };
        if !self.tracks.web_ready() {
            return false;
        }
        // The web player takes over from whatever plays, so that its window is
        // kept from one of its songs to the next.
        self.handover.let_go();
        if self.engine.load(&media, Duration::ZERO).is_err() {
            return false;
        }
        let source = track.sources.iter().find(|s| s.kind == SourceKind::Spotify);
        self.direct = Some(Direct {
            key,
            queued: true,
            media: Some(media),
            source: source.cloned(),
            row: TrackRow {
                unmatched: false,
                ..TrackRow::from(track)
            },
            recovery: Recovery::default(),
        });
        self.phase = Phase::Loading;
        self.set_playing(true);
        self.watch_from_now();
        true
    }

    /// The current queued song starts over: in the web player, if it may start
    /// it now. False leaves it as it is.
    pub(super) fn restart_on_web(&mut self) -> bool {
        let queued = self.direct.as_ref().filter(|direct| direct.queued);
        let Some(entry) = self.queue.current().copied() else {
            return false;
        };
        if queued.is_none_or(|direct| direct.key != entry.key) {
            return false;
        }
        let track = self.tracks.track(entry.track);
        track.is_some_and(|track| self.try_web(entry.key, &track))
    }

    /// The web player did not play the current song, or lost it: its match does,
    /// from `at`. The web player is not tried again for it unless the user asks.
    pub(super) fn fall_back(&mut self, at: Duration) {
        let Some(entry) = self.queue.current().copied() else {
            return;
        };
        let (playing, duration) = (self.playing, self.engine.duration());
        let matched = self.tracks.track(entry.track).is_some_and(|track| {
            track.playable_source().is_some() && self.tracks.unplayable(&track).is_none()
        });
        // A paused song is not passed over: the next one would start playing.
        if !playing && !matched {
            self.stop_engine();
            if let Some(direct) = &mut self.direct {
                direct.media = None;
                direct.source = None;
            }
            self.stop_recovering(Some(STOPPED));
            return;
        }
        self.start_without_web(entry.key);
        let asking = self.awaiting_match();
        let same = self.direct.as_mut();
        let goes_on = |d: &&mut Direct| d.key == entry.key && (asking || d.source.is_some());
        let Some(direct) = same.filter(goes_on) else {
            return;
        };
        direct.recovery.resume_at = at;
        direct.recovery.duration = duration;
        if !playing {
            self.set_playing(false);
        }
    }
}

#[cfg(test)]
mod tests;
