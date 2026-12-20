//! Running the bundled yt-dlp. yt-dlp starts processes of its own (its own
//! bootloader and Deno), so ending a run early ends the whole process tree.

use std::ffi::OsString;
use std::future::Future;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::{OwnedRwLockWriteGuard, RwLock};

use super::ResolveError;
use super::args::ENVIRONMENT;
use super::update::{Binaries, FALLBACK_AFTER, retire, update_dir_of};

const TIMEOUT: Duration = Duration::from_secs(90);
/// `--version` answers at once; a copy that does not is not used.
const VERSION_TIMEOUT: Duration = Duration::from_secs(60);
/// No console window for a child process.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct ProcessOutput {
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// The program that ran, if it is known.
    pub ran: Option<PathBuf>,
}

/// How a resolve went, as far as the yt-dlp copy that ran it is concerned.
/// A run that failed for another reason, like the network or a refused
/// session, is not reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Worked,
    /// It failed in a way that points at yt-dlp itself.
    Broke,
}

/// The process seam.
pub trait YtDlp: Send + Sync {
    /// The bundled Deno. An error if it or yt-dlp is missing, so nothing runs
    /// without both.
    fn deno(&self) -> Result<PathBuf, ResolveError>;
    fn run(
        &self,
        args: Vec<OsString>,
    ) -> impl Future<Output = Result<ProcessOutput, ResolveError>> + Send;
    /// Tells how a resolve ended, so an updated copy that keeps breaking can
    /// be given up. `ran` is the program that ran it: a report of any other
    /// program than the updated copy is not about it.
    fn report(&self, _ran: Option<&Path>, _health: Health) {}
    /// Ends every run, and refuses new ones.
    fn shut_down(&self);
}

/// The sidecars shipped with the app.
#[derive(Default)]
pub struct Sidecars {
    /// Where to look, in order, each with the suffix file names carry there.
    places: Vec<(PathBuf, &'static str)>,
    running: Mutex<Running>,
    /// Held for writing while an earlier update is being taken up.
    choosing: Arc<RwLock<()>>,
}

#[derive(Default)]
struct Running {
    closed: bool,
    pids: Vec<u32>,
    /// An updated yt-dlp, run in place of the bundled one while it is there.
    preferred: Option<PathBuf>,
    /// Resolves in a row that broke while the updated copy ran.
    broken: u32,
}

impl Sidecars {
    /// Beside the app, where a build puts them: yt-dlp unpacked in its own
    /// folder, Deno as one file. A development build also looks in the source
    /// tree, where Deno has Tauri's target-triple name.
    pub fn bundled() -> Self {
        let mut places = Vec::new();
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.to_owned()))
        {
            places.push((dir, ".exe"));
        }
        #[cfg(debug_assertions)]
        places.push((
            Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries"),
            "-x86_64-pc-windows-msvc.exe",
        ));
        Self {
            places,
            ..Self::default()
        }
    }

    /// The yt-dlp to run: the updated copy if there is one, else the bundled.
    fn program(&self) -> Option<PathBuf> {
        let preferred = self.running().preferred.clone();
        preferred
            .filter(|path| path.is_file())
            .or_else(|| self.bundled_ytdlp())
    }

    fn bundled_ytdlp(&self) -> Option<PathBuf> {
        self.places
            .iter()
            .map(|(dir, _)| dir.join("yt-dlp").join("yt-dlp.exe"))
            .find(|path| path.is_file())
    }

    /// Stops running `program` in place of the bundled copy, unless a swap has
    /// put another one there since.
    fn give_up(&self, program: &Path) {
        let mut running = self.running();
        if running.preferred.as_deref() == Some(program) {
            running.preferred = None;
            running.broken = 0;
        }
    }

    /// Makes whoever needs the chosen yt-dlp wait until the guard is dropped.
    /// `None` if the choice is being read or held already.
    pub fn hold(&self) -> Option<OwnedRwLockWriteGuard<()>> {
        Arc::clone(&self.choosing).try_write_owned().ok()
    }

    /// Returns once no one holds the choice of copy.
    async fn chosen(&self) {
        drop(self.choosing.read().await);
    }

    /// Whether the resolver chooses to run the updated copy, once it has
    /// chosen.
    pub async fn chosen_is_updated(&self) -> bool {
        self.chosen().await;
        self.uses_updated()
    }

    fn uses_updated(&self) -> bool {
        let preferred = self.running().preferred.clone();
        preferred.is_some_and(|path| self.program().as_ref() == Some(&path))
    }

    fn find(&self, name: &str) -> Option<PathBuf> {
        self.places
            .iter()
            .map(|(dir, suffix)| dir.join(format!("{name}{suffix}")))
            .find(|path| path.is_file())
    }

    /// Runs `program` to its end. A run that takes longer than `timeout`, or
    /// whose future is dropped, has its process tree killed.
    async fn execute(
        &self,
        program: &Path,
        args: Vec<OsString>,
        timeout: Duration,
        announce: bool,
    ) -> Result<ProcessOutput, ResolveError> {
        let mut command = tokio::process::Command::new(program);
        command
            .args(args)
            .envs(ENVIRONMENT)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command.creation_flags(CREATE_NO_WINDOW);
        let mut child;
        // Declared after the child, so it is dropped first: the tree can only
        // be walked while its root is alive.
        let tree;
        {
            // Held across the spawn, so a shutdown cannot miss the process.
            let mut running = self.running();
            if running.closed {
                return Err(ResolveError::Closed);
            }
            // Lets a development run count its runs. A fixed text, nothing else.
            if announce {
                tracing::debug!("youtube request: resolve");
            }
            child = command.spawn().map_err(|_| ResolveError::Spawn)?;
            let pid = child.id();
            running.pids.extend(pid);
            tree = Tree { owner: self, pid };
        }
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let finished = tokio::time::timeout(timeout, async {
            tokio::join!(child.wait(), read(stdout), read(stderr))
        })
        .await;
        if self.running().closed {
            return Err(ResolveError::Closed);
        }
        let Ok((status, stdout, stderr)) = finished else {
            return Err(ResolveError::TimedOut);
        };
        let output = ProcessOutput {
            success: status.map_err(|_| ResolveError::Failed)?.success(),
            stdout,
            stderr,
            ran: Some(program.to_owned()),
        };
        tree.finished();
        Ok(output)
    }

    /// A panic elsewhere must not leave processes unkillable.
    fn running(&self) -> MutexGuard<'_, Running> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the pid off the list. Whether it was still there.
    fn forget(running: &mut Running, pid: u32) -> bool {
        let before = running.pids.len();
        running.pids.retain(|known| *known != pid);
        before != running.pids.len()
    }
}

