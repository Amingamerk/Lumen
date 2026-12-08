//! Matching imported Spotify songs to YouTube Music, so that they can be played:
//! the scoring (`score.rs`) and the paced background queue (`service.rs`).

mod score;
mod service;

pub use score::{WEIGHTS, best, measure, review_limits, same_song, words};
pub use service::{MatchStatus, Matcher};
