//! Likes and history: commands in, events out. The rules live in `library`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime, State};
use uuid::Uuid;

use super::player::PlayerHandle;
use super::private_session::PrivateSessionHandle;
use super::{EventSink, IpcError, SharedState, blocking, lock, spotify_player};
use crate::audio::PlayerError;
use crate::catalog::{Catalog, LONG_PLAYLIST_ID, SourceKind, Track, TrackSlice};
use crate::library::{
    Backups, HOME_SONGS, HistoryChange, HistoryWriter, Library, LibraryArtist, LibraryError,
    LikeChange, ListeningStats, Opened, QueueSnapshot, SavedQueueWriter, StatsRange,
};
use crate::paths::AppPaths;
use crate::recs::SharedCopy;
use crate::sources::youtube::SystemClock;

/// Events sent to the UI. Mirrored in `src/lib/ipc.ts`.
pub const LIKES_CHANGED: &str = "likes-changed";
pub const HISTORY_CHANGED: &str = "history-changed";

/// The file in the app's local data folder.
const FILE_NAME: &str = "library.db";

/// The folder in the system's temp folder that a `--list` run uses instead.
const THROWAWAY_FOLDER: &str = "lumen-list";

/// A song was liked or unliked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LikesChanged {
    /// Rises with every library event, so an older one can be dropped.
    pub revision: u64,
    pub track_id: Uuid,
    pub liked: bool,
    pub liked_count: usize,
}

/// A play started, so the songs played changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryChanged {
    pub revision: u64,
    pub played_count: usize,
}

/// What the Library view starts from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySummary {
    /// The revision of the newest event this snapshot already includes.
    pub revision: u64,
    pub liked_count: usize,
    pub played_count: usize,
    /// Why the library cannot be used, in words. The file is left as it is.
    pub problem: Option<String>,
}

/// The library as the app holds it: open, or why it is not. Clones share
/// everything, so one can move to a blocking thread.
#[derive(Clone)]
pub struct LibraryHandle {
    library: Result<Arc<Library>, String>,
    writer: Option<Arc<HistoryWriter>>,
    queue_writer: Option<Arc<SavedQueueWriter>>,
    revision: Arc<AtomicU64>,
    /// What Home, Discover and autoplay read the library from.
    copy: SharedCopy,
}

impl LibraryHandle {
    #[cfg(test)]
    pub fn available(library: Arc<Library>, writer: Option<Arc<HistoryWriter>>) -> Self {
        Self::with_writers(library, writer, None)
    }

    fn with_writers(
        library: Arc<Library>,
        writer: Option<Arc<HistoryWriter>>,
        queue_writer: Option<Arc<SavedQueueWriter>>,
    ) -> Self {
        Self {
            library: Ok(library),
            writer,
            queue_writer,
            revision: Arc::new(AtomicU64::new(0)),
            copy: SharedCopy::default(),
        }
    }

    pub fn unavailable(problem: String) -> Self {
        Self {
            library: Err(problem),
            writer: None,
            queue_writer: None,
            revision: Arc::new(AtomicU64::new(0)),
            copy: SharedCopy::default(),
        }
    }

    pub(super) fn library(&self) -> Result<&Arc<Library>, IpcError> {
        self.library
            .as_ref()
            .map_err(|problem| IpcError::LibraryUnavailable(problem.clone()))
    }

    pub(super) fn copy(&self) -> &SharedCopy {
        &self.copy
    }

