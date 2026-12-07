//! The Search view as the UI draws it. Matching and merging happen in `state`.

use serde::{Deserialize, Serialize};

use super::{HitRow, SearchKind, TopView, TrackRow};

/// The source chip chosen on the Search view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceFilter {
    #[default]
    All,
    YouTube,
    SoundCloud,
    Spotify,
}

/// Where a search stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchStatus {
    /// Nothing has been asked.
    #[default]
    Idle,
    Loading,
    Results,
    NoResults,
    Offline,
    Unexpected,
    /// The account or the gate lets nothing through; their stores say why.
    Blocked,
    /// Spotify only: search stands still after repeated errors.
    Paused,
    /// Spotify only: its web player changed, so Lumen needs an update.
    Changed,
}

/// A search and what it found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchView {
    /// Grows with every change, so the UI can drop a snapshot that arrives
    /// after a newer event.
    pub revision: u64,
    /// The query exactly as it was typed.
    pub query: String,
    pub filter: SourceFilter,
    /// The type chip. Only live results are narrowed by it.
    pub kind: SearchKind,
    pub status: SearchStatus,
    /// Where YouTube Music's share stands; `Idle` when it is not part of this
    /// search.
    pub youtube: SearchStatus,
    /// Where SoundCloud's share stands, in the same way.
    pub soundcloud: SearchStatus,
    /// Where Spotify's share stands, in the same way.
    pub spotify: SearchStatus,
    /// The best match and its songs, when the service named one.
    pub top: Option<TopView>,
    pub tracks: Vec<TrackRow>,
    pub albums: Vec<HitRow>,
    pub artists: Vec<HitRow>,
    pub playlists: Vec<HitRow>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn filters_use_lowercase_names_on_the_wire() {
        let cases = [
            (SourceFilter::All, "all"),
            (SourceFilter::YouTube, "youtube"),
            (SourceFilter::SoundCloud, "soundcloud"),
            (SourceFilter::Spotify, "spotify"),
        ];

        for (filter, wire) in cases {
            assert_eq!(serde_json::to_value(filter).unwrap(), json!(wire));
            assert_eq!(
                serde_json::from_value::<SourceFilter>(json!(wire)).unwrap(),
                filter
            );
        }
        assert!(serde_json::from_value::<SourceFilter>(json!("deezer")).is_err());
    }
}
