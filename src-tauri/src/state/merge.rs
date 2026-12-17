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
mod tests {
    use std::collections::HashMap;

    use uuid::Uuid;

    use crate::catalog::{
        Hit, HitKind, Results, SearchView, SourceFilter, SourceKind, SourceRef, Top, Track,
        TrackRow, Unplayable,
    };
    use crate::library::Owner;
    use crate::sources::youtube::{Parsed, ServiceError};
    use crate::state::test_support::with_spotify;
    use crate::state::{AppState, StateError, Ticket};

    const YT: SourceKind = SourceKind::YouTube;
    const SC: SourceKind = SourceKind::SoundCloud;
    const SP: SourceKind = SourceKind::Spotify;

    fn reference(kind: SourceKind, n: u128) -> SourceRef {
        SourceRef {
            kind,
            id: format!("ref{n}"),
        }
    }

    fn hit(kind: SourceKind, n: u128, title: &str, seconds: u32) -> Track {
        Track {
            id: Uuid::from_u128(n),
            title: title.to_owned(),
            artists: vec!["Brainkick".to_owned()],
            album: None,
            duration_ms: seconds * 1_000,
            artwork_url: Some(format!("https://art.invalid/{n}.jpg")),
            isrc: None,
            sources: vec![reference(kind, n)],
        }
    }

    fn found(results: Results) -> Result<Parsed, ServiceError> {
        Ok(Parsed::Found(Box::new(results)))
    }

    fn listing(songs: Vec<Track>) -> Result<Parsed, ServiceError> {
        found(Results::of_songs(songs))
    }

    /// `songs`, of which those with the ids `barred` cannot be played.
    fn barring(songs: Vec<Track>, barred: &[u128]) -> Result<Parsed, ServiceError> {
        found(Results {
            unplayable: barred.iter().map(|&n| Uuid::from_u128(n)).collect(),
            ..Results::of_songs(songs)
        })
    }

    /// A search of all three services that waits for their answers.
    fn searching() -> (AppState, [Ticket; 3]) {
        let mut state = with_spotify();
        let tickets = state.submit_search("code", SourceFilter::All).tickets;
        (state, tickets.try_into().expect("three tickets"))
    }

    fn answered(
        youtube: Vec<Track>,
        soundcloud: Result<Parsed, ServiceError>,
        spotify: Vec<Track>,
    ) -> AppState {
        let (mut state, [first, second, third]) = searching();
        state.finish_search(&first, listing(youtube)).unwrap();
        state.finish_search(&second, soundcloud).unwrap();
        state.finish_search(&third, listing(spotify)).unwrap();
        state
    }

    fn ids(rows: &[TrackRow]) -> Vec<u128> {
        rows.iter().map(|row| row.id.as_u128()).collect()
    }

    /// Each badge of a row, with whether it is of a service that will not play.
    fn badges(row: &TrackRow) -> Vec<(&'static str, bool)> {
        row.sources
            .iter()
            .map(|tag| (tag.badge, tag.unplayable))
            .collect()
    }

    fn refs(state: &AppState, n: u128) -> Vec<SourceRef> {
        let track = state
            .result_track(Uuid::from_u128(n))
            .expect("a known song");
        track.sources
    }

    fn tracks(state: &AppState) -> Vec<TrackRow> {
        state.search_view().tracks
    }

    #[test]
    fn one_song_of_three_services_is_one_row_with_every_badge() {
        let state = answered(
            vec![hit(YT, 1, "Code Zwart", 200)],
            listing(vec![hit(SC, 101, "Brainkick - Code Zwart", 201)]),
            vec![hit(SP, 201, "Code Zwart", 199)],
        );

        let rows = tracks(&state);

        assert_eq!(ids(&rows), [1]);
        assert_eq!(rows[0].title, "Code Zwart");
        assert_eq!(
            badges(&rows[0]),
            [("YT", false), ("SC", false), ("SP", false)]
        );
        let every = [reference(YT, 1), reference(SC, 101), reference(SP, 201)];
        assert_eq!(refs(&state, 1), every);
        let id = Uuid::from_u128(1);
        let picked = |source| state.search_pick(id, source).map(|(from, _)| from);
        assert_eq!(picked(None), Ok(reference(YT, 1)));
        assert_eq!(picked(Some(SC)), Ok(reference(SC, 101)));
        // Spotify's song is never streamed: the web player plays it.
        assert_eq!(picked(Some(SP)), Err(StateError::NothingToPlay));
        assert_eq!(
            state.spotify_pick(id).map(|t| t.sources),
            Some(every.into())
        );
        assert_eq!(state.web_pick(id), None);
    }

