//! The rules of a pick, over a copy of the library held in memory: what each
//! song's likes and plays say of it, and which one may come next.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::Near;
use crate::catalog::{SourceKind, Track};
use crate::library::{EndReason, LibrarySong, Listening, Play};
use crate::matching::words;

const HOUR_MS: u64 = 3_600_000;
const DAY_HOURS: u32 = 24;

/// The numbers a pick is made by.
#[derive(Debug, Clone, Copy)]
pub struct Weights {
    /// A play moved on from with less than this listened is a skip.
    pub skip_under_ms: u64,
    /// What a like adds.
    pub liked: f64,
    /// Times the logarithm of one more than the plays that finished.
    pub finished: f64,
    /// Times the logarithm of one more than the plays that were heard: neither
    /// skipped nor failed.
    pub heard: f64,
    /// Taken off for each skip.
    pub skipped: f64,
    /// What a heard song gets once it has rested for `rest_days`; less before.
    pub rested: f64,
    pub rest_days: f64,
    /// Times the share of a song's plays heard at about this time of day.
    pub time_of_day: f64,
    /// How many hours either way count as about the same time of day.
    pub hours_around: u32,
    /// None of this many different songs played last is picked again, unless
    /// nothing else is left.
    pub no_repeat: usize,
    /// The most songs by one artist that picks let come in a row.
    pub artist_run: usize,
    /// Songs of one title and artist this close in length are one song.
    pub same_song_ms: u32,
    /// What leading each list a radio mixes is worth: a song's place in one
    /// divides it.
    pub radio_youtube: f64,
    pub radio_soundcloud: f64,
    pub radio_history: f64,
    /// This many heard plays make a song often played, and this many finished
    /// ones an artist often finished.
    pub often: u32,
    /// What each liked artist on a song adds to it among Discover's picks.
    pub liked_artist: f64,
    /// Times the share of a playlist's songs that are by a liked artist.
    pub playlist_artists: f64,
}

pub const WEIGHTS: Weights = Weights {
    skip_under_ms: 30_000,
    liked: 3.0,
    finished: 1.0,
    heard: 0.5,
    skipped: 2.0,
    rested: 1.0,
    rest_days: 30.0,
    time_of_day: 1.0,
    hours_around: 2,
    no_repeat: 50,
    artist_run: 2,
    same_song_ms: 3_000,
    radio_youtube: 2.0,
    radio_soundcloud: 1.0,
    radio_history: 1.0,
    often: 3,
    liked_artist: 2.0,
    playlist_artists: 3.0,
};

/// What the history and the likes say of one song.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signals {
    pub plays: u32,
    pub finished: u32,
    /// Plays that were neither skipped nor failed.
    pub heard: u32,
    pub skips: u32,
    pub liked: bool,
    pub last_played_ms: Option<u64>,
    /// The heard plays by the hour of the day they started in (UTC: only the
    /// distance between two times of day counts).
    pub hours: [u32; 24],
}

impl Signals {
    fn add(&mut self, weights: &Weights, play: &Play) {
        self.plays += 1;
        self.last_played_ms = self.last_played_ms.max(Some(play.started_at_ms));
        if is_skip(weights, play) {
            self.skips += 1;
        } else if play.end != Some(EndReason::Failed) {
            self.heard += 1;
            self.hours[hour(play.started_at_ms) as usize] += 1;
            self.finished += u32::from(play.end == Some(EndReason::Finished));
        }
    }

    /// How much the song asks to be played at `now_ms`.
    fn score(&self, weights: &Weights, now_ms: u64) -> f64 {
        let liked = if self.liked { weights.liked } else { 0.0 };
        let mut score = liked + weights.finished * f64::from(self.finished).ln_1p()
            - weights.skipped * f64::from(self.skips);
        let Some(last) = self.last_played_ms.filter(|_| self.heard > 0) else {
            return score;
        };
        score += weights.heard * f64::from(self.heard).ln_1p();
        let days = now_ms.saturating_sub(last) as f64 / (HOUR_MS * u64::from(DAY_HOURS)) as f64;
        score += weights.rested * (days / weights.rest_days).min(1.0);
        let now = hour(now_ms);
        let about_now: u32 = (0..DAY_HOURS)
            .filter(|&at| {
                let apart = at.abs_diff(now);
                apart.min(DAY_HOURS - apart) <= weights.hours_around
            })
            .map(|at| self.hours[at as usize])
            .sum();
        // One more than were heard, so a single play says only so much.
        score + weights.time_of_day * f64::from(about_now) / f64::from(self.heard + 1)
    }
}

