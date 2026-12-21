//! The library endpoints against a seeded temporary SQLite library.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use lumen_core::catalog::{SourceKind, SourceRef, Track};
use lumen_core::library::testing::{library_at, song};
use lumen_core::library::{Library, Match, MatchScores};
use lumen_core::secrets::fake::MemoryStore;
use lumen_server::app::router_with;
use lumen_server::auth::{Credential, SecretStoreAuth};
use lumen_server::cover::{CoverArtSource, CoverFuture};
use lumen_server::data::LibraryData;
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

const AUTH: &str = "u=amin&p=sesame&v=1.16.1&c=test";
const ART_URL: &str = "https://i.ytimg.com/vi/abc/hqdefault.jpg";

/// Remembers the address it was asked for.
#[derive(Default)]
struct SpyArt(Mutex<Vec<String>>);

impl CoverArtSource for SpyArt {
    fn cover<'a>(&'a self, id: &'a str, _: Option<u32>) -> CoverFuture<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push(id.to_owned());
            (id == ART_URL).then(|| vec![0xFF, 0xD8, 0xFF, 0xE0])
        })
    }
}

fn track(n: u128, title: &str, artist: &str, album: Option<&str>) -> Track {
    Track {
        title: title.into(),
        artists: vec![artist.into()],
        album: album.map(str::to_owned),
        ..song(n)
    }
}

fn spotify_only(n: u128, title: &str, album: &str) -> Track {
    Track {
        id: Uuid::from_u128(n),
        title: title.into(),
        artists: vec!["Mira Sol".into()],
        album: Some(album.into()),
        duration_ms: 180_000,
        artwork_url: None,
        isrc: None,
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: format!("sp{n}"),
        }],
    }
}

struct Fixture {
    app: Router,
    library: Arc<Library>,
    art: Arc<SpyArt>,
    _dir: tempfile::TempDir,
}

fn uuid(n: u128) -> String {
    Uuid::from_u128(n).to_string()
}

/// Songs 1 and 2 play from YouTube (1 liked, with a picture), song 3 is a
/// Spotify song matched to YouTube, song 4 is Spotify-only. All of them are in
/// the playlist "Mix".
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let (library, _) = library_at(&dir.path().join("lumen.db"));
    let one = Track {
        artwork_url: Some(ART_URL.into()),
        ..track(1, "Aurora", "Mira Sol", Some("Night Drive"))
    };
    let two = track(2, "Borealis", "Mira Sol", Some("Night Drive"));
    let matched = spotify_only(3, "Cirrus", "Dead Air");
    let dead = spotify_only(4, "Unmatched Song", "Ghost Album");
    library.like(&one).unwrap();
    library.like(&matched).unwrap();
    library.like(&dead).unwrap();
    library
        .keep_match(&Match {
            from: SourceRef {
                kind: SourceKind::Spotify,
                id: "sp3".into(),
            },
            to: SourceRef::youtube("matchedvid"),
            scores: MatchScores {
                artist: 100.0,
                title: 100.0,
                duration: 100.0,
                overall: 100.0,
            },
        })
        .unwrap();
    let mix = library.create_playlist("Mix").unwrap();
    for t in [&one, &two, &matched, &dead] {
        library.add_to_playlist(&mix.id, t).unwrap();
    }
    let library = Arc::new(library);
    let auth = SecretStoreAuth::new(Arc::new(MemoryStore::default()));
    auth.save(&Credential {
        username: "amin".into(),
        password: "sesame".into(),
    })
    .unwrap();
    let art = Arc::new(SpyArt::default());
    let app = router_with(
        Arc::new(auth),
        Some(art.clone()),
        Some(Arc::new(LibraryData::new(library.clone()))),
    );
    Fixture {
        app,
        library,
        art,
        _dir: dir,
    }
}

