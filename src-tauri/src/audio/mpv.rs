//! libmpv behind the [`Engine`] seam. Commands go in through [`MpvEngine`];
//! what happens comes out of [`MpvEvents`], on a thread of its own.
//!
//! mpv's log is never requested, and nothing mpv says leaves this module: its
//! messages hold Stream URLs.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use crate::sync::lock;
use std::time::{Duration, Instant};

use libmpv2::events::Event;
use libmpv2::{Format, Mpv, mpv_end_file_reason};

use lumen_core::audio::{can_crossfade, clamp_crossfade_secs};

use super::crossfade::{Crossfade, Primary, current, retire};
use super::local::local_path;
use super::mpv_events::{Timeline, time, translate};
use super::{AudioDevice, Engine, EngineError, EngineEvent, Equalizer, Media, audio_filter};

/// Audio only with small buffers (docs/PROJECT.md section 2), and nothing read
/// from the user's mpv setup.
const OPTIONS: &[(&str, &str)] = &[
    ("vid", "no"),
    ("audio-display", "no"),
    ("demuxer-max-bytes", "8MiB"),
    ("demuxer-max-back-bytes", "1MiB"),
    ("cache-secs", "20"),
    // The next song, once taken, is opened as the current one is all read, so
    // there is no gap between them (docs/PROJECT.md section 3c).
    ("prefetch-playlist", "yes"),
    ("config", "no"),
    ("load-scripts", "no"),
    // Lumen resolves streams itself.
    ("ytdl", "no"),
    ("osc", "no"),
    ("load-stats-overlay", "no"),
    ("load-osd-console", "no"),
    ("load-auto-profiles", "no"),
    ("sub-auto", "no"),
    ("audio-file-auto", "no"),
    ("cover-art-auto", "no"),
    ("terminal", "no"),
    ("input-default-bindings", "no"),
    // The media keys are Lumen's own (Milestone 4).
    ("input-media-keys", "no"),
    ("tls-verify", "yes"),
    ("audio-client-name", "Lumen"),
];

/// A song a crossfade is to fade into.
#[derive(Clone)]
struct Staged {
    target: String,
    headers: Vec<(String, String)>,
}

/// How a command to mpv went.
type Done = libmpv2::Result<()>;

