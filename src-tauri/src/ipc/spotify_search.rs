//! Search on the Spotify playback account as the app runs it. The rules are in
//! `sources::spotify`; here is the sign-in a search goes out with. Nothing here
//! reads the import's session.

use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime};

use super::spotify_playback::SpotifyPlaybackHandle;
use super::{MAIN_WINDOW, login_window, spotify_player};
use crate::sources::spotify::web_player::Gate;
use crate::sources::spotify::{Login, SpotifySearch};
use crate::sources::youtube::{
    GateClock, HttpTransport, Parsed, ServiceError, SystemClock, Transport,
};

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
    ask(&search.0, &login, query, wanted, || account.generation()).await
}

/// Searches as `login`, and sends nothing more once `generation` says that the
/// account is another one: a disconnect forgets the cookie while a search may
/// still be under way.
async fn ask<T: Transport, C: GateClock>(
    search: &SpotifySearch<T, C>,
    login: &Login,
    query: &str,
    wanted: impl Fn() -> bool + Send + Sync,
    generation: impl Fn() -> u64 + Send + Sync,
) -> Result<Parsed, ServiceError> {
    let signed_in = login.generation;
    let wanted = move || wanted() && generation() == signed_in;
    search.search_results(login, query, wanted).await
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
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::sources::spotify::testing::{session, token_flow};
    use crate::sources::spotify::web_player::MemoryGate;
    use crate::sources::youtube::testing::{FakeClock, FakeTransport};
    use crate::sources::youtube::{GateError, Response};

    #[tokio::test]
    async fn a_search_under_way_sends_nothing_more_once_the_account_has_changed() {
        const NOW_MS: u64 = 1_700_000_000_000;
        let ok = |body: &str| Response {
            status: 200,
            retry_after: None,
            location: None,
            body: body.to_owned(),
        };
        let transport = FakeTransport::default();
        let clock = FakeClock::at(NOW_MS);
        let gate = Arc::new(Gate::open(MemoryGate::default(), clock.clone(), || {}));
        let search = SpotifySearch::new(transport.clone(), clock, gate, || {});
        let [page, server_time, ..] = token_flow(NOW_MS);
        transport.answer(Ok(ok(&page)));
        let held = transport.hold();
        let generation = AtomicU64::new(1);
        let login = Login {
            generation: 1,
            session: session("fake-playback-sp-dc"),
        };
        let asking = ask(
            &search,
            &login,
            "paper",
            || true,
            || generation.load(Ordering::SeqCst),
        );
        // A disconnect while the server time is on its way. The cookie would go
        // with the request after it.
        let disconnect = async {
            while transport.sent() < 2 {
                tokio::task::yield_now().await;
            }
            generation.store(2, Ordering::SeqCst);
            held.send(Ok(ok(&server_time))).unwrap();
        };

        let (outcome, ()) = tokio::join!(asking, disconnect);

        assert_eq!(outcome, Err(GateError::Superseded.into()));
        assert_eq!(transport.sent(), 2);
    }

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
