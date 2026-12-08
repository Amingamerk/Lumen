//! How well a YouTube Music song fits a Spotify song, in the spotDL order
//! (docs/PROJECT.md, "Spotify -> YouTube Music matching"). Pure: it asks
//! nothing of any service.

use crate::catalog::{SourceKind, Track};
use crate::library::{MatchScores, ReviewLimits};
use crate::sources::youtube::SongHit;

/// The numbers matching goes by. Every threshold and penalty is here.
pub struct Weights {
    /// An artist score below this is no match.
    pub min_artist: f64,
    /// A title score of this or less is no match.
    pub max_rejected_title: f64,
    /// The duration score is `100 * exp(-decay * seconds off)`.
    pub duration_decay: f64,
    /// A duration score below this is no match.
    pub min_duration: f64,
    /// Nor is one below this, if the average of artist and title is below
    /// `weak_average`.
    pub weak_duration: f64,
    pub weak_average: f64,
    /// Taken off when one song is marked explicit and the other is not.
    pub explicit_mismatch: f64,
    /// Words that mark another version, with what each takes off the title score
    /// when the Spotify title lacks it.
    pub versions: &'static [(&'static str, f64)],
    /// Words an upload adds to a title that say nothing of the recording.
    pub noise: &'static [&'static str],
    /// Those of them that are noise even on their own. The others may be part
    /// of a title, as in "Video Games".
    pub lone_noise: &'static [&'static str],
    /// How many of the best candidates may win on views.
    pub pool: usize,
    /// What the most viewed of them gets on top of the least viewed.
    pub view_bonus: f64,
    /// How far ahead official audio ranks. It is not part of the kept score.
    pub official_audio: f64,
    /// A match further off in length than this is for the user to look at,
    pub review_seconds: f64,
    /// and so is one whose kept overall score is below this.
    pub review_overall: f64,
}

pub const WEIGHTS: Weights = Weights {
    min_artist: 70.0,
    max_rejected_title: 60.0,
    duration_decay: 0.1,
    min_duration: 25.0,
    weak_duration: 50.0,
    weak_average: 75.0,
    explicit_mismatch: 5.0,
    versions: &[
        ("live", 15.0),
        ("remix", 15.0),
        ("cover", 15.0),
        ("sped up", 15.0),
    ],
    noise: &[
        "audio",
        "download",
        "free",
        "hd",
        "hq",
        "lyric",
        "lyrics",
        "music",
        "official",
        "premiere",
        "remaster",
        "remastered",
        "video",
        "visualizer",
    ],
    lone_noise: &[
        "hd",
        "hq",
        "premiere",
        "remaster",
        "remastered",
        "visualizer",
    ],
    pool: 8,
    view_bonus: 15.0,
    official_audio: 5.0,
    review_seconds: 3.0,
    review_overall: 80.0,
};

/// Which kept matches are doubtful.
pub fn review_limits(weights: &Weights) -> ReviewLimits {
    ReviewLimits {
        // The score a song exactly that far off gets, so that one passes.
        min_duration: 100.0 * (-weights.duration_decay * weights.review_seconds).exp(),
        min_overall: weights.review_overall,
    }
}

/// The scores of `found` as a stand-in for `wanted`, or `None` if it is cut.
pub fn score(
    weights: &Weights,
    wanted: &Track,
    explicit: Option<bool>,
    found: &SongHit,
) -> Option<MatchScores> {
    let scores = measure(weights, wanted, explicit, found);
    cut(weights, wanted, &found.track, scores)
}

/// The scores, unless one of them is too low for a match.
fn cut(
    weights: &Weights,
    wanted: &Track,
    found: &Track,
    scores: MatchScores,
) -> Option<MatchScores> {
    if scores.artist < weights.min_artist || scores.title <= weights.max_rejected_title {
        return None;
    }
    if wanted.duration_ms != 0 && found.duration_ms != 0 {
        let too_weak =
            scores.duration < weights.weak_duration && scores.overall < weights.weak_average;
        if scores.duration < weights.min_duration || too_weak {
            return None;
        }
    }
    Some(scores)
}

