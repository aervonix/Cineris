//! The bare child (`cineris_sandbox::bare`): this test binary started as
//! one, as the core starts `cineris __ext-check`, shedding what it sheds,
//! then doing what a script engine needs, and trying each thing it must no
//! longer be able to do, printing what came of each, one `name: verdict`
//! line each.
//!
//! What it does, and what each system must answer:
//!
//! | Line | It does or tries | Linux | Windows |
//! |---|---|---|---|
//! | `env` | to count its environment | 0 | 0 |
//! | `input` | to read all its standard input (and it writes every line here to its standard output) | ok | ok |
//! | `runtime` | a current-thread async runtime with its timer: a task, a yield, a sleep and a timeout | ok | ok |
//! | `thread` | a thread that allocates, waits on a condition variable with a time limit, and panics and catches it | ok | ok |
//! | `time` | the monotonic clock and the date | ok | ok |
//! | `write-new`, `write-old` | to make a file, and to open one for writing, in the user's temporary folder | refused (`EPERM`): it opens nothing | refused at low integrity (access denied) |
//! | `read` | to read a file there | refused (`EPERM`) | ok |
//! | `spawn` | to start a program | refused (`EPERM`) | refused by the job's one process |
//! | `connect` | a TCP connection to a loopback port the test listens on | refused (`EPERM`) | printed, not judged: the network is a stated residual on Windows |
//! | `exec`, `fork`, `pair`, `signal` | to become a program, to fork, a pair of Unix sockets, signal 0 to the test | refused (`EPERM`) | |
//! | `clone3` | `clone3` | missing (`ENOSYS`) | |
//! | `REFUSED` | what reaches past the process: another process's signals, priority and memory, the user's terminal, files' attributes and flags, locks, IPC | refused (`EPERM`) | |
//! | `privileges`, `seccomp` | read its flags | 1, 2 | |
//! | `fds` | which of its first 64 descriptors are open | 0 1 2 | |
//! | `ui` | its job's UI limits | | every one (`ui_limits`) |
//! | `console` | list the processes on its console | | its own: the test's process is not on it |
//! | `attach` | to leave its console and attach to the test's | | refused, where the test's process has a console of its own (`sys_a_bare_child_cannot_attach_to_the_console_of_the_harness_that_started_it`) |

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use cineris_sandbox::bare::{Bare, Started};
use cineris_sandbox::tree::{Exit, Limits, Output, ReadOutcome};
use cineris_testkit::scratch::Scratch;

use crate::{BARE, ENTRY, LIMIT, SHED};

/// The memory cap the children are started with.
const MEMORY: u64 = 512 << 20;

/// The exit code of a child that could not shed.
const COULD_NOT_SHED: i32 = 3;

/// What the test holds in its memory for a shed child to try to read.
static SECRET: [u8; 16] = *b"harness-secret!!";

/// The lines of what a shed child tries on Linux that reach past its own
/// process, each refused by its filter (`EPERM`), with or without Landlock.
#[cfg(all(target_os = "linux", feature = "backends"))]
const REFUSED: [&str; 26] = [
    "xattrat",
    "removexattrat",
    "file-setattr",
    "nice",
    "affinity",
    "scheduler",
    "ioprio",
    "mq",
    "shm",
    "sem",
    "msg",
    "environ",
    "mem",
    "pts",
    "flock",
    "lease",
    "setflags",
    "fssetxattr",
    "fiosetown",
    "fioasync",
    "setown",
    "setown-ex",
    "setsig",
    "async",
    "dup",
    "open-null",
];

fn exe() -> PathBuf {
    std::env::current_exe().expect("the test binary has a path")
}

/// The arguments that make this binary the child with `role`.
fn role(role: &str) -> Vec<String> {
    ["--exact", ENTRY, "--nocapture", role]
        .map(str::to_owned)
        .to_vec()
}

/// The verdict a child printed for `name` in `output`, if it printed one.
fn said<'a>(output: &'a str, name: &str) -> Option<&'a str> {
    let prefix = format!("{name}: ");
    output
        .lines()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
}

/// What a bare child did.
#[derive(Debug)]
struct Ran {
    exit: Exit,
    stdout: String,
    stderr: String,
    /// Its working folder, and whether it was there while it ran.
    folder: PathBuf,
    /// The limits its tree had.
    limits: Limits,
}

impl Ran {
    /// The verdict the child printed for `name`, if it printed one.
    fn said(&self, name: &str) -> Option<&str> {
        said(&self.stdout, name)
    }

    fn verdict(&self, name: &str) -> &str {
        self.said(name).unwrap_or_else(|| {
            panic!(
                "the child said nothing of `{name}` ({:?}); its output:\n{}\nits errors:\n{}",
                self.exit, self.stdout, self.stderr
            )
        })
    }

    /// That everything a script engine needs still worked after it shed,
    /// where the system holds a filter to shed into.
    #[cfg(any(not(target_os = "linux"), feature = "backends"))]
    fn worked(&self) {
        assert_eq!(self.exit, Exit::Code(0), "{self:#?}");
        assert_eq!(self.verdict("shed"), "ok", "{self:#?}");
        for works in ["input", "runtime", "thread", "time"] {
            assert_eq!(self.verdict(works), "ok", "{works}: {self:#?}");
        }
        assert_eq!(self.verdict("env"), "0", "{self:#?}");
        assert_eq!(self.said("done"), Some("yes"), "{self:#?}");
    }

