//! Transport rules. The Queue says what comes next, the engine keeps time.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use uuid::Uuid;

use super::{
    Engine, EngineError, EngineEvent, Media, NowPlaying, PlaybackStatus, PlayerEvent,
    PlayerPosition, PlayerState, QueueItem, QueueSlice, Skipped,
};
use crate::catalog::{Catalog, MAX_SLICE, SourceKind, SourceRef, TrackRow};
use crate::library::{EndReason, NoLog, PlayLog};
use crate::queue::{Entry, Queue, QueueError, Repeat};
use crate::recs::{Near, RECENT_HISTORY, Recommender};
use crate::sources::youtube::SystemClock;

mod ahead;
mod commands;
mod entries;
#[cfg(test)]
pub(crate) use entries::SNAPSHOTS;
mod handover;
mod history;
mod modes;
mod on_demand;
mod radio;
mod recovery;
mod refill;
mod session;
mod switch;
mod web;

#[cfg(test)]
mod tests;

use ahead::Ahead;
pub use ahead::Lookup;
use entries::NoTracks;
pub use entries::{Placement, TrackLookup};
use handover::Handover;
pub use on_demand::MatchRequest;
use on_demand::Wanted;
pub use radio::{RadioContext, RadioTicket};
use recovery::PlayerClock;
use recovery::Recovery;
pub use recovery::{Fetch, NoStream};
use refill::Refills;
pub use refill::{Refill, RefillTicket};
use session::Session;

pub const DEFAULT_VOLUME: u8 = 80;
/// Previous restarts the current track once it is further in than this.
pub const RESTART_THRESHOLD: Duration = Duration::from_secs(3);
/// How many Recommender picks wait in the Queue once autoplay has started.
pub const AUTOPLAY_AHEAD: usize = 5;

/// Lumen lives in the tray for weeks, so what grows with every song autoplay
/// picks is capped. The history keeps this many played picks, and what is
/// remembered per entry goes with the entries.
const RETAINED_PICKS: usize = 500;
/// The songs services have offered that are remembered, the latest ones.
const RETAINED_OFFERS: usize = 5_000;

#[cfg(test)]
use super::SimulatedEngine;
#[cfg(test)]
use super::simulated::Clock;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlayerError {
    #[error("no playlist or album has the id “{id}”")]
    UnknownCollection { id: String },
    #[error("no track has the id {id}")]
    UnknownTrack { id: Uuid },
    #[error(transparent)]
    Queue(#[from] QueueError),
    #[error("sample track, cannot be played")]
    SampleTrack,
    #[error("“{title}” cannot be played from {service}")]
    NoSource {
        title: String,
        service: &'static str,
    },
    #[error("Spotify playback is paused")]
    SpotifyPaused,
    #[error("that song is not on Spotify")]
    NotOnSpotify,
    #[error("Spotify playback is off in Settings")]
    WebPlaybackOff,
    #[error("Spotify's player cannot start a song now")]
    WebUnavailable,
}

/// How far the current media has come.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Loading,
    Open,
    Ended,
    /// A live stream was let go of: a fresh URL is awaited, or a resume.
    Broken,
    /// With the words the user is told.
    Failed(String),
}

/// Real audio: the song of the current Queue entry, or one that stands outside it.
struct Direct {
    key: u32,
    /// Whether it belongs to the current Queue entry. Then its end moves on.
    queued: bool,
    /// `None` while its stream is being resolved, or if that failed.
    media: Option<Media>,
    /// What a resolved stream is of.
    source: Option<SourceRef>,
    /// Whether Spotify's own player plays the song: the entry is on it now,
    /// or nothing else streams it.
    web: bool,
    row: TrackRow,
    recovery: Recovery,
}

