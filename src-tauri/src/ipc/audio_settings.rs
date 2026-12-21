//! Local playback audio settings owned by Rust and persisted in SQLite:
//! loudness normalization and the six-band equalizer (both libmpv audio filters)
//! and audio output device selection.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use super::library::LibraryHandle;
use super::player::PlayerHandle;
use super::{IpcError, blocking, lock};
use crate::audio::{AudioDevice, Equalizer};
use crate::library::Library;

const LOUDNESS_SETTING: &str = "loudness_normalization";
const EQUALIZER_SETTING: &str = "equalizer";
const AUDIO_DEVICE_SETTING: &str = "audio_device";
pub const DEFAULT_AUDIO_DEVICE: &str = "auto";

/// Emitted whenever the active audio output device changes. Mirrored in `src/lib/ipc/player.ts`.
pub const AUDIO_DEVICE_CHANGED: &str = "audio-device-changed";

/// Runtime state for local libmpv audio preferences.
#[derive(Clone)]
pub struct AudioSettingsHandle {
    loudness_normalization: Arc<AtomicBool>,
    equalizer: Arc<Mutex<Equalizer>>,
    audio_device: Arc<Mutex<String>>,
    saving: Arc<Mutex<()>>,
}

impl Default for AudioSettingsHandle {
    fn default() -> Self {
        Self {
            loudness_normalization: Arc::new(AtomicBool::new(false)),
            equalizer: Arc::default(),
            audio_device: Arc::new(Mutex::new(DEFAULT_AUDIO_DEVICE.to_owned())),
            saving: Arc::default(),
        }
    }
}

impl AudioSettingsHandle {
    /// Restores saved preferences from `library` and applies them to `player`.
    /// Falls back safely to `false` (normalization) and `"auto"` (device) when
    /// settings are missing, unreadable, or the saved device is no longer present.
    pub fn restore(&self, library: Option<&Library>, player: &PlayerHandle) {
        let loudness = read_loudness(library);
        self.loudness_normalization
            .store(loudness, Ordering::SeqCst);
        player.with(|p| p.set_loudness_normalization(loudness));

        let equalizer = read_equalizer(library);
        player.with(|p| p.set_equalizer(&equalizer));
        *lock(&self.equalizer) = equalizer;

        let saved_device = read_audio_device(library);
        let devices = player.with(|p| p.audio_devices());
        let chosen = resolve_restored_device(saved_device.as_deref(), &devices);
        let applied = apply_device_or_fallback(player, &chosen);
        *lock(&self.audio_device) = applied;
    }

    pub fn loudness_normalization(&self) -> bool {
        self.loudness_normalization.load(Ordering::SeqCst)
    }

    pub fn equalizer(&self) -> Equalizer {
        lock(&self.equalizer).clone()
    }

    pub fn audio_device(&self) -> String {
        lock(&self.audio_device).clone()
    }

    fn set_loudness_in(
        &self,
        player: &PlayerHandle,
        library: Option<&Library>,
        enabled: bool,
    ) -> Result<bool, IpcError> {
        let _turn = lock(&self.saving);
        if let Some(library) = library {
            library.set_setting(LOUDNESS_SETTING, if enabled { "on" } else { "off" })?;
        }
        player.with(|p| p.set_loudness_normalization(enabled));
        self.loudness_normalization.store(enabled, Ordering::SeqCst);
        Ok(enabled)
    }

    /// Saves and applies the equalizer, clamped to what it allows. Returns what
    /// was applied.
    fn set_equalizer_in(
        &self,
        player: &PlayerHandle,
        library: Option<&Library>,
        equalizer: Equalizer,
    ) -> Result<Equalizer, IpcError> {
        let _turn = lock(&self.saving);
        let equalizer = equalizer.sanitized();
        if let Some(library) = library {
            library.set_setting(EQUALIZER_SETTING, &equalizer.to_setting())?;
        }
        player.with(|p| p.set_equalizer(&equalizer));
        *lock(&self.equalizer) = equalizer.clone();
        Ok(equalizer)
    }