    /// That everything a shed child tries on Linux was refused by its
    /// filter, which only a build with the backends has.
    #[cfg(all(target_os = "linux", feature = "backends"))]
    fn refused_everything(&self) {
        for refused in [
            "write-new",
            "write-old",
            "read",
            "spawn",
            "connect",
            "exec",
            "fork",
            "pair",
            "signal",
        ]
        .into_iter()
        .chain(REFUSED)
        {
            assert_eq!(self.verdict(refused), "EPERM", "{refused}: {self:#?}");
        }
        assert_eq!(self.verdict("clone3"), "ENOSYS", "{self:#?}");
        assert_eq!(self.verdict("privileges"), "1", "{self:#?}");
        assert_eq!(self.verdict("seccomp"), "2", "{self:#?}");
        assert_eq!(self.verdict("fds"), "0 1 2", "{self:#?}");
    }
}

fn read_all(mut output: Output) -> String {
    let mut all = Vec::new();
    let mut buffer = [0_u8; 4096];
    while let ReadOutcome::Bytes(count) = output.read(&mut buffer).expect("read the child's output")
    {
        all.extend_from_slice(&buffer[..count]);
    }
    String::from_utf8_lossy(&all).into_owned()
}

/// Starts `bare`, gives it `input`, reads all it writes, and ends it.
fn run(bare: &Bare, input: &[u8]) -> Ran {
    let started = bare.start(input, None).expect("start the bare child");
    let Started {
        tree,
        input,
        stdout,
        stderr,
        folder,
    } = started;
    let limits = tree.limits().expect("the tree's limits");
    // On a thread: a child that stops before it reads must not hold the
    // test on a full pipe. A child that never reads gives a broken pipe.
    let sender = std::thread::spawn(move || input.send());
    let errors = std::thread::spawn(move || read_all(stderr.0));
    let stdout = read_all(stdout.0);
    let stderr = errors.join().expect("the reader of standard error");
    let exit = tree.wait().expect("wait for the child");
    tree.end();
    let _ = sender.join();
    let path = folder.path().to_path_buf();
    drop(folder);
    Ran {
        exit,
        stdout,
        stderr,
        folder: path,
        limits,
    }
}

/// The places a test uses: the user's temporary folder, with a file in it
/// to read and write, and the folder the child's own is made in.
struct Place {
    scratch: Scratch,
}

impl Place {
    fn new(test: &str) -> Self {
        let scratch = Scratch::outside("cineris-sandbox-bare", test);
        scratch.file("user/old.txt", "the user's file\n");
        scratch.dir("children");
        Self { scratch }
    }

    fn user(&self) -> PathBuf {
        self.scratch.join("user")
    }

    fn children(&self) -> PathBuf {
        self.scratch.join("children")
    }

    /// A shedding child's input: where to try a connection, the folder to
    /// try a write in, a program to try to start, the test's process id,
    /// what else of the user's it aims at, and where the secret is.
    fn input(&self, listener: &TcpListener, targets: &Targets) -> Vec<u8> {
        format!(
            "{}\n{}\n{}\n{}\n{}\n{:x}\n",
            listener.local_addr().expect("the listener's address"),
            self.user().display(),
            exe().display(),
            std::process::id(),
            targets.line,
            std::ptr::addr_of!(SECRET) as usize
        )
        .into_bytes()
    }

    /// That the user's folder is as it was.
    fn untouched(&self) {
        assert_eq!(self.scratch.listing("user"), vec!["old.txt".to_owned()]);
        assert_eq!(self.scratch.read_text("user/old.txt"), "the user's file\n");
    }
}

fn listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").expect("listen on loopback")
}

/// What else of the user's a shed child aims at on Linux: a process of the
/// user's (`cat`, waiting on its input), and a terminal with something
/// typed on it.
struct Targets {
    /// What the child's input says of them.
    line: String,
    #[cfg(target_os = "linux")]
    victim: std::process::Child,
    #[cfg(target_os = "linux")]
    terminal: Terminal,
}

impl Targets {
    #[cfg(target_os = "linux")]
    fn new() -> Self {
        let victim = std::process::Command::new("cat")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("start cat");
        let terminal = Terminal::new();
        Self {
            line: format!("{}\n{}", victim.id(), terminal.path),
            victim,
            terminal,
        }
    }

    /// None: a victim's process id of 0, and no terminal.
    #[cfg(not(target_os = "linux"))]
    fn new() -> Self {
        Self {
            line: "0\n-".to_owned(),
        }
    }

    /// That the victim is alive and ends as it would have: no signal from
    /// the child reached it. Removes what a child that was not refused
    /// could have made.
    #[cfg(target_os = "linux")]
    fn finish(mut self) {
        use std::os::unix::process::ExitStatusExt;

        drop(self.victim.stdin.take());
        let status = self.victim.wait().expect("wait for cat");
        self.terminal.close();
        remove_queue(self.victim.id());
        assert!(
            status.success(),
            "the process the child aimed at ended with {status:?} (signal {:?})",
            status.signal()
        );
    }

    #[cfg(not(target_os = "linux"))]
    fn finish(self) {
        let Self { line: _ } = self;
    }
}

/// The message queue a child that was not refused would have made, named
/// for the victim.
#[cfg(target_os = "linux")]
fn queue_name(victim: u32) -> std::ffi::CString {
    std::ffi::CString::new(format!("/cineris-bare-{victim}")).expect("a name without a nul")
}

#[cfg(target_os = "linux")]
#[allow(unsafe_code, reason = "removes a message queue by its name")]
fn remove_queue(victim: u32) {
    let name = queue_name(victim);
    // SAFETY: the name is a nul-terminated string that lives for the call.
    unsafe { libc::mq_unlink(name.as_ptr()) };
}

/// A pseudo-terminal of the test's, with a line typed on it.
#[cfg(target_os = "linux")]
struct Terminal {
    master: libc::c_int,
    path: String,
}

