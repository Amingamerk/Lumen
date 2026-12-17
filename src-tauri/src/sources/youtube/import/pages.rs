//! Reads the replies an import gets: a page of a playlist's songs (the liked
//! songs are a playlist too) and a page of the library's playlists. The shapes
//! are those ytmusicapi reads.
//!
//! A page of a shape Lumen does not know gives nothing, so that it is never
//! taken for an empty list and written over what was imported before.

use serde_json::Value;
use sha1::{Digest, Sha1};
use uuid::Uuid;

use crate::art::allowed_address;
use crate::catalog::{SourceKind, SourceRef, Track};
use crate::library::{YoutubeEntry, YoutubePlaylist};
use crate::sources::youtube::client::Continuation;
use crate::sources::youtube::search::{
    artwork, duration_ms, is_video_id, linked, runs, text, video_of,
};

/// The built-in lists of the library: Liked Music, which is read by itself, and
/// Episodes for Later and New Episodes, which hold no songs.
const BUILT_IN: [&str; 3] = ["LM", "SE", "RDPN"];
/// What a row holds, anywhere in it, when something can be played from it or it
/// leads to a page.
const WAYS_ON: [&str; 6] = [
    "videoId",
    "watchEndpoint",
    "watchPlaylistEndpoint",
    "browseEndpoint",
    "queueAddEndpoint",
    "musicPlayButtonRenderer",
];
const GREYED: &str = "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT";
const EPISODE: &str = "MUSIC_VIDEO_TYPE_PODCAST_EPISODE";
const EPISODE_PAGE: &str = "MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE";

static NOTHING: Value = Value::Null;