    pub(super) fn next_revision(&self) -> u64 {
        self.revision.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// The revision of the newest library event sent so far.
    pub(super) fn current_revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    /// Enqueues a saved queue snapshot without writing on the caller's thread.
    fn save_queue(&self, saved: Option<QueueSnapshot>) {
        if let Some(writer) = &self.queue_writer {
            writer.save(saved);
        }
    }

    fn finish_queue_writer(&self) -> bool {
        self.queue_writer
            .as_ref()
            .is_none_or(|writer| writer.finish())
    }

    pub fn summary(&self) -> LibrarySummary {
        let revision = self.revision.load(Ordering::SeqCst);
        match &self.library {
            Ok(library) => LibrarySummary {
                revision,
                liked_count: library.liked_count().unwrap_or(0),
                played_count: library.played_count().unwrap_or(0),
                problem: None,
            },
            Err(problem) => LibrarySummary {
                revision,
                liked_count: 0,
                played_count: 0,
                problem: Some(problem.clone()),
            },
        }
    }
}

/// Where the library lives. A `--list` run gets a file of its own in the temp
/// folder, so it never reads or changes the user's library.
fn library_path(list: bool, data_dir: &Path, temp_dir: &Path) -> PathBuf {
    if list {
        temp_dir.join(THROWAWAY_FOLDER).join(FILE_NAME)
    } else {
        data_dir.join(FILE_NAME)
    }
}

/// Opens the library for this run. A `--list` run starts from an empty
/// throwaway library holding the sample long playlist, unless it is told to
/// `keep` the one an earlier run left.
#[cfg(test)]
fn open_library(
    list: bool,
    keep: bool,
    data_dir: &Path,
    temp_dir: &Path,
) -> Result<Library, LibraryError> {
    open_library_with(list, keep, data_dir, temp_dir, None).map(|opened| opened.library)
}

/// [`open_library`], copying a file that needs a schema step to `backups` first.
fn open_library_with(
    list: bool,
    keep: bool,
    data_dir: &Path,
    temp_dir: &Path,
    backups: Option<&Backups>,
) -> Result<Opened, LibraryError> {
    let path = library_path(list, data_dir, temp_dir);
    let fresh = list && !(keep && path.exists());
    if fresh {
        // An earlier run's leftovers: a missing folder is as good as an empty one.
        let _ = std::fs::remove_dir_all(temp_dir.join(THROWAWAY_FOLDER));
    }
    let opened = match backups {
        Some(backups) => Library::open_backed_up(&path, SystemClock::default(), backups)?,
        None => Opened {
            library: Library::open(&path, SystemClock::default())?,
            backup_problem: None,
        },
    };
    let library = &opened.library;
    if fresh {
        let samples = Catalog::default();
        let playlist = samples.playlist(LONG_PLAYLIST_ID);
        let listed = playlist.map_or(&[][..], |p| p.tracks.as_slice());
        let tracks: Vec<Track> = listed
            .iter()
            .filter_map(|id| samples.track(*id).cloned())
            .collect();
        let name = playlist.map_or(LONG_PLAYLIST_ID, |p| p.name.as_str());
        library.create_playlist_with(LONG_PLAYLIST_ID, name, &tracks)?;
        // The samples are made up, so nobody is asked what plays them.
        library.give_up_all_matching()?;
    }
    Ok(opened)
}

/// Opens the library and starts writing history to it. A file that cannot be
/// used is reported through the commands and left as it is.
pub fn start<R: Runtime>(
    app: &AppHandle<R>,
    list: bool,
    keep: bool,
    paths: &AppPaths,
) -> anyhow::Result<()> {
    let data_dir = &paths.data_dir;
    let backups = super::backups::folder_for(list, &paths.backup_dir);
    let mut backup_problem = None;
    let handle = match open_library_with(
        list,
        keep,
        data_dir,
        &std::env::temp_dir(),
        backups.as_ref(),
    ) {
        Ok(opened) => {
            backup_problem = opened.backup_problem;
            let library = Arc::new(opened.library);
            let sink = app.clone();
            let private_flag = app
                .try_state::<PrivateSessionHandle>()
                .map(|handle| handle.flag())
                .unwrap_or_default();
            let writer = HistoryWriter::start_with_private_flag(
                Arc::clone(&library),
                private_flag,
                move |change| {
                    let handle = sink.state::<LibraryHandle>();
                    // A failure means the window is gone: nobody is left to tell.
                    let _ = announce_history(&handle, change, &sink);
                },
            );
            match writer {
                Ok(writer) => {
                    let queue_writer = SavedQueueWriter::start(Arc::clone(&library))
                        .map(Arc::new)
                        .map_err(|error| {
                            tracing::warn!("could not start the saved queue writer: {error}");
                        })
                        .ok();
                    LibraryHandle::with_writers(library, Some(Arc::new(writer)), queue_writer)
                }
                Err(error) => LibraryHandle::unavailable(error.to_string()),
            }
        }
        Err(error) => LibraryHandle::unavailable(error.to_string()),
    };
    app.manage(handle);
    super::backups::start(app, backups, backup_problem);
    Ok(())
}

/// Writes the plays still waiting, so none is lost when the app closes.
pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(handle) = app.try_state::<LibraryHandle>() {
        if !handle.finish_queue_writer() {
            tracing::warn!(
                "the saved queue writer did not finish in time; the latest queue may be missing"
            );
        }
        if let Some(writer) = &handle.writer
            && !writer.finish()
        {
            tracing::warn!("the history writer did not finish in time; a play may be missing");
        }
        // Last: what is written after it has the next start check the file.
        if let Ok(library) = handle.library()
            && let Err(error) = library.mark_clean()
        {
            tracing::warn!("could not mark the library as closed: {error}");
        }
    }
}

