//! The commands of the YouTube Music import and its event.

use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use super::account::AccountHandle;
use super::library::{self, LibraryHandle};
use super::{IpcError, MAIN_WINDOW, playlists};
use crate::catalog::TrackSlice;
use crate::secrets::WindowsStore;
use crate::sources::ImportStatus;
use crate::sources::youtube::{HttpTransport, Import, SystemClock, in_background};

/// Sent on every step of an import. Mirrored in `src/lib/ipc.ts`.
pub const YOUTUBE_IMPORT_CHANGED: &str = "youtube-import-changed";

pub(super) type Importer = Import<WindowsStore, HttpTransport, SystemClock>;

pub struct YoutubeImportHandle {
    /// There is none without a library to import into.
    import: Option<Arc<Importer>>,
}

impl YoutubeImportHandle {
    /// The import, if there is a library to import into.
    pub(super) fn shared(&self) -> Option<Arc<Importer>> {
        self.import.clone()
    }

    pub(super) fn import(&self) -> Result<&Arc<Importer>, IpcError> {
        let problem = || "there is no library to import into".to_owned();
        self.import
            .as_ref()
            .ok_or_else(|| IpcError::LibraryUnavailable(problem()))
    }
}

/// Needs the YouTube Music account and the library. Nothing is read until the
/// user asks, also for an unfinished import.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let account = Arc::clone(app.state::<AccountHandle>().youtube());
    let import = library::open_shared(app).map(|library| {
        let sink = app.clone();
        let written = app.clone();
        let import = Import::new(account, library, move |status| {
            // A failure means the window is gone: nobody is left to tell.
            let _ = sink.emit_to(MAIN_WINDOW, YOUTUBE_IMPORT_CHANGED, status);
        });
        Arc::new(import.on_playlist(move |id| {
            // The sidebar and an open page follow. As above, a failure means
            // there is no window left to tell.
            if let Some(library) = written.try_state::<LibraryHandle>() {
                let _ = playlists::announce(&library, id, &written);
            }
        }))
    });
    app.manage(YoutubeImportHandle { import });
}

#[tauri::command]
pub async fn get_youtube_import(
    handle: State<'_, YoutubeImportHandle>,
) -> Result<ImportStatus, IpcError> {
    Ok(handle.import()?.status())
}

/// Starts an import of the liked songs and playlists, or goes on with the
/// unfinished one. The outcome arrives as events.
#[tauri::command]
pub async fn import_from_youtube(handle: State<'_, YoutubeImportHandle>) -> Result<(), IpcError> {
    let import = Arc::clone(handle.import()?);
    tauri::async_runtime::spawn(in_background(async move { import.run().await }));
    Ok(())
}

/// Reads only what is new since the last import. The outcome arrives as events.
#[tauri::command]
pub async fn update_from_youtube(handle: State<'_, YoutubeImportHandle>) -> Result<(), IpcError> {
    let import = Arc::clone(handle.import()?);
    tauri::async_runtime::spawn(in_background(async move { import.update().await }));
    Ok(())
}

/// Gives up on the import. The sign-in stays.
#[tauri::command]
pub async fn cancel_youtube_import(handle: State<'_, YoutubeImportHandle>) -> Result<(), IpcError> {
    handle.import()?.cancel();
    Ok(())
}

/// The visible window of the imported liked songs.
#[tauri::command]
pub async fn get_youtube_slice(
    library: State<'_, LibraryHandle>,
    offset: usize,
    limit: usize,
) -> Result<TrackSlice, IpcError> {
    let handle = library.inner().clone();
    super::blocking(move || Ok(handle.library()?.youtube_slice(offset, limit)?)).await
}
