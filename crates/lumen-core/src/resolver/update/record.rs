//! What the updater keeps between launches, and the version rules it follows.

use std::cmp::Ordering;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// A day, the shortest time between two checks.
pub const DAY_MS: u64 = 24 * 60 * 60 * 1_000;
/// The longest a failing check waits for the next.
const MAX_WAIT_MS: u64 = 7 * DAY_MS;

/// The update record, a small file beside the updated copy.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// When GitHub was last asked, in Unix milliseconds.
    #[serde(default)]
    pub checked_at_ms: u64,
    /// How long after that the next check waits.
    #[serde(default)]
    pub wait_ms: u64,
    /// Checks that failed in a row.
    #[serde(default)]
    pub failures: u32,
    /// The updated copy in place, if any.
    #[serde(default)]
    pub installed: Option<Installed>,
    /// The newest release that was installed and then failed to resolve. It is
    /// not installed again; only a newer one is.
    #[serde(default)]
    pub rejected: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub version: String,
    /// SHA-256 of the file, lowercase hex.
    pub sha256: String,
}

impl Record {
    /// The record in `path`. A missing or unreadable one is a fresh start.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Writes the record whole or not at all.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        let part = path.with_extension("json.part");
        std::fs::write(&part, bytes)?;
        std::fs::rename(&part, path)
    }

    /// Whether GitHub may be asked at `now_ms`. A clock set back asks again
    /// rather than wait for a time that may never come.
    pub fn due(&self, now_ms: u64) -> bool {
        if self.checked_at_ms == 0 || now_ms < self.checked_at_ms {
            return true;
        }
        now_ms - self.checked_at_ms >= self.wait_ms.max(DAY_MS)
    }

    /// A check that worked: the next is a day away.
    pub fn succeeded(&mut self) {
        self.failures = 0;
        self.wait_ms = DAY_MS;
    }

    /// A check that failed: each one in a row doubles the wait, up to a week,
    /// and never less than GitHub asked for.
    pub fn failed(&mut self, asked_ms: Option<u64>) {
        self.failures = self.failures.saturating_add(1);
        let doubled = DAY_MS.saturating_mul(1 << (self.failures - 1).min(3));
        self.wait_ms = doubled.min(MAX_WAIT_MS).max(asked_ms.unwrap_or(0));
    }
}

impl Record {
    /// Takes up a rejection saved by another writer since this record was
    /// loaded, where `loaded` is the rejection it was loaded with. An
    /// installed copy that is not newer than the rejection is dropped.
    pub fn adopt_rejection(&mut self, loaded: Option<&str>, saved: Option<String>) {
        if let Some(saved) = saved.filter(|saved| Some(saved.as_str()) != loaded)
            && self
                .rejected
                .as_deref()
                .is_none_or(|ours| is_newer(&saved, ours))
        {
            self.rejected = Some(saved);
        }
        if let (Some(installed), Some(rejected)) = (&self.installed, &self.rejected)
            && !is_newer(&installed.version, rejected)
        {
            self.installed = None;
        }
    }
}

/// A yt-dlp version: `2026.11.23`, maybe with a fourth part. Only digits and
/// dots, so it is safe in a path or an address.
pub fn parse_version(text: &str) -> Option<Vec<u32>> {
    let parts: Option<Vec<u32>> = text
        .split('.')
        .map(|part| {
            (!part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())
                .flatten()
        })
        .collect();
    parts.filter(|parts| (3..=4).contains(&parts.len()))
}

/// Whether `candidate` is newer than `current`. Anything unreadable is not.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => candidate.cmp(&current) == Ordering::Greater,
        (Some(_), None) => true,
        _ => false,
    }
}

/// The SHA-256 the sums file gives for `file`, lowercase.
pub fn checksum_for(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        let well_formed = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        (name == file && well_formed && parts.next().is_none()).then(|| hash.to_ascii_lowercase())
    })
}

/// SHA-256 of a file, read in pieces.
pub fn sha256_of(path: &Path) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// The version of a bundled binary, from the pinned manifest.
fn bundled_binary_version(name: &str) -> String {
    #[derive(Deserialize)]
    struct Manifest {
        artifacts: Vec<Artifact>,
    }
    #[derive(Deserialize)]
    struct Artifact {
        name: String,
        version: String,
    }
    serde_json::from_str::<Manifest>(include_str!("../../../../../scripts/pinned-binaries.json"))
        .ok()
        .and_then(|manifest| {
            manifest
                .artifacts
                .into_iter()
                .find(|artifact| artifact.name == name)
        })
        .map(|artifact| artifact.version)
        .unwrap_or_default()
}

/// The version of the yt-dlp the app ships, from the pinned manifest.
pub fn bundled_version() -> String {
    bundled_binary_version("yt-dlp")
}

/// The bundled Deno version, known from the pinned manifest without starting it.
pub fn bundled_deno_version() -> String {
    bundled_binary_version("deno")
}
