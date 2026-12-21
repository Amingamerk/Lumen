//! The song rows of a search, with what matching asks of them beyond a Track.

use serde_json::Value;

use super::{Parsed, hits as shelves, parse};
use crate::catalog::{SearchKind, Track};
use crate::secrets::SecretStore;
use crate::sources::youtube::client::{self, Fault};
use crate::sources::youtube::gate::{GateClock, Kind};
use crate::sources::youtube::service::{ServiceError, YouTube};
use crate::sources::youtube::session::Session;
use crate::sources::youtube::transport::Transport;

/// One song a search found.
#[derive(Debug, Clone, PartialEq)]
pub struct SongHit {
    pub track: Track,
    pub explicit: bool,
    /// How often it has been played, if the row says so in a way Lumen reads.
    pub plays: Option<u64>,
    /// Official audio, as a "Topic" channel has it, rather than an upload or a
    /// music video.
    pub verified: bool,
}

/// The video type of official audio, as against a music video or an upload.
const OFFICIAL_AUDIO: &str = "MUSIC_VIDEO_TYPE_ATV";
const EXPLICIT_BADGE: &str = "MUSIC_EXPLICIT_BADGE";

/// What a row writes after a play count's number to scale it. YouTube Music
/// writes the count in the language of the session; a scale or word not listed
/// here gives no count.
const SCALES: &[(&str, u64)] = &[
    // English.
    ("K", 1_000),
    ("M", 1_000_000),
    ("B", 1_000_000_000),
    // Danish.
    ("t", 1_000),
    ("mio.", 1_000_000),
    ("mia.", 1_000_000_000),
    // German, French, Spanish, Portuguese and Italian.
    ("Tsd.", 1_000),
    ("Mio.", 1_000_000),
    ("Mrd.", 1_000_000_000),
    ("k", 1_000),
    ("Md", 1_000_000_000),
    ("mil", 1_000),
    ("mi", 1_000_000),
    ("bi", 1_000_000_000),
    ("Mln", 1_000_000),
    ("Mrd", 1_000_000_000),
    // Russian.
    ("тыс.", 1_000),
    ("млн", 1_000_000),
    ("млрд", 1_000_000_000),
    // Japanese, Chinese and Korean.
    ("万", 10_000),
    ("萬", 10_000),
    ("億", 100_000_000),
    ("亿", 100_000_000),
    ("천", 1_000),
    ("만", 10_000),
    ("억", 100_000_000),
];
/// The words that end a play count.
const PLAY_WORDS: &[&str] = &[
    "plays",
    "play",
    "afspilninger",
    "afspilning",
    "Aufrufe",
    "Wiedergaben",
    "écoutes",
    "lectures",
    "reproducciones",
    "reproduções",
    "riproduzioni",
    "прослушиваний",
    "прослушивания",
    "прослушивание",
    "回再生",
    "次播放",
    "次观看",
    "次觀看",
    "次",
    "회 재생",
    "회",
];
/// What some languages put before the count.
const PLAY_LEADS: &[&str] = &["조회수", "播放次數：", "觀看次數："];

/// The songs of a reply to a search narrowed to songs. `None` as for
/// [`parse::results`].
pub(super) fn hits(reply: &Value) -> Option<Vec<SongHit>> {
    let songs = match parse::results(reply, SearchKind::Songs)? {
        Parsed::Found(found) => found.songs,
        Parsed::NoResults => return Some(Vec::new()),
    };
    let hit = |track: Track| {
        let video = track.sources.first().map(|source| source.id.as_str());
        let row = parse::rows(reply).find(|row| parse::video_of(row) == video);
        let row = row.unwrap_or(&Value::Null);
        let explicit =
            row["badges"].as_array().into_iter().flatten().any(|badge| {
                badge["musicInlineBadgeRenderer"]["icon"]["iconType"] == EXPLICIT_BADGE
            });
        // The first two columns are the title and the artists.
        let columns = row["flexColumns"].as_array().into_iter().flatten().skip(2);
        let plays = columns
            .flat_map(parse::runs)
            .filter_map(parse::text)
            .find_map(plays);
        SongHit {
            explicit,
            plays,
            verified: shelves::video_type(row) == Some(OFFICIAL_AUDIO),
            track,
        }
    };
    Some(songs.into_iter().map(hit).collect())
}

impl<S: SecretStore, T: Transport, C: GateClock> YouTube<S, T, C> {
    /// The songs matching `query`, for matching: one request through the gate.
    /// It reads and fills no cache, so thousands of these push none of the
    /// user's own searches out.
    pub async fn song_hits(&self, query: &str) -> Result<Vec<SongHit>, ServiceError> {
        self.song_hits_if(query, || true).await
    }