/// libmpv's codes only: no paths or URLs.
#[derive(Debug, thiserror::Error)]
#[error("libmpv could not start: {0}")]
pub struct MpvStartError(#[from] libmpv2::Error);

pub struct MpvEngine {
    /// The deck that plays. A crossfade swaps another in for it.
    primary: Primary,
    crossfade: Arc<Crossfade>,
    /// The song held for a crossfade, in place of `next`: it is not in mpv's
    /// playlist, as mpv would go on to it at once, but on a deck of its own.
    staged: Option<Staged>,
    timeline: Arc<Mutex<Timeline>>,
    /// Counts the media: a load, a stop and a gapless handover each begin
    /// another. Changed and stamped under the timeline lock only.
    epoch: Arc<AtomicU64>,
    /// Restored for media that brings no `User-Agent` of its own.
    user_agent: String,
    /// What mpv was last told to play, and to go on to. Either can be a Stream
    /// URL.
    current: Option<String>,
    next: Option<String>,
    /// What the audio filter chain (`af`) is built from: loudness
    /// normalization and the equalizer each keep their own setting, so
    /// changing one never undoes the other.
    loudness: bool,
    equalizer: Equalizer,
    /// The chain mpv holds now: an unchanged one is not sent again, as mpv
    /// restarts the audio chain for every set.
    filters: String,
}

impl MpvEngine {
    pub fn new() -> Result<(Self, MpvEvents), MpvStartError> {
        Self::start(&[])
    }

    /// Plays to nowhere, in real time: no audio device is opened.
    #[cfg(test)]
    pub fn silent() -> Result<(Self, MpvEvents), MpvStartError> {
        Self::start(&[("ao", "null")])
    }

    fn start(extra: &[(&str, &str)]) -> Result<(Self, MpvEvents), MpvStartError> {
        let mpv = new_mpv(extra)?;
        mpv.observe_property("time-pos", Format::Double, 1)?;
        mpv.observe_property("duration", Format::Double, 2)?;
        let user_agent = mpv.get_property::<String>("user-agent")?;
        let primary: Primary = Arc::new(RwLock::new(Arc::new(mpv)));
        let owned = extra
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let crossfade = Crossfade::new(Arc::clone(&primary), owned, user_agent.clone());
        let timeline = Arc::default();
        let epoch: Arc<AtomicU64> = Arc::default();
        let events = MpvEvents {
            crossfade: Arc::clone(&crossfade),
            primary: Arc::clone(&primary),
            timeline: Arc::clone(&timeline),
            epoch: Arc::clone(&epoch),
        };
        let engine = Self {
            primary,
            crossfade,
            staged: None,
            timeline,
            epoch,
            user_agent,
            current: None,
            next: None,
            loudness: false,
            equalizer: Equalizer::default(),
            filters: String::new(),
        };
        Ok((engine, events))
    }

    /// The deck that plays now.
    fn mpv(&self) -> Arc<Mpv> {
        current(&self.primary)
    }

    /// Sets the whole `af` chain from both settings. mpv rebuilds the filters
    /// at once, also for what is playing.
    fn apply_audio_filters(&mut self) {
        let chain = audio_filter(self.loudness, &self.equalizer);
        if chain != self.filters && self.mpv().set_property("af", chain.as_str()).is_ok() {
            self.crossfade.set_filters(&chain);
            self.filters = chain;
        }
    }

    fn open(&mut self, media: &Media, start: Duration) -> Result<(), EngineError> {
        let (target, headers) = source(media)?;
        self.begin(Timeline::opening_at(start));
        load_into(&self.mpv(), &self.user_agent, &target, headers, start)
            .map_err(|_| EngineError::Unplayable)?;
        self.current = Some(target);
        Ok(())
    }

    /// Puts `media` behind what is playing. The headers and the start hold for
    /// whatever mpv opens from now on; what is open keeps its own.
    fn append(&self, target: &str, headers: &[(String, String)]) -> Done {
        let mpv = self.mpv();
        apply_headers(&mpv, &self.user_agent, headers)?;
        set_start(&mpv, Duration::ZERO)?;
        mpv.command("loadfile", &[target, "append"])
    }

    /// Whether mpv is still on what it was last told to play: it has not gone
    /// past its end.
    fn still_on_current(&self) -> bool {
        let playing = self.mpv().get_property::<String>("path").ok();
        self.current.is_some() && playing == self.current
    }

    /// Drops what mpv was to go on to. What it already fetched of that is freed
    /// when it next opens a file: it has no command to cancel it sooner.
    ///
    /// If mpv has already gone on to it and [`EngineEvent::Ended`] is not handled
    /// yet, `playlist-clear` keeps the dropped song as the current one. The
    /// window is tiny, and the next load replaces it.
    fn take_back_next(&mut self) {
        self.unstage();
        if self.next.take().is_some() {
            // mpv refuses only when it is shutting down.
            let _ = self.mpv().command("playlist-clear", &[]);
        }
    }

    /// Lets go of a song held for a crossfade, and of the deck it was given.
    /// What fades out is back at the user's volume.
    fn unstage(&mut self) {
        self.staged = None;
        self.crossfade.cancel();
    }

    /// Forgets the media. mpv has been told to stop.
    fn forget(&mut self) {
        self.unstage();
        self.current = None;
        self.next = None;
        self.begin(Timeline::default());
    }

    /// Starts over for other media, or for none: whatever was heard of the
    /// media before is stale from here on.
    fn begin(&self, fresh: Timeline) {
        let mut timeline = self.timeline();
        *timeline = fresh;
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn timeline(&self) -> MutexGuard<'_, Timeline> {
        lock(&self.timeline)
    }

    /// Ends [`MpvEvents`] without dropping the engine. Whoever reads the events
    /// can then let go of the player that owns it.
    pub fn shutdown_handle(&self) -> MpvShutdown {
        MpvShutdown {
            primary: Arc::clone(&self.primary),
            crossfade: Arc::clone(&self.crossfade),
        }
    }
}

/// Tells mpv to quit, so its event thread can end.
pub struct MpvShutdown {
    primary: Primary,
    crossfade: Arc<Crossfade>,
}

impl MpvShutdown {
    pub fn shut_down(&self) {
        self.crossfade.cancel();
        // mpv refuses only when it is already shutting down.
        let _ = current(&self.primary).command("quit", &[]);
    }
}

impl Engine for MpvEngine {
    fn load(&mut self, media: &Media, start: Duration) -> Result<(), EngineError> {
        // `loadfile` clears mpv's playlist, and so what was to follow.
        self.next = None;
        self.staged = None;
        // Paused first: the deck fading out must not come back to the full
        // volume while it still plays.
        self.crossfade.cancel_for_load();
        self.open(media, start).inspect_err(|_| {
            // Nothing may keep playing under a track that failed.
            let _ = self.mpv().command("stop", &[]);
            self.forget();
        })
    }

    fn stop(&mut self) {
        // mpv refuses only when it is shutting down. Stopped before the fade is
        // cancelled, so its volume comes back to a deck that plays nothing.
        let _ = self.mpv().command("stop", &[]);
        self.forget();
    }

    fn set_next(&mut self, media: Option<&Media>) -> bool {
        self.take_back_next();
        let Some((target, headers)) = media.and_then(|media| source(media).ok()) else {
            return false;
        };
        if !self.still_on_current() {
            return false;
        }
        // A song long enough is faded out of; a short one, or none at all with
        // the crossfade off, is gone on from with no gap, as before.
        if can_crossfade(self.crossfade.secs(), self.timeline().duration) {
            let staged = Staged {
                target: target.clone(),
                headers: headers.to_vec(),
            };
            if self
                .crossfade
                .arm(staged.target.clone(), staged.headers.clone())
            {
                self.staged = Some(staged);
                return true;
            }
        }
        if self.append(&target, headers).is_err() {
            return false;
        }
        self.next = Some(target);
        // It may have ended while this was set up, with nothing behind it.
        if !self.still_on_current() {
            self.take_back_next();
        }
        self.next.is_some()
    }

    /// Must only run on the events thread, inside the handling of
    /// [`EngineEvent::Ended`]: the primary deck is swapped here, and
    /// [`MpvEvents`] then never waits on a deck that was let go of.
    fn follow_next(&mut self) -> bool {
        if let Some(staged) = self.staged.take() {
            // The incoming deck takes over only now that the player goes on to
            // the song. Otherwise it is let go of, and the song is loaded.
            let Some(old) = self.crossfade.promote() else {
                self.crossfade.cancel();
                return false;
            };
            retire(old);
            self.current = Some(staged.target);
            self.begin(Timeline::opening_at(Duration::ZERO));
            return true;
        }
        let Some(next) = self.next.take() else {
            return false;
        };
        self.current = Some(next);
        // What mpv says is about the media before until the next one starts.
        self.begin(Timeline::opening_at(Duration::ZERO));
        true
    }

    // mpv refuses these only when nothing is loaded, and then there is nothing
    // to change: a failure of the media itself arrives as an event.
    fn set_playing(&mut self, playing: bool) {
        // A fade is called off by a pause. The song that follows is still
        // staged, and fades in over what is left of this one once it plays on.
        if playing {
            self.crossfade.resume();
        } else {
            self.crossfade.pause();
        }
    }

    fn seek(&mut self, position: Duration) {
        // A fade is called off by a seek, and begins again if the seek lands
        // within the last seconds.
        self.crossfade.abort_fade();
        self.timeline().position = position;
        let _ = self
            .mpv()
            .command("seek", &[&seconds(position), "absolute+exact"]);
        // After the command: the seek may have brought the fade near.
        self.crossfade.wake();
    }

    fn set_volume(&mut self, volume: u8) {
        // During a fade both decks follow the volume from the fade's own steps.
        self.crossfade.set_volume(volume);
    }

    fn set_crossfade(&mut self, secs: u8) {
        self.crossfade.set_secs(clamp_crossfade_secs(secs));
        // A song staged for a fade that is now off, or too long for the fade
        // now asked for, is gone on to with no gap instead.
        if let Some(staged) = self.staged.clone()
            && !can_crossfade(self.crossfade.secs(), self.timeline().duration)
        {
            self.unstage();
            if self.append(&staged.target, &staged.headers).is_ok() {
                self.next = Some(staged.target);
            }
        }
    }

    fn set_loudness_normalization(&mut self, enabled: bool) {
        self.loudness = enabled;
        self.apply_audio_filters();
    }

    fn set_equalizer(&mut self, equalizer: &Equalizer) {
        self.equalizer = equalizer.clone().sanitized();
        self.apply_audio_filters();
    }

    fn audio_devices(&self) -> Vec<AudioDevice> {
        let Ok(raw) = self.mpv().get_property::<String>("audio-device-list") else {
            return Vec::new();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    fn set_audio_device(&mut self, name: &str) -> Result<(), EngineError> {
        if name.is_empty() || name.contains(['\0', '\r', '\n']) {
            return Err(EngineError::Unplayable);
        }
        self.mpv()
            .set_property("audio-device", name)
            .map_err(|_| EngineError::Unplayable)?;
        self.crossfade.set_device(name);
        Ok(())
    }

    fn position(&self) -> Duration {
        self.timeline().position
    }

    fn duration(&self) -> Duration {
        self.timeline().duration
    }
}

impl Drop for MpvEngine {
    /// Ends [`MpvEvents`], which holds another reference to mpv. In the app the
    /// event thread keeps the engine alive, so it ends through [`MpvShutdown`].
    fn drop(&mut self) {
        self.crossfade.cancel();
        let _ = self.mpv().command("quit", &[]);
    }
}

#[cfg(test)]
impl MpvEngine {
    pub fn option_text_of(&self, property: &str) -> String {
        self.mpv().get_property(property).unwrap()
    }

    pub fn option_text(&self, option: &str) -> String {
        self.option_text_of(&format!("options/{option}"))
    }

    pub fn crossfade_snapshot(&self) -> super::crossfade::Snapshot {
        self.crossfade.snapshot()
    }

    /// The deck that plays now, for a test that watches it from another thread.
    pub fn primary_deck(&self) -> Arc<Mpv> {
        self.mpv()
    }

    /// How many hold the crossfade: its runners are among them.
    pub fn crossfade_holders(&self) -> usize {
        Arc::strong_count(&self.crossfade)
    }

    pub fn is_staged(&self) -> bool {
        self.staged.is_some()
    }

    pub fn option_number(&self, option: &str) -> f64 {
        self.mpv()
            .get_property(&format!("options/{option}"))
            .unwrap()
    }
}

/// What mpv reports. One thread reads it.
pub struct MpvEvents {
    primary: Primary,
    timeline: Arc<Mutex<Timeline>>,
    epoch: Arc<AtomicU64>,
    /// Told when the song's length or place is new.
    crossfade: Arc<Crossfade>,
}

/// One event for the player, stamped with the media it is about.
pub struct Heard {
    pub event: EngineEvent,
    stamped: u64,
    epoch: Arc<AtomicU64>,
}

impl Heard {
    /// Whether mpv still holds the media the event is about.
    ///
    /// Ask under the player's lock: it is what loads and stops.
    pub fn is_current(&self) -> bool {
        self.epoch.load(Ordering::SeqCst) == self.stamped
    }
}

/// The outcome of one look at mpv's event queue.
pub enum Step {
    Event(Heard),
    /// Nothing the player needs to hear.
    Quiet,
    Shutdown,
}

impl MpvEvents {
    /// Sleeps until there is something for the player. `None` once mpv is gone.
    pub fn wait(&mut self) -> Option<Heard> {
        loop {
            // A negative timeout waits without one, so a paused player never
            // wakes.
            match self.look(-1.0) {
                Step::Event(event) => return Some(event),
                Step::Quiet => {}
                Step::Shutdown => return None,
            }
        }
    }

    #[cfg(test)]
    pub fn step(&mut self, timeout: Duration) -> Step {
        self.look(timeout.as_secs_f64())
    }

    /// The deck that plays now.
    fn mpv(&self) -> Arc<Mpv> {
        current(&self.primary)
    }

    fn look(&mut self, timeout: f64) -> Step {
        let mpv = self.mpv();
        let Some(event) = mpv.wait_event(timeout) else {
            return Step::Quiet;
        };
        if matches!(event, Ok(Event::Shutdown)) {
            return Step::Shutdown;
        }
        let redirect = matches!(event, Ok(Event::EndFile(mpv_end_file_reason::Redirect)));
        if matches!(event, Ok(Event::PlaybackRestart)) {
            self.read_timeline();
        }
        let report = self.hear(event);
        match report {
            Some(report) => {
                if redirect {
                    let _ = mpv.command("stop", &[]);
                }
                Step::Event(report)
            }
            None => Step::Quiet,
        }
    }

    /// What the player should hear of `event`, if anything.
    pub(crate) fn hear(&self, event: libmpv2::Result<Event<'_>>) -> Option<Heard> {
        let mut timeline = lock(&self.timeline);
        let event = translate(&mut timeline, event, Instant::now())?;
        // Under the lock, which whatever begins other media takes too.
        let stamped = self.epoch.load(Ordering::SeqCst);
        drop(timeline);
        // A seek that has landed, or a song that turned out to be of another
        // length, can bring the fade near. With no other lock held: the fade
        // has its own.
        if matches!(event, EngineEvent::Loaded | EngineEvent::Duration) {
            self.crossfade.wake();
        }
        Some(Heard {
            event,
            stamped,
            epoch: Arc::clone(&self.epoch),
        })
    }

    /// Reads where the media is as it opens. The observed values can have
    /// passed while it was still opening, and mpv repeats none of them.
    fn read_timeline(&self) {
        let mpv = self.mpv();
        let read = |name| mpv.get_property::<f64>(name).ok().and_then(time);
        let (position, duration) = (read("time-pos"), read("duration"));
        let mut timeline = lock(&self.timeline);
        if timeline.opening {
            return;
        }
        if let Some(position) = position {
            timeline.position = position;
        }
        if let Some(duration) = duration {
            timeline.duration = duration;
        }
    }
}

/// A libmpv set up as Lumen plays: for the player and for a crossfade's deck.
pub(super) fn new_mpv(extra: &[(&str, &str)]) -> libmpv2::Result<Mpv> {
    Mpv::with_initializer(|init| {
        for (name, value) in OPTIONS.iter().chain(extra) {
            init.set_option(name, *value)?;
        }
        Ok(())
    })
}

/// Opens `target` on `mpv`, paused at `start`.
pub(super) fn load_into(
    mpv: &Mpv,
    user_agent: &str,
    target: &str,
    headers: &[(String, String)],
    start: Duration,
) -> Done {
    apply_headers(mpv, user_agent, headers)?;
    mpv.set_property("pause", true)?;
    set_start(mpv, start)?;
    mpv.command("loadfile", &[target])
}

fn apply_headers(mpv: &Mpv, user_agent: &str, headers: &[(String, String)]) -> Done {
    let is_agent = |name: &str| name.eq_ignore_ascii_case("user-agent");
    let agent = headers
        .iter()
        .find(|(name, _)| is_agent(name))
        .map_or(user_agent, |(_, value)| value);
    mpv.set_property("user-agent", agent)?;
    mpv.command("change-list", &["http-header-fields", "clr", ""])?;
    // One at a time: values may contain commas.
    for (name, value) in headers.iter().filter(|(name, _)| !is_agent(name)) {
        let field = format!("{name}: {value}");
        mpv.command("change-list", &["http-header-fields", "append", &field])?;
    }
    Ok(())
}

fn set_start(mpv: &Mpv, start: Duration) -> Done {
    let start_at = if start.is_zero() {
        "none".to_owned()
    } else {
        seconds(start)
    };
    mpv.set_property("start", start_at.as_str())
}

/// What mpv is told to open, and the headers to fetch it with.
type Source<'a> = (String, &'a [(String, String)]);

fn source(media: &Media) -> Result<Source<'_>, EngineError> {
    let (target, headers) = match media {
        // A Spotify song is played by Spotify's own web player.
        Media::Spotify { .. } => return Err(EngineError::Unplayable),
        Media::File(path) => {
            let path = local_path(path)
                .filter(|path| path.is_file())
                .and_then(|path| path.into_os_string().into_string().ok())
                .ok_or(EngineError::NotFound)?;
            (path, [].as_slice())
        }
        Media::Stream { url, headers, .. } => (url.clone(), headers.as_slice()),
    };
    if !headers.iter().all(|(name, value)| is_header(name, value)) {
        return Err(EngineError::Unplayable);
    }
    Ok((target, headers))
}

/// A time as mpv's commands take it.
fn seconds(time: Duration) -> String {
    format!("{:.3}", time.as_secs_f64())
}

/// Whether the pair stays one header line when sent.
fn is_header(name: &str, value: &str) -> bool {
    let breaks = |text: &str| text.contains(['\r', '\n', '\0']);
    !name.is_empty() && !name.contains(':') && !breaks(name) && !breaks(value)
}
