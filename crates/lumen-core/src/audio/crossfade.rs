//! Crossfade: the rules for when two songs overlap and how loud each one is
//! while they do. The decks themselves are the engine's (libmpv in the app).

use std::time::Duration;

/// The longest crossfade, in seconds. `0` is off.
pub const MAX_CROSSFADE_SECS: u8 = 12;
/// A fade shorter than this is not started: the songs are cut at the end, as
/// without a crossfade.
pub const MIN_RAMP: Duration = Duration::from_millis(300);

/// A saved or asked-for length, held to what is allowed.
pub fn clamp_crossfade_secs(secs: u8) -> u8 {
    secs.min(MAX_CROSSFADE_SECS)
}

/// The length saved as text, or off when it is missing or unreadable.
pub fn crossfade_from_setting(raw: Option<&str>) -> u8 {
    raw.and_then(|raw| raw.trim().parse::<u8>().ok())
        .map_or(0, clamp_crossfade_secs)
}

/// Whether a song of `duration` is long enough to be faded out of or into: at
/// least twice the crossfade, so its own fade in and fade out never meet. The
/// engine asks it of the outgoing song when the next one is staged, and of the
/// incoming one when the fade would begin.
pub fn can_crossfade(secs: u8, duration: Duration) -> bool {
    let secs = clamp_crossfade_secs(secs);
    secs > 0 && duration >= Duration::from_secs(u64::from(secs) * 2)
}

/// How long the fade lasts when it starts with `remaining` of the outgoing
/// song left: the whole crossfade, or less if the start came late. `None` when
/// too little is left to be worth it.
pub fn ramp_length(secs: u8, remaining: Duration) -> Option<Duration> {
    let secs = clamp_crossfade_secs(secs);
    let ramp = remaining.min(Duration::from_secs(u64::from(secs)));
    (secs > 0 && ramp >= MIN_RAMP).then_some(ramp)
}

/// How far a fade of `ramp` has come, from 0 to 1, with `remaining` of the
/// outgoing song left.
pub fn fade_progress(ramp: Duration, remaining: Duration) -> f64 {
    if ramp.is_zero() {
        return 1.0;
    }
    (1.0 - remaining.as_secs_f64() / ramp.as_secs_f64()).clamp(0.0, 1.0)
}

/// The share of the loudness the outgoing and the incoming song keep at
/// `progress`: an equal-power curve, so the sum of their powers stays one and
/// the middle of the fade is no quieter than its ends.
pub fn fade_levels(progress: f64) -> (f64, f64) {
    let angle = progress.clamp(0.0, 1.0) * std::f64::consts::FRAC_PI_2;
    (angle.cos(), angle.sin())
}

/// What mpv's `volume` is set to for a deck that is to keep `level` (0 to 1) of
/// the loudness of `volume`. mpv's volume is cubic in the amplitude it applies,
/// so the level goes through a cube root.
pub fn deck_volume(volume: u8, level: f64) -> f64 {
    f64::from(volume) * level.clamp(0.0, 1.0).cbrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_length_is_held_to_zero_through_twelve() {
        assert_eq!(clamp_crossfade_secs(0), 0);
        assert_eq!(clamp_crossfade_secs(7), 7);
        assert_eq!(clamp_crossfade_secs(12), 12);
        assert_eq!(clamp_crossfade_secs(13), 12);
        assert_eq!(clamp_crossfade_secs(255), 12);
    }

    #[test]
    fn a_saved_length_is_read_clamped_and_off_when_unreadable() {
        assert_eq!(crossfade_from_setting(None), 0);
        assert_eq!(crossfade_from_setting(Some("5")), 5);
        assert_eq!(crossfade_from_setting(Some(" 9 ")), 9);
        assert_eq!(crossfade_from_setting(Some("99")), 12);
        assert_eq!(crossfade_from_setting(Some("-3")), 0);
        assert_eq!(crossfade_from_setting(Some("300")), 0);
        assert_eq!(crossfade_from_setting(Some("loud")), 0);
    }

    #[test]
    fn the_fade_is_equal_power_from_end_to_end() {
        assert_eq!(fade_levels(0.0), (1.0, 0.0));
        let (out, incoming) = fade_levels(1.0);
        assert!(near(out, 0.0) && near(incoming, 1.0));
        for step in 0..=20 {
            let (out, incoming) = fade_levels(f64::from(step) / 20.0);
            assert!(near(out * out + incoming * incoming, 1.0));
        }
        let (out, incoming) = fade_levels(0.5);
        assert!(near(out, incoming));
        // Out of range stays at the ends.
        assert_eq!(fade_levels(-1.0), fade_levels(0.0));
        assert_eq!(fade_levels(2.0), fade_levels(1.0));
    }

    #[test]
    fn the_deck_volume_follows_the_level_and_the_users_volume() {
        assert!(near(deck_volume(80, 1.0), 80.0));
        assert!(near(deck_volume(80, 0.0), 0.0));
        // A user who turns the volume down mid-fade scales both decks.
        let (out, incoming) = fade_levels(0.3);
        assert!(deck_volume(40, out) < deck_volume(80, out));
        assert!(deck_volume(40, incoming) < deck_volume(80, incoming));
        assert!(near(deck_volume(0, 0.7), 0.0));
        // The cubic volume of mpv gives back the amplitude asked for.
        assert!(near((deck_volume(100, 0.5) / 100.0).powi(3), 0.5));
    }

    #[test]
    fn only_a_song_twice_the_crossfade_long_is_faded_out_of() {
        let secs = Duration::from_secs;
        assert!(!can_crossfade(0, secs(300)));
        assert!(can_crossfade(5, secs(10)));
        assert!(!can_crossfade(5, Duration::from_millis(9_999)));
        assert!(can_crossfade(12, secs(24)));
        assert!(!can_crossfade(12, secs(23)));
        // Asking for more than the limit is held to the limit.
        assert!(can_crossfade(200, secs(24)));
    }

    #[test]
    fn a_late_start_shortens_the_fade_and_a_very_late_one_skips_it() {
        let secs = Duration::from_secs;
        assert_eq!(ramp_length(6, secs(6)), Some(secs(6)));
        assert_eq!(ramp_length(6, secs(4)), Some(secs(4)));
        assert_eq!(ramp_length(6, secs(30)), Some(secs(6)));
        assert_eq!(ramp_length(6, Duration::from_millis(100)), None);
        assert_eq!(ramp_length(0, secs(6)), None);
    }

    #[test]
    fn progress_runs_from_the_start_of_the_ramp_to_the_end_of_the_song() {
        let ramp = Duration::from_secs(4);
        assert!(near(fade_progress(ramp, Duration::from_secs(4)), 0.0));
        assert!(near(fade_progress(ramp, Duration::from_secs(2)), 0.5));
        assert!(near(fade_progress(ramp, Duration::ZERO), 1.0));
        assert!(near(fade_progress(ramp, Duration::from_secs(9)), 0.0));
        assert!(near(fade_progress(Duration::ZERO, Duration::ZERO), 1.0));
    }
}
