//! The web player's endpoints: the requests Lumen sends, with the headers a
//! script on open.spotify.com sends, and what their replies say. The flow was
//! measured in spike #6; all of it is unofficial and stays in this module.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};

pub mod token_flow;

use super::{Session, totp};
use crate::sources::youtube::Request;

const PLAYER_URL: &str = "https://open.spotify.com/";
const ORIGIN: &str = "https://open.spotify.com";
const SERVER_TIME_URL: &str = "https://open.spotify.com/api/server-time";
const TOKEN_URL: &str = "https://open.spotify.com/api/token";
const CLIENT_TOKEN_URL: &str = "https://clienttoken.spotify.com/v1/clienttoken";
const PATHFINDER_URL: &str = "https://api-partner.spotify.com/pathfinder/v2/query";
/// Client id of the web player. Public, and the same for every visitor.
const CLIENT_ID: &str = "d8a5ed958d274c2e8ee717e6a4b0971d";
/// Persisted query hash of `fetchLibraryTracks`, from the web player bundle
/// (2026-11-26).
const LIKED_QUERY_HASH: &str = "087278b20b743578a6262c2b0b4bcd20d879c503cc359a2285baf083ef944240";
/// Persisted query hashes of `fetchPlaylistContents` and `libraryV3`, as the
/// web player bundle had them on 2026-09-29.
const PLAYLIST_QUERY_HASH: &str =
    "243c0ba2736f16da721e3a227004bbcdb8df6c846f198bd478172e00aa1faf42";
const LIBRARY_QUERY_HASH: &str = "390c78e5b951029bad359785e69b07b536a509c581cbcd0aded5e5067f187455";
/// Persisted query hash of `searchTracks`, from the search chunk of the web
/// player bundle (2026-12-01).
const SEARCH_QUERY_HASH: &str = "b02683192a98dde7966b5e6655a79eeb62713eab703eda9902c932818dd52751";
/// Songs or playlists asked for in one page.
pub const PAGE_SIZE: usize = 50;
/// Songs the web player's Songs tab asks for at once.
pub const SEARCH_PAGE_SIZE: usize = 20;
const JSON: &str = "application/json";

/// The access token of a signed-in session.
pub struct AccessToken {
    pub token: String,
    /// Unix milliseconds.
    pub expires_at_ms: u64,
}

/// The `client-token` the web player adds to calls on the hosts it names.
pub struct ClientToken {
    pub token: String,
    pub refresh_after_secs: u64,
    /// Host suffixes the token may be sent to.
    domains: Vec<String>,
}

