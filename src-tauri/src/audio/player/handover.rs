//! The next song handed to the engine before its turn, so that a natural change
//! has no gap. Only the entry that plays next, only in the last seconds of a
//! queued song, and only a stream the resolve ahead has found. Any change to
//! what comes next takes it back (docs/PROJECT.md section 3c). As with
//! recovery, the player only decides: whoever watches it resolves.

use std::time::Duration;

use super::*;

/// How close to its end a song is before the next one is handed over.
const LAST_SECONDS: Duration = Duration::from_secs(15);
/// The least wait for the last seconds, however close they look.
const LEAST_WAIT: Duration = Duration::from_millis(250);

/// What a stream is asked for or held for. All of it must stay true for the
/// stream to be of use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    /// The key of the song it is to follow.
    behind: u32,
    /// The key of the entry it is of.
    entry: u32,
    /// The Queue as it was.
    revision: u64,
}

/// The stream the engine holds to go on to.
#[derive(Debug)]
struct Held {
    place: Place,
    source: SourceRef,
    media: Media,
}

#[derive(Debug, Default)]
pub(super) struct Handover {
    /// The stream asked for.
    asked: Option<(u32, Place)>,
    held: Option<Held>,
    /// One that could not be handed over: it is loaded at its turn.
    refused: Option<Place>,
}

impl Handover {
    /// Forgets what was asked for and held, as when the engine was given
    /// other media or none, which drops what it held too.
    pub(super) fn let_go(&mut self) {
        self.asked = None;
        self.held = None;
    }
}

impl<E: Engine> Player<E> {
    /// The next entry's stream to ask for, once the current song is in its
    /// last seconds. The resolve ahead found it, so asking runs nothing.
    pub fn due_next(&mut self) -> Option<Fetch> {
        let (place, source, wait) = self.next_to_hand()?;
        if !wait.is_zero() {
            return None;
        }
        self.tickets = self.tickets.wrapping_add(1);
        let ticket = self.tickets;
        self.handover.asked = Some((ticket, place));
        Some(Fetch { ticket, source })
    }

    /// Whether the answer to the request `ticket` is still wanted.
    pub fn awaits_next(&self, ticket: u32) -> bool {
        self.handover
            .asked
            .is_some_and(|(asked, _)| asked == ticket)
    }

    /// Hands the stream asked for to the engine, unless what it was asked for
    /// has changed. Without a stream, the song is loaded at its turn.
    pub fn finish_next(&mut self, ticket: u32, media: Option<Media>) {
        if !self.awaits_next(ticket) {
            return;
        }
        let Some((_, place)) = self.handover.asked.take() else {
            return;
        };
        if !self.still_next(place) {
            return;
        }
        let source = self.ahead.source(place.entry).cloned().flatten();
        match (source, media) {
            (Some(source), Some(media)) if self.engine.set_next(Some(&media)) => {
                self.handover.held = Some(Held {
                    place,
                    source,
                    media,
                });
            }
            _ => self.handover.refused = Some(place),
        }
    }

    /// How long until [`Self::due_next`] has something to ask for, if playing
    /// on will bring that about.
    pub(super) fn next_wait(&self) -> Option<Duration> {
        let (_, _, wait) = self.next_to_hand()?;
        (!wait.is_zero()).then(|| wait.max(LEAST_WAIT))
    }

    /// Takes back what no longer is the next song. Called after every change.
    pub(super) fn review_handover(&mut self) {
        if let Some((_, place)) = self.handover.asked
            && !self.still_next(place)
        {
            self.handover.asked = None;
        }
        let stale = self
            .handover
            .held
            .as_ref()
            .is_some_and(|held| !self.still_next(held.place) || self.too_old(&held.media));
        if stale {
            self.drop_next();
        }
    }

    /// Takes back what the engine holds, and what was asked for.
    pub(super) fn drop_next(&mut self) {
        if self.handover.held.is_some() {
            self.engine.set_next(None);
        }
        self.handover.let_go();
    }

    /// After a song ended by itself and the Queue moved on: whether the engine
    /// is already playing the new current entry. Otherwise it has to be started.
    pub(super) fn follow_next(&mut self) -> bool {
        let Some(held) = self.handover.held.take() else {
            return false;
        };
        let current = self.queue.current();
        let Some(entry) = current.filter(|e| e.key == held.place.entry).copied() else {
            return false;
        };
        let Some(track) = self.tracks.track(entry.track) else {
            return false;
        };
        // The web player was not allowed a start when the match was handed
        // over. If it is by now, the song is its to play.
        if self.tracks.web_media(&track).is_some() && self.tracks.web_ready() {
            return false;
        }
        if !self.engine.follow_next() {
            return false;
        }
        self.handover.let_go();
        self.direct = Some(Direct {
            key: entry.key,
            queued: true,
            media: Some(held.media),
            source: Some(held.source),
            row: TrackRow::from(&track),
            recovery: Recovery::default(),
        });
        self.phase = Phase::Loading;
        self.set_playing(true);
        self.watch_from_now();
        true
    }

    /// The place to hand a stream over for, its song, and how long until the
    /// current song's last seconds. Only while a queued song plays and nothing
    /// is asked for or held yet.
    fn next_to_hand(&self) -> Option<(Place, SourceRef, Duration)> {
        if !self.playing || self.handover.asked.is_some() || self.handover.held.is_some() {
            return None;
        }
        let behind = self.direct.as_ref().filter(|d| d.queued)?.key;
        let entry = self.queue.coming(1).first()?.key;
        let place = Place {
            behind,
            entry,
            revision: self.queue.revision(),
        };
        if self.phase != Phase::Open || self.handover.refused == Some(place) {
            return None;
        }
        // A song the web player will play at its turn is not handed over.
        if self.ahead.on_web(entry) && self.tracks.web_ready() {
            return None;
        }
        let source = self.ahead.source(entry)?.clone()?;
        if self.shut.contains(&source.kind) || !self.ahead.ready(&source, self.clock.wall_ms()) {
            return None;
        }
        Some((place, source, self.until_last_seconds()?))
    }

    /// Whether `place` is still what plays next, in the last seconds of the
    /// current song.
    fn still_next(&self, place: Place) -> bool {
        self.phase == Phase::Open
            && self.direct.as_ref().map(|d| d.key) == Some(place.behind)
            && self.queue.revision() == place.revision
            && self.queue.coming(1).first().map(|e| e.key) == Some(place.entry)
            && self.until_last_seconds() == Some(Duration::ZERO)
    }

    /// How long until the current song's last seconds; zero within them.
    /// `None` while its length is unknown.
    fn until_last_seconds(&self) -> Option<Duration> {
        let duration = self.engine.duration();
        (!duration.is_zero()).then(|| {
            let left = duration.saturating_sub(self.engine.position());
            left.saturating_sub(LAST_SECONDS)
        })
    }

    /// Whether a stream's URL no longer works.
    fn too_old(&self, media: &Media) -> bool {
        let Media::Stream {
            expires_at: Some(at),
            ..
        } = media
        else {
            return false;
        };
        self.clock.wall_ms() >= at.saturating_mul(1_000)
    }
}