/// Adds a queue snapshot to the background writer, or clears it when empty.
pub(super) fn save_queue<R: Runtime>(app: &AppHandle<R>, saved: Option<QueueSnapshot>) {
    if let Some(handle) = app.try_state::<LibraryHandle>() {
        handle.save_queue(saved);
    }
}

/// What a play log should write through, if the library is open.
pub fn play_log<R: Runtime>(app: &AppHandle<R>) -> Option<Arc<HistoryWriter>> {
    app.try_state::<LibraryHandle>()?.writer.clone()
}

/// The open library, for what is kept besides likes and history. `None` when it
/// could not be opened.
pub fn open_shared<R: Runtime>(app: &AppHandle<R>) -> Option<Arc<Library>> {
    let handle = app.try_state::<LibraryHandle>()?;
    handle.library().ok().cloned()
}

fn announce_history(
    handle: &LibraryHandle,
    change: HistoryChange,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    sink.history_changed(&HistoryChanged {
        revision: handle.next_revision(),
        played_count: change.played_count,
    })
}

fn announce_like(
    handle: &LibraryHandle,
    change: LikeChange,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    if !change.changed {
        return Ok(());
    }
    sink.likes_changed(&LikesChanged {
        revision: handle.next_revision(),
        track_id: change.track_id,
        liked: change.liked,
        liked_count: change.liked_count,
    })
}

fn like_and_notify(
    handle: &LibraryHandle,
    track: &Track,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    let change = handle.library()?.like(track)?;
    announce_like(handle, change, sink)
}

/// A like just taken away, as the notice that offers its undo names it.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Unliked {
    /// The number the unlike is undone by.
    removal: u64,
    title: String,
}

/// Gives nothing when the song was not liked.
fn unlike_and_notify(
    handle: &LibraryHandle,
    id: Uuid,
    sink: &impl EventSink,
) -> Result<Option<Unliked>, IpcError> {
    let library = handle.library()?;
    let change = library.unlike(id)?;
    announce_like(handle, change, sink)?;
    let Some(removal) = change.removal else {
        return Ok(None);
    };
    let title = library.track(id)?.map(|track| track.title);
    Ok(title.map(|title| Unliked { removal, title }))
}

/// An unlike already undone, or replaced by a newer one, says nothing.
fn undo_unlike_and_notify(
    handle: &LibraryHandle,
    removal: u64,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    match handle.library()?.undo_unlike(removal)? {
        Some(change) => announce_like(handle, change, sink),
        None => Ok(()),
    }
}

/// The song a command is about: the one the caller already holds, or the one
/// the library keeps under that id.
pub(super) fn find_track(
    handle: &LibraryHandle,
    known: Option<Track>,
    id: Uuid,
) -> Result<Track, IpcError> {
    match known {
        Some(track) => Ok(track),
        None => Ok(handle
            .library()?
            .track(id)?
            .ok_or(PlayerError::UnknownTrack { id })?),
    }
}

#[tauri::command]
pub async fn get_library_summary(
    library: State<'_, LibraryHandle>,
) -> Result<LibrarySummary, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.summary())).await
}

/// Likes a song from the results on show, the catalog, what plays now, or what
/// the library already holds.
#[tauri::command]
pub async fn like_track<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    track_id: Uuid,
) -> Result<(), IpcError> {
    // The app's lock is released before the player's is taken.
    let known = lock(&state).acted_on(track_id);
    let known = known.or_else(|| player.current_track().filter(|track| track.id == track_id));
    let handle = library.inner().clone();
    blocking(move || {
        let track = find_track(&handle, known, track_id)?;
        like_and_notify(&handle, &track, &app)
    })
    .await
}

