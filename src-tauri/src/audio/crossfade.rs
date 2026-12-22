//! The second deck of a crossfade. While the end of a song nears, a second
//! libmpv plays the next one, silent at first; as the first song runs out the
//! two are faded against each other, and the second becomes the player.
//!
//! One runner thread per staged song builds the deck and drives the fade. It
//! reads where the outgoing song is from mpv, so the fade follows the audio and
//! not a clock of its own. Everything it does to the decks it does under
//! [`Crossfade::state`], so a cancel never meets a half-done fade step.
//!
//! Far from the fade it sleeps, and is woken when the fade may have come
//! nearer (see [`nap`]). It waits on that same lock, so whoever changes
//! something and then wakes it under the lock is never missed.

use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};
use std::thread;
use std::time::Duration;

use libmpv2::{Format, Mpv};

use crate::sync::lock;
use lumen_core::audio::{can_crossfade, deck_volume, fade_levels, fade_progress, ramp_length};

use super::mpv::{load_into, new_mpv};

/// The deck that plays now. A crossfade swaps the incoming deck in for it.
pub(super) type Primary = Arc<RwLock<Arc<Mpv>>>;

/// The deck that plays now. Every reader of [`Primary`] goes through this, so
/// a lock poisoned by a panic elsewhere is read the same way everywhere.
pub(super) fn current(primary: &Primary) -> Arc<Mpv> {
    Arc::clone(&primary.read().unwrap_or_else(|e| e.into_inner()))
}

/// How often the runner looks at the outgoing song and sets the volumes, during
/// the fade and just before it.
const TICK: Duration = Duration::from_millis(25);

/// The longest the runner sleeps without a look, and so the most a fade can be
/// late by if the song moves on in a way nobody is told of.
const LONG_NAP: Duration = Duration::from_secs(1);

/// How long before the fade the runner is back at every [`TICK`]: room for a
/// wait that runs over, and for mpv telling the position in steps.
const NEAR: Duration = Duration::from_millis(200);

/// How much further from the end than the fade began the outgoing song may be
/// found before the fade is called off: it was sought back.
const ABORT_SLACK: Duration = Duration::from_millis(250);

/// How far along the fade is.
#[derive(Debug, Clone, Copy)]
struct Ramp {
    length: Duration,
    progress: f64,
}

/// What a look found out about the outgoing song.
#[derive(Debug, Clone, Copy)]
struct Look {
    paused: bool,
    /// What is left of it, if mpv says.
    remaining: Option<Duration>,
}

/// How long the runner may sleep before it next looks. A song runs out no
/// faster than the clock, so it is never past the start of the fade unless it
/// was sought, set playing, or given another length or crossfade: each of those
/// wakes the runner. A stall only makes it look again too early.
fn nap(fading: bool, look: Look, fade: Duration) -> Duration {
    if fading {
        return TICK;
    }
    if look.paused {
        return LONG_NAP;
    }
    look.remaining.map_or(TICK, |remaining| {
        remaining
            .saturating_sub(fade)
            .saturating_sub(NEAR)
            .clamp(TICK, LONG_NAP)
    })
}

struct State {
    /// Numbers the staged songs: a runner whose number is out of date stops.
    generation: u64,
    secs: u8,
    /// The user's volume, which the decks are set from.
    volume: u8,
    /// What a new deck is set up like.
    filters: String,
    device: Option<String>,
    /// The incoming deck, once built.
    deck: Option<Arc<Mpv>>,
    /// Set while the two are being faded.
    ramp: Option<Ramp>,
    /// How often a runner has looked at the outgoing song.
    #[cfg(test)]
    looks: u32,
}

pub(super) struct Crossfade {
    primary: Primary,
    /// The options the primary deck was started with, beyond the usual.
    extra: Vec<(String, String)>,
    user_agent: String,
    state: Mutex<State>,
    /// Wakes a sleeping runner.
    woken: Condvar,
}

