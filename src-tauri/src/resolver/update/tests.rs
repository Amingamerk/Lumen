use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::record::{Record, checksum_for, is_newer, sha256_of};
use super::unpack::zip_of;
use super::*;
use crate::sources::youtube::testing::FakeClock;

const BUNDLED: &str = "2026.11.23";
const NEWER: &str = "2026.12.01";
const START_MS: u64 = 1_800_000_000_000;

fn hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sums_for(zip: &[u8]) -> String {
    format!(
        "{}  yt-dlp.exe\n{}  yt-dlp_win.zip\n",
        "0".repeat(64),
        hex(zip)
    )
}

/// A release archive whose program holds `exe`.
fn zipped(exe: &[u8]) -> Vec<u8> {
    zip_of(&[("yt-dlp.exe", exe), ("_internal/lib.dll", b"lib")])
}

fn release(version: &str) -> Release {
    Release {
        version: version.into(),
        zip_url: format!("zip/{version}"),
        sums_url: format!("sums/{version}"),
    }
}

#[derive(Clone)]
struct FakeSource(Arc<Mutex<Served>>);

struct Served {
    latest: Result<Release, UpdateError>,
    sums: String,
    zip: Vec<u8>,
    /// The download writes part of the file, then fails.
    breaks: bool,
    calls: Vec<String>,
    /// Runs while a download is in progress.
    during_download: Option<Box<dyn Fn() + Send>>,
}

impl FakeSource {
    fn serving(version: &str, exe: &[u8]) -> Self {
        let zip = zipped(exe);
        Self(Arc::new(Mutex::new(Served {
            latest: Ok(release(version)),
            sums: sums_for(&zip),
            zip,
            breaks: false,
            calls: Vec::new(),
            during_download: None,
        })))
    }

    fn calls(&self) -> Vec<String> {
        self.0.lock().unwrap().calls.clone()
    }

    fn set(&self, change: impl FnOnce(&mut Served)) {
        change(&mut self.0.lock().unwrap());
    }
}

impl ReleaseSource for FakeSource {
    async fn latest(&self) -> Result<Release, UpdateError> {
        let mut served = self.0.lock().unwrap();
        served.calls.push("latest".into());
        served.latest.clone()
    }

    async fn text(&self, url: &str) -> Result<String, UpdateError> {
        let mut served = self.0.lock().unwrap();
        served.calls.push(url.into());
        Ok(served.sums.clone())
    }

    async fn download(&self, url: &str, to: &Path) -> Result<(), UpdateError> {
        let mut served = self.0.lock().unwrap();
        served.calls.push(url.into());
        if let Some(during) = &served.during_download {
            during();
        }
        if served.breaks {
            std::fs::write(to, &served.zip[..served.zip.len() / 2]).unwrap();
            return Err(UpdateError::Network);
        }
        std::fs::write(to, &served.zip).unwrap();
        Ok(())
    }
}

#[derive(Clone, Default)]
struct FakeBinaries(Arc<Mutex<Bins>>);

#[derive(Default)]
struct Bins {
    /// What `--version` prints for a file holding these bytes.
    versions: Vec<(Vec<u8>, String)>,
    /// Swaps refused as busy before one is let through.
    busy_for: u32,
    swaps: u32,
    preferred: Option<Option<PathBuf>>,
}

impl FakeBinaries {
    fn running(exe: &[u8], version: &str) -> Self {
        let bins = Self::default();
        bins.0
            .lock()
            .unwrap()
            .versions
            .push((exe.to_vec(), version.into()));
        bins
    }

    fn preferred(&self) -> Option<Option<PathBuf>> {
        self.0.lock().unwrap().preferred.clone()
    }

    fn swaps(&self) -> u32 {
        self.0.lock().unwrap().swaps
    }
}

impl Binaries for FakeBinaries {
    async fn version_of(&self, program: &Path) -> Option<String> {
        let bytes = std::fs::read(program).ok()?;
        let bins = self.0.lock().unwrap();
        bins.versions
            .iter()
            .find(|(exe, _)| *exe == bytes)
            .map(|(_, version)| version.clone())
    }