impl YtDlp for Sidecars {
    fn deno(&self) -> Result<PathBuf, ResolveError> {
        self.program().ok_or(ResolveError::MissingYtDlp)?;
        self.find("deno").ok_or(ResolveError::MissingDeno)
    }

    async fn run(&self, args: Vec<OsString>) -> Result<ProcessOutput, ResolveError> {
        self.chosen().await;
        let program = self.program().ok_or(ResolveError::MissingYtDlp)?;
        let updated = self.bundled_ytdlp().as_ref() != Some(&program);
        match self.execute(&program, args.clone(), TIMEOUT, true).await {
            // Nothing was sent: the updated copy did not start, or a swap has
            // just removed it. The bundled copy, or the new one, takes over.
            Err(ResolveError::Spawn) if updated => {
                self.give_up(&program);
                let other = self.program().ok_or(ResolveError::MissingYtDlp)?;
                self.execute(&other, args, TIMEOUT, true).await
            }
            outcome => outcome,
        }
    }

    fn report(&self, ran: Option<&Path>, health: Health) {
        let mut running = self.running();
        // Only the updated copy, as it is now, can be charged. The bundled
        // copy has nothing to fall back from, and a run that was started
        // before a swap says nothing about the copy swapped in.
        let updated = running.preferred.clone();
        let Some(updated) = updated.filter(|path| ran == Some(path.as_path())) else {
            return;
        };
        match health {
            Health::Worked => running.broken = 0,
            Health::Broke => running.broken += 1,
        }
        if running.broken < FALLBACK_AFTER {
            return;
        }
        // The bundled copy runs from the next resolve. The record is changed
        // while the lock is held, so a swap cannot land in between and lose
        // its new file; the next start runs the bundled copy too.
        running.preferred = None;
        running.broken = 0;
        if let Some(dir) = update_dir_of(&updated) {
            retire(dir);
        }
    }

    fn shut_down(&self) {
        let mut running = self.running();
        running.closed = true;
        for pid in std::mem::take(&mut running.pids) {
            kill_tree(pid);
        }
    }
}