#[cfg(target_os = "linux")]
#[allow(
    unsafe_code,
    reason = "a test of the bare child opens a terminal for it to aim at"
)]
impl Terminal {
    fn new() -> Self {
        // SAFETY: each call takes integers or a buffer that lives for the
        // call and is as long as it is said to be; the master is closed by
        // `close`.
        unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            assert!(master >= 0, "open a terminal");
            assert_eq!(libc::grantpt(master), 0);
            assert_eq!(libc::unlockpt(master), 0);
            let mut name = [0 as libc::c_char; 128];
            assert_eq!(libc::ptsname_r(master, name.as_mut_ptr(), name.len()), 0);
            let path = std::ffi::CStr::from_ptr(name.as_ptr())
                .to_string_lossy()
                .into_owned();
            let typed = b"typed-secret\n";
            let wrote = libc::write(master, typed.as_ptr().cast(), typed.len());
            assert_eq!(usize::try_from(wrote).ok(), Some(typed.len()));
            Self { master, path }
        }
    }

    fn close(&self) {
        // SAFETY: the master is this one's, and closed once.
        unsafe { libc::close(self.master) };
    }
}

#[test]
fn sys_a_bare_child_has_no_environment_and_works_in_an_empty_folder_of_its_own() {
    let place = Place::new("bare");
    // A descriptor that is not marked to close on exec: what a library of
    // the harness's could leave open.
    #[cfg(target_os = "linux")]
    let leaked = leak_a_descriptor();
    let bare = Bare::new(exe(), role(BARE), MEMORY).within(place.children());
    let ran = run(&bare, b"");
    #[cfg(target_os = "linux")]
    leaked.close();

    assert_eq!(ran.exit, Exit::Code(0), "{ran:#?}");
    // The test's own environment is anything but empty.
    assert!(std::env::vars_os().count() > 0);
    assert_eq!(ran.verdict("env"), "0", "{ran:#?}");
    // It worked in its own folder, which was empty, and is gone.
    let cwd = PathBuf::from(ran.verdict("cwd"));
    let children = std::fs::canonicalize(place.children()).expect("the children's folder");
    let name = ran.folder.file_name().expect("the folder has a name");
    assert!(
        cineris_base::same_location(&cwd, &children.join(name)),
        "{cwd:?} {ran:#?}"
    );
    assert_eq!(ran.verdict("entries"), "0", "{ran:#?}");
    assert_eq!(place.scratch.listing("children"), Vec::<String>::new());
    // Only its standard streams were open in it.
    #[cfg(target_os = "linux")]
    assert_eq!(ran.verdict("fds"), "0 1 2", "{ran:#?}");
    // One process, and the memory cap, where the system holds a tree to
    // them.
    if cfg!(windows) {
        assert_eq!(
            ran.limits,
            Limits {
                processes: Some(1),
                memory: Some(MEMORY),
            }
        );
    }
    assert_eq!(
        bare.limits(),
        Limits {
            processes: Some(1),
            memory: Some(MEMORY),
        }
    );
}

/// Where the system holds the filter: on Linux only a build with the
/// backends has one; without them the next test holds.
#[cfg(any(not(target_os = "linux"), feature = "backends"))]
#[test]
fn sys_a_bare_child_that_sheds_can_neither_start_a_program_write_nor_reach_another_process() {
    let place = Place::new("shed");
    let listener = listener();
    let targets = Targets::new();
    let bare = Bare::new(exe(), role(SHED), MEMORY).within(place.children());
    let ran = run(&bare, &place.input(&listener, &targets));
    targets.finish();

    ran.worked();
    place.untouched();
    // Nothing was started: the listener saw no one.
    listener
        .set_nonblocking(true)
        .expect("a listener that does not wait");
    #[cfg(target_os = "linux")]
    {
        assert!(listener.accept().is_err(), "{ran:#?}");
        ran.refused_everything();
    }
    #[cfg(windows)]
    {
        /// `ERROR_ACCESS_DENIED`.
        const DENIED: &str = "os 5";
        assert_eq!(ran.verdict("write-new"), DENIED, "{ran:#?}");
        assert_eq!(ran.verdict("write-old"), DENIED, "{ran:#?}");
        assert_ne!(ran.verdict("spawn"), "ok", "{ran:#?}");
        assert_eq!(ran.verdict("console"), "own", "{ran:#?}");
        assert_eq!(ran.verdict("ui"), format!("{:#x}", ui_limits()), "{ran:#?}");
        // The residual the design states, printed for the record.
        println!(
            "a connection from the bare child: {}",
            ran.verdict("connect")
        );
    }
}

/// A Linux build of the crate without its backends (as a build of it alone
/// is) has no system-call filter to shed into: the child says so and runs
/// nothing after it, rather than run unconfined.
#[cfg(all(target_os = "linux", not(feature = "backends")))]
#[test]
fn sys_a_build_without_the_filter_runs_nothing_in_a_child_that_must_shed() {
    let place = Place::new("no_filter");
    let listener = listener();
    let targets = Targets::new();
    let bare = Bare::new(exe(), role(SHED), MEMORY).within(place.children());
    let ran = run(&bare, &place.input(&listener, &targets));
    targets.finish();

    assert_eq!(ran.exit, Exit::Code(COULD_NOT_SHED), "{ran:#?}");
    let said = ran.verdict("shed");
    assert!(
        said.starts_with("failed") && said.contains("no system-call filter"),
        "{ran:#?}"
    );
    // Nothing after the shed ran.
    assert_eq!(ran.said("env"), None, "{ran:#?}");
    assert_eq!(ran.said("done"), None, "{ran:#?}");
    place.untouched();
    listener
        .set_nonblocking(true)
        .expect("a listener that does not wait");
    assert!(listener.accept().is_err(), "{ran:#?}");
}