    fn swap_in(
        &self,
        program: &Path,
        swap: impl FnOnce() -> std::io::Result<()>,
    ) -> std::io::Result<bool> {
        let mut bins = self.0.lock().unwrap();
        if bins.busy_for > 0 {
            bins.busy_for -= 1;
            return Ok(false);
        }
        swap()?;
        bins.swaps += 1;
        bins.preferred = Some(Some(program.to_owned()));
        Ok(true)
    }

    fn prefer(&self, program: Option<PathBuf>) {
        self.0.lock().unwrap().preferred = Some(program);
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    source: FakeSource,
    binaries: FakeBinaries,
    clock: FakeClock,
}

impl Setup {
    fn new(source: FakeSource, binaries: FakeBinaries) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("yt-dlp-update");
        Self {
            _dir: dir,
            folder,
            source,
            binaries,
            clock: FakeClock::at(START_MS),
        }
    }

    fn updater(&self) -> Updater<FakeSource, FakeBinaries, FakeClock> {
        Updater::new(
            self.source.clone(),
            self.binaries.clone(),
            self.clock.clone(),
            self.folder.clone(),
            BUNDLED.into(),
        )
    }

    fn version_folder(&self, version: &str) -> PathBuf {
        self.folder.join("versions").join(version)
    }

    fn program(&self, version: &str) -> PathBuf {
        self.version_folder(version).join("yt-dlp.exe")
    }

    /// The names in the update folder's `versions`, in order.
    fn versions(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(self.folder.join("versions"))
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn staged(&self) -> PathBuf {
        self.folder.join("yt-dlp_win.zip.part")
    }

    fn record(&self) -> Record {
        Record::load(&self.folder.join("update.json"))
    }

    /// An earlier update of `version` holding `exe`.
    fn installed(&self, version: &str, exe: &[u8]) {
        std::fs::create_dir_all(self.version_folder(version)).unwrap();
        std::fs::write(self.program(version), exe).unwrap();
        Record {
            installed: Some(record::Installed {
                version: version.into(),
                sha256: hex(exe),
            }),
            ..Record::default()
        }
        .save(&self.folder.join("update.json"))
        .unwrap();
    }
}

fn on() -> bool {
    true
}

#[tokio::test]
async fn a_newer_checked_release_is_swapped_in_and_used() {
    let exe = b"new yt-dlp";
    let setup = Setup::new(
        FakeSource::serving(NEWER, exe),
        FakeBinaries::running(exe, NEWER),
    );

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Updated(NEWER.into()));
    assert_eq!(std::fs::read(setup.program(NEWER)).unwrap(), exe);
    let library = setup.version_folder(NEWER).join("_internal/lib.dll");
    assert_eq!(std::fs::read(library).unwrap(), b"lib");
    assert_eq!(setup.binaries.preferred(), Some(Some(setup.program(NEWER))));
    assert_eq!(
        setup.source.calls(),
        ["latest", "sums/2026.12.01", "zip/2026.12.01"]
    );
    let installed = setup.record().installed.unwrap();
    assert_eq!(installed.version, NEWER);
    assert_eq!(installed.sha256, hex(exe));
    assert_eq!(setup.versions(), [NEWER]);
    assert!(!setup.staged().exists());
}

#[tokio::test]
async fn a_swap_removes_older_versions_and_the_onefile_copy() {
    let exe = b"next yt-dlp";
    let setup = Setup::new(
        FakeSource::serving("2026.12.24", exe),
        FakeBinaries::running(exe, "2026.12.24"),
    );
    setup.installed(NEWER, b"older");
    std::fs::write(setup.folder.join("yt-dlp.exe"), b"onefile").unwrap();

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Updated("2026.12.24".into()));
    assert_eq!(setup.versions(), ["2026.12.24"]);
    assert!(!setup.folder.join("yt-dlp.exe").exists());
}

