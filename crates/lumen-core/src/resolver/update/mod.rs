//! Keeps yt-dlp current. At most once a day Lumen asks GitHub for yt-dlp's
//! latest release; a newer one is downloaded beside the app data, checked
//! against the release's SHA2-256SUMS and against its own `--version`, and
//! swapped in whole while no resolve runs. The bundled copy stays as the way
//! back: whatever fails leaves the working binary in place.

mod github;
mod record;
#[cfg(unix)]
mod unix;
mod unpack;

#[cfg(unix)]
pub use unix::{
    PROGRAM_NAME as UNIX_PROGRAM, current_linux_asset, linux_asset_name, set_executable,
};

#[cfg(test)]
mod tests;

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use github::GitHub;
use record::{Installed, Record, checksum_for, is_newer, parse_version, sha256_of};
pub use record::{bundled_deno_version, bundled_version};

use crate::sources::youtube::GateClock;

/// The folder in the update folder that holds each updated version's own.
const VERSIONS: &str = "versions";
/// The program in a version's folder.
const PROGRAM: &str = "yt-dlp.exe";
/// The download before it is checked.
const STAGED: &str = "yt-dlp_win.zip.part";
const RECORD: &str = "update.json";
/// What earlier Lumen versions kept in the update folder: the onefile copy and
/// its download.
const ONEFILE: [&str; 2] = ["yt-dlp.exe", "yt-dlp.exe.part"];
/// The asset names of a yt-dlp release.
pub const ZIP_ASSET: &str = "yt-dlp_win.zip";
pub const SUMS_ASSET: &str = "SHA2-256SUMS";
/// How often a ready update looks for a moment with no resolve, and how many
/// times before it gives up until the next check.
const SWAP_EVERY: Duration = Duration::from_secs(30);
const SWAP_TRIES: u32 = 120;
/// Resolves in a row that fail because of the updated yt-dlp itself, after
/// which the bundled copy takes over.
pub const FALLBACK_AFTER: u32 = 3;

/// The selected yt-dlp copy, as reported by the resolver.
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledVersion {
    pub version: String,
    pub updated: bool,
    pub rejected: bool,
}

/// The folder of `version` in the update folder `dir`. `None` if it is not a
/// version, so a changed record cannot name another folder.
fn version_dir(dir: &Path, version: &str) -> Option<PathBuf> {
    parse_version(version)?;
    Some(dir.join(VERSIONS).join(version))
}

/// The update folder of an updated copy's `program`.
pub fn update_dir_of(program: &Path) -> Option<&Path> {
    // <update folder>/versions/<version>/yt-dlp.exe
    program.ancestors().nth(3)
}

/// The release `take_up` will select, and its program, only when it is newer
/// and the program still matches the checksum recorded when it was installed.
fn selected_update(record: &Record, dir: &Path, bundled: &str) -> Option<(Installed, PathBuf)> {
    let installed = record.installed.as_ref()?;
    if !is_newer(&installed.version, bundled) {
        return None;
    }
    let program = version_dir(dir, &installed.version)?.join(PROGRAM);
    sha256_of(&program)
        .is_ok_and(|hash| hash == installed.sha256)
        .then(|| (installed.clone(), program))
}