/// What a test can see of the crossfade.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Snapshot {
    pub deck: bool,
    pub ramping: bool,
    /// mpv's volume of the outgoing and of the incoming deck.
    pub volumes: (f64, Option<f64>),
    /// The audio filter chain of the outgoing and of the incoming deck.
    pub filters: (String, Option<String>),
    /// Whether the outgoing and the incoming deck are paused.
    pub paused: (bool, Option<bool>),
    /// How often a runner has looked at the outgoing song.
    pub looks: u32,
    /// The length of the fade under way: what was left of the outgoing song
    /// when it began, or the whole crossfade.
    pub fade_length: Option<Duration>,
}

impl Crossfade {
    pub fn new(primary: Primary, extra: Vec<(String, String)>, user_agent: String) -> Arc<Self> {
        Arc::new(Self {
            primary,
            extra,
            user_agent,
            state: Mutex::new(State {
                generation: 0,
                secs: 0,
                // mpv starts at its full volume.
                volume: 100,
                filters: String::new(),
                device: None,
                deck: None,
                ramp: None,
                #[cfg(test)]
                looks: 0,
            }),
            woken: Condvar::new(),
        })
    }

    pub fn secs(&self) -> u8 {
        lock(&self.state).secs
    }

    pub fn set_secs(&self, secs: u8) {
        let mut state = lock(&self.state);
        state.secs = secs;
        self.woken.notify_all();
    }

    /// Has a sleeping runner look again: the song may be nearer its fade than
    /// it was. Under the lock the runner reads and goes to sleep by, so a wake
    /// that comes between the two is not lost.
    pub fn wake(&self) {
        let _state = lock(&self.state);
        self.woken.notify_all();
    }

    /// Takes the user's volume and sets the player, or both decks while a fade
    /// runs. Under the lock a fade steps by, so a change never overwrites a
    /// fade that has just begun.
    pub fn set_volume(&self, volume: u8) {
        let mut state = lock(&self.state);
        state.volume = volume;
        if state.ramp.is_some() {
            self.apply_levels(&state);
        } else {
            let _ = self
                .primary_deck()
                .set_property("volume", f64::from(volume));
        }
    }

    /// Pauses the player and calls a fade off. Both are done under the lock a
    /// fade steps by, and in this order: the runner never meets a playing song
    /// with no fade, and so never starts a new fade or wakes the incoming deck
    /// in between.
    pub fn pause(&self) {
        let mut state = lock(&self.state);
        let _ = self.primary_deck().set_property("pause", true);
        self.abort(&mut state);
        self.woken.notify_all();
    }

    /// Plays the player on. A runner that sleeps as for a paused song looks
    /// again at once.
    pub fn resume(&self) {
        let _state = lock(&self.state);
        let _ = self.primary_deck().set_property("pause", false);
        self.woken.notify_all();
    }

    /// Calls a fade off, as a pause or a seek does: the outgoing song is back at
    /// the user's volume, and the incoming deck waits silent, paused at its
    /// start, for the fade to begin again.
    pub fn abort_fade(&self) {
        let mut state = lock(&self.state);
        self.abort(&mut state);
    }

    fn abort(&self, state: &mut State) {
        if state.ramp.take().is_none() {
            return;
        }
        let _ = self
            .primary_deck()
            .set_property("volume", f64::from(state.volume));
        if let Some(deck) = &state.deck {
            let _ = deck.set_property("volume", 0.0_f64);
            let _ = deck.set_property("pause", true);
            let _ = deck.command("seek", &["0", "absolute"]);
        }
    }

    pub fn set_filters(&self, chain: &str) {
        let mut state = lock(&self.state);
        chain.clone_into(&mut state.filters);
        if let Some(deck) = &state.deck {
            let _ = deck.set_property("af", chain);
        }
    }

    pub fn set_device(&self, name: &str) {
        let mut state = lock(&self.state);
        state.device = Some(name.to_owned());
        if let Some(deck) = &state.deck {
            let _ = deck.set_property("audio-device", name);
        }
    }