/// Whether the song was moved on from before it was heard. Replaced, failed,
/// closed with the app or cut short is never a skip.
fn is_skip(weights: &Weights, play: &Play) -> bool {
    play.end == Some(EndReason::Skipped) && play.listened_ms < weights.skip_under_ms
}

/// The hour of the day of a time in Unix milliseconds.
fn hour(at_ms: u64) -> u32 {
    // The remainder is below 24.
    ((at_ms / HOUR_MS) % u64::from(DAY_HOURS)) as u32
}

/// One song, however many of the library's Tracks are copies of it.
#[derive(Debug, Default)]
struct Song {
    signals: Signals,
    /// The Track a pick of it gives. `None` when no copy has anything to play
    /// from.
    pick: Option<Uuid>,
}

/// One Track of the library.
#[derive(Debug)]
struct Entry {
    /// Its place in [`Snapshot::songs`].
    song: usize,
    /// Its artists, as numbers that are equal for equal names.
    artists: Box<[u32]>,
}

/// The history and Queue position one pick uses.
pub(super) struct PickContext<'a> {
    pub recently_played: &'a [Uuid],
    pub tail: &'a [Uuid],
    pub current: Uuid,
    pub upcoming: &'a [Uuid],
    pub failed: &'a [Uuid],
    /// What sounded in this launch and may be newer than the Snapshot, the
    /// latest last. Empty if the library was just read.
    pub heard: &'a [Uuid],
    pub near: Near<'a>,
}

/// The library as picks see it.
#[derive(Debug, Default)]
pub struct Snapshot {
    tracks: HashMap<Uuid, Entry>,
    songs: Vec<Song>,
    /// The songs played last, the latest first, each once: as many as are held
    /// back from picks.
    recent: Vec<usize>,
}

impl Snapshot {
    pub fn new(weights: &Weights, listening: &Listening) -> Self {
        let copies = copies(weights, &listening.songs);
        let mut snapshot = Self::default();
        let mut names: HashMap<String, u32> = HashMap::new();
        // The place in `songs` of each group of copies.
        let mut places: HashMap<usize, usize> = HashMap::new();
        for (song, &group) in listening.songs.iter().zip(&copies) {
            let place = *places.entry(group).or_insert_with(|| {
                snapshot.songs.push(Song::default());
                snapshot.songs.len() - 1
            });
            snapshot.songs[place].signals.liked |= song.liked;
            let artists = song.track.artists.iter().map(|name| {
                let next = u32::try_from(names.len()).unwrap_or(u32::MAX);
                *names.entry(text_key(name)).or_insert(next)
            });
            let entry = Entry {
                song: place,
                artists: artists.collect(),
            };
            snapshot.tracks.insert(song.track.id, entry);
        }
        let mut played: HashMap<Uuid, u32> = HashMap::new();
        for play in &listening.plays {
            if let Some(entry) = snapshot.tracks.get(&play.track_id) {
                snapshot.songs[entry.song].signals.add(weights, play);
                *played.entry(play.track_id).or_default() += 1;
            }
        }
        // Of the copies that can be played: YouTube Music's first, one of its
        // own before a matched Spotify song (which may open the web player),
        // then the one played most.
        let mut playable: Vec<(bool, bool, std::cmp::Reverse<u32>, Uuid)> = listening
            .songs
            .iter()
            .filter(|song| !song.barred)
            .filter_map(|song| {
                // No service has a sample: asking for one would only fail.
                let source = song.track.playable_source().filter(|s| !s.is_sample())?;
                let plays = played.get(&song.track.id).copied().unwrap_or(0);
                let elsewhere = source.kind != SourceKind::YouTube;
                let spotify = song
                    .track
                    .sources
                    .iter()
                    .any(|s| s.kind == SourceKind::Spotify);
                Some((elsewhere, spotify, std::cmp::Reverse(plays), song.track.id))
            })
            .collect();
        playable.sort_unstable();
        for (_, _, _, id) in playable {
            let place = snapshot.tracks[&id].song;
            snapshot.songs[place].pick.get_or_insert(id);
        }
        let mut held = HashSet::new();
        snapshot.recent = listening
            .plays
            .iter()
            .rev()
            .filter_map(|play| Some(snapshot.tracks.get(&play.track_id)?.song))
            .filter(|&song| held.insert(song))
            .take(weights.no_repeat)
            .collect();
        snapshot
    }

