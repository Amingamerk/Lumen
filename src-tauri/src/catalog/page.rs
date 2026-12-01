//! The page of an album, artist or playlist that a search hit opens, as the UI
//! draws it. The songs and the service's own ids stay in `state`.

use serde::Serialize;

use super::{HitRow, TrackRow};

/// Where an opened page stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PageStatus {
    /// Its songs are being asked for.
    #[default]
    Loading,
    Ready,
    /// The service lists no song on it.
    Empty,
    Offline,
    Unexpected,
    /// The account or the gate lets nothing through; their stores say why.
    Blocked,
}

/// A hit's page: what it is, and the songs it lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HitPageView {
    pub hit: HitRow,
    pub status: PageStatus,
    pub tracks: Vec<TrackRow>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn statuses_use_camel_case_names_on_the_wire() {
        for (status, wire) in [
            (PageStatus::Loading, "loading"),
            (PageStatus::Ready, "ready"),
            (PageStatus::Empty, "empty"),
            (PageStatus::Offline, "offline"),
            (PageStatus::Unexpected, "unexpected"),
            (PageStatus::Blocked, "blocked"),
        ] {
            assert_eq!(serde_json::to_value(status).unwrap(), json!(wire));
        }
    }
}
