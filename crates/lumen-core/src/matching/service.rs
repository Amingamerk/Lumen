//! The matching queue: one imported song at a time, the liked songs first. Its
//! ISRC is looked up at Spotify, then YouTube Music is searched, each through
//! that service's own gate, with a pause after every search. What is found (or
//! not) is kept, so no song is asked about twice. One that keeps failing is
//! passed over. When none of those wait, each song YouTube Music had nothing
//! for gets one search on SoundCloud, if an account is connected. The songs
//! about to play go before all others, in both. Just after a start the queue
//! asks nothing until the launch wait is over, or the user starts something.
//! A search made at a song's turn to play that found nothing is remembered for
//! a while, apart from the queue, so going back to the song does not repeat it.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use uuid::Uuid;

use super::{WEIGHTS, best, measure};
use crate::catalog::{SourceKind, SourceRef, Track};
use crate::library::{
    Library, LibraryError, Match, MatchQueue, MatchScores, Waiting, WaitingCursor,
};
use crate::secrets::SecretStore;
use crate::sources::launch::LaunchWait;
use crate::sources::soundcloud::{SoundCloud, StreamFault};
use crate::sources::spotify::{LookupError, Spotify};
use crate::sources::youtube::{
    GateClock, GateError, GateView, Parsed, ServiceError, SongHit, Transport,
    UNATTENDED_COOL_DOWNS, YouTube,
};

/// Waited after every search, on top of the gate's spacing, plus up to half as
/// much again at random. The user's own requests pass the same gate in between.
const PAUSE: Duration = Duration::from_secs(2);
/// The longest single wait for a cool-down to end, so a changed clock, or a
/// sign-in that was forgotten, is noticed soon.
const NAP: Duration = Duration::from_secs(5);
/// A song whose requests have failed this often is passed over.
const MAX_SONG_TRIES: usize = 3;
/// The imported songs are counted again after this many songs. In between, the
/// count moves with each song that got a match.
const COUNT_EVERY: usize = 50;
/// How long a search at a song's turn that found nothing is not made again.
const MISS_KEPT: Duration = Duration::from_secs(60 * 60);
/// How many such misses are remembered; the oldest goes first.
const MAX_MISSES: usize = 500;

// Fixed texts: they reach the UI.
const SIGN_IN: &str = "Log in to YouTube Music to match your songs";
const YOUTUBE_PAUSED: &str = "requests to YouTube Music are paused";
const SPOTIFY_PAUSED: &str = "requests to Spotify are paused";
const SPOTIFY_EXPIRED: &str = "your Spotify sign-in expired";
const LIBRARY_FAILED: &str = "Lumen could not use its library";
/// Why matching stops at its [`UNATTENDED_COOL_DOWNS`]th cool-down.
const SLOWED_DOWN: &str = "the music services asked Lumen to slow down 3 times";
const SOUNDCLOUD_OFFLINE: &str = "could not reach SoundCloud";
const SOUNDCLOUD_UNEXPECTED: &str = "SoundCloud gave an unexpected answer";
const SOUNDCLOUD_NO_CLIENT_ID: &str = "Lumen could not read SoundCloud's web player";
const SOUNDCLOUD_UNSAVED: &str = "Lumen could not save the SoundCloud sign-in";

/// Where matching stands. The wire shape is mirrored in `src/lib/ipc.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MatchState {
    /// Nothing is imported, or nothing has been asked yet since the start.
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
/// Told the Track the queue found a match for.
type TellMatch = Box<dyn Fn(Uuid) + Send + Sync>;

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
        cooling: Cooling,
        until_ms: u64,
    },
    /// A login came in between: the song is taken up again.
    Again,
    /// A request for this very song got no usable answer. It counts towards
    /// passing the song over.
    Failed(Block, String),
    Stop(Block, String),
    /// SoundCloud gave no answer. Its searches wait for the user; the rest of
    /// matching goes on.
    SoundCloud(&'static str),
}

/// Whose cool-down matching waits out.
#[derive(Debug, Clone, Copy)]
enum Cooling {
    Spotify,
    YouTube,
}

/// The counts a run announces between two songs.
struct Tally {
    matched: usize,
    total: usize,
    /// Songs settled since they were counted.
    songs: usize,
}

