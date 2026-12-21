//! The seam to whatever makes the sound.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::equalizer::Equalizer;

/// One audio output device reported by the local audio engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub name: String,
    pub description: String,
}

/// What an engine is asked to play. Resolving happens before this.
#[derive(Clone, PartialEq, Eq)]
pub enum Media {
    /// A file on this computer.
    File(PathBuf),
    /// A Stream URL and the headers it must be fetched with.
    Stream {
        url: String,
        headers: Vec<(String, String)>,
        /// Unix seconds after which the URL stops working, if it says.
        expires_at: Option<u64>,
    },
    /// A Spotify song, played inside Spotify's own web player (ADR 0004). The
    /// id is its public base62 track id; the title is the one Spotify gave it,
    /// which the page must show too.
    Spotify { track_id: String, title: String },
}

/// Never shows a Stream URL or its headers, so neither can end up in a log.
impl fmt::Debug for Media {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => f.debug_tuple("File").field(path).finish(),
            Self::Stream { .. } => f.write_str("Stream(..)"),
            Self::Spotify { track_id, .. } => f.debug_tuple("Spotify").field(track_id).finish(),
        }
    }
}

/// Why media could not be loaded. It carries nothing from the engine, whose own
/// messages can hold a Stream URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    #[error("the file was not found")]
    NotFound,
    #[error("this audio cannot be played")]
    Unplayable,
}

/// What actually makes sound: libmpv in the app, stand-ins in tests.
pub trait Engine: Send {
    /// Takes new media in place of the old, paused at `start`. On an error
    /// nothing is left loaded.
    fn load(&mut self, media: &Media, start: Duration) -> Result<(), EngineError>;
    /// Lets go of the media. Nothing is loaded afterwards.
    fn stop(&mut self);
    fn set_playing(&mut self, playing: bool);
    /// Takes the media to go on to, with no gap, once the current one ends by
    /// itself, in place of any taken before; `None` only drops that. The engine
    /// may fetch the start of it once the current one is all read. [`Self::load`]
    /// and [`Self::stop`] drop it too. Whether it holds the media now.
    fn set_next(&mut self, _media: Option<&Media>) -> bool {
        false
    }
    /// Asked after [`EngineEvent::Ended`]: whether the engine has gone on to the
    /// media it took with [`Self::set_next`]. From then on the position and the
    /// duration are that media's, and [`EngineEvent::Loaded`] follows.
    fn follow_next(&mut self) -> bool {
        false
    }
    /// Whether the web player's window is to stay once nothing is loaded in it,
    /// as the song that plays next is one of its own. It says nothing of what is
    /// loaded.
    fn keep_web(&mut self, _keep: bool) {}
    /// The caller clamps to the duration.
    fn seek(&mut self, position: Duration);
    /// From 0 to 100.
    fn set_volume(&mut self, volume: u8);
    /// Enables or disables loudness normalization on the local audio engine.
    fn set_loudness_normalization(&mut self, _enabled: bool) {}
    /// Sets the equalizer on the local audio engine. It composes with loudness
    /// normalization: changing one never undoes the other.
    fn set_equalizer(&mut self, _equalizer: &Equalizer) {}
    /// Sets the crossfade, in seconds (`0` is off, held to
    /// [`super::MAX_CROSSFADE_SECS`]): with it on, the engine lets the media taken
    /// with [`Self::set_next`] fade in over the end of the current one. It
    /// changes nothing of what is loaded now.
    fn set_crossfade(&mut self, _secs: u8) {}
    /// Audio output devices reported by the local audio engine.
    fn audio_devices(&self) -> Vec<AudioDevice> {
        Vec::new()
    }
    /// Selects an audio output device by its engine name (for example `"auto"`).
    fn set_audio_device(&mut self, _name: &str) -> Result<(), EngineError> {
        Ok(())
    }
    fn position(&self) -> Duration;
    /// Zero while unknown.
    fn duration(&self) -> Duration;
}

impl<E: Engine + ?Sized> Engine for Box<E> {
    fn load(&mut self, media: &Media, start: Duration) -> Result<(), EngineError> {
        (**self).load(media, start)
    }

    fn stop(&mut self) {
        (**self).stop();
    }

    fn set_playing(&mut self, playing: bool) {
        (**self).set_playing(playing);
    }

    fn set_next(&mut self, media: Option<&Media>) -> bool {
        (**self).set_next(media)
    }

    fn follow_next(&mut self) -> bool {
        (**self).follow_next()
    }

    fn keep_web(&mut self, keep: bool) {
        (**self).keep_web(keep);
    }

    fn seek(&mut self, position: Duration) {
        (**self).seek(position);
    }

    fn set_volume(&mut self, volume: u8) {
        (**self).set_volume(volume);
    }

    fn set_loudness_normalization(&mut self, enabled: bool) {
        (**self).set_loudness_normalization(enabled);
    }

    fn set_equalizer(&mut self, equalizer: &Equalizer) {
        (**self).set_equalizer(equalizer);
    }

    fn set_crossfade(&mut self, secs: u8) {
        (**self).set_crossfade(secs);
    }

    fn audio_devices(&self) -> Vec<AudioDevice> {
        (**self).audio_devices()
    }

    fn set_audio_device(&mut self, name: &str) -> Result<(), EngineError> {
        (**self).set_audio_device(name)
    }

    fn position(&self) -> Duration {
        (**self).position()
    }

    fn duration(&self) -> Duration {
        (**self).duration()
    }
}

/// The only way progress, the end and failures reach the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineEvent {
    /// Whoever plays the media is up and now opens it. Only the web player
    /// says so: libmpv opens as soon as it is given something.
    Opening,
    /// The media is open and can play.
    Loaded,
    /// The length became known or changed.
    Duration,
    Progress,
    Ended,
    /// Loading or playing went wrong.
    Failed,
}
