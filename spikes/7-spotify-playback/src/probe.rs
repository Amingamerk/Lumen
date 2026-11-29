//! What the page reports about its player, and what Lumen makes of it.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Probe {
    /// The document has loaded.
    pub ready: bool,
    pub path: String,
    pub logged_out: bool,
    pub upgrade_button: bool,
    pub challenge: bool,
    pub has_player: bool,
    pub play_button: bool,
    /// From a track link in the now-playing area, when it has one.
    pub track_id: Option<String>,
    /// The now-playing area links to a track or album page.
    pub music_link: bool,
    pub title: Option<String>,
    pub artist: Option<String>,
    /// The player's own clock.
    pub shown_position: Option<f64>,
    pub shown_duration: Option<f64>,
    /// Counters of the page's media element. No audio data is read.
    pub media: Option<Media>,
    pub ad: AdSignals,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Media {
    pub paused: bool,
    pub current_time: f64,
    pub decoded_bytes: f64,
    pub error_code: Option<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdSignals {
    /// Ad-only elements found in the player bar.
    pub testids: Vec<String>,
    pub title_says_ad: bool,
    pub skip_disabled: bool,
    pub seek_disabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Now {
    Nothing,
    Track,
    Ad,
    /// Something is there that is not clearly music. Never touched.
    Unknown,
}

impl Probe {
    pub fn now(&self) -> Now {
        let ad = &self.ad;
        if !ad.testids.is_empty() || (!self.music_link && ad.title_says_ad) {
            return Now::Ad;
        }
        if self.music_link {
            return Now::Track;
        }
        match (&self.title, ad.skip_disabled) {
            (None, _) => Now::Nothing,
            (Some(_), true) => Now::Ad,
            (Some(_), false) => Now::Unknown,
        }
    }

    pub fn playing(&self) -> bool {
        self.media.as_ref().is_some_and(|m| !m.paused)
    }

    /// Identifies the track: its id, or title and artist when no id is shown.
    pub fn track_key(&self) -> Option<String> {
        if self.now() != Now::Track {
            return None;
        }
        self.track_id.clone().or_else(|| {
            let title = self.title.as_deref()?;
            Some(format!(
                "{title} | {}",
                self.artist.as_deref().unwrap_or("")
            ))
        })
    }

    /// Seconds into the track, from the player's clock, else the media element.
    pub fn position(&self) -> Option<f64> {
        self.shown_position
            .or_else(|| self.media.as_ref().map(|m| m.current_time))
    }

    pub fn remaining(&self) -> Option<f64> {
        Some(self.shown_duration? - self.position()?)
    }
}

/// Average audio bit rate from two readings of the decoder's byte counter.
pub fn kbps(from: (f64, f64), to: (f64, f64)) -> Option<f64> {
    let (seconds, bytes) = (to.0 - from.0, to.1 - from.1);
    (seconds >= 5.0 && bytes > 0.0).then(|| (bytes * 8.0 / seconds / 100.0).round() / 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Probe {
        Probe {
            music_link: true,
            title: Some("Song".into()),
            artist: Some("Band".into()),
            ..Probe::default()
        }
    }

    #[test]
    fn a_music_link_is_a_track() {
        assert_eq!(track().now(), Now::Track);
        assert_eq!(track().track_key().as_deref(), Some("Song | Band"));
    }

    #[test]
    fn any_ad_element_wins() {
        let mut probe = track();
        probe.ad.testids = vec!["ad-link".into()];
        assert_eq!(probe.now(), Now::Ad);
        assert_eq!(probe.track_key(), None);
    }

    #[test]
    fn no_link_with_an_ad_title_or_locked_skip_is_an_ad() {
        let mut probe = Probe {
            title: Some("Spotify".into()),
            ..Probe::default()
        };
        assert_eq!(probe.now(), Now::Unknown);
        probe.ad.skip_disabled = true;
        assert_eq!(probe.now(), Now::Ad);
        probe.ad.skip_disabled = false;
        probe.ad.title_says_ad = true;
        assert_eq!(probe.now(), Now::Ad);
    }

    #[test]
    fn a_song_named_like_an_ad_stays_a_track() {
        let mut probe = track();
        probe.ad.title_says_ad = true;
        assert_eq!(probe.now(), Now::Track);
    }

    #[test]
    fn empty_player_is_nothing() {
        assert_eq!(Probe::default().now(), Now::Nothing);
    }

    #[test]
    fn reads_what_the_script_sends() {
        let json = r#"{"ready":true,"media":{"paused":false,"current_time":3.5,
            "decoded_bytes":10,"error_code":null},"shown_duration":10}"#;
        let probe: Probe = serde_json::from_str(json).unwrap();
        assert!(probe.playing());
        assert_eq!(probe.remaining(), Some(6.5));
    }

    #[test]
    fn computes_the_bit_rate() {
        assert_eq!(kbps((10.0, 0.0), (70.0, 960_000.0)), Some(128.0));
        assert_eq!(kbps((10.0, 0.0), (11.0, 16_000.0)), None);
        assert_eq!(kbps((10.0, 5.0), (70.0, 5.0)), None);
    }
}