/// How well `found` fits `wanted`, whether or not that is enough. `explicit` is
/// what Spotify says of its song, if it has said. A length of 0 is unknown: the
/// length is then left out, and its score is 0.
pub fn measure(
    weights: &Weights,
    wanted: &Track,
    explicit: Option<bool>,
    found: &SongHit,
) -> MatchScores {
    let mut scores = compare(weights, wanted, &found.track);
    if explicit.is_some_and(|explicit| explicit != found.explicit) {
        scores.overall -= weights.explicit_mismatch;
    }
    scores
}

/// [`measure`] without what the explicit marks say.
pub fn compare(weights: &Weights, wanted: &Track, found: &Track) -> MatchScores {
    let artist = artist_score(&wanted.artists, &found.artists);
    let title = title_score(weights, &wanted.title, &found.title);
    let overall = (artist + title) / 2.0;
    let mut duration = 0.0;
    let lengths = (wanted.duration_ms, found.duration_ms);
    if lengths.0 != 0 && lengths.1 != 0 {
        let seconds_off = f64::from(lengths.0.abs_diff(lengths.1)) / 1_000.0;
        duration = 100.0 * (-weights.duration_decay * seconds_off).exp();
    }
    MatchScores {
        artist,
        title,
        duration,
        overall,
    }
}

/// Whether two search hits are one song. One ISRC says so by itself. Otherwise
/// their titles have to be the same ([`plain_title`]), and then either both
/// lengths are known and `found` scores as a Match of `wanted` that needs no
/// review, or only a YouTube Music hit lacks its length and the first artists
/// are the same. The roles are those of matching: a Spotify song is the one
/// wanted.
pub fn same_song(weights: &Weights, wanted: &Track, found: &Track) -> bool {
    if same_isrc(wanted, found) {
        return true;
    }
    let artists = wanted.artists.iter().chain(&found.artists);
    let names: Vec<Vec<String>> = artists.map(|name| words(name)).collect();
    let title = plain_title(weights, &wanted.title, &names);
    if title != plain_title(weights, &found.title, &names) {
        return false;
    }
    if wanted.duration_ms != 0 && found.duration_ms != 0 {
        if !close_in_length(weights, wanted.duration_ms, found.duration_ms) {
            return false;
        }
        // Scored on what the titles say, so an upload's noise costs nothing.
        let plain = |track: &Track| Track {
            title: title.clone(),
            ..track.clone()
        };
        let (wanted, found) = (plain(wanted), plain(found));
        let scores = compare(weights, &wanted, &found);
        return cut(weights, &wanted, &found, scores)
            .is_some_and(|scores| scores.overall >= weights.review_overall);
    }
    // Without a length the words carry it all, and only YouTube Music, whose
    // unfiltered reply gives none, is taken at them.
    let may_lack = |track: &Track| {
        let youtube = track.sources.iter().any(|s| s.kind == SourceKind::YouTube);
        track.duration_ms != 0 || youtube
    };
    let first = |track: &Track| track.artists.first().map(|name| words(name));
    may_lack(wanted)
        && may_lack(found)
        && first(wanted).is_some_and(|name| !name.is_empty() && Some(name) == first(found))
}

/// Whether both hits give one ISRC.
pub fn same_isrc(a: &Track, b: &Track) -> bool {
    let isrc = isrc_of(a);
    isrc.is_some() && isrc == isrc_of(b)
}

/// Whether two lengths are near enough to be of one recording.
pub fn close_in_length(weights: &Weights, a_ms: u32, b_ms: u32) -> bool {
    f64::from(a_ms.abs_diff(b_ms)) / 1_000.0 <= weights.review_seconds
}

/// An ISRC as it is compared: its letters and digits, however it is written.
fn isrc_of(track: &Track) -> Option<String> {
    let written = track.isrc.as_deref()?.chars();
    let plain: String = written
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (!plain.is_empty()).then_some(plain)
}

