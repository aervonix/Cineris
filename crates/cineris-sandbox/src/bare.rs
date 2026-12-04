//! A bare child: the harness's own program, started under an internal
//! subcommand to run code nobody has approved, with as little as the system
//! lets a process be started with, and shedding the rest itself before it
//! reads anything (`docs/steps/29/answered.md`, "How the model's code
//! runs").
//!
//! - [`Bare`] is the parent's side: what the child is started with, and
//!   [`Bare::start`], which starts it as a [`Tree`] of its own.
//! - [`shed`] is the child's side: the first thing its subcommand calls,
//!   before it reads its input. It fails closed: a child that cannot shed
//!   runs nothing.
//!
//! # What the child is started with
//!
//! | | Linux | Windows |
//! |---|---|---|
//! | Environment | None at all | None at all |
//! | Working folder | An empty folder of its own, removed after it ([`Folder`]) | The same |
//! | Handles | Its three standard streams, each a pipe. Every other descriptor is marked to close as it starts, whatever made it | Its three standard streams, each a pipe. The standard library makes every handle it opens not inheritable, and makes the three inheritable only for the start, under its own lock; nothing in the harness makes a handle inheritable |
//! | Console | None: a session of its own, with no terminal | One of its own, with no window (`CREATE_NO_WINDOW`), never the harness's |
//! | Processes | One: [`shed`] refuses every new process | One: the Job Object refuses a second |
//! | Memory | Its address space held to the cap and [`ADDRESS_SLACK`] more | The cap, for everything the job's processes commit |
//! | Confinement | Where the sandbox enforces, the [`Launcher::bare`]: no write root, no network, reads of its own file and the system's libraries alone | None in the first release |
//!
//! # What it sheds ([`shed`])
//!
//! **On Linux,** with or without Landlock, which only the kernel's age
//! decides:
//!
//! - every descriptor above its standard streams is closed, and it may hold
//!   at most [`MAX_FILES`] at once;
//! - it is kept from gaining privileges (`PR_SET_NO_NEW_PRIVS`), and leaves
//!   no core file;
//! - a seccomp filter of its own refuses, with `EPERM`:
//!   - running a program (`execve`, `execveat`);
//!   - every socket call (`socket`, `socketpair`, `connect`, `bind`,
//!     `listen`, the `accept`s, the `send`s and `recv`s, the socket
//!     options, `shutdown`);
//!   - a new process: `fork`, `vfork`, and `clone` without `CLONE_THREAD`
//!     (a thread is still made: the engine runs a script on one);
//!   - reaching another process: `ptrace`, `process_vm_readv` and
//!     `process_vm_writev`, `kcmp`, the `pidfd` calls, and a signal to any
//!     process but itself (`kill`, `tgkill`, `tkill`, the `sigqueueinfo`s),
//!     and another process's limits (`prlimit64`);
//!   - writing a file: an open for writing, for creating or for truncating,
//!     and every call that makes, removes, renames, links or changes a
//!     file's mode, owner, times or extended attributes;
//!   - a new namespace, `io_uring`, the keyrings, `bpf`, `perf_event_open`,
//!     `userfaultfd`, and pushing characters into a terminal;
//! - `clone3` and `openat2` are answered as missing (`ENOSYS`), because
//!   their flags are in memory a filter cannot read: the C library then
//!   falls back to `clone` and `openat`, whose flags it can;
//! - on x86-64 every call of the x32 table kills the process, and a call
//!   of another architecture's table does on every architecture.
//!
//! **On Windows,** the process lowers its own token to low integrity, so
//! that it can open none of the user's files or folders for writing, nor
//! the user's other processes, and it reads the level back.
//!
//! # What an escape from the script engine there could still reach
//!
//! - **Linux, where Landlock enforces:** nothing but its own report: no
//!   file of the user's to read, no write, no network, no other process.
//! - **Linux without Landlock:** the user's files, to read and put in the
//!   report; no write, no network, no other process.
//! - **Windows:** the user's files, to read, and the network; no write, and
//!   no other process.
//!
//! It never reaches the harness's memory on any of them: a signal, a trace
//! and a read of another process's memory are refused by the filter on
//! Linux, and by the integrity level on Windows.

