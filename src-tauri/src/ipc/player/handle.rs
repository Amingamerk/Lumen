use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use uuid::Uuid;

use super::super::{EventSink, IpcError, lock};
use super::AppPlayer;
#[cfg(test)]
use crate::audio::EngineEvent;
use crate::audio::{
    DEFAULT_VOLUME, Engine, Media, Placement, PlaybackStatus, Player, PlayerError, PlayerState,
    QueueSlice, RadioContext, RadioTicket, RefillTicket, TrackLookup, file_media,
};
use crate::catalog::{SourceKind, SourceRef, Track, TrackRow, Unplayable};
use crate::library::{Library, PlayLog, QueueSnapshot, SavedQueue};
use crate::queue::Repeat;
#[cfg(test)]
use crate::recs::LibraryRecommender;
use crate::recs::Recommender;
use crate::sources::spotify::web_player::is_track_id;

/// The settings shuffle and repeat are kept under.
const SHUFFLE_SETTING: &str = "shuffle";
const REPEAT_SETTING: &str = "repeat";
/// The volume is kept under this setting too.
const VOLUME_SETTING: &str = "volume";

/// The player behind its own lock, so playback never waits for a search. Clones
/// share it, so one can move to a blocking thread.
#[derive(Clone)]
pub struct PlayerHandle {
    pub(super) player: Arc<Mutex<AppPlayer>>,
    /// Held while shuffle and repeat are written.
    saving: Arc<Mutex<()>>,
    /// Held by the transport command that runs, so they keep their order.
    pub(super) turn: Arc<tokio::sync::Mutex<()>>,
}

impl PlayerHandle {
    pub(super) fn with_recommender(
        engine: Box<dyn Engine>,
        recommender: Box<dyn Recommender>,
    ) -> Self {
        let player = Arc::new(Mutex::new(Player::new(engine, recommender)));
        Self {
            player,
            saving: Arc::default(),
            turn: Arc::default(),
        }
    }

    /// A player with no library and nothing to recommend.
    #[cfg(test)]
    pub(super) fn new(engine: Box<dyn Engine>) -> Self {
        Self::with_recommender(engine, Box::new(crate::recs::NoPicks))
    }

    /// A player whose Queue finds its songs in `tracks`.
    #[cfg(test)]
    pub(crate) fn with_tracks(engine: Box<dyn Engine>, tracks: Box<dyn TrackLookup>) -> Self {
        let handle = Self::new(engine);
        lock(&handle.player).set_tracks(tracks);
        handle
    }

    /// A player whose autoplay picks from `library` as it is now, timed by
    /// `clock`.
    #[cfg(test)]
    pub(in crate::ipc) fn picking_from(
        library: Arc<Library>,
        tracks: Box<dyn TrackLookup>,
        clock: crate::sources::youtube::testing::FakeClock,
    ) -> Self {
        let recommender = LibraryRecommender::new(library, crate::recs::SharedCopy::default());
        recommender.refresh();
        let engine = Box::new(crate::audio::FakeEngine::default());
        let handle = Self::with_recommender(engine, Box::new(recommender));
        let mut player = lock(&handle.player);
        player.set_tracks(tracks);
        player.set_clock(clock);
        drop(player);
        handle
    }

    /// The song that waits for its stream gets one and starts.
    #[cfg(test)]
    pub(crate) fn open_song(&self) {
        let mut player = lock(&self.player);
        let fetch = player.due_fetch().expect("a fetch is due");
        let media = Media::Stream {
            url: "https://a.googlevideo.com/x".to_owned(),
            headers: Vec::new(),
            expires_at: None,
        };
        player.finish_fetch(fetch.ticket, Ok(media));
        player.on_engine_event(EngineEvent::Loaded);
    }

    #[cfg(test)]
    pub(in crate::ipc) fn set_repeat(&self, repeat: Repeat) {
        lock(&self.player).set_repeat(repeat);
    }

    /// Where the plays of this run are written.
    pub(super) fn log_to(&self, log: Box<dyn PlayLog>) {
        lock(&self.player).set_log(log);
    }

    /// The queue state for persistence, read under one player lock.
    pub(super) fn saved_queue_snapshot(&self) -> (u64, bool, Option<QueueSnapshot>) {
        lock(&self.player).queue_persistence_snapshot()
    }

