//! The Discover page's sections: from the library and the radio answers it
//! keeps, under the rules of a pick. It sends nothing and reads the whole
//! library, so it is not for the player.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::Logins;
use super::copy::LibraryCopy;
use super::home::Because;
use super::radio::{Offered, add_offers, keep_offered};
use super::taste::{Snapshot, WEIGHTS};
use crate::catalog::{SourceKind, Track};
use crate::library::{HOME_CARDS, Library, LibraryError, LibrarySong, Listening, PlaylistSummary};

/// The most rows of "Because you played X".
const BECAUSE_ROWS: usize = 2;
/// The most picks from what the user likes.
const PICKS: usize = 12;
const DAY_MS: f64 = 86_400_000.0;

/// What Discover shows, as library ids. A section with nothing is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoverRecs {
    /// Songs played lately, the latest first: each can seed a mix.
    pub recent_seeds: Vec<Uuid>,
    /// "Because you played X".
    pub because: Vec<Because>,
    /// Picks from what the user likes.
    pub for_you: Vec<Uuid>,
    /// The best fit first.
    pub playlists: Vec<PlaylistSummary>,
    pub rediscover: Vec<Uuid>,
}

/// The radios kept for those signed in, by the id of their seed.
struct Radios {
    youtube: HashMap<String, Vec<Track>>,
    soundcloud: HashMap<String, Vec<Track>>,
}

impl Radios {
    fn read(library: &Library, logins: &Logins) -> Result<Self, LibraryError> {
        let of = |kind, login: Option<&str>| match login {
            Some(login) => library.radios(kind, login),
            None => Ok(HashMap::new()),
        };
        Ok(Self {
            youtube: of(SourceKind::YouTube, logins.youtube)?,
            soundcloud: of(SourceKind::SoundCloud, logins.soundcloud)?,
        })
    }

    /// The radio of each service that is kept under a ref of one of `tracks`,
    /// added to `offered`.
    fn gather<'a>(&self, tracks: impl Iterator<Item = &'a Track> + Clone, offered: &mut Offered) {
        let kept = |kind: SourceKind, radios: &HashMap<String, Vec<Track>>| {
            tracks
                .clone()
                .flat_map(|track| &track.sources)
                .filter(|source| source.kind == kind && !source.is_sample())
                .find_map(|source| radios.get(&source.id).filter(|songs| !songs.is_empty()))
                .cloned()
                .unwrap_or_default()
        };
        offered
            .youtube
            .extend(kept(SourceKind::YouTube, &self.youtube));
        offered
            .soundcloud
            .extend(kept(SourceKind::SoundCloud, &self.soundcloud));
    }
}

/// Which Track of a song is shown: one that can be played and, with a source
/// chosen, is on that source.
struct Shown<'a> {
    snapshot: &'a Snapshot,
    tracks: HashMap<Uuid, &'a LibrarySong>,
    /// The first such Track of each song.
    copies: HashMap<usize, Uuid>,
    source: Option<SourceKind>,
}

impl<'a> Shown<'a> {
    fn new(snapshot: &'a Snapshot, songs: &'a [LibrarySong], source: Option<SourceKind>) -> Self {
        let mut shown = Self {
            snapshot,
            tracks: songs.iter().map(|song| (song.track.id, song)).collect(),
            copies: HashMap::new(),
            source,
        };
        for song in songs {
            let id = song.track.id;
            if let Some(place) = snapshot.song_of(id).filter(|_| shown.fits(id)) {
                shown.copies.entry(place).or_insert(id);
            }
        }
        shown
    }

    fn fits(&self, id: Uuid) -> bool {
        self.tracks.get(&id).is_some_and(|song| {
            let playable = song.track.playable_source();
            let on_source = |kind| song.track.sources.iter().any(|has| has.kind == kind);
            !song.barred
                && playable.is_some_and(|source| !source.is_sample())
                && self.source.is_none_or(on_source)
        })
    }

