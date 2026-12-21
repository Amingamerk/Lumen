//! Lumen's latest release on GitHub: one anonymous request, no account, no
//! cookies, no retry.

use std::time::{Duration, SystemTime};

use reqwest::header::{ACCEPT, HeaderMap, RETRY_AFTER, USER_AGENT};
use reqwest::redirect::Policy;
use reqwest::{Response, StatusCode};
use serde::Deserialize;

use super::{CheckError, LatestRelease};

const LATEST: &str = "https://api.github.com/repos/Amingamerk/Lumen/releases/latest";
/// GitHub asks every API client for a User-Agent; this one names the app only.
const AGENT: &str = "Lumen";
const TIMEOUT: Duration = Duration::from_secs(15);
/// Far above what the answer needs; a larger one is refused.
const MAX_BODY: usize = 1024 * 1024;

pub struct GitHub {
    client: reqwest::Client,
}

impl GitHub {
    pub fn new() -> Result<Self, CheckError> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .referer(false)
            .timeout(TIMEOUT)
            .build()
            .map_err(|_| CheckError::Network)?;
        Ok(Self { client })
    }
}

/// A 429, or the 403 GitHub gives an anonymous client over its hourly quota or
/// one it tells to wait.
fn is_rate_limit(status: StatusCode, headers: &HeaderMap) -> bool {
    status == StatusCode::TOO_MANY_REQUESTS
        || status == StatusCode::FORBIDDEN
            && (headers.contains_key(RETRY_AFTER)
                || headers
                    .get("x-ratelimit-remaining")
                    .is_some_and(|left| left.as_bytes() == b"0"))
}

/// `Retry-After` in seconds or as a date, else the quota's reset time.
fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let text = |name: &str| Some(headers.get(name)?.to_str().ok()?.trim());
    if let Some(value) = text(RETRY_AFTER.as_str()) {
        if let Ok(seconds) = value.parse() {
            return Some(Duration::from_secs(seconds));
        }
        if let Ok(date) = httpdate::parse_http_date(value) {
            return Some(date.duration_since(now).unwrap_or_default());
        }
    }
    let reset = text("x-ratelimit-reset")?.parse().ok()?;
    let reset = SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(reset))?;
    Some(reset.duration_since(now).unwrap_or_default())
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

async fn tag_in(mut response: Response) -> Result<String, CheckError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| CheckError::Network)? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(CheckError::Unexpected);
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice::<Release>(&body)
        .map(|release| release.tag_name)
        .map_err(|_| CheckError::Unexpected)
}

impl LatestRelease for GitHub {
    async fn latest_tag(&self) -> Result<Option<String>, CheckError> {
        let response = self
            .client
            .get(LATEST)
            .header(USER_AGENT, AGENT)
            .header(ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|_| CheckError::Network)?;
        let status = response.status();
        if is_rate_limit(status, response.headers()) {
            return Err(CheckError::RateLimited {
                retry_after: retry_after(response.headers(), SystemTime::now()),
            });
        }
        // Nothing has been published yet.
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(CheckError::Unexpected);
        }
        tag_in(response).await.map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(name, value)| {
                (
                    reqwest::header::HeaderName::from_static(name),
                    value.parse().unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn knows_a_rate_limit_from_a_plain_refusal() {
        let none = headers(&[]);
        assert!(is_rate_limit(StatusCode::TOO_MANY_REQUESTS, &none));
        assert!(!is_rate_limit(StatusCode::FORBIDDEN, &none));
        for pair in [("retry-after", "60"), ("x-ratelimit-remaining", "0")] {
            assert!(is_rate_limit(StatusCode::FORBIDDEN, &headers(&[pair])));
        }
    }

    #[test]
    fn reads_how_long_to_wait() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let later = httpdate::fmt_http_date(now + Duration::from_secs(90));
        for (pair, seconds) in [
            (("retry-after", "120"), 120),
            (("retry-after", later.as_str()), 90),
            (("x-ratelimit-reset", "1000300"), 300),
        ] {
            assert_eq!(
                retry_after(&headers(&[pair]), now),
                Some(Duration::from_secs(seconds)),
                "{pair:?}"
            );
        }
        assert_eq!(retry_after(&headers(&[]), now), None);
    }
}
