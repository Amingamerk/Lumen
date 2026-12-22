//! Resolving ahead: while a queued song plays, the streams of the next entries
//! are asked for, one at a time, so that moving on needs no run. Only what they
//! play from is remembered here. The resolver keeps the streams, and resolving
//! fetches no audio. As with recovery, the player only decides: whoever watches it reads
//! the library and resolves, and hands the outcome back.

use std::collections::HashMap;
use std::fmt;
use std::time::Duration;

use super::*;
use crate::resolver::reuse_ms;

/// How many entries after the current one are resolved ahead.
const AHEAD: usize = 2;

/// How long a song plays before anything is resolved ahead in the app, so that
/// songs skipped in quick succession cost no run.
pub const AHEAD_DELAY: Duration = Duration::from_secs(3);

/// What became of an entry that was asked for ahead.
#[derive(Debug, Clone, Copy)]
enum Settled {
    /// Its stream can be used without a run until then (Unix milliseconds).
    Ready { until_ms: u64 },
    /// It is left until it is current.
    Failed,
}

/// What one entry that was looked up plays from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looked {
    key: u32,
    /// `None` for one with nothing to resolve.
    pub(super) source: Option<SourceRef>,
    /// Whether only the web player can play the song.
    web: bool,
}

/// The entries that were looked up.
pub type Found = Vec<Looked>;

/// The library reads the entries to come still need, to be run away from the
/// player.
pub struct Lookup {
    tracks: Arc<dyn TrackLookup>,
    /// The source the user picked, for those of `entries` with one.
    picked: HashMap<u32, SourceKind>,
    /// Entry key and Track id.
    entries: Vec<(u32, Uuid)>,
    /// The Tracks of all the entries to come, also those read before.
    coming: Vec<Uuid>,
}

impl fmt::Debug for Lookup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lookup")
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl Lookup {
    /// Reads the library, so it belongs on a blocking thread.
    pub fn run(&self) -> Found {
        // Told before they are read: a match made after this is told back.
        self.tracks.match_first(&self.coming);
        let looked = |&(key, id)| {
            let Some(track) = self.tracks.track(id) else {
                return Looked {
                    key,
                    source: None,
                    web: false,
                };
            };
            let picked = self.picked.get(&key).copied();
            // As at its start: a song picked on Spotify takes the web player.
            let web = self.tracks.web_only(&track)
                || (picked == Some(SourceKind::Spotify)
                    && self.tracks.web_media(&track).is_some()
                    && self.tracks.web_ready());
            let source = (!web)
                .then(|| self.tracks.stream_picked(&track, picked))
                .flatten();
            Looked { key, source, web }
        };
        self.entries.iter().map(looked).collect()
    }

    /// What to take if the lookup is lost: none of them has anything to play.
    pub fn unanswered(&self) -> Found {
        let nothing = |&(key, _): &(u32, Uuid)| Looked {
            key,
            source: None,
            web: false,
        };
        self.entries.iter().map(nothing).collect()
    }
}

#[derive(Debug, Default)]
pub(super) struct Ahead {
    /// What the library said of the entries to come. An entry's key is never
    /// used again, so this stays true.
    sources: Found,
    /// Whether a lookup is out.
    looking: bool,
    /// Whether what it will say is out of date.
    outdated: bool,
    /// The resolve in progress.
    running: Option<Fetch>,
    /// The keys of the entries that had nothing to resolve when it was asked
    /// for.
    had_nothing: Vec<u32>,
    /// By source, for the current entry and the ones resolved ahead only.
    settled: Vec<(SourceRef, Settled)>,
    /// The key of the song during which a resolve failed: no more are asked
    /// for while it is current.
    failed_during: Option<u32>,
    /// How long a song plays before this begins.
    delay: Duration,
    /// The key of the song that plays, and when it was first seen to, in
    /// monotonic time.
    since: Option<(u32, Duration)>,
}

impl Ahead {
    /// What the entry `key` plays from, once it has been looked up.
    pub(super) fn source(&self, key: u32) -> Option<&Option<SourceRef>> {
        let found = self.sources.iter().find(|looked| looked.key == key);
        found.map(|looked| &looked.source)
    }

