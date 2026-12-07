use std::path::PathBuf;

/// The Windows file explorer by its full path, so a same-named executable on
/// the search path or in the working directory cannot be started instead.
pub(crate) fn explorer() -> PathBuf {
    let windows =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    windows.join("explorer.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_is_started_by_its_full_path() {
        let path = explorer();

        assert!(path.is_absolute(), "{path:?}");
        assert!(path.ends_with("explorer.exe"));
    }
}
