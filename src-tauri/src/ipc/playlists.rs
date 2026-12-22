//! Local playlists: commands in, events out. The rules live in `library`.

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime, State};
use uuid::Uuid;

use super::blocking;
use super::library::{LibraryHandle, find_track};
use super::matching;
use super::player::PlayerHandle;
use super::soundcloud::SoundCloudHandle;
use super::spotify::{self, SpotifyHandle};
use super::youtube_import::YoutubeImportHandle;
use super::{EventSink, IpcError, SharedState, lock};
use crate::catalog::SourceKind;
use crate::catalog::{FoundSlice, Track, TrackSlice};
use crate::library::{IgnoredPlaylist, PlaylistSummary};
use crate::sources::youtube::in_background;
use crate::state::Route;

/// Event sent after a playlist is made, renamed, removed or changed. Mirrored
/// in `src/lib/ipc.ts`.
pub const PLAYLISTS_CHANGED: &str = "playlists-changed";

/// Every playlist as it stands, and which one just changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistsChanged {
    /// Rises with every library event, so an older one can be dropped.
    pub revision: u64,
    pub playlists: Vec<PlaylistSummary>,
    /// The playlist whose name or entries changed, if one did.
    pub changed: Option<String>,
}

impl LibraryHandle {
    /// The playlists now, or none if the library cannot be used. The reason is
    /// told by the library summary.
    fn playlists_view(&self, changed: Option<String>) -> PlaylistsChanged {
        let playlists = self
            .library()
            .and_then(|library| Ok(library.playlists()?))
            .unwrap_or_default();
        PlaylistsChanged {
            revision: self.current_revision(),
            playlists,
            changed,
        }
    }
}

pub(super) fn announce(
    handle: &LibraryHandle,
    changed: &str,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    let revision = handle.next_revision();
    let view = PlaylistsChanged {
        revision,
        ..handle.playlists_view(Some(changed.to_owned()))
    };
    sink.playlists_changed(&view)
}

fn create_and_notify(
    handle: &LibraryHandle,
    name: &str,
    sink: &impl EventSink,
) -> Result<PlaylistSummary, IpcError> {
    let made = handle.library()?.create_playlist(name)?;
    announce(handle, &made.id, sink)?;
    Ok(made)
}

/// Makes a playlist of the current song and what comes after it. The player is
/// asked once and let go of before the library is written.
fn save_queue_and_notify(
    handle: &LibraryHandle,
    player: &PlayerHandle,
    name: &str,
    sink: &impl EventSink,
) -> Result<PlaylistSummary, IpcError> {
    let (alone, ids) = player.songs_ahead();
    let made = handle
        .library()?
        .create_playlist_of(name, alone.as_ref(), &ids)?;
    announce(handle, &made.id, sink)?;
    Ok(made)
}

fn rename_and_notify(
    handle: &LibraryHandle,
    id: &str,
    name: &str,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    handle.library()?.rename_playlist(id, name)?;
    announce(handle, id, sink)
}

/// Removes a playlist. If its page is open, the app moves to the Library.
fn delete_and_notify(
    handle: &LibraryHandle,
    state: &SharedState,
    id: &str,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    handle.library()?.delete_playlist(id)?;
    announce(handle, id, sink)?;
    let left = lock(state).leave_playlist(id);
    if let Some(navigation) = left {
        sink.navigation_changed(&navigation)?;
    }
    Ok(())
}

fn add_and_notify(
    handle: &LibraryHandle,
    id: &str,
    track: &Track,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    handle.library()?.add_to_playlist(id, track)?;
    announce(handle, id, sink)
}

/// A removal the list has moved on from changes nothing and says nothing.
/// Gives the number the removal is undone by.
fn remove_and_notify(
    handle: &LibraryHandle,
    id: &str,
    position: usize,
    track_id: Uuid,
    sink: &impl EventSink,
) -> Result<Option<u64>, IpcError> {
    let removal = handle
        .library()?
        .remove_from_playlist(id, position, track_id)?;
    if removal.is_some() {
        announce(handle, id, sink)?;
    }
    Ok(removal)
}

/// A removal already undone, or replaced by a newer one, says nothing.
fn undo_and_notify(
    handle: &LibraryHandle,
    removal: u64,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    if let Some(id) = handle.library()?.undo_removal(removal)? {
        announce(handle, &id, sink)?;
    }
    Ok(())
}

