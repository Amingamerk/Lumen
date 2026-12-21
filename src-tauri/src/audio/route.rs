//! One engine out of two: Spotify songs go to Spotify's own web player, every
//! other media to libmpv. Loading one side lets go of the other.

use std::time::Duration;

use super::{AudioDevice, Engine, EngineError, Equalizer, Media};

pub struct RoutingEngine<L, W> {
    local: L,
    web: W,
    /// Whether the web player holds the media.
    on_web: bool,
}

impl<L: Engine, W: Engine> RoutingEngine<L, W> {
    pub fn new(local: L, web: W) -> Self {
        Self {
            local,
            web,
            on_web: false,
        }
    }
}

impl<L: Engine, W: Engine> RoutingEngine<L, W> {
    fn loaded(&mut self) -> &mut dyn Engine {
        if self.on_web {
            &mut self.web
        } else {
            &mut self.local
        }
    }
}

impl<L: Engine, W: Engine> Engine for RoutingEngine<L, W> {
    fn load(&mut self, media: &Media, start: Duration) -> Result<(), EngineError> {
        if matches!(media, Media::Spotify { .. }) {
            self.local.stop();
            let loaded = self.web.load(media, start);
            self.on_web = loaded.is_ok();
            if loaded.is_err() {
                self.web.stop();
            }
            return loaded;
        }
        if std::mem::take(&mut self.on_web) {
            self.web.stop();
        }
        self.local.load(media, start)
    }

    fn stop(&mut self) {
        self.local.stop();
        if std::mem::take(&mut self.on_web) {
            self.web.stop();
        }
    }

    fn set_playing(&mut self, playing: bool) {
        self.loaded().set_playing(playing);
    }

    /// No gapless handover into or out of the web player.
    fn set_next(&mut self, media: Option<&Media>) -> bool {
        let web = matches!(media, Some(Media::Spotify { .. }));
        let media = media.filter(|_| !web && !self.on_web);
        self.local.set_next(media)
    }

    fn follow_next(&mut self) -> bool {
        !self.on_web && self.local.follow_next()
    }

    fn keep_web(&mut self, keep: bool) {
        self.web.keep_web(keep);
    }

    fn seek(&mut self, position: Duration) {
        self.loaded().seek(position);
    }

    /// Both, so either side starts at the volume that is set.
    fn set_volume(&mut self, volume: u8) {
        self.local.set_volume(volume);
        self.web.set_volume(volume);
    }

    fn set_loudness_normalization(&mut self, enabled: bool) {
        self.local.set_loudness_normalization(enabled);
    }

    fn set_equalizer(&mut self, equalizer: &Equalizer) {
        self.local.set_equalizer(equalizer);
    }

    fn set_crossfade(&mut self, secs: u8) {
        self.local.set_crossfade(secs);
    }

    fn audio_devices(&self) -> Vec<AudioDevice> {
        self.local.audio_devices()
    }

    fn set_audio_device(&mut self, name: &str) -> Result<(), EngineError> {
        self.local.set_audio_device(name)
    }

    fn position(&self) -> Duration {
        if self.on_web {
            self.web.position()
        } else {
            self.local.position()
        }
    }

