use super::*;

impl<E: Engine> Player<E> {
    pub fn new(mut engine: E, recommender: Box<dyn Recommender>) -> Self {
        engine.set_volume(DEFAULT_VOLUME);
        Self {
            engine,
            recommender,
            queue: Queue::default(),
            tracks: Arc::new(NoTracks),
            direct: None,
            skipped: None,
            skips: 0,
            phase: Phase::Open,
            presses: 0,
            toggles: 0,
            pick_waits: Default::default(),
            radio: 0,
            picked: HashMap::new(),
            session: Default::default(),
            refills: Refills::default(),
            playing: false,
            restored_position: None,
            volume: DEFAULT_VOLUME,
            revision: 0,
            reported_second: 0,
            reported_duration_ms: 0,
            clock: Box::new(SystemClock::default()),
            wake: None,
            behind_song: Vec::new(),
            stranded: None,
            tickets: 0,
            ahead: Ahead::default(),
            handover: Handover::default(),
            wanted: None,
            unfound: Vec::new(),
            web_failed: HashSet::new(),
            web_failures: 0,
            gave_up: None,
            dropped: None,
            shut: Vec::new(),
            log: Box::new(NoLog),
            played_tracks: Vec::new(),
            listen: None,
            end_reason: None,
            log_closed: false,
            stop_after_track: false,
            sleep_ended: false,
        }
    }

    pub fn state(&self) -> PlayerState {
        let queued = self.queue.current().and_then(|entry| {
            let (key, track, autoplay) = self.row(entry)?;
            Some(NowPlaying {
                key,
                track,
                autoplay,
                alone: false,
            })
        });
        let duration_ms = millis(self.duration());
        let current = match &self.direct {
            Some(direct) => {
                let mut track = direct.row.clone();
                if duration_ms > 0 {
                    track.duration_ms = duration_ms;
                }
                let autoplay = direct.queued && self.queue.current().is_some_and(|e| e.autoplay);
                Some(NowPlaying {
                    key: direct.key,
                    track,
                    autoplay,
                    alone: !direct.queued,
                })
            }
            None => queued,
        };
        let status = match &self.phase {
            _ if current.is_none() => PlaybackStatus::Idle,
            Phase::Failed(_) => PlaybackStatus::Error,
            Phase::Ended => PlaybackStatus::Ended,
            _ if !self.playing => PlaybackStatus::Paused,
            _ if self
                .direct
                .as_ref()
                .is_some_and(|d| d.recovery.reconnecting) =>
            {
                PlaybackStatus::Reconnecting
            }
            Phase::Loading | Phase::Broken => PlaybackStatus::Loading,
            Phase::Open => PlaybackStatus::Playing,
        };
        let queued = self.queue.current().is_some();
        let upcoming = self.queue.upcoming().len();
        // Past the last entry there is the first one, or a pick.
        let can_go_on = upcoming > 0
            || match self.queue.repeat() {
                Repeat::Off => self.has_recommendation(),
                Repeat::All => true,
                Repeat::One => false,
            };
        PlayerState {
            revision: self.revision,
            status,
            loading_stage: self.loading_stage(status),
            // The engine's last word can fall just short of the end.
            position_ms: match self.phase {
                Phase::Ended => duration_ms,
                _ => millis(self.position()),
            },
            duration_ms,
            volume: self.volume,
            can_next: queued && can_go_on,
            can_previous: queued,
            upcoming,
            history: self.queue.history().len(),
            queue_revision: self.queue.revision(),
            shuffle: self.queue.shuffled(),
            repeat: self.queue.repeat(),
            error: match &self.phase {
                Phase::Failed(message) => Some(message.clone()),
                _ => None,
            },
            skipped: self.skipped.clone(),
            current,
            service: self.service(),
        }
    }

