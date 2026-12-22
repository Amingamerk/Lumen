//! What one load of a song in the web player makes of what the page shows: when
//! it may be heard, which button to press, and when it started, ended or failed.
//! Nothing here touches a page or a clock; both are handed in.

use std::time::Duration;

use super::page::{Action, Location, PageState, Reading};
use super::{AdStep, StopReason};
use crate::audio::EngineEvent;

/// How long the page has to start a song by itself before play is pressed.
const PRESS_AFTER: Duration = Duration::from_millis(1_500);
/// How long the page must agree with Lumen before the press for it is spent.
const AGREED: Duration = Duration::from_secs(2);
/// How long a load may take to play.
const LOAD_LIMIT: Duration = Duration::from_secs(15);
/// How long a playing song may stand still, or a paused one play on.
const STALL_LIMIT: Duration = Duration::from_secs(10);
/// How long the page may show another song before the one asked for is lost.
const LOST_LIMIT: Duration = Duration::from_secs(3);
/// How long an ad may stay, its skip pressed, before the song is left for its
/// match. It is muted all along.
const AD_LIMIT: Duration = Duration::from_secs(3);
/// How long the login page may stay, as it can be passed on the way.
const LOGIN_LIMIT: Duration = Duration::from_secs(10);
/// How long the log-in button may show, as it can flash while the page loads.
const LOGGED_OUT_LIMIT: Duration = Duration::from_secs(5);
/// A page that moves on this close to the end has finished the song.
const NEAR_END: Duration = Duration::from_secs(5);
/// A song that stands this close to its end for [`AGREED`] is over.
const AT_END: Duration = Duration::from_secs(2);
/// A song back this close to its start, from near its end, has started over.
const STARTED_OVER: Duration = Duration::from_secs(3);
/// How long the page's clock may lag behind a seek.
const SEEK_LAG: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The song played to its end.
    Ended,
    /// The page did not play it, or lost it.
    Failed,
    /// Playback must stop for the account's sake.
    Stopped(StopReason),
}

/// What one look settles.
#[derive(Debug, Default, PartialEq)]
pub struct Look {
    pub audible: bool,
    /// The page has just been seen to play the song for the first time.
    pub started: bool,
    pub actions: Vec<Action>,
    /// What to count of an ad.
    pub ads: Vec<AdStep>,
    pub events: Vec<EngineEvent>,
    pub outcome: Option<Outcome>,
}

/// One load of a song.
pub struct Session {
    track: String,
    /// The title the page must show with it.
    title: String,
    /// Whether it should be playing.
    wanted: bool,
    /// Since when the load has had to come to something.
    load_from: Duration,
    /// [`EngineEvent::Loaded`] has been said.
    loaded: bool,
    /// The page has been seen to play the song.
    started: bool,
    /// An outcome has been given.
    done: bool,
    /// Since when the first press has been possible.
    ready_since: Option<Duration>,
    /// The button that press was last for.
    ready_for: Option<Action>,
    /// The button for what is wanted now has been pressed: never a second time.
    /// Until the song has started, that is the one press that starts it.
    pressed: bool,
    /// The page has done what is wanted now: its own changes are not undone.
    agreed: bool,
    agreeing_since: Option<Duration>,
    /// Since when it has played on though it is to be paused, and never was.
    deaf_since: Option<Duration>,
    /// Where it is still to be sought to.
    seek: Option<Duration>,
    /// Until when the page's clock may show what was before a seek.
    sought_until: Duration,
    position: Duration,
    duration: Duration,
    /// [`PageState::ends`] as last seen.
    ends: u32,
    /// When it last moved on.
    moved_at: Duration,
    at_end_since: Option<Duration>,
    lost_since: Option<Duration>,
    /// Since when an ad has been up, until the song asked for is back.
    ad_since: Option<Duration>,
    login_since: Option<Duration>,
    logged_out_since: Option<Duration>,
}

/// Whether what began at `since`, from now on if it had not, has lasted
/// `limit`.
fn lasted(since: &mut Option<Duration>, now: Duration, limit: Duration) -> bool {
    now.saturating_sub(*since.get_or_insert(now)) >= limit
}

impl Session {
    /// A load of `track`, titled `title`, at `start`, paused until
    /// [`Self::set_playing`].
    pub fn new(track: &str, title: &str, start: Duration, now: Duration) -> Self {
        Self {
            track: track.to_owned(),
            title: title.to_owned(),
            wanted: false,
            load_from: now,
            loaded: false,
            started: false,
            done: false,
            ready_since: None,
            ready_for: None,
            pressed: false,
            agreed: false,
            agreeing_since: None,
            deaf_since: None,
            seek: (!start.is_zero()).then_some(start),
            sought_until: Duration::ZERO,
            position: start,
            duration: Duration::ZERO,
            ends: 0,
            moved_at: now,
            at_end_since: None,
            lost_since: None,
            ad_since: None,
            login_since: None,
            logged_out_since: None,
        }
    }

    pub fn track(&self) -> &str {
        &self.track
    }

    pub fn done(&self) -> bool {
        self.done
    }