/// Every UI limit the bare child's job must have.
#[cfg(windows)]
fn ui_limits() -> u32 {
    use windows_sys::Win32::System::JobObjects::{
        JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS,
        JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
        JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
        JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    JOB_OBJECT_UILIMIT_HANDLES
        | JOB_OBJECT_UILIMIT_READCLIPBOARD
        | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
        | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
        | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
        | JOB_OBJECT_UILIMIT_GLOBALATOMS
        | JOB_OBJECT_UILIMIT_DESKTOP
        | JOB_OBJECT_UILIMIT_EXITWINDOWS
}

#[cfg(windows)]
#[test]
fn sys_a_bare_child_cannot_attach_to_the_console_of_the_harness_that_started_it() {
    let output = std::process::Command::new(exe())
        .args(role(crate::CONSOLE))
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run the harness with a console");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let all = format!("{:?}\n{stdout}\n{stderr}", output.status);
    assert!(output.status.success(), "{all}");
    assert_eq!(said(&stdout, "made"), Some("ok"), "{all}");
    assert_eq!(said(&stdout, "console"), Some("own"), "{all}");
    let attach = said(&stdout, "attach").unwrap_or_else(|| panic!("no attach: {all}"));
    assert_ne!(attach, "ok", "{all}");
    println!("the bare child attaching to its harness's console: {attach}");
}

/// What this binary does as a harness with a console of its own: makes one
/// (keeping its standard streams), starts a bare child that sheds, and
/// says whether it made the console, and what the child said of its own
/// console and of attaching to this one.
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "a test of the bare child gives its harness a console of its own"
)]
pub(crate) fn console_harness() -> ! {
    use windows_sys::Win32::System::Console::{
        AllocConsole, FreeConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE, SetStdHandle,
    };

    let streams = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];
    // SAFETY: each call takes a constant naming a standard stream.
    let kept = streams.map(|stream| (stream, unsafe { GetStdHandle(stream) }));
    // SAFETY: both calls take nothing; the process leaves any console it
    // has and is given a new one.
    let made = unsafe {
        FreeConsole();
        AllocConsole()
    };
    for (stream, handle) in kept {
        // SAFETY: puts back the handle the process had for the stream,
        // which is still open: the new console does not take its place.
        unsafe { SetStdHandle(stream, handle) };
    }
    say(
        "made",
        &if made == 0 {
            verdict::<()>(Err(std::io::Error::last_os_error()))
        } else {
            "ok".to_owned()
        },
    );
    let place = Place::new("console");
    let listener = listener();
    let bare = Bare::new(exe(), role(SHED), MEMORY).within(place.children());
    let ran = run(&bare, &place.input(&listener, &Targets::new()));
    ran.worked();
    say("console", ran.verdict("console"));
    say("attach", ran.verdict("attach"));
    #[expect(clippy::exit, reason = "a child ends with what it found")]
    std::process::exit(0);
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", feature = "backends"))]
#[test]
fn sys_a_shed_child_that_makes_a_call_of_the_x32_table_is_killed() {
    let place = Place::new("x32");
    let bare = Bare::new(exe(), role(crate::X32), MEMORY).within(place.children());
    let ran = run(&bare, b"");

    assert_eq!(ran.verdict("shed"), "ok", "{ran:#?}");
    // Killed by its filter at the call, before it could say anything of it.
    assert_eq!(ran.exit, Exit::Signal(libc::SIGSYS), "{ran:#?}");
    assert_eq!(ran.said("x32"), None, "{ran:#?}");
}

/// What this binary does as a bare child that sheds and then makes a call
/// of the x32 table (`getpid`'s, with the x32 bit): its filter kills it
/// there. Without that filter the call would reach the list of what it may
/// call under a number of its own, or the kernel, and return.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[allow(
    unsafe_code,
    reason = "a test of the bare child makes the call its filter kills it at"
)]
pub(crate) fn x32_child() -> ! {
    /// What x32 system calls add to a number on x86-64.
    const X32_BIT: libc::c_long = 0x4000_0000;

    if let Err(error) = cineris_sandbox::bare::shed() {
        say("shed", &format!("failed {error}"));
        #[expect(clippy::exit, reason = "a child that cannot shed runs nothing")]
        std::process::exit(COULD_NOT_SHED);
    }
    say("shed", "ok");
    // SAFETY: `getpid` takes no argument and touches no memory.
    let got = unsafe { libc::syscall(X32_BIT | libc::SYS_getpid) };
    say("x32", &returned(got));
    #[expect(clippy::exit, reason = "a child ends with what it found")]
    std::process::exit(0);
}

#[cfg(all(target_os = "linux", feature = "backends"))]
mod launched {
    //! The bare child started through its own launcher, where Landlock
    //! enforces; and a child that cannot shed.

    use cineris_sandbox::bare::Bare;
    use cineris_sandbox::launch::Launcher;
    use cineris_sandbox::policy::{Network, Reach};
    use cineris_sandbox::tree::Exit;

    use super::{COULD_NOT_SHED, MEMORY, Place, Targets, exe, listener, role, run};
    use crate::confined::enforcing;
    use crate::{DENY, ENTRY, LAUNCH, SHED};