    /// `id` if it fits, else a copy of its song that does.
    fn of(&self, id: Uuid) -> Option<Uuid> {
        if self.fits(id) {
            return Some(id);
        }
        self.copies.get(&self.snapshot.song_of(id)?).copied()
    }

    /// The Tracks to show for `ids`, without those of a song in `taken`.
    fn row(&self, ids: Vec<Uuid>, taken: &HashSet<usize>) -> Vec<Uuid> {
        ids.into_iter()
            .filter(|&id| {
                !self
                    .snapshot
                    .song_of(id)
                    .is_some_and(|song| taken.contains(&song))
            })
            .filter_map(|id| self.of(id))
            .collect()
    }
}

/// The sections over `copy`, narrowed to `source` when given, with the
/// radio answers kept for `logins`. No song is in two of "Because you played
/// X", the picks and "Rediscover". The radio songs shown are kept in the
/// library, so that they can be played.
pub fn rows(
    library: &Library,
    copy: &LibraryCopy,
    logins: &Logins,
    source: Option<SourceKind>,
) -> Result<DiscoverRecs, LibraryError> {
    let LibraryCopy {
        listening,
        snapshot: own,
        ..
    } = copy;
    let radios = Radios::read(library, logins)?;
    let heard = own.heard_lately(&WEIGHTS, &listening.plays);
    let (seeds, picks) = offers(listening, own, &radios, &heard);

    let mut all = picks.clone();
    for (_, offered) in &seeds {
        all.youtube.extend_from_slice(&offered.youtube);
        all.soundcloud.extend_from_slice(&offered.soundcloud);
    }
    // With nothing offered, the copy's own Snapshot serves.
    let with_offers = (!all.youtube.is_empty() || !all.soundcloud.is_empty()).then(|| {
        let mut beside = listening.clone();
        let held = add_offers(&mut beside, &all);
        let snapshot = Snapshot::new(&WEIGHTS, &beside);
        (beside, held, snapshot)
    });
    let (beside, held, snapshot) = match &with_offers {
        Some((beside, held, snapshot)) => (beside, *held, snapshot),
        None => (listening, listening.songs.len(), own),
    };
    let shown = Shown::new(snapshot, &beside.songs, source);
    let now_ms = library.now_ms();
    let keep =
        |songs: &mut Vec<Uuid>| keep_offered(library, snapshot, &beside.songs[..held], &all, songs);
    // The songs a section has taken, and their Tracks.
    let mut taken = HashSet::new();
    let mut taken_ids = HashSet::new();
    let take = |songs: &[Uuid], taken: &mut HashSet<usize>, taken_ids: &mut HashSet<Uuid>| {
        taken.extend(snapshot.songs_of(songs));
        taken_ids.extend(songs);
    };

    let mut seen = HashSet::new();
    let recent_seeds = heard
        .iter()
        .filter_map(|&id| shown.of(id))
        .filter(|&id| seen.insert(id))
        .take(HOME_CARDS)
        .collect();

    let mut because = Vec::new();
    for (seed, offered) in &seeds {
        if because.len() == BECAUSE_ROWS {
            break;
        }
        let [youtube, soundcloud] = offered.ids();
        let lists = [
            (WEIGHTS.radio_youtube, youtube.as_slice()),
            (WEIGHTS.radio_soundcloud, soundcloud.as_slice()),
        ];
        let mixed = snapshot.radio_row(&WEIGHTS, *seed, &lists, usize::MAX);
        let mut songs = snapshot.spaced_row(&WEIGHTS, shown.row(mixed, &taken), HOME_CARDS);
        let Some(title) = beside.songs[..held]
            .iter()
            .find(|song| song.track.id == *seed)
            .map(|song| song.track.title.clone())
            .filter(|_| !songs.is_empty())
        else {
            continue;
        };
        take(&songs, &mut taken, &mut taken_ids);
        keep(&mut songs)?;
        taken_ids.extend(&songs);
        because.push(Because { seed: title, songs });
    }

    let [youtube, soundcloud] = picks.ids();
    let lists = [
        (WEIGHTS.radio_youtube, youtube.as_slice()),
        (WEIGHTS.radio_soundcloud, soundcloud.as_slice()),
    ];
    let liked = snapshot.liked_artists(&WEIGHTS);
    let mut candidates = snapshot.radio_row(&WEIGHTS, Uuid::nil(), &lists, usize::MAX);
    candidates.extend(snapshot.more_ranked(&WEIGHTS, now_ms, &taken_ids));
    let mut seen = HashSet::new();
    let mut scored: Vec<(f64, Uuid)> = shown
        .row(candidates, &taken)
        .into_iter()
        .filter(|&id| seen.insert(snapshot.song_of(id)))
        .map(|id| (snapshot.taste_of(&WEIGHTS, now_ms, &liked, id), id))
        .collect();
    // Stable: of equals, a radio's song comes first.
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let ranked = scored.into_iter().map(|(_, id)| id).collect();
    let mut for_you = snapshot.spaced_row(&WEIGHTS, ranked, PICKS);
    take(&for_you, &mut taken, &mut taken_ids);
    keep(&mut for_you)?;
    taken_ids.extend(&for_you);

    let rested = snapshot.rediscover_ranked(&WEIGHTS, now_ms, &taken_ids);
    let rediscover = snapshot.spaced_row(&WEIGHTS, shown.row(rested, &taken), HOME_CARDS);

    Ok(DiscoverRecs {
        recent_seeds,
        because,
        for_you,
        playlists: playlists(library, snapshot, &liked, source, now_ms)?,
        rediscover,
    })
}