    /// The signals of the song `id` belongs to, with those of its copies.
    #[cfg(test)]
    pub fn signals(&self, id: Uuid) -> Option<&Signals> {
        let entry = self.tracks.get(&id)?;
        Some(&self.songs[entry.song].signals)
    }

    /// The Track to put after the Queue's last one: the highest scoring song
    /// that is not queued, not one of those played last and not a third in a
    /// row by one artist. When only songs played lately are left, the one heard
    /// longest ago. The limit by artist always holds. A picking context may
    /// name what to stay near: then any such song comes before the others.
    #[cfg(test)]
    pub fn pick(
        &self,
        weights: &Weights,
        now_ms: u64,
        history: &[Uuid],
        current: Uuid,
        upcoming: &[Uuid],
    ) -> Option<Uuid> {
        self.pick_with_tail(
            weights,
            now_ms,
            PickContext {
                recently_played: history,
                tail: history,
                current,
                upcoming,
                failed: &[],
                heard: &[],
                near: Near::default(),
            },
        )
    }

    /// Picks while separating what was played from the whole Queue tail used
    /// for artist spacing.
    pub fn pick_with_tail(
        &self,
        weights: &Weights,
        now_ms: u64,
        context: PickContext<'_>,
    ) -> Option<Uuid> {
        let song = |id: &Uuid| self.tracks.get(id).map(|entry| entry.song);
        let queued: HashSet<usize> = context
            .upcoming
            .iter()
            .chain([&context.current])
            .filter_map(song)
            .collect();
        let failed: HashSet<usize> = context.failed.iter().filter_map(song).collect();
        let tail: Vec<Uuid> = context
            .tail
            .iter()
            .chain([&context.current])
            .chain(context.upcoming)
            .copied()
            .collect();
        let barred = self.run_artists(weights, &tail);
        let allowed = |place: usize| {
            let id = self.songs[place].pick?;
            (!self.is_by(id, &barred) && !queued.contains(&place) && !failed.contains(&place))
                .then_some(id)
        };
        let lately = self.lately(weights, context.recently_played, context.heard);
        let held: HashSet<usize> = lately.iter().copied().collect();
        let offered = self.songs_of(context.near.offered.into_iter().flatten());
        let artists = self.artists_of(context.near.songs);
        let fresh = (0..self.songs.len())
            .filter(|place| !held.contains(place))
            .filter_map(|place| {
                let signals = &self.songs[place].signals;
                let score = signals.score(weights, now_ms);
                let id = allowed(place)?;
                let related = self.relates(id, &offered, &artists);
                Some((related, score, signals.last_played_ms, id))
            })
            // Any related song before the others. Of equals, the one heard
            // longest ago, then the lowest id.
            .max_by(|a, b| {
                let score = a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1));
                score.then_with(|| (b.2, b.3).cmp(&(a.2, a.3)))
            });
        match fresh {
            Some((_, _, _, id)) => Some(id),
            None => lately.into_iter().find_map(allowed),
        }
    }

    /// The number the Track `id` shares with its copies and nothing else.
    pub fn song_of(&self, id: Uuid) -> Option<usize> {
        self.tracks.get(&id).map(|entry| entry.song)
    }

    /// The [`Self::song_of`] numbers of the songs held back from picks as
    /// played lately.
    pub fn held_back(&self, weights: &Weights, history: &[Uuid]) -> HashSet<usize> {
        self.lately(weights, history, &[]).into_iter().collect()
    }

    /// The user's own songs for a radio, at most `limit`, the highest scoring
    /// first: those liked or heard, but not played lately.
    pub fn favourites(
        &self,
        weights: &Weights,
        now_ms: u64,
        history: &[Uuid],
        limit: usize,
    ) -> Vec<Uuid> {
        let held: HashSet<usize> = self.lately(weights, history, &[]).into_iter().collect();
        let mut found: Vec<(f64, Option<u64>, Uuid)> = (0..self.songs.len())
            .filter(|place| !held.contains(place))
            .filter_map(|place| {
                let song = &self.songs[place];
                let signals = &song.signals;
                let own = signals.liked || signals.heard > 0;
                let score = signals.score(weights, now_ms);
                Some((score, signals.last_played_ms, song.pick.filter(|_| own)?))
            })
            .collect();
        // Of equals, the one heard longest ago, then the lowest id.
        found.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| (a.1, a.2).cmp(&(b.1, b.2)))
        });
        found.into_iter().take(limit).map(|(_, _, id)| id).collect()
    }

    /// The songs of a radio, in the order they play behind `upcoming`: those of
    /// the `offered` lists, each song once and none that is current or queued.
    /// Each list has a weight, which a song's place in it divides; a song's
    /// shares add up and the highest come first, so the lists interleave. Songs
    /// played lately are left out, unless nothing else is left; then the one
    /// heard longest ago comes first. The more often skipped a song is, the
    /// further back it goes, and a third in a row by one artist waits for
    /// another one, or is left out.
    /// Mixes offers while separating songs held back from the full tail used
    /// for artist spacing.
    pub fn radio_with_tail(
        &self,
        weights: &Weights,
        recently_played: &[Uuid],
        tail: &[Uuid],
        current: Uuid,
        upcoming: &[Uuid],
        offered: &[(f64, &[Uuid])],
    ) -> Vec<Uuid> {
        let waiting = self.ordered(weights, recently_played, current, upcoming, offered);
        let tail: Vec<Uuid> = tail
            .iter()
            .chain([&current])
            .chain(upcoming)
            .copied()
            .collect();
        self.spaced(weights, tail, waiting, usize::MAX)
    }

    /// The songs of [`Self::radio`] in the order they wait in, before the limit
    /// by artist.
    fn ordered(
        &self,
        weights: &Weights,
        history: &[Uuid],
        current: Uuid,
        upcoming: &[Uuid],
        offered: &[(f64, &[Uuid])],
    ) -> Vec<Uuid> {
        let song = |id: &Uuid| self.song_of(*id);
        let queued: HashSet<usize> = upcoming.iter().chain([&current]).filter_map(song).collect();
        // Each song with what the lists give it, in the order first named.
        let mut named: Vec<(usize, f64)> = Vec::new();
        let mut at: HashMap<usize, usize> = HashMap::new();
        for &(weight, list) in offered {
            let mut counted = HashSet::new();
            for place in list.iter().filter_map(song) {
                if queued.contains(&place) || !counted.insert(place) {
                    continue;
                }
                let share = weight / counted.len() as f64;
                let index = *at.entry(place).or_insert_with(|| {
                    named.push((place, 0.0));
                    named.len() - 1
                });
                named[index].1 += share;
            }
        }
        // Stable: of equals, the one named first stays first.
        named.sort_by(|a, b| b.1.total_cmp(&a.1));
        let lately = self.lately(weights, history, &[]);
        let mut fresh = Vec::new();
        let mut held = Vec::new();
        for (place, _) in named {
            let Some(id) = self.songs[place].pick else {
                continue;
            };
            match lately.iter().position(|&heard| heard == place) {
                Some(age) => held.push((age, id)),
                None => fresh.push((self.songs[place].signals.skips, id)),
            }
        }
        // Stable: songs skipped equally often keep the order they came in.
        fresh.sort_by_key(|&(skips, _)| skips);
        held.sort_unstable();
        if fresh.is_empty() {
            held.into_iter().map(|(_, id)| id).collect()
        } else {
            fresh.into_iter().map(|(_, id)| id).collect()
        }
    }

    /// Up to `limit` of the `waiting` songs to put behind `tail`, in their
    /// order. A third in a row by one artist waits for another one, or is left
    /// out.
    fn spaced(
        &self,
        weights: &Weights,
        mut tail: Vec<Uuid>,
        mut waiting: Vec<Uuid>,
        limit: usize,
    ) -> Vec<Uuid> {
        let before = tail.len();
        while tail.len() - before < limit {
            let barred = self.run_artists(weights, &tail);
            let next = waiting.iter().position(|id| !self.is_by(*id, &barred));
            let Some(at) = next else { break };
            tail.push(waiting.remove(at));
        }
        tail.split_off(before)
    }

    /// The songs held back from a pick, the one heard longest ago first. What
    /// the Queue has passed counts as heard, also a song that failed before it
    /// made a sound. The order is that of the copy's plays, then of what else
    /// was passed, but the songs `heard` come after the copy's.
    fn lately(&self, weights: &Weights, history: &[Uuid], heard: &[Uuid]) -> Vec<usize> {
        if weights.no_repeat == 0 {
            return Vec::new();
        }
        let song = |id: &Uuid| self.song_of(*id);
        let mut held = HashSet::new();
        // Taken first, so that the copy's place of such a song is left out.
        let mut newest: Vec<usize> = heard
            .iter()
            .rev()
            .filter_map(song)
            .filter(|&place| held.insert(place))
            .collect();
        newest.reverse();
        let mut lately: Vec<usize> = self
            .recent
            .iter()
            .rev()
            .copied()
            .filter(|&place| held.insert(place))
            .collect();
        lately.append(&mut newest);
        lately.extend(
            history
                .iter()
                .filter_map(song)
                .filter(|&place| held.insert(place)),
        );
        lately
    }

    /// Whether the Track `id` relates to what was asked about: its song is one
    /// of those `offered`, or one of `artists` is on it.
    pub fn relates(&self, id: Uuid, offered: &HashSet<usize>, artists: &[u32]) -> bool {
        let song = self.song_of(id);
        song.is_some_and(|song| offered.contains(&song)) || self.is_by(id, artists)
    }

    /// The [`Self::song_of`] numbers of the Tracks `ids`.
    pub fn songs_of<'a>(&self, ids: impl IntoIterator<Item = &'a Uuid>) -> HashSet<usize> {
        let ids = ids.into_iter();
        ids.filter_map(|id| self.song_of(*id)).collect()
    }

    /// The artists on any of the Tracks `ids`, as [`Self::relates`] takes them.
    pub fn artists_of(&self, ids: &[Uuid]) -> Vec<u32> {
        let entries = ids.iter().filter_map(|id| self.tracks.get(id));
        let mut artists: Vec<u32> = entries
            .flat_map(|entry| entry.artists.iter().copied())
            .collect();
        artists.sort_unstable();
        artists.dedup();
        artists
    }

    /// Whether one of `artists` is on the Track `id`.
    fn is_by(&self, id: Uuid, artists: &[u32]) -> bool {
        self.tracks
            .get(&id)
            .is_some_and(|entry| entry.artists.iter().any(|a| artists.contains(a)))
    }

    /// The artists who may not come next: those on all of the last songs of the
    /// Queue, as many as may come in a row.
    fn run_artists(&self, weights: &Weights, tail: &[Uuid]) -> Vec<u32> {
        let Some(start) = tail.len().checked_sub(weights.artist_run) else {
            return Vec::new();
        };
        let mut run = tail[start..].iter().map(|id| {
            let entry = self.tracks.get(id);
            entry.map_or(&[][..], |entry| &entry.artists)
        });
        let mut shared = run.next().unwrap_or_default().to_vec();
        for artists in run {
            shared.retain(|artist| artists.contains(artist));
        }
        shared
    }
}

