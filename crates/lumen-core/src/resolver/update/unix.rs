//! Linux/Unix asset naming and executable permissions for yt-dlp updates.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Installed binary name on Unix (no `.exe` suffix).
pub const PROGRAM_NAME: &str = "yt-dlp";

/// Returns the yt-dlp GitHub release asset name for a Linux CPU architecture.
pub fn linux_asset_name(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("yt-dlp_linux"),
        "aarch64" => Some("yt-dlp_linux_aarch64"),
        _ => None,
    }
}

/// Returns the yt-dlp release asset name for the host CPU architecture.
pub fn current_linux_asset() -> Option<&'static str> {
    linux_asset_name(std::env::consts::ARCH)
}

/// Marks a downloaded Unix yt-dlp binary executable (`0755`).
pub fn set_executable(path: &Path) -> io::Result<()> {
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_linux_architectures_to_release_assets() {
        assert_eq!(linux_asset_name("x86_64"), Some("yt-dlp_linux"));
        assert_eq!(linux_asset_name("aarch64"), Some("yt-dlp_linux_aarch64"));
        assert_eq!(linux_asset_name("riscv64"), None);
    }

    #[test]
    fn sets_executable_mode_0755() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join(PROGRAM_NAME);
        fs::write(&bin, b"#!/bin/sh\n").unwrap();
        set_executable(&bin).unwrap();
        let mode = fs::metadata(&bin).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }
}
