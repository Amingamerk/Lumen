//! Lumen's Rust core. Application state lives here; the webview only renders it.

mod audio;
mod ipc;
mod logging;
mod lyrics;
mod media;
mod shell;
pub mod sleep_timer;
mod sources;
mod startup;

pub use lumen_core::paths;
pub(crate) use lumen_core::{
    art, catalog, guard, library, matching, queue, recs, release, resolver, secrets, state, sync,
};

use logging::start::StartTimer;
use startup::Failure;
use std::time::Instant;
use tauri::{Manager, RunEvent, WindowEvent};

/// Builds the app and runs its event loop until the last window closes.
///
/// Only one instance ever runs, so there is one session and one rate limiter. A
/// second launch focuses the running window and exits.
pub fn run() -> Result<(), tauri::Error> {
    // First: the log's line about the start counts from here.
    let timer = StartTimer::new(Instant::now());
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let list = state::wants_list(&args);
    let context = tauri::generate_context!();
    let identifier = context.config().identifier.clone();
    let paths = paths::AppPaths::from_env(&identifier);
    // First, so that a failure while starting is written down: release builds
    // have no console.
    let logs = logging::start(list, paths.as_ref());
    if let Err(error) = ipc::media::identify(&identifier) {
        tracing::warn!("no app identity: {error}");
    }
    let stages = startup::Stages::default();
    let loaded = startup::require_libmpv(startup::load_libmpv);
    timer.mark("libmpv");
    let result = match loaded {
        Ok(()) => build_and_run(context, args, &logs, &stages, &timer, paths.as_ref())
            .map_err(|error| (startup::classify(&stages, from_setup(&error)), error)),
        Err(failure) => Err((
            failure,
            tauri::Error::Anyhow(anyhow::anyhow!("libmpv-2.dll could not be loaded")),
        )),
    };
    if let Err((failure, error)) = &result {
        report_failure(*failure, error, list, &identifier, &logs, &timer);
    }
    logs.flush();
    result.map_err(|(_, error)| error)
}

/// Logs why Lumen could not start and tells the user.
fn report_failure(
    failure: Failure,
    error: &dyn std::fmt::Display,
    list: bool,
    identifier: &str,
    logs: &logging::Logs,
    timer: &StartTimer,
) {
    startup::report(
        failure,
        list,
        identifier,
        || {
            logging::start_failed(error);
            timer.finish();
            logs.flush();
        },
        startup::show,
    );
}

/// Whether Tauri stopped in the setup, rather than at the window itself.
fn from_setup(error: &tauri::Error) -> bool {
    matches!(error, tauri::Error::Setup(_) | tauri::Error::Anyhow(_))
}

