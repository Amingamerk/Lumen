//! The icon in the Windows notification area. With it, closing the window keeps
//! Lumen running, so the music plays on; Quit in its menu ends Lumen. A switch
//! in Settings turns that off, and scripted runs (`--quit-on-close`) quit on
//! close as before.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Runtime, State, Window, WindowEvent};

use super::IpcError;
use super::blocking;
use super::library::LibraryHandle;
use super::switch::KeptSwitch;
use crate::audio::PlayerState;

/// The switch is kept in the library under this setting.
const SETTING: KeptSwitch = KeptSwitch("close_to_tray");
/// Given by `scripts/ram-run-ui.ps1`, which closes the window and waits for
/// Lumen to exit.
const QUIT_ON_CLOSE: &str = "--quit-on-close";
const TRAY_ID: &str = "lumen";
/// The tooltip when nothing plays.
const IDLE_TOOLTIP: &str = "Lumen";
/// The most characters Windows shows in a tray tooltip.
const TOOLTIP_MAX: usize = 127;
/// The mini player entry, while the window is normal and while it is the mini player.
const MINI_PLAYER_LABEL: &str = "Mini player";
const FULL_WINDOW_LABEL: &str = "Full window";

/// What the mini player entry says.
fn mini_player_label(on: bool) -> &'static str {
    if on {
        FULL_WINDOW_LABEL
    } else {
        MINI_PLAYER_LABEL
    }
}

/// The mini player entry of the menu, so its words can follow the window.
struct MiniPlayerEntry<R: Runtime>(MenuItem<R>);

/// What the close button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Hide the window; Lumen keeps running in the tray.
    Hide,
    /// Close the window, which ends Lumen.
    Quit,
}

/// Hides only when the user wants it, nothing scripted asked to quit, and the
/// tray icon is there to bring the window back.
fn close_action(keep_in_tray: bool, quit_on_close: bool, tray_shown: bool) -> CloseAction {
    if keep_in_tray && !quit_on_close && tray_shown {
        CloseAction::Hide
    } else {
        CloseAction::Quit
    }
}

/// Whether the launch asked to quit when the window closes.
pub fn wants_quit_on_close<I>(args: I) -> bool
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == QUIT_ON_CLOSE)
}

/// An entry of the tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuAction {
    Show,
    MiniPlayer,
    TogglePlay,
    Next,
    Previous,
    Quit,
}

impl MenuAction {
    const ALL: [Self; 6] = [
        Self::Show,
        Self::MiniPlayer,
        Self::TogglePlay,
        Self::Next,
        Self::Previous,
        Self::Quit,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::MiniPlayer => "mini-player",
            Self::TogglePlay => "toggle-play",
            Self::Next => "next",
            Self::Previous => "previous",
            Self::Quit => "quit",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Show => "Show Lumen",
            Self::MiniPlayer => MINI_PLAYER_LABEL,
            Self::TogglePlay => "Play / Pause",
            Self::Next => "Next",
            Self::Previous => "Previous",
            Self::Quit => "Quit Lumen",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.id() == id)
    }
}

/// The switch, and what the close button may do in this run.
#[derive(Clone)]
pub struct TrayHandle {
    enabled: Arc<AtomicBool>,
    quit_on_close: bool,
    shown: Arc<AtomicBool>,
}

impl TrayHandle {
    fn close_action(&self) -> CloseAction {
        close_action(
            self.enabled.load(Ordering::SeqCst),
            self.quit_on_close,
            self.shown.load(Ordering::SeqCst),
        )
    }
}

/// The tooltip as it was last set, so it is only set again when it changes.
struct Tooltip(Mutex<String>);

/// "Title - Artist, Artist" for the song that plays, "Lumen" for none, cut to
/// what Windows shows.
fn tooltip(current: Option<(&str, &[String])>) -> String {
    let text = match current {
        None => return IDLE_TOOLTIP.to_owned(),
        Some((title, [])) => title.to_owned(),
        Some((title, artists)) => format!("{title} - {}", artists.join(", ")),
    };
    if text.chars().count() <= TOOLTIP_MAX {
        return text;
    }
    let mut cut: String = text.chars().take(TOOLTIP_MAX - 1).collect();
    cut.push('\u{2026}');
    cut
}