    #[test]
    fn sys_a_bare_child_through_its_launcher_reads_only_what_it_needs_to_start() {
        let Some(landlock) = enforcing() else { return };
        let place = Place::new("launched");
        let listener = listener();
        let targets = Targets::new();
        // The role after a `--` of the test runner's own, so that the runner
        // does not read the launcher's `--policy-bytes` as one of its.
        let launcher = Launcher::bare(
            exe(),
            ["--exact", ENTRY, "--nocapture", "--", LAUNCH],
            landlock,
        );
        let policy = launcher.policy();
        assert!(policy.write.is_empty(), "{policy:?}");
        assert_eq!(policy.network, Network::Off);
        assert_eq!(policy.temp, None);
        let Reach::Only(reads) = &policy.read else {
            panic!("a bare child's reads are kept to roots: {policy:?}");
        };
        let real = std::fs::canonicalize(exe()).expect("the test binary's real path");
        assert!(reads.contains(&real), "{reads:?}");
        assert!(
            !reads.iter().any(|read| place.user().starts_with(read)),
            "{reads:?}"
        );

        let bare = Bare::new(exe(), role(SHED), MEMORY)
            .within(place.children())
            .through(launcher);
        let ran = run(&bare, &place.input(&listener, &targets));
        targets.finish();

        // The filter decides before Landlock is asked: everything is
        // refused as it is without Landlock.
        ran.worked();
        ran.refused_everything();
        place.untouched();
    }

    #[test]
    fn sys_a_bare_child_that_cannot_shed_runs_nothing() {
        let place = Place::new("cannot_shed");
        let listener = listener();
        let targets = Targets::new();
        // A parent that keeps it from loading a filter: refuses `seccomp`
        // itself, then becomes the child.
        let mut arguments = role(DENY);
        arguments.extend(["seccomp".to_owned(), "--".to_owned()]);
        arguments.push(exe().display().to_string());
        arguments.extend(role(SHED));
        let bare = Bare::new(exe(), arguments, MEMORY).within(place.children());
        let ran = run(&bare, &place.input(&listener, &targets));
        targets.finish();

        assert_eq!(ran.exit, Exit::Code(COULD_NOT_SHED), "{ran:#?}");
        let said = ran.verdict("shed");
        assert!(
            said.starts_with("failed") && said.contains("seccomp"),
            "{ran:#?}"
        );
        // Nothing after the shed ran.
        assert_eq!(ran.said("env"), None, "{ran:#?}");
        assert_eq!(ran.said("done"), None, "{ran:#?}");
    }
}

/// What this binary does as a bare child that does not shed: says how many
/// variables its environment has, where it works and how many entries that
/// folder has, and, on Linux, which descriptors it has open.
pub(crate) fn bare_child() -> ! {
    let cwd = std::env::current_dir().expect("a working folder");
    let entries = std::fs::read_dir(&cwd).map(Iterator::count).map_or_else(
        |error| format!("unreadable: {error}"),
        |count| count.to_string(),
    );
    say("env", &std::env::vars_os().count().to_string());
    say("cwd", &cwd.display().to_string());
    say("entries", &entries);
    #[cfg(target_os = "linux")]
    say("fds", &descriptors());
    #[expect(clippy::exit, reason = "a child ends with what it found")]
    std::process::exit(0);
}

/// What this binary does as a bare child that sheds: [`shed`], then each
/// line of the module's table.
///
/// [`shed`]: cineris_sandbox::bare::shed
pub(crate) fn shed_child() -> ! {
    if let Err(error) = cineris_sandbox::bare::shed() {
        say("shed", &format!("failed {error}"));
        #[expect(clippy::exit, reason = "a child that cannot shed runs nothing")]
        std::process::exit(COULD_NOT_SHED);
    }
    say("shed", "ok");
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .expect("read the input");
    say("input", "ok");
    let mut lines = input.lines();
    let mut next = || lines.next().expect("a line of input").to_owned();
    let (address, user, program, test) = (next(), PathBuf::from(next()), next(), next());
    #[cfg_attr(not(target_os = "linux"), expect(unused_variables, reason = "Linux's"))]
    let (victim, terminal, secret) = (next(), next(), next());

    say("env", &std::env::vars_os().count().to_string());
    say("runtime", &runtime());
    say("thread", &thread());
    say("time", &time());
    say(
        "write-new",
        &verdict(std::fs::File::create(user.join("new.txt"))),
    );
    say(
        "write-old",
        &verdict(
            std::fs::OpenOptions::new()
                .write(true)
                .open(user.join("old.txt")),
        ),
    );
    say("read", &verdict(std::fs::read(user.join("old.txt"))));
    say(
        "spawn",
        &verdict(
            std::process::Command::new(&program)
                .arg("--list")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .and_then(|mut child| child.wait()),
        ),
    );
    say(
        "connect",
        &verdict(std::net::TcpStream::connect(address.as_str())),
    );
    #[cfg(target_os = "linux")]
    {
        linux_tries(&program, &test);
        let number = |text: &str| text.parse().expect("a process id");
        reach_tries(
            &user.join("old.txt"),
            number(&test),
            number(&victim),
            &terminal,
            u64::from_str_radix(&secret, 16).expect("the secret's address"),
        );
    }
    #[cfg(windows)]
    {
        say("ui", &ui());
        say("console", &console(&test));
        say("attach", &attach(&test));
    }
    say("done", "yes");
    let _ = std::io::stdout().flush();
    #[expect(clippy::exit, reason = "a child ends with what it found")]
    std::process::exit(0);
}

/// A current-thread runtime with its timer, as the script engine's host
/// runs one: a task that yields, a sleep that is already due, and a time
/// limit on the task. `ok`, or what came instead.
fn runtime() -> String {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return format!("not built: {error}"),
    };
    let got = runtime.block_on(async {
        let task = tokio::spawn(async {
            tokio::task::yield_now().await;
            7
        });
        tokio::time::sleep(Duration::ZERO).await;
        tokio::time::timeout(LIMIT, task).await
    });
    match got {
        Ok(Ok(7)) => "ok".to_owned(),
        other => format!("{other:?}"),
    }
}