#[tauri::command]
pub async fn unlike_track<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    track_id: Uuid,
) -> Result<Option<Unliked>, IpcError> {
    let handle = library.inner().clone();
    blocking(move || unlike_and_notify(&handle, track_id, &app)).await
}

/// Puts the like of the latest unlike back.
#[tauri::command]
pub async fn undo_unlike<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    removal: u64,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    blocking(move || undo_unlike_and_notify(&handle, removal, &app)).await
}

/// Which of the songs shown are liked.
#[tauri::command]
pub async fn get_liked_ids(
    library: State<'_, LibraryHandle>,
    track_ids: Vec<Uuid>,
) -> Result<Vec<Uuid>, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.library()?.liked_among(&track_ids)?)).await
}

/// The visible window of the liked songs. The rest stay in the database.
#[tauri::command]
pub async fn get_liked_slice(
    library: State<'_, LibraryHandle>,
    offset: usize,
    limit: usize,
) -> Result<TrackSlice, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.library()?.liked_slice(offset, limit)?)).await
}

/// The artists of the songs kept, asked for while the library panel shows them.
#[tauri::command]
pub async fn get_library_artists(
    library: State<'_, LibraryHandle>,
) -> Result<Vec<LibraryArtist>, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.library()?.artists()?)).await
}

/// The visible window of the songs played, the latest first.
#[tauri::command]
pub async fn get_recent_slice(
    library: State<'_, LibraryHandle>,
    offset: usize,
    limit: usize,
) -> Result<TrackSlice, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.library()?.recent_slice(offset, limit)?)).await
}

/// Aggregated cross-service listening stats for the requested time window.
#[tauri::command]
pub async fn get_listening_stats(
    library: State<'_, LibraryHandle>,
    range: StatsRange,
) -> Result<ListeningStats, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.library()?.listening_stats(range)?)).await
}

/// A list of the library that plays through the Queue.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PlayList {
    Playlist {
        id: String,
    },
    Liked,
    Recent,
    /// The songs imported from Spotify.
    Spotify,
    /// The songs imported from the SoundCloud likes.
    Soundcloud,
    /// The songs imported from the YouTube Music liked songs.
    Youtube,
    /// One of Home's recommendation rows, by the songs it shows. Rust builds
    /// those anew for each visit, so the row says what it holds.
    Row {
        ids: Vec<Uuid>,
    },
}

/// The songs of `list` by id, in the order the UI shows them. With `playback`,
/// the playback account is connected, so songs waiting for a match play too.
fn list_ids(
    handle: &LibraryHandle,
    list: &PlayList,
    playback: bool,
) -> Result<Vec<Uuid>, IpcError> {
    let library = handle.library()?;
    Ok(match list {
        PlayList::Playlist { id } => library.playlist_track_ids(id)?,
        PlayList::Liked => library.liked_list()?,
        PlayList::Recent => library.recent_list()?,
        PlayList::Spotify => library.spotify_queue(playback)?,
        PlayList::Soundcloud => library.soundcloud_list()?,
        PlayList::Youtube => library.youtube_list()?,
        PlayList::Row { ids } => ids.iter().take(HOME_SONGS).copied().collect(),
    })
}

/// Where in `ids` playing starts: at `position` when that is the song pressed,
/// else where the song now is, as the list may have changed since it was drawn.
fn start_of(ids: &[Uuid], position: usize, track: Uuid) -> Result<usize, IpcError> {
    if ids.get(position) == Some(&track) {
        return Ok(position);
    }
    ids.iter()
        .position(|id| *id == track)
        .ok_or(IpcError::Player(PlayerError::UnknownTrack { id: track }))
}