impl Binaries for Sidecars {
    async fn version_of(&self, program: &Path) -> Option<String> {
        let output = self
            .execute(program, vec!["--version".into()], VERSION_TIMEOUT, false)
            .await
            .ok()?;
        let version = String::from_utf8(output.stdout).ok()?;
        output.success.then(|| version.trim().to_owned())
    }

    fn swap_in(
        &self,
        program: &Path,
        swap: impl FnOnce() -> std::io::Result<()>,
    ) -> std::io::Result<bool> {
        // Held across the swap, so no run can start before it is done.
        let mut running = self.running();
        if running.closed || !running.pids.is_empty() {
            return Ok(false);
        }
        match swap() {
            Ok(()) => {
                running.preferred = Some(program.to_owned());
                running.broken = 0;
                Ok(true)
            }
            // A file can still be in use, by a killed run whose tree is not
            // gone yet or a virus scan of the new files: tried again later.
            Err(error) if in_use(&error) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn prefer(&self, program: Option<PathBuf>) {
        let mut running = self.running();
        running.preferred = program;
        running.broken = 0;
    }
}

/// Kills the process tree of one run unless the run finished by itself.
struct Tree<'a> {
    owner: &'a Sidecars,
    pid: Option<u32>,
}

impl Tree<'_> {
    fn finished(mut self) {
        if let Some(pid) = self.pid.take() {
            Sidecars::forget(&mut self.owner.running(), pid);
        }
    }
}

impl Drop for Tree<'_> {
    fn drop(&mut self) {
        let Some(pid) = self.pid else { return };
        // A shutdown that took the pid has killed the tree already.
        let ours = Sidecars::forget(&mut self.owner.running(), pid);
        if ours {
            kill_tree(pid);
        }
    }
}

/// Windows refuses to replace a file that is still open or running.
fn in_use(error: &std::io::Error) -> bool {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    matches!(
        error.raw_os_error(),
        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
    )
}