#![allow(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "this is where the bare child is started and its folder made and removed: every \
              call here is short, and the caller runs them where blocking is allowed"
)]

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::launch::Launcher;
use crate::tree::{Guard, Limits, Output, OutputStop, Tree};

/// How much address space a bare child may have on Linux beyond its memory
/// cap: its program's own mappings, its threads' stacks and the C library's
/// arenas, which reserve far more than they use.
pub const ADDRESS_SLACK: u64 = 1 << 30;

/// The most descriptors a bare child may hold at once on Linux, once it
/// has shed.
pub const MAX_FILES: u64 = 256;

/// A bare child to start: the program, its arguments (the internal
/// subcommand), and the cap on its memory.
#[derive(Debug, Clone)]
pub struct Bare {
    program: PathBuf,
    arguments: Vec<OsString>,
    memory: u64,
    launcher: Option<Launcher>,
    within: Option<PathBuf>,
}

/// A bare child that has started.
///
/// **End the tree before dropping the folder.** On Windows a folder that a
/// running process works in cannot be removed. Dropping the whole of this
/// does it in that order: the tree first.
#[derive(Debug)]
pub struct Started {
    /// The child, as a tree of its own that allows one process.
    pub tree: Tree,
    /// Its standard input, with what it is to be given.
    pub input: Input,
    /// Its standard output, and what stops a read of it.
    pub stdout: (Output, OutputStop),
    /// Its standard error, and what stops a read of it.
    pub stderr: (Output, OutputStop),
    /// Its working folder, removed when dropped.
    pub folder: Folder,
}

/// A bare child's standard input, and the bytes it is to be given:
/// [`send`](Self::send) writes them and closes it.
#[derive(Debug)]
pub struct Input {
    writer: io::PipeWriter,
    bytes: Vec<u8>,
}

/// A bare child's working folder: empty, made for it alone, and removed
/// with whatever is in it when dropped.
#[derive(Debug)]
pub struct Folder {
    path: PathBuf,
}

/// Why a bare child could not shed what it must ([`shed`]). The child then
/// runs nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShedError(String);

impl std::fmt::Display for ShedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the process could not shed what it must: {}", self.0)
    }
}

impl std::error::Error for ShedError {}

impl Bare {
    /// A bare child that runs `program` with `arguments` (the harness's own
    /// executable and its internal subcommand), whose processes may commit
    /// at most `memory` bytes together where the system can hold them to it
    /// (Windows; on Linux its address space is held to that and
    /// [`ADDRESS_SLACK`] more).
    #[must_use]
    pub fn new(
        program: impl Into<PathBuf>,
        arguments: impl IntoIterator<Item = impl Into<OsString>>,
        memory: u64,
    ) -> Self {
        Self {
            program: program.into(),
            arguments: arguments.into_iter().map(Into::into).collect(),
            memory,
            launcher: None,
            within: None,
        }
    }

    /// Started through `launcher`, which confines it before it becomes the
    /// child: [`Launcher::bare`], wherever the sandbox enforces. It is
    /// started in the launcher's live-input mode ([`Launcher::wrap_live`]):
    /// [`Input::send`] writes the policy first and then the input, which
    /// the child reads from the same pipe.
    #[must_use]
    pub fn through(mut self, launcher: Launcher) -> Self {
        self.launcher = Some(launcher);
        self
    }

    /// With its working folder made in `parent`, and not in the system's
    /// temporary directory.
    #[must_use]
    pub fn within(mut self, parent: impl Into<PathBuf>) -> Self {
        self.within = Some(parent.into());
        self
    }