/// Names the current song in the tray tooltip. Called with every player state,
/// it sets the tooltip only when its text differs. Pausing keeps the song's
/// name. Without an icon it does nothing.
pub fn playing_changed<R: Runtime>(app: &AppHandle<R>, state: &PlayerState) {
    let Some(shown) = app.try_state::<Tooltip>() else {
        return;
    };
    let text = tooltip(
        state
            .current
            .as_ref()
            .map(|now| (now.track.title.as_str(), now.track.artists.as_slice())),
    );
    let mut last = super::lock(&shown.0);
    if *last == text {
        return;
    }
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    // `set_tooltip` blocks on the main thread when called from another one, and
    // tray menu actions reach this function on the main thread. Queue the call
    // instead, still under the lock so updates stay in order.
    last.clone_from(&text);
    let queued = app.run_on_main_thread(move || {
        if let Err(error) = tray.set_tooltip(Some(text.as_str())) {
            tracing::warn!("could not set the tray tooltip: {error}");
        }
    });
    if let Err(error) = queued {
        tracing::warn!("could not queue the tray tooltip: {error}");
    }
}

/// Reads the switch and puts the icon in the tray. Without an icon the close
/// button quits, so a failure here never leaves Lumen out of reach.
pub fn start<R: Runtime>(app: &AppHandle<R>, quit_on_close: bool) {
    let library = super::library::open_shared(app);
    let handle = TrayHandle {
        enabled: Arc::new(AtomicBool::new(SETTING.enabled_in(library.as_deref()))),
        quit_on_close,
        shown: Arc::new(AtomicBool::new(false)),
    };
    match show_icon(app) {
        Ok(()) => handle.shown.store(true, Ordering::SeqCst),
        Err(error) => tracing::warn!("no tray icon, closing the window quits: {error}"),
    }
    app.manage(handle);
    app.manage(Tooltip(Mutex::new(IDLE_TOOLTIP.to_owned())));
    app.manage(super::hidden::MainWindowHidden::default());
}

fn show_icon<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let item = |action: MenuAction| {
        MenuItem::with_id(app, action.id(), action.label(), true, None::<&str>)
    };
    let mini_player = item(MenuAction::MiniPlayer)?;
    let menu = Menu::with_items(
        app,
        &[
            &item(MenuAction::Show)?,
            &mini_player,
            &PredefinedMenuItem::separator(app)?,
            &item(MenuAction::TogglePlay)?,
            &item(MenuAction::Next)?,
            &item(MenuAction::Previous)?,
            &PredefinedMenuItem::separator(app)?,
            &item(MenuAction::Quit)?,
        ],
    )?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(IDLE_TOOLTIP)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            if let Some(action) = MenuAction::from_id(event.id().as_ref()) {
                run(app, action);
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                super::focus_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    app.manage(MiniPlayerEntry(mini_player));
    Ok(())
}

/// Makes the mini player entry say what choosing it does now. Called on the
/// main thread, by the mini player's command and the menu.
pub fn mini_player_changed<R: Runtime>(app: &AppHandle<R>, on: bool) {
    if let Some(entry) = app.try_state::<MiniPlayerEntry<R>>()
        && let Err(error) = entry.0.set_text(mini_player_label(on))
    {
        tracing::warn!("could not name the mini player entry: {error}");
    }
}

fn run<R: Runtime>(app: &AppHandle<R>, action: MenuAction) {
    let result = match action {
        MenuAction::Show => {
            super::focus_main_window(app);
            Ok(())
        }
        MenuAction::MiniPlayer => super::mini::toggle(app).map(|_| ()),
        // The menu's thread is the window's: these run off it.
        MenuAction::TogglePlay | MenuAction::Next | MenuAction::Previous => {
            tauri::async_runtime::spawn(transport(app.clone(), action));
            Ok(())
        }
        MenuAction::Quit => {
            super::window_state::flush_main(app);
            app.exit(0);
            Ok(())
        }
    };
    if let Err(error) = result {
        tracing::warn!("tray {}: {error}", action.id());
    }
}

/// The player commands of the menu.
async fn transport<R: Runtime>(app: AppHandle<R>, action: MenuAction) {
    let (handle, player) = (app.clone(), app.state());
    let result = match action {
        MenuAction::TogglePlay => super::player::toggle_play(handle, player).await,
        MenuAction::Next => super::player::next_track(handle, player).await,
        MenuAction::Previous => super::player::previous_track(handle, player).await,
        _ => return,
    };
    if let Err(error) = result {
        tracing::warn!("tray {}: {error}", action.id());
    }
}