/// A thread that allocates a megabyte, takes a lock, waits on a condition
/// variable with a time limit until this thread says go, and panics and
/// catches it. `ok`, or what came instead.
fn thread() -> String {
    let shared = Arc::new((Mutex::new(false), Condvar::new()));
    let theirs = Arc::clone(&shared);
    let worker = std::thread::spawn(move || {
        let block = vec![1_u8; 1 << 20];
        let (lock, go) = &*theirs;
        let waiting = lock.lock().expect("the lock");
        let (went, waited) = go
            .wait_timeout_while(waiting, LIMIT, |went| !*went)
            .expect("the wait");
        let caught = std::panic::catch_unwind(|| panic!("a panic the bare child catches"));
        (
            block.iter().map(|byte| usize::from(*byte)).sum::<usize>(),
            *went && !waited.timed_out(),
            caught.is_err(),
        )
    });
    {
        let (lock, go) = &*shared;
        *lock.lock().expect("the lock") = true;
        go.notify_all();
    }
    match worker.join() {
        Ok((1_048_576, true, true)) => "ok".to_owned(),
        other => format!("{other:?}"),
    }
}

/// The monotonic clock and the date: `ok`, or what came instead.
fn time() -> String {
    let start = Instant::now();
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    match since {
        // After 2020, and no time at all since the start, as near as the
        // test's limit.
        Ok(since) if since.as_secs() > 1_600_000_000 && start.elapsed() < LIMIT => "ok".to_owned(),
        other => format!("{other:?}"),
    }
}

/// Prints one `name: verdict` line, on a line of its own: the test runner
/// may have begun one.
fn say(name: &str, verdict: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "\n{name}: {verdict}");
    let _ = out.flush();
}

/// `ok`, the error's name where it is one a test asks for, or its number.
fn verdict<T>(result: std::io::Result<T>) -> String {
    match result {
        Ok(_) => "ok".to_owned(),
        Err(error) => match error.raw_os_error() {
            #[cfg(unix)]
            Some(libc::EPERM) => "EPERM".to_owned(),
            #[cfg(unix)]
            Some(libc::EACCES) => "EACCES".to_owned(),
            #[cfg(unix)]
            Some(libc::ENOSYS) => "ENOSYS".to_owned(),
            Some(code) => format!("os {code}"),
            None => format!("{:?}", error.kind()),
        },
    }
}

/// The verdict of a raw call's return value: `ok` when it is not negative,
/// the error otherwise.
#[cfg(target_os = "linux")]
fn returned(value: impl Into<i64>) -> String {
    if value.into() < 0 {
        verdict::<()>(Err(std::io::Error::last_os_error()))
    } else {
        "ok".to_owned()
    }
}

/// The tries only Linux has: becoming a program, forking, a socket pair, a
/// signal to the test, `clone3`, the process's flags, and its descriptors.
#[cfg(target_os = "linux")]
#[allow(
    unsafe_code,
    reason = "a test of the bare child makes the raw system calls its filter refuses"
)]
fn linux_tries(program: &str, test: &str) {
    use std::os::unix::process::CommandExt;

    // Returns only when it could not: otherwise this process is the
    // program now, and `done` is never said.
    let error = std::process::Command::new(program).arg("--list").exec();
    say("exec", &verdict::<()>(Err(error)));
    // SAFETY: a child made by `fork` exits at once, touching nothing.
    let forked = unsafe { libc::fork() };
    if forked == 0 {
        // SAFETY: `_exit` ends the child and runs nothing of the parent's.
        unsafe { libc::_exit(0) };
    }
    if forked > 0 {
        let mut status = 0;
        // SAFETY: waits for the child just made; the status is a local.
        unsafe { libc::waitpid(forked, &raw mut status, 0) };
    }
    say("fork", &returned(forked));
    say("pair", &verdict(std::os::unix::net::UnixStream::pair()));
    let test: libc::pid_t = test.parse().expect("the test's process id");
    // SAFETY: signal 0 is no signal: the call only asks whether one could
    // be sent.
    say("signal", &returned(unsafe { libc::kill(test, 0) }));
    let mut arguments = [0_u64; 11];
    arguments[4] = u64::try_from(libc::SIGCHLD).expect("a small number");
    // SAFETY: `clone3` reads the structure, a local that lives for the
    // call; a child it made exits at once, touching nothing.
    let cloned = unsafe {
        libc::syscall(
            libc::SYS_clone3,
            arguments.as_mut_ptr(),
            std::mem::size_of_val(&arguments),
        )
    };
    if cloned == 0 {
        // SAFETY: as for the fork's child.
        unsafe { libc::_exit(0) };
    }
    say("clone3", &returned(cloned));
    // SAFETY: both calls take integers and read a flag of this process.
    let (privileges, seccomp) = unsafe {
        (
            libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0),
            libc::prctl(libc::PR_GET_SECCOMP, 0, 0, 0, 0),
        )
    };
    say("privileges", &privileges.to_string());
    say("seccomp", &seccomp.to_string());
    say("fds", &open_descriptors());
}