    #[test]
    fn every_id_a_row_has_shown_still_names_it() {
        let (mut state, [youtube, soundcloud, _]) = searching();
        let first = listing(vec![hit(SC, 101, "Code Zwart", 200)]);
        let early = state.finish_search(&soundcloud, first).unwrap();
        assert_eq!(ids(&early.tracks), [101]);

        let later = listing(vec![hit(YT, 1, "Code Zwart", 200)]);
        let view = state.finish_search(&youtube, later).unwrap();

        assert_eq!(ids(&view.tracks), [1]);
        let old = Uuid::from_u128(101);
        let track = state.result_track(old).unwrap();
        assert_eq!((track.id, track.sources.len()), (Uuid::from_u128(1), 2));
        let (source, row) = state.search_pick(old, None).unwrap();
        assert_eq!((source, row.id), (reference(YT, 1), Uuid::from_u128(1)));
        assert!(state.result_artwork(old).is_some());
    }

    #[test]
    fn rows_keep_their_places_as_the_services_answer() {
        let (mut state, [youtube, soundcloud, spotify]) = searching();
        let cloud = listing(vec![hit(SC, 101, "Alpha", 200), hit(SC, 102, "Beta", 200)]);
        let first = state.finish_search(&soundcloud, cloud).unwrap();
        let tube = listing(vec![hit(YT, 1, "Gamma", 200), hit(YT, 2, "Beta", 200)]);
        let second = state.finish_search(&youtube, tube).unwrap();
        let spot = listing(vec![hit(SP, 201, "Alpha", 200)]);
        let third = state.finish_search(&spotify, spot).unwrap();

        assert_eq!(ids(&first.tracks), [101, 102]);
        assert_eq!(ids(&second.tracks), [1, 101, 2]);
        assert_eq!(ids(&third.tracks), [1, 101, 2]);
    }

    #[test]
    fn hits_that_only_look_alike_stay_rows_of_their_own() {
        let mut covered = hit(SC, 103, "Code Zwart", 200);
        covered.artists = vec!["Nils Harbor".to_owned()];
        let state = answered(
            vec![hit(YT, 1, "Code Zwart", 200)],
            listing(vec![
                hit(SC, 101, "Code Zwart (Remix)", 200),
                hit(SC, 102, "Code Zwart", 204),
                covered,
            ]),
            vec![hit(SP, 201, "Code Zwart", 0)],
        );

        assert_eq!(ids(&tracks(&state)), [1, 101, 201, 102, 103]);
    }

    /// A song as the unfiltered reply of YouTube Music lists it: no length.
    fn unmeasured(n: u128, title: &str) -> Track {
        hit(YT, n, title, 0)
    }

    #[test]
    fn the_default_view_joins_a_song_youtube_music_gives_no_length_for() {
        let state = answered(
            vec![unmeasured(1, "Code Zwart")],
            listing(vec![hit(SC, 101, "Brainkick - Code Zwart", 201)]),
            vec![hit(SP, 201, "Code Zwart", 200)],
        );

        let rows = tracks(&state);

        assert_eq!(ids(&rows), [1]);
        assert_eq!(
            badges(&rows[0]),
            [("YT", false), ("SC", false), ("SP", false)]
        );
        // Spotify's length is the row's.
        assert_eq!(rows[0].duration_ms, 200_000);
    }

    #[test]
    fn a_row_offers_a_match_only_between_two_hits_with_a_length() {
        let offered = |youtube: Track| {
            let state = answered(
                vec![youtube],
                listing(vec![hit(SC, 101, "Code Zwart", 201)]),
                vec![hit(SP, 201, "Code Zwart", 200)],
            );
            state.row_matches().1
        };
        // The stream the row plays was never measured against the song.
        assert_eq!(offered(unmeasured(1, "Code Zwart")), []);

        let offers = offered(hit(YT, 1, "Code Zwart", 202));

        let [(found, item)] = offers.as_slice() else {
            panic!("expected one offer, got {offers:?}");
        };
        assert_eq!(found.from, reference(SP, 201));
        assert_eq!(found.to, reference(YT, 1));
        let scores = found.scores;
        assert_eq!((scores.artist, scores.title), (100.0, 100.0));
        assert!(scores.duration > 80.0 && scores.duration < 100.0);
        assert_eq!(item, &hit(YT, 1, "Code Zwart", 202));
    }

