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

/// What a row writes after a play count's number to scale it. English and
/// Danish; a row in another language gives no count.
const SCALES: [(&str, u64); 6] = [
    ("K", 1_000),
    ("M", 1_000_000),
    ("B", 1_000_000_000),
    ("t", 1_000),
    ("mio.", 1_000_000),
    ("mia.", 1_000_000_000),
];
/// The word that ends a play count, in the same two languages.
const PLAY_WORDS: [&str; 4] = ["play", "plays", "afspilning", "afspilninger"];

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

/// A play count as a row writes it, in English or Danish.
fn plays(text: &str) -> Option<u64> {
    let (count, word) = text.trim().rsplit_once(char::is_whitespace)?;
    if !PLAY_WORDS.contains(&word) {
        return None;
    }
    let end = count.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','));
    let (number, scale) = count.split_at(end.unwrap_or(count.len()));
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
#[cfg(test)]
pub(crate) mod fake {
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
    fn play_counts_are_read_in_english_and_danish() {
        for (text, expected) in [
            ("532 plays", Some(532)),
            ("1,234 plays", Some(1_234)),
            ("980K plays", Some(980_000)),
            ("1.2M plays", Some(1_200_000)),
            ("1.5B plays", Some(1_500_000_000)),
            ("12 t afspilninger", Some(12_000)),
            ("1,2 mio. afspilninger", Some(1_200_000)),
            ("1,1 mia. afspilninger", Some(1_100_000_000)),
            ("1.234 afspilninger", Some(1_234)),
            // A scale Lumen does not know says nothing.
            ("3 Mrd. Aufrufe", None),
            ("3:14", None),
            ("Night Market", None),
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