/// Hides a playlist, or shows it again. A playlist hidden while its page is open
/// leaves that page for the Library.
fn hide_and_notify(
    handle: &LibraryHandle,
    state: &SharedState,
    id: &str,
    hidden: bool,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    handle.library()?.set_playlist_hidden(id, hidden)?;
    announce(handle, id, sink)?;
    if hidden {
        let left = lock(state).leave_playlist(id);
        if let Some(navigation) = left {
            sink.navigation_changed(&navigation)?;
        }
    }
    Ok(())
}

/// A move the list has moved on from changes nothing and says nothing.
fn move_and_notify(
    handle: &LibraryHandle,
    id: &str,
    from: usize,
    to: usize,
    track_id: Uuid,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    if handle
        .library()?
        .move_playlist_entry(id, from, to, track_id)?
    {
        announce(handle, id, sink)?;
    }
    Ok(())
}

/// Opens a playlist page. The library says whether the playlist exists.
pub(super) fn open_and_notify(
    handle: &LibraryHandle,
    state: &SharedState,
    id: &str,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    if !handle.library()?.has_playlist(id)? {
        return Err(crate::library::LibraryError::NoPlaylist { id: id.to_owned() }.into());
    }
    let changed = lock(state).navigate_known(Route::Playlist { id: id.to_owned() });
    if let Some(navigation) = changed {
        sink.navigation_changed(&navigation)?;
    }
    Ok(())
}

/// What pulling the new songs of an imported playlist did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullPlaylistResult {
    /// How many songs were new here and went to the end of the playlist.
    pub added: usize,
    /// Spotify has to be signed in again first: its login window is open, and
    /// the playlist is pulled as soon as the user is in.
    pub signing_in: bool,
}

const NOT_IMPORTED: &str = "only a playlist imported from a service can pull new songs";
const NO_SERVICE: &str = "there is no library to import into";

/// Reads one imported playlist again at its service, through that service's
/// paced client, and adds only the songs it does not hold. Nothing is ever
/// taken out. The sidebar and the open page follow the playlists event.
#[tauri::command]
pub async fn pull_playlist_updates<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    youtube: State<'_, YoutubeImportHandle>,
    soundcloud: State<'_, SoundCloudHandle>,
    spotify: State<'_, SpotifyHandle>,
    id: String,
) -> Result<PullPlaylistResult, IpcError> {
    let handle = library.inner().clone();
    let asked = id.clone();
    let (kind, before) = blocking(move || {
        let library = handle.library()?;
        let imported = library
            .imported_playlist(&asked)?
            .ok_or_else(|| IpcError::Pull(NOT_IMPORTED.to_owned()))?;
        Ok((imported.kind, library.playlist_entry_count(&asked)?))
    })
    .await?;
    let missing = || IpcError::Pull(NO_SERVICE.to_owned());
    let pulled = match kind {
        SourceKind::YouTube => {
            let import = youtube.shared().ok_or_else(missing)?;
            in_background(import.pull_playlist(&id)).await
        }
        SourceKind::SoundCloud => {
            let import = soundcloud.shared_import().ok_or_else(missing)?;
            in_background(import.pull_playlist(&id)).await
        }
        SourceKind::Spotify => {
            let service = spotify.shared().ok_or_else(missing)?;
            // Spotify forgets its sign-in when no work is left: ask for it.
            if service.needs_login_to_update() {
                spotify::sign_in_to_pull(app, spotify.inner(), service, &id)?;
                return Ok(PullPlaylistResult {
                    added: 0,
                    signing_in: true,
                });
            }
            // The user asking is what ends a pause.
            service.resume();
            // What the pull adds is matched at once.
            matching::end_launch_wait(&app);
            in_background(service.pull_playlist(&id)).await
        }
    };
    pulled.map_err(IpcError::Pull)?;
    let handle = library.inner().clone();
    let after = blocking(move || Ok(handle.library()?.playlist_entry_count(&id)?)).await?;
    Ok(PullPlaylistResult {
        added: after.saturating_sub(before),
        signing_in: false,
    })
}

/// Every playlist, to start from.
#[tauri::command]
pub async fn get_playlists(
    library: State<'_, LibraryHandle>,
) -> Result<PlaylistsChanged, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.playlists_view(None))).await
}

/// The visible window of a playlist. The rest stays in the database.
#[tauri::command]
pub async fn get_playlist_slice(
    library: State<'_, LibraryHandle>,
    id: String,
    offset: usize,
    limit: usize,
) -> Result<TrackSlice, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.library()?.playlist_slice(&id, offset, limit)?)).await
}