#[tokio::test]
async fn a_record_that_cannot_be_saved_leaves_the_old_copy_in_place() {
    let exe = b"next yt-dlp";
    let setup = Setup::new(
        FakeSource::serving("2026.12.24", exe),
        FakeBinaries::running(exe, "2026.12.24"),
    );
    setup.installed(NEWER, b"older");
    // A folder where the record is written first makes every later save fail.
    let part = setup.folder.join("update.json.part");
    setup.source.set(|served| {
        served.during_download = Some(Box::new(move || {
            std::fs::create_dir_all(&part).unwrap();
        }));
    });

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Failed(UpdateError::Disk));
    assert_eq!(setup.versions(), [NEWER]);
    assert_eq!(setup.record().installed.unwrap().version, NEWER);
}

#[tokio::test]
async fn an_archive_that_leaves_its_folder_is_not_used() {
    let setup = Setup::new(FakeSource::serving(NEWER, b"x"), FakeBinaries::default());
    let zip = zip_of(&[("yt-dlp.exe", b"x"), ("../../escaped", b"x")]);
    setup.source.set(|served| {
        served.sums = sums_for(&zip);
        served.zip = zip;
    });

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Failed(UpdateError::Unexpected));
    assert!(!setup.folder.join("escaped").exists());
    assert_eq!(setup.versions(), [""; 0]);
    assert!(!setup.staged().exists());
}

#[tokio::test]
async fn a_corrupt_download_keeps_the_working_binary() {
    let good = b"working yt-dlp";
    let setup = Setup::new(
        FakeSource::serving("2026.12.24", b"tampered"),
        FakeBinaries::running(b"tampered", "2026.12.24"),
    );
    setup.installed(NEWER, good);
    setup
        .source
        .set(|served| served.sums = sums_for(b"what was released"));

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Failed(UpdateError::Checksum));
    assert_eq!(std::fs::read(setup.program(NEWER)).unwrap(), good);
    assert_eq!(setup.binaries.swaps(), 0);
    assert_eq!(setup.record().installed.unwrap().version, NEWER);
    assert_eq!(setup.versions(), [NEWER]);
    assert!(!setup.staged().exists());
}

#[tokio::test]
async fn a_broken_off_download_keeps_the_working_binary() {
    let good = b"working yt-dlp";
    let setup = Setup::new(
        FakeSource::serving("2026.12.24", b"next yt-dlp"),
        FakeBinaries::default(),
    );
    setup.installed(NEWER, good);
    setup.source.set(|served| served.breaks = true);

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Failed(UpdateError::Network));
    assert_eq!(std::fs::read(setup.program(NEWER)).unwrap(), good);
    assert_eq!(setup.binaries.swaps(), 0);
    assert!(!setup.staged().exists());
}

#[tokio::test]
async fn a_download_that_does_not_run_is_not_used() {
    let exe = b"does not start";
    let setup = Setup::new(FakeSource::serving(NEWER, exe), FakeBinaries::default());

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Failed(UpdateError::Broken));
    assert_eq!(setup.versions(), [""; 0]);
    assert_eq!(setup.binaries.swaps(), 0);
    assert_eq!(setup.record().installed, None);
}

#[tokio::test]
async fn github_is_asked_at_most_once_a_day() {
    let setup = Setup::new(
        FakeSource::serving(BUNDLED, b"same"),
        FakeBinaries::default(),
    );

    assert_eq!(setup.updater().check(on).await, Outcome::UpToDate);
    setup.clock.advance(Duration::from_secs(23 * 3600));
    // Also after a restart: the time is kept on disk.
    assert_eq!(setup.updater().check(on).await, Outcome::NotDue);
    setup.clock.advance(Duration::from_secs(3600));
    assert_eq!(setup.updater().check(on).await, Outcome::UpToDate);

    assert_eq!(setup.source.calls(), ["latest", "latest"]);
}

