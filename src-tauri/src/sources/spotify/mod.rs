//! Spotify. The liked songs and playlists are imported into the library with a
//! read-only session that is forgotten when neither import work nor a lookup for
//! matching is pending. Apart from it, a separate account can be connected for
//! playback in Spotify's own web player (`playback.rs`, ADR 0004) and for live
//! search (`search.rs`).
//! Nothing here, or anywhere, downloads or records Spotify's audio.

mod isrc;
mod page;
mod playback;
mod playlists;
mod search;
mod service;
mod session;
mod totp;
mod web;
pub mod web_player;

pub use playback::{
    AccountCheck, FreeCheck, PLAYBACK_CREDENTIAL_SERVICE, PLAYBACK_LIST_CREDENTIAL_SERVICE,
    PLAYBACK_LIST_PROFILE, PLAYBACK_PROFILE, PlaybackAccount, PlaybackAttempt, PlaybackError,
    PlaybackStatus, PlayerPage,
};
pub use search::{Login, SpotifySearch};
pub use service::{ImportError, ImportState, ImportStatus, LoginAttempt, LookupError, Spotify};
pub use session::{PageIdentity, Session, session_cookie};

/// The Credential Manager name the session is stored under.
pub const CREDENTIAL_SERVICE: &str = "lumen-spotify";
/// The name a `--list` run uses instead, beside its throwaway library.
pub const LIST_CREDENTIAL_SERVICE: &str = "lumen-spotify-list";

/// The stand-ins other modules' tests build a signed-in service from.
#[cfg(test)]
pub(crate) mod testing {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    pub use super::session::fake::session;

    /// The four replies of the token flow, with tokens good for an hour.
    pub fn token_flow(now_ms: u64) -> [String; 4] {
        let config = STANDARD.encode(r#"{"clientVersion":"1.2.3.fake"}"#);
        [
            format!(
                r#"<html><script id="appServerConfig" type="text/plain">{config}</script></html>"#
            ),
            r#"{"serverTime":1700000000}"#.to_owned(),
            format!(
                r#"{{"accessToken":"FAKE-ACCESS","accessTokenExpirationTimestampMs":{},"isAnonymous":false}}"#,
                now_ms + 3_600_000
            ),
            r#"{"response_type":"RESPONSE_GRANTED_TOKEN_RESPONSE","granted_token":
                {"token":"FAKE-CLIENT","refresh_after_seconds":1000000,
                "domains":[{"domain":"spotify.com"}]}}"#
                .to_owned(),
        ]
    }
}