    /// The page has been seen to play the song.
    pub fn started(&self) -> bool {
        self.started
    }

    /// The page is asked for now: the load's time counts from here.
    pub fn asked(&mut self, now: Duration) {
        self.load_from = now;
        self.moved_at = now;
    }

    pub fn set_playing(&mut self, playing: bool, now: Duration) {
        if playing == self.wanted {
            return;
        }
        self.wanted = playing;
        // Play is never pressed twice to start a song.
        if self.started {
            self.pressed = false;
        }
        self.agreed = false;
        self.agreeing_since = None;
        self.deaf_since = None;
        self.ready_since = None;
        self.at_end_since = None;
        // An ad still followed has its time again.
        self.ad_since = self.ad_since.map(|_| now);
        self.load_from = now;
        self.moved_at = now;
    }

    pub fn seek(&mut self, position: Duration, now: Duration) {
        self.seek = Some(position);
        self.position = position;
        self.moved_at = now;
        self.at_end_since = None;
    }

    pub fn position(&self) -> Duration {
        self.position
    }

    /// Zero while unknown.
    pub fn duration(&self) -> Duration {
        self.duration
    }

    pub fn near_end(&self) -> bool {
        self.started && !self.duration.is_zero() && self.left(self.position) <= NEAR_END
    }

    /// Takes one reading, `None` if there was none.
    pub fn look(&mut self, reading: Option<&Reading>, now: Duration) -> Look {
        let mut look = Look::default();
        if self.done {
            return look;
        }
        let location = reading.map(|reading| reading.location);
        let page = reading.and_then(|reading| reading.page.as_ref());
        if location == Some(Location::Challenge) || page.is_some_and(|page| page.challenge) {
            return self.finish(look, Outcome::Stopped(StopReason::Challenge));
        }
        let rejected = Outcome::Stopped(StopReason::SessionRejected);
        if location == Some(Location::Login) {
            if lasted(&mut self.login_since, now, LOGIN_LIMIT) {
                return self.finish(look, rejected);
            }
        } else if location.is_some() {
            self.login_since = None;
        }
        if page.is_some_and(|page| page.logged_out) {
            if lasted(&mut self.logged_out_since, now, LOGGED_OUT_LIMIT) {
                return self.finish(look, rejected);
            }
        } else if page.is_some() {
            self.logged_out_since = None;
        }
        let broken = |page: &PageState| page.media.as_ref().is_some_and(|m| m.error_code.is_some());
        if page.is_some_and(broken) {
            return self.finish(look, Outcome::Failed);
        }
        let on_player = location == Some(Location::Player);
        if let Some(page) = page.filter(|page| on_player && !page.logged_out) {
            if self.started && self.ended(page, now) {
                return self.finish(look, Outcome::Ended);
            }
            if self.watch_ad(page, now, &mut look) {
                return self.finish(look, Outcome::Failed);
            }
            self.follow(page, now, &mut look);
        }
        // A login that may turn into a stop is not given up on before it does.
        let judged = self.login_since.is_some() || self.logged_out_since.is_some();
        if !judged && self.overdue(now) {
            return self.finish(look, Outcome::Failed);
        }
        look
    }

    fn finish(&mut self, mut look: Look, outcome: Outcome) -> Look {
        self.done = true;
        look.audible = false;
        look.actions.clear();
        if outcome == Outcome::Failed && self.ad_since.take().is_some() {
            look.ads.push(AdStep::FellBack);
        }
        look.outcome = Some(outcome);
        look
    }

    /// Whether the load or the playing song has run out of time.
    fn overdue(&mut self, now: Duration) -> bool {
        let loading = !self.loaded || (self.wanted && !self.started);
        let still = self.started && self.wanted;
        // An ad has its own time, in which the load is not judged.
        let ad = self
            .ad_since
            .is_some_and(|since| now.saturating_sub(since) < AD_LIMIT);
        (loading && !ad && now.saturating_sub(self.load_from) >= LOAD_LIMIT)
            || (still && now.saturating_sub(self.moved_at) >= STALL_LIMIT)
            || self
                .lost_since
                .is_some_and(|since| now.saturating_sub(since) >= LOST_LIMIT)
            || self
                .deaf_since
                .is_some_and(|since| now.saturating_sub(since) >= STALL_LIMIT)
    }

    fn left(&self, position: Duration) -> Duration {
        self.duration.saturating_sub(position)
    }

    fn shown_on(&self, page: &PageState) -> bool {
        page.shows(&self.track, &self.title)
    }

    /// Whether this reading shows that the started song is over.
    fn ended(&mut self, page: &PageState, now: Duration) -> bool {
        let known = !self.duration.is_zero();
        let near = known && self.left(self.position) <= NEAR_END;
        // An element that ends while an ad is up is the ad's.
        if page.ends > std::mem::replace(&mut self.ends, page.ends)
            && self.ad_since.is_none()
            && (!known || self.position * 2 >= self.duration)
        {
            return true;
        }
        if now < self.sought_until || self.seek.is_some() {
            return false;
        }
        if !self.shown_on(page) {
            return near;
        }
        let Some(position) = page.position() else {
            return false;
        };
        if near && position < STARTED_OVER && self.duration > NEAR_END * 2 {
            return true;
        }
        if self.wanted && !page.playing() && known && self.left(position) <= AT_END {
            return lasted(&mut self.at_end_since, now, AGREED);
        }
        self.at_end_since = None;
        false
    }