    /// The queue state for persistence, copied only if `wanted`: see
    /// [`Player::queue_persistence_snapshot_if`].
    pub(super) fn saved_queue_snapshot_if(
        &self,
        wanted: impl FnOnce(u64, bool) -> bool,
    ) -> Option<(u64, Option<QueueSnapshot>)> {
        lock(&self.player).queue_persistence_snapshot_if(wanted)
    }

    /// Restores a saved queue without resolving or loading its current song.
    pub(super) fn restore_queue(&self, saved: SavedQueue) -> Option<PlayerState> {
        lock(&self.player).restore_queue(saved)
    }

    /// Keeps `track`, which the play command `press` plays by itself, and
    /// queues it, so that autoplay follows it. A library that fails leaves it
    /// playing by itself. It writes, so it belongs on a blocking thread.
    pub fn follow_alone(
        &self,
        sink: &impl EventSink,
        library: &Library,
        track: &Track,
        press: u64,
    ) {
        let kept = match library.keep(track) {
            Ok(kept) => kept,
            Err(error) => return tracing::warn!("could not keep the song that plays: {error}"),
        };
        if let Err(error) = command(self, sink, |p| Ok(p.queue_alone(press, kept))) {
            tracing::warn!("could not queue the song that plays: {error}");
        }
    }

    /// The song that waits for its stream as `pending` gets one and starts.
    #[cfg(test)]
    pub(in crate::ipc) fn open_stream(&self, pending: &Pending) {
        let media = Media::Stream {
            url: "https://a.googlevideo.com/x".to_owned(),
            headers: Vec::new(),
            expires_at: None,
        };
        pending.finish(Ok(media));
        lock(&self.player).on_engine_event(EngineEvent::Loaded);
    }

    /// The song that is current, as the library would keep it.
    pub fn current_track(&self) -> Option<Track> {
        lock(&self.player).current_track()
    }

    /// Plays a file before the UI is there to ask: it reads the state later.
    pub(super) fn play_file(&self, path: PathBuf) {
        let (media, row) = file_media(path);
        lock(&self.player).play_media(media, row);
    }
}

/// Told of the Tracks about to play.
type TellComing = Box<dyn Fn(&[Uuid]) + Send + Sync>;

/// The library's Tracks, found by id for the Queue.
pub(super) struct LibraryTracks {
    library: Arc<Library>,
    /// Whether Spotify's web player may start a song now.
    web_ready: Box<dyn Fn() -> bool + Send + Sync>,
    /// Whether the playback account is connected.
    web_connected: Box<dyn Fn() -> bool + Send + Sync>,
    /// Whether the user has turned web playback off.
    web_off: Box<dyn Fn() -> bool + Send + Sync>,
    /// Told of the songs about to play.
    match_first: TellComing,
}

impl LibraryTracks {
    pub(super) fn new(
        library: Arc<Library>,
        web_ready: Box<dyn Fn() -> bool + Send + Sync>,
        web_connected: Box<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        Self {
            library,
            web_ready,
            web_connected,
            web_off: Box::new(|| false),
            match_first: Box::new(|_| {}),
        }
    }

    /// Tells `match_first` of the songs about to play.
    pub(super) fn with_match_first(mut self, match_first: TellComing) -> Self {
        self.match_first = match_first;
        self
    }

    pub(super) fn with_web_off(mut self, web_off: Box<dyn Fn() -> bool + Send + Sync>) -> Self {
        self.web_off = web_off;
        self
    }
}

impl TrackLookup for LibraryTracks {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.library.track(id).ok().flatten()
    }

    fn waiting(&self, id: Uuid) -> bool {
        self.library.spotify_waiting(id).unwrap_or(false)
    }

    fn match_first(&self, tracks: &[Uuid]) {
        (self.match_first)(tracks);
    }

    fn rows(&self, ids: &[Uuid]) -> Vec<Option<TrackRow>> {
        self.library.find_rows(ids)
    }

    fn unplayable(&self, track: &Track) -> Option<Unplayable> {
        self.library.unplayable(track).ok().flatten()
    }

    fn web_media(&self, track: &Track) -> Option<Media> {
        let song = track
            .sources
            .iter()
            .find(|source| source.kind == SourceKind::Spotify && is_track_id(&source.id))?;
        Some(Media::Spotify {
            track_id: song.id.clone(),
            title: track.title.clone(),
        })
    }

    fn web_ready(&self) -> bool {
        (self.web_ready)()
    }

    fn web_connected(&self) -> bool {
        (self.web_connected)()
    }

    fn web_off(&self) -> bool {
        (self.web_off)()
    }
}

