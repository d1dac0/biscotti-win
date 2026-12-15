//! Child processes that never open a console window.
//!
//! The release exe is a GUI-subsystem app with no console. Windows gives every
//! console child (`tasklist`, `cmd.exe`) its own window unless it is started
//! with `CREATE_NO_WINDOW`, so each spawn would flash a black window.

use std::ffi::OsStr;
use std::process::Command;

/// `CREATE_NO_WINDOW` from the Win32 process creation flags.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A `Command` for `program` that starts without a console window.
pub fn hidden_command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn hidden_command_still_runs_and_captures_output() {
        let output = hidden_command("cmd.exe")
            .args(["/C", "echo", "hidden"])
            .output()
            .expect("cmd.exe should start without a console window");
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "hidden");
    }
}