    /// As [`Self::song_hits`], sending only if `wanted` still says so once the
    /// gate lets it through.
    pub async fn song_hits_if(
        &self,
        query: &str,
        wanted: impl Fn() -> bool,
    ) -> Result<Vec<SongHit>, ServiceError> {
        let outcome = self
            .through_gate(Kind::Api, wanted, |lease| {
                let build = |session: &Session, now_ms| {
                    client::search(session, query, SearchKind::Songs, now_ms)
                };
                self.send("match search", lease.session, build, hits)
            })
            .await?;
        if outcome == Err(Fault::Rejected) {
            self.searches().clear();
        }
        Ok(outcome?)
    }
}

/// A play count as a row writes it.
fn plays(text: &str) -> Option<u64> {
    let text = text.trim();
    let count = PLAY_WORDS
        .iter()
        .find_map(|word| text.strip_suffix(word))?
        .trim_end();
    let count = PLAY_LEADS
        .iter()
        .find_map(|lead| count.strip_prefix(lead))
        .unwrap_or(count)
        .trim_start();
    // "1,2 M de lectures".
    let count = count.strip_suffix(" de").unwrap_or(count);
    if !count.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    // Some languages group thousands with a space.
    let marks = |c: char| c.is_ascii_digit() || c == '.' || c == ',' || c.is_whitespace();
    let end = count.find(|c: char| !marks(c));
    let (number, scale) = count.split_at(end.unwrap_or(count.len()));
    let number: String = number.chars().filter(|c| !c.is_whitespace()).collect();
    let scale = scale.trim();
    if scale.is_empty() {
        // Without a scale the marks only group thousands.
        return number.replace(['.', ','], "").parse().ok();
    }
    let (_, times) = SCALES.iter().find(|(name, _)| *name == scale)?;
    let number: f64 = number.replace(',', ".").parse().ok()?;
    Some((number * *times as f64).round() as u64)
}

/// Song search replies as YouTube Music shapes them, for the tests that match.
#[cfg(any(test, feature = "test-support"))]
pub mod fake {
    use serde_json::{Value, json};

