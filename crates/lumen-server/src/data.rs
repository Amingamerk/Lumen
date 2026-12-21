//! The library as OpenSubsonic sees it: kept songs that can actually play,
//! grouped into artists and albums. Everything here reads SQLite only; nothing
//! resolves a stream.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use lumen_core::catalog::Track;
use lumen_core::library::{Library, LibraryError};
use md5::{Digest, Md5};
use uuid::Uuid;

/// Shown for a song whose artist or album is not known.
pub const UNKNOWN_ARTIST: &str = "[Unknown Artist]";
pub const UNKNOWN_ALBUM: &str = "[Unknown Album]";

/// One song that can play: its Track has a YouTube Music or SoundCloud source,
/// found directly or through a cached Match.
#[derive(Debug, Clone)]
pub struct Song {
    pub track: Track,
    /// Liked in Lumen, or imported from the likes of a service.
    pub liked: bool,
}

impl Song {
    pub fn id(&self) -> Uuid {
        self.track.id
    }

    pub fn artist_name(&self) -> &str {
        self.track
            .artists
            .first()
            .map(String::as_str)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(UNKNOWN_ARTIST)
    }

    pub fn album_name(&self) -> &str {
        self.track
            .album
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(UNKNOWN_ALBUM)
    }

    pub fn artist_id(&self) -> String {
        artist_id(self.artist_name())
    }

    pub fn album_id(&self) -> String {
        album_id(self.artist_name(), self.album_name())
    }
}

fn digest(parts: &[&str]) -> String {
    let mut hash = Md5::new();
    for part in parts {
        hash.update(part.to_lowercase().as_bytes());
        hash.update([0]);
    }
    hex::encode(&hash.finalize()[..8])
}

pub fn artist_id(name: &str) -> String {
    format!("ar-{}", digest(&[name]))
}

pub fn album_id(artist: &str, album: &str) -> String {
    format!("al-{}", digest(&[artist, album]))
}

/// What the library knew when the snapshot was read.
struct Snapshot {
    version: u64,
    /// Every Track, playable ones only.
    songs: HashMap<Uuid, Arc<Song>>,
}

/// An artist of the kept songs.
#[derive(Debug, Clone)]
pub struct ArtistEntry {
    pub id: String,
    pub name: String,
    pub albums: Vec<AlbumEntry>,
    pub song_count: usize,
}

/// An album of the kept songs.
#[derive(Debug, Clone)]
pub struct AlbumEntry {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub artist_id: String,
    pub songs: Vec<Arc<Song>>,
}

impl AlbumEntry {
    pub fn duration_ms(&self) -> u64 {
        self.songs
            .iter()
            .map(|song| u64::from(song.track.duration_ms))
            .sum()
    }

    pub fn starred(&self) -> bool {
        self.songs.iter().any(|song| song.liked)
    }
}

/// The kept, playable songs, sorted by artist, album and title.
pub struct Kept {
    pub songs: Vec<Arc<Song>>,
}

impl Kept {
    pub fn albums(&self) -> Vec<AlbumEntry> {
        let mut by_id: BTreeMap<String, AlbumEntry> = BTreeMap::new();
        for song in &self.songs {
            by_id
                .entry(song.album_id())
                .or_insert_with(|| AlbumEntry {
                    id: song.album_id(),
                    name: song.album_name().to_owned(),
                    artist: song.artist_name().to_owned(),
                    artist_id: song.artist_id(),
                    songs: Vec::new(),
                })
                .songs
                .push(Arc::clone(song));
        }
        let mut albums: Vec<AlbumEntry> = by_id.into_values().collect();
        albums.sort_by_cached_key(|album| album.name.to_lowercase());
        albums
    }

    pub fn artists(&self) -> Vec<ArtistEntry> {
        let mut by_id: BTreeMap<String, ArtistEntry> = BTreeMap::new();
        for album in self.albums() {
            let entry = by_id
                .entry(album.artist_id.clone())
                .or_insert_with(|| ArtistEntry {
                    id: album.artist_id.clone(),
                    name: album.artist.clone(),
                    albums: Vec::new(),
                    song_count: 0,
                });
            entry.song_count += album.songs.len();
            entry.albums.push(album);
        }
        let mut artists: Vec<ArtistEntry> = by_id.into_values().collect();
        artists.sort_by_cached_key(|artist| artist.name.to_lowercase());
        artists
    }

    pub fn song(&self, id: Uuid) -> Option<&Arc<Song>> {
        self.songs.iter().find(|song| song.id() == id)
    }
}

/// The library with a cache of its songs that follows the library's own
/// change counter.
pub struct LibraryData {
    library: Arc<Library>,
    cache: Mutex<Option<Arc<Snapshot>>>,
}

impl LibraryData {
    pub fn new(library: Arc<Library>) -> Self {
        Self {
            library,
            cache: Mutex::new(None),
        }
    }

    pub fn library(&self) -> &Library {
        &self.library
    }

    fn snapshot(&self) -> Result<Arc<Snapshot>, LibraryError> {
        let version = self.library.listening_version();
        {
            let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(held) = cache.as_ref().filter(|held| held.version == version) {
                return Ok(Arc::clone(held));
            }
        }
        let listening = self.library.listening()?;
        let songs = listening
            .songs
            .into_iter()
            .filter(|song| !song.barred && song.track.playable_source().is_some())
            .map(|song| {
                (
                    song.track.id,
                    Arc::new(Song {
                        track: song.track,
                        liked: song.liked,
                    }),
                )
            })
            .collect();
        let fresh = Arc::new(Snapshot { version, songs });
        *self.cache.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&fresh));
        Ok(fresh)
    }

    /// One playable song by id, kept or not.
    pub fn song(&self, id: Uuid) -> Result<Option<Arc<Song>>, LibraryError> {
        Ok(self.snapshot()?.songs.get(&id).cloned())
    }

    /// The songs of the playlist that can play, in its order, with where each
    /// sits among all of its entries.
    pub fn playlist_songs(&self, id: &str) -> Result<Vec<(usize, Arc<Song>)>, LibraryError> {
        let snapshot = self.snapshot()?;
        Ok(self
            .library
            .playlist_track_ids(id)?
            .into_iter()
            .enumerate()
            .filter_map(|(at, track)| {
                snapshot
                    .songs
                    .get(&track)
                    .map(|song| (at, Arc::clone(song)))
            })
            .collect())
    }

    /// Every liked song and every song of a playlist that can play.
    pub fn kept(&self) -> Result<Kept, LibraryError> {
        let snapshot = self.snapshot()?;
        let mut ids: HashSet<Uuid> = snapshot
            .songs
            .values()
            .filter(|song| song.liked)
            .map(|song| song.id())
            .collect();
        for playlist in self.library.playlists()? {
            ids.extend(self.library.playlist_track_ids(&playlist.id)?);
        }
        let mut songs: Vec<Arc<Song>> = ids
            .iter()
            .filter_map(|id| snapshot.songs.get(id).cloned())
            .collect();
        songs.sort_by_cached_key(|song| {
            (
                song.artist_name().to_lowercase(),
                song.album_name().to_lowercase(),
                song.track.title.to_lowercase(),
                song.id(),
            )
        });
        Ok(Kept { songs })
    }
}