#[tokio::test]
async fn a_rate_limit_waits_as_long_as_github_asks_and_failures_back_off() {
    let setup = Setup::new(FakeSource::serving(NEWER, b"x"), FakeBinaries::default());
    let three_days = Duration::from_secs(3 * 24 * 3600);
    setup.source.set(|served| {
        served.latest = Err(UpdateError::RateLimited {
            retry_after: Some(three_days),
        });
    });

    let outcome = setup.updater().check(on).await;

    assert!(matches!(
        outcome,
        Outcome::Failed(UpdateError::RateLimited { .. })
    ));
    setup.clock.advance(three_days - Duration::from_secs(60));
    assert_eq!(setup.updater().check(on).await, Outcome::NotDue);
    setup.clock.advance(Duration::from_secs(60));
    setup
        .source
        .set(|served| served.latest = Err(UpdateError::Network));
    assert_eq!(
        setup.updater().check(on).await,
        Outcome::Failed(UpdateError::Network)
    );
    // The second failure in a row waits two days, not one.
    setup.clock.advance(Duration::from_secs(36 * 3600));
    assert_eq!(setup.updater().check(on).await, Outcome::NotDue);
    assert_eq!(setup.source.calls(), ["latest", "latest"]);
}

#[tokio::test]
async fn turned_off_nothing_is_asked() {
    let setup = Setup::new(FakeSource::serving(NEWER, b"x"), FakeBinaries::default());

    assert_eq!(setup.updater().check(|| false).await, Outcome::Off);

    assert!(setup.source.calls().is_empty());
}

#[tokio::test]
async fn no_swap_while_a_resolve_runs() {
    let exe = b"new yt-dlp";
    let setup = Setup::new(
        FakeSource::serving(NEWER, exe),
        FakeBinaries::running(exe, NEWER),
    );
    setup.binaries.0.lock().unwrap().busy_for = 2;

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Updated(NEWER.into()));
    assert_eq!(setup.binaries.swaps(), 1);
    assert_eq!(setup.clock.slept().len(), 2);
}

#[tokio::test]
async fn a_resolve_that_never_ends_leaves_the_old_binary() {
    let exe = b"new yt-dlp";
    let setup = Setup::new(
        FakeSource::serving(NEWER, exe),
        FakeBinaries::running(exe, NEWER),
    );
    setup.binaries.0.lock().unwrap().busy_for = u32::MAX;

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Failed(UpdateError::Busy));
    assert_eq!(setup.versions(), [""; 0]);
}

#[tokio::test]
async fn a_busy_swap_does_not_back_off_and_keeps_the_checked_download() {
    let exe = b"new yt-dlp";
    let setup = Setup::new(
        FakeSource::serving(NEWER, exe),
        FakeBinaries::running(exe, NEWER),
    );
    setup.binaries.0.lock().unwrap().busy_for = u32::MAX;

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Failed(UpdateError::Busy));
    let record = setup.record();
    assert_eq!(record.failures, 0);
    assert_eq!(record.wait_ms, record::DAY_MS);
    assert!(setup.staged().exists());

    // A day later the kept copy is swapped in without downloading it again.
    setup.binaries.0.lock().unwrap().busy_for = 0;
    setup.clock.advance(Duration::from_secs(24 * 3600));
    assert_eq!(
        setup.updater().check(on).await,
        Outcome::Updated(NEWER.into())
    );
    let downloads = setup
        .source
        .calls()
        .iter()
        .filter(|call| call.starts_with("zip/"))
        .count();
    assert_eq!(downloads, 1);
}

#[tokio::test]
async fn an_up_to_date_copy_downloads_nothing() {
    let setup = Setup::new(FakeSource::serving(NEWER, b"x"), FakeBinaries::default());
    setup.installed(NEWER, b"x");

    assert_eq!(setup.updater().check(on).await, Outcome::UpToDate);
    assert_eq!(setup.source.calls(), ["latest"]);
}

