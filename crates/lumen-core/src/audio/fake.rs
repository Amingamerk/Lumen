//! An engine tests drive by hand: it records what it is asked, and the test says
//! what it found out.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::{AudioDevice, Engine, EngineError, Equalizer, Media};

#[derive(Debug, Default)]
pub struct Fake {
    pub loads: Vec<(Media, Duration)>,
    pub playing: bool,
    pub volume: u8,
    pub position: Duration,
    pub duration: Duration,
    /// What the next loads answer instead of succeeding.
    pub refuse: Option<EngineError>,
    pub stops: usize,
    /// Whether it was last told to keep the web player's window.
    pub keep: bool,
    /// What it had been told at each stop.
    pub kept_at_stops: Vec<bool>,
    /// What it had been told at each load.
    pub kept_at_loads: Vec<bool>,
    /// What it holds to go on to.
    pub next: Option<Media>,
    /// Every media it was given to go on to, in order.
    pub handed: Vec<Media>,
    /// Whether it refuses what it is given to go on to.
    pub refuses_next: bool,
    pub loudness_normalization: bool,
    pub equalizer: Equalizer,
    pub crossfade_secs: u8,
    pub audio_devices: Vec<AudioDevice>,
    pub audio_device: Option<String>,
    pub refuse_audio_device: bool,
}

/// Clones share the state, so a test keeps one after the player takes another.
#[derive(Debug, Clone, Default)]
pub struct FakeEngine(Arc<Mutex<Fake>>);

impl FakeEngine {
    pub fn fake(&self) -> MutexGuard<'_, Fake> {
        self.0.lock().unwrap()
    }
}

impl Engine for FakeEngine {
    fn load(&mut self, media: &Media, start: Duration) -> Result<(), EngineError> {
        let mut fake = self.fake();
        fake.loads.push((media.clone(), start));
        let keep = fake.keep;
        fake.kept_at_loads.push(keep);
        fake.next = None;
        fake.playing = false;
        fake.position = Duration::ZERO;
        fake.duration = Duration::ZERO;
        if let Some(error) = fake.refuse {
            return Err(error);
        }
        fake.position = start;
        Ok(())
    }

    fn stop(&mut self) {
        let mut fake = self.fake();
        fake.stops += 1;
        let keep = fake.keep;
        fake.kept_at_stops.push(keep);
        fake.next = None;
        fake.playing = false;
        fake.position = Duration::ZERO;
        fake.duration = Duration::ZERO;
    }

    fn set_playing(&mut self, playing: bool) {
        self.fake().playing = playing;
    }

    fn keep_web(&mut self, keep: bool) {
        self.fake().keep = keep;
    }

    fn set_next(&mut self, media: Option<&Media>) -> bool {
        let mut fake = self.fake();
        fake.next = media.filter(|_| !fake.refuses_next).cloned();
        let taken = fake.next.clone();
        fake.handed.extend(taken);
        fake.next.is_some()
    }

    fn follow_next(&mut self) -> bool {
        let mut fake = self.fake();
        if fake.next.take().is_none() {
            return false;
        }
        fake.position = Duration::ZERO;
        fake.duration = Duration::ZERO;
        true
    }

    fn seek(&mut self, position: Duration) {
        self.fake().position = position;
    }

    fn set_volume(&mut self, volume: u8) {
        self.fake().volume = volume;
    }

    fn set_loudness_normalization(&mut self, enabled: bool) {
        self.fake().loudness_normalization = enabled;
    }

    fn set_equalizer(&mut self, equalizer: &Equalizer) {
        self.fake().equalizer = equalizer.clone();
    }

    fn set_crossfade(&mut self, secs: u8) {
        self.fake().crossfade_secs = secs;
    }

    fn audio_devices(&self) -> Vec<AudioDevice> {
        self.fake().audio_devices.clone()
    }

    fn set_audio_device(&mut self, name: &str) -> Result<(), EngineError> {
        let mut fake = self.fake();
        if fake.refuse_audio_device {
            return Err(EngineError::Unplayable);
        }
        fake.audio_device = Some(name.to_owned());
        Ok(())
    }

    fn position(&self) -> Duration {
        self.fake().position
    }

    fn duration(&self) -> Duration {
        self.fake().duration
    }
}