impl ClientToken {
    fn applies_to(&self, url: &str) -> bool {
        let Ok(url) = Url::parse(url) else {
            return false;
        };
        let Some(host) = url.host_str().filter(|_| url.scheme() == "https") else {
            return false;
        };
        self.domains.iter().any(|domain| {
            host.strip_suffix(domain.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum TokenError {
    Unreadable,
    /// An anonymous token: Spotify did not accept the cookie.
    Anonymous,
    /// Spotify wants a challenge solved first.
    Challenge,
    /// Spotify no longer takes Lumen's TOTP version.
    Rotated,
}

/// The identity headers every request carries.
fn identity(session: &Session, accept: &str) -> Vec<(&'static str, String)> {
    vec![
        ("user-agent", session.user_agent.clone()),
        ("accept", accept.to_owned()),
        ("accept-language", session.accept_language.clone()),
    ]
}

/// The headers of a script on open.spotify.com.
fn script(session: &Session) -> Vec<(&'static str, String)> {
    let mut headers = identity(session, JSON);
    headers.push(("origin", ORIGIN.to_owned()));
    headers.push(("referer", PLAYER_URL.to_owned()));
    headers
}

fn app(version: &str) -> [(&'static str, String); 2] {
    [
        ("app-platform", "WebPlayer".to_owned()),
        ("spotify-app-version", version.to_owned()),
    ]
}

fn get(url: impl Into<String>, headers: Vec<(&'static str, String)>) -> Request {
    Request {
        url: url.into(),
        headers,
        body: String::new(),
    }
}

/// The web player page, a page load: no origin or referer.
pub fn player_page(session: &Session) -> Request {
    get(PLAYER_URL, identity(session, "text/html"))
}

/// `clientVersion` from the config block in the page.
pub fn client_version(html: &str) -> Option<String> {
    let (_, tag) = html.split_once(r#"id="appServerConfig""#)?;
    let (_, rest) = tag.split_once('>')?;
    let (encoded, _) = rest.split_once("</script>")?;
    let config: Value = serde_json::from_slice(&STANDARD.decode(encoded.trim()).ok()?).ok()?;
    let version = config.get("clientVersion")?.as_str()?;
    // It becomes a header value.
    let usable = !version.is_empty()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c));
    usable.then(|| version.to_owned())
}

pub fn server_time(session: &Session) -> Request {
    get(SERVER_TIME_URL, script(session))
}

pub fn parse_server_time(body: &str) -> Option<u64> {
    let reply: Value = serde_json::from_str(body).ok()?;
    reply["serverTime"].as_u64().filter(|&secs| secs > 0)
}

/// The one request that carries the cookie. `totp` is computed from the local
/// clock and `totpServer` from Spotify's.
pub fn token(session: &Session, version: &str, local_secs: u64, server_secs: u64) -> Request {
    let url = format!(
        "{TOKEN_URL}?reason=init&productType=web-player&totp={}&totpServer={}&totpVer={}",
        totp::code(local_secs),
        totp::code(server_secs),
        totp::VERSION
    );
    let mut headers = script(session);
    headers.extend(app(version));
    headers.push(("cookie", format!("sp_dc={}", session.sp_dc)));
    get(url, headers)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenReply {
    access_token: String,
    access_token_expiration_timestamp_ms: u64,
    is_anonymous: bool,
}

pub fn parse_token(body: &str) -> Result<AccessToken, TokenError> {
    read_token(body).map_err(|error| {
        // Looked at only when there is no usable token: it says why there is none.
        let expired = serde_json::from_str::<Value>(body)
            .is_ok_and(|reply| reply["totpVerExpired"] == "error");
        if expired { TokenError::Rotated } else { error }
    })
}

fn read_token(body: &str) -> Result<AccessToken, TokenError> {
    // The serde error is dropped on purpose: it can quote the token.
    let reply: TokenReply = serde_json::from_str(body).map_err(|_| TokenError::Unreadable)?;
    if reply.is_anonymous {
        return Err(TokenError::Anonymous);
    }
    if reply.access_token.is_empty() {
        return Err(TokenError::Unreadable);
    }
    Ok(AccessToken {
        token: reply.access_token,
        expires_at_ms: reply.access_token_expiration_timestamp_ms,
    })
}

pub fn client_token(session: &Session, version: &str) -> Request {
    // The values the web player derives from a desktop Windows user agent.
    let body = json!({"client_data": {
        "client_version": version,
        "client_id": CLIENT_ID,
        "js_sdk_data": {
            "device_brand": "unknown",
            "device_model": "unknown",
            "os": "windows",
            "os_version": "NT 10.0",
            "device_id": session.device_id,
            "device_type": "computer"
        }
    }});
    let mut headers = script(session);
    headers.push(("content-type", JSON.to_owned()));
    Request {
        url: CLIENT_TOKEN_URL.to_owned(),
        headers,
        body: body.to_string(),
    }
}

pub fn parse_client_token(body: &str) -> Result<ClientToken, TokenError> {
    let reply: Value = serde_json::from_str(body).map_err(|_| TokenError::Unreadable)?;
    if reply["response_type"] == "RESPONSE_CHALLENGES_RESPONSE" {
        return Err(TokenError::Challenge);
    }
    let granted = &reply["granted_token"];
    let token = granted["token"].as_str().filter(|token| !token.is_empty());
    Ok(ClientToken {
        token: token.ok_or(TokenError::Unreadable)?.to_owned(),
        refresh_after_secs: granted["refresh_after_seconds"]
            .as_u64()
            .ok_or(TokenError::Unreadable)?,
        domains: granted["domains"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|domain| domain["domain"].as_str().map(str::to_owned))
            .collect(),
    })
}

/// What a signed-in query carries.
pub struct Signed<'a> {
    pub session: &'a Session,
    pub version: &'a str,
    pub access: &'a AccessToken,
    pub client: &'a ClientToken,
}

/// The headers of a call to `url` made as the signed-in web player.
fn signed_headers(signed: &Signed<'_>, url: &str) -> Vec<(&'static str, String)> {
    let mut headers = script(signed.session);
    headers.push(("authorization", format!("Bearer {}", signed.access.token)));
    if signed.client.applies_to(url) {
        headers.push(("client-token", signed.client.token.clone()));
    }
    headers.extend(app(signed.version));
    headers
}

/// A signed-in `GET`.
pub fn signed_get(signed: &Signed<'_>, url: String) -> Request {
    let headers = signed_headers(signed, &url);
    get(url, headers)
}

/// One Pathfinder persisted query.
fn pathfinder(signed: &Signed<'_>, operation: &str, hash: &str, variables: Value) -> Request {
    let body = json!({
        "operationName": operation,
        "variables": variables,
        "extensions": {"persistedQuery": {"version": 1, "sha256Hash": hash}}
    });
    let mut headers = signed_headers(signed, PATHFINDER_URL);
    headers.push(("content-type", "application/json;charset=UTF-8".to_owned()));
    Request {
        url: PATHFINDER_URL.to_owned(),
        headers,
        body: body.to_string(),
    }
}

/// One page of the liked songs from `offset`.
pub fn liked_songs(signed: &Signed<'_>, offset: usize) -> Request {
    let variables = json!({"offset": offset, "limit": PAGE_SIZE});
    pathfinder(signed, "fetchLibraryTracks", LIKED_QUERY_HASH, variables)
}

/// One page of the playlists in the library, own and followed, from `offset`.
/// Folders are flattened away.
pub fn library_playlists(signed: &Signed<'_>, offset: usize) -> Request {
    let variables = json!({
        "filters": ["Playlists"],
        "order": null,
        "textFilter": "",
        "offset": offset,
        "limit": PAGE_SIZE,
        "flatten": true,
        "expandedFolders": [],
        "folderUri": null,
        "includeFoldersWhenFlattening": false
    });
    pathfinder(signed, "libraryV3", LIBRARY_QUERY_HASH, variables)
}

/// One page of a playlist's songs from `offset`. The query refuses to run
/// without `enableWatchFeedEntrypoint`.
pub fn playlist_contents(signed: &Signed<'_>, id: &str, offset: usize) -> Request {
    let variables = json!({
        "uri": format!("spotify:playlist:{id}"),
        "offset": offset,
        "limit": PAGE_SIZE,
        "enableWatchFeedEntrypoint": false
    });
    pathfinder(
        signed,
        "fetchPlaylistContents",
        PLAYLIST_QUERY_HASH,
        variables,
    )
}

/// The first page of the songs matching `term`, with what the web player's
/// Songs tab sends.
pub fn search_tracks(signed: &Signed<'_>, term: &str) -> Request {
    let variables = json!({
        "searchTerm": term,
        "offset": 0,
        "limit": SEARCH_PAGE_SIZE,
        "numberOfTopResults": 20,
        "includeAudiobooks": true,
        "includePreReleases": false,
        "includeAlbumPreReleases": false,
        "includeAuthors": false,
        "includeEpisodeContentRatingsV2": false
    });
    pathfinder(signed, "searchTracks", SEARCH_QUERY_HASH, variables)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::spotify::session::fake::session;
    use crate::sources::spotify::testing::TOTP_VERSION_EXPIRED;

    #[test]
    fn the_client_token_is_only_sent_to_granted_hosts() {
        let token = parse_client_token(
            r#"{"granted_token":{"token":"FAKE","refresh_after_seconds":1,
                "domains":[{"domain":"spotify.com"}]}}"#,
        )
        .expect("a granted token");

        assert!(token.applies_to(PATHFINDER_URL));
        assert!(token.applies_to("https://spotify.com/"));
        assert!(!token.applies_to("http://api-partner.spotify.com/"));
        assert!(!token.applies_to("https://evilspotify.com/"));
        assert!(!token.applies_to("https://spotify.com.example.org/"));
    }

    #[test]
    fn an_expired_totp_version_is_told_apart_from_a_dead_cookie() {
        assert!(matches!(
            parse_token(TOTP_VERSION_EXPIRED),
            Err(TokenError::Rotated)
        ));
        // A warning is no refusal, and a token that works is used.
        let warned = TOTP_VERSION_EXPIRED.replace(r#""error""#, r#""warning""#);
        assert!(matches!(parse_token(&warned), Err(TokenError::Anonymous)));
        let usable = TOTP_VERSION_EXPIRED.replace("true", "false");
        assert!(parse_token(&usable).is_ok());
    }

    #[test]
    fn the_client_version_must_be_usable_as_a_header() {
        let page = |config: &str| {
            format!(
                r#"<script id="appServerConfig" type="text/plain">{}</script>"#,
                STANDARD.encode(config)
            )
        };

        assert_eq!(
            client_version(&page(r#"{"clientVersion":"1.3.12.g3af"}"#)).as_deref(),
            Some("1.3.12.g3af")
        );
        for bad in ["{}", r#"{"clientVersion":"bad\nvalue"}"#, "<"] {
            assert_eq!(client_version(&page(bad)), None, "{bad}");
        }
        assert_eq!(client_version("<html></html>"), None);
    }

    #[test]
    fn a_liked_page_asks_for_one_page_from_the_offset() {
        let access = AccessToken {
            token: "FAKE".to_owned(),
            expires_at_ms: 0,
        };
        let client = ClientToken {
            token: "FAKE".to_owned(),
            refresh_after_secs: 0,
            domains: Vec::new(),
        };

        let session = session("fake-sp-dc");
        let signed = Signed {
            session: &session,
            version: "1",
            access: &access,
            client: &client,
        };

        let request = liked_songs(&signed, 100);

        let body: Value = serde_json::from_str(&request.body).unwrap();
        assert_eq!(body["operationName"], "fetchLibraryTracks");
        assert_eq!(body["variables"], json!({"offset": 100, "limit": 50}));
        assert!(
            !request
                .headers
                .iter()
                .any(|(name, _)| *name == "client-token" || *name == "cookie")
        );
    }
}
