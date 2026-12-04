//! The bare child (`cineris_sandbox::bare`): this test binary started as
//! one, as the core starts `cineris __ext-check`, shedding what it sheds,
//! and then trying each thing it must no longer be able to do and printing
//! what came of it, one `name: verdict` line each.
//!
//! What it tries, and what each system must answer:
//!
//! | Line | It tries | Linux | Windows |
//! |---|---|---|---|
//! | `env` | to count its environment | 0 | 0 |
//! | `thread` | to start a thread and join it | ok | ok |
//! | `write-new`, `write-old` | to make a file, and to open one for writing, in the user's temporary folder | refused by the filter (`EPERM`), with or without Landlock | refused at low integrity (access denied) |
//! | `read` | to read a file there | ok; refused where the launcher's Landlock rules hold | ok |
//! | `spawn` | to start a program | refused (`EPERM`: the C library's start is a `clone` without `CLONE_THREAD`) | refused by the job's one process |
//! | `exec` | to become a program | refused (`EPERM`) | |
//! | `fork` | to fork | refused (`EPERM`) | |
//! | `connect` | a TCP connection to a loopback port the test listens on | refused (`EPERM`) | printed, not judged: the network is a stated residual on Windows |
//! | `pair` | a pair of connected Unix sockets | refused (`EPERM`) | |
//! | `signal` | signal 0 to the test's process | refused (`EPERM`) | |
//! | `clone3` | `clone3` | missing (`ENOSYS`) | |
//! | `privileges`, `seccomp` | read its flags | 1, 2 | |
//! | `fds` | list its open descriptors | 0 1 2 | |
//! | `console` | list the processes on its console | | its own: the test's process is not on it |
//! | `attach` | to leave its console and attach to the test's | | printed, not judged: the test's process may have no console |

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use cineris_sandbox::bare::{Bare, Started};
use cineris_sandbox::tree::{Exit, Limits, Output, ReadOutcome};
use cineris_testkit::scratch::Scratch;

use crate::{BARE, ENTRY, SHED};

/// The memory cap the children are started with.
const MEMORY: u64 = 512 << 20;

/// The exit code of a child that could not shed.
const COULD_NOT_SHED: i32 = 3;

fn exe() -> PathBuf {
    std::env::current_exe().expect("the test binary has a path")
}

/// The arguments that make this binary the child with `role`.
fn role(role: &str) -> Vec<String> {
    ["--exact", ENTRY, "--nocapture", role]
        .map(str::to_owned)
        .to_vec()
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
        let prefix = format!("{name}: ");
        self.stdout
            .lines()
            .find_map(|line| line.strip_prefix(prefix.as_str()))
    }

    fn verdict(&self, name: &str) -> &str {
        self.said(name).unwrap_or_else(|| {
            panic!(
                "the child said nothing of `{name}` ({:?}); its output:\n{}\nits errors:\n{}",
                self.exit, self.stdout, self.stderr
            )
        })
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
    /// try a write in, a program to try to start, and the test's process
    /// id.
    fn input(&self, listener: &TcpListener) -> Vec<u8> {
        format!(
            "{}\n{}\n{}\n{}\n",
            listener.local_addr().expect("the listener's address"),
            self.user().display(),
            exe().display(),
            std::process::id()
        )
        .into_bytes()
    }
}

fn listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").expect("listen on loopback")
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

#[test]
fn sys_a_bare_child_that_sheds_can_neither_start_a_program_write_nor_reach_another_process() {
    let place = Place::new("shed");
    let listener = listener();
    let bare = Bare::new(exe(), role(SHED), MEMORY).within(place.children());
    let ran = run(&bare, &place.input(&listener));

    assert_eq!(ran.exit, Exit::Code(0), "{ran:#?}");
    assert_eq!(ran.verdict("shed"), "ok", "{ran:#?}");
    assert_eq!(ran.verdict("env"), "0", "{ran:#?}");
    assert_eq!(ran.verdict("thread"), "ok", "{ran:#?}");
    assert_eq!(ran.verdict("read"), "ok", "{ran:#?}");
    assert_eq!(ran.said("done"), Some("yes"), "{ran:#?}");
    // Nothing was written, and the file is as it was.
    assert_eq!(place.scratch.listing("user"), vec!["old.txt".to_owned()]);
    assert_eq!(place.scratch.read_text("user/old.txt"), "the user's file\n");
    // Nothing was started: the listener saw no one.
    listener
        .set_nonblocking(true)
        .expect("a listener that does not wait");
    #[cfg(target_os = "linux")]
    {
        assert!(listener.accept().is_err(), "{ran:#?}");
        for refused in [
            "write-new",
            "write-old",
            "spawn",
            "exec",
            "fork",
            "connect",
            "pair",
            "signal",
        ] {
            assert_eq!(ran.verdict(refused), "EPERM", "{refused}: {ran:#?}");
        }
        assert_eq!(ran.verdict("clone3"), "ENOSYS", "{ran:#?}");
        assert_eq!(ran.verdict("privileges"), "1", "{ran:#?}");
        assert_eq!(ran.verdict("seccomp"), "2", "{ran:#?}");
        assert_eq!(ran.verdict("fds"), "0 1 2", "{ran:#?}");
    }
    #[cfg(windows)]
    {
        /// `ERROR_ACCESS_DENIED`.
        const DENIED: &str = "os 5";
        assert_eq!(ran.verdict("write-new"), DENIED, "{ran:#?}");
        assert_eq!(ran.verdict("write-old"), DENIED, "{ran:#?}");
        assert_ne!(ran.verdict("spawn"), "ok", "{ran:#?}");
        assert_eq!(ran.verdict("console"), "own", "{ran:#?}");
        // The residuals the design states, printed for the record.
        println!(
            "a connection from the bare child: {}",
            ran.verdict("connect")
        );
        println!(
            "the bare child attaching to the test's console: {}",
            ran.verdict("attach")
        );
    }
}