    /// Whose audio the engine holds. A song that is still loading, or between
    /// streams, plays on none.
    fn service(&self) -> Option<SourceKind> {
        let direct = self.direct.as_ref()?;
        if !matches!(self.phase, Phase::Open | Phase::Ended) {
            return None;
        }
        match direct.media.as_ref()? {
            Media::Spotify { .. } => Some(SourceKind::Spotify),
            Media::Stream { .. } => Some(direct.source.as_ref()?.kind),
            Media::File(_) => None,
        }
    }

    pub fn queue_revision(&self) -> u64 {
        self.queue.revision()
    }

    /// A play command has been made: it overtakes those still waiting.
    pub fn claim_press(&mut self) -> u64 {
        self.presses += 1;
        self.presses
    }

    /// Whether no play command was made after `press`.
    pub fn is_latest_press(&self, press: u64) -> bool {
        press == self.presses
    }

    /// Plays a file or stream by itself: the Queue is emptied, so nothing comes
    /// before or after it. A failure to load it shows in the state.
    pub fn play_media(&mut self, media: Media, row: TrackRow) -> PlayerState {
        self.drop_radio();
        self.refills.reset();
        let key = self.queue.clear();
        self.skipped = None;
        self.direct = Some(Direct {
            key,
            queued: false,
            web: matches!(media, Media::Spotify { .. }),
            media: Some(media),
            source: None,
            row,
            recovery: Recovery::default(),
            reached: None,
        });
        self.load(Duration::ZERO, true);
        self.commit()
    }

    /// Shows a song as loading while its stream is resolved: what played before
    /// is let go of, and the Queue is emptied. The key names this attempt.
    pub fn begin_stream(&mut self, source: SourceRef, row: TrackRow) -> (u32, PlayerState) {
        self.restored_position = None;
        self.drop_radio();
        self.refills.reset();
        let key = self.queue.clear();
        self.skipped = None;
        self.stop_engine();
        self.direct = Some(Direct {
            key,
            queued: false,
            media: None,
            source: Some(source),
            web: false,
            row,
            recovery: Recovery::default(),
            reached: None,
        });
        self.phase = Phase::Loading;
        self.set_playing(true);
        (key, self.commit())
    }

    /// Whether the stream of the attempt `key` is still wanted.
    pub fn awaits(&self, key: u32) -> bool {
        self.phase == Phase::Loading
            && self
                .direct
                .as_ref()
                .is_some_and(|direct| direct.key == key && direct.media.is_none())
    }

    /// Takes the outcome of the attempt `key`: loads the stream, or says why
    /// there is none. A stale outcome changes nothing.
    pub fn finish_stream(
        &mut self,
        key: u32,
        outcome: Result<Media, String>,
    ) -> Option<PlayerState> {
        if !self.awaits(key) {
            return None;
        }
        let direct = self.direct.as_mut()?;
        match outcome {
            Ok(media) => {
                direct.media = Some(media);
                // It may have been paused while loading.
                let (start, playing) = (direct.recovery.resume_at, self.playing);
                self.load(start, playing);
            }
            Err(reason) => {
                let message = format!("Lumen could not play “{}”: {reason}.", direct.row.title);
                self.set_playing(false);
                self.phase = Phase::Failed(message);
            }
        }
        Some(self.commit())
    }

    /// The stream that failed to resolve or to play, to ask for again. A song
    /// of the web player has none.
    pub fn failed_stream(&self) -> Option<(SourceRef, TrackRow)> {
        let direct = self.direct.as_ref();
        let direct = direct.filter(|direct| !direct.queued && !self.on_web())?;
        match self.phase {
            Phase::Failed(_) => Some((direct.source.clone()?, direct.row.clone())),
            _ => None,
        }
    }