pub struct Player<E: Engine> {
    engine: E,
    catalog: Arc<Catalog>,
    recommender: Box<dyn Recommender>,
    queue: Queue,
    /// Where the Queue's library Tracks are found by id.
    tracks: Arc<dyn TrackLookup>,
    /// Set while real audio is loaded: of the current Queue entry, or by itself
    /// with the Queue empty.
    direct: Option<Direct>,
    /// The latest queued song that was passed over.
    skipped: Option<Box<Skipped>>,
    /// Songs passed over one after the other.
    skips: usize,
    phase: Phase,
    /// Numbers the play commands: one that has to wait for something first
    /// plays only if none was made after it.
    presses: u64,
    /// Numbers the presses of play and pause, which overtake a radio whose
    /// seed is still resolving and nothing else.
    toggles: u64,
    /// Numbers the radios asked for: a newer one, or a new list, ends the one
    /// that waits.
    radio: u64,
    /// The source each entry plays from, where the user picked one, by entry
    /// key.
    picked: HashMap<u32, SourceKind>,
    /// When the Queue asks for more songs.
    refills: Refills,
    /// What autoplay's picks stay close to.
    session: Session,
    /// The Queue revision and current entry the Recommender last had a pick
    /// for. Only a pick is kept: songs to pick can arrive at any time.
    pick_waits: std::cell::Cell<Option<(u64, u32)>>,
    /// Whether it should be playing, also while still loading.
    playing: bool,
    /// A restored position, held until the user asks the queue to play.
    restored_position: Option<Duration>,
    volume: u8,
    revision: u64,
    /// The whole second of the track the UI last heard about.
    reported_second: u64,
    /// The duration the UI last heard about.
    reported_duration_ms: u32,
    clock: Box<dyn PlayerClock>,
    /// Told of every change.
    wake: Option<Box<dyn Fn() + Send>>,
    /// The last fetch number given out.
    tickets: u32,
    /// The entries resolved before their turn.
    ahead: Ahead,
    /// The next song, handed to the engine before its turn.
    handover: Handover,
    /// The match asked for the current song.
    wanted: Option<Wanted>,
    /// The songs asked about to no avail since the skips began to be counted.
    unfound: Vec<Uuid>,
    /// The keys of the entries the web player failed to play: a repeat leaves
    /// them to their matches.
    web_failed: HashSet<u32>,
    /// Songs in a row the web player failed and nothing else could play. At
    /// `MAX_WEB_FAILURES` playback stops, so that a web player that fails
    /// every song does not go through the whole Queue, or round it for ever.
    web_failures: usize,
    /// Whose stream has just used up both recovery attempts, when the failure
    /// counts against the service. Said once.
    gave_up: Option<SourceKind>,
    /// The song whose stream was just let go of.
    dropped: Option<SourceRef>,
    /// The services nothing may be asked of before a song's turn.
    shut: Vec<SourceKind>,
    /// Where plays are written.
    log: Box<dyn PlayLog>,
    /// Queue tracks whose audio has started recently during this session.
    played_tracks: Vec<Uuid>,
    /// The play in progress, from the moment its audio starts.
    listen: Option<history::Listen>,
    /// Why the next change of song ends the play, if not by being replaced.
    end_reason: Option<EndReason>,
    /// The app is closing: no more plays start.
    log_closed: bool,
}

/// Commands that may have nothing to change return `None` when they do not.
impl<E: Engine> Player<E> {
    /// Marks a change and describes the result.
    fn commit(&mut self) -> PlayerState {
        if let Some(entry) = self.queue.current() {
            self.refills.keep(entry.key);
        }
        self.review_handover();
        self.review_web();
        self.track_listening();
        self.revision += 1;
        self.reported_second = self.position().as_secs();
        self.reported_duration_ms = millis(self.duration());
        if let Some(wake) = &self.wake {
            wake();
        }
        self.state()
    }

    /// Whether real audio is that of the current Queue entry.
    fn is_queued(&self) -> bool {
        self.direct.as_ref().is_some_and(|direct| direct.queued)
    }

    fn has_current(&self) -> bool {
        self.direct.is_some() || self.queue.current().is_some()
    }

