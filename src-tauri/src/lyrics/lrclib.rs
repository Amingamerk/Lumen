//! Anonymous LRCLIB client: HTTPS only, strict host check (`lrclib.net`),
//! no cookies, no redirects, no retries, short timeout, and bounded body size.

use std::future::Future;
use std::time::{Duration, Instant};

use reqwest::header::{ACCEPT, RETRY_AFTER, USER_AGENT};
use reqwest::redirect::Policy;
use reqwest::{Response, StatusCode, Url};
use serde::Deserialize;

use super::{LyricsError, LyricsLookup, LyricsProvider, LyricsQuery};
use crate::rate_limit::{Hold, retry_after};

const LRCLIB_HOST: &str = "lrclib.net";
const LRCLIB_ENDPOINT: &str = "https://lrclib.net/api/get";
const TIMEOUT: Duration = Duration::from_secs(8);
/// Generous upper bound for one song's JSON response; anything larger is refused.
const MAX_BODY: usize = 256 * 1024;

pub struct LrclibClient {
    client: reqwest::Client,
    user_agent: String,
    /// The wait after a 429, for as long as the client lives.
    hold: Hold,
}

/// What of LRCLIB's reply a lookup reads. The body is read on success only.
struct Answer {
    status: StatusCode,
    retry_after: Option<Duration>,
    body: Vec<u8>,
}

impl LrclibClient {
    pub fn new() -> Result<Self, LyricsError> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .referer(false)
            .timeout(TIMEOUT)
            .build()
            .map_err(|_| LyricsError::Network)?;
        let user_agent = format!("Lumen/{}", env!("CARGO_PKG_VERSION"));
        Ok(Self {
            client,
            user_agent,
            hold: Hold::default(),
        })
    }

    async fn send(&self, url: Url) -> Result<Answer, LyricsError> {
        let response = self
            .client
            .get(url)
            .header(USER_AGENT, &self.user_agent)
            .header(ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| LyricsError::Network)?;

        let status = response.status();
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(retry_after);
        let body = if status.is_success() {
            read_bounded(response).await?
        } else {
            Vec::new()
        };
        Ok(Answer {
            status,
            retry_after,
            body,
        })
    }
}

/// One lookup over `send`, which is not called while `hold` is running.
async fn lookup_with<F>(
    hold: &Hold,
    query: &LyricsQuery,
    clock: impl Fn() -> Instant,
    send: impl FnOnce(Url) -> F,
) -> Result<LyricsLookup, LyricsError>
where
    F: Future<Output = Result<Answer, LyricsError>>,
{
    let url = build_url(LRCLIB_ENDPOINT, query)?;
    if hold.is_held(clock()) {
        return Err(LyricsError::RateLimited);
    }
    let answer = send(url).await?;
    if answer.status == StatusCode::NOT_FOUND {
        return Ok(LyricsLookup::NotFound);
    }
    if answer.status == StatusCode::TOO_MANY_REQUESTS {
        // The clock is read again: the wait starts when the reply arrives.
        hold.limited(answer.retry_after, clock());
        return Err(LyricsError::RateLimited);
    }
    if !answer.status.is_success() {
        return Err(LyricsError::Unexpected);
    }
    decode_response(&answer.body)
}

/// Builds and validates the LRCLIB request URL, enforcing HTTPS and `lrclib.net`.
fn build_url(base: &str, query: &LyricsQuery) -> Result<Url, LyricsError> {
    let mut url = Url::parse(base).map_err(|_| LyricsError::Unexpected)?;
    validate_url(&url)?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("track_name", query.track_name.trim());
        pairs.append_pair("artist_name", query.artist_name.trim());
        if let Some(album) = query.album_name.as_deref().map(str::trim)
            && !album.is_empty()
        {
            pairs.append_pair("album_name", album);
        }
        if let Some(duration_secs) = query.duration_secs.filter(|&secs| secs > 0) {
            pairs.append_pair("duration", &duration_secs.to_string());
        }
    }
    validate_url(&url)?;
    Ok(url)
}