/// Hides the main window in place of closing it, when that is what the close
/// button does.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() != super::MAIN_WINDOW {
        return;
    }
    if let WindowEvent::CloseRequested { api, .. } = event
        && let Some(handle) = window.app_handle().try_state::<TrayHandle>()
        && handle.close_action() == CloseAction::Hide
    {
        api.prevent_close();
        if let Err(error) = window.hide() {
            tracing::warn!("could not hide the window: {error}");
        } else {
            super::hidden::window_hidden(window.app_handle());
        }
    }
}

/// Whether closing the window keeps Lumen in the tray.
#[tauri::command]
pub fn get_close_to_tray(handle: State<'_, TrayHandle>) -> bool {
    handle.enabled.load(Ordering::SeqCst)
}

/// Turns keeping Lumen in the tray on or off and keeps the choice. Answers
/// with the switch as it now is.
#[tauri::command]
pub async fn set_close_to_tray(
    handle: State<'_, TrayHandle>,
    library: State<'_, LibraryHandle>,
    enabled: bool,
) -> Result<bool, IpcError> {
    let library = library.inner().clone();
    blocking(move || Ok(SETTING.keep(library.library()?, enabled)?)).await?;
    handle.enabled.store(enabled, Ordering::SeqCst);
    Ok(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::testing::memory;

    #[test]
    fn closing_hides_only_when_kept_in_the_tray_and_the_icon_is_there() {
        assert_eq!(close_action(true, false, true), CloseAction::Hide);
        assert_eq!(close_action(false, false, true), CloseAction::Quit);
        assert_eq!(close_action(true, false, false), CloseAction::Quit);
    }

    #[test]
    fn a_scripted_run_quits_on_close() {
        assert_eq!(close_action(true, true, true), CloseAction::Quit);
        assert!(wants_quit_on_close(["--list", "--quit-on-close"]));
        assert!(!wants_quit_on_close(["--list", "--keep-list"]));
    }

    #[test]
    fn the_switch_is_on_until_it_is_turned_off() {
        let (library, _) = memory();
        assert!(SETTING.enabled_in(None));
        assert!(SETTING.enabled_in(Some(&library)));

        SETTING.keep(&library, false).unwrap();
        assert!(!SETTING.enabled_in(Some(&library)));

        SETTING.keep(&library, true).unwrap();
        assert!(SETTING.enabled_in(Some(&library)));
    }

    fn artists(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    const NONE: &[String] = &[];

    #[test]
    fn the_tooltip_names_the_song_and_its_artists() {
        let one = artists(&["Artist"]);
        let two = artists(&["A", "B"]);
        assert_eq!(tooltip(Some(("Song", one.as_slice()))), "Song - Artist");
        assert_eq!(tooltip(Some(("Song", two.as_slice()))), "Song - A, B");
        assert_eq!(tooltip(Some(("Song", NONE))), "Song");
    }

    #[test]
    fn the_tooltip_is_lumen_when_nothing_plays() {
        assert_eq!(tooltip(None), "Lumen");
    }

    #[test]
    fn a_long_tooltip_is_cut_with_an_ellipsis() {
        let one = artists(&["Artist"]);
        let title = "x".repeat(300);
        let text = tooltip(Some((title.as_str(), one.as_slice())));
        assert_eq!(text.chars().count(), 127);
        assert!(text.ends_with('\u{2026}'));

        let exact = "y".repeat(127);
        assert_eq!(tooltip(Some((exact.as_str(), NONE))), exact);
    }

    #[test]
    fn a_tooltip_is_cut_at_a_character_boundary() {
        let title = "\u{00e5}\u{4e2d}".repeat(100);
        let text = tooltip(Some((title.as_str(), NONE)));
        assert_eq!(text.chars().count(), 127);
        assert!(text.starts_with("\u{00e5}\u{4e2d}\u{00e5}"));
        assert!(text.ends_with('\u{2026}'));
        let name = artists(&["\u{5b87}\u{591a}\u{7530}"]);
        assert_eq!(
            tooltip(Some(("Bj\u{00f6}rk", name.as_slice()))),
            "Bj\u{00f6}rk - \u{5b87}\u{591a}\u{7530}"
        );
    }

    #[test]
    fn the_mini_player_entry_says_what_choosing_it_does() {
        assert_eq!(MenuAction::MiniPlayer.label(), "Mini player");
        assert_eq!(mini_player_label(false), "Mini player");
        assert_eq!(mini_player_label(true), "Full window");
    }

    #[test]
    fn every_menu_entry_is_found_by_its_id() {
        for action in MenuAction::ALL {
            assert_eq!(MenuAction::from_id(action.id()), Some(action));
        }
        assert_eq!(MenuAction::from_id("something else"), None);
    }
}