    /// Whether only the web player can play the song of the entry `key`.
    pub(super) fn on_web(&self, key: u32) -> bool {
        self.sources
            .iter()
            .any(|looked| looked.key == key && looked.web)
    }

    fn settled(&self, source: &SourceRef) -> Option<Settled> {
        let found = self.settled.iter().find(|(known, _)| known == source);
        found.map(|&(_, settled)| settled)
    }

    /// Whether the stream of `source` is known to need no run.
    pub(super) fn ready(&self, source: &SourceRef, now_ms: u64) -> bool {
        matches!(self.settled(source), Some(Settled::Ready { until_ms }) if now_ms < until_ms)
    }

    /// Whether asking for `source` ahead now would be of use.
    fn unsettled(&self, source: &SourceRef, now_ms: u64) -> bool {
        match self.settled(source) {
            None => true,
            // A stream that has grown too old is resolved again.
            Some(Settled::Ready { until_ms }) => now_ms >= until_ms,
            Some(Settled::Failed) => false,
        }
    }

    /// Drops what is known of `source`, as when its stream turned out bad.
    pub(super) fn forget(&mut self, source: &SourceRef) {
        self.settled.retain(|(known, _)| known != source);
    }

    /// Whether `source` is only what a match has since given an entry that had
    /// nothing when the run in progress was asked for.
    fn matched_since(&self, source: &SourceRef) -> bool {
        self.sources.iter().any(|looked| {
            self.had_nothing.contains(&looked.key) && looked.source.as_ref() == Some(source)
        })
    }

    /// The song being resolved.
    pub(super) fn resolving(&self) -> Option<&SourceRef> {
        self.running.as_ref().map(|fetch| &fetch.source)
    }
}

impl<E: Engine> Player<E> {
    /// Gives up a resolve ahead that is no longer the one to run, and forgets
    /// what has had its turn or left the window. Called after every change.
    pub fn review_ahead(&mut self) {
        let keys: Vec<u32> = self.queue.coming(AHEAD).iter().map(|e| e.key).collect();
        self.ahead
            .sources
            .retain(|looked| keys.contains(&looked.key));
        let current = self.direct.as_ref().and_then(|d| d.source.clone());
        let (coming, all_known) = self.coming_sources();
        // A failure is forgotten once its song is current: the usual rules
        // look after it from there.
        self.ahead.settled.retain(|(source, settled)| {
            if current.as_ref() == Some(source) {
                matches!(settled, Settled::Ready { .. })
            } else {
                !all_known || coming.contains(source)
            }
        });
        let key = self.direct.as_ref().map(|direct| direct.key);
        if self.ahead.failed_during != key {
            self.ahead.failed_during = None;
        }
        let Some(running) = self.ahead.resolving() else {
            return;
        };
        let now_ms = self.clock.wall_ms();
        let wanted = match &current {
            // The song moved on to it: its answer is what the song waits for.
            Some(current) if current == running => true,
            current => {
                // A current song that needs a run of its own goes first.
                let in_the_way = self.fetch_pending()
                    && current
                        .as_ref()
                        .is_some_and(|source| !self.ahead.ready(source, now_ms));
                // A match that arrives meanwhile does not end it, as it would
                // have to run again, unless it is the very same source.
                let next = coming.iter().find(|source| {
                    current.as_ref() != Some(*source)
                        && self.may_prepare(source, now_ms)
                        && (*source == running || !self.ahead.matched_since(source))
                });
                // Until the library has been read, it may still be the one.
                !in_the_way && next.map_or(!all_known, |source| source == running)
            }
        };
        if !wanted {
            self.ahead.running = None;
        }
    }

    /// Gives up resolving ahead and forgets what it found, as while nothing may
    /// be asked of YouTube. A stream handed to the engine is taken back.
    pub fn stop_ahead(&mut self) {
        self.drop_next();
        self.ahead.running = None;
        self.ahead.settled.clear();
        self.ahead.failed_during = None;
    }