    /// The limits its tree is started with: one process, and the memory
    /// cap.
    #[must_use]
    pub fn limits(&self) -> Limits {
        Limits {
            processes: Some(1),
            memory: Some(self.memory),
        }
    }

    /// Starts the child, to be given `input` on its standard input
    /// ([`Input::send`]). See the module's documentation for what it is
    /// started with.
    ///
    /// With a `guard`, the tree is also killed if the harness dies
    /// ([`Tree::spawn`]); the same thread rule holds: call it from a thread
    /// that lives as long as the child may.
    ///
    /// # Errors
    ///
    /// When the folder cannot be made or the child cannot be started.
    /// Nothing is left running.
    pub fn start(&self, input: &[u8], guard: Option<&Guard>) -> io::Result<Started> {
        let (program, arguments, bytes) = match &self.launcher {
            Some(launcher) => {
                // The policy first and whole, then the child's input, on
                // the one pipe that stays the child's.
                let wrapped = launcher.wrap_live(self.program.as_os_str(), &self.arguments);
                let mut bytes = wrapped.stdin;
                bytes.extend_from_slice(input);
                (wrapped.program, wrapped.arguments, bytes)
            }
            None => (self.program.clone(), self.arguments.clone(), input.to_vec()),
        };
        let folder = Folder::make(
            self.within
                .clone()
                .unwrap_or_else(std::env::temp_dir)
                .as_path(),
        )?;
        let mut command = Command::new(program);
        command
            .args(arguments)
            .env_clear()
            .current_dir(&folder.path);
        let (reader, writer) = io::pipe()?;
        command.stdin(reader);
        let split = Output::attach_split(&mut command)?;
        #[cfg(target_os = "linux")]
        linux::prepare(&mut command, self.memory.saturating_add(ADDRESS_SLACK));
        let tree = Tree::spawn_bare(command, guard, self.limits())?;
        Ok(Started {
            tree,
            input: Input { writer, bytes },
            stdout: split.stdout,
            stderr: split.stderr,
            folder,
        })
    }
}

impl Input {
    /// Writes the child's input whole and closes its standard input. It
    /// blocks until the child has read all but what a pipe holds, so a
    /// caller runs it where blocking is allowed, and ends the tree at its
    /// deadline whatever this is doing: that closes the pipe, and this
    /// returns.
    ///
    /// # Errors
    ///
    /// When the child closed its input first, or died.
    pub fn send(mut self) -> io::Result<()> {
        self.writer.write_all(&self.bytes)?;
        self.writer.flush()
    }
}

impl Folder {
    /// Makes an empty folder of its own in `parent`, under a name no other
    /// has: this process's id and a count.
    fn make(parent: &Path) -> io::Result<Self> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = COUNT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("cineris-bare-{}-{n}", std::process::id()));
            // Its owner's alone, on Unix.
            #[cfg(unix)]
            let made =
                std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                    .create(&path);
            #[cfg(not(unix))]
            let made = std::fs::DirBuilder::new().create(&path);
            match made {
                Ok(()) => return Ok(Self { path }),
                // Left by an earlier process of the same id.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Where it is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Sheds what this process can shed before it runs code nobody approved:
/// the first thing a bare child's subcommand calls, before it reads its
/// input or opens anything. See the module's documentation for what it
/// sheds on each system.
///
/// It applies to every thread of the process, and to the threads it will
/// make.
///
/// # Errors
///
/// When anything could not be shed: the caller then exits with an error
/// and runs nothing. On Linux a build without the sandbox's backends always
/// fails here, and so does every system but Linux and Windows.
pub fn shed() -> Result<(), ShedError> {
    #[cfg(target_os = "linux")]
    {
        linux::shed().map_err(ShedError)
    }
    #[cfg(windows)]
    {
        windows::shed().map_err(ShedError)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        Err(ShedError(
            "this system has nothing a bare child sheds".to_owned(),
        ))
    }
}