/// What a title says of its song: its words, in order, without the features, an
/// artist's name put before it, "original mix" and what an upload adds. A title
/// that is nothing but such words stands for itself. `names` are the words of
/// each artist's name.
fn plain_title(weights: &Weights, title: &str, names: &[Vec<String>]) -> String {
    let written = without_features(title)
        .to_lowercase()
        .replace(" ft. ", " feat ")
        .replace(" - ", "|")
        .replace(" – ", "|")
        .replace(" — ", "|")
        .replace("//", "|")
        .replace(':', "|");
    let mut kept: Vec<String> = Vec::new();
    // Each part with whether a bracket opened it.
    let mut parts = Vec::new();
    let (mut from, mut bracketed) = (0, false);
    for (at, mark) in written.match_indices(['(', ')', '[', ']', '{', '}', '|']) {
        parts.push((&written[from..at], bracketed));
        from = at + mark.len();
        bracketed = matches!(mark, "(" | "[" | "{");
    }
    parts.push((&written[from..], bracketed));
    for (part, bracketed) in parts {
        let mut said = words(part);
        let feature = said
            .iter()
            .position(|word| word == "feat" || word == "featuring");
        if let Some(at) = feature.filter(|&at| at > 0 || !kept.is_empty()) {
            said.truncate(at);
        }
        if !bracketed && kept.is_empty() && only_names(&said, names) {
            continue;
        }
        kept.extend(without_noise(weights, said, bracketed || !kept.is_empty()));
    }
    let spaced = format!(" {} ", kept.join(" ")).replace(" original mix ", " ");
    match spaced.trim() {
        "" => title.trim().to_lowercase(),
        told => told.to_owned(),
    }
}

/// Whether `said` is nothing but artists' whole names.
fn only_names(said: &[String], names: &[Vec<String>]) -> bool {
    let mut rest = said;
    while let Some(word) = rest.first() {
        let name = names
            .iter()
            .filter(|name| !name.is_empty() && rest.starts_with(name))
            .map(Vec::len)
            .max();
        let joins = matches!(word.as_str(), "and" | "x" | "vs" | "feat");
        match name.or(joins.then_some(1)) {
            Some(length) => rest = &rest[length..],
            None => return false,
        }
    }
    true
}

/// The words of one part of a title without the upload's noise: a part that is
/// all noise where it is a `tag`, and else the noise at its ends, one word of it
/// only if it says nothing on its own. A year beside "remaster" is noise too.
fn without_noise(weights: &Weights, said: Vec<String>, tag: bool) -> Vec<String> {
    let remaster = |word: Option<&String>| word.is_some_and(|w| w.starts_with("remaster"));
    let noisy: Vec<bool> = said
        .iter()
        .enumerate()
        .map(|(at, word)| {
            let year = word.len() == 4
                && (word.starts_with("19") || word.starts_with("20"))
                && word.bytes().all(|b| b.is_ascii_digit());
            let before = at.checked_sub(1).and_then(|at| said.get(at));
            weights.noise.contains(&word.as_str())
                || (year && (remaster(before) || remaster(said.get(at + 1))))
        })
        .collect();
    let lone = |word: &String| weights.lone_noise.contains(&word.as_str());
    let leading = noisy.iter().take_while(|&&noise| noise).count();
    if leading == said.len() {
        let drop = tag || said.iter().all(lone);
        return if drop { Vec::new() } else { said };
    }
    let trailing = noisy.iter().rev().take_while(|&&noise| noise).count();
    let cut = |run: usize, at: usize| match run {
        0 => 0,
        1 if !lone(&said[at]) => 0,
        run => run,
    };
    let from = cut(leading, 0);
    let to = said.len() - cut(trailing, said.len() - 1);
    said[from..to].to_vec()
}

/// The candidate to play instead of `wanted`, with the scores to keep: the best
/// few that survive the cuts, each lifted by how much it is played. Official
/// audio ranks ahead by its weight; the search's order decides between equals.
pub fn best<'a>(
    weights: &Weights,
    wanted: &Track,
    explicit: Option<bool>,
    found: &'a [SongHit],
) -> Option<(&'a SongHit, MatchScores)> {
    let mut pool: Vec<(&SongHit, MatchScores)> = found
        .iter()
        .filter_map(|hit| Some((hit, score(weights, wanted, explicit, hit)?)))
        .collect();
    let rank = |(hit, scores): &(&SongHit, MatchScores)| {
        let official = if hit.verified {
            weights.official_audio
        } else {
            0.0
        };
        scores.overall + official
    };
    // A stable sort: the search's own order settles what is left.
    pool.sort_by(|a, b| rank(b).total_cmp(&rank(a)));
    pool.truncate(weights.pool);
    let plays = pool.iter().filter_map(|(hit, _)| hit.plays);
    let (least, most) = (plays.clone().min(), plays.max());
    for (hit, scores) in &mut pool {
        if let (Some(plays), Some(least), Some(most)) = (hit.plays, least, most)
            && most > least
        {
            let share = (plays - least) as f64 / (most - least) as f64;
            scores.overall = (scores.overall + share * weights.view_bonus).min(100.0);
        }
    }
    pool.into_iter().reduce(|best, next| {
        if rank(&next) > rank(&best) {
            next
        } else {
            best
        }
    })
}

