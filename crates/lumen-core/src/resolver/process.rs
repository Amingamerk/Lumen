//! Running the bundled yt-dlp. yt-dlp starts processes of its own (its own
//! bootloader and Deno), so ending a run early ends the whole process tree.

use std::ffi::OsString;
use std::future::Future;
#[cfg(windows)]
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
#[cfg(windows)]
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
    /// folder, Deno as one file. A development build also looks in `source_tree`
    /// (the app crate's `binaries` folder), where Deno has Tauri's target-triple
    /// name; a release build passes none.
    pub fn bundled(source_tree: Option<PathBuf>) -> Self {
        let mut places = Vec::new();
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.to_owned()))
        {
            #[cfg(windows)]
            places.push((dir, ".exe"));
            #[cfg(unix)]
            places.push((dir, ""));
        }
        if let Some(dir) = source_tree {
            #[cfg(windows)]
            places.push((dir, "-x86_64-pc-windows-msvc.exe"));
            #[cfg(unix)]
            places.push((dir, ""));
        }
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
        #[cfg(windows)]
        const NAME: &str = "yt-dlp.exe";
        #[cfg(unix)]
        const NAME: &str = "yt-dlp";
        self.places
            .iter()
            .map(|(dir, _)| dir.join("yt-dlp").join(NAME))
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
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        #[cfg(unix)]
        command.process_group(0);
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

/// A shared yt-dlp runs as the one it points to.
impl<T: YtDlp> YtDlp for Arc<T> {
    fn deno(&self) -> Result<PathBuf, ResolveError> {
        (**self).deno()
    }

    fn run(
        &self,
        args: Vec<OsString>,
    ) -> impl Future<Output = Result<ProcessOutput, ResolveError>> + Send {
        (**self).run(args)
    }

    fn report(&self, ran: Option<&Path>, health: Health) {
        (**self).report(ran, health);
    }

    fn shut_down(&self) {
        (**self).shut_down();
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
#[cfg(windows)]
fn in_use(error: &std::io::Error) -> bool {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    matches!(
        error.raw_os_error(),
        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
    )
}

#[cfg(unix)]
fn in_use(_error: &std::io::Error) -> bool {
    false
}

/// Returns once the tree is gone.
#[cfg(windows)]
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

/// Signals the entire process group created with `process_group(0)`.
#[cfg(unix)]
fn kill_tree(pid: u32) {
    let _ = std::process::Command::new("kill")
        .args(["-9", "--", &format!("-{pid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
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

#[cfg(all(test, windows))]
#[path = "process_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "process_unix_tests.rs"]
mod unix_tests;
