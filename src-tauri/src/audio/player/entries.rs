//! Queued playback of library Tracks: each entry that becomes current is
//! resolved on its own turn, and one that cannot be played is passed over.

use super::*;
use crate::catalog::{Track, Unplayable};

/// Where the Queue's Tracks are found by id: the library, in the app.
pub trait TrackLookup: Send + Sync {
    fn track(&self, id: Uuid) -> Option<Track>;

    /// Whether matching has yet to have its turn with the song.
    fn waiting(&self, _: Uuid) -> bool {
        false
    }

    /// The songs that play next: matching takes those that wait for it first.
    /// Asked before they are read, and asks nothing of any service itself.
    fn match_first(&self, _: &[Uuid]) {}

    /// Why the service `track` plays from will not stream it, if it will not.
    fn unplayable(&self, _: &Track) -> Option<Unplayable> {
        None
    }

    /// The row a list shows for the song `id`, `None` for a song not known.
    fn row(&self, id: Uuid) -> Option<TrackRow> {
        let track = self.track(id)?;
        Some(TrackRow {
            unplayable: self.unplayable(&track),
            ..TrackRow::from(&track)
        })
    }

    /// [`Self::row`] for each of `ids`, in their order.
    fn rows(&self, ids: &[Uuid]) -> Vec<Option<TrackRow>> {
        ids.iter().map(|&id| self.row(id)).collect()
    }

    /// What plays `track` inside its own service's web player, if that service
    /// has one.
    fn web_media(&self, _: &Track) -> Option<Media> {
        None
    }

    /// Whether the web player may start a song now. Asks nothing of any service.
    fn web_ready(&self) -> bool {
        false
    }

    /// Whether the web player's account is connected. A song matching has yet
    /// to reach is then asked about at its turn to play.
    fn web_connected(&self) -> bool {
        false
    }

    /// Whether the user has turned web playback off.
    fn web_off(&self) -> bool {
        false
    }

    /// What `track` is streamed from as usual, if a service will stream it.
    /// Spotify's own song never is.
    fn stream_source(&self, track: &Track) -> Option<SourceRef> {
        let source = track.playable_source()?;
        self.unplayable(track).is_none().then(|| source.clone())
    }

    /// The source of the service `kind` that `track` can be streamed from.
    fn stream_of(&self, track: &Track, kind: SourceKind) -> Option<SourceRef> {
        let source = track.sources.iter().find(|source| source.kind == kind)?;
        // Asked of that source alone, whatever the song plays from as usual.
        let alone = Track {
            sources: vec![source.clone()],
            ..track.clone()
        };
        self.stream_source(&alone)
    }

    /// What `track` is streamed from: the source of the service `picked`, if the
    /// user picked one and it can be, and as usual otherwise.
    fn stream_picked(&self, track: &Track, picked: Option<SourceKind>) -> Option<SourceRef> {
        let chosen = picked.and_then(|kind| self.stream_of(track, kind));
        chosen.or_else(|| self.stream_source(track))
    }

    /// Whether only the web player can play `track`: nothing streams it.
    fn web_only(&self, track: &Track) -> bool {
        self.stream_source(track).is_none() && self.web_media(track).is_some()
    }
}

/// Knows no Track.
pub struct NoTracks;

impl TrackLookup for NoTracks {
    fn track(&self, _: Uuid) -> Option<Track> {
        None
    }
}

/// Some consecutive entries of the Queue as they were at one moment. Their
/// songs are not read yet.
pub struct SliceRead {
    queue_revision: u64,
    offset: usize,
    total: usize,
    entries: Vec<Entry>,
    tracks: Arc<dyn TrackLookup>,
}

impl SliceRead {
    /// Reads the rows. It asks the library, so the player is let go of first.
    /// An entry whose song is not known is left out.
    pub fn read(self) -> QueueSlice {
        let ids: Vec<Uuid> = self.entries.iter().map(|entry| entry.track).collect();
        let rows = self.tracks.rows(&ids);
        let items = self.entries.into_iter().zip(rows);
        QueueSlice {
            queue_revision: self.queue_revision,
            offset: self.offset,
            total: self.total,
            items: items
                .filter_map(|(entry, row)| {
                    Some(QueueItem {
                        key: entry.key,
                        track: row?,
                        autoplay: entry.autoplay,
                    })
                })
                .collect(),
        }
    }
}