    #[test]
    fn a_row_with_a_spotify_hit_reads_as_spotify_names_it() {
        // The web player has to be shown the title Spotify's own page shows.
        let mut spotify = hit(SP, 201, "Code Zwart", 200);
        spotify.artists = vec!["Brainkick".to_owned(), "Nils Harbor".to_owned()];
        let state = answered(
            vec![hit(YT, 1, "Code Zwart (feat. Nils Harbor)", 200)],
            listing(vec![hit(SC, 101, "Brainkick - Code Zwart [HD]", 200)]),
            vec![spotify.clone()],
        );

        let rows = tracks(&state);

        assert_eq!(ids(&rows), [1]);
        assert_eq!(rows[0].title, "Code Zwart");
        assert_eq!(rows[0].artists, spotify.artists);
        let picked = state.spotify_pick(Uuid::from_u128(1)).unwrap();
        assert_eq!(picked.title, "Code Zwart");
    }

    #[test]
    fn two_edits_never_share_a_row_that_started_without_a_length() {
        // SoundCloud's is the longer cut: Spotify's length is the row's.
        let state = answered(
            vec![unmeasured(1, "Code Zwart")],
            listing(vec![hit(SC, 101, "Code Zwart", 260)]),
            vec![hit(SP, 201, "Code Zwart", 200)],
        );
        let rows = tracks(&state);
        assert_eq!(ids(&rows), [1, 101]);
        assert_eq!(badges(&rows[0]), [("YT", false), ("SP", false)]);

        // With no Spotify hit, SoundCloud's sets it.
        let state = answered(
            vec![unmeasured(1, "Code Zwart")],
            listing(vec![hit(SC, 101, "Code Zwart", 260)]),
            Vec::new(),
        );
        assert_eq!(ids(&tracks(&state)), [1]);
        assert_eq!(tracks(&state)[0].duration_ms, 260_000);
    }

    #[test]
    fn the_order_the_services_answer_in_changes_nothing() {
        let answer = |service| match service {
            0 => listing(vec![unmeasured(1, "Code Zwart"), unmeasured(2, "Harbor")]),
            1 => listing(vec![
                hit(SC, 101, "Code Zwart", 260),
                hit(SC, 102, "Harbor", 180),
            ]),
            _ => listing(vec![hit(SP, 201, "Code Zwart", 200)]),
        };
        let mut seen = Vec::new();
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let (mut state, tickets) = searching();
            for service in order {
                state
                    .finish_search(&tickets[service], answer(service))
                    .unwrap();
            }
            seen.push(tracks(&state));
        }

