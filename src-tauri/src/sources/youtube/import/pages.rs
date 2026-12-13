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
mod tests {
    use serde_json::json;

    use super::*;

    const LIKED: &str = include_str!("../fixtures/import_liked.json");
    const LIKED_NEXT: &str = include_str!("../fixtures/import_liked_next.json");
    const SHELF: &str = include_str!("../fixtures/import_playlist.json");
    const SHELF_NEXT: &str = include_str!("../fixtures/import_playlist_next.json");
    const EMPTY: &str = include_str!("../fixtures/import_playlist_empty.json");
    const LIBRARY: &str = include_str!("../fixtures/import_library.json");
    const LIBRARY_NEXT: &str = include_str!("../fixtures/import_library_next.json");
    const UNKNOWN: &str = include_str!("../fixtures/unknown_page.json");
    const DELETED: &str = include_str!("../fixtures/import_playlist_deleted.json");

    fn value(fixture: &str) -> Value {
        serde_json::from_str(fixture).unwrap()
    }

    /// Each entry's title, or the video of one that cannot be played.
    fn named(page: &SongPage) -> Vec<&str> {
        page.entries
            .iter()
            .map(|entry| match entry {
                YoutubeEntry::Song(track) => track.title.as_str(),
                YoutubeEntry::Unavailable(video) => video.as_str(),
            })
            .collect()
    }

    fn ids(page: &ListPage) -> Vec<&str> {
        page.playlists
            .iter()
            .map(|playlist| playlist.youtube_id.as_str())
            .collect()
    }

    #[test]
    fn a_first_page_in_two_columns_is_read() {
        let page = songs(&value(LIKED), false, true).unwrap();

        // The episode and the deleted song with no video are left out; the
        // greyed ones are named by their video.
        assert_eq!(
            named(&page),
            [
                "Paper Lanterns",
                "goneVideo01",
                "Harbor Session",
                "goneVideo02"
            ]
        );
        let YoutubeEntry::Song(first) = &page.entries[0] else {
            panic!("a song");
        };
        assert_eq!(first.artists, ["Ada Brook", "The Tin Owls"]);
        assert_eq!(first.album.as_deref(), Some("Night Market"));
        assert_eq!(first.duration_ms, 194_000);
        assert_eq!(
            first.artwork_url.as_deref(),
            Some("https://i.ytimg.com/vi/fake-1/w120-h120")
        );
        assert_eq!(
            first.sources,
            [SourceRef {
                kind: SourceKind::YouTube,
                id: "likeVideo01".to_owned(),
            }]
        );
        assert_eq!(
            first.id,
            Uuid::new_v5(&Uuid::NAMESPACE_URL, b"youtube:likeVideo01")
        );
        // A video names its channel, and may show no length.
        let YoutubeEntry::Song(video) = &page.entries[2] else {
            panic!("a song");
        };
        assert_eq!(video.artists, ["Nils Harbor"]);
        assert_eq!((video.album.clone(), video.duration_ms), (None, 0));
        assert_eq!(
            page.next,
            Some(Continuation::Body("fake-liked-page-2".to_owned()))
        );
    }

    #[test]
    fn the_account_a_page_was_made_for_is_told_apart_by_a_digest() {
        let made_for = |id: &str| json!({ "responseContext": { "mainAppWebResponseContext": { "datasyncId": id } } });

        let first = owner(&made_for("one||")).unwrap();

        assert_eq!(first.len(), 40);
        assert!(!first.contains("one"));
        assert_eq!(owner(&made_for("one||")), Some(first.clone()));
        assert_ne!(owner(&made_for("two||")), Some(first));
        assert_eq!(owner(&made_for("")), None);
        assert_eq!(owner(&value(LIKED)), None);
    }

    #[test]
    fn a_further_page_of_the_newer_kind_is_read() {
        let page = songs(&value(LIKED_NEXT), true, true).unwrap();

        assert_eq!(named(&page), ["Salt Road"]);
        assert_eq!(page.next, None);
    }

