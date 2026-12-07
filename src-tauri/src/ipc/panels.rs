//! The side panels' widths, kept in the library's settings. The window is the
//! only one that changes them, so no event is sent.

use tauri::State;

use super::IpcError;
use super::library::{self, LibraryHandle};
use crate::library::PanelWidths;

#[tauri::command]
pub async fn get_panel_widths(library: State<'_, LibraryHandle>) -> Result<PanelWidths, IpcError> {
    let handle = library.inner().clone();
    library::blocking(move || Ok(handle.library()?.panel_widths()?)).await
}

/// Answers with the widths that were kept, which may differ from those asked.
#[tauri::command]
pub async fn set_panel_widths(
    library: State<'_, LibraryHandle>,
    widths: PanelWidths,
) -> Result<PanelWidths, IpcError> {
    let handle = library.inner().clone();
    library::blocking(move || Ok(handle.library()?.set_panel_widths(widths)?)).await
}