    fn set_playing(&mut self, playing: bool) {
        // A resumed stream gets its full time to move on.
        if playing && !self.playing {
            self.watch_from_now();
        }
        self.playing = playing;
        self.engine.set_playing(playing);
    }

    /// Lets go of the media, and of what was to follow it.
    fn stop_engine(&mut self) {
        // First, as the web player acts on it at the stop.
        self.review_web();
        self.handover.let_go();
        self.engine.stop();
    }

    /// Where playback is, also while there is no stream to ask.
    fn position(&self) -> Duration {
        if let Some(position) = self.restored_position {
            return position;
        }
        match &self.direct {
            Some(direct) if direct.media.is_none() => direct.recovery.resume_at,
            _ => self.engine.position(),
        }
    }

    /// The length, as last known while the engine does not say.
    fn duration(&self) -> Duration {
        let known = self.engine.duration();
        if !known.is_zero() {
            return known;
        }
        if let Some(direct) = &self.direct {
            return direct.recovery.duration;
        }
        self.restored_position
            .and_then(|_| self.queue.current())
            .and_then(|entry| self.find(entry.track))
            .map_or(Duration::ZERO, |track| {
                Duration::from_millis(track.duration_ms.into())
            })
    }

    /// The real audio, or the current Queue entry's sample.
    fn current_media(&self) -> Media {
        if let Some(media) = self.direct.as_ref().and_then(|d| d.media.clone()) {
            return media;
        }
        let duration = self
            .queue
            .current()
            .and_then(|entry| self.catalog.track(entry.track))
            .map_or(Duration::ZERO, |track| {
                Duration::from_millis(track.duration_ms.into())
            });
        Media::Sample { duration }
    }

    /// Gives the engine the current media at `start`.
    fn load(&mut self, start: Duration, playing: bool) {
        self.restored_position = None;
        let media = self.current_media();
        if let Some(direct) = &mut self.direct {
            // Where it goes on from if it never opens.
            direct.recovery.resume_at = start;
        }
        // Other media takes the place of what was to come, too. A Spotify song
        // takes the window that may wait for one: it is kept across the load,
        // and told what follows once the song is in.
        let web = matches!(media, Media::Spotify { .. });
        if web {
            self.engine.keep_web(true);
        } else {
            self.review_web();
        }
        self.handover.let_go();
        let loaded = self.engine.load(&media, start);
        if web {
            self.review_web();
        }
        match loaded {
            Ok(()) => {
                self.watch_from_now();
                // A sample has nothing to open.
                self.phase = match media {
                    Media::Sample { .. } => Phase::Open,
                    Media::File(_) | Media::Stream { .. } | Media::Spotify { .. } => Phase::Loading,
                };
                self.set_playing(playing);
            }
            Err(_) if matches!(media, Media::Spotify { .. }) => {
                self.set_playing(playing);
                self.fall_back(start);
            }
            Err(_) if self.recoverable() => {
                self.set_playing(playing);
                self.drop_failed(start);
            }
            Err(error) => {
                self.set_playing(false);
                self.phase = self.failure(error);
            }
        }
    }

    /// What the user is told: the title, never where the audio came from.
    fn failure(&self, error: EngineError) -> Phase {
        let title = match &self.direct {
            Some(direct) => Some(direct.row.title.as_str()),
            None => self
                .queue
                .current()
                .and_then(|entry| self.catalog.track(entry.track))
                .map(|track| track.title.as_str()),
        };
        let verb = match error {
            EngineError::NotFound => "find",
            EngineError::Unplayable => "play",
        };
        Phase::Failed(format!(
            "Lumen could not {verb} “{}”.",
            title.unwrap_or("this track")
        ))
    }

    fn play_current(&mut self) {
        self.load(Duration::ZERO, true);
    }