fn build_and_run(
    context: tauri::Context<tauri::Wry>,
    args: Vec<String>,
    logs: &logging::Logs,
    stages: &startup::Stages,
    timer: &StartTimer,
    paths: Option<&paths::AppPaths>,
) -> Result<(), tauri::Error> {
    let paths = stages.mark(
        Failure::Folders,
        paths.ok_or_else(|| {
            tauri::Error::Anyhow(anyhow::anyhow!(
                "there is no local app data folder for Lumen's files"
            ))
        }),
    )?;
    let list = state::wants_list(&args);
    let keep = state::wants_kept_list(&args);
    let quit_on_close = ipc::tray::wants_quit_on_close(&args);
    let play_file = audio::play_file_arg(std::env::args_os().skip(1));
    let exit_logs = logs.clone();
    let exit_timer = timer.clone();
    tauri::Builder::default()
        // First, so a second launch exits before it sets anything up.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            ipc::focus_main_window(app);
        }))
        .on_window_event(|window, event| {
            ipc::window_state::on_window_event(window, event);
            ipc::tray::on_window_event(window, event);
            ipc::window_controls::on_window_event(window, event);
            ipc::auto_update::on_window_event(window, event);
            // Without the main window the login window would keep Lumen alive.
            if window.label() == ipc::MAIN_WINDOW && matches!(event, WindowEvent::Destroyed) {
                // If this fails, the user can still close it by hand.
                let _ = ipc::account::close_login(window.app_handle());
                let _ = ipc::spotify::close_login(window.app_handle());
                let _ = ipc::spotify_playback::close_login(window.app_handle());
                let _ = ipc::spotify_player::close_window(window.app_handle());
                let _ = ipc::soundcloud::close_login(window.app_handle());
            }
        })
        .register_asynchronous_uri_scheme_protocol(ipc::art::SCHEME, |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let webview = ctx.webview_label().to_owned();
            let path = request.uri().path().to_owned();
            tauri::async_runtime::spawn(async move {
                responder.respond(ipc::art::serve(&app, &webview, &path).await);
            });
        })
        .manage(logs.clone())
        .manage(paths.clone())
        .manage(timer.clone())
        .manage(ipc::SharedState::new(state::AppState::from_args(args)))
        .setup({
            let stages = stages.clone();
            let logs = logs.clone();
            let timer = timer.clone();
            let paths = paths.clone();
            let (failed_stages, failed_logs, failed) =
                (stages.clone(), logs.clone(), timer.clone());
            let setup = move |app: &mut tauri::App| -> Result<(), Box<dyn std::error::Error>> {
                // The single-instance plugin has run by now: a second launch has
                // already exited, so the log's files may rotate.
                logs.rotate_from_now();
                tracing::info!("Lumen {} started", env!("CARGO_PKG_VERSION"));
                timer.mark("app");
                stages.mark(Failure::Folders, ipc::art::start(app.handle()))?;
                timer.mark("art");
                stages.mark(Failure::Folders, ipc::youtube::start(app.handle(), &paths))?;
                timer.mark("youtube");
                // Session-only flag starts false on every launch; shared with HistoryWriter.
                app.manage(ipc::private_session::PrivateSessionHandle::default());
                stages.mark(
                    Failure::Folders,
                    ipc::library::start(app.handle(), list, keep, &paths),
                )?;
                timer.mark("library");
                ipc::lyrics::start(app.handle());
                timer.mark("lyrics");
                ipc::spotify::start(app.handle(), list, &paths)?;
                timer.mark("spotify");
                ipc::spotify_playback::start(app.handle(), list, &paths)?;
                timer.mark("spotify-playback");
                ipc::spotify_player::start(app.handle());
                timer.mark("spotify-player");
                ipc::soundcloud::start(app.handle(), list, &paths)?;
                timer.mark("soundcloud");
                // After the account and the library, which it uses.
                ipc::youtube_import::start(app.handle());
                timer.mark("youtube-import");
                ipc::matching::start(app.handle());
                timer.mark("matching");
                // After every service it asks, and long after the window shows.
                ipc::auto_update::start(app.handle(), list);
                timer.mark("auto-update");
                app.manage(ipc::review::ReviewHandle::default());
                ipc::playback::start(app.handle(), &paths)?;
                timer.mark("playback");
                // After the resolver, whose yt-dlp it keeps current.
                ipc::ytdlp_update::start(app.handle(), &paths);
                timer.mark("ytdlp-update");
                stages.mark(Failure::Player, ipc::player::start(app.handle(), play_file))?;
                timer.mark("player");
                // Never on at launch; the tray menu and the window turn it on.
                app.manage(ipc::mini::MiniPlayer::default());
                app.manage(ipc::window_controls::Maximized::default());
                app.manage(ipc::window_controls::Fullscreen::default());
                // Shows the window. What follows is not needed to draw it, and
                // no command or event is handled before setup returns.
                ipc::window_state::restore_and_start(app.handle(), list)?;
                timer.mark(logging::start::WINDOW);
                ipc::radio::start(app.handle());
                timer.mark("radio");
                ipc::release::start(app.handle(), list);
                timer.mark("release");
                // After the library, whose switch it reads, and the player its
                // menu drives.
                ipc::tray::start(app.handle(), quit_on_close);
                timer.mark("tray");
                // It follows the player, and needs the window.
                ipc::media::start(app.handle());
                timer.mark("media");
                Ok(())
            };
            // Tauri panics on a failed setup, so it is reported and ended here.
            move |app: &mut tauri::App| -> Result<(), Box<dyn std::error::Error>> {
                let result = setup(app);
                startup::end_on_failure(
                    result,
                    |error| {
                        report_failure(
                            startup::classify(&failed_stages, true),
                            &error,
                            list,
                            &app.config().identifier,
                            &failed_logs,
                            &failed,
                        );
                    },
                    |code| {
                        // No yt-dlp or Deno may outlive the app.
                        ipc::playback::stop(app.handle());
                        std::process::exit(code);
                    },
                );
                Ok(())
            }
        })
        .invoke_handler(ipc::auto_update::noting_use(tauri::generate_handler![
            ipc::release::get_available_update,
            ipc::release::open_release_page,
            ipc::about::get_about_info,
            ipc::about::open_licenses_folder,
            ipc::diagnostics::get_diagnostics,
            ipc::get_app_state,
            ipc::art::get_artwork_color,
            ipc::navigate,
            ipc::get_home,
            ipc::home::get_home_recs,
            ipc::discover::get_discover,
            ipc::get_search,
            ipc::search::submit_search,
            ipc::search::get_hit_page,
            ipc::search::set_search_filter,
            ipc::search::set_search_kind,
            ipc::toggle_queue,
            ipc::go_back,
            ipc::go_forward,
            ipc::panels::get_panel_widths,
            ipc::panels::set_panel_widths,
            ipc::panels::get_sidebar_collapsed,
            ipc::panels::set_sidebar_collapsed,
            ipc::library::get_library_artists,
            ipc::player::get_player_state,
            ipc::player::play_search_result,
            ipc::player::play_hit_page,
            ipc::player::toggle_play,
            ipc::player::switch_source,
            ipc::player::next_track,
            ipc::player::previous_track,
            ipc::player::seek,
            ipc::player::seek_by,
            ipc::player::set_volume,
            ipc::player::change_volume,
            ipc::player::toggle_shuffle,
            ipc::player::cycle_repeat,
            ipc::player::get_queue,
            ipc::player::get_queue_history,
            ipc::player::move_queue_entry,
            ipc::player::queue_track,
            ipc::player::jump_to_queue_entry,
            ipc::player::remove_queue_entry,
            ipc::player::clear_queue,
            ipc::player::undo_clear_queue,
            ipc::audio_settings::get_loudness_normalization,
            ipc::audio_settings::set_loudness_normalization,
            ipc::audio_settings::get_equalizer,
            ipc::audio_settings::set_equalizer,
            ipc::audio_settings::get_crossfade,
            ipc::audio_settings::set_crossfade,
            ipc::audio_settings::get_audio_devices,
            ipc::audio_settings::get_audio_device,
            ipc::audio_settings::set_audio_device,
            ipc::sleep_timer::get_sleep_timer,
            ipc::sleep_timer::set_sleep_timer,
            ipc::lyrics::get_lyrics,
            ipc::private_session::get_private_session,
            ipc::private_session::set_private_session,
            ipc::radio::start_radio,
            ipc::radio::get_related_tracks,
            ipc::library::get_library_summary,
            ipc::library::get_listening_stats,
            ipc::backups::back_up_library,
            ipc::backups::open_backups_folder,
            ipc::backups::take_backup_problem,
            ipc::library::like_track,
            ipc::library::unlike_track,
            ipc::library::undo_unlike,
            ipc::library::get_liked_ids,
            ipc::library::get_liked_slice,
            ipc::library::get_recent_slice,
            ipc::library::play_list,
            ipc::playlists::get_playlists,
            ipc::playlists::get_playlist_slice,
            ipc::playlists::find_in_playlist,
            ipc::playlists::create_playlist,
            ipc::playlists::save_queue_as_playlist,
            ipc::playlists::rename_playlist,
            ipc::playlists::delete_playlist,
            ipc::playlists::add_to_playlist,
            ipc::playlists::remove_from_playlist,
            ipc::playlists::undo_playlist_removal,
            ipc::playlists::move_playlist_entry,
            ipc::playlists::set_playlist_hidden,
            ipc::playlists::pull_playlist_updates,
            ipc::playlists::get_hidden_playlists,
            ipc::playlists::get_ignored_playlists,
            ipc::playlists::unignore_playlist,
            ipc::account::get_account_status,
            ipc::account::sign_in,
            ipc::account::disconnect,
            ipc::disconnect_all::disconnect_all_services,
            ipc::youtube::get_youtube_status,
            ipc::youtube::resume_youtube,
            ipc::youtube_import::get_youtube_import,
            ipc::youtube_import::import_from_youtube,
            ipc::youtube_import::update_from_youtube,
            ipc::youtube_import::cancel_youtube_import,
            ipc::youtube_import::get_youtube_slice,
            ipc::auto_update::get_auto_update_library,
            ipc::auto_update::set_auto_update_library,
            ipc::ytdlp_update::get_ytdlp_auto_update,
            ipc::ytdlp_update::set_ytdlp_auto_update,
            ipc::tray::get_close_to_tray,
            ipc::tray::set_close_to_tray,
            ipc::mini::get_mini_player,
            ipc::mini::set_mini_player,
            ipc::mini::drag_mini_player,
            ipc::window_controls::minimize_window,
            ipc::window_controls::toggle_maximize_window,
            ipc::window_controls::close_window,
            ipc::window_controls::start_window_drag,
            ipc::window_controls::is_window_maximized,
            ipc::window_controls::set_window_fullscreen,
            ipc::window_controls::is_window_fullscreen,
            ipc::spotify_player::get_spotify_web_playback,
            ipc::spotify_player::set_spotify_web_playback,
            ipc::spotify::get_spotify_import,
            ipc::spotify::import_from_spotify,
            ipc::spotify::update_from_spotify,
            ipc::spotify::cancel_spotify_import,
            ipc::spotify::get_spotify_slice,
            ipc::spotify_playback::get_spotify_playback,
            ipc::spotify_playback::connect_spotify_playback,
            ipc::spotify_playback::disconnect_spotify_playback,
            ipc::soundcloud::get_soundcloud_status,
            ipc::soundcloud::connect_soundcloud,
            ipc::soundcloud::disconnect_soundcloud,
            ipc::soundcloud::check_soundcloud,
            ipc::soundcloud::resume_soundcloud,
            ipc::soundcloud::get_soundcloud_import,
            ipc::soundcloud::import_from_soundcloud,
            ipc::soundcloud::update_from_soundcloud,
            ipc::soundcloud::cancel_soundcloud_import,
            ipc::soundcloud::get_soundcloud_slice,
            ipc::matching::get_matching,
            ipc::matching::resume_matching,
            ipc::review::get_review_slice,
            ipc::review::play_match,
            ipc::review::accept_match,
            ipc::review::search_replacements,
            ipc::review::replace_match,
            ipc::review::keep_spotify_match,
            ipc::review::play_spotify_match,
            ipc::diagnostics::open_logs_folder,
        ]))
        .build(context)?
        .run(move |app, event| {
            if matches!(event, RunEvent::Exit) {
                ipc::media::stop(app);
                ipc::playback::stop(app);
                ipc::spotify_player::stop(app);
                ipc::player::stop(app);
                ipc::library::stop(app);
                exit_timer.finish();
                // Last, so what the others report on the way out is written.
                exit_logs.flush();
            }
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::from_setup;

    fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }

    #[test]
    fn only_a_setup_or_app_error_is_from_the_setup() {
        let boom = Box::<dyn std::error::Error>::from("boom").into();

        assert!(from_setup(&tauri::Error::Setup(boom)));
        assert!(from_setup(&tauri::Error::Anyhow(anyhow::anyhow!("boom"))));
        assert!(!from_setup(&tauri::Error::WindowLabelAlreadyExists(
            "main".into()
        )));
    }

    /// The core stays free of Tauri, so it can move to a crate of its own.
    #[test]
    fn only_ipc_and_the_app_setup_use_tauri() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let app = [src.join("lib.rs"), src.join("main.rs")];
        let coupled: Vec<_> = files
            .into_iter()
            .filter(|path| !path.starts_with(src.join("ipc")) && !app.contains(path))
            .filter(|path| {
                let text = std::fs::read_to_string(path).unwrap();
                text.contains("tauri::") || text.contains("use tauri")
            })
            .collect();

        assert!(coupled.is_empty(), "{coupled:#?}");
    }
}