/// How alike the artists are: all of them taken together, or the first one and
/// the others one by one, whichever says more.
fn artist_score(wanted: &[String], found: &[String]) -> f64 {
    let best = |name: &String| {
        let name = key(name);
        let each = found.iter().map(|other| ratio(&name, &key(other)));
        each.fold(0.0, f64::max)
    };
    let Some(first) = wanted.first() else {
        return 0.0;
    };
    let all = wanted.iter().map(best).sum::<f64>() / wanted.len() as f64;
    let together = ratio(&key(&wanted.join(" ")), &key(&found.join(" ")));
    together.max((best(first) + all) / 2.0)
}

/// How alike the titles are, less what a version the Spotify title does not
/// name costs. Never below 0.
fn title_score(weights: &Weights, wanted: &str, found: &str) -> f64 {
    let (wanted, found) = (without_features(wanted), without_features(found));
    let mut score = ratio(&key(&wanted), &key(&found));
    let spaced = |title: &str| format!(" {} ", words(title).join(" "));
    let (named, offered) = (spaced(&wanted), spaced(&found));
    for (version, penalty) in weights.versions {
        let version = format!(" {version} ");
        if offered.contains(&version) && !named.contains(&version) {
            score -= penalty;
        }
    }
    score.max(0.0)
}

/// A title without its "(feat. …)" part: the artists are scored on their own.
fn without_features(title: &str) -> String {
    let features = |part: &str| {
        let first = words(part).into_iter().next().unwrap_or_default();
        matches!(first.as_str(), "feat" | "ft" | "featuring")
    };
    let mut kept = String::new();
    let mut rest = title;
    while let Some(open) = rest.find(['(', '[']) {
        let Some(length) = rest[open..].find([')', ']']) else {
            break;
        };
        let close = open + length;
        kept.push_str(&rest[..open]);
        if !features(&rest[open + 1..close]) {
            kept.push_str(&rest[open..=close]);
        }
        rest = &rest[close + 1..];
    }
    kept.push_str(rest);
    kept
}

/// The words of `text`, lower case, without accents and punctuation.
pub fn words(text: &str) -> Vec<String> {
    let plain: String = text
        .chars()
        .flat_map(char::to_lowercase)
        // "Don't" is one word.
        .filter(|c| !matches!(c, '\'' | '’'))
        .map(plain_letter)
        .collect();
    plain
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The letter without its accent, for the accents that are written both ways.
fn plain_letter(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

/// What two texts are compared as: their words in order of the alphabet. A text
/// without any, such as "?!", stands for itself.
fn key(text: &str) -> String {
    let mut words = words(text);
    if words.is_empty() {
        return text.trim().to_lowercase();
    }
    words.sort_unstable();
    words.join(" ")
}

/// The fuzzy ratio of spotDL's matcher, from 0 to 100: twice the longest common
/// subsequence over both lengths.
fn ratio(a: &str, b: &str) -> f64 {
    let b: Vec<char> = b.chars().collect();
    let mut row = vec![0_usize; b.len() + 1];
    let mut length = 0;
    for x in a.chars() {
        length += 1;
        let mut diagonal = 0;
        for (at, &y) in b.iter().enumerate() {
            let above = row[at + 1];
            row[at + 1] = if x == y {
                diagonal + 1
            } else {
                above.max(row[at])
            };
            diagonal = above;
        }
    }
    let total = length + b.len();
    if total == 0 {
        return 0.0;
    }
    200.0 * row[b.len()] as f64 / total as f64
}

/// The title score before any penalty.
#[cfg(test)]
fn ratio_of(wanted: &str, found: &str) -> f64 {
    ratio(&key(wanted), &key(found))
}

#[cfg(test)]
#[path = "score_tests.rs"]
mod tests;