    /// Follows an ad from its first look, when its skip is pressed, until the
    /// song asked for is back. True once it has stayed too long, or has gone
    /// and the song that is to play is still not back by then.
    fn watch_ad(&mut self, page: &PageState, now: Duration, look: &mut Look) -> bool {
        if self.shown_on(page) {
            if self.ad_since.take().is_some() {
                look.ads.push(AdStep::Skipped);
                // The song gets its time again.
                self.load_from = now;
                self.moved_at = now;
                // One the ad left paused is pressed again; the one press that
                // starts a song stays spent.
                self.pressed &= !self.started;
                self.agreed = false;
                self.agreeing_since = None;
            }
            return false;
        }
        if !page.names_ad() && (self.ad_since.is_none() || !self.wanted) {
            return false;
        }
        if self.ad_since.is_none() {
            look.actions.push(Action::SkipAd);
            look.ads.push(AdStep::Seen);
        }
        lasted(&mut self.ad_since, now, AD_LIMIT)
    }

    /// Takes what a reading of the player page shows.
    fn follow(&mut self, page: &PageState, now: Duration, look: &mut Look) {
        let shows = self.shown_on(page);
        let playing = page.playing();
        // One that stands has taken the pause, whatever else it shows.
        if !playing {
            self.deaf_since = None;
        }
        if shows && playing && !self.started {
            self.started = true;
            // The press that was to start it does not stand for a pause.
            self.pressed &= self.wanted;
            self.ends = page.ends;
            self.moved_at = now;
            look.started = true;
        }
        let ready = !self.wanted && (shows || page.can_start(&self.track));
        if !self.loaded && (self.started || ready) {
            self.loaded = true;
            look.events.push(EngineEvent::Loaded);
        }
        let other = page.music_link && page.track_id.is_some() && !page.ad();
        // After an ad, another song means this one is not coming back.
        if (self.started || self.ad_since.is_some()) && other && !shows {
            self.lost_since.get_or_insert(now);
        } else {
            self.lost_since = None;
        }
        if self.started && shows {
            self.follow_clock(page, now, look);
            self.agree(playing, now, look);
        } else if !self.started && self.wanted && !self.pressed {
            self.start_press(page, shows, now, look);
        }
        look.audible = self.wanted && shows && playing;
    }

    /// Takes the length and the position, or seeks if a seek waits.
    fn follow_clock(&mut self, page: &PageState, now: Duration, look: &mut Look) {
        if let Some(duration) = page.duration().filter(|length| *length != self.duration) {
            self.duration = duration;
            look.events.push(EngineEvent::Duration);
        }
        if let Some(target) = self.seek.filter(|_| !self.duration.is_zero()) {
            self.seek = None;
            self.sought_until = now + SEEK_LAG;
            self.position = target.min(self.duration);
            let fraction = self.position.as_secs_f64() / self.duration.as_secs_f64();
            look.actions.push(Action::Seek(fraction));
            look.events.push(EngineEvent::Progress);
            return;
        }
        let Some(position) = page.position().filter(|_| self.seek.is_none()) else {
            return;
        };
        let moved = position != self.position;
        if moved && page.playing() {
            self.moved_at = now;
        }
        self.position = position;
        if moved || look.started {
            look.events.push(EngineEvent::Progress);
        }
    }

    /// Presses play or pause once, if the song does not do what is wanted.
    fn agree(&mut self, playing: bool, now: Duration, look: &mut Look) {
        if self.wanted || !playing || self.agreed {
            self.deaf_since = None;
        } else {
            self.deaf_since.get_or_insert(now);
        }
        if playing == self.wanted {
            self.agreed |= lasted(&mut self.agreeing_since, now, AGREED);
            return;
        }
        self.agreeing_since = None;
        if !self.agreed && !self.pressed {
            self.pressed = true;
            look.actions.push(if self.wanted {
                Action::Resume
            } else {
                Action::Pause
            });
        }
    }

    /// Starts a song the page has not started by itself in good time.
    fn start_press(&mut self, page: &PageState, shows: bool, now: Duration, look: &mut Look) {
        let button = if shows && !page.playing() {
            Some(Action::Resume)
        } else {
            page.can_start(&self.track).then_some(Action::Start)
        };
        let Some(button) = button else {
            self.ready_since = None;
            return;
        };
        // The song can show in the bar before it sounds. The page then gets its
        // time again, so the press does not cross the page's own start.
        if self.ready_for.as_ref() != Some(&button) {
            self.ready_for = Some(button.clone());
            self.ready_since = None;
        }
        if lasted(&mut self.ready_since, now, PRESS_AFTER) {
            self.pressed = true;
            look.actions.push(button);
        }
    }
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