/// What a song's ISRC search found without settling it, by Spotify id. These
/// compete with the title search, also after a wait, a resume or another song
/// stepping in.
type Leftovers = HashMap<String, Vec<SongHit>>;

impl From<LibraryError> for Halt {
    fn from(error: LibraryError) -> Self {
        tracing::warn!("matching could not use the library: {error}");
        Self::Stop(Block::User, LIBRARY_FAILED.to_owned())
    }
}

struct Inner {
    revision: u64,
    state: MatchState,
    blocked: Option<Block>,
    /// Why the SoundCloud searches wait for the user.
    soundcloud_held: Option<&'static str>,
    /// How many cool-downs matching has run into since its count last began:
    /// at the start of the app, when the user has it go on, and after a run
    /// that got to its end with no cool-down of SoundCloud's left.
    cool_downs: u32,
    /// The Tracks about to play.
    first: Vec<Uuid>,
    /// The songs a search at their turn found nothing for, and when it was
    /// answered, oldest first.
    misses: VecDeque<(Uuid, Duration)>,
}

pub struct Matcher<S, T, C> {
    library: Arc<Library>,
    spotify: Arc<Spotify<S, T, C>>,
    youtube: Arc<YouTube<S, T, C>>,
    soundcloud: Arc<SoundCloud<S, T, C>>,
    clock: C,
    /// Held for a whole run, so one song is matched at a time.
    turn: tokio::sync::Mutex<Leftovers>,
    launch: LaunchWait,
    inner: Mutex<Inner>,
    announce: Announce,
    tell_match: TellMatch,
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> Matcher<S, T, C> {
    /// Sends nothing.
    pub fn new(
        library: Arc<Library>,
        spotify: Arc<Spotify<S, T, C>>,
        youtube: Arc<YouTube<S, T, C>>,
        soundcloud: Arc<SoundCloud<S, T, C>>,
        clock: C,
        announce: impl Fn(MatchStatus) + Send + Sync + 'static,
    ) -> Self {
        Self {
            library,
            spotify,
            youtube,
            soundcloud,
            clock,
            turn: Default::default(),
            launch: LaunchWait::none(),
            inner: Mutex::new(Inner {
                revision: 0,
                state: MatchState::Idle,
                blocked: None,
                soundcloud_held: None,
                cool_downs: 0,
                first: Vec::new(),
                misses: VecDeque::new(),
            }),
            announce: Box::new(announce),
            tell_match: Box::new(|_| {}),
        }
    }

    /// Calls `tell` with each Track the queue finds a match for.
    #[must_use]
    pub fn telling_matches(mut self, tell: impl Fn(Uuid) + Send + Sync + 'static) -> Self {
        self.tell_match = Box::new(tell);
        self
    }

    /// Holds back what the queue would ask by itself until the launch wait,
    /// which begins now, is over.
    #[must_use]
    pub fn waiting_after_launch(mut self) -> Self {
        self.launch = LaunchWait::starting();
        self
    }

    /// The user started something that leads to matching, or signed in: it goes
    /// on without waiting out the launch. Starts no run and ends no stop.
    pub fn end_launch_wait(&self) {
        self.launch.end();
    }

    /// The Tracks about to play, nearest first: those the queue has yet to
    /// settle are taken before all others, at the same pace. Sends nothing and
    /// starts no run.
    pub fn match_first(&self, tracks: &[Uuid]) {
        self.lock().first = tracks.to_vec();
    }

    pub fn status(&self) -> MatchStatus {
        self.snapshot(&self.lock())
    }

    /// Matches the songs that wait. Returns when none do, or when going on needs
    /// the user: a call after that sends nothing until [`Self::resume`].
    pub async fn run(&self) {
        let mut leftover = self.turn.lock().await;
        {
            let mut inner = self.lock();
            if inner.blocked.is_some() {
                // The wait goes on, but more songs may have arrived.
                let state = inner.state.clone();
                return self.change(&mut inner, state);
            }
        }
        let mut youtube = WaitingCursor::default();
        let mut soundcloud = WaitingCursor::default();
        let mut tally = None;
        loop {
            let mut settled = None;
            let outcome = match self.pick(&mut youtube, &mut soundcloud).await {
                // Something would be asked before the launch wait is over. A
                // missing sign-in asks nothing, so it is said at once.
                Ok(Some((queue, _)))
                    if !self.launch.is_over()
                        && (queue == MatchQueue::SoundCloud || self.youtube.ready().is_ok()) =>
                {
                    self.show(MatchState::Idle);
                    self.launch.passed().await;
                    // Things change in a minute: the song is picked anew.
                    youtube = WaitingCursor::default();
                    soundcloud = WaitingCursor::default();
                    continue;
                }
                Ok(Some((queue, song))) => {
                    self.show(MatchState::Matching);
                    let outcome = match queue {
                        MatchQueue::YouTube => {
                            let outcome = self.match_song(&song, &mut leftover).await;
                            self.count_try(&song.spotify_id, outcome)
                        }
                        MatchQueue::SoundCloud => self.search_soundcloud(&song).await,
                    };
                    if self.plays_elsewhere(&song.spotify_id) {
                        (self.tell_match)(song.track.id);
                    }
                    settled = Some(song.spotify_id);
                    outcome
                }
                Ok(None) => {
                    // Songs that went away may have left the sign-in unused.
                    self.spotify.release_unused();
                    return self.finish();
                }
                Err(error) => Err(error.into()),
            };
            let outcome = match outcome {
                Err(Halt::CoolDown { .. }) if self.too_many_cool_downs() => Err(slowed_down()),
                other => other,
            };
            match outcome {
                // The counts moved, whatever the state says.
                Ok(()) => {
                    self.progressed(settled, &mut tally).await;
                    self.pause().await;
                }
                Err(Halt::CoolDown { cooling, until_ms }) => {
                    self.show(MatchState::CoolingDown { until_ms });
                    self.wait_until(cooling, until_ms).await;
                }
                Err(Halt::Again) => self.pause().await,
                Err(Halt::SoundCloud(message)) => {
                    self.lock().soundcloud_held = Some(message);
                    self.pause().await;
                }
                Err(Halt::Failed(block, message) | Halt::Stop(block, message)) => {
                    let mut inner = self.lock();
                    inner.blocked = Some(block);
                    return self.change(&mut inner, MatchState::Waiting { message });
                }
            }
        }
    }

    /// Counts a cool-down that matching ran into. True when that makes too
    /// many.
    fn too_many_cool_downs(&self) -> bool {
        let mut inner = self.lock();
        inner.cool_downs += 1;
        inner.cool_downs >= UNATTENDED_COOL_DOWNS
    }

    /// Whether SoundCloud is cooling down now.
    fn soundcloud_cools(&self) -> bool {
        let login = self.soundcloud.ready_login();
        matches!(login, Err(StreamFault::RateLimited))
    }

    /// The song to work on: one about to play, else the next of the queues,
    /// YouTube Music's first.
    async fn pick(
        &self,
        youtube: &mut WaitingCursor,
        soundcloud: &mut WaitingCursor,
    ) -> Result<Option<(MatchQueue, Waiting)>, LibraryError> {
        if let Some(found) = self.next_coming().await? {
            return Ok(Some(found));
        }
        if let Some(song) = self.next(MatchQueue::YouTube, youtube).await? {
            return Ok(Some((MatchQueue::YouTube, song)));
        }
        let song = self.next_for_soundcloud_in(soundcloud).await?;
        Ok(song.map(|song| (MatchQueue::SoundCloud, song)))
    }

    /// The song about to play that a queue has yet to settle, if there is one.
    async fn next_coming(&self) -> Result<Option<(MatchQueue, Waiting)>, LibraryError> {
        let first = self.lock().first.clone();
        if first.is_empty() {
            return Ok(None);
        }
        let soundcloud = self.soundcloud_searches();
        let library = Arc::clone(&self.library);
        let read = tokio::task::spawn_blocking(move || {
            let queues = [MatchQueue::YouTube, MatchQueue::SoundCloud];
            for queue in queues.into_iter().take(1 + usize::from(soundcloud)) {
                for &track in &first {
                    if let Some(song) = library.waiting_in(queue, track)? {
                        return Ok(Some((queue, song)));
                    }
                }
            }
            Ok(None)
        });
        resumed(read.await)
    }

    /// Whether SoundCloud can be searched now.
    fn soundcloud_searches(&self) -> bool {
        self.lock().soundcloud_held.is_none() && self.soundcloud.ready_login().is_ok()
    }

    /// The next song of `queue`. Read off the async workers: a new batch reads
    /// the whole library.
    async fn next(
        &self,
        queue: MatchQueue,
        cursor: &mut WaitingCursor,
    ) -> Result<Option<Waiting>, LibraryError> {
        let library = Arc::clone(&self.library);
        let mut taken = std::mem::take(cursor);
        let read = tokio::task::spawn_blocking(move || {
            let next = library.next_waiting(queue, &mut taken);
            (taken, next)
        });
        let (taken, next) = resumed(read.await);
        *cursor = taken;
        next
    }

    /// Announces the counts after a song. Counting reads the whole library, so
    /// between two counts only the song itself is asked about.
    async fn progressed(&self, song: Option<String>, tally: &mut Option<Tally>) {
        match tally {
            Some(kept) if kept.songs + 1 < COUNT_EVERY => {
                kept.songs += 1;
                if song.is_some_and(|id| self.plays_elsewhere(&id)) {
                    kept.matched = (kept.matched + 1).min(kept.total);
                }
            }
            _ => {
                let library = Arc::clone(&self.library);
                let counted = tokio::task::spawn_blocking(move || library.match_progress());
                let (matched, total) = resumed(counted.await).unwrap_or((0, 0));
                *tally = Some(Tally {
                    matched,
                    total,
                    songs: 0,
                });
            }
        }
        let Some(Tally { matched, total, .. }) = *tally else {
            return;
        };
        let mut inner = self.lock();
        inner.state = MatchState::Matching;
        inner.revision += 1;
        (self.announce)(MatchStatus {
            revision: inner.revision,
            state: MatchState::Matching,
            matched,
            total,
        });
    }

    /// Whether the Spotify song has a match on another service.
    fn plays_elsewhere(&self, spotify_id: &str) -> bool {
        let song = SourceRef {
            kind: SourceKind::Spotify,
            id: spotify_id.to_owned(),
        };
        let found = self.library.match_for(&song);
        matches!(found, Ok(Some(found)) if found.to.kind != SourceKind::Spotify)
    }

    /// The one search a song gets at its turn to play while the queue has yet
    /// to reach it: its title and artists, through YouTube Music's gate. It is
    /// sent only if, when the gate lets it go, `wanted` still says so and the
    /// song still waits. A match is kept as the queue keeps one, unless the song
    /// got one meanwhile. Nothing else is written to the library, so a miss or
    /// a failure leaves the song its full turn. An answered search that found
    /// nothing usable is remembered for [`MISS_KEPT`], and none is sent for the
    /// song meanwhile. True if the song has a match now.
    pub async fn match_now(&self, track: Uuid, wanted: impl Fn() -> bool) -> bool {
        match self.search_once(track, wanted).await {
            Ok(matched) => matched,
            Err(error) => {
                tracing::warn!("matching could not use the library: {error}");
                false
            }
        }
    }

    /// Forgets that a search at the song's turn found nothing, because the user
    /// asks for it again.
    pub fn forget_miss(&self, track: Uuid) {
        self.lock().misses.retain(|&(missed, _)| missed != track);
    }

    /// Whether a search at the song's turn found nothing a short while ago.
    fn missed(&self, track: Uuid) -> bool {
        let now = self.clock.monotonic();
        let inner = self.lock();
        let mut misses = inner.misses.iter();
        misses.any(|&(missed, at)| missed == track && now.saturating_sub(at) < MISS_KEPT)
    }

    fn keep_miss(&self, track: Uuid) {
        let at = self.clock.monotonic();
        let mut inner = self.lock();
        inner.misses.retain(|&(missed, _)| missed != track);
        if inner.misses.len() >= MAX_MISSES {
            inner.misses.pop_front();
        }
        inner.misses.push_back((track, at));
    }

    async fn search_once(
        &self,
        track: Uuid,
        wanted: impl Fn() -> bool,
    ) -> Result<bool, LibraryError> {
        let Some(song) = self.library.song_to_match(track)? else {
            // The queue may have come to it meanwhile.
            let known = self.library.track(track)?;
            return Ok(known.is_some_and(|track| track.playable_source().is_some()));
        };
        if self.youtube.ready().is_err() || self.missed(track) {
            return Ok(false);
        }
        let query = query(&song.track);
        // The queue runs on while the search waits at the gate.
        let waits = || matches!(self.library.song_to_match(track), Ok(Some(_)));
        // Another search for the song may have missed it meanwhile.
        let wanted = || wanted() && waits() && !self.missed(track);
        let hits = self.youtube.song_hits_if(&query, wanted).await;
        let id = song.spotify_id.as_str();
        // It may have come to this song meanwhile: its match stays.
        if self.matched(id)? {
            return Ok(true);
        }
        let Ok(hits) = hits else {
            return Ok(false);
        };
        let explicit = self.library.spotify_meta(id)?.map(|meta| meta.explicit);
        let found = best(&WEIGHTS, &song.track, explicit, &hits)
            .and_then(|(hit, scores)| Some((found_match(id, hit, scores)?, hit)));
        let Some((found, hit)) = found else {
            self.keep_miss(track);
            return Ok(false);
        };
        self.library.keep_found(&found, &hit.track)?;
        self.corrected();
        Ok(true)
    }

    /// Says how things stand once no song can be asked about.
    fn finish(&self) {
        let (_, total) = self.progress();
        // The end of a SoundCloud cool-down starts another run, which goes on
        // counting where this one stopped.
        let cooling = self.soundcloud_cools();
        let held = {
            let mut inner = self.lock();
            if !cooling {
                inner.cool_downs = 0;
            }
            inner.soundcloud_held
        };
        self.show(match held {
            _ if total == 0 => MatchState::Idle,
            Some(message) => MatchState::Waiting {
                message: message.to_owned(),
            },
            None => MatchState::Done,
        });
    }

    async fn next_for_soundcloud_in(
        &self,
        cursor: &mut WaitingCursor,
    ) -> Result<Option<Waiting>, LibraryError> {
        if !self.soundcloud_searches() {
            return Ok(None);
        }
        self.next(MatchQueue::SoundCloud, cursor).await
    }

    /// The next song to search on SoundCloud, if it can be asked now.
    fn next_for_soundcloud(&self) -> Result<Option<Waiting>, LibraryError> {
        if !self.soundcloud_searches() {
            return Ok(None);
        }
        self.library.next_soundcloud_search()
    }

    /// Announces the counts again, after the user settled a match.
    pub fn corrected(&self) {
        let mut inner = self.lock();
        let state = inner.state.clone();
        self.change(&mut inner, state);
    }

    /// The user asks to go on, or has seen to what stopped matching.
    pub fn resume(&self) {
        let mut inner = self.lock();
        inner.blocked = None;
        inner.soundcloud_held = None;
        inner.cool_downs = 0;
    }

    /// The Resume button: also ends a pause of the Spotify gate, if it is
    /// paused. YouTube Music's gate has a button of its own.
    pub fn user_resumes(&self) {
        self.end_launch_wait();
        if self.spotify.paused() {
            self.spotify.resume();
        }
        self.resume();
    }

    /// Goes on if matching waited for YouTube Music and it can be asked now.
    /// True if there is a run to make.
    pub fn youtube_changed(&self) -> bool {
        // Asked outside the lock: it reads the stored session.
        if self.lock().blocked != Some(Block::YouTube) || self.youtube.ready().is_err() {
            return false;
        }
        // Only the user signs in or ends the pause that was waited for.
        self.end_launch_wait();
        // A held SoundCloud search still waits for Resume matching.
        let mut inner = self.lock();
        inner.blocked = None;
        inner.cool_downs = 0;
        true
    }

    /// True if a song waits for SoundCloud and it can be asked now.
    pub fn soundcloud_changed(&self) -> bool {
        self.lock().blocked.is_none() && matches!(self.next_for_soundcloud(), Ok(Some(_)))
    }

    /// Counts a try that failed for the song itself, and passes the song over
    /// after [`MAX_SONG_TRIES`] of them, so the queue moves on.
    fn count_try(&self, spotify_id: &str, outcome: Result<(), Halt>) -> Result<(), Halt> {
        let Err(Halt::Failed(block, message)) = outcome else {
            return outcome;
        };
        if self.library.count_failed_match(spotify_id)? < MAX_SONG_TRIES {
            return Err(Halt::Stop(block, message));
        }
        if !self.matched(spotify_id)? {
            self.library.pass_over_matching(spotify_id)?;
        }
        self.spotify.release_unused();
        Ok(())
    }

    /// Finds what plays `song` and keeps it, or that nothing does.
    async fn match_song(&self, song: &Waiting, leftovers: &mut Leftovers) -> Result<(), Halt> {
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
            && !song.isrc_missed
        {
            let hits = self.search(&isrc).await?;
            // One verified hit wins, whatever its title says.
            if let [hit] = hits.as_slice()
                && hit.verified
            {
                let scores = measure(&WEIGHTS, track, explicit, hit);
                return self.keep(id, hit, scores);
            }
            self.library.keep_isrc_miss(id)?;
            leftovers.insert(id.to_owned(), hits);
            self.pause().await;
        }
        let mut hits = self.search(&query(track)).await?;
        let video = |hit: &SongHit| hit.track.sources.first().map(|source| source.id.clone());
        for unused in leftovers.remove(id).unwrap_or_default() {
            if !hits.iter().any(|hit| video(hit) == video(&unused)) {
                hits.push(unused);
            }
        }
        match best(&WEIGHTS, track, explicit, &hits) {
            Some((hit, scores)) => self.keep(id, hit, scores),
            None => self.give_up(id),
        }
    }

    /// Makes the one SoundCloud search for a song YouTube Music had nothing
    /// for, and keeps the match, if one passes the same scoring.
    async fn search_soundcloud(&self, song: &Waiting) -> Result<(), Halt> {
        let (id, track) = (song.spotify_id.as_str(), &song.track);
        let found = self.soundcloud.search_results(&query(track), || true).await;
        let found = match found {
            Ok(found) => found,
            // A login came in between: the song is taken up again.
            Err(ServiceError::Gate(GateError::Superseded)) => return Err(Halt::Again),
            Err(ServiceError::Unexpected) => {
                if self.library.count_failed_soundcloud(id)? < MAX_SONG_TRIES {
                    return Err(Halt::SoundCloud(SOUNDCLOUD_UNEXPECTED));
                }
                return Ok(self.library.end_soundcloud_search(id)?);
            }
            // Cooling down, paused or signed out: the song keeps its search. A
            // cool-down is not waited for here, but it counts as one.
            Err(_) if self.soundcloud.ready_login().is_err() => {
                if self.soundcloud_cools() && self.too_many_cool_downs() {
                    return Err(slowed_down());
                }
                return Ok(());
            }
            // Nothing here is about the song, so no try is counted.
            Err(error) => {
                return Err(Halt::SoundCloud(match error {
                    ServiceError::NoClientId => SOUNDCLOUD_NO_CLIENT_ID,
                    ServiceError::Unsaved => SOUNDCLOUD_UNSAVED,
                    _ => SOUNDCLOUD_OFFLINE,
                }));
            }
        };
        let hits = playable_hits(found);
        // SoundCloud does not say whether a song is explicit.
        let Some((hit, scores)) = best(&WEIGHTS, track, None, &hits) else {
            return Ok(self.library.end_soundcloud_search(id)?);
        };
        match found_match(id, hit, scores) {
            // A search at the song's turn may have matched it meanwhile.
            Some(_) if self.matched(id)? => Ok(()),
            Some(found) => Ok(self.library.keep_soundcloud_match(&found, &hit.track)?),
            None => Ok(self.library.end_soundcloud_search(id)?),
        }
    }

    async fn search(&self, query: &str) -> Result<Vec<SongHit>, Halt> {
        let found = self.youtube.song_hits(query).await;
        found.map_err(|error| {
            // Counted also when this failure has just paused the gate.
            let unanswered = error == ServiceError::Unexpected;
            match self.youtube_halt(error) {
                Halt::Stop(block, message) if unanswered => Halt::Failed(block, message),
                halt => halt,
            }
        })
    }

    fn keep(&self, spotify_id: &str, hit: &SongHit, scores: MatchScores) -> Result<(), Halt> {
        let Some(found) = found_match(spotify_id, hit, scores) else {
            return self.give_up(spotify_id);
        };
        // A search at the song's turn may have matched it meanwhile.
        if !self.matched(spotify_id)? {
            self.library.keep_found(&found, &hit.track)?;
        }
        Ok(())
    }

    /// Gives up on the song, unless it got a match while it was searched for.
    fn give_up(&self, spotify_id: &str) -> Result<(), Halt> {
        if !self.matched(spotify_id)? {
            self.library.give_up_matching(spotify_id)?;
        }
        Ok(())
    }

    /// Whether the Spotify song has a match by now.
    fn matched(&self, spotify_id: &str) -> Result<bool, LibraryError> {
        let song = SourceRef {
            kind: SourceKind::Spotify,
            id: spotify_id.to_owned(),
        };
        Ok(self.library.match_for(&song)?.is_some())
    }

    /// What an error from YouTube Music means for the queue.
    fn youtube_halt(&self, error: ServiceError) -> Halt {
        let stop = |block, message: &str| Halt::Stop(block, message.to_owned());
        match self.youtube.status().gate {
            GateView::Paused { .. } => stop(Block::YouTube, YOUTUBE_PAUSED),
            GateView::CoolingDown { until_ms } => Halt::CoolDown {
                cooling: Cooling::YouTube,
                until_ms,
            },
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

    /// Sleeps until `until_ms`, in naps of [`NAP`] at most. Spotify's cool-down
    /// is left early once the sign-in is forgotten: nothing will be asked of it.
    async fn wait_until(&self, cooling: Cooling, until_ms: u64) {
        loop {
            let left = until_ms.saturating_sub(self.clock.wall_ms());
            let moot = matches!(cooling, Cooling::Spotify) && !self.spotify.signed_in();
            if left == 0 || moot {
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

/// What a task off the async workers gave. A panic in it goes on as one here.
fn resumed<T>(joined: Result<T, tokio::task::JoinError>) -> T {
    match joined {
        Ok(value) => value,
        Err(error) => std::panic::resume_unwind(error.into_panic()),
    }
}

/// Matching has waited for the services too often to go on by itself.
fn slowed_down() -> Halt {
    Halt::Stop(Block::User, SLOWED_DOWN.to_owned())
}

/// What a song is searched for by.
fn query(track: &Track) -> String {
    format!("{} {}", track.title, track.artists.join(" "))
}

/// The match of the Spotify song with `hit`, if the hit names what plays it.
fn found_match(spotify_id: &str, hit: &SongHit, scores: MatchScores) -> Option<Match> {
    Some(Match {
        from: SourceRef {
            kind: SourceKind::Spotify,
            id: spotify_id.to_owned(),
        },
        to: hit.track.sources.first()?.clone(),
        scores,
    })
}

/// The songs of a SoundCloud reply that Lumen can play, to score like any
/// other. SoundCloud gives no play count here and has no official audio mark.
fn playable_hits(found: Parsed) -> Vec<SongHit> {
    let Parsed::Found(results) = found else {
        return Vec::new();
    };
    let playable = |track: &Track| !results.unplayable.contains(&track.id);
    let songs = results.songs.iter().filter(|track| playable(track));
    songs
        .map(|track| SongHit {
            track: track.clone(),
            explicit: false,
            plays: None,
            verified: false,
        })
        .collect()
}

fn spotify_halt(error: LookupError) -> Halt {
    let stop = |message: &str| Halt::Stop(Block::User, message.to_owned());
    match error {
        LookupError::CoolingDown { until_ms } => Halt::CoolDown {
            cooling: Cooling::Spotify,
            until_ms,
        },
        LookupError::Paused => stop(SPOTIFY_PAUSED),
        LookupError::Expired => stop(SPOTIFY_EXPIRED),
        LookupError::Superseded => Halt::Again,
        LookupError::Unanswered(message) => Halt::Failed(Block::User, message),
        LookupError::Failed(message) => Halt::Stop(Block::User, message),
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;
