//! Disconnects every connected service while collecting independent failures.

use std::fmt::Display;

use serde::Serialize;
use tauri::{AppHandle, Runtime, State};

use super::{IpcError, account, soundcloud, spotify, spotify_playback};

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct DisconnectFailure {
    pub service: String,
    pub message: String,
}

/// The services that would not disconnect. One that fails stops no other.
#[derive(Default)]
struct Failures(Vec<DisconnectFailure>);

impl Failures {
    fn record<E: Display>(&mut self, service: &str, result: Result<(), E>) {
        if let Err(error) = result {
            self.0.push(DisconnectFailure {
                service: service.to_owned(),
                message: error.to_string(),
            });
        }
    }
}

#[tauri::command]
pub async fn disconnect_all_services<R: Runtime>(
    app: AppHandle<R>,
    youtube: State<'_, account::AccountHandle>,
    soundcloud: State<'_, soundcloud::SoundCloudHandle>,
    spotify_import: State<'_, spotify::SpotifyHandle>,
    spotify_playback: State<'_, spotify_playback::SpotifyPlaybackHandle>,
) -> Result<Vec<DisconnectFailure>, IpcError> {
    let mut failures = Failures::default();
    failures.record(
        "YouTube Music",
        account::disconnect_account(&app, youtube.inner()).await,
    );
    failures.record(
        "SoundCloud",
        soundcloud::disconnect_account(&app, soundcloud.inner()).await,
    );
    failures.record(
        "Spotify import",
        spotify::disconnect_import(&app, spotify_import.inner()).await,
    );
    failures.record(
        "Spotify playback",
        spotify_playback::disconnect_account(&app, spotify_playback.inner()).await,
    );
    // Tauri needs a Result from an async command that borrows state.
    Ok(failures.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_failure_is_reported_in_order_and_a_success_is_not() {
        let mut failures = Failures::default();
        failures.record("YouTube Music", Err("credential store unavailable"));
        failures.record("SoundCloud", Ok::<(), &str>(()));
        failures.record("Spotify playback", Err("profile is in use"));

        let said: Vec<(&str, &str)> = failures
            .0
            .iter()
            .map(|f| (f.service.as_str(), f.message.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("YouTube Music", "credential store unavailable"),
                ("Spotify playback", "profile is in use"),
            ]
        );
    }
}