    fn duration(&self) -> Duration {
        if self.on_web {
            self.web.duration()
        } else {
            self.local.duration()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::FakeEngine;

    struct Rig {
        engine: RoutingEngine<FakeEngine, FakeEngine>,
        local: FakeEngine,
        web: FakeEngine,
    }

    fn rig() -> Rig {
        let (local, web) = (FakeEngine::default(), FakeEngine::default());
        Rig {
            engine: RoutingEngine::new(local.clone(), web.clone()),
            local,
            web,
        }
    }

    fn spotify() -> Media {
        Media::Spotify {
            track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            title: "Song".to_owned(),
        }
    }

    fn stream() -> Media {
        Media::Stream {
            url: "https://a.googlevideo.com/v".to_owned(),
            headers: Vec::new(),
            expires_at: None,
        }
    }

    #[test]
    fn a_spotify_song_goes_to_the_web_player_and_stops_the_other() {
        let mut rig = rig();
        rig.engine.load(&stream(), Duration::ZERO).unwrap();

        rig.engine.load(&spotify(), Duration::from_secs(3)).unwrap();

        assert_eq!(rig.web.fake().loads, [(spotify(), Duration::from_secs(3))]);
        assert_eq!(rig.local.fake().loads.len(), 1);
        assert_eq!(rig.local.fake().stops, 1);
    }

    #[test]
    fn every_other_media_goes_to_libmpv_and_stops_the_web_player() {
        for media in [stream(), Media::File("a.mp3".into())] {
            let mut rig = rig();
            rig.engine.load(&spotify(), Duration::ZERO).unwrap();

            rig.engine.load(&media, Duration::ZERO).unwrap();

            assert_eq!(rig.local.fake().loads, [(media, Duration::ZERO)]);
            assert_eq!(rig.web.fake().loads.len(), 1);
            assert_eq!(rig.web.fake().stops, 1);
        }
    }

    #[test]
    fn the_next_spotify_song_leaves_the_web_player_loaded() {
        let mut rig = rig();
        rig.engine.load(&spotify(), Duration::ZERO).unwrap();

        rig.engine.load(&spotify(), Duration::ZERO).unwrap();

        assert_eq!(rig.web.fake().stops, 0);
    }

    #[test]
    fn a_refused_song_leaves_nothing_loaded_on_either_side() {
        let mut rig = rig();
        rig.engine.load(&spotify(), Duration::ZERO).unwrap();
        rig.web.fake().refuse = Some(EngineError::Unplayable);

        let refused = rig.engine.load(&spotify(), Duration::ZERO);

        assert_eq!(refused, Err(EngineError::Unplayable));
        assert_eq!(rig.web.fake().stops, 1);
        rig.engine.set_playing(true);
        assert!(rig.local.fake().playing && !rig.web.fake().playing);
    }

    #[test]
    fn a_stop_stops_both() {
        let mut rig = rig();
        rig.engine.load(&spotify(), Duration::ZERO).unwrap();

        rig.engine.stop();

        assert_eq!((rig.local.fake().stops, rig.web.fake().stops), (2, 1));
    }

    #[test]
    fn controls_and_the_clock_belong_to_the_side_that_is_loaded() {
        let mut rig = rig();
        rig.engine.load(&spotify(), Duration::ZERO).unwrap();
        rig.web.fake().duration = Duration::from_secs(200);

        rig.engine.set_playing(true);
        rig.engine.seek(Duration::from_secs(9));

        assert!(rig.web.fake().playing && !rig.local.fake().playing);
        assert_eq!(rig.engine.position(), Duration::from_secs(9));
        assert_eq!(rig.engine.duration(), Duration::from_secs(200));

        rig.engine.load(&stream(), Duration::ZERO).unwrap();
        rig.local.fake().duration = Duration::from_secs(100);
        rig.engine.set_playing(true);
        rig.engine.seek(Duration::from_secs(4));

        assert!(rig.local.fake().playing);
        assert_eq!(rig.local.fake().position, Duration::from_secs(4));
        assert_eq!(rig.engine.duration(), Duration::from_secs(100));
    }

    #[test]
    fn the_volume_reaches_both_sides() {
        let mut rig = rig();

        rig.engine.set_volume(30);

        assert_eq!(rig.local.fake().volume, 30);
        assert_eq!(rig.web.fake().volume, 30);
    }

    #[test]
    fn there_is_no_gapless_handover_into_or_out_of_the_web_player() {
        let mut rig = rig();
        rig.engine.load(&stream(), Duration::ZERO).unwrap();
        assert!(rig.engine.set_next(Some(&stream())));

        // Into it: what libmpv held is dropped.
        assert!(!rig.engine.set_next(Some(&spotify())));
        assert_eq!(rig.local.fake().next, None);
        assert!(!rig.engine.follow_next());

        // Out of it.
        rig.engine.load(&spotify(), Duration::ZERO).unwrap();
        assert!(!rig.engine.set_next(Some(&stream())));
        assert!(!rig.engine.follow_next());
        assert_eq!(rig.local.fake().handed.len(), 1);
        assert!(rig.web.fake().handed.is_empty());
    }

    #[test]
    fn a_spotify_song_is_never_crossfaded_into_or_out_of() {
        let mut rig = rig();
        rig.engine.set_crossfade(8);
        rig.engine.load(&stream(), Duration::ZERO).unwrap();

        // Into the web player: libmpv is given nothing to fade into.
        assert!(!rig.engine.set_next(Some(&spotify())));
        assert_eq!(rig.local.fake().next, None);

        // Out of it: the web player's song has no deck to fade out of.
        rig.engine.load(&spotify(), Duration::ZERO).unwrap();
        assert!(!rig.engine.set_next(Some(&stream())));
        assert!(!rig.engine.follow_next());
        assert_eq!(rig.local.fake().handed.len(), 0);
    }

    #[test]
    fn libmpv_still_goes_on_to_its_next_song() {
        let mut rig = rig();
        rig.engine.load(&stream(), Duration::ZERO).unwrap();
        rig.engine.set_next(Some(&stream()));

        assert!(rig.engine.follow_next());
    }

    #[test]
    fn what_comes_next_is_the_web_players_to_know() {
        let mut rig = rig();

        rig.engine.keep_web(true);

        assert!(rig.web.fake().keep);
        assert!(!rig.local.fake().keep);
    }

    #[test]
    fn loudness_normalization_and_audio_devices_route_to_local_only() {
        let mut rig = rig();
        rig.local.fake().audio_devices = vec![
            AudioDevice {
                name: "auto".to_owned(),
                description: "Autoselect device".to_owned(),
            },
            AudioDevice {
                name: "wasapi/{1}".to_owned(),
                description: "Speakers".to_owned(),
            },
        ];

        rig.engine.set_loudness_normalization(true);
        assert!(rig.local.fake().loudness_normalization);
        assert!(!rig.web.fake().loudness_normalization);

        let eq = Equalizer {
            enabled: true,
            preset: "Rock".to_owned(),
            bands: [5.0, 3.0, -2.0, -1.0, 3.0, 5.0],
        };
        rig.engine.set_equalizer(&eq);
        assert_eq!(rig.local.fake().equalizer, eq);
        assert_eq!(rig.web.fake().equalizer, Equalizer::default());

        rig.engine.set_crossfade(6);
        assert_eq!(rig.local.fake().crossfade_secs, 6);
        assert_eq!(rig.web.fake().crossfade_secs, 0);

        assert_eq!(rig.engine.audio_devices().len(), 2);
        rig.engine.set_audio_device("wasapi/{1}").unwrap();
        assert_eq!(rig.local.fake().audio_device.as_deref(), Some("wasapi/{1}"));
        assert_eq!(rig.web.fake().audio_device, None);
    }
}