    /// Makes the following entry current. With repeat off, a pick is added
    /// first if there is none, and while a pick is current, more are kept
    /// waiting behind it.
    fn advance(&mut self) -> bool {
        let picks = self.queue.repeat() == Repeat::Off;
        if picks && self.queue.upcoming().is_empty() && !self.append_pick() {
            return false;
        }
        if !self.queue.advance() {
            return false;
        }
        self.keep_picks_waiting();
        // A radio runs for as long as the Queue holds its seed.
        if self
            .queue
            .forget_played_picks(RETAINED_PICKS, self.refills.seed)
        {
            let queued = self.queued_keys();
            self.refills.retain(&queued);
        }
        true
    }

    /// With repeat off, and a pick current, keeps more waiting behind it.
    fn keep_picks_waiting(&mut self) {
        let picks = self.queue.repeat() == Repeat::Off;
        if picks && self.queue.current().is_some_and(|entry| entry.autoplay) {
            while self.waiting_picks() < AUTOPLAY_AHEAD && self.append_pick() {}
        }
    }

    fn waiting_picks(&self) -> usize {
        self.queue.upcoming().iter().filter(|e| e.autoplay).count()
    }

    fn append_pick(&mut self) -> bool {
        let pick = self.recommendation();
        if let Some(track) = pick {
            self.queue.append_autoplay(track);
        }
        pick.is_some()
    }

    /// The Queue's recent autoplay entries and the songs that played, newest
    /// last and limited like plays.
    fn recent_autoplay_history(&self) -> Vec<Uuid> {
        // A pick passed over without a sound goes before the plays, so that
        // the limit never lets go of a play for it.
        let mut recent: Vec<Uuid> = Vec::new();
        let mut seen: HashSet<Uuid> = self.played_tracks.iter().copied().collect();
        for entry in self.queue.history().iter().filter(|entry| entry.autoplay) {
            if seen.insert(entry.track) {
                recent.push(entry.track);
            }
        }
        recent.extend(&self.played_tracks);
        if recent.len() > RECENT_HISTORY {
            recent.drain(..recent.len() - RECENT_HISTORY);
        }
        recent
    }

    /// Whether the Recommender has a song for the end of the Queue. Asked with
    /// every state that is described, so a yes is good until the Queue changes.
    fn has_recommendation(&self) -> bool {
        let Some(current) = self.queue.current() else {
            return false;
        };
        let now = (self.queue.revision(), current.key);
        if self.pick_waits.get() == Some(now) {
            return true;
        }
        let found = self.recommendation().is_some();
        self.pick_waits.set(found.then_some(now));
        found
    }

    /// What the Recommender would put at the end of the Queue.
    fn recommendation(&self) -> Option<Uuid> {
        let current = self.queue.current()?;
        let history = self.queue.history();
        let recent = self.recent_autoplay_history();
        let tail: Vec<Uuid> = history.iter().map(|entry| entry.track).collect();
        let upcoming: Vec<Uuid> = self.queue.upcoming().iter().map(|e| e.track).collect();
        let close = self.close_songs();
        let near = Near {
            songs: &close,
            offered: Some(self.session.offered()),
        };
        self.recommender
            .recommend_with_tail(&recent, &tail, current.track, &upcoming, near)
    }

    /// An entry's key, row and autoplay mark.
    fn row(&self, entry: &Entry) -> Option<(u32, TrackRow, bool)> {
        let track = self.find(entry.track)?;
        let row = TrackRow {
            unplayable: self.tracks.unplayable(&track),
            ..TrackRow::from(&track)
        };
        Some((entry.key, row, entry.autoplay))
    }
}

/// Track times fit: the longest is far below `u32::MAX` milliseconds.
fn millis(time: Duration) -> u32 {
    u32::try_from(time.as_millis()).unwrap_or(u32::MAX)
}

/// How the Queue tests move the simulated clock along.
#[cfg(test)]
impl<C: Clock> Player<SimulatedEngine<C>> {
    pub fn next_wake(&self) -> Option<Duration> {
        self.engine.next_wake()
    }

    /// Looks at the simulated engine and handles what it reports.
    pub fn tick(&mut self) -> Option<PlayerEvent> {
        let event = self.engine.poll()?;
        self.on_engine_event(event)
    }
}
