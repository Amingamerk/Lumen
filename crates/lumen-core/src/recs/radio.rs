//! The songs of a radio: those the services offer mixed with the library's own,
//! under the rules of a pick. It sends nothing and reads the whole library, so
//! it is not for the player.

use std::collections::HashSet;

use uuid::Uuid;

use super::Near;
use super::taste::{PickContext, Snapshot, WEIGHTS};
use crate::catalog::{SourceKind, Track};
use crate::library::{Library, LibraryError, LibrarySong, Listening};

/// How many songs a radio from the library alone holds.
pub const OWN_LENGTH: usize = 25;

/// What a radio queues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Radio {
    /// Library ids, in the order they play.
    pub songs: Vec<Uuid>,
    /// They are the library's own picks, as nothing offered was left.
    pub own: bool,
    /// Library ids of the songs that are offered for this seed or an earlier
    /// one: the offers and what the library has of them.
    pub related: Vec<Uuid>,
}

/// What the services offered for a radio, each in its own order.
#[derive(Debug, Clone, Default)]
pub struct Offered {
    pub youtube: Vec<Track>,
    pub soundcloud: Vec<Track>,
}

impl Offered {
    fn all(&self) -> impl Iterator<Item = &Track> {
        self.youtube.iter().chain(&self.soundcloud)
    }

    /// The ids of YouTube Music's list and of SoundCloud's.
    pub(super) fn ids(&self) -> [Vec<Uuid>; 2] {
        [&self.youtube, &self.soundcloud].map(|list| list.iter().map(|track| track.id).collect())
    }
}

/// What the songs of a mix are to be like.
#[derive(Debug, Clone, Default)]
pub struct Seed {
    /// The song the radio is of. The user's own songs that are mixed in are by
    /// one of its artists, or have been offered for it or an earlier seed.
    pub track: Uuid,
    /// What the services offered for the radio's earlier seeds.
    pub earlier: Offered,
}

/// The songs to queue behind `current`: those `offered`, mixed with the user's
/// own songs that relate to the seed, or else picks from the library alone. The offered songs queued
/// are kept in the library. `history` is what the Queue holds before `current`
/// and `upcoming` what stays behind it.
#[cfg(test)]
pub fn pick(
    library: &Library,
    history: &[Uuid],
    current: Uuid,
    upcoming: &[Uuid],
    offered: &Offered,
) -> Result<Radio, LibraryError> {
    let seed = Seed {
        track: current,
        ..Seed::default()
    };
    pick_with_tail(library, history, history, current, upcoming, &seed, offered)
}

/// Picks a radio while holding back only recently played songs, but applying
/// artist spacing over the whole Queue tail.
pub fn pick_with_tail(
    library: &Library,
    recently_played: &[Uuid],
    tail: &[Uuid],
    current: Uuid,
    upcoming: &[Uuid],
    seed: &Seed,
    offered: &Offered,
) -> Result<Radio, LibraryError> {
    let context = Context {
        recently_played,
        tail,
        current,
        upcoming,
    };
    mix(library, &context, seed, offered, Thin::Own)
}

/// The songs a Queue that is about to run out goes on with: as [`pick`] mixes
/// them, but empty unless an offered song is new, neither queued nor played
/// lately. The library alone is left to autoplay, which goes on meanwhile.
#[cfg(test)]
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
    let seed = Seed {
        track: current,
        ..Seed::default()
    };
    let radio = refill_with_tail(library, history, history, current, upcoming, &seed, offered)?;
    Ok(radio.songs)
}

/// Refills from offers while holding back recently played songs separately from
/// the full Queue tail used for artist spacing. No song is queued if no offer
/// is new, but what relates to them is told all the same.
pub fn refill_with_tail(
    library: &Library,
    recently_played: &[Uuid],
    tail: &[Uuid],
    current: Uuid,
    upcoming: &[Uuid],
    seed: &Seed,
    offered: &Offered,
) -> Result<Radio, LibraryError> {
    if offered.youtube.is_empty() && offered.soundcloud.is_empty() {
        return Ok(Radio {
            songs: Vec::new(),
            own: false,
            related: Vec::new(),
        });
    }
    let context = Context {
        recently_played,
        tail,
        current,
        upcoming,
    };
    mix(library, &context, seed, offered, Thin::Nothing)
}

/// What a mix holds when it has nothing offered to give.
#[derive(Clone, Copy, PartialEq)]
enum Thin {
    /// Picks from the library alone.
    Own,
    /// No song.
    Nothing,
}

/// Where in the Queue a mix goes.
struct Context<'a> {
    recently_played: &'a [Uuid],
    tail: &'a [Uuid],
    current: Uuid,
    upcoming: &'a [Uuid],
}