    /// An official song, three minutes and twenty seconds long.
    pub fn row(video: &str, title: &str, artist: &str) -> Value {
        let column = |text: &str| json!({"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": text}]}}});
        json!({"musicResponsiveListItemRenderer": {
            "flexColumns": [column(title), column(&format!("{artist} • 3:20"))],
            "playlistItemData": {"videoId": video},
            "overlay": {"musicItemThumbnailOverlayRenderer": {"content":
                {"musicPlayButtonRenderer": {"playNavigationEndpoint": {"watchEndpoint": {
                    "watchEndpointMusicSupportedConfigs": {"watchEndpointMusicConfig":
                        {"musicVideoType": "MUSIC_VIDEO_TYPE_ATV"}}
                }}}}}}
        }})
    }

    /// A signed-in reply holding `rows`, or saying that nothing was found.
    pub fn reply(rows: Vec<Value>) -> String {
        let rows = if rows.is_empty() {
            vec![json!({"messageRenderer": {}})]
        } else {
            rows
        };
        json!({
            "responseContext": {"serviceTrackingParams": [
                {"params": [{"key": "logged_in", "value": "1"}]}
            ]},
            "contents": {"tabbedSearchResultsRenderer": {"tabs": [{"tabRenderer": {"content":
                {"sectionListRenderer": {"contents": [
                    {"musicShelfRenderer": {"contents": rows}}
                ]}}}}]}}
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::secrets::fake::MemoryStore;
    use crate::sources::youtube::testing::{
        FakeClock, FakeTransport, TempDir, music_page, signed_in_cookies,
    };
    use crate::sources::youtube::{Account, Response};

    const SONGS: &str = include_str!("../fixtures/songs.json");

    /// The songs fixture with what a real song row also says.
    fn reply() -> Value {
        let mut reply: Value = serde_json::from_str(SONGS).unwrap();
        let rows = &mut reply["contents"]["tabbedSearchResultsRenderer"]["tabs"][0]["tabRenderer"]
            ["content"]["sectionListRenderer"]["contents"][0]["musicShelfRenderer"]["contents"];
        let first = &mut rows[0]["musicResponsiveListItemRenderer"];
        first["badges"] = json!([{"musicInlineBadgeRenderer":
            {"icon": {"iconType": "MUSIC_EXPLICIT_BADGE"}}}]);
        first["flexColumns"].as_array_mut().unwrap().push(json!({
            "musicResponsiveListItemFlexColumnRenderer":
                {"text": {"runs": [{"text": "1.2M plays"}]}}
        }));
        first["overlay"] = json!({"musicItemThumbnailOverlayRenderer": {"content":
        {"musicPlayButtonRenderer": {"playNavigationEndpoint": {"watchEndpoint": {
            "videoId": "fakeVideo01",
            "watchEndpointMusicSupportedConfigs": {"watchEndpointMusicConfig":
                {"musicVideoType": "MUSIC_VIDEO_TYPE_ATV"}}
        }}}}}});
        reply
    }

    #[test]
    fn a_song_says_whether_it_is_explicit_official_and_how_often_it_is_played() {
        let found = hits(&reply()).unwrap();

        let first = &found[0];
        assert_eq!(first.track.title, "Paper Lanterns");
        assert_eq!(
            (first.explicit, first.plays, first.verified),
            (true, Some(1_200_000), true)
        );
        let second = &found[1];
        assert_eq!(
            (second.explicit, second.plays, second.verified),
            (false, Some(12_000), false)
        );
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn nothing_found_is_empty_and_a_strange_layout_is_not_understood() {
        let nothing = include_str!("../fixtures/no_results.json");
        assert_eq!(hits(&serde_json::from_str(nothing).unwrap()), Some(vec![]));
        let strange = include_str!("../fixtures/unknown_layout.json");
        assert_eq!(hits(&serde_json::from_str(strange).unwrap()), None);
    }

    #[test]
    fn play_counts_are_read_across_locales() {
        for (text, expected) in [
            // English.
            ("532 plays", Some(532)),
            ("1 play", Some(1)),
            ("1,234 plays", Some(1_234)),
            ("980K plays", Some(980_000)),
            ("1.2M plays", Some(1_200_000)),
            ("1.5B plays", Some(1_500_000_000)),
            // Danish.
            ("12 t afspilninger", Some(12_000)),
            ("1,2 mio. afspilninger", Some(1_200_000)),
            ("1,1 mia. afspilninger", Some(1_100_000_000)),
            ("1.234 afspilninger", Some(1_234)),
            // German, French, Spanish, Portuguese and Italian.
            ("3 Mrd. Aufrufe", Some(3_000_000_000)),
            ("1,2\u{a0}Mio. Wiedergaben", Some(1_200_000)),
            ("12\u{202f}345 écoutes", Some(12_345)),
            ("1,2 M de lectures", Some(1_200_000)),
            ("12 mil reproducciones", Some(12_000)),
            ("1,2 mi de reproduções", Some(1_200_000)),
            ("1,2 Mln riproduzioni", Some(1_200_000)),
            // Russian.
            ("12 тыс. прослушиваний", Some(12_000)),
            ("1,2 млн прослушиваний", Some(1_200_000)),
            // Japanese, Chinese and Korean.
            ("532回再生", Some(532)),
            ("1.2億回再生", Some(120_000_000)),
            ("123万次播放", Some(1_230_000)),
            ("播放次數：123萬次", Some(1_230_000)),
            ("1.2亿次观看", Some(120_000_000)),
            ("조회수 1.2만회", Some(12_000)),
            ("3억회 재생", Some(300_000_000)),
            // A scale or word Lumen does not know says nothing.
            ("3 zillion plays", None),
            ("3 odsłon", None),
            ("plays", None),
            ("次播放", None),
            ("M plays", None),
            ("3:14", None),
            ("Night Market", None),
            ("Replays", None),
        ] {
            assert_eq!(plays(text), expected, "{text}");
        }
    }

    #[tokio::test]
    async fn a_matching_search_is_one_songs_request_and_is_not_kept() {
        let dir = TempDir::new();
        let transport = FakeTransport::default();
        let service = YouTube::new(
            Account::new(MemoryStore::default()),
            transport.clone(),
            FakeClock::at(1_700_000_000_000),
            dir.path().join("youtube-gate.json"),
            |_| {},
        );
        let session = Session::capture(music_page(), signed_in_cookies()).unwrap();
        let attempt = service.account().begin_login();
        service.complete_login(attempt, &session, |_| {}).unwrap();
        transport.answer(Ok(Response {
            status: 200,
            body: SONGS.to_owned(),
            ..Response::default()
        }));

        let found = service.song_hits("paper").await.unwrap();

        assert_eq!(found.len(), 3);
        assert_eq!(transport.sent(), 1);
        assert!(transport.bodies()[0].contains("EgWKAQIIAWoMEA4QChADEAQQCRAF"));
        assert_eq!(service.cached_results("paper", SearchKind::Songs), Ok(None));
    }
}