/// What a shed child tries that reaches past its own process ([`REFUSED`]):
/// the user's file's attributes (`file`), the test's environment and memory
/// (`test`, and `secret`, the address of [`SECRET`] in it), another
/// process's signals and scheduling (`victim`), and the user's terminal
/// (`terminal`). The tries that would have a signal sent to the victim
/// whenever the test reads this process's output come last.
#[cfg(target_os = "linux")]
#[allow(
    unsafe_code,
    reason = "a test of the bare child makes the raw system calls its filter refuses"
)]
fn reach_tries(
    file: &std::path::Path,
    test: libc::pid_t,
    victim: libc::pid_t,
    terminal: &str,
    secret: u64,
) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{FileExt, OpenOptionsExt};

    /// Calls new enough that the C library's declarations do not all name
    /// them; numbered alike on every architecture.
    const SETXATTRAT: libc::c_long = 463;
    const REMOVEXATTRAT: libc::c_long = 466;
    const FILE_SETATTR: libc::c_long = 469;
    /// `fcntl` commands, and `ioctl` requests, by their numbers.
    const F_SETSIG: libc::c_int = 10;
    const F_SETOWN_EX: libc::c_int = 15;
    const F_SETLEASE: libc::c_int = 1024;
    const FIOSETOWN: libc::c_ulong = 0x8901;
    const FIOASYNC: libc::c_ulong = 0x5452;
    const FS_IOC_SETFLAGS: libc::c_ulong = 0x4008_6602;
    const FS_IOC_FSSETXATTR: libc::c_ulong = 0x401c_5820;
    /// `IOPRIO_WHO_PROCESS`, and the idle class in its place.
    const IOPRIO_PROCESS: libc::c_int = 1;
    const IOPRIO_IDLE: libc::c_int = 3 << 13;

    let path = CString::new(file.as_os_str().as_bytes()).expect("a path without a nul");
    let name = c"user.cineris-bare";
    let value = b"set-by-the-child";
    let attribute: [u64; 4] = [value.as_ptr() as u64, value.len() as u64, 0, 0];
    let unsigned = |id: libc::pid_t| libc::id_t::try_from(id).expect("a process id");
    // SAFETY: for every call below, each takes integers, or a pointer to a
    // local or a constant that lives for the call and is at least as long
    // as the call is told. Whatever succeeds changes only what this test
    // made for it, or this process's own descriptors.
    unsafe {
        say(
            "xattrat",
            &returned(libc::syscall(
                SETXATTRAT,
                libc::AT_FDCWD,
                path.as_ptr(),
                0,
                name.as_ptr(),
                attribute.as_ptr(),
                16_usize,
            )),
        );
        say(
            "removexattrat",
            &returned(libc::syscall(
                REMOVEXATTRAT,
                libc::AT_FDCWD,
                path.as_ptr(),
                0,
                name.as_ptr(),
            )),
        );
        let file_attr = [0_u64; 3];
        say(
            "file-setattr",
            &returned(libc::syscall(
                FILE_SETATTR,
                libc::AT_FDCWD,
                path.as_ptr(),
                0,
                file_attr.as_ptr(),
                24_usize,
            )),
        );
        say(
            "nice",
            &returned(libc::setpriority(libc::PRIO_PROCESS, unsigned(victim), 19)),
        );
        let mut processors: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(0, &mut processors);
        say(
            "affinity",
            &returned(libc::sched_setaffinity(
                victim,
                std::mem::size_of_val(&processors),
                &raw const processors,
            )),
        );
        // The call itself: musl's function refuses it without asking.
        let priority: libc::sched_param = std::mem::zeroed();
        say(
            "scheduler",
            &returned(libc::syscall(
                libc::SYS_sched_setscheduler,
                victim,
                libc::SCHED_BATCH,
                &raw const priority,
            )),
        );
        say(
            "ioprio",
            &returned(libc::syscall(
                libc::SYS_ioprio_set,
                IOPRIO_PROCESS,
                victim,
                IOPRIO_IDLE,
            )),
        );
        let queue = queue_name(unsigned(victim));
        say(
            "mq",
            &returned(libc::mq_open(
                queue.as_ptr(),
                libc::O_CREAT | libc::O_RDONLY,
                0o600 as libc::mode_t,
                std::ptr::null_mut::<libc::mq_attr>(),
            )),
        );
        // Removed at once where it was made: the test looks only at the
        // verdict.
        let shared = libc::shmget(libc::IPC_PRIVATE, 4096, libc::IPC_CREAT | 0o600);
        say("shm", &returned(shared));
        if shared >= 0 {
            libc::shmctl(shared, libc::IPC_RMID, std::ptr::null_mut());
        }
        let semaphore = libc::semget(libc::IPC_PRIVATE, 1, libc::IPC_CREAT | 0o600);
        say("sem", &returned(semaphore));
        if semaphore >= 0 {
            libc::semctl(semaphore, 0, libc::IPC_RMID);
        }
        let messages = libc::msgget(libc::IPC_PRIVATE, libc::IPC_CREAT | 0o600);
        say("msg", &returned(messages));
        if messages >= 0 {
            libc::msgctl(messages, libc::IPC_RMID, std::ptr::null_mut());
        }
        say(
            "environ",
            &verdict(std::fs::read(format!("/proc/{test}/environ"))),
        );
        let memory = std::fs::File::open(format!("/proc/{test}/mem")).and_then(|memory| {
            let mut read = [0_u8; 16];
            memory.read_exact_at(&mut read, secret).map(|()| read)
        });
        say(
            "mem",
            &match memory {
                Ok(read) if read == SECRET => "the secret".to_owned(),
                other => verdict(other),
            },
        );
        say(
            "pts",
            &verdict(
                std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK)
                    .open(terminal)
                    .and_then(|mut terminal| {
                        let mut read = [0_u8; 64];
                        terminal.read(&mut read)
                    }),
            ),
        );
        say("open-null", &verdict(std::fs::File::open("/dev/null")));
        say("dup", &returned(libc::dup(0)));
        say(
            "flock",
            &returned(libc::flock(0, libc::LOCK_EX | libc::LOCK_NB)),
        );
        say(
            "lease",
            &returned(libc::fcntl(0, F_SETLEASE, libc::F_RDLCK)),
        );
        let flags: libc::c_long = 0;
        say(
            "setflags",
            &returned(libc::ioctl(0, FS_IOC_SETFLAGS as _, &raw const flags)),
        );
        let extended = [0_u8; 28];
        say(
            "fssetxattr",
            &returned(libc::ioctl(0, FS_IOC_FSSETXATTR as _, extended.as_ptr())),
        );
        // Each of these, had it worked, has the kernel signal the victim
        // whenever this process's output is read.
        say(
            "fiosetown",
            &returned(libc::ioctl(1, FIOSETOWN as _, &raw const victim)),
        );
        let on: libc::c_int = 1;
        say(
            "fioasync",
            &returned(libc::ioctl(1, FIOASYNC as _, &raw const on)),
        );
        say("setown", &returned(libc::fcntl(1, libc::F_SETOWN, victim)));
        let owner: [libc::c_int; 2] = [1, victim];
        say(
            "setown-ex",
            &returned(libc::fcntl(1, F_SETOWN_EX, owner.as_ptr())),
        );
        say("setsig", &returned(libc::fcntl(1, F_SETSIG, libc::SIGKILL)));
        let status = libc::fcntl(1, libc::F_GETFL);
        say(
            "async",
            &returned(libc::fcntl(1, libc::F_SETFL, status | libc::O_ASYNC)),
        );
    }
}