/// What names and titles are compared as. A text without a word, such as "?!",
/// stands for itself.
fn text_key(text: &str) -> String {
    let words = words(text);
    if words.is_empty() {
        return text.trim().to_lowercase();
    }
    words.join(" ")
}

/// For each song, a number it shares with its copies and nothing else: songs
/// with a ref or an ISRC in common, or with one title and artist and about one
/// length.
fn copies(weights: &Weights, songs: &[LibrarySong]) -> Vec<usize> {
    let mut parents: Vec<usize> = (0..songs.len()).collect();
    let mut refs = HashMap::new();
    let mut isrcs = HashMap::new();
    let mut titles: HashMap<String, Vec<(usize, Vec<String>)>> = HashMap::new();
    for (at, LibrarySong { track, .. }) in songs.iter().enumerate() {
        for source in &track.sources {
            // The badge stands for the service: its ids are its own.
            let key = (source.kind.badge(), source.id.as_str());
            join(&mut parents, at, *refs.entry(key).or_insert(at));
        }
        if let Some(isrc) = isrc_key(track) {
            join(&mut parents, at, *isrcs.entry(isrc).or_insert(at));
        }
        if track.duration_ms == 0 {
            continue;
        }
        let artists: Vec<String> = track.artists.iter().map(|name| text_key(name)).collect();
        let named = titles.entry(text_key(&track.title)).or_default();
        for (other, theirs) in named.iter() {
            let apart = songs[*other].track.duration_ms.abs_diff(track.duration_ms);
            if apart <= weights.same_song_ms && artists.iter().any(|a| theirs.contains(a)) {
                join(&mut parents, at, *other);
            }
        }
        named.push((at, artists));
    }
    (0..songs.len()).map(|at| root(&mut parents, at)).collect()
}

/// An ISRC without the hyphens it is sometimes written with.
fn isrc_key(track: &Track) -> Option<String> {
    let isrc: String = track
        .isrc
        .as_deref()?
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (!isrc.is_empty()).then_some(isrc)
}

fn root(parents: &mut [usize], mut at: usize) -> usize {
    while parents[at] != at {
        parents[at] = parents[parents[at]];
        at = parents[at];
    }
    at
}

fn join(parents: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parents, a), root(parents, b));
    parents[a] = b;
}

mod rows;
#[cfg(test)]
mod tests;
