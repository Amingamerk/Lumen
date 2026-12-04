//! What the user is told when Lumen cannot start. Release builds have no
//! console, so without this the app just does not open. Each known failure has
//! a fixed text: nothing from the error itself reaches the box, which keeps
//! secrets and user paths out of it. The error goes to the log.

use std::sync::{Arc, Mutex};

/// The ways starting is known to fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// `libmpv-2.dll` is missing or cannot be loaded.
    Libmpv,
    /// libmpv loaded but would not start.
    Player,
    /// The app's data or cache folders could not be set up.
    Folders,
    /// The window could not be created, usually because WebView2 is missing.
    Window,
    /// Anything else.
    Unexpected,
}

impl Failure {
    /// What went wrong, in words for the user.
    pub fn text(self) -> &'static str {
        match self {
            Self::Libmpv => {
                "Lumen cannot start because its audio library (libmpv-2.dll) is missing or cannot be loaded. Reinstalling Lumen restores it."
            }
            Self::Player => {
                "Lumen cannot start because its audio player would not start. Restarting Windows or reinstalling Lumen may help."
            }
            Self::Folders => "Lumen cannot start because it could not set up its data folders.",
            Self::Window => {
                "Lumen cannot start because its window could not be created. Check that Microsoft Edge WebView2 is installed."
            }
            Self::Unexpected => "Lumen cannot start because of an unexpected error.",
        }
    }
}

/// The text of the message box: the failure, and where the log is. The folder
/// is named with the variable, not the user's own path.
pub fn message(failure: Failure, identifier: &str) -> String {
    format!(
        "{}\n\nThe details are in the log folder:\n%LOCALAPPDATA%\\{identifier}\\logs",
        failure.text()
    )
}

/// Which stage of the setup failed, noted as it fails: Tauri hands the setup
/// error back boxed, so the stage cannot be read from it afterwards.
#[derive(Clone, Default)]
pub struct Stages(Arc<Mutex<Option<Failure>>>);

impl Stages {
    /// Passes `result` on, noting `failure` if it is an error.
    pub fn mark<T, E>(&self, failure: Failure, result: Result<T, E>) -> Result<T, E> {
        if result.is_err() {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(failure);
        }
        result
    }

    fn failed(&self) -> Option<Failure> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The failure behind `error`: the stage that was marked, or else a guess from
/// where Tauri stopped.
pub fn classify(error: &tauri::Error, stages: &Stages) -> Failure {
    if let Some(failure) = stages.failed() {
        return failure;
    }
    match error {
        tauri::Error::Setup(_) | tauri::Error::Anyhow(_) => Failure::Unexpected,
        _ => Failure::Window,
    }
}

/// Fails with [`Failure::Libmpv`] if the library cannot be loaded.
pub fn require_libmpv(load: impl FnOnce() -> bool) -> Result<(), Failure> {
    if load() { Ok(()) } else { Err(Failure::Libmpv) }
}

/// Loads `libmpv-2.dll` ahead of its first use. The app links it delay-loaded
/// (see `build.rs`), so a missing library reaches this check instead of ending
/// the process before `main` with a system error. The library stays loaded.
pub fn load_libmpv() -> bool {
    use windows::Win32::System::LibraryLoader::LoadLibraryW;
    use windows::core::w;

    // SAFETY: a plain library name, searched for beside the app first.
    match unsafe { LoadLibraryW(w!("libmpv-2.dll")) } {
        Ok(_) => true,
        Err(error) => {
            tracing::error!("libmpv-2.dll could not be loaded: {error}");
            false
        }
    }
}

/// Shows `text` in a native message box and waits for it to be closed.
pub fn show(text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    use windows::core::{HSTRING, w};

    // SAFETY: both texts outlive the call, and there is no owner window.
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("Lumen"),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Failure; 5] = [
        Failure::Libmpv,
        Failure::Player,
        Failure::Folders,
        Failure::Window,
        Failure::Unexpected,
    ];

    #[test]
    fn every_failure_has_its_own_text() {
        for (i, a) in ALL.iter().enumerate() {
            assert!(a.text().starts_with("Lumen cannot start"), "{a:?}");
            for b in &ALL[i + 1..] {
                assert_ne!(a.text(), b.text());
            }
        }
    }

    #[test]
    fn the_box_names_the_failure_and_the_log_folder_without_a_user_path() {
        for failure in ALL {
            let text = message(failure, "dev.lumen.player");

            assert!(text.contains(failure.text()), "{text}");
            assert!(
                text.contains("%LOCALAPPDATA%\\dev.lumen.player\\logs"),
                "{text}"
            );
            assert!(!text.contains(":\\Users"), "{text}");
        }
    }

    #[test]
    fn a_marked_stage_names_the_failure() {
        let stages = Stages::default();
        let error = tauri::Error::Setup(Box::<dyn std::error::Error>::from("boom").into());

        let result: Result<(), &str> = stages.mark(Failure::Player, Err("boom"));

        assert!(result.is_err());
        assert_eq!(classify(&error, &stages), Failure::Player);
    }

    #[test]
    fn a_stage_that_worked_is_not_noted() {
        let stages = Stages::default();
        let error = tauri::Error::Setup(Box::<dyn std::error::Error>::from("boom").into());

        let result: Result<u8, &str> = stages.mark(Failure::Player, Ok(1));

        assert_eq!(result, Ok(1));
        assert_eq!(classify(&error, &stages), Failure::Unexpected);
    }

    #[test]
    fn an_error_outside_the_setup_is_a_window_failure() {
        let error = tauri::Error::WindowLabelAlreadyExists("main".into());

        assert_eq!(classify(&error, &Stages::default()), Failure::Window);
    }

    #[test]
    fn libmpv_that_cannot_be_loaded_is_a_failure() {
        assert_eq!(require_libmpv(|| false), Err(Failure::Libmpv));
        assert_eq!(require_libmpv(|| true), Ok(()));
    }
}