#[derive(Debug, Clone, PartialEq)]
pub struct SongPage {
    /// In the list's order. Episodes are not songs and are not among them.
    pub entries: Vec<YoutubeEntry>,
    pub next: Option<Continuation>,
    /// See [`owner`].
    pub owner: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListPage {
    /// Without the built-in ones.
    pub playlists: Vec<YoutubePlaylist>,
    pub next: Option<Continuation>,
    /// See [`owner`].
    pub owner: Option<String>,
}

/// A digest of the account a reply was made for, if it names one: the same for
/// every sign-in of that account.
pub fn owner(reply: &Value) -> Option<String> {
    let id = reply["responseContext"]["mainAppWebResponseContext"]["datasyncId"]
        .as_str()
        .filter(|id| !id.is_empty())?;
    let digest = Sha1::digest(id.as_bytes());
    Some(
        digest
            .iter()
            .fold(String::new(), |hex, byte| hex + &format!("{byte:02x}")),
    )
}

/// One page of a playlist's songs: the first, or a further one if `continued`.
/// Only the liked songs may say in words that there are none.
pub fn songs(reply: &Value, continued: bool, liked: bool) -> Option<SongPage> {
    let (holder, items) = if continued {
        further(reply, "musicPlaylistShelfContinuation", "contents")?
    } else {
        shelf(reply, liked)?
    };
    let next = next_of(holder, items)?;
    let mut entries = Vec::new();
    let (mut read, mut unknown) = (0_usize, 0_usize);
    for item in items {
        if item["continuationItemRenderer"].is_object() {
            continue;
        }
        match row(item) {
            Row::Song(track) => {
                read += 1;
                entries.push(YoutubeEntry::Song(track));
            }
            Row::Gone(video) => entries.extend(video.map(YoutubeEntry::Unavailable)),
            Row::Episode => {}
            Row::Unknown(video) => {
                unknown += 1;
                entries.extend(video.map(YoutubeEntry::Unavailable));
            }
        }
    }
    // More rows that cannot be told than songs that can is a layout Lumen does
    // not know. Songs that are gone, and episodes, count as neither.
    (unknown <= read).then(|| SongPage {
        entries,
        next,
        owner: owner(reply),
    })
}

/// One page of the library's playlists: the first, or a further one if
/// `continued`.
pub fn playlists(reply: &Value, continued: bool) -> Option<ListPage> {
    let (holder, items) = if continued {
        further(reply, "gridContinuation", "items")?
    } else {
        grid(reply)?
    };
    let next = next_of(holder, items)?;
    let mut playlists = Vec::new();
    let (mut understood, mut unknown) = (false, false);
    // Tiles that lead to no page, as "New playlist" does.
    let mut buttons = 0;
    for item in items {
        if item["continuationItemRenderer"].is_object() {
            continue;
        }
        let tile = &item["musicTwoRowItemRenderer"];
        if !tile.is_object() {
            unknown = true;
            continue;
        }
        let title = &tile["title"]["runs"];
        let page = title[0]["navigationEndpoint"]["browseEndpoint"]["browseId"]
            .as_str()
            .or_else(|| tile["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str());
        let Some(page) = page else {
            if tile["navigationEndpoint"]["createPlaylistEndpoint"].is_object() {
                understood = true;
            } else {
                buttons += 1;
            }
            continue;
        };
        // A page that is not a playlist's, such as a podcast's.
        let Some(id) = page.strip_prefix("VL") else {
            understood = true;
            continue;
        };
        if BUILT_IN.contains(&id) {
            understood = true;
            continue;
        }
        let name: String = title
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(text)
            .collect();
        if name.trim().is_empty() || !is_playlist_id(id) {
            unknown = true;
            continue;
        }
        understood = true;
        playlists.push(YoutubePlaylist {
            youtube_id: id.to_owned(),
            name: name.trim().to_owned(),
            cover_url: cover(tile),
            marker: marker(tile),
        });
    }
    (understood || (!unknown && buttons <= 1)).then(|| ListPage {
        playlists,
        next,
        owner: owner(reply),
    })
}

/// The words YouTube Music writes after a playlist's count of songs, in the
/// language of the session. A line in a language not listed here gives no
/// marker, so its playlist is read again.
const SONG_WORDS: &[&str] = &[
    // English.
    "song",
    "songs",
    "track",
    "tracks",
    // Danish, Norwegian, Swedish and Dutch.
    "sang",
    "sange",
    "sanger",
    "nummer",
    "nummers",
    "numre",
    "låt",
    "låtar",
    // German, French, Spanish, Portuguese, Italian and Polish.
    "Titel",
    "titre",
    "titres",
    "chanson",
    "chansons",
    "morceau",
    "morceaux",
    "canción",
    "canciones",
    "música",
    "músicas",
    "faixa",
    "faixas",
    "brano",
    "brani",
    "utwór",
    "utwory",
    "utworów",
    // Russian.
    "трек",
    "трека",
    "треков",
    "песня",
    "песни",
    "песен",
    "композиция",
    "композиции",
    "композиций",
    // Japanese, Chinese and Korean.
    "曲",
    "首",
    "首歌曲",
    "곡",
];

/// The line under a playlist's name, if it counts its songs, which then change
/// it. Any other line says nothing of them.
fn marker(tile: &Value) -> Option<String> {
    let runs = tile["subtitle"]["runs"].as_array()?;
    let line: String = runs.iter().filter_map(text).collect();
    line.split('•')
        .any(|part| counts_songs(part.trim()))
        .then_some(line)
}

/// Whether `part` is a number followed by a word for songs. A capped count,
/// such as "5,000+", is not: it stays as songs come and go.
fn counts_songs(part: &str) -> bool {
    // Some languages group thousands with a mark or a space.
    let marks = |c: char| c.is_ascii_digit() || c.is_whitespace() || ".,".contains(c);
    SONG_WORDS.iter().any(|word| {
        part.strip_suffix(word).is_some_and(|count| {
            count.starts_with(|c: char| c.is_ascii_digit()) && count.chars().all(marks)
        })
    })
}

/// What holds the way on, and the items, of a further page in either shape.
fn further<'a>(reply: &'a Value, old: &str, items: &str) -> Option<(&'a Value, &'a [Value])> {
    let holder = &reply["continuationContents"][old];
    if holder.is_object() {
        return Some((holder, items_of(&holder[items])?));
    }
    let items =
        reply["onResponseReceivedActions"][0]["appendContinuationItemsAction"]["continuationItems"]
            .as_array()?;
    Some((&NOTHING, items))
}

/// The items of a list, which an empty one leaves out.
fn items_of(items: &Value) -> Option<&[Value]> {
    match items {
        Value::Null => Some(&[]),
        other => other.as_array().map(Vec::as_slice),
    }
}

/// The first page of a playlist's songs: in the right column of two, or in the
/// first tab of one.
fn shelf(reply: &Value, liked: bool) -> Option<(&Value, &[Value])> {
    let contents = &reply["contents"];
    let sections = contents["twoColumnBrowseResultsRenderer"]["secondaryContents"]
        ["sectionListRenderer"]["contents"]
        .as_array()
        .or_else(|| first_tab(contents))?;
    let shelf = sections
        .iter()
        .map(|section| &section["musicPlaylistShelfRenderer"])
        .find(|shelf| shelf.is_object());
    match shelf {
        Some(shelf) => Some((shelf, items_of(&shelf["contents"])?)),
        // The words may as well say that a playlist is gone, so they count as
        // empty only for the liked songs, where nothing is written over.
        None => (liked && says_nothing(sections)).then_some((&NOTHING, &[])),
    }
}

/// The first page of the library's playlists.
fn grid(reply: &Value) -> Option<(&Value, &[Value])> {
    let sections = first_tab(&reply["contents"])?;
    let grid = sections.iter().find_map(|section| {
        let grid = &section["gridRenderer"];
        if grid.is_object() {
            return Some(grid);
        }
        section["itemSectionRenderer"]["contents"]
            .as_array()?
            .iter()
            .map(|item| &item["gridRenderer"])
            .find(|grid| grid.is_object())
    });
    match grid {
        Some(grid) => Some((grid, items_of(&grid["items"])?)),
        None => says_nothing(sections).then_some((&NOTHING, &[])),
    }
}

fn first_tab(contents: &Value) -> Option<&Vec<Value>> {
    contents["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
        ["sectionListRenderer"]["contents"]
        .as_array()
}

/// Whether a page shows a message where its list would be.
fn says_nothing(sections: &[Value]) -> bool {
    sections.iter().any(|section| {
        section["messageRenderer"].is_object()
            || section["itemSectionRenderer"]["contents"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|item| item["messageRenderer"].is_object())
    })
}

/// Where a list goes on: `Some(None)` where it ends, and `None` if it goes on in
/// a way Lumen does not know, as reading it as the end would cut the list short.
fn next_of(holder: &Value, items: &[Value]) -> Option<Option<Continuation>> {
    let named = |token: Option<&str>| token.filter(|token| !token.is_empty()).map(str::to_owned);
    let last = items
        .iter()
        .map(|item| &item["continuationItemRenderer"])
        .find(|item| item.is_object());
    if let Some(item) = last {
        let endpoint = &item["continuationEndpoint"];
        let token = endpoint["continuationCommand"]["token"]
            .as_str()
            .or_else(|| {
                let commands = endpoint["commandExecutorCommand"]["commands"].as_array()?;
                commands
                    .iter()
                    .find_map(|command| command["continuationCommand"]["token"].as_str())
            });
        return named(token).map(|token| Some(Continuation::Body(token)));
    }
    if holder["continuations"].is_null() {
        return Some(None);
    }
    let token = holder["continuations"][0]["nextContinuationData"]["continuation"].as_str();
    named(token).map(|token| Some(Continuation::Address(token)))
}

/// One item of a list of songs.
enum Row {
    Song(Track),
    /// Greyed out or deleted, with its video if the row still names it.
    Gone(Option<String>),
    Episode,
    /// Not one Lumen can read, with its video if it has one.
    Unknown(Option<String>),
}

fn row(item: &Value) -> Row {
    // A podcast's episodes come in rows of their own.
    if item["musicMultiRowListItemRenderer"].is_object() {
        return Row::Episode;
    }
    let row = &item["musicResponsiveListItemRenderer"];
    if !row.is_object() {
        return Row::Unknown(None);
    }
    if is_episode(row) {
        return Row::Episode;
    }
    let video = video_of(row);
    if row["musicItemRendererDisplayPolicy"] == GREYED {
        return Row::Gone(video.or_else(|| removable(row)).map(str::to_owned));
    }
    let Some(video) = video else {
        return if is_deleted(row) {
            Row::Gone(removable(row).map(str::to_owned))
        } else {
            Row::Unknown(None)
        };
    };
    match track(row, video) {
        Some(track) => Row::Song(track),
        // A notice in a gone song's place: it keeps the place of a song the
        // library knows, and does not count against the page.
        None if titled(row) => Row::Gone(Some(video.to_owned())),
        None => Row::Unknown(Some(video.to_owned())),
    }
}

/// A deleted song keeps its title and nothing else: no play button, no video
/// and no link. A row that has any of these, but no video where one is looked
/// for, is a layout Lumen does not know.
fn is_deleted(row: &Value) -> bool {
    titled(row) && !leads_on(row, false)
}

fn titled(row: &Value) -> bool {
    runs(&row["flexColumns"][0])
        .filter_map(text)
        .any(|part| !part.trim().is_empty())
}

/// Whether `value` offers to play something or to go somewhere. A menu's other
/// links, such as one to share, do not count.
fn leads_on(value: &Value, in_menu: bool) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(key, inner)| {
            WAYS_ON.contains(&key.as_str())
                || (!in_menu && key == "navigationEndpoint")
                || leads_on(inner, in_menu || key == "menu")
        }),
        Value::Array(items) => items.iter().any(|item| leads_on(item, in_menu)),
        _ => false,
    }
}

