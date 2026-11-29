//! The numbers a run produces. Track ids come from the committed list; nothing
//! about the account is in here.

use std::{collections::BTreeMap, path::Path};

use serde::Serialize;

use crate::{gate::StopReason, probe::AdSignals};

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub mode: String,
    pub started_unix: u64,
    pub finished: bool,
    pub stopped_by: Option<StopReason>,
    pub failure: Option<String>,
    pub tracks: Vec<Track>,
    pub pause_resume: Option<PauseResume>,
    pub seeks: Vec<Seek>,
    pub next: Option<Start>,
    pub ads: Vec<Ad>,
    pub music_secs: f64,
    pub licence_requests: u32,
    pub audio_kbps: Option<f64>,
    /// "endpoint status" to count, for every response of 400 and above.
    pub http_errors: BTreeMap<String, u32>,
    pub pacing_waits_secs: Vec<u64>,
    pub environment: Option<serde_json::Value>,
    pub notes: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Track {
    pub requested_id: String,
    pub start: Option<Start>,
    /// "natural" lets the track end by itself, "paused" stops 2 s early.
    pub ending: String,
    pub duration_secs: Option<f64>,
    pub reached_secs: f64,
    pub whole_track: bool,
    pub seeked: bool,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Start {
    /// From the button press to audio moving, ads excluded.
    pub latency_ms: u64,
    pub ad_first: bool,
    pub playing_id: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct PauseResume {
    pub pause_ms: Option<u64>,
    pub held_position: bool,
    pub resume_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Seek {
    pub to_fraction: f64,
    /// "range", "pointer" or "failed".
    pub method: String,
    pub latency_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Ad {
    pub at_run_secs: u64,
    pub music_secs_before: f64,
    pub starts_before: usize,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub shown_duration_secs: Option<f64>,
    pub lasted_secs: f64,
    pub played: bool,
    pub signals: AdSignals,
}

impl Report {
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        std::fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}
