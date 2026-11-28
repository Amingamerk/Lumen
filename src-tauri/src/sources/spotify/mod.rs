//! Spotify, for metadata only: the liked songs are imported into the library
//! with a read-only session that is forgotten when no import work is pending.
//! Nothing here, or anywhere, gets audio from Spotify.

mod page;
mod service;
mod session;
mod totp;
mod web;

pub use service::{ImportError, ImportStatus, LoginAttempt, Spotify};
pub use session::{PageIdentity, Session, session_cookie};

/// The Credential Manager name the session is stored under.
pub const CREDENTIAL_SERVICE: &str = "lumen-spotify";
