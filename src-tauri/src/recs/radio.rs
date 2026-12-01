//! The songs of a radio: those the services offer mixed with the library's own,
//! under the rules of a pick. It sends nothing and reads the whole library, so
//! it is not for the player.

use std::collections::HashSet;

use uuid::Uuid;

use super::taste::{Snapshot, WEIGHTS};
use crate::catalog::{SourceKind, Track};
use crate::library::{Library, LibraryError, LibrarySong};

/// How many songs a radio from the library alone holds.
pub const OWN_LENGTH: usize = 25;

/// What a radio queues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Radio {
    /// Library ids, in the order they play.
    pub songs: Vec<Uuid>,
    /// They are the library's own picks, as nothing offered was left.
    pub own: bool,
}

/// What the services offered for a radio, each in its own order.
#[derive(Debug, Clone, Default)]
pub struct Offered {
    pub youtube: Vec<Track>,
    pub soundcloud: Vec<Track>,
}

/// The songs to queue behind `current`: those `offered`, mixed with the user's
/// own songs, or else picks from the library alone. The offered songs queued
/// are kept in the library. `history` is what the Queue holds before `current`
/// and `upcoming` what stays behind it.
pub fn pick(
    library: &Library,
    history: &[Uuid],
    current: Uuid,
    upcoming: &[Uuid],
    offered: &Offered,
) -> Result<Radio, LibraryError> {
    mix(library, history, current, upcoming, offered, Thin::Own)
}

/// The songs a Queue that is about to run out goes on with: as [`pick`] mixes
/// them, but empty unless an offered song is new, neither queued nor played
/// lately. The library alone is left to autoplay, which goes on meanwhile.
pub fn refill(
    library: &Library,
    history: &[Uuid],
    current: Uuid,
    upcoming: &[Uuid],
    offered: &Offered,
) -> Result<Vec<Uuid>, LibraryError> {
    if offered.youtube.is_empty() && offered.soundcloud.is_empty() {
        return Ok(Vec::new());
    }
    let radio = mix(library, history, current, upcoming, offered, Thin::Nothing)?;
    Ok(radio.songs)
}

/// What a mix holds when it has nothing offered to give.
#[derive(Clone, Copy, PartialEq)]
enum Thin {
    /// Picks from the library alone.
    Own,
    /// No song.
    Nothing,
}

fn mix(
    library: &Library,
    history: &[Uuid],
    current: Uuid,
    upcoming: &[Uuid],
    offered: &Offered,
    thin: Thin,
) -> Result<Radio, LibraryError> {
    let mut listening = library.listening()?;
    let known: HashSet<Uuid> = listening.songs.iter().map(|s| s.track.id).collect();
    // The offered songs the library has not under their ids: the rules see them
    // beside it, so that a copy of one it has counts as that song.
    let offers = || offered.youtube.iter().chain(&offered.soundcloud);
    let mut new = HashSet::new();
    for track in offers() {
        if !known.contains(&track.id) && new.insert(track.id) {
            listening.songs.push(LibrarySong {
                track: track.clone(),
                liked: false,
                barred: false,
            });
        }
    }
    let snapshot = Snapshot::new(&WEIGHTS, &listening);
    let now_ms = library.now_ms();
    let ids = |tracks: &[Track]| tracks.iter().map(|track| track.id).collect::<Vec<_>>();
    let youtube = ids(&offered.youtube);
    let soundcloud = ids(&offered.soundcloud);
    let favourites = snapshot.favourites(&WEIGHTS, now_ms, history, OWN_LENGTH);
    let mut songs = snapshot.radio(
        &WEIGHTS,
        history,
        current,
        upcoming,
        &[
            (WEIGHTS.radio_youtube, &youtube),
            (WEIGHTS.radio_soundcloud, &soundcloud),
            (WEIGHTS.radio_history, &favourites),
        ],
    );
    let theirs: HashSet<usize> = offers()
        .filter_map(|track| snapshot.song_of(track.id))
        .collect();
    if thin == Thin::Nothing {
        // A song played lately comes back only when all are: autoplay says
        // which, with the whole library to choose from.
        let held = snapshot.held_back(&WEIGHTS, history);
        songs.retain(|&id| {
            !snapshot
                .song_of(id)
                .is_some_and(|song| held.contains(&song))
        });
    }
    let own = !songs
        .iter()
        .filter_map(|&id| snapshot.song_of(id))
        .any(|song| theirs.contains(&song));
    if own && thin == Thin::Nothing {
        songs.clear();
    } else if own {
        let mut queued = upcoming.to_vec();
        while queued.len() - upcoming.len() < OWN_LENGTH {
            let next = snapshot.pick(&WEIGHTS, now_ms, history, current, &queued);
            let Some(next) = next else { break };
            queued.push(next);
        }
        songs = queued.split_off(upcoming.len());
    }
    // A queued song is one the library holds, under the id it is kept by, with
    // the refs of every service that offered it.
    let library_songs = &listening.songs[..known.len()];
    for id in &mut songs {
        let song = snapshot.song_of(*id);
        let copies: Vec<&Track> = offers()
            .filter(|track| snapshot.song_of(track.id) == song)
            .collect();
        if !copies.is_empty() {
            *id = keep(library, &snapshot, library_songs, *id, &copies)?;
        }
    }
    Ok(Radio { songs, own })
}

/// Keeps the song picked as `id` with the refs `offers` have of it, and gives
/// the id it is kept under. One the library has is added to, not rewritten. A
/// Spotify song is left as it is: its Match alone says what else plays it. A
/// barred SoundCloud copy is only kept if an offer gives it a YouTube ref.
fn keep(
    library: &Library,
    snapshot: &Snapshot,
    library_songs: &[LibrarySong],
    id: Uuid,
    offers: &[&Track],
) -> Result<Uuid, LibraryError> {
    let spotify = |track: &Track| {
        let mut sources = track.sources.iter();
        sources.any(|source| source.kind == SourceKind::Spotify)
    };
    let picked = library_songs.iter().find(|entry| entry.track.id == id);
    if picked.is_some_and(|entry| spotify(&entry.track)) {
        return Ok(id);
    }
    let song = snapshot.song_of(id);
    let kept = picked
        .or_else(|| {
            library_songs.iter().find(|entry| {
                snapshot.song_of(entry.track.id) == song && !spotify(&entry.track) && !entry.barred
            })
        })
        .or_else(|| {
            library_songs
                .iter()
                .find(|entry| snapshot.song_of(entry.track.id) == song && !spotify(&entry.track))
        });
    if let Some(kept) = kept {
        let merged = merge_offers(&kept.track, offers);
        let still_barred = kept.barred
            && merged
                .playable_source()
                .is_some_and(|source| source.kind == SourceKind::SoundCloud);
        if !still_barred {
            return if merged.sources.len() == kept.track.sources.len() {
                Ok(merged.id)
            } else {
                library.keep(&merged)
            };
        }
    }
    let Some(offer) = offers.iter().copied().find(|track| track.id == id) else {
        return Ok(id);
    };
    library.keep(&merge_offers(offer, offers))
}

fn merge_offers(track: &Track, offers: &[&Track]) -> Track {
    let mut merged = track.clone();
    for source in offers.iter().flat_map(|offer| &offer.sources) {
        if !merged.sources.iter().any(|has| has.kind == source.kind) {
            merged.sources.push(source.clone());
        }
    }
    merged
}

#[cfg(test)]
mod tests;