/// What the kept radios offer: for each song heard lately that has one, in
/// that order, and for the liked songs together.
fn offers(
    listening: &Listening,
    own: &Snapshot,
    radios: &Radios,
    heard: &[Uuid],
) -> (Vec<(Uuid, Offered)>, Offered) {
    // The Tracks of each song, so a seed is found under any copy's ref.
    let mut copies: HashMap<usize, Vec<&Track>> = HashMap::new();
    for song in &listening.songs {
        if let Some(place) = own.song_of(song.track.id) {
            copies.entry(place).or_default().push(&song.track);
        }
    }
    let seeds = heard
        .iter()
        .filter_map(|&seed| {
            let mut tracks = copies.get(&own.song_of(seed)?)?.clone();
            // The played Track's own refs first.
            tracks.sort_by_key(|track| track.id != seed);
            let mut offered = Offered::default();
            radios.gather(tracks.iter().copied(), &mut offered);
            let any = !offered.youtube.is_empty() || !offered.soundcloud.is_empty();
            any.then_some((seed, offered))
        })
        .collect();
    let mut picks = Offered::default();
    for song in listening.songs.iter().filter(|song| song.liked) {
        radios.gather(std::iter::once(&song.track), &mut picks);
    }
    (seeds, picks)
}

/// The playlists that fit the user best: those with more songs by liked
/// artists, and those that have rested.
fn playlists(
    library: &Library,
    snapshot: &Snapshot,
    liked: &[u32],
    source: Option<SourceKind>,
    now_ms: u64,
) -> Result<Vec<PlaylistSummary>, LibraryError> {
    let played = library.playlists_played_at()?;
    let mut scored = Vec::new();
    for list in library.playlists_for(source, usize::MAX)? {
        if list.track_count == 0 {
            continue;
        }
        let songs = library.playlist_track_ids(&list.id)?;
        let rest = played.get(&list.id).map_or(1.0, |&at| {
            let days = now_ms.saturating_sub(at) as f64 / DAY_MS;
            (days / WEIGHTS.rest_days).min(1.0)
        });
        let score =
            WEIGHTS.playlist_artists * snapshot.liked_share(liked, &songs) + WEIGHTS.rested * rest;
        scored.push((score, list));
    }
    // Stable: of equals, the playlists' own order.
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(scored
        .into_iter()
        .take(HOME_CARDS)
        .map(|(_, list)| list)
        .collect())
}

#[cfg(test)]
mod tests;
