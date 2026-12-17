//! Spotify songs played in Spotify's own web player (ADR 0004), and the way
//! back to their matches when it will not play them. The player does not judge
//! the page: the engine refuses or fails a song, and this takes it from there.

use std::time::Duration;

use super::*;
use crate::catalog::Track;

/// Why a song with nothing else to play from stops.
const STOPPED: &str = "Spotify's player stopped and it has no match";
/// Why a song played by itself stops: no match is meant to stand in for it.
const STOPPED_ALONE: &str = "Spotify's player stopped";
/// Songs in a row the web player may fail, with nothing else to play them,
/// before playback stops rather than ask it for the next one.
pub(super) const MAX_WEB_FAILURES: usize = 3;

/// The song `key` as the web player holds it: a playback of `track` that goes
/// on from `at` if it is left before it opens.
fn on_the_web(key: u32, queued: bool, media: Media, track: &Track, at: Duration) -> Direct {
    let source = track.sources.iter().find(|s| s.kind == SourceKind::Spotify);
    Direct {
        key,
        queued,
        media: Some(media),
        source: source.cloned(),
        web: true,
        row: TrackRow {
            unmatched: false,
            ..TrackRow::from(track)
        },
        recovery: Recovery::going_on(at, Duration::ZERO),
    }
}

impl<E: Engine> Player<E> {
    /// Whether the current song is one for the web player.
    pub(super) fn on_web(&self) -> bool {
        let media = self.direct.as_ref().and_then(|d| d.media.as_ref());
        matches!(media, Some(Media::Spotify { .. }))
    }

    /// Tells the engine whether the song that plays next is the web player's, so
    /// that its window stays for it and goes once none is. Called before the
    /// engine lets go of a song, and after every change.
    pub(super) fn review_web(&mut self) {
        let keep = self.web_comes_next();
        self.engine.keep_web(keep);
    }

    fn web_comes_next(&self) -> bool {
        if !self.tracks.web_connected() {
            return false;
        }
        if let Some(next) = self.queue.coming(1).first() {
            // Until the library has been read, it may be.
            return self.catalog.track(next.track).is_none()
                && (self.ahead.source(next.key).is_none() || self.ahead.on_web(next.key));
        }
        // Nothing else comes: on repeat the current song comes round to itself,
        // unless the web player has failed it.
        let current = self.queue.current();
        let again = current.filter(|current| {
            self.queue.repeat() != Repeat::Off && !self.web_failed.contains(&current.key)
        });
        again.is_some_and(|current| {
            // One the user chose to hear from Spotify comes round there too.
            let playing = self.direct.as_ref().map(|direct| direct.key);
            if self.on_web() && playing == Some(current.key) {
                return true;
            }
            // What the song is played by was kept where it started: the check
            // reads the entry, not the library.
            self.direct
                .as_ref()
                .is_some_and(|direct| direct.key == current.key && direct.web)
        })
    }

    /// Whether only the account's pause keeps `track` out of the web player.
    pub(super) fn web_paused(&self, track: &Track) -> bool {
        self.tracks.web_media(track).is_some()
            && self.tracks.web_connected()
            && !self.tracks.web_ready()
    }

    /// Says that the song `key` went from the web player to its match, if it is
    /// still current and has one to go to.
    pub(super) fn say_fell_back(&mut self, key: u32) {
        let asking = self.awaiting_match();
        let moved = self
            .direct
            .as_ref()
            .filter(|direct| direct.queued && direct.key == key)
            .filter(|direct| asking || direct.source.is_some());
        if let Some(direct) = moved {
            let then = if asking {
                "looks for its match"
            } else {
                "plays its match"
            };
            self.skipped = Some(Box::new(Skipped {
                key: direct.key,
                message: format!(
                    "Spotify's player stopped on “{}”, so Lumen {then}.",
                    direct.row.title
                ),
            }));
        }
    }

    /// Plays the entry `key` in the web player, if its song has one and it may
    /// start now. False leaves the entry to its match.
    pub(super) fn try_web(&mut self, key: u32, track: &Track) -> bool {
        self.try_web_at(key, track, Duration::ZERO, true)
    }

    /// As [`Self::try_web`], from `at`, and paused unless `playing`.
    pub(super) fn try_web_at(
        &mut self,
        key: u32,
        track: &Track,
        at: Duration,
        playing: bool,
    ) -> bool {
        let Some(media) = self.tracks.web_media(track) else {
            return false;
        };
        if !self.tracks.web_ready() {
            return false;
        }
        // The web player takes over from whatever plays, so that its window is
        // kept from one of its songs to the next.
        self.handover.let_go();
        if self.engine.load(&media, at).is_err() {
            return false;
        }
        self.direct = Some(on_the_web(key, true, media, track, at));
        self.phase = Phase::Loading;
        self.set_playing(playing);
        self.watch_from_now();
        true
    }

    /// Whether the user has turned web playback off.
    pub fn web_off(&self) -> bool {
        self.tracks.web_off()
    }

    /// Plays the Spotify version of the library song `id` by itself, whatever
    /// matches it: the Queue is emptied. Refused, nothing changes.
    pub fn play_spotify(&mut self, id: Uuid) -> Result<PlayerState, PlayerError> {
        let unknown = PlayerError::UnknownTrack { id };
        let track = self.tracks.track(id).ok_or(unknown)?;
        let media = self.tracks.web_media(&track);
        let media = media.ok_or(PlayerError::NotOnSpotify)?;
        if self.web_off() {
            return Err(PlayerError::WebPlaybackOff);
        }
        if !self.tracks.web_ready() {
            return Err(PlayerError::WebUnavailable);
        }
        self.drop_radio();
        self.refills.reset();
        let key = self.queue.clear();
        self.skipped = None;
        self.direct = Some(on_the_web(key, false, media, &track, Duration::ZERO));
        self.load(Duration::ZERO, true);
        Ok(self.commit())
    }

    /// The current queued song starts over: in the web player, if nothing
    /// streams it and it may start now. False leaves it as it is.
    pub(super) fn restart_on_web(&mut self) -> bool {
        let queued = self.direct.as_ref().filter(|direct| direct.queued);
        let Some(entry) = self.queue.current().copied() else {
            return false;
        };
        if queued.is_none_or(|direct| direct.key != entry.key) {
            return false;
        }
        let track = self.tracks.track(entry.track);
        track.is_some_and(|track| self.tracks.web_only(&track) && self.try_web(entry.key, &track))
    }

    /// The web player did not play the current song, or lost it: its match does,
    /// from `at`. The web player is not tried again for it unless the user asks.
    /// A song played by itself only stops.
    pub(super) fn fall_back(&mut self, at: Duration) {
        let Some(entry) = self.queue.current().copied() else {
            self.stop_engine();
            self.stop_recovering(Some(STOPPED_ALONE));
            return;
        };
        let (playing, duration) = (self.playing, self.engine.duration());
        let track = self.tracks.track(entry.track);
        let matched = track.is_some_and(|track| self.tracks.stream_source(&track).is_some());
        if !matched {
            self.web_failures += 1;
        }
        let worn_out = !matched && self.web_failures >= MAX_WEB_FAILURES;
        // A paused song is not passed over: the next one would start playing.
        if (!playing && !matched) || worn_out {
            self.stop_engine();
            if let Some(direct) = &mut self.direct {
                direct.media = None;
                direct.source = None;
            }
            let failed_in_a_row =
                format!("Spotify's player failed {MAX_WEB_FAILURES} songs in a row");
            if worn_out {
                self.stop_recovering(Some(&failed_in_a_row));
            } else {
                self.give_up_on_entry(STOPPED);
            }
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
