//! yt-dlp's releases on GitHub. No account, no cookies: one anonymous request
//! for the latest release a day, and the two files of a newer one.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, RETRY_AFTER, USER_AGENT};
use reqwest::redirect::Policy;
use reqwest::{Response, StatusCode, Url};
use serde::Deserialize;

use super::record::parse_version;
use super::{Release, ReleaseSource, SUMS_ASSET, UpdateError, ZIP_ASSET};

const LATEST: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
/// Every release file lives under this, then the version.
const DOWNLOADS: &str = "https://github.com/yt-dlp/yt-dlp/releases/download/";
/// GitHub asks every API client for a User-Agent; this one names the app only.
const AGENT: &str = "Lumen";
const API_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// Far above what each answer needs; a larger one is refused.
const MAX_JSON: usize = 2 * 1024 * 1024;
const MAX_TEXT: usize = 64 * 1024;
const MAX_DOWNLOAD: usize = 128 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

pub struct GitHub {
    client: reqwest::Client,
}

/// Release files redirect to GitHub's own file host.
fn allowed(url: &Url) -> bool {
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some(
                "api.github.com"
                    | "github.com"
                    | "objects.githubusercontent.com"
                    | "release-assets.githubusercontent.com"
            )
        )
}

impl GitHub {
    pub fn new() -> Result<Self, UpdateError> {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(AGENT));
        let client = reqwest::Client::builder()
            .default_headers(headers)
            .https_only(true)
            .redirect(Policy::custom(|attempt| {
                if attempt.previous().len() >= MAX_REDIRECTS || !allowed(attempt.url()) {
                    attempt.error("not a GitHub release file")
                } else {
                    attempt.follow()
                }
            }))
            // One try a day; a failure waits for the next.
            .retry(reqwest::retry::never())
            .referer(false)
            .build()
            .map_err(|_| UpdateError::Network)?;
        Ok(Self { client })
    }

    async fn get(&self, url: &str, timeout: Duration, json: bool) -> Result<Response, UpdateError> {
        let url = Url::parse(url).map_err(|_| UpdateError::Unexpected)?;
        if !allowed(&url) {
            return Err(UpdateError::Unexpected);
        }
        let mut request = self.client.get(url).timeout(timeout);
        if json {
            request = request
                .header(ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");
        }
        let response = request.send().await.map_err(|_| UpdateError::Network)?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS || is_out_of_quota(&response) {
            return Err(UpdateError::RateLimited {
                retry_after: retry_after(&response),
            });
        }
        if !status.is_success() {
            return Err(UpdateError::Unexpected);
        }
        Ok(response)
    }
}

/// GitHub answers an anonymous client over its hourly quota with 403.
fn is_out_of_quota(response: &Response) -> bool {
    response.status() == StatusCode::FORBIDDEN
        && response
            .headers()
            .get("x-ratelimit-remaining")
            .is_some_and(|left| left.as_bytes() == b"0")
}