/// The visible window of the songs the playlist page's filter box leaves.
#[tauri::command]
pub async fn find_in_playlist(
    library: State<'_, LibraryHandle>,
    id: String,
    text: String,
    offset: usize,
    limit: usize,
) -> Result<FoundSlice, IpcError> {
    let handle = library.inner().clone();
    blocking(move || {
        Ok(handle
            .library()?
            .find_in_playlist(&id, &text, offset, limit)?)
    })
    .await
}

#[tauri::command]
pub async fn create_playlist<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    name: String,
) -> Result<PlaylistSummary, IpcError> {
    let handle = library.inner().clone();
    blocking(move || create_and_notify(&handle, &name, &app)).await
}

/// Saves what plays and what comes next as a playlist. The songs are taken from
/// the player here: the UI holds only the rows it shows.
#[tauri::command]
pub async fn save_queue_as_playlist<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    player: State<'_, PlayerHandle>,
    name: String,
) -> Result<PlaylistSummary, IpcError> {
    let handle = library.inner().clone();
    let player = player.inner().clone();
    blocking(move || save_queue_and_notify(&handle, &player, &name, &app)).await
}

#[tauri::command]
pub async fn rename_playlist<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    id: String,
    name: String,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    blocking(move || rename_and_notify(&handle, &id, &name, &app)).await
}

#[tauri::command]
pub async fn delete_playlist<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    id: String,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    blocking(move || {
        let state = app.state::<SharedState>();
        delete_and_notify(&handle, &state, &id, &app)
    })
    .await
}

/// Puts a song from the results on show, the library or what plays now at the
/// end of a playlist. Adding it again makes a second entry.
#[tauri::command]
pub async fn add_to_playlist<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    id: String,
    track_id: Uuid,
) -> Result<(), IpcError> {
    // The app's lock is released before the player's is taken.
    let known = lock(&state).acted_on(track_id);
    let known = known.or_else(|| player.current_track().filter(|track| track.id == track_id));
    let handle = library.inner().clone();
    blocking(move || {
        let track = find_track(&handle, known, track_id)?;
        add_and_notify(&handle, &id, &track, &app)
    })
    .await
}

/// Takes the entry at `position` out, if it still holds `track_id`. Gives the
/// number to undo it by, if something was taken out.
#[tauri::command]
pub async fn remove_from_playlist<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    id: String,
    position: usize,
    track_id: Uuid,
) -> Result<Option<u64>, IpcError> {
    let handle = library.inner().clone();
    blocking(move || remove_and_notify(&handle, &id, position, track_id, &app)).await
}

/// Puts the entry of the latest removal back.
#[tauri::command]
pub async fn undo_playlist_removal<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    removal: u64,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    blocking(move || undo_and_notify(&handle, removal, &app)).await
}

/// Moves the entry at `from` to the place `to`, if it still holds `track_id`.
#[tauri::command]
pub async fn move_playlist_entry<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    id: String,
    from: usize,
    to: usize,
    track_id: Uuid,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    blocking(move || move_and_notify(&handle, &id, from, to, track_id, &app)).await
}

/// Hides a playlist from the sidebar, the Library, Home and Discover, or shows
/// it again.
#[tauri::command]
pub async fn set_playlist_hidden<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    id: String,
    hidden: bool,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    blocking(move || {
        let state = app.state::<SharedState>();
        hide_and_notify(&handle, &state, &id, hidden, &app)
    })
    .await
}

/// The playlists the user hid, for Settings to restore.
#[tauri::command]
pub async fn get_hidden_playlists(
    library: State<'_, LibraryHandle>,
) -> Result<Vec<PlaylistSummary>, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.library()?.hidden_playlists()?)).await
}

/// The imported playlists the user deleted, for Settings to restore.
#[tauri::command]
pub async fn get_ignored_playlists(
    library: State<'_, LibraryHandle>,
) -> Result<Vec<IgnoredPlaylist>, IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.library()?.ignored_playlists()?)).await
}

