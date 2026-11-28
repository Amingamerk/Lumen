//! The matching queue: one imported song at a time, in the list's order. Its
//! ISRC is looked up at Spotify, then YouTube Music is searched, each through
//! that service's own gate, with a pause after every search. What is found (or
//! not) is kept, so no song is asked about twice.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;

use super::{WEIGHTS, best, measure};
use crate::catalog::{SourceKind, SourceRef};
use crate::library::{Library, LibraryError, Match, MatchScores, Waiting};
use crate::secrets::SecretStore;
use crate::sources::spotify::{LookupError, Spotify};
use crate::sources::youtube::{
    GateClock, GateError, GateView, ServiceError, SongHit, Transport, YouTube,
};

/// Waited after every search, on top of the gate's spacing, plus up to half as
/// much again at random. The user's own requests pass the same gate in between.
const PAUSE: Duration = Duration::from_secs(2);
/// The longest single wait for a cool-down to end, so a changed clock is
/// noticed soon.
const NAP: Duration = Duration::from_secs(60);

// Fixed texts: they reach the UI.
const SIGN_IN: &str = "Log in to YouTube Music to match your songs";
const YOUTUBE_PAUSED: &str = "requests to YouTube Music are paused";
const SPOTIFY_PAUSED: &str = "requests to Spotify are paused";
const SPOTIFY_EXPIRED: &str = "your Spotify sign-in expired";
const LIBRARY_FAILED: &str = "Lumen could not use its library";

/// Where matching stands. The wire shape is mirrored in `src/lib/ipc.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MatchState {
    /// Nothing is imported.
    Idle,
    Matching,
    /// A service asked Lumen to slow down; matching goes on afterwards.
    CoolingDown {
        until_ms: u64,
    },
    /// It goes on when the user has seen to what the message says.
    Waiting {
        message: String,
    },
    /// Every imported song has had its turn.
    Done,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MatchStatus {
    /// Rises with every change, so an older one can be dropped.
    pub revision: u64,
    #[serde(flatten)]
    pub state: MatchState,
    pub matched: usize,
    /// How many songs are imported.
    pub total: usize,
}

type Announce = Box<dyn Fn(MatchStatus) + Send + Sync>;

/// What stopped matching.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Block {
    /// YouTube Music cannot be asked. It goes on once it can.
    YouTube,
    /// Only the user goes on.
    User,
}

/// Why a song could not be finished now.
enum Halt {
    CoolDown {
        until_ms: u64,
    },
    /// A login came in between: the song is taken up again.
    Again,
    Stop(Block, String),
}

impl From<LibraryError> for Halt {
    fn from(error: LibraryError) -> Self {
        eprintln!("lumen: matching could not use the library: {error}");
        Self::Stop(Block::User, LIBRARY_FAILED.to_owned())
    }
}

struct Inner {
    revision: u64,
    state: MatchState,
    blocked: Option<Block>,
}