    #[test]
    fn a_first_page_in_one_column_goes_on_in_the_older_way() {
        let page = songs(&value(SHELF), false, false).unwrap();

        // The suggestions under the playlist are not its songs.
        assert_eq!(named(&page), ["Long Tide"]);
        assert_eq!(
            page.next,
            Some(Continuation::Address("fake%3D%3Dpage-2".to_owned()))
        );
    }

    #[test]
    fn a_further_page_of_the_older_kind_is_read() {
        let page = songs(&value(SHELF_NEXT), true, false).unwrap();

        assert_eq!(named(&page), ["Low Sun"]);
        assert_eq!(page.next, None);
    }

    #[test]
    fn an_empty_playlist_is_an_empty_page() {
        let page = songs(&value(EMPTY), false, false).unwrap();

        assert_eq!((page.entries.len(), page.next), (0, None));
    }

    #[test]
    fn only_the_liked_songs_may_say_in_words_that_there_are_none() {
        let message = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
            { "tabRenderer": { "content": { "sectionListRenderer": { "contents": [
                { "itemSectionRenderer": { "contents": [{ "messageRenderer": {} }] } }
            ] } } } }
        ] } } });

        assert_eq!(songs(&message, false, true).unwrap().entries, []);
        assert_eq!(songs(&message, false, false), None);
    }

    #[test]
    fn a_page_of_an_unknown_shape_is_not_an_empty_one() {
        let rows = |items: Value| {
            json!({ "contents": { "twoColumnBrowseResultsRenderer": { "secondaryContents": {
                "sectionListRenderer": { "contents": [
                    { "musicPlaylistShelfRenderer": { "contents": items } }
                ] }
            } } } })
        };
        for reply in [
            value(UNKNOWN),
            json!({}),
            // A first page where a further one was asked for, and the other way.
            value(LIKED_NEXT),
            rows(json!({})),
            // Rows, but not one that can be told.
            rows(json!([{ "somethingNew": {} }])),
            rows(json!([{ "musicResponsiveListItemRenderer": {} }])),
            // A way on Lumen does not know would cut the list short.
            rows(json!([{ "continuationItemRenderer": {} }])),
        ] {
            assert_eq!(songs(&reply, false, true), None, "{reply}");
        }
        assert_eq!(songs(&value(LIKED), true, true), None);
        assert_eq!(playlists(&value(UNKNOWN), false), None);
        assert_eq!(playlists(&value(LIBRARY), true), None);
        assert_eq!(playlists(&json!({}), false), None);
    }

    /// A first page holding `items`.
    fn page_of(items: &[Value]) -> Value {
        json!({ "contents": { "twoColumnBrowseResultsRenderer": { "secondaryContents": {
            "sectionListRenderer": { "contents": [
                { "musicPlaylistShelfRenderer": { "contents": items } }
            ] }
        } } } })
    }

    fn column(text: &str) -> Value {
        json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
            { "text": text }
        ] } } })
    }

    fn song_row(video: &str) -> Value {
        json!({ "musicResponsiveListItemRenderer": {
            "playlistItemData": { "videoId": video },
            "flexColumns": [column(video), column("Someone")]
        } })
    }

    fn greyed_row() -> Value {
        json!({ "musicResponsiveListItemRenderer": {
            "musicItemRendererDisplayPolicy": GREYED,
            "flexColumns": [column("Taken down")]
        } })
    }

    #[test]
    fn rows_with_a_title_and_nothing_to_follow_are_deleted_songs() {
        for liked in [true, false] {
            let page = songs(&value(DELETED), false, liked).unwrap();

            // The one that can still be taken off the list names its video there.
            assert_eq!(named(&page), ["goneVideo09"]);
        }
    }

    #[test]
    fn a_row_that_leads_somewhere_is_not_a_deleted_song() {
        // As if the video's id had moved: the row still has a way to be played
        // or followed.
        for (key, kept) in [
            (
                "overlay",
                json!({ "musicItemThumbnailOverlayRenderer": { "content": {
                    "musicPlayButtonRenderer": {}
                } } }),
            ),
            ("navigationEndpoint", json!({ "somethingNew": {} })),
            ("onTap", json!({ "watchEndpoint": {} })),
            ("onTap", json!({ "watchPlaylistEndpoint": {} })),
            ("onTap", json!({ "browseEndpoint": {} })),
            (
                "playlistItemData",
                json!({ "entity": { "videoId": "movedVideo1" } }),
            ),
            ("itemData", json!({ "videoId": "movedVideo1" })),
            (
                "menu",
                json!({ "queueTarget": { "videoId": "movedVideo1" } }),
            ),
            (
                "menu",
                json!({ "navigationEndpoint": { "watchEndpoint": {} } }),
            ),
            (
                "menu",
                json!({ "serviceEndpoint": { "queueAddEndpoint": {} } }),
            ),
        ] {
            let mut row = json!({ "musicResponsiveListItemRenderer": {
                "flexColumns": [column("A song"), column("Someone")]
            } });
            row["musicResponsiveListItemRenderer"][key] = kept;
            let reply = page_of(&[row]);

            assert_eq!(songs(&reply, false, true), None, "{reply}");
        }
        // Without a title it cannot be told what it is.
        let blank = json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [column("  ")]
        } });
        assert_eq!(songs(&page_of(&[blank]), false, true), None);
    }

    #[test]
    fn a_page_with_more_unknown_rows_than_songs_is_not_taken() {
        let new = || json!({ "somethingNew": {} });
        let taken = |items: &[Value]| songs(&page_of(items), false, false).is_some();

        assert!(!taken(&[greyed_row(), new()]));
        assert!(!taken(&[song_row("songVideo01"), new(), new()]));
        let even = [
            song_row("songVideo01"),
            song_row("songVideo02"),
            new(),
            new(),
        ];
        assert!(taken(&even));
        // Songs that are gone are rows Lumen knows.
        assert!(taken(&[greyed_row(), greyed_row()]));
    }

    #[test]
    fn a_song_without_an_artist_is_kept() {
        let row = json!({ "musicResponsiveListItemRenderer": {
            "playlistItemData": { "videoId": "loneVideo01" },
            "overlay": { "musicItemThumbnailOverlayRenderer": { "content": {
                "musicPlayButtonRenderer": {}
            } } },
            "flexColumns": [column("Field tape")]
        } });

        let page = songs(&page_of(&[row]), false, false).unwrap();

        let [YoutubeEntry::Song(track)] = page.entries.as_slice() else {
            panic!("a song: {:?}", page.entries);
        };
        assert_eq!(track.title, "Field tape");
        assert!(track.artists.is_empty());
    }

    #[test]
    fn a_row_with_no_artist_and_no_play_button_is_not_a_song() {
        let notice = json!({ "musicResponsiveListItemRenderer": {
            "playlistItemData": { "videoId": "goneVideo10" },
            "flexColumns": [column("Song deleted")]
        } });

        let page = songs(&page_of(&[notice]), false, true).unwrap();

        let [YoutubeEntry::Unavailable(video)] = page.entries.as_slice() else {
            panic!("a gone song: {:?}", page.entries);
        };
        assert_eq!(video, "goneVideo10");
    }

    #[test]
    fn a_length_is_read_wherever_the_row_shows_it() {
        let length = |fixed: Value, columns: Vec<Value>| {
            let row = json!({ "musicResponsiveListItemRenderer": {
                "playlistItemData": { "videoId": "songVideo01" },
                "fixedColumns": [
                    { "musicResponsiveListItemFixedColumnRenderer": { "text": fixed } }
                ],
                "flexColumns": columns
            } });
            let page = songs(&page_of(&[row]), false, false).unwrap();
            let [YoutubeEntry::Song(track)] = page.entries.as_slice() else {
                panic!("a song");
            };
            track.duration_ms
        };
        let plain = || vec![column("1:00"), column("2:00")];

        assert_eq!(length(json!({ "simpleText": "3:14" }), plain()), 194_000);
        let runs = json!({ "runs": [{ "text": "3:15" }] });
        assert_eq!(length(runs, plain()), 195_000);
        // A shared playlist shows who added a song, and its length after that.
        let shared = vec![
            column("1:00"),
            column("2:00"),
            column("Added"),
            column("4:05"),
        ];
        assert_eq!(length(Value::Null, shared), 245_000);
        // Neither a title nor an artist is taken for a length.
        assert_eq!(length(Value::Null, plain()), 0);
    }

    #[test]
    fn the_library_gives_its_playlists_without_the_built_in_ones() {
        let page = playlists(&value(LIBRARY), false).unwrap();

        assert_eq!(ids(&page), ["PLfakeRoad", "PLfakeRain"]);
        assert_eq!(page.playlists[0].name, "Road songs");
        assert_eq!(
            page.playlists[0].cover_url.as_deref(),
            Some("https://yt3.ggpht.com/fake-road=s576")
        );
        // A picture from elsewhere is not kept.
        assert_eq!(page.playlists[1].cover_url, None);
        assert_eq!(
            page.next,
            Some(Continuation::Address("fake-grid-page-2".to_owned()))
        );
    }

    #[test]
    fn further_pages_of_the_library_come_in_both_kinds() {
        let old = playlists(&value(LIBRARY_NEXT), true).unwrap();
        assert_eq!(ids(&old), ["PLfakeLate"]);
        assert_eq!(old.next, None);

        let tile =
            value(LIBRARY_NEXT)["continuationContents"]["gridContinuation"]["items"][0].clone();
        let new = json!({ "onResponseReceivedActions": [{ "appendContinuationItemsAction": {
            "continuationItems": [tile, { "continuationItemRenderer": {
                "continuationEndpoint": { "continuationCommand": { "token": "more" } }
            } }]
        } }] });
        let new = playlists(&new, true).unwrap();
        assert_eq!(ids(&new), ["PLfakeLate"]);
        assert_eq!(new.next, Some(Continuation::Body("more".to_owned())));
    }

    #[test]
    fn a_library_with_no_playlists_of_its_own_is_an_empty_page() {
        let mut only_new = value(LIBRARY);
        let grid = &mut only_new["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]
            ["content"]["sectionListRenderer"]["contents"][0]["gridRenderer"];
        grid["items"].as_array_mut().unwrap().truncate(1);
        grid.as_object_mut().unwrap().remove("continuations");

        let page = playlists(&only_new, false).unwrap();

        assert_eq!((page.playlists.len(), page.next), (0, None));
    }

    #[test]
    fn only_a_line_that_counts_songs_is_a_marker() {
        let tile = |runs: &[&str]| {
            let runs: Vec<Value> = runs.iter().map(|text| json!({"text": text})).collect();
            json!({"subtitle": {"runs": runs}})
        };
        for counts in [
            "1 song",
            "12 songs",
            "1 track",
            "40 tracks",
            "86 sange",
            "1 sang",
            "1.234 Titel",
            "1\u{a0}234 titres",
            "12曲",
        ] {
            let line = tile(&["Playlist", " • ", counts]);
            assert!(marker(&line).is_some(), "{counts}");
        }
        // The count may come in runs of its own.
        assert!(marker(&tile(&["Playlist", " • ", "12", " songs"])).is_some());
        for other in [
            // A capped count stays the same as songs come and go.
            "5,000+ songs",
            "100+ songs",
            "50 Cent",
            "1.2M views",
            "2024",
            "1 subscriber",
            "Love Songs",
            "50 Cent's songs",
        ] {
            let line = tile(&["Playlist", " • ", other]);
            assert_eq!(marker(&line), None, "{other}");
        }
    }
}
