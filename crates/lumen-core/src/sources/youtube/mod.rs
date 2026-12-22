//! YouTube Music: the signed-in session, where it is kept, and the one gate its
//! requests pass.

mod account;
mod auth;
mod client;
mod cookies;
mod gate;
mod http;
mod import;
mod radio;
mod search;
mod service;
mod session;
mod source;
mod transport;

pub use account::{Account, AccountStatus, Generation, LoginAttempt};
pub use cookies::Cookie;
// The gate and the network seam serve Spotify and SoundCloud too, each with a
// state file of its own.
pub use gate::{
    Gate, GateClock, GateError, GateView, Kind, Lane, Link, PauseReason, SystemClock,
    UNATTENDED_COOL_DOWNS, Verdict, in_background, inherit,
};
pub use http::HttpTransport;
pub use import::Import;
pub use search::{Cache as SearchCache, Parsed, SongHit, key as search_key};
#[cfg(any(test, feature = "test-support"))]
pub use service::Check;
pub use service::{ServiceError, ServiceStatus, YouTube};
pub use session::{ORIGIN, PageIdentity, Session, is_signed_in};
pub use transport::{Request, Response, Transport, TransportError};

/// The Credential Manager name the session is stored under.
pub const CREDENTIAL_SERVICE: &str = "lumen-youtube-music";

/// The stand-ins other modules' tests build a service from.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    pub use super::gate::{FOLLOW_GAP, FakeClock, TempDir};
    pub use super::search::song_reply;
    pub use super::session::fake::{cookie, music_page, signed_in_cookies};
    pub use super::transport::fake::FakeTransport;
}
