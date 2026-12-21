//! Spotify. The liked songs and playlists are imported into the library with a
//! read-only session that is forgotten when neither import work nor a lookup for
//! matching is pending. Apart from it, a separate account can be connected for
//! playback in Spotify's own web player (`playback.rs` and `web_player/` in the
//! desktop app, ADR 0004) and for live search (`search.rs`). The safety gate
//! (`gate.rs`, `safety.rs`) is shared by both.
//! Nothing here, or anywhere, downloads or records Spotify's audio.

pub mod gate;
mod isrc;
pub mod page;
mod playlists;
pub mod safety;
mod search;
mod service;
mod session;
mod totp;
mod web;

#[cfg(any(test, feature = "test-support"))]
pub use gate::{AdCounts, MemoryGate};
pub use gate::{AdStep, Gate, GateStore, GateStoreError, Paused, StopReason};
pub use safety::{Seen, classify, navigation_stop};
pub use search::{Login, SpotifySearch};
pub use service::{ImportError, ImportState, ImportStatus, LoginAttempt, LookupError, Spotify};
pub use session::{PageIdentity, Session, session_cookie};

/// The Credential Manager name the session is stored under.
pub const CREDENTIAL_SERVICE: &str = "lumen-spotify";
/// The name a `--list` run uses instead, beside its throwaway library.
pub const LIST_CREDENTIAL_SERVICE: &str = "lumen-spotify-list";

/// The stand-ins other modules' tests build a signed-in service from.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    pub use super::session::fake::session;

    /// The token endpoint's 400 for a TOTP version it no longer takes, as
    /// publicly reported.
    pub const TOTP_REJECTED: &str = r#"{"error":{"code":400,"message":"Unauthorized request",
        "extra":{"_notes":"Usage of this endpoint is not permitted under the Spotify Developer Terms and Developer Policy, and applicable law"}}}"#;
    /// A token reply that marks the TOTP version as expired and grants nothing.
    pub const TOTP_VERSION_EXPIRED: &str = r#"{"clientId":"abc","accessToken":"FAKE-ANONYMOUS",
        "accessTokenExpirationTimestampMs":1,"isAnonymous":true,"totpVerExpired":"error"}"#;
    /// Pathfinder's answer to a persisted query hash it no longer knows.
    pub const QUERY_NOT_FOUND: &str = r#"{"errors":[{"message":"PersistedQueryNotFound",
        "extensions":{"code":"PERSISTED_QUERY_NOT_FOUND"}}]}"#;
    /// What the user is told about either.
    pub const CHANGED: &str = "Spotify changed how its web player works; Lumen needs an update";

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
