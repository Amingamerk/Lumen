//! The page of an album, artist or playlist: the songs it lists, from one
//! request through the gate, or from what an hour ago asked.

use std::time::Duration;

use serde_json::Value;
use uuid::Uuid;

use super::super::account::Generation;
use super::super::client::{self, Fault};
use super::super::gate::{GateClock, Kind, Verdict};
use super::super::service::{ServiceError, YouTube};
use super::super::session::Session;
use super::super::transport::Transport;
use super::parse::{artwork, duration_ms, is_video_id, linked, runs, text, video_of};
use crate::catalog::{Hit, HitKind, SourceKind, SourceRef, Track};
use crate::secrets::SecretStore;

/// How many pages are kept.
const CAPACITY: usize = 20;
/// How long a page counts, from when it was stored.
const LIFETIME: Duration = Duration::from_secs(3_600);

/// The songs a browse reply lists for `hit`, each once, in its order. `None`
/// for a reply with a layout Lumen does not know. A song that the service greys
/// out is skipped, and so is a row that plays nothing. On an album or playlist
/// a row without a length is skipped too; an artist's page shows none, so its
/// songs keep a length of 0, which reads as unknown.
///
/// An album's rows name no album, so the hit's own is used. A row that links
/// artists of its own, as a compilation's rows do, keeps them; any other row
/// takes the hit's artists. A row is read by
/// where it leads and what it plays, never by its words.
pub(super) fn songs(reply: &Value, hit: &Hit) -> Option<Vec<Track>> {
    let sections = sections(reply)?;
    let shelves: Vec<&Value> = sections
        .iter()
        .filter_map(|section| {
            let shelf = &section["musicShelfRenderer"];
            let shelf = if shelf.is_object() {
                shelf
            } else {
                &section["musicPlaylistShelfRenderer"]
            };
            shelf["contents"].as_array()
        })
        .flatten()
        .collect();
    if shelves.is_empty() {
        // A page that is read and lists no songs, such as an artist with none.
        let page = reply["header"].is_object()
            || reply["contents"]["twoColumnBrowseResultsRenderer"].is_object();
        return page.then(Vec::new);
    }
    let mut found: Vec<Track> = Vec::new();
    for item in shelves {
        let row = &item["musicResponsiveListItemRenderer"];
        if let Some(track) = song(row, hit)
            && !found.iter().any(|known| known.id == track.id)
        {
            found.push(track);
        }
    }
    Some(found)
}