fn is_episode(row: &Value) -> bool {
    let episode = |endpoint: &Value| {
        endpoint["watchEndpoint"]["watchEndpointMusicSupportedConfigs"]["watchEndpointMusicConfig"]
            ["musicVideoType"]
            == EPISODE
    };
    let play = &row["overlay"]["musicItemThumbnailOverlayRenderer"]["content"]["musicPlayButtonRenderer"]
        ["playNavigationEndpoint"];
    let title = &row["flexColumns"][0]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"]
        [0]["navigationEndpoint"];
    episode(play)
        || episode(title)
        || title["browseEndpoint"]["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]
            ["pageType"]
            == EPISODE_PAGE
}

/// The video a gone song's row names only in its menu, to be taken off the list.
fn removable(row: &Value) -> Option<&str> {
    row["menu"]["menuRenderer"]["items"]
        .as_array()?
        .iter()
        .find_map(|item| {
            item["menuServiceItemRenderer"]["serviceEndpoint"]["playlistEditEndpoint"]["actions"][0]
                ["removedVideoId"]
                .as_str()
        })
        .filter(|video| is_video_id(video))
}

/// A song row as a Track, under the id a search gives the same video. `None`
/// without a title, or without both an artist and a play button. A row without a length keeps 0, which reads as unknown.
fn track(row: &Value, video: &str) -> Option<Track> {
    let columns = row["flexColumns"].as_array()?;
    let title: String = runs(columns.first()?).filter_map(text).collect();
    let line = |at: usize| {
        columns
            .get(at)
            .map(|column| runs(column).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let second = line(1);
    let mut artists: Vec<String> = linked(&second, "_ARTIST").map(str::to_owned).collect();
    if artists.is_empty() {
        // A video or an upload names its artist without an artist's page.
        let plain: String = second.iter().filter_map(|&run| text(run)).collect();
        if !plain.trim().is_empty() {
            artists.push(plain.trim().to_owned());
        }
    }
    let playable =
        row["overlay"]["musicItemThumbnailOverlayRenderer"]["content"]["musicPlayButtonRenderer"]
            .is_object();
    // A row with neither an artist nor a play button may be a notice in a
    // gone song's place, whose words must not become a song's title.
    if title.trim().is_empty() || (artists.is_empty() && !playable) {
        return None;
    }
    let album =
        (2..columns.len()).find_map(|at| linked(&line(at), "_ALBUM").next().map(str::to_owned));
    let duration = length(row, columns);
    Some(Track {
        id: Uuid::new_v5(&Uuid::NAMESPACE_URL, format!("youtube:{video}").as_bytes()),
        title,
        artists,
        album,
        duration_ms: duration,
        artwork_url: artwork(row),
        isrc: None,
        sources: vec![SourceRef {
            kind: SourceKind::YouTube,
            id: video.to_owned(),
        }],
    })
}

/// A song's length: in the fixed column, or, as in a shared playlist, in a
/// column after the artist's that links nowhere.
fn length(row: &Value, columns: &[Value]) -> u32 {
    let fixed = &row["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"];
    let clock = |shown: &str| duration_ms(shown.trim());
    fixed["simpleText"]
        .as_str()
        .or_else(|| fixed["runs"][0]["text"].as_str())
        .and_then(clock)
        .or_else(|| {
            columns
                .iter()
                .skip(2)
                .flat_map(runs)
                .filter(|run| run["navigationEndpoint"].is_null())
                .filter_map(text)
                .find_map(clock)
        })
        .unwrap_or(0)
}

/// A playlist's own picture, if it is from a host artwork is fetched from;
/// without one its first song's picture is shown.
fn cover(tile: &Value) -> Option<String> {
    tile["thumbnailRenderer"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"]
        .as_array()
        // The last one is the largest.
        .and_then(|sizes| sizes.last())
        .and_then(|size| size["url"].as_str())
        .filter(|url| allowed_address(url).is_some())
        .map(str::to_owned)
}

fn is_playlist_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(test)]
#[path = "pages_tests.rs"]
mod tests;