#[test]
fn at_start_a_whole_update_is_used() {
    let setup = Setup::new(FakeSource::serving(NEWER, b""), FakeBinaries::default());
    setup.installed(NEWER, b"updated");

    assert_eq!(setup.updater().take_up(), Some(NEWER.into()));
    assert_eq!(setup.binaries.preferred(), Some(Some(setup.program(NEWER))));
    assert!(setup.source.calls().is_empty());
}

#[test]
fn at_start_what_no_run_needs_is_removed() {
    let setup = Setup::new(FakeSource::serving(NEWER, b""), FakeBinaries::default());
    setup.installed(NEWER, b"updated");
    for left in ["2026.11.30", "2026.12.05.part"] {
        std::fs::create_dir_all(setup.version_folder(left).join("_internal")).unwrap();
    }
    std::fs::write(setup.folder.join("yt-dlp.exe"), b"onefile").unwrap();
    std::fs::write(setup.folder.join("yt-dlp.exe.part"), b"onefile").unwrap();
    std::fs::write(setup.staged(), b"download").unwrap();

    assert_eq!(setup.updater().take_up(), Some(NEWER.into()));

    assert_eq!(setup.versions(), [NEWER]);
    assert!(!setup.folder.join("yt-dlp.exe").exists());
    assert!(!setup.folder.join("yt-dlp.exe.part").exists());
    assert!(!setup.staged().exists());
}

/// The record of a onefile update, as earlier Lumen versions left it.
#[test]
fn at_start_an_update_of_the_onefile_build_gives_way_to_the_bundled_copy() {
    let setup = Setup::new(FakeSource::serving(NEWER, b""), FakeBinaries::default());
    setup.installed(NEWER, b"onefile");
    std::fs::remove_dir_all(setup.folder.join("versions")).unwrap();
    std::fs::write(setup.folder.join("yt-dlp.exe"), b"onefile").unwrap();

    assert_eq!(setup.updater().take_up(), None);

    assert_eq!(setup.binaries.preferred(), Some(None));
    assert_eq!(setup.record().installed, None);
    assert!(!setup.folder.join("yt-dlp.exe").exists());
}

#[test]
fn a_record_naming_another_folder_is_not_followed() {
    let setup = Setup::new(FakeSource::serving(NEWER, b""), FakeBinaries::default());
    setup.installed(NEWER, b"updated");
    let mut record = setup.record();
    record.installed.as_mut().unwrap().version = "../..".into();
    record.save(&setup.folder.join("update.json")).unwrap();

    retire(&setup.folder);

    assert!(setup.folder.join("update.json").exists());
}

#[test]
fn at_start_a_changed_or_missing_update_falls_back_to_the_bundled_copy() {
    let setup = Setup::new(FakeSource::serving(NEWER, b""), FakeBinaries::default());
    setup.installed(NEWER, b"updated");
    std::fs::write(setup.program(NEWER), b"changed on disk").unwrap();

    assert_eq!(setup.updater().take_up(), None);
    assert_eq!(setup.binaries.preferred(), Some(None));
    assert_eq!(setup.versions(), [""; 0]);
    assert_eq!(setup.record().installed, None);

    setup.installed(NEWER, b"updated");
    std::fs::remove_file(setup.program(NEWER)).unwrap();
    assert_eq!(setup.updater().take_up(), None);
    assert_eq!(setup.binaries.preferred(), Some(None));
}

#[test]
fn at_start_an_update_older_than_the_bundled_copy_is_removed() {
    let setup = Setup::new(FakeSource::serving(NEWER, b""), FakeBinaries::default());
    setup.installed("2026.10.01", b"old");

    assert_eq!(setup.updater().take_up(), None);
    assert_eq!(setup.binaries.preferred(), Some(None));
    assert_eq!(setup.versions(), [""; 0]);
}