/// A song waiting for its stream. It outlives the command that chose it.
pub struct Pending {
    player: Arc<Mutex<AppPlayer>>,
    key: u32,
}

impl Pending {
    /// Whether it is still the song to play.
    pub fn wanted(&self) -> bool {
        lock(&self.player).awaits(self.key)
    }

    /// The change a wait for the stream's URL makes, if it is still wanted.
    pub fn waits(&self, ready_at_ms: u64) -> Option<PlayerState> {
        lock(&self.player).stream_waits(self.key, ready_at_ms)
    }

    /// The change the outcome made, if it was still wanted.
    pub fn finish(&self, outcome: Result<Media, String>) -> Option<PlayerState> {
        lock(&self.player).finish_stream(self.key, outcome)
    }
}

impl PlayerHandle {
    /// Queues the Tracks by id, plays the one at `start`, from `source` if one
    /// was picked, and announces it.
    #[cfg(test)]
    pub fn play_list(
        &self,
        sink: &impl EventSink,
        tracks: Vec<Uuid>,
        start: usize,
        source: Option<SourceKind>,
    ) -> Result<(), IpcError> {
        command(self, sink, |p| {
            p.play_list_from(tracks, start, source).map(Some)
        })
    }

    /// Numbers a play command before it waits for anything.
    pub fn claim_press(&self) -> u64 {
        lock(&self.player).claim_press()
    }

    /// Whether no play command was made after `press`.
    pub fn is_latest_press(&self, press: u64) -> bool {
        lock(&self.player).is_latest_press(press)
    }

    /// Runs the play command of `press` and announces it, unless a later one
    /// has been made: then nothing changes.
    pub(in crate::ipc) fn if_latest(
        &self,
        sink: &impl EventSink,
        press: u64,
        act: impl FnOnce(&mut AppPlayer) -> Result<PlayerState, PlayerError>,
    ) -> Result<(), IpcError> {
        command(self, sink, |p| {
            p.is_latest_press(press).then(|| act(p)).transpose()
        })
    }

    /// Whether the user has turned web playback off.
    pub fn web_off(&self) -> bool {
        lock(&self.player).web_off()
    }

    /// Runs `act` while the player can load nothing.
    pub(in crate::ipc) fn between_loads<T>(&self, act: impl FnOnce() -> T) -> T {
        let _player = lock(&self.player);
        act()
    }

    #[cfg(test)]
    pub(in crate::ipc) fn is_held(&self) -> bool {
        self.player.try_lock().is_err()
    }

    /// Reads again what plays the songs to come, after a match changed.
    pub fn matches_changed(&self, sink: &impl EventSink) -> Result<(), IpcError> {
        command(self, sink, |p| Ok(Some(p.matches_changed())))
    }

    /// Reads the song `track` again if it is coming up, as matching found it.
    pub fn song_matched(&self, sink: &impl EventSink, track: Uuid) -> Result<(), IpcError> {
        self.change(sink, |p| p.song_matched(track)).map(drop)
    }

    /// Adds a song the library knows to the Queue and announces it.
    /// `kept` is the stand-alone song's shown id and the id the library keeps
    /// it under, if one plays.
    pub fn enqueue(
        &self,
        sink: &impl EventSink,
        track: Uuid,
        placement: Placement,
        kept: Option<(Uuid, Uuid)>,
    ) -> Result<(), IpcError> {
        command(self, sink, |p| p.enqueue_behind(track, placement, kept))
    }

    /// Asks or tells the player something that changes nothing the UI shows.
    pub(crate) fn with<T>(&self, act: impl FnOnce(&mut AppPlayer) -> T) -> T {
        act(&mut lock(&self.player))
    }

