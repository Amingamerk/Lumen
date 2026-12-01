//! Home's recommendation rows: from the library and the radio answers it keeps,
//! under the rules of a pick. It sends nothing and reads the whole library, so
//! it is not for the player.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::radio::{Offered, add_offers, keep_offered};
use super::taste::{Snapshot, WEIGHTS};
use crate::catalog::{SourceKind, SourceRef, Track};
use crate::library::{HOME_CARDS, Library, LibraryError, Listening};

/// The three rows, as library ids. A row with nothing to show is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HomeRecs {
    pub because: Option<Because>,
    /// More from artists the user likes.
    pub more: Vec<Uuid>,
    pub rediscover: Vec<Uuid>,
}

/// "Because you played X".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Because {
    /// The title of X.
    pub seed: String,
    pub songs: Vec<Uuid>,
}

/// The logins whose kept radio answers may be shown: those signed in now.
#[derive(Debug, Clone, Copy, Default)]
pub struct Logins<'a> {
    pub youtube: Option<&'a str>,
    pub soundcloud: Option<&'a str>,
}

/// The rows as they stand now, with the radio answers kept for `logins`. No
/// song is in two of them: "Because you played X" is filled first, then
/// "Rediscover", then the artists' songs. The radio songs shown are kept in the
/// library, so that they can be played.
pub fn rows(library: &Library, logins: &Logins) -> Result<HomeRecs, LibraryError> {
    let listening = library.listening()?;
    let own = Snapshot::new(&WEIGHTS, &listening);
    let mut taken = HashSet::new();
    let because = because(library, logins, &listening, &own, &mut taken)?;
    let now_ms = library.now_ms();
    let rediscover = own.rediscover_row(&WEIGHTS, now_ms, &taken, HOME_CARDS);
    taken.extend(&rediscover);
    let more = own.more_row(&WEIGHTS, now_ms, &taken, HOME_CARDS);
    Ok(HomeRecs {
        because,
        more,
        rediscover,
    })
}

/// The row of the song heard latest whose kept radios have a song to show. The
/// Tracks of what it shows go into `taken`.
fn because(
    library: &Library,
    logins: &Logins,
    listening: &Listening,
    own: &Snapshot,
    taken: &mut HashSet<Uuid>,
) -> Result<Option<Because>, LibraryError> {
    let known: HashMap<Uuid, &Track> = listening
        .songs
        .iter()
        .map(|song| (song.track.id, &song.track))
        .collect();
    for seed in own.heard_lately(&WEIGHTS, &listening.plays) {
        // The played Track's own refs first, then those of its copies.
        let mut copies: Vec<Uuid> = own.copies_of(seed).collect();
        copies.sort_unstable_by_key(|&id| (id != seed, id));
        let refs: Vec<&SourceRef> = copies
            .iter()
            .filter_map(|id| known.get(id))
            .flat_map(|track| &track.sources)
            .filter(|source| !source.is_sample())
            .collect();
        let offered = Offered {
            youtube: kept(library, SourceKind::YouTube, logins.youtube, &refs)?,
            soundcloud: kept(library, SourceKind::SoundCloud, logins.soundcloud, &refs)?,
        };
        let Some(title) = known.get(&seed).map(|track| track.title.clone()) else {
            continue;
        };
        if let Some(songs) = show(library, listening, seed, &offered, taken)? {
            return Ok(Some(Because { seed: title, songs }));
        }
    }
    Ok(None)
}

/// The first radio with songs that is kept for the `login` of `kind` under one
/// of `refs`. Empty if there is none.
fn kept(
    library: &Library,
    kind: SourceKind,
    login: Option<&str>,
    refs: &[&SourceRef],
) -> Result<Vec<Track>, LibraryError> {
    let Some(login) = login else {
        return Ok(Vec::new());
    };
    for seed in refs.iter().filter(|source| source.kind == kind) {
        let songs = library.radio(kind, login, &seed.id)?;
        if let Some(songs) = songs.filter(|songs| !songs.is_empty()) {
            return Ok(songs);
        }
    }
    Ok(Vec::new())
}

/// The songs of `offered` to show for `seed`, mixed as a radio mixes them and
/// kept in the library. `None` when the rules leave none.
fn show(
    library: &Library,
    listening: &Listening,
    seed: Uuid,
    offered: &Offered,
    taken: &mut HashSet<Uuid>,
) -> Result<Option<Vec<Uuid>>, LibraryError> {
    if offered.youtube.is_empty() && offered.soundcloud.is_empty() {
        return Ok(None);
    }
    let mut beside = listening.clone();
    let held = add_offers(&mut beside, offered);
    let snapshot = Snapshot::new(&WEIGHTS, &beside);
    let [youtube, soundcloud] = offered.ids();
    let lists = [
        (WEIGHTS.radio_youtube, youtube.as_slice()),
        (WEIGHTS.radio_soundcloud, soundcloud.as_slice()),
    ];
    let mut songs = snapshot.radio_row(&WEIGHTS, seed, &lists, HOME_CARDS);
    if songs.is_empty() {
        return Ok(None);
    }
    for &id in &songs {
        taken.extend(snapshot.copies_of(id));
    }
    keep_offered(
        library,
        &snapshot,
        &beside.songs[..held],
        offered,
        &mut songs,
    )?;
    taken.extend(&songs);
    Ok(Some(songs))
}

#[cfg(test)]
mod tests;