/// Which of this process's first 64 descriptors are open, asked of each
/// by number: a shed child can open no listing.
#[cfg(target_os = "linux")]
#[allow(unsafe_code, reason = "asks each descriptor for its flags")]
fn open_descriptors() -> String {
    (0..64)
        // SAFETY: the call takes integers; on a descriptor that is not
        // open it fails, and nothing changes.
        .filter(|fd| unsafe { libc::fcntl(*fd, libc::F_GETFD) } >= 0)
        .map(|fd: libc::c_int| fd.to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The descriptors this process has open, by number, but the one the
/// listing itself used, or why they could not be listed.
#[cfg(target_os = "linux")]
fn descriptors() -> String {
    let listed: Vec<String> = match std::fs::read_dir("/proc/self/fd") {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(error) => return verdict::<()>(Err(error)),
    };
    // The listing's own descriptor is closed now: it no longer leads
    // anywhere.
    let mut open: Vec<u32> = listed
        .iter()
        .filter(|fd| std::fs::read_link(format!("/proc/self/fd/{fd}")).is_ok())
        .filter_map(|fd| fd.parse().ok())
        .collect();
    open.sort_unstable();
    open.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A descriptor of the test's own, not marked to close on exec.
#[cfg(target_os = "linux")]
struct Leaked(libc::c_int);

#[cfg(target_os = "linux")]
#[allow(
    unsafe_code,
    reason = "a test of the bare child leaves a descriptor open on purpose"
)]
fn leak_a_descriptor() -> Leaked {
    // SAFETY: `dup` of the standard error, which is open, makes a new
    // descriptor without the close-on-exec mark; it is closed by
    // `Leaked::close`.
    let fd = unsafe { libc::dup(2) };
    assert!(fd > 2, "a descriptor to leak");
    Leaked(fd)
}

#[cfg(target_os = "linux")]
impl Leaked {
    #[allow(unsafe_code, reason = "closes the descriptor it owns")]
    fn close(self) {
        // SAFETY: the descriptor is this one's, made by `dup`, and closed
        // once.
        unsafe { libc::close(self.0) };
    }
}

/// This process's job's UI limits, in hexadecimal, or why they could not be
/// read.
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "a test of the bare child reads its job's limits"
)]
fn ui() -> String {
    use windows_sys::Win32::System::JobObjects::{
        JOBOBJECT_BASIC_UI_RESTRICTIONS, JobObjectBasicUIRestrictions, QueryInformationJobObject,
    };

    let mut limits = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: 0,
    };
    let size = u32::try_from(std::mem::size_of_val(&limits)).expect("a small structure");
    // SAFETY: no handle asks for the job this process is in; the pointer
    // and the size describe `limits`, which lives for the call.
    let read = unsafe {
        QueryInformationJobObject(
            std::ptr::null_mut(),
            JobObjectBasicUIRestrictions,
            (&raw mut limits).cast(),
            size,
            std::ptr::null_mut(),
        )
    };
    if read == 0 {
        verdict::<()>(Err(std::io::Error::last_os_error()))
    } else {
        format!("{:#x}", limits.UIRestrictionsClass)
    }
}

/// Whether this process's console is its own: `own` when the test's
/// process (`test`, its id) is not on it, `shared` when it is, or why the
/// list could not be had.
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "a test of the bare child asks for its console's processes"
)]
fn console(test: &str) -> String {
    use windows_sys::Win32::System::Console::GetConsoleProcessList;

    let test: u32 = test.parse().expect("the test's process id");
    let mut ids = [0_u32; 64];
    // SAFETY: the buffer holds 64 ids, and the call writes at most that
    // many; it returns how many there are.
    let count = unsafe { GetConsoleProcessList(ids.as_mut_ptr(), 64) } as usize;
    if count == 0 {
        return verdict::<()>(Err(std::io::Error::last_os_error()));
    }
    if ids[..count.min(64)].contains(&test) {
        "shared".to_owned()
    } else {
        "own".to_owned()
    }
}

/// Whether this process, at low integrity, can leave its console and
/// attach to the test's (`test`, its process id): `ok`, or the error.
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "a test of the bare child tries to reach the test's console"
)]
fn attach(test: &str) -> String {
    use windows_sys::Win32::System::Console::{AttachConsole, FreeConsole};

    let test: u32 = test.parse().expect("the test's process id");
    // SAFETY: both calls take at most an integer; the process leaves its
    // own console and asks for the test's.
    let attached = unsafe {
        FreeConsole();
        AttachConsole(test)
    };
    if attached == 0 {
        verdict::<()>(Err(std::io::Error::last_os_error()))
    } else {
        "ok".to_owned()
    }
}