    /// Runs a change that may turn out to be none, and announces it if it was
    /// one. Whether it was.
    fn change(
        &self,
        sink: &impl EventSink,
        act: impl FnOnce(&mut AppPlayer) -> Option<PlayerState>,
    ) -> Result<bool, IpcError> {
        // The lock is released before the event goes out. The revision keeps order.
        let changed = self.with(act);
        if let Some(state) = &changed {
            sink.player_changed(state)?;
        }
        Ok(changed.is_some())
    }

    /// The seed of a radio plays, or goes on. `false` for a radio that has been
    /// replaced.
    pub fn start_radio(
        &self,
        sink: &impl EventSink,
        ticket: RadioTicket,
        seed: Uuid,
        shown: Uuid,
    ) -> Result<bool, IpcError> {
        self.change(sink, |p| p.start_radio(ticket, seed, shown))
    }

    /// Appends the songs of a refill. `false` if they were not taken.
    pub fn finish_refill(
        &self,
        sink: &impl EventSink,
        ticket: RefillTicket,
        context: &RadioContext,
        songs: Vec<Uuid>,
    ) -> Result<bool, IpcError> {
        self.change(sink, |p| p.finish_refill(ticket, context, songs))
    }

    /// Queues the songs of a radio. `false` if the radio has been replaced or
    /// had nothing to add.
    pub fn finish_radio(
        &self,
        sink: &impl EventSink,
        ticket: RadioTicket,
        songs: Vec<Uuid>,
    ) -> Result<bool, IpcError> {
        self.change(sink, |p| p.finish_radio(ticket, songs))
    }

    /// Clears the Queue. The number to undo it by, if something was dropped.
    pub fn clear_queue(&self, sink: &impl EventSink) -> Result<Option<u64>, IpcError> {
        let mut number = None;
        command(self, sink, |p| {
            let state = p.clear_queue();
            number = state.as_ref().and(p.cleared_number());
            Ok(state)
        })?;
        Ok(number)
    }

    /// Undoes the clear `number`. `false` when nothing was put back.
    pub fn undo_clear_queue(&self, sink: &impl EventSink, number: u64) -> Result<bool, IpcError> {
        self.change(sink, |p| p.undo_clear_queue(number))
    }

    /// The upcoming entries of a window. The player is held only while they are
    /// taken from the Queue: the library reads their rows after that.
    pub fn queue_slice(&self, offset: usize, limit: usize) -> QueueSlice {
        let window = lock(&self.player).queue_window(offset, limit);
        window.read()
    }

    /// As [`Self::queue_slice`], for the entries played before the current one.
    pub fn history_slice(&self, offset: usize, limit: usize) -> QueueSlice {
        let window = lock(&self.player).history_window(offset, limit);
        window.read()
    }

    /// See [`Player::songs_ahead`]. The player is let go of before the answer
    /// is used.
    pub fn songs_ahead(&self) -> (Option<Track>, Vec<Uuid>) {
        lock(&self.player).songs_ahead()
    }

    /// Shows `row` as loading and announces it, for the play command of
    /// `press`: nothing if a later one has been made.
    pub fn begin_stream(
        &self,
        sink: &impl EventSink,
        press: u64,
        source: SourceRef,
        row: TrackRow,
    ) -> Result<Option<Pending>, IpcError> {
        // One lock for both, so no later press gets in between.
        let begun = {
            let mut player = lock(&self.player);
            let latest = player.is_latest_press(press);
            latest.then(|| player.begin_stream(source, row))
        };
        let Some((key, state)) = begun else {
            return Ok(None);
        };
        sink.player_changed(&state)?;
        Ok(Some(Pending {
            player: Arc::clone(&self.player),
            key,
        }))
    }
}

/// The transport commands, as the UI and the media keys give them.
impl PlayerHandle {
    pub fn state(&self) -> PlayerState {
        lock(&self.player).state()
    }

    /// Plays or pauses. A stream that failed is asked for again instead, and
    /// returned for the caller to resolve.
    pub fn toggle(&self, sink: &impl EventSink) -> Result<Option<(SourceRef, Pending)>, IpcError> {
        self.toggle_if(sink, |_| true)
    }

