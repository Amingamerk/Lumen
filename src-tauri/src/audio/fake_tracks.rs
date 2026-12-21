//! Library Tracks the tests of the player hold in memory.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use uuid::Uuid;

use super::TrackLookup;
use crate::catalog::{SourceKind, SourceRef, Track};

/// Library Tracks held in memory. Clones share them, so a test can add more after
/// the player took one.
#[derive(Debug, Clone, Default)]
pub struct FakeTracks(Arc<Mutex<HashMap<Uuid, Track>>>);

impl FakeTracks {
    /// Tracks 1 to `count`, each of 200 seconds and playing from the YouTube
    /// video `v<n>`.
    pub fn of(count: u128) -> Self {
        let tracks = Self::default();
        for n in 1..=count {
            tracks.add(Self::track(n));
        }
        tracks
    }

    pub fn track(n: u128) -> Track {
        Track {
            id: Uuid::from_u128(n),
            title: format!("Track {n}"),
            artists: vec!["Mira Sol".to_owned()],
            album: None,
            duration_ms: 200_000,
            artwork_url: None,
            isrc: None,
            sources: vec![SourceRef {
                kind: SourceKind::YouTube,
                id: format!("v{n}"),
            }],
        }
    }

    /// These Tracks. One that no service streams gets a YouTube video, so that
    /// every one of them plays.
    pub fn playable(songs: &[Track]) -> Self {
        let tracks = Self::default();
        for song in songs {
            let mut song = song.clone();
            if song.playable_source().is_none() {
                song.sources.push(SourceRef {
                    kind: SourceKind::YouTube,
                    id: format!("v{}", song.id.as_u128()),
                });
            }
            tracks.add(song);
        }
        tracks
    }

    pub fn add(&self, track: Track) {
        self.0.lock().unwrap().insert(track.id, track);
    }

    pub fn ids(count: u128) -> Vec<Uuid> {
        (1..=count).map(Uuid::from_u128).collect()
    }
}

impl TrackLookup for FakeTracks {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.lock().unwrap().get(&id).cloned()
    }
}