    /// After the end or a failure, playing starts the media over.
    pub fn toggle_play(&mut self) -> Option<PlayerState> {
        self.toggles += 1;
        // From here the user decides whether it plays, not a radio's songs.
        self.stranded = None;
        if let Some(position) = self.restored_position.take() {
            self.start_entry_at(position);
            return Some(self.commit());
        }
        // A stream that never arrived has nothing to play: it is asked for again.
        let unresolved = self.direct.as_ref().is_some_and(|d| d.media.is_none());
        let failed = matches!(self.phase, Phase::Failed(_));
        if self.has_current() && unresolved && failed && self.is_queued() {
            // A queued song asks for its own stream again.
            self.end_skips();
            self.retry_entry();
            return Some(self.commit());
        }
        if !self.has_current() || (unresolved && failed) {
            return None;
        }
        let restarts = matches!(self.phase, Phase::Ended | Phase::Failed(_));
        if self.phase == Phase::Broken {
            self.toggle_without_stream();
        } else if restarts && !self.on_web() && self.restart_on_web() {
            // A new play: it took the web player.
        } else if (restarts || !self.playing) && self.expired() {
            let start = if restarts {
                Duration::ZERO
            } else {
                self.reached()
            };
            self.set_playing(true);
            self.replace_expired(start);
        } else if restarts {
            self.load(Duration::ZERO, true);
        } else {
            self.set_playing(!self.playing);
        }
        Some(self.commit())
    }

    /// Plays the following entry, asking the Recommender for one if the Queue
    /// has run out.
    pub fn next_track(&mut self) -> Option<PlayerState> {
        self.claim_press();
        if !self.advance() {
            return None;
        }
        // Ended here: a repeating Queue of one comes back to the same entry.
        self.end_listen(EndReason::Skipped);
        self.end_skips();
        self.start_entry();
        Some(self.commit())
    }

    pub fn previous_track(&mut self) -> Option<PlayerState> {
        self.claim_press();
        self.queue.current()?;
        // A restored queue has not loaded its stream into the engine yet.
        // Use the visible position so Previous restarts it instead of going back.
        let restored = self.restored_position.is_some();
        let early = self.position() <= RESTART_THRESHOLD;
        let moved = early && self.queue.retreat();
        // A search that goes on is still part of the skips that led to it.
        if moved || !self.awaiting_match() {
            self.end_skips();
        }
        if early {
            self.end_reason = Some(EndReason::Skipped);
        }
        if moved {
            self.start_entry_going_back();
        } else if self.on_web() && matches!(self.phase, Phase::Loading | Phase::Open) {
            // Loading it again would count as another start.
            self.engine.seek(Duration::ZERO);
            self.set_playing(true);
            self.watch_from_now();
        } else if self.awaiting_match() {
            // It is on its way already: nothing is asked a second time.
        } else if early || restored || self.direct.as_ref().is_some_and(|d| d.media.is_none()) {
            self.start_entry();
        } else if self.on_web() || !self.restart_on_web() {
            self.play_current();
        }
        Some(self.commit())
    }

    pub fn seek(&mut self, position_ms: i64) -> Option<PlayerState> {
        // Media that is still opening, or never did, has nowhere to go.
        if !self.has_current() || matches!(self.phase, Phase::Loading | Phase::Failed(_)) {
            return None;
        }
        // The web player can only seek in a song whose length it knows.
        if self.on_web() && self.phase == Phase::Open && self.engine.duration().is_zero() {
            return None;
        }
        let wanted = Duration::from_millis(u64::try_from(position_ms).unwrap_or(0));
        if self.phase == Phase::Broken {
            return self.seek_without_stream(wanted).then(|| self.commit());
        }
        if self.restored_position.is_some() {
            let length = self.duration();
            // A length nobody knows bounds nothing.
            let target = match length.is_zero() {
                true => wanted,
                false => wanted.min(length),
            };
            if target == self.position() {
                return None;
            }
            self.restored_position = Some(target);
            return Some(self.commit());
        }
        let target = wanted.min(self.engine.duration());
        let unchanged = if self.phase == Phase::Ended {
            target == self.engine.duration()
        } else {
            millis(target) == millis(self.engine.position())
        };
        if unchanged {
            return None;
        }
        if self.expired() {
            if self.phase == Phase::Ended {
                self.set_playing(false);
            }
            self.replace_expired(target);
        } else if self.phase == Phase::Ended {
            // The engine let go of it at the end: open it again there.
            self.load(target, false);
        } else {
            self.engine.seek(target);
            self.watch_from_now();
        }
        Some(self.commit())
    }

