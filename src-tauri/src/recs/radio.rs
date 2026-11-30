//! The songs of a radio: those a service offers, or the library's own picks,
//! under the rules of a pick. It sends nothing and reads the whole library, so
//! it is not for the player.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::taste::{Snapshot, WEIGHTS};
use crate::catalog::Track;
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

/// The songs to queue behind `current`: those `offered`, which are then kept in
/// the library, or else picks from the library. `history` is what the Queue
/// holds before `current` and `upcoming` what stays behind it.
pub fn pick(
    library: &Library,
    history: &[Uuid],
    current: Uuid,
    upcoming: &[Uuid],
    offered: &[Track],
) -> Result<Radio, LibraryError> {
    let mut listening = library.listening()?;
    let known: HashSet<Uuid> = listening.songs.iter().map(|s| s.track.id).collect();
    // The offered songs the library has not under their ids: the rules see them
    // beside it, so that a copy of one it has counts as that song.
    let mut new: HashMap<Uuid, &Track> = HashMap::new();
    for track in offered {
        if !known.contains(&track.id) && new.insert(track.id, track).is_none() {
            listening.songs.push(LibrarySong {
                track: track.clone(),
                liked: false,
                barred: false,
            });
        }
    }
    let snapshot = Snapshot::new(&WEIGHTS, &listening);
    let ids: Vec<Uuid> = offered.iter().map(|track| track.id).collect();
    let mut songs = snapshot.radio(&WEIGHTS, history, current, upcoming, &ids);
    let own = songs.is_empty();
    if own {
        let now_ms = library.now_ms();
        let mut queued = upcoming.to_vec();
        while queued.len() - upcoming.len() < OWN_LENGTH {
            let next = snapshot.pick(&WEIGHTS, now_ms, history, current, &queued);
            let Some(next) = next else { break };
            queued.push(next);
        }
        songs = queued.split_off(upcoming.len());
    }
    // A queued song is one the library holds, under the id it is kept by.
    for id in &mut songs {
        if let Some(track) = new.get(id) {
            *id = library.keep(track)?;
        }
    }
    Ok(Radio { songs, own })
}

#[cfg(test)]
mod tests;
