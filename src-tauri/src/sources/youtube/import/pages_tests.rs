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

    let tile = value(LIBRARY_NEXT)["continuationContents"]["gridContinuation"]["items"][0].clone();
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