#[test]
fn a_retired_update_is_gone_and_the_next_start_uses_the_bundled_copy() {
    let setup = Setup::new(FakeSource::serving(NEWER, b""), FakeBinaries::default());
    setup.installed(NEWER, b"updated");

    retire(&setup.folder);

    assert_eq!(setup.versions(), [""; 0]);
    assert_eq!(setup.record().installed, None);
    assert_eq!(setup.updater().take_up(), None);
    assert_eq!(setup.binaries.preferred(), Some(None));
}

#[test]
fn retiring_with_no_update_changes_nothing() {
    let setup = Setup::new(FakeSource::serving(NEWER, b""), FakeBinaries::default());

    retire(&setup.folder);

    assert_eq!(setup.record(), Record::default());
}

#[tokio::test]
async fn a_retire_during_a_check_is_not_lost_when_the_check_saves() {
    let setup = Setup::new(
        FakeSource::serving("2026.12.05", b"newest"),
        FakeBinaries::default(),
    );
    setup.installed(NEWER, b"broken");
    let folder = setup.folder.clone();
    setup.source.set(|served| {
        served.breaks = true;
        served.during_download = Some(Box::new(move || retire(&folder)));
    });

    let outcome = setup.updater().check(on).await;

    assert_eq!(outcome, Outcome::Failed(UpdateError::Network));
    let record = setup.record();
    assert_eq!(record.installed, None);
    assert_eq!(record.rejected.as_deref(), Some(NEWER));
    assert_eq!(setup.versions(), [""; 0]);
}

#[tokio::test]
async fn a_retired_release_is_not_installed_again_but_a_newer_one_is() {
    let exe = b"fixed yt-dlp";
    let setup = Setup::new(
        FakeSource::serving(NEWER, b"broken"),
        FakeBinaries::running(exe, "2026.12.05"),
    );
    setup.installed(NEWER, b"broken");
    retire(&setup.folder);

    assert_eq!(setup.updater().check(on).await, Outcome::UpToDate);
    assert_eq!(setup.versions(), [""; 0]);

    setup.source.set(|served| {
        served.latest = Ok(release("2026.12.05"));
        served.zip = zipped(exe);
        served.sums = sums_for(&served.zip);
    });
    setup.clock.advance(Duration::from_millis(record::DAY_MS));

    assert_eq!(
        setup.updater().check(on).await,
        Outcome::Updated("2026.12.05".into())
    );
    assert_eq!(
        setup.binaries.preferred(),
        Some(Some(setup.program("2026.12.05")))
    );
    assert_eq!(setup.record().rejected, None);
}

#[test]
fn versions_compare_by_number() {
    assert!(is_newer("2026.12.01", "2026.11.23"));
    assert!(is_newer("2026.11.23.1", "2026.11.23"));
    assert!(is_newer("2027.01.02", "2026.12.31"));
    assert!(!is_newer("2026.11.23", "2026.11.23"));
    assert!(!is_newer("2026.10.30", "2026.11.23"));
    assert!(!is_newer("nightly", "2026.11.23"));
    assert!(!is_newer("2026.12.01/..", "2026.11.23"));
}

#[test]
fn the_sums_file_gives_the_hash_of_the_named_file_only() {
    let hash = "AB".repeat(32);
    let sums = format!(
        "{}  yt-dlp.exe\n{hash}  yt-dlp_win.zip\n{}  yt-dlp_win_x86.zip\n",
        "1".repeat(64),
        "2".repeat(64)
    );

    assert_eq!(
        checksum_for(&sums, "yt-dlp_win.zip"),
        Some(hash.to_lowercase())
    );
    assert_eq!(
        checksum_for("short  yt-dlp_win.zip", "yt-dlp_win.zip"),
        None
    );
}

#[test]
fn the_bundled_versions_are_read_from_the_pinned_manifest() {
    assert!(record::parse_version(&bundled_version()).is_some());
    assert!(!bundled_deno_version().is_empty());
}

#[test]
fn hashes_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    std::fs::write(&path, b"abc").unwrap();

    assert_eq!(
        sha256_of(&path).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
