//! The log file lives in `lumen-core`; only showing its folder is Windows
//! desktop code: the file explorer, started by its full path.

use std::io;
use std::path::Path;

pub use lumen_core::logging::*;

/// Makes the log folder if it is missing and shows it in the file explorer.
pub fn open_folder(logs: &Logs) -> io::Result<()> {
    logs.show_folder_with(|dir| {
        // Not waited for: the explorer's exit code says nothing about success.
        logs_folder_command(dir).spawn().map(drop)
    })
}

fn logs_folder_command(dir: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(crate::shell::explorer());
    command.arg(dir);
    command
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn the_logs_folder_opener_uses_explorer_from_system_root() {
        let command = logs_folder_command(Path::new("logs"));
        let program = Path::new(command.get_program());
        let windows = std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);

        assert!(program.is_absolute(), "{program:?}");
        assert_eq!(program, windows.join("explorer.exe"));
    }
}
