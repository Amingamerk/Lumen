//! A switch in Settings that is on unless the user turned it off, kept in the
//! library.

use crate::library::{Library, LibraryError};

/// The setting a switch is kept under.
#[derive(Debug, Clone, Copy)]
pub(super) struct KeptSwitch(pub &'static str);

impl KeptSwitch {
    /// On without a library, or one that cannot be read.
    pub fn enabled_in(self, library: Option<&Library>) -> bool {
        library
            .and_then(|library| library.setting(self.0).ok().flatten())
            .is_none_or(|value| value != "off")
    }

    pub fn keep(self, library: &Library, enabled: bool) -> Result<(), LibraryError> {
        library.set_setting(self.0, if enabled { "on" } else { "off" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::testing::memory;

    #[test]
    fn a_switch_is_on_until_it_is_kept_off_and_leaves_the_others_alone() {
        let (library, _) = memory();
        let (one, other) = (KeptSwitch("one"), KeptSwitch("other"));
        assert!(one.enabled_in(None));
        assert!(one.enabled_in(Some(&library)));

        one.keep(&library, false).unwrap();
        assert!(!one.enabled_in(Some(&library)));
        assert!(other.enabled_in(Some(&library)));

        one.keep(&library, true).unwrap();
        assert!(one.enabled_in(Some(&library)));
    }
}