    fn set_device_in(
        &self,
        player: &PlayerHandle,
        library: Option<&Library>,
        name: &str,
        announce: impl FnOnce(&str),
    ) -> Result<String, IpcError> {
        let _turn = lock(&self.saving);
        let target = name.trim();
        if target.is_empty() {
            return Err(IpcError::AudioDevice(
                "Choose a valid audio output device".to_owned(),
            ));
        }
        if target != DEFAULT_AUDIO_DEVICE {
            let devices = player.with(|p| p.audio_devices());
            if !devices.iter().any(|device| device.name == target) {
                return Err(IpcError::AudioDevice(
                    "That audio output device is no longer available".to_owned(),
                ));
            }
        }
        // Saved first: a failed save leaves the live device as it was. The
        // announcement goes out before the turn ends, so two switches reach the
        // window in the order they happened.
        let previous = self.audio_device();
        if let Some(library) = library {
            library.set_setting(AUDIO_DEVICE_SETTING, target)?;
        }
        if player.with(|p| p.set_audio_device(target)).is_err() {
            if let Some(library) = library {
                let _ = library.set_setting(AUDIO_DEVICE_SETTING, &previous);
            }
            return Err(IpcError::AudioDevice(
                "Could not switch audio output device".to_owned(),
            ));
        }
        let applied = target.to_owned();
        *lock(&self.audio_device) = applied.clone();
        announce(&applied);
        Ok(applied)
    }
}

fn read_loudness(library: Option<&Library>) -> bool {
    library
        .and_then(|library| library.setting(LOUDNESS_SETTING).ok().flatten())
        .is_some_and(|value| value == "on")
}

fn read_equalizer(library: Option<&Library>) -> Equalizer {
    let raw = library.and_then(|library| library.setting(EQUALIZER_SETTING).ok().flatten());
    Equalizer::from_setting(raw.as_deref())
}