async fn body_of(app: &Router, uri: &str) -> (StatusCode, String) {
    let response = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// The `subsonic-response` of a JSON call.
async fn call(app: &Router, endpoint: &str, query: &str) -> Value {
    let (status, body) = body_of(app, &format!("/rest/{endpoint}?{AUTH}&f=json&{query}")).await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_str::<Value>(&body).unwrap()["subsonic-response"].clone()
}

fn ok(response: &Value) -> &Value {
    assert_eq!(response["status"], "ok", "{response}");
    response
}

fn titles(songs: &Value) -> Vec<String> {
    songs
        .as_array()
        .map(|list| {
            list.iter()
                .map(|song| song["title"].as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn every_endpoint_answers_with_and_without_view_in_json_and_xml() {
    let fx = fixture();
    let playlist = fx.library.playlists().unwrap()[0].id.clone();
    let calls = [
        ("getMusicFolders", String::new()),
        ("getIndexes", String::new()),
        ("getArtists", String::new()),
        ("getAlbumList2", "type=alphabeticalByName".into()),
        ("getSong", format!("id={}", uuid(1))),
        ("getStarred2", String::new()),
        ("getPlaylists", String::new()),
        ("getPlaylist", format!("id={playlist}")),
        ("search3", "query=aur".into()),
        ("getRandomSongs", "size=5".into()),
        ("scrobble", format!("id={}&submission=false", uuid(1))),
        ("star", format!("id={}", uuid(2))),
        ("unstar", format!("id={}", uuid(2))),
    ];
    for (name, query) in calls {
        for suffix in ["", ".view"] {
            let uri = format!("/rest/{name}{suffix}?{AUTH}&{query}");
            let (status, xml) = body_of(&fx.app, &format!("{uri}&f=json")).await;
            assert_eq!(status, StatusCode::OK, "{name}");
            let json: Value = serde_json::from_str(&xml).unwrap();
            assert_eq!(json["subsonic-response"]["status"], "ok", "{name}{suffix}");
            let (_, xml) = body_of(&fx.app, &uri).await;
            assert!(xml.starts_with("<?xml"), "{name}{suffix}");
            assert!(xml.contains("status=\"ok\""), "{name}{suffix}: {xml}");
        }
    }
    let (_, jsonp) = body_of(
        &fx.app,
        &format!("/rest/getArtists?{AUTH}&f=jsonp&callback=cb"),
    )
    .await;
    assert!(jsonp.starts_with("cb({\"subsonic-response\""));
}

#[tokio::test]
async fn browsing_walks_from_artist_to_album_to_song() {
    let fx = fixture();
    let artists = call(&fx.app, "getArtists", "").await;
    let index = &ok(&artists)["artists"]["index"];
    assert_eq!(index[0]["name"], "M");
    let artist = &index[0]["artist"][0];
    assert_eq!(artist["name"], "Mira Sol");

    let detail = call(
        &fx.app,
        "getArtist",
        &format!("id={}", artist["id"].as_str().unwrap()),
    )
    .await;
    let albums = &ok(&detail)["artist"]["album"];
    let names: Vec<_> = albums
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Dead Air", "Night Drive"]);

    let album = call(
        &fx.app,
        "getAlbum",
        &format!("id={}", albums[1]["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(titles(&ok(&album)["album"]["song"]), ["Aurora", "Borealis"]);

    let song = call(&fx.app, "getSong", &format!("id={}", uuid(3))).await;
    assert_eq!(ok(&song)["song"]["title"], "Cirrus");
    let missing = call(&fx.app, "getSong", &format!("id={}", uuid(99))).await;
    assert_eq!(missing["error"]["code"], 70);
}

#[tokio::test]
async fn unmatched_spotify_tracks_are_left_out_of_every_listing() {
    let fx = fixture();
    let playlist = fx.library.playlists().unwrap()[0].id.clone();

    let list = call(&fx.app, "getPlaylist", &format!("id={playlist}")).await;
    assert_eq!(
        titles(&ok(&list)["playlist"]["entry"]),
        ["Aurora", "Borealis", "Cirrus"]
    );
    assert_eq!(list["playlist"]["songCount"], 3);

    let starred = call(&fx.app, "getStarred2", "").await;
    assert_eq!(
        titles(&ok(&starred)["starred2"]["song"]),
        ["Cirrus", "Aurora"]
    );

    let found = call(&fx.app, "search3", "query=Unmatched").await;
    assert!(
        ok(&found)["searchResult3"]["song"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let all = call(&fx.app, "search3", "query=").await;
    assert_eq!(titles(&all["searchResult3"]["song"]).len(), 3);

    let random = call(&fx.app, "getRandomSongs", "size=50").await;
    assert!(!titles(&ok(&random)["randomSongs"]["song"]).contains(&"Unmatched Song".to_owned()));

    let album = call(&fx.app, "getAlbumList2", "type=random&size=50").await;
    let ids: Vec<_> = ok(&album)["albumList2"]["album"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_owned())
        .collect();
    assert!(!ids.contains(&"Ghost Album".to_owned()), "{ids:?}");
    assert!(ids.contains(&"Dead Air".to_owned()), "{ids:?}");

    let dead = call(&fx.app, "getSong", &format!("id={}", uuid(4))).await;
    assert_eq!(dead["error"]["code"], 70);
}

#[tokio::test]
async fn a_match_made_later_makes_the_song_appear() {
    let fx = fixture();
    fx.library
        .keep_match(&Match {
            from: SourceRef {
                kind: SourceKind::Spotify,
                id: "sp4".into(),
            },
            to: SourceRef::soundcloud("77"),
            scores: MatchScores {
                artist: 100.0,
                title: 100.0,
                duration: 100.0,
                overall: 100.0,
            },
        })
        .unwrap();
    let song = call(&fx.app, "getSong", &format!("id={}", uuid(4))).await;
    assert_eq!(ok(&song)["song"]["title"], "Unmatched Song");
}

#[tokio::test]
async fn search_matches_title_album_and_artist_words() {
    let fx = fixture();
    let by_title = call(&fx.app, "search3", "query=boreal").await;
    assert_eq!(
        titles(&ok(&by_title)["searchResult3"]["song"]),
        ["Borealis"]
    );
    let by_words = call(&fx.app, "search3", "query=night%20mira").await;
    assert_eq!(titles(&by_words["searchResult3"]["song"]).len(), 2);
    assert_eq!(by_words["searchResult3"]["album"][0]["name"], "Night Drive");
    let paged = call(&fx.app, "search3", "query=&songCount=1&songOffset=1").await;
    assert_eq!(titles(&paged["searchResult3"]["song"]).len(), 1);
}

#[tokio::test]
async fn starring_likes_and_unlikes_songs() {
    let fx = fixture();
    ok(&call(&fx.app, "star", &format!("id={}", uuid(2))).await);
    let starred = call(&fx.app, "getStarred2", "").await;
    assert_eq!(
        titles(&starred["starred2"]["song"]),
        ["Cirrus", "Aurora", "Borealis"]
    );
    assert_eq!(fx.library.liked_count().unwrap(), 4);

    ok(&call(&fx.app, "unstar", &format!("id={}", uuid(2))).await);
    assert_eq!(fx.library.liked_count().unwrap(), 3);
    let none = call(&fx.app, "star", "").await;
    assert_eq!(none["error"]["code"], 10);
    let unknown = call(&fx.app, "star", &format!("id={}", uuid(99))).await;
    assert_eq!(unknown["error"]["code"], 70);
}

#[tokio::test]
async fn playlists_can_be_created_changed_and_deleted() {
    let fx = fixture();
    let made = call(
        &fx.app,
        "createPlaylist",
        &format!("name=Run&songId={}&songId={}", uuid(1), uuid(2)),
    )
    .await;
    let id = ok(&made)["playlist"]["id"].as_str().unwrap().to_owned();
    assert_eq!(titles(&made["playlist"]["entry"]), ["Aurora", "Borealis"]);

    let list = call(&fx.app, "getPlaylists", "").await;
    let names: Vec<_> = ok(&list)["playlists"]["playlist"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["Mix", "Run"]);

    ok(&call(
        &fx.app,
        "updatePlaylist",
        &format!(
            "playlistId={id}&name=Tempo&songIndexToRemove=0&songIdToAdd={}",
            uuid(3)
        ),
    )
    .await);
    let after = call(&fx.app, "getPlaylist", &format!("id={id}")).await;
    assert_eq!(after["playlist"]["name"], "Tempo");
    assert_eq!(titles(&after["playlist"]["entry"]), ["Borealis", "Cirrus"]);

    ok(&call(&fx.app, "deletePlaylist", &format!("id={id}")).await);
    let gone = call(&fx.app, "getPlaylist", &format!("id={id}")).await;
    assert_eq!(gone["error"]["code"], 70);
    let nameless = call(&fx.app, "createPlaylist", "").await;
    assert_eq!(nameless["error"]["code"], 10);
}

#[tokio::test]
async fn removing_by_index_counts_only_the_songs_shown() {
    let fx = fixture();
    // Mix holds Aurora, Borealis, Cirrus and the hidden Unmatched Song; the
    // Spotify-only song goes first so shown index 0 is not position 0.
    let first = call(
        &fx.app,
        "createPlaylist",
        &format!("name=Mixed&songId={}", uuid(1)),
    )
    .await;
    let id = first["playlist"]["id"].as_str().unwrap().to_owned();
    fx.library
        .add_to_playlist(&id, &spotify_only(4, "Unmatched Song", "Ghost Album"))
        .unwrap();
    fx.library.add_to_playlist(&id, &song(2)).unwrap();
    ok(&call(
        &fx.app,
        "updatePlaylist",
        &format!("playlistId={id}&songIndexToRemove=1"),
    )
    .await);
    let entries = fx.library.playlist_track_ids(&id).unwrap();
    assert_eq!(entries, [Uuid::from_u128(1), Uuid::from_u128(4)]);
}

#[tokio::test]
async fn scrobble_records_a_play_only_when_submitted() {
    let fx = fixture();
    ok(&call(
        &fx.app,
        "scrobble",
        &format!("id={}&submission=false", uuid(1)),
    )
    .await);
    assert!(fx.library.plays().is_empty());

    ok(&call(
        &fx.app,
        "scrobble",
        &format!("id={}&time=1700000000000", uuid(1)),
    )
    .await);
    ok(&call(
        &fx.app,
        "scrobble",
        &format!("id={}&submission=true", uuid(2)),
    )
    .await);
    let plays = fx.library.plays();
    assert_eq!(plays.len(), 2);
    assert_eq!(plays[0].track_id, Uuid::from_u128(1));
    assert_eq!(plays[0].started_at_ms, 1_700_000_000_000);
    assert_eq!(plays[0].end_reason.as_deref(), Some("finished"));
    let unknown = call(&fx.app, "scrobble", &format!("id={}", uuid(99))).await;
    assert_eq!(unknown["error"]["code"], 70);
}

#[tokio::test]
async fn cover_art_resolves_library_ids_to_their_picture_address() {
    let fx = fixture();
    let (status, _) = body_of(&fx.app, &format!("/rest/getCoverArt?{AUTH}&id={}", uuid(1))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fx.art.0.lock().unwrap().last().unwrap(), ART_URL);

    let albums = call(&fx.app, "getAlbumList2", "type=alphabeticalByName").await;
    let night = albums["albumList2"]["album"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "Night Drive")
        .unwrap();
    let album = night["coverArt"].as_str().unwrap().to_owned();
    assert!(album.starts_with("al-"));
    let response = fx
        .app
        .clone()
        .oneshot(
            Request::get(format!("/rest/getCoverArt?{AUTH}&id={album}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"],
        "image/jpeg",
        "an album takes the picture of a song of it"
    );
    assert_eq!(fx.art.0.lock().unwrap().last().unwrap(), ART_URL);

    let playlist = fx.library.playlists().unwrap()[0].id.clone();
    let (_, body) = body_of(
        &fx.app,
        &format!("/rest/getCoverArt?{AUTH}&id=pl-{playlist}&f=json"),
    )
    .await;
    assert!(!body.contains("\"error\""), "{body}");

    // A song without a picture is a miss, and what is not a library id goes on
    // to the art cache as it came, to be checked there.
    let (_, miss) = body_of(
        &fx.app,
        &format!("/rest/getCoverArt?{AUTH}&id={}&f=json", uuid(2)),
    )
    .await;
    assert!(miss.contains("\"code\":70"));
    let (_, raw) = body_of(
        &fx.app,
        &format!("/rest/getCoverArt?{AUTH}&id=nothing&f=json"),
    )
    .await;
    assert!(raw.contains("\"code\":70"));
    assert_eq!(fx.art.0.lock().unwrap().last().unwrap(), "nothing");
}

#[tokio::test]
async fn the_library_endpoints_need_a_login() {
    let fx = fixture();
    let (_, body) = body_of(
        &fx.app,
        "/rest/getArtists?u=amin&p=wrong&v=1.16.1&c=t&f=json",
    )
    .await;
    assert!(body.contains("\"code\":40"));
}

#[tokio::test]
async fn a_bad_id_changes_nothing() {
    let fx = fixture();
    let mix = fx.library.playlists().unwrap()[0].id.clone();
    let before = fx.library.playlist_track_ids(&mix).unwrap();
    let liked = fx.library.liked_count().unwrap();

    let replaced = call(
        &fx.app,
        "createPlaylist",
        &format!(
            "playlistId={mix}&name=Wiped&songId={}&songId={}",
            uuid(1),
            uuid(99)
        ),
    )
    .await;
    assert_eq!(replaced["error"]["code"], 70);
    let updated = call(
        &fx.app,
        "updatePlaylist",
        &format!(
            "playlistId={mix}&name=Wiped&songIndexToRemove=0&songIdToAdd={}",
            uuid(99)
        ),
    )
    .await;
    assert_eq!(updated["error"]["code"], 70);
    let bad_index = call(
        &fx.app,
        "updatePlaylist",
        &format!("playlistId={mix}&name=Wiped&songIndexToRemove=0&songIndexToRemove=50"),
    )
    .await;
    assert_eq!(bad_index["error"]["code"], 70);
    let starred = call(&fx.app, "star", &format!("id={}&id={}", uuid(2), uuid(99))).await;
    assert_eq!(starred["error"]["code"], 70);

    assert_eq!(fx.library.playlist_track_ids(&mix).unwrap(), before);
    assert_eq!(fx.library.playlists().unwrap()[0].name, "Mix");
    assert_eq!(fx.library.liked_count().unwrap(), liked);
}
