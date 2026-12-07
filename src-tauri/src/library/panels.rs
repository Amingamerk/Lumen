//! How wide the user left the two side panels, in CSS pixels.

use serde::{Deserialize, Serialize};

use super::{Library, LibraryError};

const SETTING: &str = "panel_widths";

/// The range and starting width of one panel. Mirrored in
/// `src/lib/stores/panels.svelte.ts`.
struct Limits {
    min: u32,
    max: u32,
    default: u32,
}

impl Limits {
    fn clamp(&self, width: u32) -> u32 {
        width.clamp(self.min, self.max)
    }
}

const LEFT: Limits = Limits {
    min: 220,
    max: 420,
    default: 264,
};
const RIGHT: Limits = Limits {
    min: 280,
    max: 480,
    default: 320,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelWidths {
    /// The library panel.
    pub left: u32,
    /// The Queue.
    pub right: u32,
}

impl Default for PanelWidths {
    fn default() -> Self {
        Self {
            left: LEFT.default,
            right: RIGHT.default,
        }
    }
}

impl PanelWidths {
    fn clamped(self) -> Self {
        Self {
            left: LEFT.clamp(self.left),
            right: RIGHT.clamp(self.right),
        }
    }
}

impl Library {
    /// The widths last kept, or the starting ones.
    pub fn panel_widths(&self) -> Result<PanelWidths, LibraryError> {
        let kept = self
            .setting(SETTING)?
            .and_then(|value| serde_json::from_str::<PanelWidths>(&value).ok());
        Ok(kept.map_or_else(PanelWidths::default, PanelWidths::clamped))
    }

    /// Keeps `widths`, brought inside each panel's range, and returns what was kept.
    pub fn set_panel_widths(&self, widths: PanelWidths) -> Result<PanelWidths, LibraryError> {
        let kept = widths.clamped();
        let value = serde_json::json!(kept).to_string();
        self.set_setting(SETTING, &value)?;
        Ok(kept)
    }
}

#[cfg(test)]
mod tests {
    use super::PanelWidths;
    use crate::library::testing::{library_at, reopen};

    fn widths(left: u32, right: u32) -> PanelWidths {
        PanelWidths { left, right }
    }

    #[test]
    fn panels_start_at_their_default_widths() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("lumen.db"));

        assert_eq!(library.panel_widths().unwrap(), widths(264, 320));
    }

    #[test]
    fn panel_widths_are_kept_between_launches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);

        assert_eq!(
            library.set_panel_widths(widths(300, 400)).unwrap(),
            widths(300, 400)
        );
        drop(library);

        assert_eq!(reopen(&path).panel_widths().unwrap(), widths(300, 400));
    }

    #[test]
    fn a_width_outside_a_panels_range_is_brought_inside_it() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("lumen.db"));

        assert_eq!(
            library.set_panel_widths(widths(10, 5_000)).unwrap(),
            widths(220, 480)
        );
        assert_eq!(library.panel_widths().unwrap(), widths(220, 480));
        assert_eq!(
            library.set_panel_widths(widths(5_000, 0)).unwrap(),
            widths(420, 280)
        );
    }

    #[test]
    fn a_stored_value_that_cannot_be_read_gives_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("lumen.db"));

        for stored in ["wide", r#"{"left":-3,"right":320}"#, "{}"] {
            library.set_setting("panel_widths", stored).unwrap();
            assert_eq!(
                library.panel_widths().unwrap(),
                widths(264, 320),
                "{stored}"
            );
        }

        // A range that has since shrunk applies to what was stored before.
        library
            .set_setting("panel_widths", r#"{"left":900,"right":320}"#)
            .unwrap();
        assert_eq!(library.panel_widths().unwrap(), widths(420, 320));
    }
}
