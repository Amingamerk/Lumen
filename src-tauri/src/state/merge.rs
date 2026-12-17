//! One row per song in the Search. The hits of the services that are one song
//! become one row, and the row is the Track that is played and kept. Nothing is
//! asked of any service: only what the answers hold is compared.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::catalog::{Results, SourceKind, SourceRef, SourceTag, Track, TrackRow, Unplayable};
use crate::library::{Match, Owner};
use crate::matching::{WEIGHTS, close_in_length, compare, same_isrc, same_song};

/// Which Track of the library holds each ref found, for those it holds.
pub(super) type Owners = HashMap<SourceRef, Owner>;

/// One song of the Search.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row {
    /// What is played, liked, queued and added. Its id is the row's, and its
    /// refs are the ones to play it from, in the order they are tried.
    pub(super) track: Track,
    /// The services that have the song and will not stream it. A badge only:
    /// the row's Track holds no ref of theirs.
    barred: Vec<SourceKind>,
    /// No service streams it.
    unplayable: bool,
    /// The ids its hits came with. Each still names the row. An id the library
    /// gave it before is held by the Search, with one of these.
    hits: Vec<Uuid>,
    /// The Match keeping the row would make of its Spotify song and its stream,
    /// as measured between the two hits, and what the stream's hit said.
    found_match: Option<(Match, Track)>,
}

impl Row {
    pub(super) fn table_row(&self) -> TrackRow {
        let mut row = TrackRow {
            unplayable: self.unplayable.then_some(Unplayable::Refused),
            ..TrackRow::from(&self.track)
        };
        row.sources
            .extend(self.barred.iter().map(|&kind| SourceTag {
                source: kind,
                badge: kind.badge(),
                unplayable: true,
            }));
        row.sources.sort_by_key(|tag| match tag.source {
            SourceKind::YouTube => 0,
            SourceKind::SoundCloud => 1,
            SourceKind::Spotify => 2,
        });
        row
    }
}

/// The songs of a Search as rows.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Rows {
    rows: Vec<Row>,
    /// The rows of the Songs list, in its order. A song only the top card holds
    /// is not in it.
    listed: Vec<usize>,
}

impl Rows {
    /// The row with the id `id`.
    pub(super) fn shown(&self, id: Uuid) -> Option<&Row> {
        self.rows.iter().find(|row| row.track.id == id)
    }

    /// The row the hit `id` went into.
    pub(super) fn of_hit(&self, id: Uuid) -> Option<&Row> {
        self.rows.iter().find(|row| row.hits.contains(&id))
    }

    /// The Matches the rows would make.
    pub(super) fn matches(&self) -> impl Iterator<Item = (Match, Track)> {
        self.rows.iter().filter_map(|row| row.found_match.clone())
    }

    /// Each row's id with one of its hits'.
    pub(super) fn named(&self) -> impl Iterator<Item = (Uuid, Uuid)> {
        self.rows.iter().map(|row| (row.track.id, row.hits[0]))
    }

    pub(super) fn listed(&self) -> impl Iterator<Item = &Row> {
        self.listed.iter().map(|&at| &self.rows[at])
    }
}

/// A song as one service's answer holds it.
struct Hit {
    track: Track,
    /// Which of the answers it is of: the lower, the earlier it is tried.
    service: usize,
    unplayable: bool,
    /// Its place in that service's list, if it is in it.
    place: Option<usize>,
}

impl Hit {
    fn kind(&self) -> Option<SourceKind> {
        self.track.sources.first().map(|source| source.kind)
    }

    fn owner(&self, owners: &Owners) -> Option<Owner> {
        let source = self.track.sources.first()?;
        owners.get(source).copied()
    }
}

/// The hits that make one row.
struct Group<'a> {
    /// The hits to play it from, the lead one first.
    members: Vec<&'a Hit>,
    /// The hits of it that cannot be played.
    barred: Vec<&'a Hit>,
    unplayable: bool,
    /// The first length any member gave, which the later ones have to be near:
    /// two cuts of a song are never one row.
    length: u32,
}

impl<'a> Group<'a> {
    fn of(hit: &'a Hit) -> Self {
        Self {
            members: vec![hit],
            barred: Vec::new(),
            unplayable: hit.unplayable,
            length: hit.track.duration_ms,
        }
    }

    fn join(&mut self, hit: &'a Hit) {
        if self.length == 0 {
            self.length = hit.track.duration_ms;
        }
        self.members.push(hit);
    }