    /// Like [`PlayerHandle::toggle`], if `wanted` says so of the status as it
    /// stands. Nothing else can change the player in between.
    pub fn toggle_if(
        &self,
        sink: &impl EventSink,
        wanted: impl FnOnce(PlaybackStatus) -> bool,
    ) -> Result<Option<(SourceRef, Pending)>, IpcError> {
        // The lock is released before the event goes out. The revision keeps order.
        let (retried, changed) = {
            let mut player = lock(&self.player);
            if !wanted(player.state().status) {
                return Ok(None);
            }
            match player.retry_stream() {
                Some((source, key, state)) => (Some((source, key)), Some(state)),
                None => (None, player.toggle_play()),
            }
        };
        if let Some(state) = changed {
            sink.player_changed(&state)?;
        }
        Ok(retried.map(|(source, key)| {
            let player = Arc::clone(&self.player);
            (source, Pending { player, key })
        }))
    }

    pub fn next(&self, sink: &impl EventSink) -> Result<(), IpcError> {
        command(self, sink, |p| Ok(p.next_track()))
    }

    pub fn previous(&self, sink: &impl EventSink) -> Result<(), IpcError> {
        command(self, sink, |p| Ok(p.previous_track()))
    }

    pub fn seek(&self, sink: &impl EventSink, position_ms: i64) -> Result<(), IpcError> {
        command(self, sink, |p| Ok(p.seek(position_ms)))
    }
}

impl PlayerHandle {
    /// Takes up shuffle and repeat as the last run left them. A setting that
    /// is missing or cannot be read means off.
    pub(super) fn restore_modes(&self, library: &Library) {
        let kept = |key| library.setting(key).ok().flatten();
        let shuffle = kept(SHUFFLE_SETTING).as_deref() == Some("on");
        let repeat = match kept(REPEAT_SETTING).as_deref() {
            Some("all") => Repeat::All,
            Some("one") => Repeat::One,
            _ => Repeat::Off,
        };
        let mut player = lock(&self.player);
        player.set_shuffle(shuffle);
        player.set_repeat(repeat);
    }

    /// Takes up the volume as the last run left it. A setting that is missing,
    /// not a number or above 100 means the default.
    pub(super) fn restore_volume(&self, library: &Library) {
        let volume = library
            .setting(VOLUME_SETTING)
            .ok()
            .flatten()
            .and_then(|kept| kept.parse::<u8>().ok())
            .filter(|volume| *volume <= 100)
            .unwrap_or(DEFAULT_VOLUME);
        lock(&self.player).set_volume(i64::from(volume));
    }

    /// Changes the volume, announces it and keeps it for the next launch.
    /// Writes to the database, so it belongs on a blocking thread.
    pub(super) fn change_volume_kept(
        &self,
        sink: &impl EventSink,
        library: Option<&Library>,
        act: impl FnOnce(&mut AppPlayer) -> Option<PlayerState>,
    ) -> Result<(), IpcError> {
        let announced = command(self, sink, |p| Ok(act(p)));
        if let Some(library) = library {
            // Read once it is this write's turn, so the last write is the latest.
            let _turn = lock(&self.saving);
            let volume = lock(&self.player).state().volume;
            if let Err(error) = library.set_setting(VOLUME_SETTING, &volume.to_string()) {
                tracing::warn!("could not keep the volume: {error}");
            }
        }
        announced
    }

    /// Changes shuffle or repeat, announces it and keeps both for the next
    /// launch. Writes to the database, so it belongs on a blocking thread.
    pub(super) fn change_modes(
        &self,
        sink: &impl EventSink,
        library: Option<&Library>,
        act: impl FnOnce(&mut AppPlayer) -> Option<PlayerState>,
    ) -> Result<(), IpcError> {
        let announced = command(self, sink, |p| Ok(act(p)));
        if let Some(library) = library {
            self.save_modes(library);
        }
        announced
    }

    fn save_modes(&self, library: &Library) {
        // The player is read once it is this write's turn, so the last write
        // holds the latest modes.
        let _turn = lock(&self.saving);
        let (shuffle, repeat) = lock(&self.player).modes();
        let shuffle = if shuffle { "on" } else { "off" };
        let repeat = match repeat {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        };
        let saved = library
            .set_setting(SHUFFLE_SETTING, shuffle)
            .and_then(|()| library.set_setting(REPEAT_SETTING, repeat));
        // The modes hold for this run either way.
        if let Err(error) = saved {
            tracing::warn!("could not keep shuffle and repeat: {error}");
        }
    }
}