    /// Names the services nothing may be asked of now, as while one cools down
    /// or nobody is signed in to it. What was found of their songs, or is being
    /// asked or held for them, is dropped; the other services carry on.
    pub fn shut_services(&mut self, shut: &[SourceKind]) {
        if self.shut == shut {
            return;
        }
        self.shut = shut.to_vec();
        self.ahead.failed_during = None;
        let closed = |source: &SourceRef| shut.contains(&source.kind);
        self.ahead.settled.retain(|(source, _)| !closed(source));
        if self.ahead.resolving().is_some_and(closed) {
            self.ahead.running = None;
        }
        let next = self.queue.coming(1).first().map(|entry| entry.key);
        let next = next.and_then(|key| self.ahead.source(key)?.as_ref());
        if next.is_some_and(closed) {
            self.drop_next();
        }
    }

    /// Whether `source` is to be asked for before its turn.
    fn may_prepare(&self, source: &SourceRef, now_ms: u64) -> bool {
        !self.shut.contains(&source.kind) && self.ahead.unsettled(source, now_ms)
    }

    /// The library reads to make before more can be resolved ahead, if any are
    /// needed and none are out.
    pub fn due_lookup(&mut self) -> Option<Lookup> {
        if self.ahead.looking {
            return None;
        }
        let coming = self.queue.coming(AHEAD);
        let entries: Vec<(u32, Uuid)> = coming
            .iter()
            .filter(|entry| self.ahead.source(entry.key).is_none())
            .map(|entry| (entry.key, entry.track))
            .collect();
        if entries.is_empty() {
            return None;
        }
        self.ahead.looking = true;
        let picked = entries
            .iter()
            .filter_map(|&(key, _)| Some((key, self.picked_for(key)?)))
            .collect();
        Some(Lookup {
            tracks: Arc::clone(&self.tracks),
            picked,
            entries,
            coming: coming.iter().map(|entry| entry.track).collect(),
        })
    }

    /// Takes what a lookup found.
    pub fn learn(&mut self, found: Found) {
        self.ahead.looking = false;
        // A read that began before a match changed says nothing any more.
        if !std::mem::take(&mut self.ahead.outdated) {
            self.ahead.sources.extend(found);
        }
        self.review_web();
    }

    /// Lets go of a lookup that will never answer, as when whoever ran it has
    /// dropped it, so that the next one can be asked for.
    pub fn drop_lookup(&mut self) {
        self.ahead.looking = false;
        self.ahead.outdated = false;
    }

    /// Has the entry `key` read again, as what it plays from may have changed.
    pub(super) fn forget_ahead(&mut self, key: u32) {
        self.ahead.sources.retain(|looked| looked.key != key);
        self.ahead.outdated = self.ahead.looking;
    }

    /// What plays some songs has changed: the entries to come are read again,
    /// and a stream handed to the engine is taken back.
    pub fn matches_changed(&mut self) -> PlayerState {
        self.ahead.sources.clear();
        self.ahead.outdated = self.ahead.looking;
        self.drop_next();
        self.commit()
    }

    /// Matching found what plays the song `track`. An entry of it that is
    /// coming up is read again, so that it can be resolved ahead. `None` if
    /// none is.
    pub fn song_matched(&mut self, track: Uuid) -> Option<PlayerState> {
        let coming = self.queue.coming(AHEAD);
        let mut keys = coming
            .iter()
            .filter(|entry| entry.track == track)
            .map(|entry| entry.key)
            .peekable();
        keys.peek()?;
        for key in keys {
            self.forget_ahead(key);
        }
        Some(self.commit())
    }

    #[cfg(test)]
    pub fn looking_up(&self) -> bool {
        self.ahead.looking
    }

    /// Has a song play for `delay` before anything is resolved ahead.
    pub fn set_ahead_delay(&mut self, delay: Duration) {
        self.ahead.delay = delay;
    }

    /// Whether the current song waits for the resolve ahead in progress.
    pub fn awaited_ahead(&self) -> bool {
        self.resolving_current()
    }

    /// How long until [`Self::due_ahead`] may ask, if it is the delay alone
    /// that holds it back.
    pub(super) fn ahead_wait(&self) -> Option<Duration> {
        let direct = self.direct.as_ref().filter(|direct| direct.queued)?;
        if self.ahead.running.is_some() || !self.playing || self.phase != Phase::Open {
            return None;
        }
        let (key, since) = self.ahead.since?;
        let left = (since + self.ahead.delay).saturating_sub(self.clock.monotonic());
        (key == direct.key && !left.is_zero()).then_some(left)
    }

