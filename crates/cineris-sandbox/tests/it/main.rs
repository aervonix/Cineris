//! System tests (tier 3) of process trees: real processes, started, stopped
//! and killed.
//!
//! The children are this test binary run again
//! (`cineris_testkit::children`): each reports to the test over a loopback
//! socket and keeps the connection until it dies, so a test sees a process
//! start and sees it go, and never waits a fixed time. Every limit below is
//! a bound on a failure.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    reason = "a process test starts processes, fails by panicking, and says what it measured"
)]

mod bare;
#[cfg(all(target_os = "linux", feature = "backends"))]
mod confined;
#[cfg(windows)]
mod console;
#[cfg(windows)]
mod default_list;
mod harden;
#[cfg(target_os = "linux")]
mod helpers;
mod perf;
#[cfg(target_os = "linux")]
mod reach;
#[cfg(windows)]
mod session;
mod tree;

use std::process::Command;
use std::time::Duration;

use cineris_sandbox::tree::{Guard, Tree, run_guard};
use cineris_testkit::children::{ChildSpec, run_if_child};

/// The test that a child process enters by.
const ENTRY: &str = "child_entry";

/// The argument that makes this binary the guard.
const GUARD: &str = "cin-guard";

/// The arguments that make this binary a harness that starts one tree and
/// then stays until it is killed: with the guard, and without it.
const HARNESS: &str = "cin-harness";
const BARE_HARNESS: &str = "cin-harness-bare";

/// The argument that makes this binary start one tree, wait for its
/// command, and exit with [`WAITED`] plus the command's exit code.
const WAITER: &str = "cin-waiter";

/// What a waiter adds to the exit code it reports, so that the code is
/// plainly a waiter's answer.
const WAITED: i32 = 40;

/// How long a test lets something take before it calls it a failure.
const LIMIT: Duration = Duration::from_secs(30);

/// The argument that makes this binary the sandbox launcher: what follows
/// it is what the launcher's hidden subcommand is given.
const LAUNCH: &str = "cin-launch";

/// The argument that makes this binary a network helper: it tries one kind
/// of socket and prints `net: ok` or `net: refused <kind of error>`.
const NET: &str = "cin-net";

/// The argument that makes this binary install a seccomp filter that
/// refuses one system call, and then become the command after `--`: a
/// parent that keeps the launcher from confining itself.
const DENY: &str = "cin-deny";

/// The argument that makes this binary make one raw system call and print
/// what came of it (`helpers::call`).
const CALL: &str = "cin-call";

/// The argument that makes this binary a bare child that sheds and then
/// tries what it must not be able to do (`bare::shed_child`).
const SHED: &str = "cin-shed";

/// The argument that makes this binary a bare child that does not shed and
/// says what it was started with (`bare::bare_child`).
const BARE: &str = "cin-bare";

/// The argument that makes this binary a harness with a console of its own
/// that starts a bare child, which sheds and tries to attach to that
/// console (`bare::console_harness`).
const CONSOLE: &str = "cin-console";

/// The argument that makes this binary a bare child that sheds and then
/// makes a call of the x32 table (`bare::x32_child`).
const X32: &str = "cin-x32";

/// The argument that makes this binary make one system call that reaches
/// beyond what it owns, and print what came of it (`reach::reach`).
const REACH: &str = "cin-reach";

/// What the test runner runs as an ordinary test, which passes at once, and
/// what a test runs again as a child, as the guard, or as a harness.
#[test]
fn child_entry() {
    let arguments: Vec<String> = std::env::args().collect();
    if arguments.iter().any(|argument| argument == GUARD) {
        run_guard();
        return;
    }
    #[cfg(windows)]
    if arguments.iter().any(|argument| argument == console::REPORT) {
        console::report();
    }
    #[cfg(windows)]
    default_list::role(&arguments);
    // The first of these words is this process's role: what follows it may
    // hold another, which is the role of the process it starts.
    let role = arguments.iter().position(|argument| {
        [LAUNCH, NET, DENY, CALL, REACH, SHED, BARE, CONSOLE, X32].contains(&argument.as_str())
    });
    match role.map(|at| (at, arguments[at].as_str())) {
        Some((at, LAUNCH)) => {
            let rest = std::env::args_os().skip(at + 1).collect();
            let code = cineris_sandbox::launch::run(rest);
            #[expect(
                clippy::exit,
                reason = "the launcher ends as the hidden subcommand does"
            )]
            std::process::exit(code);
        }
        #[cfg(target_os = "linux")]
        Some((at, NET)) => helpers::net(&arguments[at + 1], &arguments[at + 2]),
        #[cfg(target_os = "linux")]
        Some((at, CALL)) => helpers::call(&arguments[at + 1]),
        #[cfg(target_os = "linux")]
        Some((at, REACH)) => reach::reach(&arguments[at + 1], &arguments[at + 2..]),
        #[cfg(all(target_os = "linux", feature = "backends"))]
        Some((at, DENY)) => helpers::deny(&arguments[at + 1], &arguments[at + 3..]),
        Some((_, SHED)) => bare::shed_child(),
        Some((_, BARE)) => bare::bare_child(),
        #[cfg(windows)]
        Some((_, CONSOLE)) => bare::console_harness(),
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        Some((_, X32)) => bare::x32_child(),
        _ => {}
    }
    if arguments
        .iter()
        .any(|argument| argument == harden::STANDING)
    {
        harden::say_standing();
    }
    let harness = arguments
        .iter()
        .position(|argument| argument == HARNESS || argument == BARE_HARNESS || argument == WAITER);
    if let Some(at) = harness {
        // Everything after `--` is the command of the one tree.
        let rest = arguments
            .iter()
            .position(|argument| argument == "--")
            .expect("a harness is given a command");
        let mut command = Command::new(&arguments[rest + 1]);
        command.args(&arguments[rest + 2..]);
        if arguments[at] == WAITER {
            let tree = Tree::spawn(command, None).expect("start the tree");
            let code = match tree.wait() {
                Ok(cineris_sandbox::tree::Exit::Code(code)) => WAITED + code,
                other => {
                    println!("the wait did not say how the command ended: {other:?}");
                    99
                }
            };
            tree.end();
            #[expect(clippy::exit, reason = "a child process ends with what it found")]
            std::process::exit(code);
        }
        let guard = (arguments[at] == HARNESS).then(guard);
        let _tree = Tree::spawn(command, guard.as_ref()).expect("start the tree");
        // A harness that is killed never gets to end its trees.
        loop {
            std::thread::park();
        }
    }
    run_if_child();
}

/// The guard: this binary, entered by the same test.
fn guard() -> Guard {
    Guard::new(
        std::env::current_exe().expect("the test binary has a path"),
        ["--exact", ENTRY, "--nocapture", GUARD],
    )
}

/// The command that starts a harness which starts `child` as its one tree.
fn harness(kind: &str, child: &ChildSpec) -> Command {
    harness_through(&[], kind, child)
}

/// The same, started through the program and arguments in `through`: a
/// shell that sets something up and then becomes the harness.
fn harness_through(through: &[&str], kind: &str, child: &ChildSpec) -> Command {
    let (program, arguments) = child.arguments(ENTRY);
    let own = std::env::current_exe().expect("the test binary has a path");
    let mut command = match through.split_first() {
        Some((first, rest)) => {
            let mut command = Command::new(first);
            command.args(rest).arg(own);
            command
        }
        None => Command::new(own),
    };
    command
        .args(["--exact", ENTRY, "--nocapture", kind, "--"])
        .arg(program)
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}