/// Removes what no run needs: every version folder but `keep`, and the onefile
/// copy. What cannot be removed now goes at a later start.
fn sweep(dir: &Path, keep: Option<&Path>) {
    for name in ONEFILE {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let Ok(entries) = std::fs::read_dir(dir.join(VERSIONS)) else {
        return;
    };
    for entry in entries.flatten() {
        if Some(entry.path().as_path()) != keep {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Reads the updater's record using the same integrity check as `take_up`, but
/// only reports the updated copy when the resolver currently prefers it.
pub fn version_in_use(
    dir: Option<&Path>,
    bundled: &str,
    resolver_prefers_updated: bool,
) -> InstalledVersion {
    let Some(dir) = dir else {
        return InstalledVersion {
            version: bundled.to_owned(),
            updated: false,
            rejected: false,
        };
    };
    let record = Record::load(&dir.join(RECORD));
    let installed = resolver_prefers_updated
        .then(|| selected_update(&record, dir, bundled))
        .flatten();
    match installed {
        Some((installed, _)) => InstalledVersion {
            version: installed.version,
            updated: true,
            rejected: false,
        },
        None => InstalledVersion {
            version: bundled.to_owned(),
            updated: false,
            rejected: record
                .rejected
                .as_deref()
                .is_some_and(|rejected| is_newer(rejected, bundled)),
        },
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn write_test_record(dir: &Path, installed: Option<(&str, &str)>, rejected: Option<&str>) {
    let record = Record {
        installed: installed.map(|(version, sha256)| Installed {
            version: version.to_owned(),
            sha256: sha256.to_owned(),
        }),
        rejected: rejected.map(str::to_owned),
        ..Default::default()
    };
    record.save(&dir.join(RECORD)).unwrap();
}

#[cfg(any(test, feature = "test-support"))]
pub fn sha256_for_test(path: &Path) -> String {
    sha256_of(path).unwrap()
}

/// Gives up the updated copy in `dir` for good: its release is kept as
/// rejected, so the next start runs the bundled copy and only a newer release
/// is installed. The program goes first, so that even if the record cannot be
/// saved, the next start finds a copy that does not match it and cleans up in
/// [`Updater::take_up`], as it does with files still in use now. Nothing is
/// retried within the session; a failure is shown in a development build, as a
/// fixed text.
pub fn retire(dir: &Path) {
    let path = dir.join(RECORD);
    let mut record = Record::load(&path);
    let Some(installed) = record.installed.take() else {
        return;
    };
    let folder = version_dir(dir, &installed.version);
    let removed = folder
        .as_ref()
        .map(|folder| std::fs::remove_file(folder.join(PROGRAM)));
    if record
        .rejected
        .as_deref()
        .is_none_or(|rejected| is_newer(&installed.version, rejected))
    {
        record.rejected = Some(installed.version);
    }
    let saved = record.save(&path);
    if let Some(folder) = folder {
        let _ = std::fs::remove_dir_all(folder);
    }
    if matches!(removed, Some(Err(_))) || saved.is_err() {
        tracing::warn!("yt-dlp update: the updated copy could not be fully retired");
    }
}

/// A release of yt-dlp, as GitHub lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub zip_url: String,
    pub sums_url: String,
}

/// Why an update did not happen. Fixed texts only.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum UpdateError {
    #[error("GitHub asked Lumen to slow down")]
    RateLimited { retry_after: Option<Duration> },
    #[error("GitHub could not be reached")]
    Network,
    #[error("GitHub gave an unexpected answer")]
    Unexpected,
    #[error("the download did not match its checksum")]
    Checksum,
    #[error("the downloaded yt-dlp did not run")]
    Broken,
    #[error("the update could not be saved")]
    Disk,
    #[error("a resolve kept running")]
    Busy,
}

/// Where releases come from.
pub trait ReleaseSource: Send + Sync {
    /// The latest release.
    fn latest(&self) -> impl Future<Output = Result<Release, UpdateError>> + Send;
    /// A small text file of a release.
    fn text(&self, url: &str) -> impl Future<Output = Result<String, UpdateError>> + Send;
    /// Streams a release file into `to`, never all of it in memory.
    fn download(
        &self,
        url: &str,
        to: &Path,
    ) -> impl Future<Output = Result<(), UpdateError>> + Send;
}

/// The yt-dlp copies the resolver runs.
pub trait Binaries: Send + Sync {
    /// The version `program --version` prints, or `None` if it does not run.
    fn version_of(&self, program: &Path) -> impl Future<Output = Option<String>> + Send;
    /// Puts a checked copy in place with `swap` and runs `program` from then
    /// on, unless a resolve is running. Whether it did. No run starts while
    /// `swap` does.
    fn swap_in(&self, program: &Path, swap: impl FnOnce() -> io::Result<()>) -> io::Result<bool>;
    /// Runs `program` from now on; `None` is the bundled copy.
    fn prefer(&self, program: Option<PathBuf>);
}

impl<B: Binaries> Binaries for &B {
    fn version_of(&self, program: &Path) -> impl Future<Output = Option<String>> + Send {
        (**self).version_of(program)
    }

    fn swap_in(&self, program: &Path, swap: impl FnOnce() -> io::Result<()>) -> io::Result<bool> {
        (**self).swap_in(program, swap)
    }

    fn prefer(&self, program: Option<PathBuf>) {
        (**self).prefer(program);
    }
}

/// How a check ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Turned off, so nothing was asked.
    Off,
    /// Asked less than a day ago.
    NotDue,
    UpToDate,
    Updated(String),
    Failed(UpdateError),
}

pub struct Updater<S, B, C> {
    source: S,
    binaries: B,
    clock: C,
    dir: PathBuf,
    bundled: String,
}

impl<S: ReleaseSource, B: Binaries, C: GateClock> Updater<S, B, C> {
    /// An updater keeping its copy and record in `dir`, against the bundled
    /// `bundled` version.
    pub fn new(source: S, binaries: B, clock: C, dir: PathBuf, bundled: String) -> Self {
        Self {
            source,
            binaries,
            clock,
            dir,
            bundled,
        }
    }

    fn staged(&self) -> PathBuf {
        self.dir.join(STAGED)
    }

    fn record_path(&self) -> PathBuf {
        self.dir.join(RECORD)
    }

    /// At start: runs an earlier update if it is whole and newer than the
    /// bundled copy, and removes it otherwise, along with what an earlier swap
    /// left behind. Sends nothing. The version used.
    pub fn take_up(&self) -> Option<String> {
        let _ = std::fs::remove_file(self.staged());
        let path = self.record_path();
        let mut record = Record::load(&path);
        if let Some((installed, program)) = selected_update(&record, &self.dir, &self.bundled) {
            sweep(&self.dir, program.parent());
            self.binaries.prefer(Some(program));
            return Some(installed.version);
        }
        self.binaries.prefer(None);
        sweep(&self.dir, None);
        if record.installed.is_some() {
            record.installed = None;
            let _ = record.save(&path);
        }
        None
    }

    /// The daily check. `enabled` is asked before anything is sent and again
    /// before the swap.
    pub async fn check(&self, enabled: impl Fn() -> bool) -> Outcome {
        if !enabled() {
            return Outcome::Off;
        }
        let path = self.record_path();
        let mut record = Record::load(&path);
        let loaded_rejection = record.rejected.clone();
        let now = self.clock.wall_ms();
        if !record.due(now) {
            return Outcome::NotDue;
        }
        if std::fs::create_dir_all(&self.dir).is_err() {
            return Outcome::Failed(UpdateError::Disk);
        }
        // Kept before anything is sent, so a crash cannot ask twice a day.
        record.checked_at_ms = now;
        record.failed(None);
        if record.save(&path).is_err() {
            return Outcome::Failed(UpdateError::Disk);
        }
        let outcome = self
            .update(&mut record, loaded_rejection.as_deref(), &enabled)
            .await;
        match &outcome {
            Outcome::Failed(UpdateError::RateLimited { retry_after }) => {
                // `failed` already counted this check once.
                record.failures -= 1;
                let asked =
                    retry_after.map(|wait| u64::try_from(wait.as_millis()).unwrap_or(u64::MAX));
                record.failed(asked);
            }
            // GitHub answered and the download checked out; only a resolve
            // was in the way, so the next check is a day away as usual.
            Outcome::Failed(UpdateError::Busy) => record.succeeded(),
            Outcome::Failed(_) => {}
            _ => record.succeeded(),
        }
        // A copy may have been retired while this check ran.
        let saved = Record::load(&path);
        record.adopt_rejection(loaded_rejection.as_deref(), saved.rejected);
        let _ = record.save(&path);
        outcome
    }

    async fn update(
        &self,
        record: &mut Record,
        loaded_rejection: Option<&str>,
        enabled: &impl Fn() -> bool,
    ) -> Outcome {
        let release = match self.source.latest().await {
            Ok(release) => release,
            Err(error) => return Outcome::Failed(error),
        };
        let mut current = match &record.installed {
            Some(installed)
                if is_newer(&installed.version, &self.bundled)
                    && version_dir(&self.dir, &installed.version)
                        .is_some_and(|folder| folder.join(PROGRAM).is_file()) =>
            {
                installed.version.clone()
            }
            _ => self.bundled.clone(),
        };
        // A release that was installed and failed is not tried again.
        if let Some(rejected) = record.rejected.as_deref()
            && is_newer(rejected, &current)
        {
            current = rejected.to_owned();
        }
        if !is_newer(&release.version, &current) {
            return Outcome::UpToDate;
        }
        let Some(folder) = version_dir(&self.dir, &release.version) else {
            return Outcome::Failed(UpdateError::Unexpected);
        };
        let unpacked = folder.with_file_name(format!("{}.part", release.version));
        let staged = self.staged();
        let outcome = match self.fetch(&release, &staged, &unpacked).await {
            Ok(_) if !enabled() => Outcome::Off,
            Ok(installed) => match self
                .swap(record, loaded_rejection, &installed, &unpacked, &folder)
                .await
            {
                Ok(()) => Outcome::Updated(installed.version),
                Err(error) => Outcome::Failed(error),
            },
            Err(error) => Outcome::Failed(error),
        };
        // Gone already after a swap.
        let _ = std::fs::remove_dir_all(&unpacked);
        // A checked download is kept for the next check, which reuses it.
        if outcome != Outcome::Failed(UpdateError::Busy) {
            let _ = std::fs::remove_file(&staged);
        }
        outcome
    }

    /// Downloads the release to `staged`, checks it, unpacks it into `unpacked`
    /// and checks that it runs. A download kept from a check whose swap stayed
    /// busy is used again if it matches.
    async fn fetch(
        &self,
        release: &Release,
        staged: &Path,
        unpacked: &Path,
    ) -> Result<Installed, UpdateError> {
        let sums = self.source.text(&release.sums_url).await?;
        let expected = checksum_for(&sums, ZIP_ASSET).ok_or(UpdateError::Unexpected)?;
        let kept = sha256_of(staged).is_ok_and(|hash| hash == expected);
        if !kept {
            let _ = std::fs::remove_file(staged);
            self.source.download(&release.zip_url, staged).await?;
        }
        let actual = sha256_of(staged).map_err(|_| UpdateError::Disk)?;
        if actual != expected {
            return Err(UpdateError::Checksum);
        }
        let _ = std::fs::remove_dir_all(unpacked);
        let (archive, into) = (staged.to_owned(), unpacked.to_owned());
        tokio::task::spawn_blocking(move || unpack::unpack(&archive, &into))
            .await
            .map_err(|_| UpdateError::Disk)??;
        let program = unpacked.join(PROGRAM);
        let ran = self.binaries.version_of(&program).await;
        if ran.as_deref() != Some(release.version.as_str()) {
            return Err(UpdateError::Broken);
        }
        Ok(Installed {
            version: release.version.clone(),
            sha256: sha256_of(&program).map_err(|_| UpdateError::Disk)?,
        })
    }

    /// Swaps the checked copy in at a moment with no resolve.
    async fn swap(
        &self,
        record: &mut Record,
        loaded_rejection: Option<&str>,
        installed: &Installed,
        unpacked: &Path,
        folder: &Path,
    ) -> Result<(), UpdateError> {
        let program = folder.join(PROGRAM);
        for attempt in 0..SWAP_TRIES {
            if attempt > 0 {
                self.clock.sleep(SWAP_EVERY).await;
            }
            let swapped = self.binaries.swap_in(&program, || {
                self.put_in_place(record, loaded_rejection, installed, unpacked, folder)
            });
            match swapped {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                Err(_) => return Err(UpdateError::Disk),
            }
        }
        Err(UpdateError::Busy)
    }

    /// Renames `unpacked` to `folder`, saves the record that names it and
    /// removes the older copies. Nothing is left changed if it fails.
    fn put_in_place(
        &self,
        record: &mut Record,
        loaded_rejection: Option<&str>,
        installed: &Installed,
        unpacked: &Path,
        folder: &Path,
    ) -> io::Result<()> {
        // A folder of this version left from before is not in use: the release
        // is newer than the copy that runs.
        if folder.exists() {
            std::fs::remove_dir_all(folder)?;
        }
        std::fs::rename(unpacked, folder)?;
        let path = self.record_path();
        let mut next = record.clone();
        next.installed = Some(installed.clone());
        next.rejected = None;
        next.succeeded();
        // A copy may have been retired while this check ran.
        next.adopt_rejection(loaded_rejection, Record::load(&path).rejected);
        if let Err(error) = next.save(&path) {
            let _ = std::fs::rename(folder, unpacked);
            return Err(error);
        }
        *record = next;
        sweep(&self.dir, Some(folder));
        Ok(())
    }
}
