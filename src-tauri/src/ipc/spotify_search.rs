//! Search on the Spotify playback account as the app runs it. The rules are in
//! `sources::spotify`; here is the sign-in a search goes out with. Nothing here
//! reads the import's session.

use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime};

use super::spotify_playback::SpotifyPlaybackHandle;
use super::{MAIN_WINDOW, login_window, spotify_player};
use crate::sources::spotify::SpotifySearch;
use crate::sources::spotify::web_player::Gate;
use crate::sources::youtube::{HttpTransport, Parsed, ServiceError, SystemClock};

/// What the app's own webview says of itself: the same WebView2 build the web
/// player runs in, so both send the same user agent and language. Local, no
/// network.
const IDENTITY_SCRIPT: &str = "[navigator.userAgent, navigator.languages]";

/// The search behind the commands.
pub struct SpotifySearchHandle(SpotifySearch<HttpTransport, SystemClock>);

/// Takes the web player's safety gate, whose stops the two share. Sends nothing.
pub fn start<R: Runtime>(app: &AppHandle<R>, gate: Arc<Gate>) {
    let sink = app.clone();
    let search = SpotifySearch::new(
        HttpTransport::default(),
        SystemClock::default(),
        gate,
        // The song that plays on the account now stops too.
        move || spotify_player::leave(&sink),
    );
    app.manage(SpotifySearchHandle(search));
}

/// What a recent search for `query` on the connected account found. Sends
/// nothing.
pub fn cached<R: Runtime>(app: &AppHandle<R>, query: &str) -> Result<Option<Parsed>, ServiceError> {
    let (Some(search), Some(account)) = (
        app.try_state::<SpotifySearchHandle>(),
        app.try_state::<SpotifyPlaybackHandle>(),
    ) else {
        return Ok(None);
    };
    search.0.cached_results(account.generation(), query)
}

/// The songs matching `query`, asked as the playback account.
pub async fn search<R: Runtime>(
    app: &AppHandle<R>,
    query: &str,
    wanted: impl Fn() -> bool + Send + Sync,
) -> Result<Parsed, ServiceError> {
    let search = app
        .try_state::<SpotifySearchHandle>()
        .ok_or(ServiceError::Disconnected)?;
    let account = app
        .try_state::<SpotifyPlaybackHandle>()
        .filter(|account| account.usable())
        .ok_or(ServiceError::Disconnected)?;
    let (user_agent, languages) = identity(app).await.ok_or(ServiceError::Unexpected)?;
    let login = account
        .search_login(&user_agent, &languages)
        .ok_or(ServiceError::Unexpected)?;
    search.0.search_results(&login, query, wanted).await
}

async fn identity<R: Runtime>(app: &AppHandle<R>) -> Option<(String, Vec<String>)> {
    let window = app.get_webview_window(MAIN_WINDOW)?;
    identity_from(&login_window::evaluate(&window, IDENTITY_SCRIPT).await?)
}

/// Decodes the JSON that evaluating [`IDENTITY_SCRIPT`] hands back.
fn identity_from(result: &str) -> Option<(String, Vec<String>)> {
    serde_json::from_str(result).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_user_agent_and_languages_from_a_script_result() {
        assert_eq!(
            identity_from(r#"["Mozilla/5.0 FakeAgent",["da-DK","da"]]"#),
            Some((
                "Mozilla/5.0 FakeAgent".to_owned(),
                vec!["da-DK".to_owned(), "da".to_owned()]
            ))
        );
        for other in ["", "null", "{}", r#"["agent"]"#] {
            assert_eq!(identity_from(other), None, "{other:?}");
        }
    }
}
