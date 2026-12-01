//! The songs of Home's rows, under the rules of a pick. Each row holds a song
//! once and never a third in a row by one artist.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::{DAY_HOURS, HOUR_MS, Snapshot, Weights, is_skip};
use crate::library::{EndReason, Play};

impl Snapshot {
    /// The songs played lately, the latest first, each once and by the Track
    /// that was played. A play that was skipped or failed does not count.
    pub fn heard_lately(&self, weights: &Weights, plays: &[Play]) -> Vec<Uuid> {
        let mut seen = HashSet::new();
        plays
            .iter()
            .rev()
            .filter(|play| !is_skip(weights, play) && play.end != Some(EndReason::Failed))
            .filter(|play| {
                let song = self.tracks.get(&play.track_id).map(|entry| entry.song);
                song.is_some_and(|song| seen.insert(song))
            })
            .map(|play| play.track_id)
            .take(weights.no_repeat)
            .collect()
    }

    /// The Tracks that are one song with `id`, itself among them.
    pub fn copies_of(&self, id: Uuid) -> impl Iterator<Item = Uuid> {
        let song = self.tracks.get(&id).map(|entry| entry.song);
        self.tracks
            .iter()
            .filter(move |(_, entry)| Some(entry.song) == song)
            .map(|(&id, _)| id)
    }

    /// Up to `limit` of the songs `offered` as the radios of `seed`, mixed and
    /// ordered as [`Self::radio`] does, on a list of their own.
    pub fn radio_row(
        &self,
        weights: &Weights,
        seed: Uuid,
        offered: &[(f64, &[Uuid])],
        limit: usize,
    ) -> Vec<Uuid> {
        let waiting = self.ordered(weights, &[], seed, &[], offered);
        self.spaced(weights, Vec::new(), waiting, limit)
    }

    /// Songs by artists the user likes or finishes often, the best first and
    /// none of `taken`. Songs played lately are left out, unless nothing else
    /// is left; then the one heard longest ago comes first.
    pub fn more_row(
        &self,
        weights: &Weights,
        now_ms: u64,
        taken: &HashSet<Uuid>,
        limit: usize,
    ) -> Vec<Uuid> {
        let artists = self.liked_artists(weights);
        let theirs: HashSet<usize> = self
            .free(taken)
            .filter(|&(_, id)| self.is_by(id, &artists))
            .map(|(place, _)| place)
            .collect();
        let lately = self.lately(weights, &[]);
        let held: HashSet<usize> = lately.iter().copied().collect();
        let fresh: Vec<usize> = theirs.difference(&held).copied().collect();
        let waiting = if fresh.is_empty() {
            lately
                .into_iter()
                .filter(|place| theirs.contains(place))
                .filter_map(|place| self.songs[place].pick)
                .collect()
        } else {
            self.ranked(weights, now_ms, fresh)
        };
        self.spaced(weights, Vec::new(), waiting, limit)
    }

    /// Liked and often-played songs not played for the days a song rests in,
    /// the best first and none of `taken`.
    pub fn rediscover_row(
        &self,
        weights: &Weights,
        now_ms: u64,
        taken: &HashSet<Uuid>,
        limit: usize,
    ) -> Vec<Uuid> {
        let day_ms = (HOUR_MS * u64::from(DAY_HOURS)) as f64;
        let rested = |last: u64| now_ms.saturating_sub(last) as f64 / day_ms >= weights.rest_days;
        let places = self
            .free(taken)
            .map(|(place, _)| place)
            .filter(|&place| {
                let signals = &self.songs[place].signals;
                (signals.liked || signals.heard >= weights.often)
                    && signals.last_played_ms.is_none_or(rested)
            })
            .collect();
        let waiting = self.ranked(weights, now_ms, places);
        self.spaced(weights, Vec::new(), waiting, limit)
    }

    /// The songs that can be played and have no Track in `taken`, each with the
    /// Track that plays it.
    fn free(&self, taken: &HashSet<Uuid>) -> impl Iterator<Item = (usize, Uuid)> {
        let taken: HashSet<usize> = taken
            .iter()
            .filter_map(|id| Some(self.tracks.get(id)?.song))
            .collect();
        self.songs
            .iter()
            .enumerate()
            .filter(move |(place, _)| !taken.contains(place))
            .filter_map(|(place, song)| Some((place, song.pick?)))
    }

    /// The artists on a liked song, and those whose songs have been finished
    /// often.
    fn liked_artists(&self, weights: &Weights) -> Vec<u32> {
        // Copies of a song count its plays once for each of its artists.
        let credits: HashSet<(u32, usize)> = self
            .tracks
            .values()
            .flat_map(|entry| entry.artists.iter().map(|&artist| (artist, entry.song)))
            .collect();
        let mut finished: HashMap<u32, u32> = HashMap::new();
        let mut liked = HashSet::new();
        for (artist, song) in credits {
            let signals = &self.songs[song].signals;
            *finished.entry(artist).or_default() += signals.finished;
            if signals.liked {
                liked.insert(artist);
            }
        }
        let often = finished.into_iter().filter(|&(_, n)| n >= weights.often);
        liked.extend(often.map(|(artist, _)| artist));
        liked.into_iter().collect()
    }

    /// The picks of the songs at `places`, the highest score first. Of equals,
    /// the one heard longest ago, then the lowest id.
    fn ranked(&self, weights: &Weights, now_ms: u64, places: Vec<usize>) -> Vec<Uuid> {
        let mut scored: Vec<(f64, Option<u64>, Uuid)> = places
            .into_iter()
            .filter_map(|place| {
                let song = &self.songs[place];
                let score = song.signals.score(weights, now_ms);
                Some((score, song.signals.last_played_ms, song.pick?))
            })
            .collect();
        scored.sort_by(|a, b| {
            let score = b.0.total_cmp(&a.0);
            score.then_with(|| (a.1, a.2).cmp(&(b.1, b.2)))
        });
        scored.into_iter().map(|(_, _, id)| id).collect()
    }
}