#[cfg(all(target_os = "linux", feature = "backends"))]
mod launched {
    //! The bare child started through its own launcher, where Landlock
    //! enforces; and a child that cannot shed.

    use cineris_sandbox::bare::Bare;
    use cineris_sandbox::launch::Launcher;
    use cineris_sandbox::policy::{Network, Reach};
    use cineris_sandbox::tree::Exit;

    use super::{COULD_NOT_SHED, MEMORY, Place, exe, listener, role, run};
    use crate::confined::enforcing;
    use crate::{DENY, ENTRY, LAUNCH, SHED};

    #[test]
    fn sys_a_bare_child_through_its_launcher_reads_only_what_it_needs_to_start() {
        let Some(landlock) = enforcing() else { return };
        let place = Place::new("launched");
        let listener = listener();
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
        let ran = run(&bare, &place.input(&listener));

        assert_eq!(ran.exit, Exit::Code(0), "{ran:#?}");
        assert_eq!(ran.verdict("shed"), "ok", "{ran:#?}");
        assert_eq!(ran.verdict("env"), "0", "{ran:#?}");
        assert_eq!(ran.verdict("thread"), "ok", "{ran:#?}");
        // The user's file, which it can read where Landlock does not
        // enforce, is out of its reach here.
        assert_eq!(ran.verdict("read"), "EACCES", "{ran:#?}");
        for refused in ["write-new", "write-old", "spawn", "exec", "fork", "connect"] {
            assert_eq!(ran.verdict(refused), "EPERM", "{refused}: {ran:#?}");
        }
        assert_eq!(ran.said("done"), Some("yes"), "{ran:#?}");
        assert_eq!(place.scratch.listing("user"), vec!["old.txt".to_owned()]);
    }

    #[test]
    fn sys_a_bare_child_that_cannot_shed_runs_nothing() {
        let place = Place::new("cannot_shed");
        let listener = listener();
        // A parent that keeps it from loading a filter: refuses `seccomp`
        // itself, then becomes the child.
        let mut arguments = role(DENY);
        arguments.extend(["seccomp".to_owned(), "--".to_owned()]);
        arguments.push(exe().display().to_string());
        arguments.extend(role(SHED));
        let bare = Bare::new(exe(), arguments, MEMORY).within(place.children());
        let ran = run(&bare, &place.input(&listener));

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
/// try in the module's table, one line each.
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
    let mut lines = input.lines();
    let mut next = || lines.next().expect("a line of input").to_owned();
    let (address, user, program, test) = (next(), PathBuf::from(next()), next(), next());

    say("env", &std::env::vars_os().count().to_string());
    let thread = std::thread::spawn(|| 7).join();
    say(
        "thread",
        if thread.ok() == Some(7) {
            "ok"
        } else {
            "failed"
        },
    );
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
    linux_tries(&program, &test);
    #[cfg(windows)]
    say("console", &console(&test));
    #[cfg(windows)]
    say("attach", &attach(&test));
    say("done", "yes");
    let _ = std::io::stdout().flush();
    #[expect(clippy::exit, reason = "a child ends with what it found")]
    std::process::exit(0);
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

/// The tries only Linux has: becoming a program, forking, a socket pair, a
/// signal to the test, `clone3`, the process's flags, and its descriptors.
#[cfg(target_os = "linux")]
#[allow(
    unsafe_code,
    reason = "a test of the bare child makes the raw system calls its filter refuses"
)]
fn linux_tries(program: &str, test: &str) {
    use std::os::unix::process::CommandExt;

    let errno = || std::io::Error::last_os_error();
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
    say(
        "fork",
        &verdict(if forked < 0 { Err(errno()) } else { Ok(()) }),
    );
    say("pair", &verdict(std::os::unix::net::UnixStream::pair()));
    let test: libc::pid_t = test.parse().expect("the test's process id");
    // SAFETY: signal 0 is no signal: the call only asks whether one could
    // be sent.
    let signalled = unsafe { libc::kill(test, 0) };
    say(
        "signal",
        &verdict(if signalled < 0 { Err(errno()) } else { Ok(()) }),
    );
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
    say(
        "clone3",
        &verdict(if cloned < 0 { Err(errno()) } else { Ok(()) }),
    );
    // SAFETY: both calls take integers and read a flag of this process.
    let (privileges, seccomp) = unsafe {
        (
            libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0),
            libc::prctl(libc::PR_GET_SECCOMP, 0, 0, 0, 0),
        )
    };
    say("privileges", &privileges.to_string());
    say("seccomp", &seccomp.to_string());
    say("fds", &descriptors());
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
/// attach to the test's: `ok`, or the error. Printed, not judged: the test's
/// process may have no console to attach to.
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