/// Lets updates import a deleted playlist again. It comes back with the next
/// update of its service.
#[tauri::command]
pub async fn unignore_playlist(
    library: State<'_, LibraryHandle>,
    kind: SourceKind,
    remote_id: String,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    blocking(move || {
        handle.library()?.unignore_playlist(kind, &remote_id)?;
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::super::tests::RecordingSink;
    use super::*;
    use crate::library::testing::{library_at, song};

    fn handle() -> LibraryHandle {
        let dir = tempfile::tempdir().unwrap().keep();
        let (library, _) = library_at(&dir.join("lumen.db"));
        LibraryHandle::available(Arc::new(library), None)
    }

    fn names(change: &PlaylistsChanged) -> Vec<(&str, usize)> {
        change
            .playlists
            .iter()
            .map(|p| (p.name.as_str(), p.track_count))
            .collect()
    }

    #[test]
    fn every_change_announces_the_playlists_as_they_now_stand() {
        let handle = handle();
        let sink = RecordingSink::default();

        let made = create_and_notify(&handle, " Night shift ", &sink).unwrap();
        add_and_notify(&handle, &made.id, &song(1), &sink).unwrap();
        add_and_notify(&handle, &made.id, &song(1), &sink).unwrap();
        rename_and_notify(&handle, &made.id, "Late", &sink).unwrap();
        remove_and_notify(&handle, &made.id, 0, song(1).id, &sink).unwrap();

        let events = sink.playlists.borrow();
        let revisions: Vec<u64> = events.iter().map(|e| e.revision).collect();
        assert_eq!(revisions, [1, 2, 3, 4, 5]);
        assert!(
            events
                .iter()
                .all(|e| e.changed.as_deref() == Some(made.id.as_str()))
        );
        assert_eq!(names(&events[0]), [("Night shift", 0)]);
        assert_eq!(names(&events[2]), [("Night shift", 2)]);
        assert_eq!(names(&events[4]), [("Late", 1)]);
    }

    #[test]
    fn saving_the_queue_keeps_what_is_ahead_and_leaves_the_queue_alone() {
        let handle = handle();
        let sink = RecordingSink::default();
        for n in 1..=3 {
            handle.library().unwrap().keep(&song(n)).unwrap();
        }
        let player = PlayerHandle::with_tracks(
            Box::new(crate::audio::FakeEngine::default()),
            Box::new(crate::audio::FakeTracks::of(3)),
        );
        let ids = crate::audio::FakeTracks::ids(3);
        player.play_list(&sink, ids.clone(), 1, None).unwrap();
        let before = player.state();

        let made = save_queue_and_notify(&handle, &player, "Tonight", &sink).unwrap();

        assert_eq!(made.track_count, 2);
        let slice = handle
            .library()
            .unwrap()
            .playlist_slice(&made.id, 0, 5)
            .unwrap();
        let saved: Vec<Uuid> = slice.tracks.iter().map(|row| row.id).collect();
        assert_eq!(saved, ids[1..]);
        assert_eq!(player.state().queue_revision, before.queue_revision);
        let events = sink.playlists.borrow();
        assert_eq!(events.last().unwrap().changed, Some(made.id.clone()));
        assert_eq!(names(events.last().unwrap()), [("Tonight", 2)]);
    }

    #[test]
    fn hiding_the_open_playlist_moves_to_the_library_and_showing_it_does_not() {
        let handle = handle();
        let sink = RecordingSink::default();
        let state = SharedState::default();
        let made = create_and_notify(&handle, "Mix", &sink).unwrap();
        open_and_notify(&handle, &state, &made.id, &sink).unwrap();

        hide_and_notify(&handle, &state, &made.id, true, &sink).unwrap();

        let navigations = sink.navigations.borrow();
        assert_eq!(navigations.len(), 2);
        assert_eq!(navigations[1].route, Route::Library);
        drop(navigations);
        assert!(sink.playlists.borrow().last().unwrap().playlists.is_empty());
        hide_and_notify(&handle, &state, &made.id, false, &sink).unwrap();
        assert_eq!(sink.navigations.borrow().len(), 2);
        assert_eq!(sink.playlists.borrow().last().unwrap().playlists.len(), 1);
    }

    #[test]
    fn a_move_says_so_and_one_the_list_moved_on_from_says_nothing() {
        let handle = handle();
        let sink = RecordingSink::default();
        let made = create_and_notify(&handle, "Mix", &sink).unwrap();
        add_and_notify(&handle, &made.id, &song(1), &sink).unwrap();
        add_and_notify(&handle, &made.id, &song(2), &sink).unwrap();

        move_and_notify(&handle, &made.id, 0, 1, song(1).id, &sink).unwrap();
        move_and_notify(&handle, &made.id, 0, 1, song(1).id, &sink).unwrap();

        assert_eq!(sink.playlists.borrow().len(), 4);
        let slice = handle
            .library()
            .unwrap()
            .playlist_slice(&made.id, 0, 5)
            .unwrap();
        assert_eq!(slice.tracks[0].id, song(2).id);
    }

    #[test]
    fn a_removal_the_list_moved_on_from_says_nothing() {
        let handle = handle();
        let sink = RecordingSink::default();
        let made = create_and_notify(&handle, "Mix", &sink).unwrap();
        add_and_notify(&handle, &made.id, &song(1), &sink).unwrap();

        remove_and_notify(&handle, &made.id, 0, song(2).id, &sink).unwrap();
        remove_and_notify(&handle, &made.id, 9, song(1).id, &sink).unwrap();

        assert_eq!(sink.playlists.borrow().len(), 2);
        assert_eq!(
            handle
                .library()
                .unwrap()
                .playlist(&made.id)
                .unwrap()
                .track_count,
            1
        );
    }

    #[test]
    fn an_undo_announces_the_playlist_once() {
        let handle = handle();
        let sink = RecordingSink::default();
        let made = create_and_notify(&handle, "Mix", &sink).unwrap();
        add_and_notify(&handle, &made.id, &song(1), &sink).unwrap();
        let removal = remove_and_notify(&handle, &made.id, 0, song(1).id, &sink)
            .unwrap()
            .expect("removed");

        undo_and_notify(&handle, removal, &sink).unwrap();
        undo_and_notify(&handle, removal, &sink).unwrap();

        let events = sink.playlists.borrow();
        assert_eq!(events.len(), 4);
        assert_eq!(names(&events[3]), [("Mix", 1)]);
    }

    #[test]
    fn a_failed_change_announces_nothing_and_says_why() {
        let handle = handle();
        let sink = RecordingSink::default();

        let blank = create_and_notify(&handle, "  ", &sink).expect_err("blank");
        let missing = add_and_notify(&handle, "nope", &song(1), &sink).expect_err("missing");

        assert_eq!(
            serde_json::to_value(&blank).unwrap(),
            json!("a playlist needs a name")
        );
        assert_eq!(
            serde_json::to_value(&missing).unwrap(),
            json!("there is no playlist with the id “nope”")
        );
        assert!(sink.playlists.borrow().is_empty());
    }

    #[test]
    fn removing_the_open_playlist_moves_to_the_library() {
        let handle = handle();
        let sink = RecordingSink::default();
        let state = SharedState::default();
        let made = create_and_notify(&handle, "Mix", &sink).unwrap();
        open_and_notify(&handle, &state, &made.id, &sink).unwrap();
        let other = create_and_notify(&handle, "Other", &sink).unwrap();

        delete_and_notify(&handle, &state, &other.id, &sink).unwrap();
        assert_eq!(sink.navigations.borrow().len(), 1);
        delete_and_notify(&handle, &state, &made.id, &sink).unwrap();

        let navigations = sink.navigations.borrow();
        assert_eq!(navigations.len(), 2);
        assert_eq!(navigations[1].route, Route::Library);
        assert!(sink.playlists.borrow().last().unwrap().playlists.is_empty());
    }

    #[test]
    fn only_a_playlist_the_library_holds_can_be_opened() {
        let handle = handle();
        let sink = RecordingSink::default();
        let state = SharedState::default();
        let made = create_and_notify(&handle, "Mix", &sink).unwrap();

        let missing = open_and_notify(&handle, &state, "nope", &sink);
        open_and_notify(&handle, &state, &made.id, &sink).unwrap();

        assert!(missing.is_err());
        let navigations = sink.navigations.borrow();
        assert_eq!(navigations.len(), 1);
        assert_eq!(
            navigations[0].route,
            Route::Playlist {
                id: made.id.clone()
            }
        );
    }

    #[test]
    fn a_library_that_cannot_be_used_shows_no_playlists() {
        let handle = LibraryHandle::unavailable("the library was made by a newer Lumen".to_owned());

        let view = handle.playlists_view(None);

        assert!(view.playlists.is_empty());
        assert!(create_and_notify(&handle, "Mix", &RecordingSink::default()).is_err());
    }

    #[test]
    fn the_result_of_a_pull_serializes_for_the_ui() {
        let result = PullPlaylistResult {
            added: 3,
            signing_in: false,
        };

        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({ "added": 3, "signingIn": false })
        );
    }

    #[test]
    fn the_event_serializes_for_the_ui() {
        let event = PlaylistsChanged {
            revision: 4,
            playlists: vec![PlaylistSummary {
                id: "p1".to_owned(),
                name: "Mix".to_owned(),
                track_count: 2,
                duration_ms: 400_000,
                without_length: 0,
                cover_track: None,
                imported_from: None,
            }],
            changed: Some("p1".to_owned()),
        };

        assert_eq!(
            serde_json::to_value(event).unwrap(),
            json!({
                "revision": 4,
                "playlists": [{ "id": "p1", "name": "Mix", "trackCount": 2, "durationMs": 400000, "withoutLength": 0, "coverTrack": null, "importedFrom": null }],
                "changed": "p1"
            })
        );
    }
}