        assert_eq!(ids(&seen[0]), [1, 101, 2]);
        assert!(seen.iter().all(|rows| rows == &seen[0]), "{seen:?}");
    }

    #[test]
    fn one_isrc_joins_a_hit_to_a_row_through_any_of_its_hits() {
        let coded = |kind, n, title: &str, seconds| Track {
            isrc: Some("NLF712100001".to_owned()),
            ..hit(kind, n, title, seconds)
        };
        let state = answered(
            vec![unmeasured(1, "Code Zwart")],
            listing(vec![coded(SC, 101, "Zwarte code", 300)]),
            vec![coded(SP, 201, "Code Zwart", 200)],
        );

        assert_eq!(ids(&tracks(&state)), [1]);
    }

    #[test]
    fn two_playable_hits_of_one_service_are_never_one_row() {
        let state = answered(
            vec![hit(YT, 1, "Code Zwart", 200), hit(YT, 2, "Code Zwart", 200)],
            listing(vec![hit(SC, 101, "Code Zwart", 200)]),
            Vec::new(),
        );

        let rows = tracks(&state);

        assert_eq!(ids(&rows), [1, 2]);
        assert_eq!(badges(&rows[0]), [("YT", false), ("SC", false)]);
        assert_eq!(badges(&rows[1]), [("YT", false)]);
    }

    #[test]
    fn likeness_does_not_chain_past_the_lead_hit() {
        let state = answered(
            vec![hit(YT, 1, "Code Zwart", 200)],
            listing(vec![hit(SC, 101, "Code Zwart", 203)]),
            // Like the SoundCloud hit, but not like the one that leads.
            vec![hit(SP, 201, "Code Zwart", 206)],
        );

        assert_eq!(ids(&tracks(&state)), [1, 201]);
    }

    #[test]
    fn a_hit_that_cannot_be_played_is_only_a_badge_on_its_song() {
        let barred = vec![
            hit(SC, 101, "Code Zwart", 200),
            hit(SC, 102, "Code Zwart", 200),
        ];
        let state = answered(
            vec![hit(YT, 1, "Code Zwart", 200)],
            barring(barred, &[101, 102]),
            Vec::new(),
        );

        let rows = tracks(&state);

        assert_eq!(ids(&rows), [1]);
        assert_eq!(rows[0].unplayable, None);
        assert_eq!(badges(&rows[0]), [("YT", false), ("SC", true)]);
        assert_eq!(refs(&state, 1), [reference(YT, 1)]);
        assert_eq!(refs(&state, 101), [reference(YT, 1)]);
        assert_eq!(
            state.search_pick(Uuid::from_u128(1), Some(SC)),
            Err(StateError::NothingToPlay)
        );
    }

    #[test]
    fn a_barred_copy_of_a_song_that_has_a_playable_one_there_is_dropped() {
        let both = vec![
            hit(SC, 101, "Code Zwart", 200),
            hit(SC, 102, "Code Zwart", 200),
        ];
        let state = answered(Vec::new(), barring(both, &[101]), Vec::new());

        let rows = tracks(&state);

        assert_eq!(ids(&rows), [102]);
        assert_eq!(badges(&rows[0]), [("SC", false)]);
    }

    #[test]
    fn a_spotify_song_beside_a_barred_copy_plays_in_the_web_player() {
        let barred = barring(vec![hit(SC, 101, "Code Zwart", 200)], &[101]);
        let state = answered(Vec::new(), barred, vec![hit(SP, 201, "Code Zwart", 200)]);

        let rows = tracks(&state);

        assert_eq!(ids(&rows), [201]);
        assert_eq!(badges(&rows[0]), [("SC", true), ("SP", false)]);
        let picked = state.web_pick(Uuid::from_u128(201)).unwrap();
        assert_eq!(picked.sources, [reference(SP, 201)]);
    }

    #[test]
    fn a_song_nothing_streams_goes_after_the_playable_ones() {
        let cloud = vec![hit(SC, 101, "Alpha", 200), hit(SC, 102, "Beta", 200)];
        let state = answered(
            vec![hit(YT, 1, "Gamma", 200)],
            barring(cloud, &[101]),
            vec![hit(SP, 201, "Delta", 200), hit(SP, 202, "Epsilon", 200)],
        );

        let rows = tracks(&state);

        assert_eq!(ids(&rows), [1, 102, 201, 202, 101]);
        assert_eq!(rows[4].unplayable, Some(Unplayable::Refused));
        assert_eq!(badges(&rows[4]), [("SC", false)]);
    }

    #[test]
    fn a_source_chip_lists_its_hits_as_they_came() {
        let mut state = AppState::default();
        let tickets = state
            .submit_search("code", SourceFilter::SoundCloud)
            .tickets;
        let both = vec![
            hit(SC, 101, "Code Zwart", 200),
            hit(SC, 102, "Code Zwart", 200),
        ];

        let view = state
            .finish_search(&tickets[0], barring(both, &[101]))
            .unwrap();

        assert_eq!(ids(&view.tracks), [101, 102]);
    }

    /// A YouTube Music answer whose best match is the song `best`, held by its
    /// card only.
    fn topped(best: Track, songs: Vec<Track>) -> Result<Parsed, ServiceError> {
        found(Results {
            top: Some(Top {
                best: Hit {
                    id: best.id,
                    kind: HitKind::Song,
                    title: best.title.clone(),
                    by: best.artists.clone(),
                    detail: None,
                    artwork_url: None,
                    page: None,
                },
                songs: vec![best],
            }),
            ..Results::of_songs(songs)
        })
    }

    /// The id of the top result and of the songs on its card.
    fn card(view: &SearchView) -> (u128, Vec<u128>) {
        let top = view.top.as_ref().expect("a top result");
        (top.best.id.as_u128(), ids(&top.songs))
    }

    #[test]
    fn the_top_card_and_the_list_show_one_song_under_one_id() {
        let (mut state, [youtube, soundcloud, _]) = searching();
        let best = topped(hit(YT, 1, "Code Zwart", 200), Vec::new());
        let alone = state.finish_search(&youtube, best).unwrap();
        assert_eq!(card(&alone), (1, vec![1]));
        assert!(alone.tracks.is_empty());

        let cloud = listing(vec![hit(SC, 101, "Code Zwart", 200)]);
        let view = state.finish_search(&soundcloud, cloud).unwrap();

        assert_eq!(card(&view), (1, vec![1]));
        assert_eq!(ids(&view.tracks), [1]);
        let both = [("YT", false), ("SC", false)];
        assert_eq!(badges(&view.top.unwrap().songs[0]), both);
    }

    #[test]
    fn the_cards_length_stands_in_for_one_the_list_lacks() {
        let (mut state, [youtube, soundcloud, _]) = searching();
        let listed = hit(YT, 1, "Code Zwart", 0);
        let best = topped(hit(YT, 1, "Code Zwart", 200), vec![listed]);
        state.finish_search(&youtube, best).unwrap();

        let cloud = listing(vec![hit(SC, 101, "Code Zwart", 200)]);
        let view = state.finish_search(&soundcloud, cloud).unwrap();

        assert_eq!(ids(&view.tracks), [1]);
        assert_eq!(view.tracks[0].duration_ms, 200_000);
    }

    /// What the library holds: the ref of the hit `n` in the Track `track`.
    fn owned(kind: SourceKind, n: u128, track: u128, liked: bool) -> (SourceRef, Owner) {
        let track = Uuid::from_u128(track);
        (reference(kind, n), Owner { track, liked })
    }

    fn learn(state: &mut AppState, owners: &[(SourceRef, Owner)]) -> Option<SearchView> {
        let asked = state.found_refs();
        state.note_owners(&asked, owners.iter().cloned().collect::<HashMap<_, _>>())
    }

    #[test]
    fn a_row_takes_the_id_the_library_keeps_its_song_under() {
        let mut state = answered(
            vec![hit(YT, 1, "Code Zwart", 200)],
            listing(vec![hit(SC, 101, "CODE ZWART", 200)]),
            Vec::new(),
        );
        let one = owned(YT, 1, 900, false);

        let view = learn(&mut state, &[one.clone(), owned(SC, 101, 901, true)]).unwrap();

        // The liked one, read as the hit the library holds.
        assert_eq!(ids(&view.tracks), [901]);
        assert_eq!(view.tracks[0].title, "CODE ZWART");
        assert_eq!(refs(&state, 901), [reference(YT, 1), reference(SC, 101)]);
        // The hits' own ids still name it.
        assert_eq!(refs(&state, 101).len(), 2);

        let view = learn(&mut state, &[one, owned(SC, 101, 901, false)]).unwrap();
        assert_eq!(ids(&view.tracks), [900]);
        // The id it went by a moment ago still names it.
        assert_eq!(refs(&state, 901).len(), 2);
        // Nothing new, nothing to tell.
        let same = [owned(YT, 1, 900, false), owned(SC, 101, 901, false)];
        assert_eq!(learn(&mut state, &same), None);
    }

    #[test]
    fn songs_the_library_holds_as_one_track_are_one_row() {
        let mut state = answered(
            // Words that differ, so only the library can join them.
            vec![unmeasured(1, "Zwarte Code")],
            listing(vec![hit(SC, 101, "Code Zwart", 200)]),
            Vec::new(),
        );
        assert_eq!(ids(&tracks(&state)), [1, 101]);
        let one = [owned(YT, 1, 900, false), owned(SC, 101, 900, false)];

        let view = learn(&mut state, &one).unwrap();

        assert_eq!(ids(&view.tracks), [900]);
        assert_eq!(view.tracks[0].duration_ms, 200_000);
    }

    #[test]
    fn a_barred_ref_gives_its_id_only_to_a_row_it_would_not_be_played_from() {
        let liked = owned(SC, 101, 900, true);
        let barred = || barring(vec![hit(SC, 101, "Code Zwart", 200)], &[101]);
        // Beside Spotify alone, that Track would still stream the barred ref.
        let mut state = answered(Vec::new(), barred(), vec![hit(SP, 201, "Code Zwart", 200)]);
        assert_eq!(learn(&mut state, std::slice::from_ref(&liked)), None);
        assert_eq!(ids(&tracks(&state)), [201]);

        // A YouTube Music ref is played ahead of it.
        let youtube = vec![hit(YT, 1, "Code Zwart", 200)];
        let mut state = answered(youtube, barred(), Vec::new());
        let view = learn(&mut state, &[liked]).unwrap();
        assert_eq!(ids(&view.tracks), [900]);
    }

    #[test]
    fn two_rows_never_share_an_id() {
        let mut state = answered(
            vec![hit(YT, 1, "Code Zwart", 200), hit(YT, 2, "Code Zwart", 200)],
            listing(Vec::new()),
            Vec::new(),
        );
        let one = [owned(YT, 1, 2, false), owned(YT, 2, 2, false)];

        let view = learn(&mut state, &one).unwrap();

        let shown = ids(&view.tracks);
        assert_eq!(shown[0], 2);
        assert_ne!(shown[1], 2);
        assert_eq!(refs(&state, shown[1]), [reference(YT, 2)]);
    }
}
