//! The user's switch for playing through Spotify's web player.

use std::sync::atomic::{AtomicBool, Ordering};

use super::super::switch::KeptSwitch;
use crate::library::{Library, LibraryError};

/// The switch is kept in the library under this setting.
const SETTING: KeptSwitch = KeptSwitch("spotify_web_playback");

/// The user's switch for playing through the web player. Off, the app acts as
/// if no playback account were connected, so the player window never opens.
pub(super) struct Switch(AtomicBool);

impl Switch {
    /// On unless the user turned it off.
    pub(super) fn load(library: Option<&Library>) -> Self {
        Self(AtomicBool::new(SETTING.enabled_in(library)))
    }

    /// Keeps the choice, and takes it up once it is kept.
    pub(super) fn keep(&self, library: &Library, enabled: bool) -> Result<(), LibraryError> {
        SETTING.keep(library, enabled)?;
        self.0.store(enabled, Ordering::SeqCst);
        Ok(())
    }

    pub(super) fn on(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// Whether the web player may be used, with an account that is `usable`.
    pub(super) fn allows(&self, usable: bool) -> bool {
        self.on() && usable
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::testing::library_at;

    #[test]
    fn web_playback_is_on_unless_turned_off_and_the_choice_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let switch = Switch::load(Some(&library));
        assert!(switch.allows(true));
        assert!(!switch.allows(false));

        switch.keep(&library, false).unwrap();

        assert!(!switch.allows(true));
        drop(library);
        let (library, _) = library_at(&path);
        assert!(!Switch::load(Some(&library)).allows(true));
        Switch::load(Some(&library)).keep(&library, true).unwrap();
        assert!(Switch::load(Some(&library)).allows(true));
        assert!(Switch::load(None).allows(true));
    }
}
