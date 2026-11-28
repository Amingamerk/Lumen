//! Spotify, for metadata only: the liked songs and playlists are imported into
//! the library with a read-only session that is forgotten when no import work is pending.
//! Nothing here, or anywhere, gets audio from Spotify.

mod page;
mod playlists;
mod service;
mod session;
mod totp;
mod web;

pub use service::{ImportError, ImportStatus, LoginAttempt, Spotify};
pub use session::{PageIdentity, Session, session_cookie};

/// The Credential Manager name the session is stored under.
pub const CREDENTIAL_SERVICE: &str = "lumen-spotify";
/// The name a `--list` run uses instead, beside its throwaway library.
pub const LIST_CREDENTIAL_SERVICE: &str = "lumen-spotify-list";