/// `Retry-After` in seconds, else the quota's reset time.
fn retry_after(response: &Response) -> Option<Duration> {
    let number = |name| -> Option<u64> {
        response
            .headers()
            .get(name)?
            .to_str()
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    if let Some(seconds) = number(RETRY_AFTER.as_str()) {
        return Some(Duration::from_secs(seconds));
    }
    let reset = number("x-ratelimit-reset")?;
    let now = std::time::UNIX_EPOCH.elapsed().ok()?.as_secs();
    Some(Duration::from_secs(reset.saturating_sub(now)))
}

/// The body, refused once it grows past `limit`.
async fn bounded(mut response: Response, limit: usize) -> Result<Vec<u8>, UpdateError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UpdateError::Network)? {
        if bytes.len() + chunk.len() > limit {
            return Err(UpdateError::Unexpected);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct LatestRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// The release in GitHub's answer, if it is a well-formed yt-dlp release with
/// both files under its own version.
pub fn release_from(body: &[u8]) -> Option<Release> {
    let latest: LatestRelease = serde_json::from_slice(body).ok()?;
    parse_version(&latest.tag_name)?;
    let prefix = format!("{DOWNLOADS}{}/", latest.tag_name);
    let url_of = |name: &str| {
        latest
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .map(|asset| asset.browser_download_url.clone())
            .filter(|url| url == &format!("{prefix}{name}"))
    };
    Some(Release {
        zip_url: url_of(ZIP_ASSET)?,
        sums_url: url_of(SUMS_ASSET)?,
        version: latest.tag_name,
    })
}

impl ReleaseSource for GitHub {
    async fn latest(&self) -> Result<Release, UpdateError> {
        let response = self.get(LATEST, API_TIMEOUT, true).await?;
        let body = bounded(response, MAX_JSON).await?;
        release_from(&body).ok_or(UpdateError::Unexpected)
    }

    async fn text(&self, url: &str) -> Result<String, UpdateError> {
        let response = self.get(url, API_TIMEOUT, false).await?;
        let body = bounded(response, MAX_TEXT).await?;
        String::from_utf8(body).map_err(|_| UpdateError::Unexpected)
    }

    async fn download(&self, url: &str, to: &Path) -> Result<(), UpdateError> {
        let mut response = self.get(url, DOWNLOAD_TIMEOUT, false).await?;
        let mut file = std::fs::File::create(to).map_err(|_| UpdateError::Disk)?;
        let mut written = 0;
        while let Some(chunk) = response.chunk().await.map_err(|_| UpdateError::Network)? {
            written += chunk.len();
            if written > MAX_DOWNLOAD {
                return Err(UpdateError::Unexpected);
            }
            file.write_all(&chunk).map_err(|_| UpdateError::Disk)?;
        }
        file.sync_all().map_err(|_| UpdateError::Disk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(tag: &str, assets: &[(&str, &str)]) -> Vec<u8> {
        let assets: Vec<_> = assets
            .iter()
            .map(|(name, url)| serde_json::json!({"name": name, "browser_download_url": url}))
            .collect();
        serde_json::to_vec(&serde_json::json!({"tag_name": tag, "assets": assets})).unwrap()
    }

    #[test]
    fn reads_both_files_of_a_release() {
        let base = "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.01";
        let release = release_from(&body(
            "2026.12.01",
            &[
                ("yt-dlp", &format!("{base}/yt-dlp")),
                ("yt-dlp.exe", &format!("{base}/yt-dlp.exe")),
                ("yt-dlp_win.zip", &format!("{base}/yt-dlp_win.zip")),
                ("SHA2-256SUMS", &format!("{base}/SHA2-256SUMS")),
            ],
        ))
        .unwrap();

        assert_eq!(release.version, "2026.12.01");
        assert_eq!(release.zip_url, format!("{base}/yt-dlp_win.zip"));
        assert_eq!(release.sums_url, format!("{base}/SHA2-256SUMS"));
    }

    #[test]
    fn refuses_files_from_anywhere_else_or_an_odd_version() {
        let elsewhere = "https://example.com/2026.12.01";
        assert_eq!(
            release_from(&body(
                "2026.12.01",
                &[
                    ("yt-dlp_win.zip", &format!("{elsewhere}/yt-dlp_win.zip")),
                    ("SHA2-256SUMS", &format!("{elsewhere}/SHA2-256SUMS")),
                ],
            )),
            None
        );
        let base = "https://github.com/yt-dlp/yt-dlp/releases/download/../x";
        assert_eq!(
            release_from(&body(
                "../x",
                &[
                    ("yt-dlp_win.zip", &format!("{base}/yt-dlp_win.zip")),
                    ("SHA2-256SUMS", &format!("{base}/SHA2-256SUMS")),
                ],
            )),
            None
        );
        assert_eq!(release_from(b"not json"), None);
    }

    #[test]
    fn follows_github_hosts_only() {
        for url in [
            "https://github.com/yt-dlp/yt-dlp/releases/download/1/x",
            "https://release-assets.githubusercontent.com/x",
            "https://objects.githubusercontent.com/x",
        ] {
            assert!(allowed(&Url::parse(url).unwrap()), "{url}");
        }
        for url in [
            "http://github.com/x",
            "https://example.com/x",
            "https://github.com.example.com/x",
        ] {
            assert!(!allowed(&Url::parse(url).unwrap()), "{url}");
        }
    }
}
