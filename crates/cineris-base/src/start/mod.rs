//! The one way the harness starts a process and makes a pipe (since the
//! signed approvals' part "the default list", the owner's choice of route
//! (B), [decision 0044](../../../../docs/decisions/0044-the-harness-closes-its-token-s-default-list-and-starts-every-process-under-an-impersonation.md)).
//!
//! On Windows the harness closes its own process to the user's other
//! programs (`cineris_sandbox::harden`), and since this part it closes its
//! token's default access list too ([`close_default_list`]): every object
//! the process makes afterwards without a list of its own, every thread the
//! system's pool makes in it among them, takes the closed list from its
//! making. A process started plainly, or a pipe made plainly, would take it
//! too, and then could not open its own token, make a named object or have
//! its pipes opened by name: so every start and every pipe goes through
//! here.
//!
//! - **[`spawn`]** starts a standard library `Command` with the starting
//!   thread impersonating a duplicate of the harness's token whose default
//!   list is the original one, suspended; then stops impersonating, sets
//!   the child's own token's default list back to the original, and lets
//!   the child run (`NtResumeProcess` on the handle the start gave). The
//!   pipes the start makes for `Stdio::piped()` are made under the
//!   impersonation, with the original list. What the child starts, and
//!   every object it makes, has the user's own lists, as before. **Its own
//!   process and first thread keep the closed list**: the user's other
//!   programs may wait on them, ask the limited questions, end the process
//!   and suspend it, and nothing else; the harness keeps the handle the
//!   start gave it, with every right but changing the lists.
//! - **[`spawn_suspended`]** (Windows) is the same, the child left
//!   suspended, for a caller that puts it in a job first.
//! - **[`pipe`]** is `std::io::pipe` made under the same impersonation.
//!
//! Where the list is not closed (on Linux; on Windows before
//! [`close_default_list`], or in a process that never calls it), each is
//! the plain call. The workspace's lints refuse the standard library's
//! spawning calls and `std::io::pipe` (`clippy.toml`), so a new start
//! comes here.
//!
//! The creation flags of a start are given here ([`Flags`]), not set on
//! the command: the standard library has no way to read back what a
//! command was given, and a suspended start adds its own.

#![allow(
    clippy::disallowed_types,
    reason = "the harness's one start: it takes the command its caller built, and starts it"
)]

use std::io::{self, PipeReader, PipeWriter};
use std::process::{Child, Command};

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{Suspended, close_default_list, default_list_closed, spawn_suspended};

/// The creation flags a process is started with on Windows (the
/// `dwCreationFlags` of `CreateProcessW`). Nothing elsewhere.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags(u32);

impl Flags {
    /// None of them.
    pub const NONE: Self = Self(0);

    /// A console of its own that has no window, never the harness's
    /// (`CREATE_NO_WINDOW`): a program on the harness's console could read
    /// what the person types there (a password among it), type into a
    /// question the harness asks, or draw a prompt of its own (the signed
    /// approvals' part "commands without the harness's console"). Every
    /// program the harness starts that may run a project's code or the
    /// model's is started so.
    pub const NO_CONSOLE: Self = Self(0x0800_0000);

    /// The flags `raw` names, as `CreateProcessW` reads them.
    #[cfg(windows)]
    #[must_use]
    pub const fn windows(raw: u32) -> Self {
        Self(raw)
    }

    /// The flags as `CreateProcessW` reads them.
    #[cfg(windows)]
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// Starts `command`, with `flags` on Windows: the harness's one way to
/// start a process (the module's documentation).
///
/// # Errors
///
/// When the process could not be started, or, on Windows with the default
/// list closed, when the impersonation, the child's default list or its
/// resume failed; a child started and not resumed is ended and waited for
/// first, never left suspended.
#[cfg(windows)]
pub fn spawn(command: &mut Command, flags: Flags) -> io::Result<Child> {
    spawn_suspended(command, flags)?.resume()
}

/// Starts `command` (`flags` are Windows's alone).
///
/// # Errors
///
/// When the process could not be started.
#[cfg(not(windows))]
#[allow(
    clippy::disallowed_methods,
    reason = "the one start of the harness's, which the lint sends every other here"
)]
pub fn spawn(command: &mut Command, flags: Flags) -> io::Result<Child> {
    let _ = flags;
    command.spawn()
}

/// A pipe: `std::io::pipe`, made on Windows under the impersonation of
/// [`spawn`] while the default list is closed, so that it has the user's
/// own list and its other end opens.
///
/// # Errors
///
/// When the system could not make it, or the impersonation failed.
pub fn pipe() -> io::Result<(PipeReader, PipeWriter)> {
    #[cfg(windows)]
    {
        windows::pipe()
    }
    #[cfg(not(windows))]
    {
        plain_pipe()
    }
}

/// `std::io::pipe` itself.
#[allow(
    clippy::disallowed_methods,
    reason = "the one pipe of the harness's, which the lint sends every other here"
)]
fn plain_pipe() -> io::Result<(PipeReader, PipeWriter)> {
    std::io::pipe()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A start through here is a start: its output comes back through a
    /// pipe the start made, and its exit code is its own.
    #[test]
    fn sys_a_start_runs_the_program() {
        #[cfg(windows)]
        let mut command = {
            let mut command = Command::new("cmd.exe");
            command.args(["/d", "/c", "echo started&& exit 3"]);
            command
        };
        #[cfg(not(windows))]
        let mut command = {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", "echo started; exit 3"]);
            command
        };
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        let child = spawn(&mut command, Flags::NO_CONSOLE).unwrap();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "started");
    }

    /// A pipe made here carries what is written to it.
    #[test]
    fn a_pipe_carries_bytes() {
        use std::io::{Read as _, Write as _};
        let (mut reader, mut writer) = pipe().unwrap();
        writer.write_all(b"through").unwrap();
        drop(writer);
        let mut read = String::new();
        reader.read_to_string(&mut read).unwrap();
        assert_eq!(read, "through");
    }

    /// The flags are what `CreateProcessW` reads.
    #[test]
    fn no_console_is_create_no_window() {
        assert_eq!(Flags::NO_CONSOLE, Flags(0x0800_0000));
        assert_eq!(Flags::default(), Flags::NONE);
    }
}
