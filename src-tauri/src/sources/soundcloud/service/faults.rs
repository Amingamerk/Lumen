use crate::catalog::Unplayable;
use crate::sources::youtube::{GateError, ServiceError};

/// Why a song gave no stream. Fixed texts only: the user is shown them.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum StreamFault {
    #[error("this song has no valid SoundCloud id")]
    BadId,
    #[error("not signed in to SoundCloud")]
    Disconnected,
    #[error("the SoundCloud sign-in has expired. Log in again")]
    Expired,
    #[error("SoundCloud asked Lumen to slow down")]
    RateLimited,
    #[error("SoundCloud asked for a check that Lumen cannot pass")]
    BotCheck,
    #[error("requests to SoundCloud are paused")]
    Paused,
    #[error("the request is no longer wanted")]
    Superseded,
    #[error("Lumen could not reach SoundCloud")]
    Offline,
    #[error("SoundCloud did not answer as expected")]
    Unexpected,
    #[error("Lumen could not read SoundCloud's web player, so it may need an update")]
    NoClientId,
    #[error("Lumen could not save the SoundCloud sign-in")]
    Unsaved,
    /// Credential Manager did not answer. The session may well be there.
    #[error("Lumen could not read the SoundCloud sign-in")]
    Unreadable,
    #[error("the audio was on an unexpected server")]
    UnexpectedHost,
    /// An empty reply to a request for several songs by id: all of them may be
    /// gone, or the reply is wrong.
    #[error("SoundCloud gave none of the songs asked for")]
    NoSongs,
    /// The song, or the playlist asked for, cannot be had.
    #[error("{}", barred(.0))]
    Barred(Unplayable),
}

fn barred(why: &Unplayable) -> &'static str {
    match why {
        Unplayable::Preview => "SoundCloud only lets Lumen play a preview of this song",
        Unplayable::Blocked => "this song is not available here on SoundCloud",
        Unplayable::Refused => "SoundCloud does not let Lumen play this song",
        Unplayable::Gone => "this song is no longer on SoundCloud",
    }
}

impl StreamFault {
    /// Whether asking again for the same song could end better.
    pub fn worth_retrying(self) -> bool {
        matches!(
            self,
            Self::Offline | Self::Unexpected | Self::UnexpectedHost | Self::Unreadable
        )
    }

    /// Whether the song is the problem, so that the next one may do better.
    pub fn is_about_the_song(self) -> bool {
        matches!(
            self,
            Self::BadId | Self::Unexpected | Self::UnexpectedHost | Self::Barred(_)
        )
    }
}

/// Why a check gave nothing. Fixed texts only: they reach the UI.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub(super) enum Failure {
    #[error("SoundCloud asked Lumen to slow down")]
    RateLimited,
    #[error("SoundCloud asked for a check that Lumen cannot pass")]
    BotCheck,
    #[error("SoundCloud refused the sign-in")]
    Refused,
    #[error("Lumen could not reach SoundCloud")]
    Offline,
    #[error("SoundCloud did not answer as expected")]
    Unexpected,
    #[error("Lumen could not read SoundCloud's web player, so it may need an update")]
    NoClientId,
    #[error("Lumen could not save the SoundCloud sign-in")]
    Unsaved,
    #[error("Lumen could not read the SoundCloud sign-in")]
    Unreadable,
    /// The web player's pages, read for its id, did not answer as expected.
    #[error("SoundCloud did not answer as expected")]
    PlayerUnexpected,
    /// The session was replaced or removed meanwhile.
    #[error("the SoundCloud sign-in changed")]
    Superseded,
    #[error("{0}")]
    Gate(GateError),
    /// The track or one of its addresses is not there.
    #[error("the song is not on SoundCloud any more")]
    Gone,
    #[error("{}", barred(.0))]
    Barred(Unplayable),
    #[error("the audio was on an unexpected server")]
    UnexpectedHost,
    #[error("SoundCloud gave none of the songs asked for")]
    NoSongs,
}

impl Failure {
    /// What the UI says about it. The gate's notice and the account's state
    /// already tell the rest.
    pub(super) fn problem(self) -> Option<String> {
        match self {
            Self::Offline
            | Self::Unexpected
            | Self::PlayerUnexpected
            | Self::NoClientId
            | Self::Unsaved
            | Self::Unreadable => Some(self.to_string()),
            Self::RateLimited
            | Self::BotCheck
            | Self::Refused
            | Self::Superseded
            | Self::Gone
            | Self::Barred(_)
            | Self::UnexpectedHost
            | Self::NoSongs
            | Self::Gate(_) => None,
        }
    }
}

impl From<Failure> for StreamFault {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::RateLimited | Failure::Gate(GateError::CoolingDown) => Self::RateLimited,
            Failure::BotCheck => Self::BotCheck,
            // The second refusal has expired the session.
            Failure::Refused => Self::Expired,
            Failure::Offline => Self::Offline,
            Failure::Unexpected | Failure::PlayerUnexpected => Self::Unexpected,
            Failure::NoClientId => Self::NoClientId,
            Failure::Unsaved => Self::Unsaved,
            Failure::Unreadable => Self::Unreadable,
            Failure::Superseded | Failure::Gate(GateError::Superseded) => Self::Superseded,
            Failure::Gate(GateError::Paused) => Self::Paused,
            Failure::UnexpectedHost => Self::UnexpectedHost,
            Failure::NoSongs => Self::NoSongs,
            Failure::Gone => Self::Barred(Unplayable::Gone),
            Failure::Barred(why) => Self::Barred(why),
        }
    }
}

impl From<Failure> for ServiceError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::RateLimited => Self::RateLimited,
            Failure::BotCheck => Self::Blocked,
            // The second refusal has expired the session.
            Failure::Refused => Self::Expired,
            Failure::Offline => Self::Offline,
            Failure::Unexpected => Self::Unexpected,
            Failure::PlayerUnexpected | Failure::NoClientId => Self::NoClientId,
            Failure::Unsaved => Self::Unsaved,
            Failure::Unreadable => Self::Unreadable,
            Failure::Superseded => Self::Gate(GateError::Superseded),
            Failure::Gate(refused) => Self::Gate(refused),
            // Only the requests for songs can say these.
            Failure::Gone | Failure::Barred(_) | Failure::UnexpectedHost | Failure::NoSongs => {
                Self::Unexpected
            }
        }
    }
}
