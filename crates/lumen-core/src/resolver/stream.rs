//! What one yt-dlp run gave: a stream to load, or a fixed reason why not. Raw
//! output never gets past here, because it can quote the stream URL.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;

use super::ResolveError;
use super::process::ProcessOutput;
use crate::audio::Media;
use crate::library::StoredStream;
use crate::sources::soundcloud;
use crate::sources::youtube::GateClock;

/// Longest `available_at` wait that is accepted.
pub const MAX_WAIT_MS: u64 = 60_000;

/// One resolved stream.
#[derive(Clone, PartialEq)]
pub struct StreamInfo {
    url: String,
    headers: Vec<(String, String)>,
    /// Unix milliseconds before which the URL does not work, as yt-dlp said.
    pub available_at_ms: Option<u64>,
    /// The same moment on the monotonic clock of who waits for it, so that a
    /// wall clock changed meanwhile moves nothing. Zero until [`Self::anchored`]:
    /// the URL works now.
    works_at: Duration,
    /// Unix seconds after which it stops working.
    pub expires_at: Option<u64>,
}

/// Never shows the URL, which holds the client IP, or a header.
impl fmt::Debug for StreamInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamInfo")
            .field("available_at_ms", &self.available_at_ms)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl StreamInfo {
    /// What the library keeps. Never the headers of a login.
    pub(super) fn to_stored(&self) -> Option<StoredStream> {
        Some(StoredStream {
            url: self.url.clone(),
            headers: self.headers.clone(),
            // The library keeps whole seconds: up, never down.
            available_at: self.available_at_ms.map(|at| at.div_ceil(1_000)),
            expires_at: self.expires_at?,
        })
    }

    /// A stream read back from the library. What was kept is judged as an answer
    /// of yt-dlp is: the file is not trusted more than the network.
    pub(super) fn from_stored(stored: StoredStream) -> Option<Self> {
        Some(Self {
            url: googlevideo(&stored.url)?,
            headers: stored
                .headers
                .into_iter()
                .filter(|(name, _)| !is_secret_header(name))
                .collect(),
            available_at_ms: stored.available_at.map(|at| at.saturating_mul(1_000)),
            works_at: Duration::ZERO,
            expires_at: Some(stored.expires_at),
        })
    }

    /// A SoundCloud stream, which its own parser has judged.
    pub(super) fn from_soundcloud(stream: soundcloud::Stream) -> Self {
        Self {
            url: stream.url,
            headers: stream.headers,
            available_at_ms: None,
            works_at: Duration::ZERO,
            expires_at: Some(stream.expires_at),
        }
    }

    /// A stream for the tests of modules that take a [`Resolver`](super::Resolver).
    #[cfg(any(test, feature = "test-support"))]
    pub fn fake(url: &str, expires_at: u64) -> Self {
        Self {
            url: url.to_owned(),
            headers: Vec::new(),
            available_at_ms: None,
            works_at: Duration::ZERO,
            expires_at: Some(expires_at),
        }
    }

    /// Fixes the moment the URL starts to work on the monotonic clock of
    /// `clock`, from what its wall clock says now.
    pub(super) fn anchored(mut self, clock: &impl GateClock) -> Self {
        if let Some(at) = self.available_at_ms {
            let left = Duration::from_millis(at.saturating_sub(clock.wall_ms()));
            // Read after the wall clock, so the moment is never early.
            self.works_at = clock.monotonic().saturating_add(left);
        }
        self
    }

    /// How long until the URL works.
    pub(super) fn wait_left(&self, clock: &impl GateClock) -> Duration {
        self.works_at.saturating_sub(clock.monotonic())
    }

    pub fn media(&self) -> Media {
        Media::Stream {
            url: self.url.clone(),
            headers: self.headers.clone(),
            expires_at: self.expires_at,
        }
    }
}

#[derive(Deserialize)]
struct YtDlpJson {
    url: String,
    /// Fractional when a pre-roll ad's skip offset is.
    available_at: Option<f64>,
    #[serde(default)]
    http_headers: BTreeMap<String, String>,
}

/// Judges one finished run.
pub fn read(output: &ProcessOutput, now_ms: u64) -> Result<StreamInfo, ResolveError> {
    let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    if let Some(error) = warning_sign(&stderr) {
        return Err(error);
    }
    if !output.success {
        return Err(classify_failure(&stderr));
    }
    // The parser's message could quote the stream URL, so it is dropped.
    let json: YtDlpJson =
        serde_json::from_slice(&output.stdout).map_err(|_| ResolveError::UnexpectedOutput)?;
    let url = googlevideo(&json.url).ok_or(ResolveError::UnexpectedHost)?;
    // Up to the next millisecond: the URL is never used early.
    let available_at_ms = json.available_at.map(|at| (at * 1_000.0).ceil() as u64);
    if available_at_ms.is_some_and(|at| at > now_ms + MAX_WAIT_MS) {
        return Err(ResolveError::AvailableTooLate);
    }
    let expires_at = url_field(&url, "expire").and_then(|at| at.parse().ok());
    let headers = json
        .http_headers
        .into_iter()
        .filter(|(name, _)| !is_secret_header(name))
        .collect();
    Ok(StreamInfo {
        url,
        headers,
        available_at_ms,
        works_at: Duration::ZERO,
        expires_at,
    })
}