/// The sections of a page: one column holds them in its first tab, two columns
/// hold the songs on the right.
fn sections(reply: &Value) -> Option<&Vec<Value>> {
    let contents = &reply["contents"];
    contents["twoColumnBrowseResultsRenderer"]["secondaryContents"]["sectionListRenderer"]
        ["contents"]
        .as_array()
        .or_else(|| {
            contents["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
                ["sectionListRenderer"]["contents"]
                .as_array()
        })
}

fn song(row: &Value, hit: &Hit) -> Option<Track> {
    if !row.is_object()
        || row["musicItemRendererDisplayPolicy"] == "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT"
    {
        return None;
    }
    let video = video_of(row).filter(|video| is_video_id(video))?;
    let columns = row["flexColumns"].as_array()?;
    let title: String = runs(columns.first()?).filter_map(text).collect();
    let line = |at: usize| -> Vec<&Value> {
        columns
            .get(at)
            .map(|c| runs(c).collect())
            .unwrap_or_default()
    };
    let length = row["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"]
        ["runs"][0]["text"]
        .as_str()
        .and_then(|clock| duration_ms(clock.trim()));
    // An artist's songs shelf shows no lengths at all; 0 stands for unknown.
    let duration = match length {
        Some(length) => length,
        None if hit.kind == HitKind::Artist => 0,
        None => return None,
    };
    let mut artists: Vec<String> = Vec::new();
    let album = if hit.kind == HitKind::Album {
        // A compilation's rows name their own artists, where the album says
        // "Various Artists" or nobody.
        for at in 1..columns.len() {
            artists.extend(linked(&line(at), "_ARTIST").map(str::to_owned));
        }
        if artists.is_empty() {
            artists = hit.by.clone();
        }
        Some(hit.title.clone())
    } else {
        let second = line(1);
        artists.extend(linked(&second, "_ARTIST").map(str::to_owned));
        if artists.is_empty() {
            // An upload names its artist without a link.
            let plain: String = second.iter().filter_map(|&run| text(run)).collect();
            if !plain.trim().is_empty() {
                artists.push(plain.trim().to_owned());
            }
        }
        (2..columns.len()).find_map(|at| linked(&line(at), "_ALBUM").next().map(str::to_owned))
    };
    if title.trim().is_empty() || artists.is_empty() {
        return None;
    }
    Some(Track {
        id: Uuid::new_v5(&Uuid::NAMESPACE_URL, format!("youtube:{video}").as_bytes()),
        title,
        artists,
        album,
        duration_ms: duration,
        artwork_url: artwork(row).or_else(|| hit.artwork_url.clone()),
        isrc: None,
        sources: vec![SourceRef {
            kind: SourceKind::YouTube,
            id: video.to_owned(),
        }],
    })
}

#[derive(Debug)]
struct Entry {
    browse_id: String,
    songs: Vec<Track>,
    stored: Duration,
}

/// What recent page opens listed, so a page opened again sends nothing. It
/// holds Tracks only, never a reply.
#[derive(Debug, Default)]
pub struct Pages {
    generation: Generation,
    /// The most recently used is last.
    entries: Vec<Entry>,
}

impl Pages {
    /// Empties the cache if the account has changed.
    pub fn follow(&mut self, generation: Generation) {
        if generation != self.generation {
            self.generation = generation;
            self.clear();
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// The songs of a page stored less than an hour before `now`.
    pub fn get(&mut self, browse_id: &str, now: Duration) -> Option<Vec<Track>> {
        self.entries
            .retain(|entry| now.saturating_sub(entry.stored) < LIFETIME);
        let at = self
            .entries
            .iter()
            .position(|entry| entry.browse_id == browse_id)?;
        let entry = self.entries.remove(at);
        let songs = entry.songs.clone();
        self.entries.push(entry);
        Some(songs)
    }

    /// Keeps what a session of `generation` found. A reply for a replaced
    /// session is dropped.
    pub fn put(
        &mut self,
        generation: Generation,
        browse_id: &str,
        songs: Vec<Track>,
        now: Duration,
    ) {
        if generation != self.generation {
            return;
        }
        self.entries.retain(|entry| entry.browse_id != browse_id);
        if self.entries.len() >= CAPACITY {
            self.entries.remove(0);
        }
        self.entries.push(Entry {
            browse_id: browse_id.to_owned(),
            songs,
            stored: now,
        });
    }
}

impl<S: SecretStore, T: Transport, C: GateClock> YouTube<S, T, C> {
    /// The songs of the album, artist or playlist `hit` stands for. Sends one
    /// request at most, and none if the answer is kept or `wanted` says no once
    /// it is this page's turn. While nothing may be sent, nothing is shown
    /// either: the error says why.
    pub async fn page_songs(
        &self,
        hit: &Hit,
        wanted: impl Fn() -> bool,
    ) -> Result<Vec<Track>, ServiceError> {
        let page = hit
            .page
            .as_ref()
            .filter(|page| page.kind == SourceKind::YouTube)
            .ok_or(ServiceError::Unexpected)?;
        let browse_id = page.id.as_str();
        let generation = self.ready().inspect_err(|error| {
            if matches!(error, ServiceError::Disconnected | ServiceError::Expired) {
                self.pages().clear();
            }
        })?;
        if let Some(songs) = self.recall_page(generation, browse_id) {
            return Ok(songs);
        }
        let outcome = self
            .through_gate(Kind::Api, wanted, |lease| async move {
                // The same page may have been answered while this one waited.
                if let Some(songs) = self.recall_page(lease.generation, browse_id) {
                    return (Verdict::Neutral, Ok(songs));
                }
                let build =
                    |session: &Session, now_ms| client::browse_page(session, browse_id, now_ms);
                let (verdict, found) = self
                    .send("page", lease.session, build, |reply| songs(reply, hit))
                    .await;
                // An answer that was paid for is kept, wanted or not.
                if let Ok(songs) = &found {
                    let now = self.gate().monotonic();
                    self.pages()
                        .put(lease.generation, browse_id, songs.clone(), now);
                }
                (verdict, found)
            })
            .await?;
        if outcome == Err(Fault::Rejected) {
            self.pages().clear();
            self.searches().clear();
        }
        Ok(outcome?)
    }

    fn recall_page(&self, generation: Generation, browse_id: &str) -> Option<Vec<Track>> {
        let now = self.gate().monotonic();
        let mut pages = self.pages();
        pages.follow(generation);
        pages.get(browse_id, now)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::secrets::fake::MemoryStore;
    use crate::sources::youtube::GateError;
    use crate::sources::youtube::account::Account;
    use crate::sources::youtube::gate::{FakeClock, TempDir};
    use crate::sources::youtube::session::fake::{music_page, signed_in_cookies};
    use crate::sources::youtube::transport::fake::FakeTransport;
    use crate::sources::youtube::transport::{Response, TransportError};

    const BROWSE: &str = "https://music.youtube.com/youtubei/v1/browse?prettyPrint=false";
    const SIGNED_OUT: &str = include_str!("../fixtures/signed_out.json");

    type Service = YouTube<MemoryStore, FakeTransport, FakeClock>;

    struct Fixture {
        _dir: TempDir,
        transport: FakeTransport,
        service: Arc<Service>,
    }

    fn fixture(signed_in: bool) -> Fixture {
        let dir = TempDir::new();
        let transport = FakeTransport::default();
        let service = Arc::new(Service::new(
            Account::new(MemoryStore::default()),
            transport.clone(),
            FakeClock::at(1_700_000_000_000),
            dir.path().join("youtube-gate.json"),
            |_| {},
        ));
        if signed_in {
            let session = Session::capture(music_page(), signed_in_cookies()).unwrap();
            let attempt = service.account().begin_login();
            service.complete_login(attempt, &session, |_| {}).unwrap();
        }
        Fixture {
            _dir: dir,
            transport,
            service,
        }
    }

    fn ok(body: &str) -> Result<Response, TransportError> {
        Ok(Response {
            status: 200,
            body: body.to_owned(),
            ..Response::default()
        })
    }

    fn status(status: u16) -> Result<Response, TransportError> {
        Ok(Response {
            status,
            ..Response::default()
        })
    }

    async fn open(f: &Fixture, kind: HitKind) -> Result<Vec<Track>, ServiceError> {
        f.service.page_songs(&hit(kind), || true).await
    }

    const ALBUM: &str = include_str!("../fixtures/album_page.json");
    const COMPILATION: &str = include_str!("../fixtures/album_compilation_page.json");
    /// A compilation's page as YouTube Music sent it (2026-12-03), cut down to
    /// its first three rows.
    const COMPILATION_REAL: &str = include_str!("../fixtures/album_compilation_page_real.json");
    const PLAYLIST: &str = include_str!("../fixtures/playlist_page.json");
    const ARTIST: &str = include_str!("../fixtures/artist_page.json");
    /// Daft Punk's page as YouTube Music sent it (2026-12-03), cut down to its
    /// songs shelf and one carousel.
    const ARTIST_REAL: &str = include_str!("../fixtures/artist_page_real.json");
    const NO_SONGS: &str = include_str!("../fixtures/artist_page_empty.json");
    const STRANGE: &str = include_str!("../fixtures/unknown_page.json");

    fn hit(kind: HitKind) -> Hit {
        Hit {
            id: Uuid::from_u128(7),
            kind,
            title: "Night Market".to_owned(),
            by: vec!["Ada Brook".to_owned()],
            detail: None,
            artwork_url: Some("https://art.invalid/hit.jpg".to_owned()),
            page: Some(SourceRef::youtube("MPREfakeAlbum")),
        }
    }

    fn read(fixture: &str, kind: HitKind) -> Option<Vec<Track>> {
        songs(&serde_json::from_str(fixture).unwrap(), &hit(kind))
    }

    fn titles(found: &[Track]) -> Vec<&str> {
        found.iter().map(|track| track.title.as_str()).collect()
    }

    #[test]
    fn an_album_lists_its_songs_with_the_albums_artists_and_cover() {
        let found = read(ALBUM, HitKind::Album).unwrap();

        // The greyed out song and the second copy of a video are left out.
        assert_eq!(titles(&found), ["Paper Lanterns", "Salt Road", "Long Tide"]);
        let first = &found[0];
        assert_eq!(first.artists, ["Ada Brook"]);
        assert_eq!(first.album.as_deref(), Some("Night Market"));
        assert_eq!(first.duration_ms, 194_000);
        assert_eq!(
            first.artwork_url.as_deref(),
            Some("https://art.invalid/hit.jpg")
        );
        assert_eq!(first.sources, [SourceRef::youtube("albumVideo1")]);
        assert_eq!(found[2].duration_ms, 3_723_000);
        assert_eq!(first.id.get_version_num(), 5);
    }

    #[test]
    fn a_compilation_album_lists_each_rows_own_artists() {
        let compilation = Hit {
            by: Vec::new(),
            ..hit(HitKind::Album)
        };

        let found = songs(&serde_json::from_str(COMPILATION).unwrap(), &compilation).unwrap();

        // The row without artists of its own is still left out.
        assert_eq!(titles(&found), ["Paper Lanterns", "Salt Road"]);
        assert_eq!(found[0].artists, ["Ada Brook", "The Tin Owls"]);
        assert_eq!(found[1].artists, ["Nils Harbor"]);
        assert_eq!(found[0].album.as_deref(), Some("Night Market"));
    }

    #[test]
    fn a_real_compilation_lists_each_rows_own_artists_over_various_artists() {
        // The search names a compilation's artist "Various Artists".
        let compilation = Hit {
            title: "70s HITS - 100 Greatest Songs of the 1970s".to_owned(),
            by: vec!["Various Artists".to_owned()],
            ..hit(HitKind::Album)
        };

        let found = songs(
            &serde_json::from_str(COMPILATION_REAL).unwrap(),
            &compilation,
        )
        .unwrap();

        let artists: Vec<&[String]> = found.iter().map(|t| t.artists.as_slice()).collect();
        assert_eq!(
            artists,
            [["Fleetwood Mac"], ["Carly Simon"], ["Candi Staton"]]
        );
        assert_eq!(
            found[0].album.as_deref(),
            Some("70s HITS - 100 Greatest Songs of the 1970s")
        );
    }

    #[test]
    fn a_song_is_the_same_track_as_the_search_finds() {
        let found = read(ALBUM, HitKind::Album).unwrap();

        let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, b"youtube:albumVideo1");
        assert_eq!(found[0].id, id);
    }

    #[test]
    fn a_playlist_lists_each_songs_own_artists_album_and_picture() {
        let found = read(PLAYLIST, HitKind::Playlist).unwrap();

        // A row without a length and a row that plays nothing are left out.
        assert_eq!(titles(&found), ["Paper Lanterns", "Salt Road"]);
        assert_eq!(found[0].artists, ["Ada Brook", "The Tin Owls"]);
        assert_eq!(found[0].album.as_deref(), Some("Night Market"));
        assert_eq!(
            found[0].artwork_url.as_deref(),
            Some("https://art.invalid/listVideo01-120.jpg")
        );
        // An upload names its artist without a link and has no album.
        assert_eq!(found[1].artists, ["Nils Harbor"]);
        assert_eq!(found[1].album, None);
        assert_eq!(
            found[1].artwork_url.as_deref(),
            Some("https://art.invalid/hit.jpg")
        );
    }

    #[test]
    fn an_artist_page_lists_the_songs_of_its_songs_shelf_only() {
        let found = read(ARTIST, HitKind::Artist).unwrap();

        assert_eq!(titles(&found), ["Paper Lanterns", "Salt Road"]);
        assert_eq!(found[0].artists, ["Ada Brook"]);
        assert_eq!(found[0].album.as_deref(), Some("Night Market"));
    }

    #[test]
    fn a_real_artist_page_lists_its_top_songs_without_a_length() {
        let found = read(ARTIST_REAL, HitKind::Artist).unwrap();

        assert_eq!(
            titles(&found),
            [
                "Instant Crush (feat. Julian Casablancas)",
                "Get Lucky (Radio Edit - feat. Pharrell Williams and Nile Rodgers)",
                "One More Time (Radio Edit)",
                "Around the World",
                "Harder, Better, Faster, Stronger",
            ]
        );
        let first = &found[0];
        assert_eq!(first.artists, ["Daft Punk", "Julian Casablancas"]);
        assert_eq!(first.album.as_deref(), Some("Random Access Memories"));
        assert_eq!(first.sources, [SourceRef::youtube("khnokW3Mw24")]);
        // The page shows no length: it is unknown until the song plays.
        assert_eq!(first.duration_ms, 0);
    }

    #[test]
    fn a_page_that_lists_no_songs_is_an_empty_one() {
        assert_eq!(read(NO_SONGS, HitKind::Artist), Some(Vec::new()));
    }

    #[test]
    fn a_layout_lumen_does_not_know_is_not_read() {
        assert_eq!(read(STRANGE, HitKind::Album), None);
        assert_eq!(songs(&serde_json::json!({}), &hit(HitKind::Album)), None);
    }

    #[test]
    fn the_cache_keeps_a_page_for_an_hour_and_drops_it_with_the_account() {
        let mut pages = Pages::default();
        let account = crate::sources::youtube::account::Account::new(
            crate::secrets::fake::MemoryStore::default(),
        );
        let before = account.generation();
        pages.follow(before);
        let found = read(ALBUM, HitKind::Album).unwrap();

        pages.put(before, "MPREfakeAlbum", found.clone(), Duration::ZERO);

        assert_eq!(
            pages.get("MPREfakeAlbum", Duration::from_secs(3_599)),
            Some(found.clone())
        );
        assert_eq!(pages.get("MPREother", Duration::ZERO), None);
        assert_eq!(
            pages.get("MPREfakeAlbum", Duration::from_secs(3_600 + 3_599)),
            None
        );
        pages.put(before, "MPREfakeAlbum", found.clone(), Duration::ZERO);
        account.disconnect(|_| {}).unwrap();
        pages.follow(account.generation());
        assert_eq!(pages.get("MPREfakeAlbum", Duration::ZERO), None);
        // A reply for the session that is gone is dropped.
        pages.put(before, "MPREfakeAlbum", found, Duration::ZERO);
        assert_eq!(pages.get("MPREfakeAlbum", Duration::ZERO), None);
    }

    #[tokio::test]
    async fn opening_a_page_is_one_browse_request_for_its_id() {
        let f = fixture(true);
        f.transport.answer(ok(ALBUM));

        let found = open(&f, HitKind::Album).await.unwrap();

        assert_eq!(found.len(), 3);
        assert_eq!(f.transport.urls(), [BROWSE]);
        let body: serde_json::Value = serde_json::from_str(&f.transport.bodies()[0]).unwrap();
        assert_eq!(body["browseId"], "MPREfakeAlbum");
        assert!(body.get("params").is_none());
    }

    #[tokio::test]
    async fn a_page_opened_again_sends_nothing() {
        let f = fixture(true);
        f.transport.answer(ok(ALBUM));
        let first = open(&f, HitKind::Album).await.unwrap();

        assert_eq!(open(&f, HitKind::Album).await.unwrap(), first);

        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn a_page_that_is_no_longer_wanted_sends_nothing() {
        let f = fixture(true);

        let outcome = f.service.page_songs(&hit(HitKind::Album), || false).await;

        assert_eq!(outcome, Err(ServiceError::Gate(GateError::Superseded)));
        assert_eq!(f.transport.sent(), 0);
    }

    #[tokio::test]
    async fn a_hit_without_a_youtube_page_sends_nothing() {
        let f = fixture(true);
        for page in [None, Some(SourceRef::soundcloud("1"))] {
            let hit = Hit {
                page,
                ..hit(HitKind::Album)
            };

            let outcome = f.service.page_songs(&hit, || true).await;

            assert_eq!(outcome, Err(ServiceError::Unexpected));
        }
        assert_eq!(f.transport.sent(), 0);
    }

    #[tokio::test]
    async fn while_blocked_nothing_is_sent_and_nothing_kept_is_shown() {
        let signed_out = fixture(false);
        assert_eq!(
            open(&signed_out, HitKind::Album).await,
            Err(ServiceError::Disconnected)
        );
        assert_eq!(signed_out.transport.sent(), 0);

        // A rate limit starts a cool-down; the kept page stays hidden.
        let cooling = fixture(true);
        cooling.transport.answer(ok(ALBUM));
        cooling.transport.answer(status(429));
        open(&cooling, HitKind::Album).await.unwrap();
        let other = Hit {
            page: Some(SourceRef::youtube("MPREother")),
            ..hit(HitKind::Album)
        };
        assert_eq!(
            cooling.service.page_songs(&other, || true).await,
            Err(ServiceError::RateLimited)
        );
        for hit in [hit(HitKind::Album), other] {
            assert_eq!(
                cooling.service.page_songs(&hit, || true).await,
                Err(ServiceError::Gate(GateError::CoolingDown))
            );
        }
        assert_eq!(cooling.transport.sent(), 2);

        // A bot check pauses every request.
        let checked = fixture(true);
        checked.transport.answer(Ok(Response {
            status: 429,
            body: "captcha".to_owned(),
            ..Response::default()
        }));
        assert_eq!(
            open(&checked, HitKind::Album).await,
            Err(ServiceError::Blocked)
        );
        assert_eq!(
            open(&checked, HitKind::Playlist).await,
            Err(ServiceError::Gate(GateError::Paused))
        );
        assert_eq!(checked.transport.sent(), 1);
    }

    #[tokio::test]
    async fn each_failure_has_its_own_error() {
        for (answer, error) in [
            (Err(TransportError::Connect), ServiceError::Offline),
            (Err(TransportError::Timeout), ServiceError::Offline),
            (status(500), ServiceError::Unexpected),
            (ok(SIGNED_OUT), ServiceError::Rejected),
            (ok(STRANGE), ServiceError::Unexpected),
        ] {
            let f = fixture(true);
            f.transport.answer(answer);

            assert_eq!(open(&f, HitKind::Album).await, Err(error));
        }
    }

    #[tokio::test]
    async fn a_refused_session_drops_what_was_kept() {
        let f = fixture(true);
        f.transport.answer(ok(ALBUM));
        f.transport.answer(ok(SIGNED_OUT));
        open(&f, HitKind::Album).await.unwrap();
        let other = Hit {
            page: Some(SourceRef::youtube("MPREother")),
            ..hit(HitKind::Album)
        };
        assert_eq!(
            f.service.page_songs(&other, || true).await,
            Err(ServiceError::Rejected)
        );

        assert_eq!(open(&f, HitKind::Album).await, Err(ServiceError::Expired));
    }
}