/// Runs one change on the player. Only a real change is announced; the answer to
/// a command is the event.
pub(super) fn command(
    handle: &PlayerHandle,
    sink: &impl EventSink,
    act: impl FnOnce(&mut AppPlayer) -> Result<Option<PlayerState>, PlayerError>,
) -> Result<(), IpcError> {
    // The lock is released before the event goes out. The revision keeps order.
    let changed = act(&mut lock(&handle.player))?;
    if let Some(state) = changed {
        sink.player_changed(&state)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::RecordingSink;
    use super::*;
    use crate::audio::{FakeEngine, FakeTracks};
    use crate::catalog::{SourceKind, SourceRef};
    use crate::library::testing::{library_at, memory, reopen};
    use crate::queue::Repeat;

    fn handle() -> PlayerHandle {
        PlayerHandle::with_tracks(Box::new(FakeEngine::default()), Box::new(FakeTracks::of(3)))
    }

    /// A player over an engine the test can look at.
    fn real() -> (PlayerHandle, FakeEngine) {
        let engine = FakeEngine::default();
        let handle = PlayerHandle::new(Box::new(engine.clone()));
        (handle, engine)
    }

    fn play(handle: &PlayerHandle, sink: &RecordingSink) -> Result<(), IpcError> {
        handle.play_list(sink, FakeTracks::ids(3), 0, None)?;
        handle.open_song();
        Ok(())
    }

    /// Changes the modes as the two commands do.
    fn press(handle: &PlayerHandle, library: Option<&Library>, sink: &RecordingSink) {
        handle
            .change_modes(sink, library, AppPlayer::toggle_shuffle)
            .unwrap();
        for _ in 0..2 {
            handle
                .change_modes(sink, library, AppPlayer::cycle_repeat)
                .unwrap();
        }
    }
    #[test]
    fn a_clear_gives_the_number_of_its_undo_which_is_announced_once() {
        let handle = handle();
        let sink = RecordingSink::default();
        assert_eq!(handle.clear_queue(&sink).unwrap(), None);
        play(&handle, &sink).unwrap();
        let number = handle.clear_queue(&sink).unwrap().expect("cleared");
        let announced = sink.states.borrow().len();

        assert!(handle.undo_clear_queue(&sink, number).unwrap());
        assert!(!handle.undo_clear_queue(&sink, number).unwrap());

        assert_eq!(sink.states.borrow().len(), announced + 1);
        assert_eq!(handle.state().upcoming, 2);
    }

    #[test]
    fn a_toggle_is_decided_and_done_under_one_lock() {
        let handle = handle();
        let sink = RecordingSink::default();
        play(&handle, &sink).unwrap();
        let mut held = false;

        handle
            .toggle_if(&sink, |status| {
                held = handle.player.try_lock().is_err();
                status == PlaybackStatus::Playing
            })
            .unwrap();

        assert!(held, "another change could slip in before the toggle");
        assert_eq!(handle.state().status, PlaybackStatus::Paused);
    }
    #[test]
    fn playing_a_list_announces_the_chosen_song_once_and_a_bad_start_stays_quiet() {
        let engine = FakeEngine::default();
        let handle = PlayerHandle::new(Box::new(engine.clone()));
        lock(&handle.player).set_tracks(Box::new(FakeTracks::of(3)));
        let sink = RecordingSink::default();

        handle
            .play_list(&sink, FakeTracks::ids(3), 1, None)
            .unwrap();
        let refused = handle.play_list(&sink, FakeTracks::ids(3), 3, None);

        assert!(refused.is_err());
        let states = sink.states.borrow();
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].current.as_ref().unwrap().track.title, "Track 2");
        assert_eq!((states[0].history, states[0].upcoming), (1, 1));
        assert_eq!(states[0].status, PlaybackStatus::Loading);
        assert!(engine.fake().loads.is_empty());
    }
    #[test]
    fn a_library_song_goes_to_the_web_player_by_its_spotify_id_only() {
        let (library, _) = memory();
        let tracks = LibraryTracks::new(Arc::new(library), Box::new(|| false), Box::new(|| true));
        let mut track = FakeTracks::track(1);
        assert_eq!(tracks.web_media(&track), None);

        track.sources.push(SourceRef {
            kind: SourceKind::Spotify,
            id: "not an id".to_owned(),
        });
        assert_eq!(tracks.web_media(&track), None);

        track.sources[1].id = "4uLU6hMCjMI75M1A2tKUQC".to_owned();
        let media = tracks.web_media(&track);
        assert_eq!(
            media,
            Some(Media::Spotify {
                track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
                title: track.title.clone(),
            })
        );
        assert!(!tracks.web_ready());
        assert!(tracks.web_connected());
    }
    #[test]
    fn shuffle_and_repeat_are_announced_and_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let before = handle();
        let sink = RecordingSink::default();

        press(&before, Some(&library), &sink);

        let announced: Vec<_> = sink
            .states
            .borrow()
            .iter()
            .map(|s| (s.shuffle, s.repeat))
            .collect();
        assert_eq!(
            announced,
            [
                (true, Repeat::Off),
                (true, Repeat::All),
                (true, Repeat::One)
            ]
        );
        drop(library);

        let after = handle();
        after.restore_modes(&reopen(&path));

        let state = lock(&after.player).state();
        assert_eq!((state.shuffle, state.repeat), (true, Repeat::One));
    }
    #[test]
    fn modes_go_back_off_for_the_next_launch_too() {
        let (library, _) = memory();
        let handle_before = handle();
        let sink = RecordingSink::default();
        press(&handle_before, Some(&library), &sink);
        handle_before
            .change_modes(&sink, Some(&library), AppPlayer::toggle_shuffle)
            .unwrap();
        handle_before
            .change_modes(&sink, Some(&library), AppPlayer::cycle_repeat)
            .unwrap();

        let after = handle();
        after.restore_modes(&library);

        assert_eq!(lock(&after.player).modes(), (false, Repeat::Off));
        assert_eq!(library.setting("shuffle").unwrap().as_deref(), Some("off"));
        assert_eq!(library.setting("repeat").unwrap().as_deref(), Some("off"));
    }
    #[test]
    fn a_new_or_unreadable_setting_leaves_the_mode_off() {
        let (library, _) = memory();
        let fresh = handle();
        fresh.restore_modes(&library);
        assert_eq!(lock(&fresh.player).modes(), (false, Repeat::Off));

        library.set_setting("shuffle", "maybe").unwrap();
        library.set_setting("repeat", "twice").unwrap();
        fresh.restore_modes(&library);

        assert_eq!(lock(&fresh.player).modes(), (false, Repeat::Off));
        assert_eq!(lock(&fresh.player).state().revision, 0);
    }
    #[test]
    fn the_volume_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let before = handle();
        let sink = RecordingSink::default();

        before
            .change_volume_kept(&sink, Some(&library), |p| p.set_volume(35))
            .unwrap();
        before
            .change_volume_kept(&sink, Some(&library), |p| p.change_volume(-5))
            .unwrap();
        drop(library);

        let after = handle();
        after.restore_volume(&reopen(&path));

        assert_eq!(lock(&after.player).state().volume, 30);
    }
    #[test]
    fn a_missing_or_invalid_volume_falls_back_to_80() {
        let (library, _) = memory();
        let fresh = handle();
        fresh.restore_volume(&library);
        assert_eq!(lock(&fresh.player).state().volume, 80);

        for bad in ["loud", "-3", "101", "", "35.5"] {
            library.set_setting("volume", bad).unwrap();
            fresh.restore_volume(&library);
            assert_eq!(lock(&fresh.player).state().volume, 80, "{bad:?}");
        }
        assert_eq!(lock(&fresh.player).state().revision, 0);
    }
    #[test]
    fn a_restored_volume_reaches_the_engine() {
        let (library, _) = memory();
        library.set_setting("volume", "0").unwrap();
        let (handle, engine) = real();
        handle.restore_volume(&library);
        assert_eq!(lock(&handle.player).state().volume, 0);
        assert_eq!(engine.fake().volume, 0);
    }
    #[test]
    fn without_a_library_the_modes_still_change() {
        let handle = handle();
        let sink = RecordingSink::default();

        press(&handle, None, &sink);

        assert_eq!(lock(&handle.player).modes(), (true, Repeat::One));
        assert_eq!(sink.states.borrow().len(), 3);
    }
}
