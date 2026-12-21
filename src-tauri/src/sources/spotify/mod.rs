//! Spotify. The import, the token flow and live search are in `lumen-core`. What
//! stays here needs the desktop app: the separate playback account
//! (`playback.rs`) and Spotify's own web player in a hidden window
//! (`web_player/`), both ADR 0004.
//! Nothing here, or anywhere, downloads or records Spotify's audio.

mod playback;
pub mod web_player;

pub use lumen_core::sources::spotify::*;
pub use playback::{
    AccountCheck, FreeCheck, PLAYBACK_CREDENTIAL_SERVICE, PLAYBACK_LIST_CREDENTIAL_SERVICE,
    PLAYBACK_LIST_PROFILE, PLAYBACK_PROFILE, PlaybackAccount, PlaybackAttempt, PlaybackError,
    PlaybackStatus, PlayerPage,
};