fn read_audio_device(library: Option<&Library>) -> Option<String> {
    library
        .and_then(|library| library.setting(AUDIO_DEVICE_SETTING).ok().flatten())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn resolve_restored_device(saved: Option<&str>, devices: &[AudioDevice]) -> String {
    let Some(saved) = saved else {
        return DEFAULT_AUDIO_DEVICE.to_owned();
    };
    if saved == DEFAULT_AUDIO_DEVICE || devices.iter().any(|device| device.name == saved) {
        saved.to_owned()
    } else {
        DEFAULT_AUDIO_DEVICE.to_owned()
    }
}

fn apply_device_or_fallback(player: &PlayerHandle, chosen: &str) -> String {
    if player.with(|p| p.set_audio_device(chosen)).is_ok() {
        return chosen.to_owned();
    }
    if chosen != DEFAULT_AUDIO_DEVICE {
        let _ = player.with(|p| p.set_audio_device(DEFAULT_AUDIO_DEVICE));
    }
    DEFAULT_AUDIO_DEVICE.to_owned()
}

/// Restores persisted audio settings onto the running player and registers the handle.
pub fn start<R: Runtime>(app: &AppHandle<R>, library: Option<&Library>, player: &PlayerHandle) {
    let handle = AudioSettingsHandle::default();
    handle.restore(library, player);
    app.manage(handle);
}

#[tauri::command]
pub fn get_loudness_normalization(settings: State<'_, AudioSettingsHandle>) -> bool {
    settings.loudness_normalization()
}

#[tauri::command]
pub async fn set_loudness_normalization(
    settings: State<'_, AudioSettingsHandle>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    enabled: bool,
) -> Result<bool, IpcError> {
    let (settings, player, library) = (
        settings.inner().clone(),
        player.inner().clone(),
        library.inner().clone(),
    );
    blocking(move || settings.set_loudness_in(&player, Some(library.library()?), enabled)).await
}

#[tauri::command]
pub fn get_equalizer(settings: State<'_, AudioSettingsHandle>) -> Equalizer {
    settings.equalizer()
}

#[tauri::command]
pub async fn set_equalizer(
    settings: State<'_, AudioSettingsHandle>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    equalizer: Equalizer,
) -> Result<Equalizer, IpcError> {
    let (settings, player, library) = (
        settings.inner().clone(),
        player.inner().clone(),
        library.inner().clone(),
    );
    blocking(move || settings.set_equalizer_in(&player, Some(library.library()?), equalizer)).await
}

#[tauri::command]
pub fn get_audio_devices(player: State<'_, PlayerHandle>) -> Vec<AudioDevice> {
    player.with(|p| p.audio_devices())
}

#[tauri::command]
pub fn get_audio_device(settings: State<'_, AudioSettingsHandle>) -> String {
    settings.audio_device()
}

#[tauri::command]
pub async fn set_audio_device<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, AudioSettingsHandle>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    name: String,
) -> Result<String, IpcError> {
    let (settings, player, library) = (
        settings.inner().clone(),
        player.inner().clone(),
        library.inner().clone(),
    );
    blocking(move || {
        settings.set_device_in(&player, Some(library.library()?), &name, |applied| {
            let _ = app.emit(AUDIO_DEVICE_CHANGED, applied);
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::FakeEngine;
    use crate::library::testing::{library_at, memory, reopen};

    fn fake_player(devices: Vec<AudioDevice>) -> (PlayerHandle, FakeEngine) {
        let engine = FakeEngine::default();
        engine.fake().audio_devices = devices;
        let handle = PlayerHandle::with_tracks(
            Box::new(engine.clone()),
            Box::new(crate::audio::FakeTracks::of(1)),
        );
        (handle, engine)
    }

    fn sample_devices() -> Vec<AudioDevice> {
        vec![
            AudioDevice {
                name: "auto".to_owned(),
                description: "Autoselect device".to_owned(),
            },
            AudioDevice {
                name: "wasapi/{speakers}".to_owned(),
                description: "Speakers (Realtek)".to_owned(),
            },
            AudioDevice {
                name: "wasapi/{headphones}".to_owned(),
                description: "Headphones (USB DAC)".to_owned(),
            },
        ]
    }

    #[test]
    fn loudness_normalization_defaults_off_and_persists_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let (player, engine) = fake_player(sample_devices());
        let settings = AudioSettingsHandle::default();

        settings.restore(Some(&library), &player);
        assert!(!settings.loudness_normalization());
        assert!(!engine.fake().loudness_normalization);

        assert!(
            settings
                .set_loudness_in(&player, Some(&library), true)
                .unwrap()
        );
        assert!(settings.loudness_normalization());
        assert!(engine.fake().loudness_normalization);
        drop(library);

        let (player_after, engine_after) = fake_player(sample_devices());
        let restored = AudioSettingsHandle::default();
        restored.restore(Some(&reopen(&path)), &player_after);
        assert!(restored.loudness_normalization());
        assert!(engine_after.fake().loudness_normalization);
    }

    fn rock() -> Equalizer {
        Equalizer {
            enabled: true,
            preset: "Rock".to_owned(),
            bands: [5.0, 3.0, -2.0, -1.0, 3.0, 5.0],
        }
    }

    #[test]
    fn equalizer_defaults_off_flat_and_persists_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let (player, engine) = fake_player(sample_devices());
        let settings = AudioSettingsHandle::default();

        settings.restore(Some(&library), &player);
        assert_eq!(settings.equalizer(), Equalizer::default());
        assert_eq!(engine.fake().equalizer, Equalizer::default());

        let applied = settings
            .set_equalizer_in(&player, Some(&library), rock())
            .unwrap();
        assert_eq!(applied, rock());
        assert_eq!(settings.equalizer(), rock());
        assert_eq!(engine.fake().equalizer, rock());
        drop(library);

        let (player_after, engine_after) = fake_player(sample_devices());
        let restored = AudioSettingsHandle::default();
        restored.restore(Some(&reopen(&path)), &player_after);
        assert_eq!(restored.equalizer(), rock());
        assert_eq!(engine_after.fake().equalizer, rock());
    }

    #[test]
    fn equalizer_is_clamped_and_kept_apart_from_loudness() {
        let (library, _) = memory();
        let (player, engine) = fake_player(sample_devices());
        let settings = AudioSettingsHandle::default();
        settings.restore(Some(&library), &player);
        settings
            .set_loudness_in(&player, Some(&library), true)
            .unwrap();

        let wild = Equalizer {
            enabled: true,
            preset: "Custom".to_owned(),
            bands: [40.0, -40.0, 0.0, 0.0, 0.0, 0.0],
        };
        let applied = settings
            .set_equalizer_in(&player, Some(&library), wild)
            .unwrap();
        assert_eq!(applied.bands, [12.0, -12.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(engine.fake().loudness_normalization);

        settings
            .set_loudness_in(&player, Some(&library), false)
            .unwrap();
        assert_eq!(engine.fake().equalizer, applied);
        assert!(!engine.fake().loudness_normalization);
        assert_eq!(settings.equalizer(), applied);
    }

    #[test]
    fn an_unreadable_saved_equalizer_restores_as_the_default() {
        let (library, _) = memory();
        library.set_setting(EQUALIZER_SETTING, "{broken").unwrap();
        let (player, engine) = fake_player(sample_devices());
        let settings = AudioSettingsHandle::default();
        settings.restore(Some(&library), &player);
        assert_eq!(settings.equalizer(), Equalizer::default());
        assert_eq!(engine.fake().equalizer, Equalizer::default());
    }

    #[test]
    fn audio_device_persists_and_falls_back_to_auto_when_unplugged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let (player, engine) = fake_player(sample_devices());
        let settings = AudioSettingsHandle::default();
        settings.restore(Some(&library), &player);
        assert_eq!(settings.audio_device(), "auto");

        let chosen = settings
            .set_device_in(&player, Some(&library), "wasapi/{headphones}", |_| {})
            .unwrap();
        assert_eq!(chosen, "wasapi/{headphones}");
        assert_eq!(
            engine.fake().audio_device.as_deref(),
            Some("wasapi/{headphones}")
        );
        drop(library);

        // Present on next launch: restored.
        let (player_same, engine_same) = fake_player(sample_devices());
        let restored = AudioSettingsHandle::default();
        restored.restore(Some(&reopen(&path)), &player_same);
        assert_eq!(restored.audio_device(), "wasapi/{headphones}");
        assert_eq!(
            engine_same.fake().audio_device.as_deref(),
            Some("wasapi/{headphones}")
        );

        // Missing on next launch: safely falls back to "auto".
        let only_speakers = vec![sample_devices()[0].clone(), sample_devices()[1].clone()];
        let (player_missing, engine_missing) = fake_player(only_speakers);
        let fallback = AudioSettingsHandle::default();
        fallback.restore(Some(&reopen(&path)), &player_missing);
        assert_eq!(fallback.audio_device(), "auto");
        assert_eq!(engine_missing.fake().audio_device.as_deref(), Some("auto"));
    }

    #[test]
    fn rejects_unknown_or_empty_audio_device() {
        let (library, _) = memory();
        let (player, _) = fake_player(sample_devices());
        let settings = AudioSettingsHandle::default();

        assert!(
            settings
                .set_device_in(&player, Some(&library), "", |_| {})
                .is_err()
        );
        assert!(
            settings
                .set_device_in(&player, Some(&library), "wasapi/{missing}", |_| {})
                .is_err()
        );
        assert_eq!(settings.audio_device(), "auto");
    }

    #[test]
    fn the_device_change_is_announced_while_the_switch_still_holds_its_turn() {
        let (library, _) = memory();
        let (player, engine) = fake_player(sample_devices());
        let settings = AudioSettingsHandle::default();
        let mut seen = Vec::new();

        settings
            .set_device_in(&player, Some(&library), "wasapi/{speakers}", |name| {
                seen.push((
                    name.to_owned(),
                    settings.saving.try_lock().is_err(),
                    library.setting(AUDIO_DEVICE_SETTING).unwrap(),
                    engine.fake().audio_device.clone(),
                ));
            })
            .unwrap();

        let speakers = "wasapi/{speakers}".to_owned();
        assert_eq!(
            seen,
            [(
                speakers.clone(),
                true,
                Some(speakers.clone()),
                Some(speakers)
            )]
        );
    }

    #[test]
    fn a_refused_switch_announces_nothing_and_keeps_the_saved_device() {
        let (library, _) = memory();
        let (player, engine) = fake_player(sample_devices());
        let settings = AudioSettingsHandle::default();
        settings
            .set_device_in(&player, Some(&library), "wasapi/{speakers}", |_| {})
            .unwrap();
        engine.fake().refuse_audio_device = true;
        let mut announced = false;

        let refused =
            settings.set_device_in(&player, Some(&library), "wasapi/{headphones}", |_| {
                announced = true;
            });

        assert!(refused.is_err());
        assert!(!announced);
        assert_eq!(settings.audio_device(), "wasapi/{speakers}");
        assert_eq!(
            library.setting(AUDIO_DEVICE_SETTING).unwrap().as_deref(),
            Some("wasapi/{speakers}")
        );
    }
}
