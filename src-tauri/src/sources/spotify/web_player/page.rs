//! Everything that depends on how Spotify's page is built: the script that runs
//! in it, the calls into it and what its answers mean. A change of the page
//! breaks only this module and `player.js`. The page's answers are untrusted:
//! they are only compared and counted.

use std::time::Duration;

use serde::Deserialize;
use tauri::Url;

use super::{StopReason, navigation_stop};

pub const SCRIPT: &str = include_str!("player.js");

/// Told to the document that is up before the window goes to another page, so
/// that nothing it still shows is taken for the new one's.
pub const LEAVE_CALL: &str = "window.__lumenPlayer?.leave()";
/// The longest a song can be said to be. Anything past it is not a time.
const LONGEST_SECS: f64 = 86_400.0;

/// The media element the sound comes from.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Media {
    pub paused: bool,
    pub current_time: f64,
    pub error_code: Option<u16>,
}

/// What on the page says an ad is up.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct AdSignals {
    /// Ad-only elements found in the player bar.
    pub testids: Vec<String>,
    pub title_says_ad: bool,
    pub skip_disabled: bool,
}

/// What the script reads of the page.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PageState {
    pub path: String,
    /// The page shows a log-in button.
    pub logged_out: bool,
    /// A challenge frame is showing.
    pub challenge: bool,
    /// The track page's own play button is there.
    pub play_button: bool,
    /// From the now-playing area: a track link, or what its title is drawn with.
    pub track_id: Option<String>,
    /// The now-playing area links to a track or album page.
    pub music_link: bool,
    pub title: Option<String>,
    /// The player's own clock, in seconds.
    pub shown_position: Option<f64>,
    pub shown_duration: Option<f64>,
    pub media: Option<Media>,
    /// How many media elements have played to their end.
    pub ends: u32,
    /// Goes up with each change the script has seen in what may be heard. A
    /// word to be heard names the one it was read under.
    pub epoch: u64,
    pub ad: AdSignals,
}

/// Where the player window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Location {
    Player,
    Login,
    Challenge,
    Elsewhere,
}

/// One look at the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub location: Location,
    /// `None` while the script does not answer.
    pub page: Option<PageState>,
}

/// A button Lumen presses, or the bar it seeks on.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// The track page's own play button.
    Start,
    Resume,
    Pause,
    /// The player's own skip, while an ad is up.
    SkipAd,
    /// To this fraction of the song.
    Seek(f64),
}

fn time(secs: f64) -> Option<Duration> {
    (0.0..=LONGEST_SECS)
        .contains(&secs)
        .then(|| Duration::from_secs_f64(secs))
}

impl PageState {
    pub fn playing(&self) -> bool {
        self.media.as_ref().is_some_and(|media| !media.paused)
    }

    /// Any sign of an ad. An empty player locks its skip button too, so that
    /// counts only with something up.
    pub fn ad(&self) -> bool {
        self.names_ad() || (self.title.is_some() && self.ad.skip_disabled)
    }

    /// An ad that says it is one, by its own elements, or in a title while no
    /// song is named: a song or artist may carry such a word. Only such an ad
    /// is skipped and counted: a locked skip button alone only mutes.
    pub fn names_ad(&self) -> bool {
        !self.ad.testids.is_empty() || (self.track_id.is_none() && self.ad.title_says_ad)
    }

    /// Whether the player clearly shows the song `id`, under its `title`, and
    /// no ad.
    pub fn shows(&self, id: &str, title: &str) -> bool {
        let titled = |shown: &str| same_title(shown, title);
        !self.ad()
            && self.music_link
            && self.track_id.as_deref() == Some(id)
            && self.title.as_deref().is_some_and(titled)
    }

    /// Whether the page of the song `id` is up, with nothing playing and
    /// nothing unclear in the player, so its play button starts that song.
    pub fn can_start(&self, id: &str) -> bool {
        let on_its_page = self
            .path
            .strip_suffix(id)
            .is_some_and(|rest| rest.ends_with("/track/"));
        let clear = !self.ad() && (self.music_link || self.title.is_none());
        on_its_page && self.play_button && clear && !self.playing()
    }

    pub fn position(&self) -> Option<Duration> {
        let element = || time(self.media.as_ref()?.current_time);
        self.shown_position.and_then(time).or_else(element)
    }

    pub fn duration(&self) -> Option<Duration> {
        self.shown_duration.and_then(time)
    }
}

/// Whether two titles read the same, whatever their case and spacing. An empty
/// one names no song. Spotify may since have given the song a version, such as
/// "Song - 2022 Remaster" for "Song": that still names it, as the track id is
/// checked beside the title.
fn same_title(shown: &str, asked: &str) -> bool {
    let words = |title: &str| {
        let lower = title.to_lowercase();
        lower.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let (shown, asked) = (words(shown), words(asked));
    let versioned = || {
        shown
            .strip_prefix(asked.as_str())
            .and_then(|rest| rest.strip_prefix(" - "))
            .is_some_and(|version| !version.is_empty())
    };
    !shown.is_empty() && !asked.is_empty() && (shown == asked || versioned())
}

/// A Spotify track id: 22 base62 characters.
pub fn is_track_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// The page of the song `id`, which must pass [`is_track_id`].
pub fn track_url(id: &str) -> String {
    format!("https://open.spotify.com/track/{id}")
}

/// The script's answer to [`state_call`].
pub fn parse(result: &str) -> Option<PageState> {
    // An array would be read as the fields in order.
    if !result.starts_with('{') {
        return None;
    }
    serde_json::from_str(result).ok()
}

pub fn location(url: &Url) -> Location {
    if url.scheme() != "https" {
        return Location::Elsewhere;
    }
    match navigation_stop(url) {
        Some(StopReason::Challenge) => Location::Challenge,
        Some(_) => Location::Login,
        None if url.host_str() == Some("open.spotify.com") => Location::Player,
        None => Location::Elsewhere,
    }
}

/// Reads the page, and sets the volume of its media elements on the curve mpv
/// uses, so a Spotify song is as loud as any other.
pub fn state_call(volume: u8) -> String {
    let level = (f64::from(volume.min(100)) / 100.0).powi(3);
    format!("window.__lumenPlayer?.state({level:.5}) ?? null")
}

pub fn action_call(action: &Action, id: &str) -> String {
    let call = match action {
        Action::Start => format!("start('{id}')"),
        Action::Resume => format!("resume('{id}')"),
        Action::Pause => format!("pause('{id}')"),
        Action::SkipAd => "skipAd()".to_owned(),
        Action::Seek(fraction) => format!("seek('{id}', {fraction:.5})"),
    };
    format!("window.__lumenPlayer?.{call}")
}

/// Tells the script that the song `id`, as read under `title` in `epoch`, may be
/// heard. The title is the page's own text, so it goes in as a quoted string.
pub fn hear_call(id: &str, title: &str, epoch: u64) -> String {
    let title = serde_json::Value::from(title);
    format!("window.__lumenPlayer?.hear('{id}', {title}, {epoch})")
}

#[cfg(test)]
#[path = "page_tests.rs"]
mod tests;