fn mix(
    library: &Library,
    context: &Context<'_>,
    seed: &Seed,
    offered: &Offered,
    thin: Thin,
) -> Result<Radio, LibraryError> {
    let &Context {
        recently_played,
        tail,
        current,
        upcoming,
    } = context;
    let mut listening = library.listening()?;
    let held = add_offers(&mut listening, offered);
    // Beside the current offers, so a copy of an earlier one is known as such.
    add_offers(&mut listening, &seed.earlier);
    let snapshot = Snapshot::new(&WEIGHTS, &listening);
    let now_ms = library.now_ms();
    let [youtube, soundcloud] = offered.ids();
    // Unrelated favourites would follow every song alike.
    let related: HashSet<usize> = offered
        .all()
        .chain(seed.earlier.all())
        .filter_map(|track| snapshot.song_of(track.id))
        .collect();
    let artists = snapshot.artists_of(&[seed.track]);
    // Every copy the library or an offer has of an offered song.
    let related_ids: HashSet<Uuid> = listening
        .songs
        .iter()
        .map(|song| song.track.id)
        .filter(|&id| {
            let song = snapshot.song_of(id);
            song.is_some_and(|song| related.contains(&song))
        })
        .collect();
    let favourites: Vec<Uuid> = snapshot
        .favourites(&WEIGHTS, now_ms, recently_played, usize::MAX)
        .into_iter()
        .filter(|&id| snapshot.relates(id, &related, &artists))
        .take(OWN_LENGTH)
        .collect();
    let mut songs = snapshot.radio_with_tail(
        &WEIGHTS,
        recently_played,
        tail,
        current,
        upcoming,
        &[
            (WEIGHTS.radio_youtube, &youtube),
            (WEIGHTS.radio_soundcloud, &soundcloud),
            (WEIGHTS.radio_history, &favourites),
        ],
    );
    let theirs: HashSet<usize> = offered
        .all()
        .filter_map(|track| snapshot.song_of(track.id))
        .collect();
    if thin == Thin::Nothing {
        // A song played lately comes back only when all are: autoplay says
        // which, with the whole library to choose from.
        let held = snapshot.held_back(&WEIGHTS, recently_played);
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
            let next = snapshot.pick_with_tail(
                &WEIGHTS,
                now_ms,
                PickContext {
                    recently_played,
                    tail,
                    current,
                    upcoming: &queued,
                    failed: &[],
                    // The library was just read.
                    heard: &[],
                    near: Near {
                        songs: &[seed.track],
                        offered: Some(&related_ids),
                    },
                },
            );
            let Some(next) = next else { break };
            queued.push(next);
        }
        songs = queued.split_off(upcoming.len());
    }
    let library_songs = &listening.songs[..held];
    // A favourite's pick may be a copy an earlier seed offered, which the
    // library does not have yet.
    let all = Offered {
        youtube: [&offered.youtube[..], &seed.earlier.youtube[..]].concat(),
        soundcloud: [&offered.soundcloud[..], &seed.earlier.soundcloud[..]].concat(),
    };
    keep_offered(library, &snapshot, library_songs, &all, &mut songs)?;
    Ok(Radio {
        songs,
        own,
        related: related_ids.into_iter().collect(),
    })
}

/// Adds the offered songs the library has not under their ids to `listening`,
/// so that the rules see them beside it and a copy of one it has counts as that
/// song. Gives how many songs the library holds: those come first.
pub(super) fn add_offers(listening: &mut Listening, offered: &Offered) -> usize {
    let held = listening.songs.len();
    let mut known: HashSet<Uuid> = listening.songs.iter().map(|s| s.track.id).collect();
    let barred_soundcloud: HashSet<String> = listening
        .songs
        .iter()
        .filter(|song| song.barred)
        .flat_map(|song| {
            song.track
                .sources
                .iter()
                .filter(|source| source.kind == SourceKind::SoundCloud)
                .map(|source| source.id.clone())
        })
        .collect();
    for track in offered.all() {
        if known.insert(track.id) {
            let barred = track.sources.iter().any(|source| {
                source.kind == SourceKind::SoundCloud && barred_soundcloud.contains(&source.id)
            });
            listening.songs.push(LibrarySong {
                track: track.clone(),
                liked: false,
                barred,
            });
        }
    }
    held
}

/// Keeps what was offered of the `songs` picked, and puts the id each is kept
/// under in its place: a queued song is one the library holds, under that id,
/// with the refs of every service that offered it. `snapshot` is of the library
/// with the offers beside it and `library_songs` the library's own.
pub(super) fn keep_offered(
    library: &Library,
    snapshot: &Snapshot,
    library_songs: &[LibrarySong],
    offered: &Offered,
    songs: &mut [Uuid],
) -> Result<(), LibraryError> {
    for id in songs {
        let song = snapshot.song_of(*id);
        let copies: Vec<&Track> = offered
            .all()
            .filter(|track| snapshot.song_of(track.id) == song)
            .collect();
        if !copies.is_empty() {
            *id = keep(library, snapshot, library_songs, *id, &copies)?;
        }
    }
    Ok(())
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
