//! The six-band equalizer and the audio filter chain it shares with loudness
//! normalization. Pure data and strings: libmpv applies the chain in the app.

use serde::{Deserialize, Serialize};

/// Number of bands.
pub const BAND_COUNT: usize = 6;
/// Centre frequency of each band, in Hz.
pub const BAND_FREQUENCIES: [u32; BAND_COUNT] = [60, 150, 400, 1_000, 2_400, 15_000];
/// Largest boost or cut of a band, in dB.
pub const BAND_LIMIT_DB: f32 = 12.0;
/// The preset name of bands that match no named preset.
pub const PRESET_CUSTOM: &str = "Custom";
/// The preset name of all-zero bands.
pub const PRESET_FLAT: &str = "Flat";

/// Dynamic loudness normalizer, one filter of the chain. A short 150 ms frame
/// window keeps seeking and gapless handovers responsive.
pub const LOUDNESS_FILTER: &str = "dynaudnorm=f=150:g=15";

/// Width of each band as a Q factor.
const BAND_Q: f32 = 1.4;

/// Named presets, in the order the Settings page lists them. `Custom` is not
/// here: it keeps whatever bands the user set.
pub const PRESETS: [(&str, [f32; BAND_COUNT]); 10] = [
    ("Flat", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Acoustic", [4.0, 3.0, 1.0, 1.0, 3.0, 3.0]),
    ("Bass Booster", [6.0, 4.5, 1.5, 0.0, 0.0, 0.0]),
    ("Classical", [3.0, 2.0, -1.0, -1.0, 2.0, 3.0]),
    ("Electronic", [5.0, 3.0, -1.0, 2.0, 3.0, 5.0]),
    ("Hip-Hop", [5.0, 4.0, 1.0, 2.0, -1.0, 2.0]),
    ("Pop", [-1.5, 1.5, 4.0, 3.0, 1.0, -1.5]),
    ("Rock", [5.0, 3.0, -2.0, -1.0, 3.0, 5.0]),
    ("Treble Booster", [0.0, 0.0, 0.0, 2.0, 5.0, 6.5]),
    ("Vocal Booster", [-2.0, -1.0, 3.0, 4.0, 3.0, 0.0]),
];

/// What the user set: switched on or off, a preset name, and one gain per band.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Equalizer {
    pub enabled: bool,
    pub preset: String,
    pub bands: [f32; BAND_COUNT],
}

impl Default for Equalizer {
    fn default() -> Self {
        Self {
            enabled: false,
            preset: PRESET_FLAT.to_owned(),
            bands: [0.0; BAND_COUNT],
        }
    }
}

impl Equalizer {
    /// Clamps every band to the limit in steps of 0.1 dB (a number that is not
    /// finite becomes 0) and turns an unknown preset into `Custom`.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        for band in &mut self.bands {
            *band = if band.is_finite() {
                let rounded = ((band.clamp(-BAND_LIMIT_DB, BAND_LIMIT_DB)) * 10.0).round() / 10.0;
                // A cut that rounds to nothing is 0, not -0.
                if rounded == 0.0 { 0.0 } else { rounded }
            } else {
                0.0
            };
        }
        let known = self.preset == PRESET_CUSTOM || PRESETS.iter().any(|(n, _)| *n == self.preset);
        if !known {
            self.preset = PRESET_CUSTOM.to_owned();
        }
        self
    }

    /// Whether any band changes the sound.
    fn shapes_sound(&self) -> bool {
        self.enabled && self.bands.iter().any(|gain| *gain != 0.0)
    }

    /// The stored form: JSON.
    pub fn to_setting(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Reads the stored form. Anything unreadable is the default, switched off.
    pub fn from_setting(raw: Option<&str>) -> Self {
        raw.and_then(|raw| serde_json::from_str::<Self>(raw).ok())
            .map_or_else(Self::default, Self::sanitized)
    }
}

