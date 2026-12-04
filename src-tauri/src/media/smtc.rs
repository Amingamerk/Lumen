//! The Windows System Media Transport Controls, through `souvlaki`.

use std::path::Path;
use std::time::Duration;

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};
use windows::Media::{
    MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsTimelineProperties,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;

use super::{Backend, Key, Metadata, Playback};

#[derive(Debug, thiserror::Error)]
pub enum SmtcError {
    #[error("the media controls failed: {0}")]
    Controls(#[from] souvlaki::Error),
    #[error("the media overlay failed: {0}")]
    Windows(#[from] windows::core::Error),
}

pub struct Smtc {
    controls: MediaControls,
    /// The same controls as `souvlaki` holds: it cannot empty what is shown.
    window: SystemMediaTransportControls,
}

impl Smtc {
    /// Takes the media controls of the window `hwnd` and hands each press to
    /// `pressed`, on a thread of Windows' own.
    pub fn new(hwnd: isize, pressed: impl Fn(Key) + Send + 'static) -> Result<Self, SmtcError> {
        let hwnd = hwnd as *mut std::ffi::c_void;
        let mut controls = MediaControls::new(PlatformConfig {
            dbus_name: "lumen",
            display_name: "Lumen",
            hwnd: Some(hwnd),
        })?;
        controls.attach(move |event| {
            if let Some(key) = key(&event) {
                pressed(key);
            }
        })?;
        let interop = windows::core::factory::<
            SystemMediaTransportControls,
            ISystemMediaTransportControlsInterop,
        >()?;
        // SAFETY: `hwnd` is the app's main window, which Windows checks; the
        // call only reads the handle.
        let window: SystemMediaTransportControls = unsafe { interop.GetForWindow(HWND(hwnd)) }?;
        // `souvlaki` turns these on, and Lumen does nothing with them.
        window.SetIsFastForwardEnabled(false)?;
        window.SetIsRewindEnabled(false)?;
        Ok(Self { controls, window })
    }

    /// Lets go of the keys and takes the overlay down.
    pub fn detach(&mut self) {
        // The window may be gone already, and the controls with it.
        let _ = self.controls.detach();
    }

    /// `souvlaki` only sets what it is given, so an old picture would stay.
    fn empty(&self) -> windows::core::Result<()> {
        let display = self.window.DisplayUpdater()?;
        display.ClearAll()?;
        display.SetType(MediaPlaybackType::Music)
    }

    /// `souvlaki` keeps the last song's length: this puts all zeros in its
    /// place.
    fn empty_timeline(&self) -> windows::core::Result<()> {
        let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
        self.window.UpdateTimelineProperties(&timeline)
    }

    fn set(&mut self, metadata: &Metadata, art: Option<&Path>) -> Result<(), SmtcError> {
        // `souvlaki` takes everything after the scheme as a Windows path.
        let cover = art.map(|path| format!("file://{}", path.display()));
        self.controls.set_metadata(MediaMetadata {
            title: Some(&metadata.title),
            artist: Some(&metadata.artists),
            album: None,
            cover_url: cover.as_deref(),
            duration: Some(Duration::from_millis(metadata.duration_ms.into())),
        })?;
        Ok(())
    }
}

impl Backend for Smtc {
    fn show(&mut self, metadata: &Metadata) {
        let art = metadata.art.as_deref();
        let shown = self.empty().map_err(SmtcError::from).and_then(|()| {
            self.set(metadata, art).or_else(|error| match art {
                // The words are worth showing without a picture.
                Some(_) => self.set(metadata, None),
                None => Err(error),
            })
        });
        report(shown);
    }

    fn playback(&mut self, playback: Playback) {
        let progress = Some(MediaPosition(Duration::from_millis(
            playback.position_ms.into(),
        )));
        let playback = match playback.playing {
            true => MediaPlayback::Playing { progress },
            false => MediaPlayback::Paused { progress },
        };
        report(self.controls.set_playback(playback).map_err(Into::into));
    }

    fn clear(&mut self) {
        report(
            self.empty()
                .and_then(|()| self.window.DisplayUpdater()?.Update())
                .map_err(Into::into),
        );
        report(
            self.controls
                .set_playback(MediaPlayback::Stopped)
                .map_err(Into::into),
        );
        // After the playback, which pushes the old timeline again.
        report(self.empty_timeline().map_err(Into::into));
    }
}

fn report(outcome: Result<(), SmtcError>) {
    // The overlay is best effort: playback goes on without it.
    if let Err(error) = outcome {
        tracing::warn!("media overlay: {error}");
    }
}

/// The presses Lumen acts on.
fn key(event: &MediaControlEvent) -> Option<Key> {
    match event {
        MediaControlEvent::Play => Some(Key::Play),
        MediaControlEvent::Pause | MediaControlEvent::Stop => Some(Key::Pause),
        MediaControlEvent::Toggle => Some(Key::Toggle),
        MediaControlEvent::Next => Some(Key::Next),
        MediaControlEvent::Previous => Some(Key::Previous),
        MediaControlEvent::SetPosition(MediaPosition(to)) => Some(Key::Seek(*to)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overlays_seek_bar_asks_for_a_place_in_the_song() {
        let to = Duration::from_secs(42);

        let asked = key(&MediaControlEvent::SetPosition(MediaPosition(to)));

        assert_eq!(asked, Some(Key::Seek(to)));
    }
}