    /// Whether `hit` is this row's song by what it says itself. Only the lead
    /// hit is compared, so that likeness does not chain from song to song; an
    /// ISRC is no likeness, so any member's counts.
    fn is_song_of(&self, hit: &Track) -> bool {
        let coded = self.members.iter().any(|m| same_isrc(&m.track, hit));
        let near = self.length == 0
            || hit.duration_ms == 0
            || close_in_length(&WEIGHTS, self.length, hit.duration_ms);
        !self.unplayable && (coded || (near && alike(&self.members[0].track, hit)))
    }

    fn has(&self, kind: Option<SourceKind>) -> bool {
        self.members.iter().any(|member| member.kind() == kind)
    }
}

/// The rows of what the services answered, given in the order their sources are
/// tried. With `fold`, as under the `All` chip, the hits of one song are one
/// row and the songs nothing streams come last; without it every hit is a row
/// of its own, in the order it came.
pub(super) fn rows(answers: &[&Results], fold: bool, owners: &Owners) -> Rows {
    let hits = hits(answers, fold);
    let mut groups: Vec<Group> = Vec::new();
    let (barred, mut playable): (Vec<&Hit>, Vec<&Hit>) =
        hits.iter().partition(|hit| fold && hit.unplayable);
    // Spotify joins before SoundCloud, so that its length is the one a row
    // without any takes. All answers are looked at afresh each time, so the
    // order they came in changes nothing.
    playable.sort_by_key(|hit| match hit.kind() {
        Some(SourceKind::YouTube) => 0,
        Some(SourceKind::Spotify) => 1,
        _ => 2,
    });
    for hit in playable {
        // One ref of each service to a row.
        let free = |group: &Group| fold && !group.has(hit.kind());
        match group_of(&groups, hit, owners, free) {
            Some(at) => groups[at].join(hit),
            None => groups.push(Group::of(hit)),
        }
    }
    // After the playable ones, so that every song they could join is there.
    let playable_groups = groups.len();
    for hit in barred {
        match group_of(&groups[..playable_groups], hit, owners, |_| true) {
            Some(at) => groups[at].barred.push(hit),
            None => groups.push(Group::of(hit)),
        }
    }

    // Their refs, id and words are those of the sources' own order.
    for group in &mut groups {
        group.members.sort_by_key(|hit| hit.service);
    }

    // The services take turns, as their own lists do.
    let turn = |group: &Group| {
        let places = group.members.iter();
        places
            .filter_map(|hit| Some((hit.place?, hit.service)))
            .min()
    };
    let mut listed: Vec<usize> = (0..groups.len())
        .filter(|&at| turn(&groups[at]).is_some())
        .collect();
    listed.sort_by_key(|&at| (fold && groups[at].unplayable, turn(&groups[at])));

    let ids = ids(&groups, owners);
    let rows = groups
        .iter()
        .zip(ids)
        .map(|(group, id)| row(group, id, owners))
        .collect();
    Rows { rows, listed }
}

/// Every song of the answers, each once: a service's top card first, as those
/// are its best matches.
fn hits(answers: &[&Results], fold: bool) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    for (service, found) in answers.iter().enumerate() {
        let from = hits.len();
        let hit = |track: &Track, place| Hit {
            track: track.clone(),
            service,
            unplayable: found.unplayable.contains(&track.id),
            place,
        };
        let card = found.top.iter().flat_map(|top| &top.songs);
        hits.extend(card.map(|track| hit(track, None)));
        let mut playable = 0..;
        for (at, track) in found.songs.iter().enumerate() {
            // A song moved to the end leaves no gap in its service's turns.
            let place = if fold && !found.unplayable.contains(&track.id) {
                playable.next()
            } else {
                Some(at)
            };
            match hits[from..].iter_mut().find(|h| h.track.id == track.id) {
                Some(known) => {
                    known.place = known.place.or(place);
                    // The unfiltered reply gives a song's length on its card
                    // or in its list, not always both.
                    if known.track.duration_ms == 0 {
                        known.track.duration_ms = track.duration_ms;
                    }
                }
                None => hits.push(hit(track, place)),
            }
        }
    }
    hits
}

/// The group `hit` belongs in, of those `open` to it: one the library holds as
/// the same Track, else one that is the same song.
fn group_of(
    groups: &[Group],
    hit: &Hit,
    owners: &Owners,
    open: impl Fn(&Group) -> bool,
) -> Option<usize> {
    let known = hit.owner(owners).map(|owner| owner.track);
    let held = known.and_then(|known| {
        let holds = |member: &&Hit| {
            let owner = member.owner(owners);
            owner.is_some_and(|owner| owner.track == known)
        };
        groups
            .iter()
            .position(|group| open(group) && group.members.iter().any(holds))
    });
    held.or_else(|| {
        groups
            .iter()
            .position(|group| open(group) && group.is_song_of(&hit.track))
    })
}