    /// Stages the next song: a runner builds its deck now and fades it in over
    /// the end of the current one. Whether the runner could start.
    pub fn arm(self: &Arc<Self>, target: String, headers: Vec<(String, String)>) -> bool {
        let generation = {
            let mut state = lock(&self.state);
            state.generation += 1;
            self.woken.notify_all();
            state.generation
        };
        let this = Arc::clone(self);
        thread::Builder::new()
            .name("mpv-crossfade".to_owned())
            .spawn(move || this.run(generation, &target, &headers))
            .is_ok()
    }

    /// Ends whatever is staged: the runner stops, the incoming deck is silenced
    /// and let go of, and the outgoing song is back at the user's volume.
    pub fn cancel(&self) {
        let mut state = lock(&self.state);
        self.cancel_locked(&mut state);
    }

    /// [`cancel`](Self::cancel) for a load: the outgoing song is paused before
    /// it is given back its volume. Otherwise it would be heard at the full
    /// volume for the moment until the load pauses it.
    pub fn cancel_for_load(&self) {
        let mut state = lock(&self.state);
        if state.ramp.is_some() {
            let _ = self.primary_deck().set_property("pause", true);
        }
        self.cancel_locked(&mut state);
    }

    fn cancel_locked(&self, state: &mut State) {
        state.generation += 1;
        if state.ramp.take().is_some() {
            let _ = self
                .primary_deck()
                .set_property("volume", f64::from(state.volume));
        }
        if let Some(deck) = state.deck.take() {
            retire(deck);
        }
        self.woken.notify_all();
    }

    /// The outgoing song ended while the two were faded, and the player goes on
    /// to the next one: the incoming deck takes the place of the player, and the
    /// old deck is handed back to be let go of. `None` if no fade was under way.
    pub fn promote(&self) -> Option<Arc<Mpv>> {
        let mut state = lock(&self.state);
        state.ramp?;
        let deck = state.deck.take()?;
        state.generation += 1;
        state.ramp = None;
        self.woken.notify_all();
        let _ = deck.set_property("volume", f64::from(state.volume));
        // Its clock is read from here on. mpv answers an observation with the
        // current value.
        let _ = deck.observe_property("time-pos", Format::Double, 1);
        let _ = deck.observe_property("duration", Format::Double, 2);
        let mut primary = self.primary.write().unwrap_or_else(|e| e.into_inner());
        Some(std::mem::replace(&mut *primary, deck))
    }

    fn primary_deck(&self) -> Arc<Mpv> {
        current(&self.primary)
    }

    /// Sets both decks for the progress of the fade.
    fn apply_levels(&self, state: &State) {
        let (Some(ramp), Some(deck)) = (state.ramp, &state.deck) else {
            return;
        };
        let (out, incoming) = fade_levels(ramp.progress);
        let _ = self
            .primary_deck()
            .set_property("volume", deck_volume(state.volume, out));
        let _ = deck.set_property("volume", deck_volume(state.volume, incoming));
    }

    fn run(&self, generation: u64, target: &str, headers: &[(String, String)]) {
        let Some(deck) = self.build(generation, target, headers) else {
            return;
        };
        {
            let mut state = lock(&self.state);
            if state.generation != generation {
                retire(deck);
                return;
            }
            // What changed while the deck was being built.
            // Also back to none: the deck was built with the chain of before.
            let _ = deck.set_property("af", state.filters.as_str());
            if let Some(device) = &state.device {
                let _ = deck.set_property("audio-device", device.as_str());
            }
            state.deck = Some(deck);
        }
        let mut state = lock(&self.state);
        while state.generation == generation {
            #[cfg(test)]
            {
                state.looks += 1;
            }
            let Some(look) = self.step(&mut state) else {
                // The incoming song could not be opened: the outgoing one
                // plays on to its end, and the song is loaded at its turn.
                if let Some(deck) = state.deck.take() {
                    retire(deck);
                }
                return;
            };
            let fade = Duration::from_secs(u64::from(state.secs));
            let nap = nap(state.ramp.is_some(), look, fade);
            state = if nap > TICK {
                self.woken
                    .wait_timeout(state, nap)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            } else {
                // A step this short needs no wake, and a sleep keeps its time
                // better than a wait that can be woken.
                drop(state);
                thread::sleep(nap);
                lock(&self.state)
            };
        }
    }