fn validate_url(url: &Url) -> Result<(), LyricsError> {
    if url.scheme() != "https" || url.host_str() != Some(LRCLIB_HOST) {
        return Err(LyricsError::Unexpected);
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibResponse {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
    #[serde(default)]
    instrumental: bool,
}

async fn read_bounded(mut response: Response) -> Result<Vec<u8>, LyricsError> {
    if response
        .content_length()
        .is_some_and(|len| len > MAX_BODY as u64)
    {
        return Err(LyricsError::Unexpected);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| LyricsError::Network)? {
        if body.len().saturating_add(chunk.len()) > MAX_BODY {
            return Err(LyricsError::Unexpected);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn decode_response(bytes: &[u8]) -> Result<LyricsLookup, LyricsError> {
    let parsed: LrclibResponse =
        serde_json::from_slice(bytes).map_err(|_| LyricsError::Unexpected)?;
    if parsed.instrumental {
        return Ok(LyricsLookup::Instrumental);
    }
    let synced_lrc = parsed
        .synced_lyrics
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let plain_lyrics = parsed
        .plain_lyrics
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    if synced_lrc.is_none() && plain_lyrics.is_none() {
        return Ok(LyricsLookup::NotFound);
    }
    Ok(LyricsLookup::Found {
        synced_lrc,
        plain_lyrics,
    })
}

impl LyricsProvider for LrclibClient {
    async fn lookup(&self, query: &LyricsQuery) -> Result<LyricsLookup, LyricsError> {
        lookup_with(&self.hold, query, Instant::now, |url| self.send(url)).await
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn enforces_https_and_exact_lrclib_host() {
        let query = LyricsQuery {
            track_name: "Harbor Lights".to_owned(),
            artist_name: "Ada Brook".to_owned(),
            album_name: Some("Low Tide".to_owned()),
            duration_secs: Some(214),
        };
        let url = build_url(LRCLIB_ENDPOINT, &query).unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.host_str(), Some("lrclib.net"));
        assert!(url.query().unwrap().contains("track_name=Harbor+Lights"));
        assert!(url.query().unwrap().contains("duration=214"));

        assert!(build_url("http://lrclib.net/api/get", &query).is_err());
        assert!(build_url("https://evil.example/api/get", &query).is_err());
        assert!(build_url("https://lrclib.net.evil.com/api/get", &query).is_err());
    }

    #[test]
    fn omits_empty_album_and_zero_duration() {
        let query = LyricsQuery {
            track_name: "Track".to_owned(),
            artist_name: "Artist".to_owned(),
            album_name: Some("   ".to_owned()),
            duration_secs: Some(0),
        };
        let url = build_url(LRCLIB_ENDPOINT, &query).unwrap();
        let q = url.query().unwrap();
        assert!(!q.contains("album_name="));
        assert!(!q.contains("duration="));
    }

    #[test]
    fn decodes_synced_plain_instrumental_and_empty_payloads() {
        let synced = decode_response(
            br#"{"syncedLyrics":"[00:01.00]Hi","plainLyrics":"Hi","instrumental":false}"#,
        )
        .unwrap();
        assert_eq!(
            synced,
            LyricsLookup::Found {
                synced_lrc: Some("[00:01.00]Hi".to_owned()),
                plain_lyrics: Some("Hi".to_owned()),
            }
        );

        let instrumental =
            decode_response(br#"{"syncedLyrics":null,"plainLyrics":null,"instrumental":true}"#)
                .unwrap();
        assert_eq!(instrumental, LyricsLookup::Instrumental);

        let empty =
            decode_response(br#"{"syncedLyrics":"  ","plainLyrics":"","instrumental":false}"#)
                .unwrap();
        assert_eq!(empty, LyricsLookup::NotFound);
    }

    const MINUTE: Duration = Duration::from_secs(60);

    fn query() -> LyricsQuery {
        LyricsQuery {
            track_name: "Track".to_owned(),
            artist_name: "Artist".to_owned(),
            album_name: None,
            duration_secs: None,
        }
    }

    /// Looks up at `now` against a fake reply, and counts what was sent.
    async fn ask(
        hold: &Hold,
        now: Instant,
        sent: &Cell<usize>,
        status: StatusCode,
        retry_after: Option<Duration>,
    ) -> Result<LyricsLookup, LyricsError> {
        lookup_with(
            hold,
            &query(),
            || now,
            |_| async move {
                sent.set(sent.get() + 1);
                Ok(Answer {
                    status,
                    retry_after,
                    body: br#"{"plainLyrics":"Hi"}"#.to_vec(),
                })
            },
        )
        .await
    }

    #[tokio::test]
    async fn sends_nothing_after_a_429_until_the_wait_is_over() {
        for (asked, wait) in [(None, 15 * MINUTE), (Some(60 * MINUTE), 60 * MINUTE)] {
            let (hold, now, sent) = (Hold::default(), Instant::now(), Cell::new(0));
            let limited = StatusCode::TOO_MANY_REQUESTS;

            let first = ask(&hold, now, &sent, limited, asked).await;
            let during = ask(
                &hold,
                now + wait - Duration::from_secs(1),
                &sent,
                StatusCode::OK,
                None,
            )
            .await;

            assert_eq!(first, Err(LyricsError::RateLimited));
            assert_eq!(during, Err(LyricsError::RateLimited));
            assert_eq!(sent.get(), 1);

            let after = ask(&hold, now + wait, &sent, StatusCode::OK, None).await;

            assert!(matches!(after, Ok(LyricsLookup::Found { .. })));
            assert_eq!(sent.get(), 2);
        }
    }

    #[tokio::test]
    async fn another_failure_holds_nothing_back() {
        let (hold, now, sent) = (Hold::default(), Instant::now(), Cell::new(0));
        let failed = StatusCode::INTERNAL_SERVER_ERROR;

        assert_eq!(
            ask(&hold, now, &sent, failed, None).await,
            Err(LyricsError::Unexpected)
        );
        assert_eq!(
            ask(&hold, now, &sent, StatusCode::NOT_FOUND, None).await,
            Ok(LyricsLookup::NotFound)
        );
        assert_eq!(sent.get(), 2);
    }
}