/// Where a queued song goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Placement {
    /// Right after the current song.
    Next,
    /// After what the user queued, ahead of the Recommender's picks.
    Last,
}

/// Songs passed over one after the other before playback stops, so a list of
/// songs that all fail does not send a request for each.
pub(super) const MAX_SKIPS: usize = 5;

#[cfg(test)]
thread_local! {
    /// How often this thread has copied a Queue out to be saved.
    pub(crate) static SNAPSHOTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl<E: Engine> Player<E> {
    pub fn set_tracks(&mut self, tracks: Box<dyn TrackLookup>) {
        self.tracks = tracks.into();
    }

    /// Queues the Tracks by id and plays the one at `start`. Nothing is looked
    /// up but that one.
    pub fn play_list(
        &mut self,
        tracks: Vec<Uuid>,
        start: usize,
    ) -> Result<PlayerState, PlayerError> {
        self.play_list_from(tracks, start, None)
    }

    /// As [`Self::play_list`], with the entry at `start` played from `source` if
    /// the user picked one and it can be, and as usual otherwise. The entry
    /// keeps the pick, also when it starts again.
    pub fn play_list_from(
        &mut self,
        tracks: Vec<Uuid>,
        start: usize,
        source: Option<SourceKind>,
    ) -> Result<PlayerState, PlayerError> {
        self.start_list(tracks, start, source)?;
        self.drop_radio();
        Ok(self.commit())
    }

    /// Replaces the Queue and starts the entry at `start`.
    pub(super) fn start_list(
        &mut self,
        tracks: Vec<Uuid>,
        start: usize,
        source: Option<SourceKind>,
    ) -> Result<(), QueueError> {
        self.queue.replace(tracks, start)?;
        self.refills.reset();
        self.picked.clear();
        self.web_failed.clear();
        if let Some((key, kind)) = self.queue.current().map(|entry| entry.key).zip(source) {
            self.pick(key, kind);
        }
        self.skipped = None;
        self.end_skips();
        self.start(false, None);
        Ok(())
    }

    /// Restores a saved queue without starting playback. The library has
    /// already dropped missing history and upcoming Tracks; a missing current
    /// Track makes the snapshot unusable.
    pub fn restore_queue(&mut self, saved: crate::library::SavedQueue) -> Option<PlayerState> {
        self.find(saved.current.track)?;
        let position = Duration::from_millis(saved.position_ms);
        let start = saved.current_index();
        let entries = saved.entries().into_iter();
        let entries = entries.map(|entry| (entry.track, entry.autoplay)).collect();
        self.queue.restore_saved(entries, start).ok()?;
        self.refills.reset();
        self.direct = None;
        self.playing = false;
        self.phase = Phase::Open;
        self.restored_position = Some(position);
        self.skipped = None;
        Some(self.commit())
    }

    /// A snapshot for the background queue writer: queue edits, playing state,
    /// and the current position. It does not write the library.
    pub fn queue_persistence_snapshot(&self) -> (u64, bool, Option<crate::library::QueueSnapshot>) {
        let saved = self.saved_queue().map(|queue| {
            // A song playing by itself may be new to the library.
            let alone = match self.queue.current() {
                Some(_) => None,
                None => self.current_track(),
            };
            crate::library::QueueSnapshot { queue, alone }
        });
        (
            self.queue.revision(),
            self.playing && self.phase == Phase::Open && saved.is_some(),
            saved,
        )
    }

    /// [`Player::queue_persistence_snapshot`] with its revision, if `wanted`
    /// says so of that revision and of whether a song plays. Nothing is copied
    /// otherwise: a Queue can be very long, and most changes are not its own.
    pub fn queue_persistence_snapshot_if(
        &self,
        wanted: impl FnOnce(u64, bool) -> bool,
    ) -> Option<(u64, Option<crate::library::QueueSnapshot>)> {
        let has_current = self.queue.current().is_some() || self.direct.is_some();
        let playing = self.playing && self.phase == Phase::Open && has_current;
        if !wanted(self.queue.revision(), playing) {
            return None;
        }
        let (revision, _, saved) = self.queue_persistence_snapshot();
        Some((revision, saved))
    }

    /// What a new launch should put back: the Queue around its current song, or
    /// the song playing by itself. A local file cannot be kept.
    pub fn saved_queue(&self) -> Option<crate::library::SavedQueue> {
        #[cfg(test)]
        SNAPSHOTS.with(|taken| taken.set(taken.get() + 1));
        let saved = |entry: &Entry| crate::library::SavedEntry {
            track: entry.track,
            autoplay: entry.autoplay,
        };
        let current = match self.queue.current() {
            Some(entry) => saved(entry),
            None => {
                let id = self.direct.as_ref()?.row.id;
                let kept = self.current_track().is_some() || self.find(id).is_some();
                kept.then(|| id.into())?
            }
        };
        Some(crate::library::SavedQueue {
            history: self.queue.history().iter().map(saved).collect(),
            current,
            upcoming: self.queue.upcoming().iter().map(saved).collect(),
            position_ms: u64::try_from(self.position().as_millis()).unwrap_or(u64::MAX),
        })
    }

    /// [`Player::enqueue_behind`] with no stand-alone song that was kept.
    #[cfg(test)]
    pub fn enqueue(
        &mut self,
        id: Uuid,
        placement: Placement,
    ) -> Result<Option<PlayerState>, PlayerError> {
        self.enqueue_behind(id, placement, None)
    }

    /// Adds a song the library knows to the Queue. The current song is left
    /// alone: it is neither restarted nor reloaded. With nothing in the Queue
    /// the song plays at once, unless a stand-alone song is playing: that one
    /// becomes the current entry and the new song follows it. `kept` names that
    /// song by the id its row shows and the id the library keeps it under,
    /// which the entry gets. A song with no id at all cannot be an entry.
    pub fn enqueue_behind(
        &mut self,
        id: Uuid,
        placement: Placement,
        kept: Option<(Uuid, Uuid)>,
    ) -> Result<Option<PlayerState>, PlayerError> {
        if self.find(id).is_none() {
            return Err(PlayerError::UnknownTrack { id });
        }
        if self.queue.current().is_none() {
            let standalone = self
                .direct
                .as_ref()
                .filter(|_| !matches!(self.phase, Phase::Failed(_)));
            let alone = standalone
                .map(|direct| direct.row.id)
                .map(|shown| match kept {
                    Some((of, kept)) if of == shown => kept,
                    _ => shown,
                })
                .filter(|alone| !alone.is_nil());
            let Some(alone) = alone else {
                return self.play_list(vec![id], 0).map(Some);
            };
            self.adopt_alone(alone);
        }
        match placement {
            Placement::Next => self.queue.insert_next(id),
            Placement::Last => self.queue.insert_last(id),
        };
        Ok(Some(self.commit()))
    }

    /// The song of the play command `press` plays by itself: now that the
    /// library keeps it as `id`, it becomes the Queue's only entry, so that
    /// autoplay follows it. Its stream goes on as it is. Nothing changes once a
    /// later play command was made, or after a failure.
    pub fn queue_alone(&mut self, press: u64, id: Uuid) -> Option<PlayerState> {
        let failed = matches!(self.phase, Phase::Failed(_));
        if !self.is_latest_press(press) || self.queue.current().is_some() || failed {
            return None;
        }
        self.adopt_alone(id).then(|| self.commit())
    }

    /// The song that plays by itself becomes the Queue's only entry, as `id`,
    /// which keeps the source it plays from. A song the web player plays by
    /// itself is a preview or has no match, so no choice is kept for it.
    /// `false` if no song plays.
    pub(super) fn adopt_alone(&mut self, id: Uuid) -> bool {
        let Some(direct) = &mut self.direct else {
            return false;
        };
        direct.queued = true;
        let kind = direct.source.as_ref().map(|source| source.kind);
        let (key, kind) = (direct.key, kind.filter(|_| !direct.web));
        self.queue.adopt(key, id);
        if let Some(kind) = kind {
            self.pick(key, kind);
        }
        true
    }

    /// Keeps `kind` as the source the entry `key` plays from. What is kept of
    /// entries that have left the Queue is dropped.
    pub(super) fn pick(&mut self, key: u32, kind: SourceKind) {
        let queued = self.queued_keys();
        self.picked.retain(|key, _| queued.contains(key));
        self.picked.insert(key, kind);
    }

    /// Notes that the web player has failed the entry `key`, as [`Self::pick`]
    /// keeps a source.
    pub(super) fn mark_web_failed(&mut self, key: u32) {
        let queued = self.queued_keys();
        self.web_failed.retain(|key| queued.contains(key));
        self.web_failed.insert(key);
    }

    pub(super) fn queued_keys(&self) -> HashSet<u32> {
        let entries = self.queue.history().iter().chain(self.queue.upcoming());
        entries
            .chain(self.queue.current())
            .map(|entry| entry.key)
            .collect()
    }

    /// Takes one upcoming entry out. The current one is refused.
    pub fn remove_queue_entry(&mut self, key: u32) -> Result<PlayerState, PlayerError> {
        self.queue.remove(key)?;
        Ok(self.commit())
    }

    /// Plays the entry `key` now, whether it is upcoming or played. Those
    /// before an upcoming one are passed over: they become history without a
    /// play, so they count as neither a play nor a skip. A played one plays
    /// again, and everything after it waits as before. The song that was
    /// playing ends as skipped, as with Next. `None` when `key` is the current
    /// entry. The entry starts as any other does, so it takes the stream
    /// resolved ahead, the web player or its match, and the entries after it
    /// are resolved ahead as usual.
    pub fn jump_to_entry(&mut self, key: u32) -> Result<Option<PlayerState>, PlayerError> {
        self.claim_press();
        let played = self.queue.history().iter().any(|entry| entry.key == key);
        if !self.queue.jump_to(key)? {
            return Ok(None);
        }
        self.end_listen(EndReason::Skipped);
        self.end_skips();
        // A replayed song changes nothing after it: only a jump forward tops up.
        if !played {
            self.keep_picks_waiting();
        }
        if played {
            self.start_entry_going_back();
        } else {
            self.start_entry();
        }
        Ok(Some(self.commit()))
    }

    /// Drops every upcoming entry, if there are any.
    pub fn clear_queue(&mut self) -> Option<PlayerState> {
        self.drop_radio();
        // The user asked for an empty Queue: no radio runs on, and this song
        // asks for nothing.
        self.refills.seed = None;
        self.refills.seeds.clear();
        self.refills.picks.clear();
        self.refills.picks_for = None;
        let cleared = self.queue.clear_upcoming();
        self.settle_radio();
        cleared.then(|| self.commit())
    }

    /// Up to `limit` entries before the current one, the latest first (never
    /// more than [`MAX_SLICE`]).
    pub fn history_window(&self, offset: usize, limit: usize) -> SliceRead {
        let history = self.queue.history();
        self.slice_read(history.iter().rev(), history.len(), offset, limit)
    }

    /// The window of `entries`, `total` in all, that starts at `offset`.
    pub(super) fn slice_read<'a>(
        &self,
        entries: impl Iterator<Item = &'a Entry>,
        total: usize,
        offset: usize,
        limit: usize,
    ) -> SliceRead {
        let window = entries.skip(offset).take(limit.min(MAX_SLICE));
        SliceRead {
            queue_revision: self.queue.revision(),
            offset,
            total,
            entries: window.copied().collect(),
            tracks: Arc::clone(&self.tracks),
        }
    }

    /// [`Self::history_window`], read at once.
    #[cfg(test)]
    pub fn history_slice(&self, offset: usize, limit: usize) -> QueueSlice {
        self.history_window(offset, limit).read()
    }

    /// The current song and every one after it, as they are at this moment.
    /// A song playing by itself comes as the Track to keep, which the library
    /// may not have yet; all others come as their ids. It asks the library
    /// nothing.
    pub fn songs_ahead(&self) -> (Option<Track>, Vec<Uuid>) {
        let Some(current) = self.queue.current() else {
            let alone = self.current_track();
            let row = self.direct.as_ref().map(|direct| direct.row.id);
            let ids = row.filter(|_| alone.is_none()).into_iter().collect();
            return (alone, ids);
        };
        let ahead = std::iter::once(current).chain(self.queue.upcoming());
        (None, ahead.map(|entry| entry.track).collect())
    }

    /// The Track of an entry, as the library holds it.
    pub(super) fn find(&self, id: Uuid) -> Option<Track> {
        self.tracks.track(id)
    }

    /// The source the user picked for the entry `key`, which it plays from each
    /// time it starts. Spotify is left alone once its web player has failed the
    /// song.
    pub(super) fn picked_for(&self, key: u32) -> Option<SourceKind> {
        let kind = self.picked.get(&key).copied()?;
        let failed = kind == SourceKind::Spotify && self.web_failed.contains(&key);
        (!failed).then_some(kind)
    }

    /// Starts the current entry. Its Track shows as loading and waits for its stream, which the watcher resolves; one with
    /// no stream plays in the web player, and one that has neither is passed
    /// over.
    pub(super) fn start_entry(&mut self) {
        self.start(false, None);
    }

    /// Starts a restored entry from its saved position.
    pub(super) fn start_entry_at(&mut self, at: Duration) {
        self.start_at(false, None, at);
    }

    /// As [`Self::start_entry`], after a step back: songs with nothing to play
    /// from are passed over backwards, and forwards again once there is nothing
    /// further back.
    pub(super) fn start_entry_going_back(&mut self) {
        self.start(true, None);
    }

    /// As [`Self::start_entry`], but the entry `key` plays from its match, not
    /// in the web player.
    pub(super) fn start_without_web(&mut self, key: u32) {
        self.start(false, Some(key));
    }

    fn start(&mut self, back: bool, no_web: Option<u32>) {
        self.start_at(back, no_web, Duration::ZERO);
    }

    fn start_at(&mut self, mut back: bool, no_web: Option<u32>, mut at: Duration) {
        self.restored_position = None;
        // Passing over such a song sends no request, so it does not count
        // towards `MAX_SKIPS`. One round of the Queue is the most it takes, also
        // when the Recommender keeps adding songs.
        let limit = self.queue.history().len() + 1 + self.queue.upcoming().len() + MAX_SKIPS;
        let mut passed = 0;
        // A search asked for an earlier start says nothing of this one.
        self.wanted = None;
        // Songs passed over in this call, told in one notice.
        let mut skips = 0;
        loop {
            let Some(entry) = self.queue.current().copied() else {
                return;
            };
            let picked = self.picked_for(entry.key);
            let track = self.tracks.track(entry.track);
            let source = track
                .as_ref()
                .and_then(|track| self.tracks.stream_picked(track, picked));
            // The match comes first: the web player is for a song with no
            // stream, or one the user asked to hear from Spotify.
            let web_first = picked == Some(SourceKind::Spotify) || source.is_none();
            let web = track
                .as_ref()
                .filter(|_| web_first && no_web != Some(entry.key));
            if web.is_some_and(|track| self.try_web_at(entry.key, track, at, true)) {
                return;
            }
            let barred = track.as_ref().and_then(|t| self.tracks.unplayable(t));
            let row = track.as_ref().map_or_else(
                || TrackRow::untagged("A missing song".to_owned()),
                |track| TrackRow {
                    unplayable: barred,
                    ..TrackRow::from(track)
                },
            );
            self.stop_engine();
            // The entry holds whether the song is the web player's own, so the
            // window check reads no library.
            self.direct = Some(Direct {
                key: entry.key,
                queued: true,
                media: None,
                source: source.clone(),
                web: track
                    .as_ref()
                    .is_some_and(|track| self.tracks.web_only(track)),
                row,
                recovery: Recovery::going_on(at, Duration::ZERO),
                reached: None,
            });
            self.phase = Phase::Loading;
            self.set_playing(true);
            if source.is_some() {
                self.plan_replacement();
                return;
            }
            let waiting = track.is_some() && self.tracks.waiting(entry.track);
            let askable = waiting && barred.is_none() && !self.unfound.contains(&entry.track);
            if askable && self.tracks.web_connected() {
                self.want_match(entry.key, entry.track, back);
                return;
            }
            let message = match &track {
                Some(track) if barred.is_some() => barred_message(&track.title, barred),
                Some(track) if self.tracks.web_off() && self.tracks.web_media(track).is_some() => {
                    format!(
                        "Spotify playback is off in Settings, so “{}” cannot play.",
                        track.title
                    )
                }
                Some(track) if waiting => format!("“{}” is not matched yet.", track.title),
                Some(track) if self.web_paused(track) => {
                    format!("Spotify playback is paused for “{}”.", track.title)
                }
                Some(track) => format!("No match for “{}”.", track.title),
                None => {
                    "Lumen skipped “A missing song”: it is not in the library any more.".to_owned()
                }
            };
            // A failed autoplay song is remembered for this player session, so
            // a dead pick is not asked for again after the Queue changes.
            if entry.autoplay && !self.is_listening_to(entry.key) {
                self.recommender.failed_pick(entry.track);
            }
            // A barred song shows that on its row, so passing over it needs no
            // notice.
            skips += usize::from(barred.is_none());
            let notice = match &track {
                Some(track) if skips > 1 => format!(
                    "Lumen skipped {skips} songs it cannot play, the last “{}”.",
                    track.title
                ),
                _ => message.clone(),
            };
            let skipped = barred.is_none().then(|| {
                Box::new(Skipped {
                    key: entry.key,
                    message: notice,
                })
            });
            // Without a notice of its own, an earlier one stays.
            if back && self.queue.retreat() {
                self.skipped = skipped.or_else(|| self.skipped.take());
                continue;
            }
            back = false;
            passed += 1;
            let entries = self.queue.history().len() + 1 + self.queue.upcoming().len();
            let round = self.queue.repeat() == Repeat::All && passed >= entries;
            let earlier = self.skipped.take();
            if !round && passed < limit && self.advance_skip(entry.autoplay) {
                self.skipped = skipped.or(earlier);
                at = Duration::ZERO;
                continue;
            }
            self.set_playing(false);
            // The error says it: an earlier skip must not speak over it.
            self.skipped = None;
            self.phase = Phase::Failed(message);
            return;
        }
    }

    /// Moves on from an entry that cannot be played. Only a pick is followed
    /// by another: a list of the user's that ends in songs nothing can play
    /// stops, rather than turn into a radio.
    fn advance_skip(&mut self, autoplay: bool) -> bool {
        if autoplay {
            self.advance()
        } else {
            self.queue.advance()
        }
    }

    /// The current song cannot be played, for `reason`. The one rule for what
    /// comes of that: a queued song that was to play is passed over, and any
    /// other stays where it is, failed and paused, as the next one would start
    /// playing by itself.
    pub(super) fn give_up_on_entry(&mut self, reason: &str) {
        if self.is_queued() && self.playing {
            self.skip_entry(reason);
        } else {
            self.stop_recovering(Some(reason));
        }
    }

    /// The current queued song cannot be played. Says so and goes on with the
    /// next entry; with none to go on to, or too many passed over, it stops.
    pub(super) fn skip_entry(&mut self, reason: &str) {
        let autoplay = self.queue.current().is_some_and(|entry| entry.autoplay);
        let failed_pick = self
            .queue
            .current()
            .filter(|entry| entry.autoplay && !self.is_listening_to(entry.key))
            .map(|entry| entry.track);
        if let Some(id) = failed_pick {
            self.recommender.failed_pick(id);
        }
        let Some(direct) = &self.direct else {
            return;
        };
        let key = direct.key;
        let skipped = Box::new(Skipped {
            key,
            message: format!("Lumen skipped “{}”: {reason}.", direct.row.title),
        });
        // A repeating Queue does not come round to a song it just passed over.
        let entries = self.queue.history().len() + 1 + self.queue.upcoming().len();
        let round = self.queue.repeat() == Repeat::All && self.skips + 1 >= entries;
        if self.skips < MAX_SKIPS && !round && self.advance_skip(autoplay) {
            self.skips += 1;
            self.skipped = Some(skipped);
            self.start_entry();
        } else {
            self.stop_recovering(Some(reason));
            let radio_to_come = self.refills.awaited == Some(self.radio);
            if radio_to_come && self.refills.seed == Some(key) {
                self.stranded = Some((key, reason.to_owned()));
            }
        }
    }
}

/// What playback says when it stops on a song its service will not stream.
fn barred_message(title: &str, why: Option<Unplayable>) -> String {
    match why {
        Some(Unplayable::Preview) => {
            format!("SoundCloud only lets Lumen play a preview of “{title}”.")
        }
        Some(Unplayable::Blocked) => {
            format!("“{title}” is not available here on SoundCloud.")
        }
        Some(Unplayable::Gone) => format!("“{title}” is no longer on SoundCloud."),
        Some(Unplayable::Refused) | None => {
            format!("SoundCloud does not let Lumen play “{title}”.")
        }
    }
}

#[cfg(test)]
mod tests;