    /// A deck set up like the player, with the song open and paused, silent.
    fn build(
        &self,
        generation: u64,
        target: &str,
        headers: &[(String, String)],
    ) -> Option<Arc<Mpv>> {
        let (filters, device) = {
            let state = lock(&self.state);
            if state.generation != generation {
                return None;
            }
            (state.filters.clone(), state.device.clone())
        };
        let extra: Vec<(&str, &str)> = self
            .extra
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let mpv = new_mpv(&extra).ok()?;
        mpv.set_property("volume", 0.0_f64).ok()?;
        if !filters.is_empty() {
            mpv.set_property("af", filters.as_str()).ok()?;
        }
        if let Some(device) = device {
            mpv.set_property("audio-device", device.as_str()).ok()?;
        }
        load_into(&mpv, &self.user_agent, target, headers, Duration::ZERO).ok()?;
        Some(Arc::new(mpv))
    }

    /// One look at the outgoing song. `None` once the incoming deck is known
    /// to have failed.
    fn step(&self, state: &mut State) -> Option<Look> {
        let primary = self.primary_deck();
        let paused = primary.get_property::<bool>("pause").unwrap_or(true);
        let read = |name| primary.get_property::<f64>(name).ok();
        let remaining = read("time-pos")
            .zip(read("duration"))
            .map(|(position, duration)| duration_of(duration - position));
        let look = Look { paused, remaining };
        let (Some(deck), Some(remaining)) = (state.deck.clone(), remaining) else {
            return Some(look);
        };
        let secs = Duration::from_secs(u64::from(state.secs));
        if state.ramp.is_none() {
            // A paused song does not run out, and a fade begins with the last
            // `secs` of it.
            // A seek in progress has not landed: where the song is now is not
            // where it will be.
            let seeking = primary.get_property::<bool>("seeking").unwrap_or(false);
            if paused || seeking || remaining > secs {
                return Some(look);
            }
            let Some(length) = ramp_length(state.secs, remaining) else {
                return Some(look);
            };
            // Nothing is open on a deck whose song failed to load.
            if deck.get_property::<String>("path").is_err() {
                return None;
            }
            // The incoming song must be long enough to be faded into, as the
            // outgoing one was to be faded out of: else it would end on a deck
            // nobody listens to. It is loaded gaplessly at its turn instead.
            // Its length is not known until it has opened: look again then.
            match deck.get_property::<f64>("duration") {
                Err(_) => return Some(look),
                Ok(incoming) if !can_crossfade(state.secs, duration_of(incoming)) => {
                    return None;
                }
                Ok(_) => {}
            }
            state.ramp = Some(Ramp {
                length,
                progress: 0.0,
            });
            self.apply_levels(state);
            let _ = deck.set_property("pause", false);
            return Some(look);
        }
        // A seek or a pause that came between two looks calls the fade off.
        if paused || remaining > secs + ABORT_SLACK {
            self.abort(state);
            return Some(look);
        }
        if let Some(ramp) = &mut state.ramp {
            ramp.progress = fade_progress(ramp.length, remaining);
        }
        self.apply_levels(state);
        Some(look)
    }