    /// The next entry to resolve ahead, if one is due: only while a queued song
    /// plays, once it has for the delay, and only one at a time.
    pub fn due_ahead(&mut self) -> Option<Fetch> {
        let direct = self.direct.as_ref().filter(|direct| direct.queued)?;
        if self.ahead.running.is_some()
            || !self.playing
            || self.phase != Phase::Open
            || self.ahead.failed_during == Some(direct.key)
        {
            return None;
        }
        let now = self.clock.monotonic();
        let since = match self.ahead.since {
            Some((key, since)) if key == direct.key => since,
            _ => now,
        };
        self.ahead.since = Some((direct.key, since));
        if now < since + self.ahead.delay {
            return None;
        }
        let now_ms = self.clock.wall_ms();
        let (coming, _) = self.coming_sources();
        let source = coming.into_iter().find(|source| {
            direct.source.as_ref() != Some(source) && self.may_prepare(source, now_ms)
        })?;
        self.tickets = self.tickets.wrapping_add(1);
        let fetch = Fetch {
            ticket: self.tickets,
            source,
        };
        self.ahead.running = Some(fetch.clone());
        let keys = self.queue.coming(AHEAD).into_iter().map(|entry| entry.key);
        self.ahead.had_nothing = keys
            .filter(|&key| matches!(self.ahead.source(key), Some(None)))
            .collect();
        Some(fetch)
    }

    /// Whether the resolve ahead `ticket` is still wanted.
    pub fn awaits_ahead(&self, ticket: u32) -> bool {
        self.ahead
            .running
            .as_ref()
            .is_some_and(|fetch| fetch.ticket == ticket)
    }

    /// Asked when the run of `ticket` could start, also after it has waited its
    /// turn: whether it still may. None starts while the song is paused or
    /// loading, unless the song is waiting for this very run. One held back is
    /// given up, not failed, and is asked for again later.
    pub fn may_run_ahead(&mut self, ticket: u32) -> bool {
        if !self.awaits_ahead(ticket) {
            return false;
        }
        let may = self.resolving_current() || (self.playing && self.phase == Phase::Open);
        if !may {
            self.ahead.running = None;
        }
        may
    }

    /// Takes the outcome of the resolve ahead `ticket`: when the stream found
    /// expires (Unix seconds), or why there is none. A stale one changes
    /// nothing. If the song waits for it, a failure is that song's answer too,
    /// so that it is not asked for a second time.
    pub fn finish_ahead(
        &mut self,
        ticket: u32,
        outcome: Result<Option<u64>, NoStream>,
    ) -> Option<PlayerState> {
        if !self.awaits_ahead(ticket) {
            return None;
        }
        let awaited = self.resolving_current();
        let Fetch { source, .. } = self.ahead.running.take()?;
        let expires_at = outcome.as_ref().ok().copied().flatten();
        let until_ms = expires_at.map_or(0, |at| {
            at.saturating_mul(1_000)
                .saturating_sub(reuse_ms(source.kind))
        });
        // One that is too old already would only be asked for over and over.
        let settled = if until_ms > self.clock.wall_ms() {
            Settled::Ready { until_ms }
        } else {
            self.ahead.failed_during = self.direct.as_ref().map(|direct| direct.key);
            Settled::Failed
        };
        self.ahead.forget(&source);
        self.ahead.settled.push((source, settled));
        let no = outcome.err().filter(|_| awaited)?;
        let fetch = self.due_fetch()?;
        self.finish_fetch(fetch.ticket, Err(no))
    }

    /// What the entries that play next play from, nearest first, as far as the
    /// library has been read, and whether that is all of them. A song only
    /// Spotify knows has nothing.
    fn coming_sources(&self) -> (Vec<SourceRef>, bool) {
        let mut sources = Vec::new();
        for entry in self.queue.coming(AHEAD) {
            let Some(source) = self.ahead.source(entry.key) else {
                return (sources, false);
            };
            sources.extend(source.clone());
        }
        (sources, true)
    }
}