/// The bands of a named preset.
#[cfg(test)]
fn preset_bands(name: &str) -> Option<[f32; BAND_COUNT]> {
    PRESETS.iter().find(|(n, _)| *n == name).map(|(_, b)| *b)
}

/// The libmpv `af` value for the equalizer and loudness normalization together:
/// peaking bands first (0 dB bands left out), then the normalizer, in one
/// `lavfi` graph. Empty when neither changes the sound.
pub fn audio_filter(loudness: bool, equalizer: &Equalizer) -> String {
    let mut filters = Vec::new();
    if equalizer.shapes_sound() {
        let sanitized = equalizer.clone().sanitized();
        for (frequency, gain) in BAND_FREQUENCIES.iter().zip(sanitized.bands) {
            if gain != 0.0 {
                filters.push(format!("equalizer=f={frequency}:t=q:w={BAND_Q}:g={gain}"));
            }
        }
    }
    if loudness {
        filters.push(LOUDNESS_FILTER.to_owned());
    }
    if filters.is_empty() {
        String::new()
    } else {
        format!("lavfi=[{}]", filters.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(bands: [f32; BAND_COUNT]) -> Equalizer {
        Equalizer {
            enabled: true,
            preset: PRESET_CUSTOM.to_owned(),
            bands,
        }
    }

    #[test]
    fn nothing_on_is_an_empty_chain() {
        assert_eq!(audio_filter(false, &Equalizer::default()), "");
        assert_eq!(audio_filter(false, &on([0.0; BAND_COUNT])), "");
    }

    #[test]
    fn loudness_alone_is_the_normalizer() {
        assert_eq!(
            audio_filter(true, &Equalizer::default()),
            "lavfi=[dynaudnorm=f=150:g=15]"
        );
    }

    #[test]
    fn equalizer_alone_skips_flat_bands() {
        let eq = on([3.0, 0.0, 0.0, -2.5, 0.0, 12.0]);
        assert_eq!(
            audio_filter(false, &eq),
            "lavfi=[equalizer=f=60:t=q:w=1.4:g=3,equalizer=f=1000:t=q:w=1.4:g=-2.5,\
             equalizer=f=15000:t=q:w=1.4:g=12]"
        );
    }

    #[test]
    fn a_switched_off_equalizer_adds_nothing() {
        let mut eq = on([3.0; BAND_COUNT]);
        eq.enabled = false;
        assert_eq!(audio_filter(false, &eq), "");
        assert_eq!(audio_filter(true, &eq), "lavfi=[dynaudnorm=f=150:g=15]");
    }

    #[test]
    fn both_share_one_chain_with_the_bands_before_the_normalizer() {
        let eq = on([0.0, 4.0, 0.0, 0.0, 0.0, -1.0]);
        assert_eq!(
            audio_filter(true, &eq),
            "lavfi=[equalizer=f=150:t=q:w=1.4:g=4,equalizer=f=15000:t=q:w=1.4:g=-1,\
             dynaudnorm=f=150:g=15]"
        );
    }

    #[test]
    fn gains_clamp_to_the_limit_and_bad_numbers_become_flat() {
        let eq = on([99.0, -99.0, f32::NAN, f32::INFINITY, 1.26, 0.0]).sanitized();
        assert_eq!(eq.bands, [12.0, -12.0, 0.0, 0.0, 1.3, 0.0]);
        let chain = audio_filter(false, &on([99.0, -99.0, 0.0, 0.0, 0.0, 0.0]));
        assert!(chain.contains("g=12") && chain.contains("g=-12"), "{chain}");
    }

    #[test]
    fn a_gain_that_rounds_to_nothing_is_zero_without_a_sign() {
        let eq = on([-0.04, -0.0, 0.04, 0.0, -0.0, -0.01]).sanitized();
        assert!(
            eq.bands.iter().all(|gain| gain.is_sign_positive()),
            "{eq:?}"
        );
        assert_eq!(eq.bands, [0.0; BAND_COUNT]);
        assert!(!eq.to_setting().contains("-0"), "{}", eq.to_setting());
    }

    /// A band gain as the frontend's source writes it: `4`, `4.5`, `-1.5`.
    fn as_typescript(gain: f32) -> String {
        gain.to_string()
    }

    #[test]
    fn the_frontend_table_has_the_same_presets_and_frequencies() {
        const FRONTEND: &str = include_str!("../../../../src/lib/equalizer.ts");

        let label = |frequency: u32| {
            if frequency >= 1_000 {
                format!("{} kHz", f64::from(frequency) / 1_000.0)
            } else {
                format!("{frequency} Hz")
            }
        };
        let labels: Vec<String> = BAND_FREQUENCIES
            .iter()
            .map(|frequency| format!("'{}'", label(*frequency)))
            .collect();
        let bands = format!("EQUALIZER_BANDS = [{}] as const", labels.join(", "));
        assert!(FRONTEND.contains(&bands), "{bands}");

        let limit = format!("EQUALIZER_LIMIT_DB = {BAND_LIMIT_DB}");
        assert!(FRONTEND.contains(&limit), "{limit}");

        // The rows in the frontend's list, in order, and no others.
        let rows: Vec<String> = PRESETS
            .iter()
            .map(|(name, bands)| {
                let gains: Vec<String> = bands.iter().map(|g| as_typescript(*g)).collect();
                format!("{{ name: '{name}', bands: [{}] }},", gains.join(", "))
            })
            .collect();
        let list = FRONTEND
            .split("EQUALIZER_PRESETS")
            .nth(1)
            .and_then(|rest| rest.split("\n];").next())
            .expect("the frontend lists the presets");
        let found: Vec<&str> = list
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("{ name:"))
            .collect();
        assert_eq!(found, rows);
        assert!(FRONTEND.contains(&format!("PRESET_FLAT = '{PRESET_FLAT}'")));
        assert!(FRONTEND.contains(&format!("PRESET_CUSTOM = '{PRESET_CUSTOM}'")));
    }

    #[test]
    fn an_unknown_preset_becomes_custom_and_named_ones_stay() {
        let mut eq = on([0.0; BAND_COUNT]);
        eq.preset = "Disco".to_owned();
        assert_eq!(eq.sanitized().preset, PRESET_CUSTOM);
        let mut eq = on([0.0; BAND_COUNT]);
        eq.preset = "Rock".to_owned();
        assert_eq!(eq.sanitized().preset, "Rock");
    }

    #[test]
    fn every_preset_fits_the_limit_and_flat_is_all_zero() {
        for (name, bands) in PRESETS {
            assert!(bands.iter().all(|g| g.abs() <= BAND_LIMIT_DB), "{name}");
            assert_eq!(preset_bands(name), Some(bands));
        }
        assert_eq!(preset_bands(PRESET_FLAT), Some([0.0; BAND_COUNT]));
        assert_eq!(preset_bands(PRESET_CUSTOM), None);
    }

    #[test]
    fn the_stored_form_round_trips_and_bad_input_is_the_default() {
        let eq = Equalizer {
            enabled: true,
            preset: "Rock".to_owned(),
            bands: [5.0, 3.0, -2.0, -1.0, 3.0, 5.0],
        };
        let raw = eq.to_setting();
        assert!(raw.contains("\"enabled\":true"), "{raw}");
        assert_eq!(Equalizer::from_setting(Some(&raw)), eq);
        assert_eq!(Equalizer::from_setting(None), Equalizer::default());
        assert_eq!(
            Equalizer::from_setting(Some("not json")),
            Equalizer::default()
        );
        let wild = r#"{"enabled":true,"preset":"X","bands":[50,0,0,0,0,-50]}"#;
        let restored = Equalizer::from_setting(Some(wild));
        assert_eq!(restored.bands, [12.0, 0.0, 0.0, 0.0, 0.0, -12.0]);
        assert_eq!(restored.preset, PRESET_CUSTOM);
    }
}
