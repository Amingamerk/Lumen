//! A window onto a list of Tracks. The whole list stays in Rust; the UI gets
//! only the rows it is about to show.

use serde::Serialize;

use super::TrackRow;

/// The most rows one slice carries, whatever is asked for. A list never shows
/// more than a screenful, so this only stops a whole long playlist going over IPC.
pub const MAX_SLICE: usize = 200;

/// Some consecutive rows of a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrackSlice {
    /// How many Tracks the whole list has.
    pub total: usize,
    /// The position of the first row that was asked for, counted from 0.
    pub offset: usize,
    pub tracks: Vec<TrackRow>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn slices_serialize_for_the_ui() {
        let slice = TrackSlice {
            total: 5,
            offset: 4,
            tracks: vec![TrackRow {
                id: Uuid::from_u128(4),
                ..TrackRow::untagged("Track 4".to_owned())
            }],
        };

        assert_eq!(
            serde_json::to_value(slice).unwrap(),
            json!({
                "total": 5,
                "offset": 4,
                "tracks": [{
                    "id": "00000000-0000-0000-0000-000000000004",
                    "title": "Track 4",
                    "artists": [],
                    "album": null,
                    "durationMs": 0,
                    "hasArt": false,
                    "sources": []
                }]
            })
        );
    }
}