/// Queues the whole list and plays from the song pressed, from `source` if its
/// badge was. Only ids are read; the rows reach the UI a window at a time.
#[tauri::command]
pub async fn play_list<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    player: State<'_, PlayerHandle>,
    list: PlayList,
    position: usize,
    track_id: Uuid,
    source: Option<SourceKind>,
) -> Result<(), IpcError> {
    // Claimed before anything is awaited, so presses keep their order.
    let press = player.claim_press();
    let handle = library.inner().clone();
    let playback = spotify_player::connected(&app);
    let (ids, start) = blocking(move || {
        let ids = list_ids(&handle, &list, playback)?;
        let start = start_of(&ids, position, track_id)?;
        if let PlayList::Playlist { id } = &list {
            handle.library()?.mark_playlist_played(id)?;
        }
        Ok((ids, start))
    })
    .await?;
    player.if_latest(&app, press, |p| p.play_list_from(ids, start, source))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::RecordingSink;
    use super::*;
    use crate::catalog::SourceRef;
    use crate::library::testing::{library_at, song};
    use crate::library::{Match, MatchScores};

    fn handle() -> LibraryHandle {
        let dir = tempfile::tempdir().unwrap().keep();
        let (library, _) = library_at(&dir.join("lumen.db"));
        LibraryHandle::available(Arc::new(library), None)
    }

    #[test]
    fn a_picked_source_is_read_as_the_ui_writes_it() {
        for (text, kind) in [
            (r#""youtube""#, SourceKind::YouTube),
            (r#""soundcloud""#, SourceKind::SoundCloud),
            (r#""spotify""#, SourceKind::Spotify),
        ] {
            assert_eq!(serde_json::from_str::<SourceKind>(text).unwrap(), kind);
        }
    }

    #[test]
    fn a_home_row_plays_the_songs_it_shows_a_row_at_most() {
        let handle = handle();
        let ids: Vec<Uuid> = (1..=(HOME_SONGS as u128 + 5))
            .map(Uuid::from_u128)
            .collect();
        let row: PlayList = serde_json::from_value(json!({ "kind": "row", "ids": ids })).unwrap();

        let queued = list_ids(&handle, &row, false).unwrap();

        assert_eq!(queued, ids[..HOME_SONGS]);
        assert_eq!(start_of(&queued, 2, ids[2]).unwrap(), 2);
    }

    #[test]
    fn a_list_run_opens_a_throwaway_library_and_leaves_the_users_alone() {
        let data = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let user = data.path().join(FILE_NAME);
        let (mine, _) = library_at(&user);
        mine.like(&song(1)).unwrap();
        mine.create_playlist("Mine").unwrap();
        drop(mine);
        let before = std::fs::read(&user).unwrap();
        // A throwaway left by an earlier run does not carry over.
        let leftover = library_path(true, data.path(), temp.path());
        let (stale, _) = library_at(&leftover);
        stale.create_playlist("Stale").unwrap();
        drop(stale);

        let library = open_library(true, false, data.path(), temp.path()).unwrap();

        assert!(leftover.starts_with(temp.path()));
        assert_ne!(leftover, user);
        let names: Vec<String> = library
            .playlists()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["The long haul"]);
        let long = library.playlist(LONG_PLAYLIST_ID).unwrap();
        assert_eq!(long.track_count, 5_000);
        drop(library);
        assert_eq!(std::fs::read(&user).unwrap(), before);
        assert_eq!(library_path(false, data.path(), temp.path()), user);
    }

    #[test]
    fn the_sample_songs_of_a_list_run_are_never_matched() {
        let data = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();

        let library = open_library(true, false, data.path(), temp.path()).unwrap();

        assert_eq!(library.next_to_match().unwrap(), None);
    }

    #[test]
    fn a_kept_list_run_opens_the_throwaway_library_as_it_was_left() {
        let data = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let first = open_library(true, false, data.path(), temp.path()).unwrap();
        first.create_playlist("Added").unwrap();
        first.delete_playlist(LONG_PLAYLIST_ID).unwrap();
        drop(first);

        let library = open_library(true, true, data.path(), temp.path()).unwrap();

        let names: Vec<String> = library
            .playlists()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["Added"]);
        assert!(!data.path().join(FILE_NAME).exists());
    }

    #[test]
    fn a_kept_list_run_with_nothing_kept_starts_from_the_samples() {
        let data = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();

        let library = open_library(true, true, data.path(), temp.path()).unwrap();

        assert!(library.has_playlist(LONG_PLAYLIST_ID).unwrap());
    }

    #[test]
    fn a_normal_run_opens_the_users_library_with_no_sample_playlist() {
        let data = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir().unwrap();

        let library = open_library(false, false, data.path(), temp.path()).unwrap();

        assert!(library.playlists().unwrap().is_empty());
        assert!(data.path().join(FILE_NAME).exists());
        assert!(std::fs::read_dir(temp.path()).unwrap().next().is_none());
    }

    #[test]
    fn library_commands_wait_on_a_thread_of_their_own() {
        let here = std::thread::current().id();

        let there = tauri::async_runtime::block_on(blocking(|| Ok(std::thread::current().id())));

        assert_ne!(there.unwrap(), here);
    }

    #[test]
    fn a_failure_on_the_blocking_thread_reaches_the_caller() {
        let result: Result<(), IpcError> = tauri::async_runtime::block_on(blocking(|| {
            Err(IpcError::LibraryUnavailable(String::new()))
        }));

        assert!(matches!(result, Err(IpcError::LibraryUnavailable(_))));
    }

    #[test]
    fn a_like_is_announced_once_with_the_new_count() {
        let handle = handle();
        let sink = RecordingSink::default();

        like_and_notify(&handle, &song(1), &sink).unwrap();
        like_and_notify(&handle, &song(1), &sink).unwrap();

        assert_eq!(
            *sink.likes.borrow(),
            [LikesChanged {
                revision: 1,
                track_id: song(1).id,
                liked: true,
                liked_count: 1
            }]
        );
    }

    #[test]
    fn an_unlike_names_the_song_and_its_undo_is_announced_once() {
        let handle = handle();
        let sink = RecordingSink::default();
        like_and_notify(&handle, &song(1), &sink).unwrap();
        let unliked = unlike_and_notify(&handle, song(1).id, &sink)
            .unwrap()
            .expect("unliked");
        assert_eq!(unliked.title, "Song 1");

        undo_unlike_and_notify(&handle, unliked.removal, &sink).unwrap();
        undo_unlike_and_notify(&handle, unliked.removal, &sink).unwrap();

        let likes = sink.likes.borrow();
        assert_eq!(likes.len(), 3);
        assert_eq!((likes[2].liked, likes[2].liked_count), (true, 1));
        assert_eq!(unlike_and_notify(&handle, song(2).id, &sink).unwrap(), None);
    }

    #[test]
    fn an_unlike_is_announced_and_unliking_what_is_not_liked_is_quiet() {
        let handle = handle();
        let sink = RecordingSink::default();
        like_and_notify(&handle, &song(1), &sink).unwrap();

        unlike_and_notify(&handle, song(1).id, &sink).unwrap();
        unlike_and_notify(&handle, song(1).id, &sink).unwrap();
        unlike_and_notify(&handle, song(2).id, &sink).unwrap();

        let likes = sink.likes.borrow();
        assert_eq!(likes.len(), 2);
        assert_eq!(
            likes[1],
            LikesChanged {
                revision: 2,
                track_id: song(1).id,
                liked: false,
                liked_count: 0
            }
        );
    }

    #[test]
    fn a_new_play_is_announced_with_how_many_songs_were_played() {
        let handle = handle();
        let sink = RecordingSink::default();

        announce_history(&handle, HistoryChange { played_count: 4 }, &sink).unwrap();

        assert_eq!(
            *sink.histories.borrow(),
            [HistoryChanged {
                revision: 1,
                played_count: 4
            }]
        );
    }

    #[test]
    fn a_library_that_cannot_be_used_says_why_and_changes_nothing() {
        let handle = LibraryHandle::unavailable("the library was made by a newer Lumen".to_owned());
        let sink = RecordingSink::default();

        let error = like_and_notify(&handle, &song(1), &sink).expect_err("no library");

        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!("the library was made by a newer Lumen")
        );
        assert!(sink.likes.borrow().is_empty());
        assert_eq!(
            handle.summary().problem.as_deref(),
            Some("the library was made by a newer Lumen")
        );
    }

    #[test]
    fn the_summary_counts_what_is_kept() {
        let handle = handle();
        let sink = RecordingSink::default();
        like_and_notify(&handle, &song(1), &sink).unwrap();

        assert_eq!(
            handle.summary(),
            LibrarySummary {
                revision: 1,
                liked_count: 1,
                played_count: 0,
                problem: None
            }
        );
    }

    #[test]
    fn each_list_hands_over_its_songs_by_id_in_the_order_shown() {
        let handle = handle();
        let sink = RecordingSink::default();
        let library = handle.library().unwrap();
        let mix = library.create_playlist("Mix").unwrap();
        for n in [2, 1, 2] {
            library.add_to_playlist(&mix.id, &song(n)).unwrap();
        }
        like_and_notify(&handle, &song(3), &sink).unwrap();
        like_and_notify(&handle, &song(1), &sink).unwrap();
        library.begin_play(1, &song(2), 10).unwrap();
        library.begin_play(2, &song(3), 20).unwrap();
        let ids = |list: PlayList| list_ids(&handle, &list, false).unwrap();

        assert_eq!(
            ids(PlayList::Playlist { id: mix.id }),
            [song(2).id, song(1).id, song(2).id]
        );
        assert_eq!(ids(PlayList::Liked), [song(1).id, song(3).id]);
        assert_eq!(ids(PlayList::Recent), [song(3).id, song(2).id]);
        let unknown = PlayList::Playlist {
            id: "nope".to_owned(),
        };
        let gone = list_ids(&handle, &unknown, false);
        assert!(matches!(gone, Err(IpcError::Library(_))));
    }

    #[test]
    fn the_imported_list_queues_the_songs_that_have_had_their_turn() {
        let handle = handle();
        let library = handle.library().unwrap();
        let imported = |n| Track {
            sources: vec![SourceRef {
                kind: SourceKind::Spotify,
                id: format!("spotify{n:015}"),
            }],
            ..song(n)
        };
        let import = library.begin_spotify_import().unwrap();
        let page = [(0, imported(1)), (1, imported(2)), (2, imported(3))];
        library.store_spotify_page(&page, import).unwrap();
        library
            .give_up_matching(&imported(1).sources[0].id)
            .unwrap();
        library
            .keep_match(&Match {
                from: imported(3).sources.remove(0),
                to: song(3).sources.remove(0),
                scores: MatchScores {
                    artist: 100.0,
                    title: 100.0,
                    duration: 100.0,
                    overall: 100.0,
                },
            })
            .unwrap();

        let ids = list_ids(&handle, &PlayList::Spotify, false).unwrap();

        // Song 2 still waits.
        assert_eq!(ids, [song(1).id, song(3).id]);
        // With the playback account connected, it can be played too.
        let ids = list_ids(&handle, &PlayList::Spotify, true).unwrap();
        assert_eq!(ids, [song(1).id, song(2).id, song(3).id]);
    }

    #[test]
    fn a_list_starts_at_the_row_pressed_or_where_its_song_has_moved_to() {
        let ids = [song(1).id, song(2).id, song(1).id, song(3).id];

        assert_eq!(start_of(&ids, 2, song(1).id).unwrap(), 2);
        // The list changed since the row was drawn.
        assert_eq!(start_of(&ids, 0, song(3).id).unwrap(), 3);
        assert_eq!(start_of(&ids, 9, song(2).id).unwrap(), 1);
        let gone = start_of(&ids, 1, song(9).id).expect_err("not in the list");
        assert_eq!(
            serde_json::to_value(&gone).unwrap(),
            json!(format!("no track has the id {}", song(9).id))
        );
    }

    #[test]
    fn a_list_of_the_ui_names_its_kind() {
        let read = |text: &str| serde_json::from_str::<PlayList>(text).unwrap();

        assert_eq!(read(r#"{"kind":"liked"}"#), PlayList::Liked);
        assert_eq!(read(r#"{"kind":"recent"}"#), PlayList::Recent);
        assert_eq!(read(r#"{"kind":"spotify"}"#), PlayList::Spotify);
        assert_eq!(read(r#"{"kind":"soundcloud"}"#), PlayList::Soundcloud);
        assert_eq!(read(r#"{"kind":"youtube"}"#), PlayList::Youtube);
        assert_eq!(
            read(r#"{"kind":"playlist","id":"p1"}"#),
            PlayList::Playlist {
                id: "p1".to_owned()
            }
        );
    }

    #[test]
    fn like_events_serialize_for_the_ui() {
        let event = LikesChanged {
            revision: 2,
            track_id: Uuid::from_u128(7),
            liked: true,
            liked_count: 3,
        };

        assert_eq!(
            serde_json::to_value(event).unwrap(),
            json!({
                "revision": 2,
                "trackId": "00000000-0000-0000-0000-000000000007",
                "liked": true,
                "likedCount": 3
            })
        );
        assert_eq!(
            serde_json::to_value(HistoryChanged {
                revision: 5,
                played_count: 9
            })
            .unwrap(),
            json!({ "revision": 5, "playedCount": 9 })
        );
    }
}