    pub fn seek_by(&mut self, delta_ms: i64) -> Option<PlayerState> {
        let position = i64::from(millis(self.position()));
        self.seek(position.saturating_add(delta_ms))
    }

    pub fn set_volume(&mut self, volume: i64) -> Option<PlayerState> {
        // The clamp makes the cast exact.
        let volume = volume.clamp(0, 100) as u8;
        if volume == self.volume {
            return None;
        }
        self.volume = volume;
        self.engine.set_volume(volume);
        Some(self.commit())
    }

    pub fn change_volume(&mut self, delta: i64) -> Option<PlayerState> {
        self.set_volume(i64::from(self.volume).saturating_add(delta))
    }

    pub fn set_loudness_normalization(&mut self, enabled: bool) {
        self.engine.set_loudness_normalization(enabled);
    }

    pub fn set_equalizer(&mut self, equalizer: &Equalizer) {
        self.engine.set_equalizer(equalizer);
    }

    pub fn set_crossfade(&mut self, secs: u8) {
        self.engine.set_crossfade(secs);
    }

    pub fn audio_devices(&self) -> Vec<AudioDevice> {
        self.engine.audio_devices()
    }

    pub fn set_audio_device(&mut self, name: &str) -> Result<(), EngineError> {
        self.engine.set_audio_device(name)
    }

    /// Arms or disarms stopping playback at the end of the current track.
    pub fn set_stop_after_track(&mut self, stop: bool) {
        self.stop_after_track = stop;
        if stop {
            self.review_handover();
        }
    }

    /// Returns whether the sleep timer just paused playback at the end of a track.
    pub fn take_sleep_ended(&mut self) -> bool {
        std::mem::take(&mut self.sleep_ended)
    }

    /// Adjusts only the engine's output volume (used during sleep-timer fade-out)
    /// without altering the user's logical volume setting.
    pub fn set_engine_volume(&mut self, volume: u8) {
        self.engine.set_volume(volume.min(100));
    }

    /// Restores the engine's output volume to the user's normal volume setting.
    pub fn restore_engine_volume(&mut self) {
        self.engine.set_volume(self.volume);
    }

    /// Pauses playback for the sleep timer and immediately restores the engine's
    /// volume to the user's normal setting so the next play or launch is never muted.
    pub fn pause_for_sleep(&mut self) -> Option<PlayerState> {
        if self.playing {
            self.set_playing(false);
            self.engine.set_volume(self.volume);
            Some(self.commit())
        } else {
            self.engine.set_volume(self.volume);
            None
        }
    }

    /// See [`Queue::move_before`].
    pub fn move_queue_entry(
        &mut self,
        key: u32,
        before: Option<u32>,
    ) -> Result<Option<PlayerState>, PlayerError> {
        let moved = self.queue.move_before(key, before)?;
        if moved {
            // The user put it there: a refill leaves it.
            self.refills.keep(key);
        }
        Ok(moved.then(|| self.commit()))
    }

    /// Up to `limit` upcoming entries (never more than [`MAX_SLICE`]).
    pub fn queue_slice(&self, offset: usize, limit: usize) -> QueueSlice {
        let upcoming = self.queue.upcoming();
        QueueSlice {
            queue_revision: self.queue.revision(),
            offset,
            total: upcoming.len(),
            items: upcoming
                .iter()
                .skip(offset)
                .take(limit.min(MAX_SLICE))
                .filter_map(|entry| {
                    let (key, track, autoplay) = self.row(entry)?;
                    Some(QueueItem {
                        key,
                        track,
                        autoplay,
                    })
                })
                .collect(),
        }
    }

