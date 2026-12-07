//! Telling the user that a newer Lumen has been released. At most once a day
//! Lumen asks GitHub for the latest published release; nothing is downloaded or
//! installed. Drafts and pre-releases are not in that answer.

mod github;

#[cfg(test)]
mod tests;

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use semver::Version;
use serde::{Deserialize, Serialize};

pub use github::GitHub;

use crate::library::Library;

/// What the check keeps between launches, under this setting.
const SETTING: &str = "release_check";
/// A day, the shortest time between two checks.
const DAY_MS: u64 = 24 * 60 * 60 * 1_000;
/// The longest a failing check waits for the next, unless GitHub asks for more.
const MAX_WAIT_MS: u64 = 7 * DAY_MS;
/// The most that is added at random to the wait after a failure.
pub const MAX_JITTER_MS: u64 = 60 * 60 * 1_000;
const RELEASE_PAGE: &str = "https://github.com/Amingamerk/Lumen/releases/tag/";

/// A release newer than the running app.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Update {
    pub version: String,
    /// Its page on GitHub. Opened by Rust, so the webview is not given it.
    #[serde(skip)]
    pub url: String,
}

/// Why a check gave no answer. Fixed texts only.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CheckError {
    #[error("GitHub asked Lumen to slow down")]
    RateLimited { retry_after: Option<Duration> },
    #[error("GitHub could not be reached")]
    Network,
    #[error("GitHub gave an unexpected answer")]
    Unexpected,
}

/// Where the latest release comes from.
pub trait LatestRelease: Send + Sync {
    /// The tag of the latest published release, `None` if there is none.
    fn latest_tag(&self) -> impl Future<Output = Result<Option<String>, CheckError>> + Send;
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    checked_at_ms: u64,
    wait_ms: u64,
    failures: u32,
    /// The tag of the latest release GitHub has named.
    tag: Option<String>,
}

/// The release `tag` names, if it is a later version than `running`. A tag
/// that is not a plain `v1.2.3` is not one, so it is safe in an address.
fn newer(tag: &str, running: &Version) -> Option<Update> {
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    (version.pre.is_empty() && version > *running).then(|| Update {
        version: version.to_string(),
        url: format!("{RELEASE_PAGE}{tag}"),
    })
}

impl Record {
    /// Whether GitHub may be asked at `now_ms`. A clock set back asks again.
    fn due(&self, now_ms: u64) -> bool {
        self.checked_at_ms == 0
            || now_ms < self.checked_at_ms
            || now_ms - self.checked_at_ms >= self.wait_ms.max(DAY_MS)
    }

    /// Each failure in a row doubles the wait, up to a week, plus the jitter,
    /// and never less than GitHub asked for.
    fn failed(&mut self, asked: Option<Duration>, jitter_ms: u64) {
        self.failures = self.failures.saturating_add(1);
        let doubled = DAY_MS << (self.failures - 1).min(3);
        let asked = asked.map_or(0, |wait| {
            u64::try_from(wait.as_millis()).unwrap_or(u64::MAX)
        });
        self.wait_ms = doubled
            .min(MAX_WAIT_MS)
            .saturating_add(jitter_ms)
            .max(asked);
    }
}

/// The kept record. A missing or unreadable one is a fresh start.
async fn load(library: &Arc<Library>) -> Option<Record> {
    let library = Arc::clone(library);
    let kept = tokio::task::spawn_blocking(move || library.setting(SETTING))
        .await
        .ok()?
        .ok()?;
    Some(
        kept.and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default(),
    )
}

async fn save(library: &Arc<Library>, record: &Record) -> Option<()> {
    let library = Arc::clone(library);
    let text = serde_json::to_string(record).ok()?;
    tokio::task::spawn_blocking(move || library.set_setting(SETTING, &text))
        .await
        .ok()?
        .ok()
}

/// The newer release to tell the user about, asking GitHub only if a check is
/// due at `now_ms`. Nothing is asked if the library cannot keep the time.
pub async fn check<S: LatestRelease>(
    source: &S,
    library: &Arc<Library>,
    running: &Version,
    now_ms: u64,
    jitter_ms: u64,
) -> Option<Update> {
    let mut record = load(library).await?;
    if record.due(now_ms) {
        // Kept before anything is sent, so a crash cannot ask twice a day.
        record.checked_at_ms = now_ms;
        record.wait_ms = DAY_MS;
        save(library, &record).await?;
        match source.latest_tag().await {
            Ok(tag) => {
                record.failures = 0;
                record.tag = tag;
            }
            Err(error) => {
                tracing::warn!("release check: {error}");
                let asked = match error {
                    CheckError::RateLimited { retry_after } => retry_after,
                    _ => None,
                };
                record.failed(asked, jitter_ms);
            }
        }
        save(library, &record).await;
    }
    newer(record.tag.as_deref()?, running)
}