/// Returns once the tree is gone.
fn kill_tree(pid: u32) {
    // By full path, so nothing else named taskkill can run in its place.
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let _ = std::process::Command::new(Path::new(&windows).join(r"System32\taskkill.exe"))
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

async fn read(pipe: Option<impl AsyncRead + Unpin>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        // What arrived before a failure is judged as it is.
        let _ = pipe.read_to_end(&mut bytes).await;
    }
    bytes
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use base64::Engine as _;

    use super::*;

    /// Long enough that only a broken kill can run past it, and nothing that
    /// merely waits its turn on a loaded machine does.
    const PATIENCE: Duration = Duration::from_secs(60);

    fn cmd() -> PathBuf {
        PathBuf::from(std::env::var_os("ComSpec").expect("Windows sets ComSpec"))
    }

    /// Windows PowerShell 5.1, which every Windows machine has.
    fn powershell() -> PathBuf {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        Path::new(&windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
    }

    fn args(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    /// `script` for PowerShell's `-EncodedCommand`: UTF-16LE, base64.
    fn encoded(script: &str) -> String {
        let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    /// `path` as a PowerShell single-quoted string.
    fn quoted(path: &Path) -> String {
        format!("'{}'", path.display().to_string().replace('\'', "''"))
    }

    /// Writes `ready` as soon as the grandchild starts, then writes `marker` after about three seconds.
    fn grandchild_ready_then_writing(ready: &Path, marker: &Path) -> Vec<OsString> {
        let script = format!(
            "echo r>{} && ping -n 4 127.0.0.1 >nul && echo x>{}",
            ready.display(),
            marker.display()
        );
        args(&["/d", "/c", "cmd", "/d", "/c", &script])
    }

    /// A run whose tree holds `lock` open in its deepest process, and says
    /// `ready` once it has it. Windows refuses to open a file another process
    /// holds without sharing, so the file can only be freed by killing the
    /// whole tree.
    ///
    /// The base64 of `-EncodedCommand` holds no character `cmd` treats
    /// specially, so the script needs no quoting to reach the grandchild.
    fn holding_the_file(lock: &Path, ready: &Path) -> Vec<OsString> {
        let script = format!(
            "$held = [IO.File]::Open({}, 'Open', 'ReadWrite', 'None')\n\
             Set-Content -LiteralPath {} -Value $PID\n\
             Start-Sleep -Seconds 120\n",
            quoted(lock),
            quoted(ready),
        );
        let script = format!(
            "{} -NoProfile -NonInteractive -EncodedCommand {}",
            powershell().display(),
            encoded(&script),
        );
        args(&["/d", "/c", "cmd", "/d", "/c", &script])
    }

    /// Whether nothing holds `lock` open any more.
    fn released(lock: &Path) -> bool {
        std::fs::OpenOptions::new().write(true).open(lock).is_ok()
    }

    /// Sidecars in `dir`, under the names a build gives them.
    fn sidecars_in(dir: &Path) -> Sidecars {
        Sidecars {
            places: vec![(dir.to_owned(), ".exe")],
            ..Sidecars::default()
        }
    }

    /// A copy of `cmd` as the bundled yt-dlp of the app in `dir`.
    fn bundle_cmd(dir: &Path) {
        std::fs::create_dir_all(bundled_in(dir).parent().unwrap()).unwrap();
        std::fs::copy(cmd(), bundled_in(dir)).unwrap();
    }

    /// Waits for `what` itself, up to a bound no loaded machine outruns.
    async fn wait_until(what: &str, condition: impl Fn() -> bool) {
        let started = Instant::now();
        while started.elapsed() < PATIENCE {
            if condition() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{what} did not happen within {PATIENCE:?}");
    }

    /// The yt-dlp a build puts beside the app in `dir`.
    fn bundled_in(dir: &Path) -> PathBuf {
        dir.join("yt-dlp").join("yt-dlp.exe")
    }

    #[test]
    fn the_bundled_ytdlp_is_the_unpacked_folder_beside_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let program = bundled_in(dir.path());
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "").unwrap();
        // A onefile copy left by an older version is not run.
        std::fs::write(dir.path().join("yt-dlp.exe"), "").unwrap();

        assert_eq!(sidecars_in(dir.path()).program(), Some(program));
    }

    #[tokio::test]
    async fn a_run_waits_for_the_earlier_update_to_be_taken_up() {
        let dir = tempfile::tempdir().unwrap();
        let updated = dir.path().join("updated.exe");
        std::fs::copy(cmd(), &updated).unwrap();
        bundle_cmd(dir.path());
        let sidecars = sidecars_in(dir.path());
        let hold = sidecars.hold();
        let mut run = std::pin::pin!(sidecars.run(args(&["/c", "exit 0"])));
        let mut choice = std::pin::pin!(sidecars.chosen_is_updated());

        let early = tokio::time::timeout(Duration::from_millis(200), run.as_mut()).await;
        assert!(early.is_err(), "ran before the copy was chosen");
        let early = tokio::time::timeout(Duration::from_millis(50), choice.as_mut()).await;
        assert!(early.is_err(), "answered before the copy was chosen");

        sidecars.prefer(Some(updated.clone()));
        drop(hold);

        assert_eq!(run.await.unwrap().ran, Some(updated));
        assert!(choice.await);
    }

    #[tokio::test]
    async fn nothing_waits_when_no_update_is_being_taken_up() {
        let dir = tempfile::tempdir().unwrap();
        bundle_cmd(dir.path());
        let sidecars = sidecars_in(dir.path());

        let run = sidecars.run(args(&["/c", "exit 0"]));
        assert!(tokio::time::timeout(PATIENCE, run).await.unwrap().is_ok());
        assert!(!sidecars.chosen_is_updated().await);
    }

    #[tokio::test]
    async fn an_update_is_not_swapped_in_while_a_run_is_in_progress() {
        let dir = tempfile::tempdir().unwrap();
        let (ready, marker) = (dir.path().join("ready"), dir.path().join("marker"));
        let (staged, target) = (dir.path().join("new.part"), dir.path().join("updated.exe"));
        std::fs::write(&staged, "new").unwrap();
        std::fs::write(&target, "old").unwrap();
        let sidecars = Arc::new(sidecars_in(dir.path()));
        let running = Arc::clone(&sidecars);
        let script = grandchild_ready_then_writing(&ready, &marker);
        let run =
            tokio::spawn(async move { running.execute(&cmd(), script, TIMEOUT, false).await });
        wait_until("the run to start", || ready.exists()).await;

        let swap = || std::fs::rename(&staged, &target);
        assert!(!sidecars.swap_in(&target, swap).unwrap());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert_eq!(sidecars.program(), None);

        run.await.unwrap().unwrap();
        assert!(sidecars.swap_in(&target, swap).unwrap());
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(!staged.exists());
        assert_eq!(sidecars.program(), Some(target));
    }

    /// A killed run leaves the list just before its tree is gone, so its file
    /// can still be in use when a swap comes.
    #[test]
    fn a_target_still_in_use_is_busy_not_an_error() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let (staged, target) = (dir.path().join("new.part"), dir.path().join("updated.exe"));
        std::fs::write(&staged, "new").unwrap();
        std::fs::write(&target, "old").unwrap();
        let sidecars = sidecars_in(dir.path());
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&target)
            .unwrap();

        let swap = || std::fs::rename(&staged, &target);
        assert!(!sidecars.swap_in(&target, swap).unwrap());
        assert!(staged.exists());

        drop(held);
        assert!(sidecars.swap_in(&target, swap).unwrap());
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }

    #[test]
    fn the_preferred_copy_is_run_while_it_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = bundled_in(dir.path());
        let updated = dir.path().join("update").join("yt-dlp.exe");
        std::fs::create_dir_all(updated.parent().unwrap()).unwrap();
        std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        std::fs::write(&bundled, "").unwrap();
        std::fs::write(dir.path().join("deno.exe"), "").unwrap();
        let sidecars = sidecars_in(dir.path());
        assert_eq!(sidecars.program(), Some(bundled.clone()));

        sidecars.prefer(Some(updated.clone()));
        // Not there yet.
        assert_eq!(sidecars.program(), Some(bundled.clone()));
        std::fs::write(&updated, "").unwrap();
        assert_eq!(sidecars.program(), Some(updated.clone()));
        assert!(sidecars.deno().is_ok());

        sidecars.prefer(None);
        assert_eq!(sidecars.program(), Some(bundled));
    }

    #[tokio::test]
    async fn a_preferred_copy_that_does_not_start_falls_back_to_the_bundled_one() {
        let dir = tempfile::tempdir().unwrap();
        bundle_cmd(dir.path());
        let updated = dir.path().join("updated.exe");
        std::fs::write(&updated, "not a program").unwrap();
        let sidecars = sidecars_in(dir.path());
        sidecars.prefer(Some(updated));

        let output = sidecars.run(args(&["/d", "/c", "echo ran"])).await.unwrap();

        assert!(output.success);
        assert!(output.stdout.starts_with(b"ran"));
        assert_eq!(sidecars.program(), Some(bundled_in(dir.path())));
    }

    /// A swap can put a new copy in place while a run is starting the old one.
    #[test]
    fn giving_up_a_copy_keeps_the_one_swapped_in_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let (old, new) = (dir.path().join("old.exe"), dir.path().join("new.exe"));
        std::fs::write(&new, "").unwrap();
        let sidecars = sidecars_in(dir.path());
        sidecars.prefer(Some(new.clone()));

        sidecars.give_up(&old);
        assert_eq!(sidecars.program(), Some(new.clone()));
        sidecars.give_up(&new);
        assert_eq!(sidecars.program(), None);
    }

    /// An updated copy in `dir/yt-dlp-update`, kept in the record as `version`.
    fn updated_in(dir: &Path, sidecars: &Sidecars) -> PathBuf {
        let folder = dir.join("yt-dlp-update");
        std::fs::create_dir_all(&folder).unwrap();
        let updated = folder
            .join("versions")
            .join("2026.12.01")
            .join("yt-dlp.exe");
        std::fs::create_dir_all(updated.parent().unwrap()).unwrap();
        std::fs::write(&updated, "updated").unwrap();
        std::fs::write(
            folder.join("update.json"),
            r#"{"installed":{"version":"2026.12.01","sha256":"ab"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(bundled_in(dir).parent().unwrap()).unwrap();
        std::fs::write(bundled_in(dir), "bundled").unwrap();
        sidecars.prefer(Some(updated.clone()));
        updated
    }

    #[test]
    fn an_updated_copy_that_keeps_breaking_gives_way_to_the_bundled_one() {
        let dir = tempfile::tempdir().unwrap();
        let sidecars = sidecars_in(dir.path());
        let updated = updated_in(dir.path(), &sidecars);

        for _ in 1..super::super::update::FALLBACK_AFTER {
            sidecars.report(Some(&updated), Health::Broke);
            assert_eq!(sidecars.program(), Some(updated.clone()));
        }
        sidecars.report(Some(&updated), Health::Broke);

        assert_eq!(sidecars.program(), Some(bundled_in(dir.path())));
        assert!(!updated.parent().unwrap().exists());
        let record = std::fs::read_to_string(dir.path().join("yt-dlp-update/update.json")).unwrap();
        assert!(!record.contains("\"sha256\""), "{record}");
        assert!(record.contains("2026.12.01"), "{record}");
    }

    #[test]
    fn a_report_of_another_program_is_not_charged_to_the_updated_copy() {
        let dir = tempfile::tempdir().unwrap();
        let sidecars = sidecars_in(dir.path());
        let updated = updated_in(dir.path(), &sidecars);
        let bundled = bundled_in(dir.path());

        for _ in 0..10 {
            sidecars.report(Some(&bundled), Health::Broke);
            sidecars.report(None, Health::Broke);
        }

        assert_eq!(sidecars.program(), Some(updated));
        assert!(bundled.exists());
    }

    #[test]
    fn a_report_never_removes_or_prefers_the_bundled_copy() {
        let dir = tempfile::tempdir().unwrap();
        let sidecars = sidecars_in(dir.path());
        let updated = updated_in(dir.path(), &sidecars);
        let bundled = bundled_in(dir.path());

        for _ in 0..10 {
            sidecars.report(Some(&updated), Health::Broke);
            sidecars.report(Some(&bundled), Health::Broke);
            sidecars.report(Some(&bundled), Health::Worked);
        }

        assert_eq!(sidecars.running().preferred, None);
        assert_eq!(std::fs::read(&bundled).unwrap(), b"bundled");
        assert_eq!(sidecars.program(), Some(bundled));
    }

    #[test]
    fn a_success_starts_the_count_again() {
        let dir = tempfile::tempdir().unwrap();
        let sidecars = sidecars_in(dir.path());
        let updated = updated_in(dir.path(), &sidecars);

        for _ in 0..super::super::update::FALLBACK_AFTER - 1 {
            sidecars.report(Some(&updated), Health::Broke);
        }
        sidecars.report(Some(&updated), Health::Worked);
        for _ in 0..super::super::update::FALLBACK_AFTER - 1 {
            sidecars.report(Some(&updated), Health::Broke);
        }

        assert_eq!(sidecars.program(), Some(updated));
    }

    #[test]
    fn failures_of_the_bundled_copy_count_for_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let sidecars = sidecars_in(dir.path());
        let updated = updated_in(dir.path(), &sidecars);
        let bundled = bundled_in(dir.path());
        sidecars.prefer(None);

        for _ in 0..10 {
            sidecars.report(Some(&bundled), Health::Broke);
            sidecars.report(Some(&updated), Health::Broke);
        }
        assert_eq!(sidecars.running().preferred, None);
        assert!(bundled.exists());
        // An update that arrives later starts from nothing.
        sidecars.prefer(Some(updated.clone()));
        sidecars.report(Some(&updated), Health::Broke);

        assert_eq!(sidecars.program(), Some(updated));
    }

    #[tokio::test]
    async fn reads_the_version_a_program_prints() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("version.bat");
        std::fs::write(
            &script,
            "@echo 2026.12.01

",
        )
        .unwrap();
        let failing = dir.path().join("failing.bat");
        std::fs::write(
            &failing,
            "@echo 2026.12.01

@exit /b 1

",
        )
        .unwrap();
        let sidecars = Sidecars::default();

        assert_eq!(
            sidecars.version_of(&script).await.as_deref(),
            Some("2026.12.01")
        );
        assert_eq!(sidecars.version_of(&failing).await, None);
        assert_eq!(
            sidecars.version_of(&dir.path().join("missing.exe")).await,
            None
        );
    }

    #[test]
    fn needs_both_sidecars_under_either_name() {
        let dir = tempfile::tempdir().unwrap();
        for suffix in [".exe", "-x86_64-pc-windows-msvc.exe"] {
            let sidecars = Sidecars {
                places: vec![(dir.path().to_owned(), suffix)],
                ..Sidecars::default()
            };
            assert_eq!(sidecars.deno(), Err(ResolveError::MissingYtDlp));
            let ytdlp = bundled_in(dir.path());
            std::fs::create_dir_all(ytdlp.parent().unwrap()).unwrap();
            std::fs::write(&ytdlp, "").unwrap();
            assert_eq!(sidecars.deno(), Err(ResolveError::MissingDeno));
            let deno = dir.path().join(format!("deno{suffix}"));
            std::fs::write(&deno, "").unwrap();
            assert_eq!(sidecars.deno(), Ok(deno.clone()));
            std::fs::remove_file(ytdlp).unwrap();
            std::fs::remove_file(deno).unwrap();
        }
    }

    #[tokio::test]
    async fn hands_back_the_output_of_a_finished_run() {
        let output = Sidecars::default()
            .execute(
                &cmd(),
                args(&["/d", "/c", "echo out& echo err>&2& exit 3"]),
                TIMEOUT,
                false,
            )
            .await
            .unwrap();

        assert!(!output.success);
        assert!(output.stdout.starts_with(b"out"));
        assert!(output.stderr.starts_with(b"err"));
    }

    /// Deno is started by yt-dlp, so it only gets what yt-dlp's children
    /// inherit.
    #[tokio::test]
    async fn a_run_hands_the_v8_flags_down_to_the_processes_it_starts() {
        let output = Sidecars::default()
            .execute(
                &cmd(),
                args(&["/d", "/c", "cmd", "/d", "/c", "echo %DENO_V8_FLAGS%"]),
                TIMEOUT,
                false,
            )
            .await
            .unwrap();

        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "--optimize-for-size,--single-threaded-gc"
        );
    }

    /// yt-dlp gives up on a challenge if Deno prints anything to stderr, as it
    /// does for a flag it does not know. Guards a new Deno version.
    #[tokio::test]
    async fn the_bundled_deno_takes_the_v8_flags_in_silence() {
        let sidecars = Sidecars::bundled();
        let deno = sidecars.deno().expect("the pinned sidecars are fetched");

        let output = sidecars
            .execute(&deno, args(&["eval", "--no-config", "0"]), TIMEOUT, false)
            .await
            .unwrap();

        assert!(output.success);
        assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    }

    #[tokio::test]
    async fn a_timeout_kills_the_whole_tree() {
        let dir = tempfile::tempdir().unwrap();
        let (lock, ready) = (dir.path().join("lock"), dir.path().join("ready"));
        std::fs::write(&lock, "").unwrap();
        let sidecars = Sidecars::default();

        let outcome = sidecars
            .execute(
                &cmd(),
                holding_the_file(&lock, &ready),
                Duration::from_secs(15),
                false,
            )
            .await;

        assert_eq!(outcome.err(), Some(ResolveError::TimedOut));
        assert!(ready.exists(), "the tree never started before the timeout");
        wait_until("the timed-out run to let go of its file", || {
            released(&lock)
        })
        .await;
    }

    #[tokio::test]
    async fn a_dropped_run_kills_the_whole_tree() {
        let dir = tempfile::tempdir().unwrap();
        let (lock, ready) = (dir.path().join("lock"), dir.path().join("ready"));
        std::fs::write(&lock, "").unwrap();
        let sidecars = Sidecars::default();

        let program = cmd();
        let mut run =
            Box::pin(sidecars.execute(&program, holding_the_file(&lock, &ready), TIMEOUT, false));
        // The run itself has time to spare: drop it only once its tree is there.
        tokio::select! {
            () = wait_until("the run's tree to hold its file", || ready.exists()) => {}
            outcome = &mut run => {
                panic!("the run ended before its tree started: {:?}", outcome.err())
            }
        }
        drop(run);

        wait_until("the dropped run's tree to let go of its file", || {
            released(&lock)
        })
        .await;
    }

    #[tokio::test]
    async fn a_shutdown_kills_the_whole_tree_and_refuses_new_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (lock, ready) = (dir.path().join("lock"), dir.path().join("ready"));
        std::fs::write(&lock, "").unwrap();
        let sidecars = Arc::new(Sidecars::default());
        let running = sidecars.clone();
        let script = holding_the_file(&lock, &ready);
        let run =
            tokio::spawn(async move { running.execute(&cmd(), script, TIMEOUT, false).await });
        wait_until("the run's tree to hold its file", || ready.exists()).await;

        sidecars.shut_down();

        assert_eq!(run.await.unwrap().err(), Some(ResolveError::Closed));
        let refused = sidecars.execute(&cmd(), Vec::new(), TIMEOUT, false).await;
        assert_eq!(refused.err(), Some(ResolveError::Closed));
        wait_until("the shut-down run's tree to let go of its file", || {
            released(&lock)
        })
        .await;
    }
}
