//! SoundCloud: the session a login window captured, the public `client_id` its
//! web player uses, and the one gate every request passes. All of it is
//! unofficial and stays in this module.

mod scrape;
mod search;
mod service;
mod session;
mod source;
mod stream;
mod web;

pub use service::{LoginAttempt, SoundCloud, Status};
pub use session::{PageIdentity, Session, token_cookie};

/// The Credential Manager name the session is stored under.
pub const CREDENTIAL_SERVICE: &str = "lumen-soundcloud";
/// The name a `--list` run uses instead, beside its throwaway library.
pub const LIST_CREDENTIAL_SERVICE: &str = "lumen-soundcloud-list";
