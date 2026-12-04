//! Copies of the library: one a day, one before a migration, one on request.
//! The rules live in `library::backup`; this only runs them off the UI thread
//! and says so when one fails.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use super::IpcError;
use super::library::{LibraryHandle, blocking, open_shared};
use crate::library::{Backups, Library};

/// Sent to the UI with the reason, in words, when a copy failed.
pub const BACKUP_FAILED: &str = "library-backup-failed";

/// The folder inside the app's local data folder.
const FOLDER: &str = "backups";
/// The daily copy waits this long after start, so it never competes with it.
const START_DELAY: Duration = Duration::from_secs(20);

/// Where copies go, and the failure the UI has not been told of yet.
#[derive(Clone)]
pub struct BackupHandle {
    /// `None` for a `--list` run: its throwaway library is never copied.
    backups: Option<Backups>,
    problem: Arc<Mutex<Option<String>>>,
}

impl BackupHandle {
    fn backups(&self) -> Result<&Backups, IpcError> {
        self.backups
            .as_ref()
            .ok_or_else(|| IpcError::LibraryUnavailable("a --list run keeps no backups".to_owned()))
    }

    fn remember(&self, message: String) {
        *self.problem.lock().unwrap_or_else(PoisonError::into_inner) = Some(message);
    }

    fn take(&self) -> Option<String> {
        self.problem
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// The folder for this run's copies. A `--list` run uses a throwaway library
/// in the temp folder, so it gets none and the user's folder stays theirs.
pub fn folder_for(list: bool, data_dir: &Path) -> Option<Backups> {
    (!list).then(|| Backups::new(data_dir.join(FOLDER)))
}

/// Takes the copy made before a migration into account and, a little after
/// start, makes the day's copy in the background.
pub fn start<R: Runtime>(
    app: &AppHandle<R>,
    backups: Option<Backups>,
    startup_problem: Option<String>,
) {
    let handle = BackupHandle {
        backups,
        problem: Arc::new(Mutex::new(None)),
    };
    if let Some(message) = startup_problem {
        eprintln!("lumen: the backup before a migration failed: {message}");
        handle.remember(message);
    }
    app.manage(handle.clone());
    let (Some(backups), Some(library)) = (handle.backups.clone(), open_shared(app)) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(START_DELAY).await;
        let task = tauri::async_runtime::spawn_blocking(move || run_daily(&library, &backups));
        if let Ok(Some(message)) = task.await {
            eprintln!("lumen: the daily backup failed: {message}");
            handle.remember(message.clone());
            // Nobody listening yet is fine: the UI asks for what it missed.
            let _ = app.emit(BACKUP_FAILED, message);
        }
    });
}

/// The day's copy. The reason, if it failed.
fn run_daily(library: &Library, backups: &Backups) -> Option<String> {
    library
        .back_up_daily(backups)
        .err()
        .map(|error| error.to_string())
}

/// Copies the library now. Answers with the name of the new file.
#[tauri::command]
pub async fn back_up_library(
    library: State<'_, LibraryHandle>,
    backups: State<'_, BackupHandle>,
) -> Result<String, IpcError> {
    let library = library.inner().clone();
    let backups = backups.inner().clone();
    blocking(move || {
        let path = library.library()?.back_up(backups.backups()?)?;
        Ok(path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default())
    })
    .await
}

/// Shows the folder of copies in Explorer, making it first if there is none.
#[tauri::command]
pub fn open_backups_folder(backups: State<'_, BackupHandle>) -> Result<(), IpcError> {
    let folder = backups.backups()?.dir();
    std::fs::create_dir_all(folder).map_err(crate::library::BackupError::from)?;
    // Explorer is not waited for: it answers with a code that means nothing here.
    std::process::Command::new(explorer())
        .arg(folder)
        .spawn()
        .map_err(crate::library::BackupError::from)?;
    Ok(())
}

/// Explorer by its full path, so no program of that name earlier on the search
/// path is started instead.
fn explorer() -> PathBuf {
    let windows =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    windows.join("explorer.exe")
}

/// A failure the UI was not listening for, once.
#[tauri::command]
pub fn take_backup_problem(backups: State<'_, BackupHandle>) -> Option<String> {
    backups.take()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::testing::{library_at, song};

    #[test]
    fn a_list_run_gets_no_backup_folder_and_a_normal_run_one_in_its_data_folder() {
        let data = Path::new("data");

        assert_eq!(folder_for(true, data), None);
        assert_eq!(
            folder_for(false, data).unwrap().dir(),
            Path::new("data").join("backups")
        );
    }

    #[test]
    fn the_daily_copy_is_made_once_and_a_failure_is_given_as_words() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("library.db"));
        library.like(&song(1)).unwrap();
        let backups = Backups::new(dir.path().join("backups"));

        assert_eq!(run_daily(&library, &backups), None);
        assert_eq!(run_daily(&library, &backups), None);
        assert_eq!(backups.list().len(), 1);

        let blocked = dir.path().join("in-the-way");
        std::fs::write(&blocked, "x").unwrap();
        let problem = run_daily(&library, &Backups::new(blocked)).unwrap();
        assert!(problem.contains("backups folder"), "{problem}");
    }

    #[test]
    fn explorer_is_started_by_its_full_path() {
        let path = explorer();

        assert!(path.is_absolute(), "{path:?}");
        assert!(path.ends_with("explorer.exe"));
    }

    #[test]
    fn a_failure_is_told_once() {
        let handle = BackupHandle {
            backups: None,
            problem: Arc::default(),
        };
        assert_eq!(handle.take(), None);

        handle.remember("disk full".to_owned());

        assert_eq!(handle.take().as_deref(), Some("disk full"));
        assert_eq!(handle.take(), None);
    }

    #[test]
    fn a_list_run_refuses_a_backup() {
        let handle = BackupHandle {
            backups: None,
            problem: Arc::default(),
        };
        assert!(handle.backups().is_err());
    }
}