/// Whether a failed run points at yt-dlp itself, as a release that does not
/// work with the bundled Deno or no longer understands YouTube would. It goes
/// by positive evidence only: a Python traceback, text about Deno, the
/// JavaScript runtime, signatures or the n challenge, or "unable to extract"
/// and "unsupported". A run that ended without any `error:` line at all, a
/// crash, counts too, which includes a kill by an antivirus or the OS. Every
/// other `error:` line, as for a region lock, Premium-only, members-only, live
/// or DRM song, "try again later", an HTTP error, a refused session or a
/// network that is down, counts for nothing. "Requested format is not
/// available" counts only together with such evidence, since a song can lack
/// audio formats by itself. A run that was cut short says nothing.
pub fn blames_ytdlp(output: &ProcessOutput, error: ResolveError) -> bool {
    match error {
        ResolveError::UnexpectedOutput => true,
        ResolveError::Failed | ResolveError::NoFormat => {
            let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
            let crashed = !stderr.lines().any(|line| line.starts_with("error:"));
            let tokens: Vec<&str> = stderr.split(|c: char| !c.is_ascii_alphanumeric()).collect();
            let evidence = tokens.contains(&"traceback")
                || tokens.contains(&"deno")
                || [
                    "javascript runtime",
                    "js runtime",
                    "n challenge",
                    "nsig",
                    "signature extraction",
                    "signature solving",
                    "unable to extract",
                    "unsupported",
                ]
                .iter()
                .any(|marker| stderr.contains(marker));
            match error {
                ResolveError::NoFormat => evidence,
                _ => evidence || crashed,
            }
        }
        _ => false,
    }
}

/// Headers that carry a login, and the one yt-dlp's own `Range` that mpv sets.
fn is_secret_header(name: &str) -> bool {
    ["cookie", "authorization", "range"]
        .iter()
        .any(|blocked| name.eq_ignore_ascii_case(blocked))
}

/// The URL as it was understood, if it is HTTPS on a `googlevideo.com` host.
/// mpv is given this form, so it cannot read another host into it.
fn googlevideo(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let allowed = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .host_str()
            .is_some_and(|host| host.ends_with(".googlevideo.com"));
    allowed.then(|| url.into())
}

/// A `name=value` query parameter, or the `/name/value/` form of manifest URLs.
fn url_field<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    let from_query = url.split_once('?').and_then(|(_, query)| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
    });
    from_query.or_else(|| url.split_once(&format!("/{name}/"))?.1.split('/').next())
}

/// Warnings that end the run even when yt-dlp itself carried on. `stderr` is in
/// lower case.
fn warning_sign(stderr: &str) -> Option<ResolveError> {
    let has = |markers: &[&str]| markers.iter().any(|m| stderr.contains(m));
    if has(&["not a bot", "unusual traffic", "captcha challenge"]) {
        Some(ResolveError::BotCheck)
    } else if has(&["rate-limited by youtube"]) {
        // Before the plain 429: the longer wait wins.
        Some(ResolveError::AccountLimited)
    } else if has(&["http error 429"]) {
        Some(ResolveError::RateLimited)
    } else if has(&["account cookies are no longer valid"]) {
        Some(ResolveError::AuthRejected)
    } else {
        None
    }
}

/// Whether a lowercase yt-dlp `error:` line proves YouTube rejected the
/// session. Stream-host (`googlevideo.com`) or generic 401/403 lines stay
/// retryable failures so a dead media CDN URL cannot expire a working account.
fn is_youtube_auth_rejected(line: &str) -> bool {
    if line.contains("googlevideo.com") || line.contains("unable to download video data") {
        return false;
    }
    if [
        "sign in to",
        "login_required",
        "account cookies are no longer valid",
    ]
    .iter()
    .any(|marker| line.contains(marker))
    {
        return true;
    }
    let is_http_auth = line.contains("http error 401") || line.contains("http error 403");
    is_http_auth
        && [
            "unable to download api page",
            "unable to download webpage",
            "youtubei",
            "music.youtube.com",
            "youtube.com",
        ]
        .iter()
        .any(|context| line.contains(context))
}

/// Only `error:` lines count: warnings mention HTTP 403 on healthy runs.
fn classify_failure(stderr: &str) -> ResolveError {
    let error_lines: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("error:"))
        .collect();
    let has = |markers: &[&str]| {
        markers
            .iter()
            .any(|m| error_lines.iter().any(|line| line.contains(m)))
    };
    if has(&["captcha"]) {
        ResolveError::BotCheck
    } else if has(&["too many requests", "rate-limited"]) {
        ResolveError::RateLimited
    } else if has(&["sign in to confirm your age"]) {
        ResolveError::Unavailable
    } else if error_lines
        .iter()
        .any(|line| is_youtube_auth_rejected(line))
    {
        ResolveError::AuthRejected
    } else if has(&["requested format is not available"]) {
        ResolveError::NoFormat
    } else if has(&[
        "video unavailable",
        "video is not available",
        "private video",
        "video has been removed",
    ]) {
        ResolveError::Unavailable
    // Nothing reached YouTube, so the song told nothing. Below the song's own
    // markers, so one of them, even mixed in with a DNS or connect error,
    // still stands.
    } else if has(&[
        "name or service not known",
        "getaddrinfo",
        "no such host is known",
        "nodename nor servname",
        "temporary failure in name resolution",
        "connection refused",
        "connection reset",
        "forcibly closed by the remote host",
        "timed out",
        "network is unreachable",
        "network unreachable",
        "no route to host",
    ]) {
        ResolveError::Offline
    } else {
        ResolveError::Failed
    }
}
