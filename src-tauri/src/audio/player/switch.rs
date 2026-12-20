//! The current song taken to another of its sources, as the user asks: it goes
//! on there from about where it had come to.

use std::time::Duration;

use super::*;
use crate::catalog::Track;

impl<E: Engine> Player<E> {
    /// Goes on with the current queued song from its `kind` source. `None` if it
    /// plays from there already, or no queued song is current. A source the song
    /// cannot be played from is refused, and what plays is left alone.
    pub fn switch_source(&mut self, kind: SourceKind) -> Result<Option<PlayerState>, PlayerError> {
        let Some(entry) = self.queue.current().copied() else {
            return Ok(None);
        };
        let queued = self.direct.as_ref();
        let Some(direct) = queued.filter(|d| d.queued && d.key == entry.key) else {
            return Ok(None);
        };
        let failed = matches!(self.phase, Phase::Failed(_));
        // Asked for again after a failure, the same source gets another try.
        if !failed && direct.source.as_ref().is_some_and(|s| s.kind == kind) {
            return Ok(None);
        }
        let Some(track) = self.tracks.track(entry.track) else {
            return Err(PlayerError::UnknownTrack { id: entry.track });
        };
        let ended = self.phase == Phase::Ended;
        let at = if ended {
            Duration::ZERO
        } else {
            self.reached()
        };
        // A song that stopped by itself is asked to play; a paused one stays so.
        let playing = self.playing || ended || failed;
        if kind == SourceKind::Spotify {
            self.switch_to_web(entry.key, &track, at, playing)?;
        } else {
            let source = self.tracks.stream_of(&track, kind);
            let source = source.ok_or_else(|| no_source(&track, kind))?;
            self.switch_to_stream(entry.key, &track, source, at, playing);
        }
        // The entry keeps the choice, in place of an earlier one.
        self.pick(entry.key, kind);
        self.forget_ahead(entry.key);
        Ok(Some(self.commit()))
    }

    fn switch_to_web(
        &mut self,
        key: u32,
        track: &Track,
        at: Duration,
        playing: bool,
    ) -> Result<(), PlayerError> {
        if self.tracks.web_media(track).is_some() && self.tracks.web_off() {
            return Err(PlayerError::WebPlaybackOff);
        }
        if self.tracks.web_media(track).is_none() || !self.tracks.web_connected() {
            return Err(no_source(track, SourceKind::Spotify));
        }
        if !self.tracks.web_ready() {
            return Err(PlayerError::SpotifyPaused);
        }
        self.end_skips();
        // The user asks for it, also after it has failed this song before.
        self.web_failed.remove(&key);
        if !self.try_web_at(key, track, at, playing) {
            // The engine has let go of what played: the match takes it up again.
            self.set_playing(playing);
            self.mark_web_failed(key);
            self.fall_back(at);
            self.say_fell_back(key);
        }
        Ok(())
    }

    /// Lets go of what plays and has `source` resolved, to go on from `at`.
    fn switch_to_stream(
        &mut self,
        key: u32,
        track: &Track,
        source: SourceRef,
        at: Duration,
        playing: bool,
    ) {
        self.end_skips();
        let duration = self.duration();
        self.stop_engine();
        self.direct = Some(Direct {
            key,
            queued: true,
            media: None,
            source: Some(source),
            web: self.tracks.web_only(track),
            row: TrackRow::from(track),
            recovery: Recovery::going_on(at, duration),
            reached: None,
        });
        self.phase = Phase::Loading;
        self.set_playing(playing);
        self.plan_replacement();
    }
}

fn no_source(track: &Track, kind: SourceKind) -> PlayerError {
    PlayerError::NoSource {
        title: track.title.clone(),
        service: kind.name(),
    }
}