/// [`same_song`], in matching's roles: a Spotify song is the one wanted.
fn alike(lead: &Track, hit: &Track) -> bool {
    let spotify = hit.sources.iter().any(|s| s.kind == SourceKind::Spotify);
    let (wanted, found) = if spotify { (hit, lead) } else { (lead, hit) };
    same_song(&WEIGHTS, wanted, found)
}

/// Each group's id: the one the library would keep it under, so that its heart
/// shows and a like lands on the row, else the lead hit's own. No two are the
/// same.
fn ids(groups: &[Group], owners: &Owners) -> Vec<Uuid> {
    let mut taken = HashSet::new();
    // The library's first, so that no hit's own id takes one of them.
    let known: Vec<Option<Uuid>> = groups
        .iter()
        .map(|group| {
            if group.unplayable {
                return None;
            }
            // A barred ref says where the song is kept only if no other does,
            // and only if that Track would then play something ahead of it.
            let held = group.members.iter().any(|m| m.owner(owners).is_some());
            let of: &[&Hit] = if held {
                &group.members
            } else if group.has(Some(SourceKind::YouTube)) {
                &group.barred
            } else {
                &[]
            };
            let mut free = of
                .iter()
                .filter_map(|hit| hit.owner(owners))
                .filter(|owner| !taken.contains(&owner.track))
                .collect::<Vec<_>>();
            // A liked one first; the sort keeps the order of the rest.
            free.sort_by_key(|owner| !owner.liked);
            let id = free.first()?.track;
            taken.insert(id);
            Some(id)
        })
        .collect();
    groups
        .iter()
        .zip(known)
        .map(|(group, known)| {
            known.unwrap_or_else(|| {
                let hits = group.members.iter().chain(&group.barred);
                let own = hits.map(|hit| hit.track.id).find(|id| !taken.contains(id));
                let id = own.unwrap_or_else(|| {
                    let name = format!("search:{}", group.members[0].track.id);
                    Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes())
                });
                taken.insert(id);
                id
            })
        })
        .collect()
}

/// The row of a group. It reads as the hit the library knows it by, so keeping
/// it renames nothing, else as the lead one. Its title and artists are
/// Spotify's if it has a Spotify hit: the web player plays a song only once its
/// page shows that title.
fn row(group: &Group, id: Uuid, owners: &Owners) -> Row {
    let members = &group.members;
    let by_library = members.iter().find(|member| {
        let owner = member.owner(owners);
        owner.is_some_and(|owner| owner.track == id)
    });
    let spotify = |hit: &Hit| hit.kind() == Some(SourceKind::Spotify);
    let song = members.iter().find(|hit| spotify(hit));
    let mut track = by_library.unwrap_or(&members[0]).track.clone();
    if let Some(song) = song {
        track.title = song.track.title.clone();
        track.artists = song.track.artists.clone();
    }
    track.id = id;
    track.sources = members
        .iter()
        .flat_map(|member| member.track.sources.clone())
        .collect();
    for member in members {
        let other = &member.track;
        track.album = track.album.or_else(|| other.album.clone());
        track.isrc = track.isrc.or_else(|| other.isrc.clone());
        track.artwork_url = track.artwork_url.or_else(|| other.artwork_url.clone());
    }
    if track.duration_ms == 0 {
        track.duration_ms = group.length;
    }
    let mut barred: Vec<SourceKind> = Vec::new();
    for kind in group.barred.iter().filter_map(|hit| hit.kind()) {
        if !group.has(Some(kind)) && !barred.contains(&kind) {
            barred.push(kind);
        }
    }
    // The members are in the sources' order: the first stream is the one tried.
    let stream = members.iter().find(|hit| !spotify(hit));
    // A Match from a length never checked would not reach the review list.
    let measured = |(song, stream): &(&&Hit, &&Hit)| {
        song.track.duration_ms != 0 && stream.track.duration_ms != 0
    };
    let pair = song.zip(stream).filter(measured);
    let found_match = pair.and_then(|(song, stream)| {
        let found = Match {
            from: song.track.sources.first()?.clone(),
            to: stream.track.sources.first()?.clone(),
            scores: compare(&WEIGHTS, &song.track, &stream.track),
        };
        Some((found, stream.track.clone()))
    });
    Row {
        found_match,
        track,
        barred,
        unplayable: group.unplayable,
        hits: members
            .iter()
            .chain(&group.barred)
            .map(|hit| hit.track.id)
            .collect(),
    }
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