    pub fn on_engine_event(&mut self, event: EngineEvent) -> Option<PlayerEvent> {
        // While a stream is resolved, nothing the engine says is about it.
        let unresolved = self.direct.as_ref().is_some_and(|d| d.media.is_none());
        if !self.has_current() || unresolved || matches!(self.phase, Phase::Failed(_)) {
            return None;
        }
        match event {
            EngineEvent::Opening => self
                .web_opens()
                .map(|state| PlayerEvent::Changed(Box::new(state))),
            EngineEvent::Loaded => {
                if self.phase != Phase::Loading {
                    return None;
                }
                self.phase = Phase::Open;
                self.end_skips();
                self.skipped = None;
                if let Some(direct) = &mut self.direct {
                    direct.recovery.reconnecting = false;
                }
                self.watch_from_now();
                Some(PlayerEvent::Changed(Box::new(self.commit())))
            }
            EngineEvent::Duration => {
                if self.phase == Phase::Ended
                    || millis(self.engine.duration()) == self.reported_duration_ms
                {
                    return None;
                }
                Some(PlayerEvent::Changed(Box::new(self.commit())))
            }
            EngineEvent::Progress => {
                self.watch_progress();
                let position = self.engine.position();
                if self.phase != Phase::Open
                    || !self.playing
                    || position.as_secs() == self.reported_second
                {
                    return None;
                }
                self.reported_second = position.as_secs();
                Some(PlayerEvent::Position(PlayerPosition {
                    revision: self.revision,
                    position_ms: millis(position),
                }))
            }
            EngineEvent::Ended => {
                if self.phase == Phase::Ended {
                    return None;
                }
                if self.recoverable() && self.ended_early() {
                    self.drop_failed(self.reached());
                } else if self.stop_after_track {
                    self.stop_after_track = false;
                    self.sleep_ended = true;
                    self.end_listen(EndReason::Finished);
                    self.set_playing(false);
                    self.phase = Phase::Ended;
                } else if self.repeats_song() {
                    self.replay();
                } else if self.direct.is_some() && !self.is_queued() {
                    self.end_listen(EndReason::Finished);
                    // Real audio by itself stops here. Nothing advances.
                    self.set_playing(false);
                    self.phase = Phase::Ended;
                } else if self.advance() {
                    self.end_listen(EndReason::Finished);
                    // The engine may be on it already, with no gap.
                    if !self.follow_next() {
                        self.start_entry();
                    }
                } else {
                    self.end_listen(EndReason::Finished);
                    // The Queue is over: stay on the last song, ready to replay it.
                    // An edit as the song ended can leave the engine on a song
                    // it was told to drop. Pausing stops that one, and the next
                    // play loads over it.
                    self.set_playing(false);
                    self.phase = Phase::Ended;
                }
                Some(PlayerEvent::Changed(Box::new(self.commit())))
            }
            EngineEvent::Failed => {
                // A stream that has ended needs nothing more.
                if self.phase == Phase::Ended && self.recoverable() {
                    return None;
                }
                if self.on_web() {
                    let failed = self.direct.as_ref().map(|direct| direct.key);
                    if let Some(key) = failed {
                        self.mark_web_failed(key);
                    }
                    self.fall_back(self.reached());
                    if let Some(key) = failed {
                        self.forget_ahead(key);
                        self.say_fell_back(key);
                    }
                } else if self.recoverable() {
                    self.drop_failed(self.reached());
                } else {
                    self.set_playing(false);
                    self.phase = self.failure(EngineError::Unplayable);
                }
                Some(PlayerEvent::Changed(Box::new(self.commit())))
            }
        }
    }

    /// A panic in the event loop leaves playback in an unknown state: it is
    /// shown as failed, so the next play starts it again. Whatever recovery
    /// or the resolves ahead had planned is let go of, so a result that
    /// lands later cannot load over the notice.
    pub fn record_playback_failure(&mut self, message: &str) -> PlayerState {
        self.stop_engine();
        self.end_skips();
        self.skipped = None;
        self.set_playing(false);
        self.phase = Phase::Failed(message.to_owned());
        if let Some(direct) = &mut self.direct {
            direct.recovery.let_go();
        }
        self.commit()
    }
}