pub struct Matcher<S, T, C> {
    library: Arc<Library>,
    spotify: Arc<Spotify<S, T, C>>,
    youtube: Arc<YouTube<S, T, C>>,
    clock: C,
    /// Held for a whole run, so one song is matched at a time.
    turn: tokio::sync::Mutex<()>,
    inner: Mutex<Inner>,
    announce: Announce,
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> Matcher<S, T, C> {
    /// Sends nothing.
    pub fn new(
        library: Arc<Library>,
        spotify: Arc<Spotify<S, T, C>>,
        youtube: Arc<YouTube<S, T, C>>,
        clock: C,
        announce: impl Fn(MatchStatus) + Send + Sync + 'static,
    ) -> Self {
        Self {
            library,
            spotify,
            youtube,
            clock,
            turn: Default::default(),
            inner: Mutex::new(Inner {
                revision: 0,
                state: MatchState::Idle,
                blocked: None,
            }),
            announce: Box::new(announce),
        }
    }

    pub fn status(&self) -> MatchStatus {
        self.snapshot(&self.lock())
    }

    /// Matches the songs that wait. Returns when none do, or when going on needs
    /// the user: a call after that sends nothing until [`Self::resume`].
    pub async fn run(&self) {
        let _turn = self.turn.lock().await;
        {
            let mut inner = self.lock();
            if inner.blocked.is_some() {
                // The wait goes on, but more songs may have arrived.
                let state = inner.state.clone();
                return self.change(&mut inner, state);
            }
        }
        // The song whose ISRC search found no single hit, so a wait does not
        // send that search again.
        let mut isrc_missed = None;
        loop {
            let outcome = match self.library.next_to_match() {
                Ok(Some(song)) => {
                    self.show(MatchState::Matching);
                    self.match_song(&song, &mut isrc_missed).await
                }
                Ok(None) => {
                    let (_, total) = self.progress();
                    return self.show(if total == 0 {
                        MatchState::Idle
                    } else {
                        MatchState::Done
                    });
                }
                Err(error) => Err(error.into()),
            };
            match outcome {
                // The counts moved, whatever the state says.
                Ok(()) => {
                    self.change(&mut self.lock(), MatchState::Matching);
                    self.pause().await;
                }
                Err(Halt::CoolDown { until_ms }) => {
                    self.show(MatchState::CoolingDown { until_ms });
                    self.wait_until(until_ms).await;
                }
                Err(Halt::Again) => self.pause().await,
                Err(Halt::Stop(block, message)) => {
                    let mut inner = self.lock();
                    inner.blocked = Some(block);
                    return self.change(&mut inner, MatchState::Waiting { message });
                }
            }
        }
    }

    /// The user asks to go on, or has seen to what stopped matching.
    pub fn resume(&self) {
        self.lock().blocked = None;
    }

    /// Goes on if matching waited for YouTube Music and it can be asked now.
    /// True if there is a run to make.
    pub fn youtube_changed(&self) -> bool {
        // Asked outside the lock: it reads the stored session.
        if self.lock().blocked != Some(Block::YouTube) || self.youtube.ready().is_err() {
            return false;
        }
        self.resume();
        true
    }

    /// Finds what plays `song` and keeps it, or that nothing does.
    async fn match_song(
        &self,
        song: &Waiting,
        isrc_missed: &mut Option<String>,
    ) -> Result<(), Halt> {
        // Nothing is asked of either service while YouTube Music cannot be.
        self.youtube
            .ready()
            .map_err(|error| self.youtube_halt(error))?;
        let id = song.spotify_id.as_str();
        let meta = match self.spotify.look_up(id).await {
            Ok(Some(meta)) => Some(meta),
            // No sign-in to ask with: the title and the artists have to do.
            Ok(None) => None,
            Err(error) => return Err(spotify_halt(error)),
        };
        let explicit = meta.as_ref().map(|meta| meta.explicit);
        let track = &song.track;
        let isrc = meta.and_then(|meta| meta.isrc).or(track.isrc.clone());
        if let Some(isrc) = isrc
            && isrc_missed.as_deref() != Some(id)
        {
            // One verified hit wins, whatever its title says.
            if let [hit] = self.search(&isrc).await?.as_slice()
                && hit.verified
            {
                let scores = measure(&WEIGHTS, track, explicit, hit);
                return self.keep(id, hit, scores);
            }
            *isrc_missed = Some(id.to_owned());
            self.pause().await;
        }
        let query = format!("{} {}", track.title, track.artists.join(" "));
        let hits = self.search(&query).await?;
        match best(&WEIGHTS, track, explicit, &hits) {
            Some((hit, scores)) => self.keep(id, hit, scores),
            None => Ok(self.library.give_up_matching(id)?),
        }
    }

    async fn search(&self, query: &str) -> Result<Vec<SongHit>, Halt> {
        let found = self.youtube.song_hits(query).await;
        found.map_err(|error| self.youtube_halt(error))
    }

    fn keep(&self, spotify_id: &str, hit: &SongHit, scores: MatchScores) -> Result<(), Halt> {
        let Some(to) = hit.track.sources.first() else {
            return Ok(self.library.give_up_matching(spotify_id)?);
        };
        self.library.keep_match(&Match {
            from: SourceRef {
                kind: SourceKind::Spotify,
                id: spotify_id.to_owned(),
            },
            to: to.clone(),
            scores,
        })?;
        Ok(())
    }

    /// What an error from YouTube Music means for the queue.
    fn youtube_halt(&self, error: ServiceError) -> Halt {
        let stop = |block, message: &str| Halt::Stop(block, message.to_owned());
        match self.youtube.status().gate {
            GateView::Paused { .. } => stop(Block::YouTube, YOUTUBE_PAUSED),
            GateView::CoolingDown { until_ms } => Halt::CoolDown { until_ms },
            GateView::Ready => match error {
                ServiceError::Disconnected | ServiceError::Expired | ServiceError::Rejected => {
                    stop(Block::YouTube, SIGN_IN)
                }
                // The cool-down ended while its error was on the way.
                ServiceError::Gate(GateError::CoolingDown | GateError::Superseded) => Halt::Again,
                other => Halt::Stop(Block::User, other.to_string()),
            },
        }
    }

    /// Sleeps until `until_ms`, in naps of [`NAP`] at most.
    async fn wait_until(&self, until_ms: u64) {
        loop {
            let left = until_ms.saturating_sub(self.clock.wall_ms());
            if left == 0 {
                return;
            }
            self.clock.sleep(Duration::from_millis(left).min(NAP)).await;
        }
    }

    async fn pause(&self) {
        let most = u64::try_from(PAUSE.as_millis() / 2).unwrap_or(0);
        let jitter = self.clock.jitter() % (most + 1);
        self.clock
            .sleep(PAUSE + Duration::from_millis(jitter))
            .await;
    }

    /// Matched and imported songs; none while the library cannot say.
    fn progress(&self) -> (usize, usize) {
        self.library.match_progress().unwrap_or((0, 0))
    }

    /// Announces `state` if it is news.
    fn show(&self, state: MatchState) {
        let mut inner = self.lock();
        if inner.state != state {
            self.change(&mut inner, state);
        }
    }

    /// Announced under the lock, so events leave in the order of their revisions.
    fn change(&self, inner: &mut Inner, state: MatchState) {
        inner.state = state;
        inner.revision += 1;
        (self.announce)(self.snapshot(inner));
    }

    fn snapshot(&self, inner: &Inner) -> MatchStatus {
        let (matched, total) = self.progress();
        MatchStatus {
            revision: inner.revision,
            state: inner.state.clone(),
            matched,
            total,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn spotify_halt(error: LookupError) -> Halt {
    let stop = |message: &str| Halt::Stop(Block::User, message.to_owned());
    match error {
        LookupError::CoolingDown { until_ms } => Halt::CoolDown { until_ms },
        LookupError::Paused => stop(SPOTIFY_PAUSED),
        LookupError::Expired => stop(SPOTIFY_EXPIRED),
        LookupError::Superseded => Halt::Again,
        LookupError::Failed(message) => Halt::Stop(Block::User, message),
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