    #[cfg(test)]
    pub fn snapshot(&self) -> Snapshot {
        let state = lock(&self.state);
        let volume = |mpv: &Mpv| mpv.get_property::<f64>("volume").unwrap_or(f64::NAN);
        let chain = |mpv: &Mpv| mpv.get_property::<String>("af").unwrap_or_default();
        let paused = |mpv: &Mpv| mpv.get_property::<bool>("pause").unwrap_or(false);
        Snapshot {
            deck: state.deck.is_some(),
            ramping: state.ramp.is_some(),
            volumes: (
                volume(&self.primary_deck()),
                state.deck.as_deref().map(volume),
            ),
            filters: (
                chain(&self.primary_deck()),
                state.deck.as_deref().map(chain),
            ),
            paused: (
                paused(&self.primary_deck()),
                state.deck.as_deref().map(paused),
            ),
            looks: state.looks,
            fade_length: state.ramp.map(|ramp| ramp.length),
        }
    }
}

fn duration_of(seconds: f64) -> Duration {
    Duration::try_from_secs_f64(seconds.max(0.0)).unwrap_or(Duration::ZERO)
}

/// Silences a deck at once and lets go of it where it does not hold anything
/// up: ending mpv waits for its audio output to close.
pub(super) fn retire(deck: Arc<Mpv>) {
    let _ = deck.set_property("volume", 0.0_f64);
    let _ = deck.command("stop", &[]);
    let _ = deck.command("quit", &[]);
    let _ = thread::Builder::new()
        .name("mpv-retire".to_owned())
        .spawn(move || drop(deck));
}

#[cfg(test)]
mod tests {
    use super::*;

    const FADE: Duration = Duration::from_secs(6);

    fn playing(left_ms: u64) -> Look {
        Look {
            paused: false,
            remaining: Some(Duration::from_millis(left_ms)),
        }
    }

    fn waits(look: Look) -> Duration {
        nap(false, look, FADE)
    }

    #[test]
    fn far_from_the_fade_the_wait_is_the_longest_one() {
        assert_eq!(waits(playing(200_000)), LONG_NAP);
        assert_eq!(waits(playing(7_200)), LONG_NAP);
    }

    #[test]
    fn a_wait_ends_before_the_fade_is_near() {
        assert_eq!(waits(playing(6_700)), Duration::from_millis(500));
        assert_eq!(waits(playing(6_300)), Duration::from_millis(100));
    }

    #[test]
    fn near_the_fade_and_past_it_the_wait_is_one_step() {
        for left in [6_210, 6_200, 6_000, 2_000, 200, 0] {
            assert_eq!(waits(playing(left)), TICK, "{left} ms left");
        }
    }

    #[test]
    fn no_wait_runs_past_the_start_of_the_fade() {
        for until_fade in 0..3_000 {
            let wait = waits(playing(6_000 + until_fade));
            let limit = Duration::from_millis(until_fade).max(TICK);
            assert!(wait <= limit, "{until_fade} ms to go: {wait:?}");
        }
    }

    #[test]
    fn a_seek_into_the_fade_or_a_longer_crossfade_ends_the_long_waits() {
        assert_eq!(waits(playing(200_000)), LONG_NAP);
        assert_eq!(waits(playing(4_000)), TICK);
        let song = playing(10_000);
        assert_eq!(nap(false, song, Duration::from_secs(2)), LONG_NAP);
        assert_eq!(nap(false, song, Duration::from_secs(12)), TICK);
    }

    #[test]
    fn a_paused_song_is_looked_at_seldom_however_near_its_fade() {
        for left in [200_000, 6_100, 100] {
            let look = Look {
                paused: true,
                ..playing(left)
            };
            assert_eq!(waits(look), LONG_NAP, "{left} ms left");
        }
    }

    #[test]
    fn the_fade_itself_goes_step_by_step() {
        assert_eq!(nap(true, playing(5_000), FADE), TICK);
    }

    #[test]
    fn a_song_mpv_says_nothing_about_is_looked_at_again_soon() {
        let look = Look {
            paused: false,
            remaining: None,
        };
        assert_eq!(waits(look), TICK);
    }
}
