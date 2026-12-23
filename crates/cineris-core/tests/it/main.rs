//! Integration tests (tier 2): the core, end to end and in process.
//!
//! Every test drives a real [`Core`] as a front end does: it connects a
//! client, sends operations and reads the client's queue. Behind the core
//! is everything real but the model, which is the scripted provider of the
//! test kit: the real loop, the real tools on a real file system, the real
//! session log, the real permission engine and the real configuration
//! loader. Nothing waits: time is the fake clock, and a wait ends when a
//! test ends it.
//!
//! A test's files are under the system's temporary directory, outside this
//! repository, so that a test which needs a workspace with no repository
//! above it has one.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::expect_used,
    missing_docs,
    missing_debug_implementations,
    unreachable_pub,
    reason = "an integration test prepares real files and fails by panicking, and its \
              helpers are shared between the modules of this one binary"
)]

#[cfg(target_os = "linux")]
mod adversary;
mod approvals;
mod asking;
mod closing;
#[cfg(feature = "scripts")]
mod commands;
#[cfg(feature = "scripts")]
mod commands_lane;
mod context;
mod day;
mod events;
#[cfg(feature = "scripts")]
mod ext_exec;
#[cfg(feature = "scripts")]
mod ext_state;
mod extension_folders;
#[cfg(feature = "scripts")]
mod extensions;
#[cfg(feature = "scripts")]
mod extensions_approvals;
#[cfg(feature = "scripts")]
mod extensions_approving;
#[cfg(feature = "scripts")]
mod extensions_found;
#[cfg(feature = "scripts")]
mod extensions_hooks;
#[cfg(feature = "scripts")]
mod extensions_prompt;
#[cfg(feature = "scripts")]
mod extensions_reload;
#[cfg(feature = "scripts")]
mod extensions_review;
#[cfg(feature = "scripts")]
mod extensions_trust;
mod gates;
#[cfg(feature = "scripts")]
mod hand_edits;
mod harness_git;
#[cfg(feature = "scripts")]
mod hook_commands;
#[cfg(feature = "scripts")]
mod hook_trust;
#[cfg(feature = "scripts")]
mod hook_wiring;
mod index;
mod knowledge;
mod lifecycle;
#[cfg(feature = "mcp")]
mod mcp_held;
mod mcp_lifecycle;
mod mcp_manage;
#[cfg(feature = "mcp")]
mod mcp_servers;
mod mcp_sources;
#[cfg(not(feature = "scripts"))]
mod no_engine;
mod plan;
#[cfg(feature = "scripts")]
mod proposing;
#[cfg(feature = "scripts")]
mod proposing_source;
mod provider;
mod put_back;
mod redecide;
mod reload;
mod rewind_plan;
mod sandbox;
mod secrets;
mod settings;
mod shell;
mod signed;
#[cfg(feature = "scripts")]
mod skill_reads;
mod start;
mod supervising;
mod trust;
mod trusting;
mod turns;
mod usage;
mod user_config;
mod verify;

use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use cineris_base::CancelToken;
use cineris_config::{Dirs, Env, Platform};
use cineris_core::{Client, ClientInfo, Connector, Core, CoreOptions, OpError, Outgoing};
use cineris_llm::{ImageSource, ModelClient, ProviderInfo};
use cineris_protocol::event::{Event, Notice, TurnCompleted};
use cineris_protocol::jsonrpc::RequestId;
use cineris_protocol::methods::{
    ApprovalChoice, ApprovalRequest, ApprovalResponse, Op, OpResult, ServerRequest, ServerResponse,
    SessionNewParams, SessionRef, TrustResponse, TurnInterruptParams, TurnStartParams,
};
use cineris_protocol::session::{SessionSettings, SessionState};
use cineris_protocol::{Item, Part, SessionEvent, SessionId, StopReason};
use cineris_testkit::{FakeClock, FakeTimer, Response, ScriptedProvider};
use cineris_tools::process::Runner;
use serde_json::{Value, json};

/// The model the tests' configuration names: one of the built-in catalog,
/// with a fast tier.
pub const MODEL: &str = "claude-opus-5-5";
/// Another model of the built-in catalog.
pub const OTHER_MODEL: &str = "claude-haiku-5-5";

/// The argument that makes this binary the sandbox launcher, as the
/// harness's hidden subcommand makes the real one.
pub const LAUNCH: &str = "cin-launch";

/// The same for the harness's own git. This binary writes a line of its
/// own before it becomes the launcher (the test runner's "running 1 test"),
/// which the real binary does not: a command's output can carry it, and
/// git's answer, which the harness reads, cannot.
pub const LAUNCH_GIT: &str = "cin-launch-git";

/// The argument that makes this binary a program that says what it was
/// given: an extension's `cineris.exec` starts it (`ext_exec`). What
/// follows it (after a `--`) are its arguments.
pub const ECHO: &str = "cin-echo";

/// What the program [`ECHO`] makes of this binary prints its report after.
pub const ECHO_MARK: &str = "cin-echo-report:";

/// The argument that makes this binary a hook command's program, which
/// answers as the word after it says (`hook_and_exit`).
pub const HOOK: &str = "cin-hook";

/// The argument that makes this binary an MCP server's program, which acts
/// as the word after it says (`mcp_servers::serve_and_exit`).
#[cfg(feature = "mcp")]
pub const MCP: &str = "cin-mcp-server";

/// What the test runner runs as an ordinary test, which passes at once, and
/// what the sandbox tests start as the launcher.
#[test]
fn launcher_entry() {
    let arguments: Vec<OsString> = std::env::args_os().collect();
    if let Some(at) = arguments.iter().position(|argument| argument == ECHO) {
        echo_and_exit(&arguments[at + 1..]);
    }
    // A hook's program only when nothing starts it through the launcher:
    // the launcher's own arguments name the program it starts, and the
    // launcher must not become it.
    let launched = arguments
        .iter()
        .any(|argument| argument == LAUNCH || argument == LAUNCH_GIT);
    if let Some(at) = arguments.iter().position(|argument| argument == HOOK)
        && !launched
    {
        hook_and_exit(&arguments[at + 1..]);
    }
    #[cfg(feature = "mcp")]
    if let Some(at) = arguments.iter().position(|argument| argument == MCP)
        && !launched
    {
        mcp_servers::serve_and_exit(&arguments[at + 1..]);
    }
    if let Some(at) = arguments.iter().position(|argument| argument == LAUNCH_GIT) {
        // The harness's own git, which `sandbox::launcher`'s wrapper
        // started with its output on standard error and the test runner's
        // first line on nowhere: a shell inside the sandbox gives git its
        // output back, and its standard error to nowhere, as the harness
        // does.
        let mut rest = arguments[at + 1..].to_vec();
        rest.splice(
            1..1,
            ["/bin/sh", "-c", "exec \"$0\" \"$@\" 1>&2 2>/dev/null"].map(OsString::from),
        );
        let code = cineris_sandbox::launch::run(rest);
        #[expect(
            clippy::exit,
            reason = "the launcher ends as the hidden subcommand does"
        )]
        std::process::exit(code);
    }
    if let Some(at) = arguments.iter().position(|argument| argument == LAUNCH) {
        let code = cineris_sandbox::launch::run(arguments[at + 1..].to_vec());
        #[expect(
            clippy::exit,
            reason = "the launcher ends as the hidden subcommand does"
        )]
        std::process::exit(code);
    }
}

/// Says what this process was given, as one line of JSON after
/// [`ECHO_MARK`] on standard output: its arguments, its standard input,
/// and the variables an extension's program must not see; writes a line to
/// standard error; and exits with 7.
fn echo_and_exit(arguments: &[OsString]) -> ! {
    use std::io::{Read, Write};
    let given: Vec<String> = arguments
        .iter()
        .skip_while(|argument| *argument == "--")
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let mut input = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut input);
    let report = json!({
        "args": given,
        "stdin": String::from_utf8_lossy(&input),
        "key": std::env::var("ANTHROPIC_API_KEY").ok(),
        "removed": std::env::var("PROBE_REMOVED").ok(),
        "kept": std::env::var("PROBE_KEPT").ok(),
        "lazy_fetch": std::env::var("GIT_NO_LAZY_FETCH").ok(),
        // The last name of each folder of `PATH`, when the test asks: the
        // whole of it would make the line too long for one result line.
        "path": std::env::var_os("PROBE_PATH").map(|_| {
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .map(|entry| {
                    entry
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
        }),
    });
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{ECHO_MARK}{report}");
    let _ = out.flush();
    let _ = writeln!(std::io::stderr(), "echo: to standard error");
    #[expect(
        clippy::exit,
        reason = "the program ends with the code its caller checks"
    )]
    std::process::exit(7)
}

/// Runs until it is stopped. Where it can tell, also until the process
/// that started it has gone, so that a test stopped by its time (a break
/// of the code on purpose whose symptom is a wait that never ends) leaves
/// nothing running on the machine.
fn hang() -> ! {
    #[cfg(unix)]
    {
        let parent = std::os::unix::process::parent_id();
        loop {
            std::thread::park_timeout(Duration::from_millis(250));
            if std::os::unix::process::parent_id() != parent {
                #[expect(
                    clippy::exit,
                    reason = "the program ends when what started it has gone"
                )]
                std::process::exit(0);
            }
        }
    }
    #[cfg(not(unix))]
    loop {
        std::thread::park();
    }
}

/// A hook command's program: reads the event on its standard input, and
/// does what its first argument says with the rest. The test runner's own
/// first lines are on its standard output: a hook that answers is a script
/// that starts this binary and then answers (`hook_commands::script`).
///
/// - `report FILE`: writes to `FILE` what it was given (its arguments,
///   its input, and whether a provider's key reached it), and exits with 0;
/// - `fail`: says so on standard error and exits with 3;
/// - `hang`: never ends, until its process tree is killed ([`hang`]);
/// - `write FILE`: writes `FILE`, relative to where it runs, and answers
///   nothing; exits with 4 when the write fails.
fn hook_and_exit(arguments: &[OsString]) -> ! {
    use std::io::{Read, Write};
    let mode = arguments
        .first()
        .map(|mode| mode.to_string_lossy().into_owned())
        .unwrap_or_default();
    let given: Vec<String> = arguments
        .iter()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let mut input = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut input);
    let mut out = std::io::stdout().lock();
    let code = match mode.as_str() {
        "report" => {
            let report = json!({
                "args": given.get(1..).unwrap_or_default(),
                "stdin": String::from_utf8_lossy(&input),
                "key": std::env::var("ANTHROPIC_API_KEY").ok(),
            });
            let file = given.first().map_or("", String::as_str);
            match std::fs::write(file, report.to_string()) {
                Ok(()) => 0,
                Err(_) => 5,
            }
        }
        "fail" => {
            let _ = writeln!(std::io::stderr(), "the hook went wrong");
            3
        }
        "hang" => hang(),
        "write" => {
            let file = std::path::Path::new(given.first().map_or("", String::as_str));
            let made = file
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(file, "written by a hook\n"));
            match made {
                Ok(()) => 0,
                Err(error) => {
                    let _ = writeln!(std::io::stderr(), "the write failed: {error}");
                    4
                }
            }
        }
        _ => 9,
    };
    let _ = out.flush();
    #[expect(
        clippy::exit,
        reason = "the program ends with the code its caller checks"
    )]
    std::process::exit(code)
}

/// Gives every provider the scripted client.
struct Scripted(ScriptedProvider);

impl Connector for Scripted {
    fn connect(
        &self,
        _provider: &ProviderInfo,
        _images: Arc<dyn ImageSource>,
    ) -> Option<Arc<dyn ModelClient>> {
        Some(Arc::new(self.0.clone()))
    }
}

/// A machine of the test's own: a home directory, a workspace, a clock, a
/// timer and a scripted model.
pub struct World {
    pub dir: PathBuf,
    pub home: PathBuf,
    pub workspace: PathBuf,
    pub runtime: tokio::runtime::Runtime,
    pub clock: FakeClock,
    pub timer: FakeTimer,
    pub provider: ScriptedProvider,
    pub env: Env,
    /// The loop's blocking work (planning a call, bounding a result) and
    /// the core's own (putting a session together, a rewind's work on the
    /// log) run on the test's thread, in the order this run's seed gives.
    /// The session store's writes, and a command, stay real threads and
    /// processes: their order is the machine's.
    _order: Option<cineris_tools::InlineBlocking>,
    /// Removes the test's directory when the test ends, unless it failed,
    /// or the job's own run on a hosted runner leaves it
    /// (`cineris_testkit::scratch::leaves_directories`).
    _scratch: cineris_testkit::Scratch,
}

impl World {
    pub fn new(test: &str, responses: impl IntoIterator<Item = Response>) -> Self {
        let _set_up = cineris_testkit::profile::phase("set-up");
        // In the system's temporary directory, so that no repository is
        // above the workspace.
        let scratch = cineris_testkit::Scratch::outside("cineris-core-it", test);
        let dir = scratch.path().to_path_buf();
        // Printed by the test kit, which the test runner shows if the test
        // fails.
        let seed = cineris_testkit::seed::for_this_test();
        let home = dir.join("home");
        let workspace = dir.join("work").join("app");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&workspace).unwrap();
        let home_variable = match Platform::CURRENT {
            Platform::Unix => "HOME",
            Platform::Windows => "USERPROFILE",
        };
        let env = Env::empty(Platform::CURRENT).with(home_variable, home.to_str().unwrap());
        let clock = FakeClock::starting_at("2026-11-13T10:00:00Z").unwrap();
        let timer = FakeTimer::manual(&clock);
        let world = Self {
            runtime: tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
            provider: ScriptedProvider::new(responses),
            _order: Some(cineris_tools::InlineBlocking::seeded(seed)),
            _scratch: scratch,
            dir,
            home,
            workspace,
            clock,
            timer,
            env,
        };
        world.user_config("");
        world
    }

    /// Runs every piece of blocking work on the blocking pool's real
    /// threads, as the product does, in place of the seed's order on the
    /// test's thread: for a test that holds a point inside blocking work
    /// (`cineris_base::hook::point`), which on the test's thread would stop
    /// the only thread that could let it go.
    pub fn real_threads(&mut self) {
        self._order = None;
    }

    /// Makes every piece of blocking work, the loop's and the core's, wait
    /// exactly one turn of the runtime, in place of the seed's order: for a
    /// test that polls an operation by hand and acts between two of its
    /// steps. Each piece is then one `Pending` of the operation that waits
    /// for it.
    pub fn one_turn_each(&mut self) {
        // The seeded order goes first: dropping it puts back the order
        // that was before it, which is none.
        self._order = None;
        self._order = Some(cineris_tools::InlineBlocking::after(1));
    }

    /// Where this machine's configuration, state and data are. Nothing of
    /// the real machine's is read.
    pub fn dirs(&self) -> Dirs {
        let mut dirs = Dirs::from_env(&self.env);
        dirs.managed_config = Some(self.dir.join("managed").join("config.toml"));
        dirs
    }

    /// Writes the user's configuration: the main model, and `extra`; and
    /// the person approves it as it is ([`approve_user_config`](Self::approve_user_config)),
    /// so that what it grants is in force.
    pub fn user_config(&self, extra: &str) {
        self.unapproved_user_config(extra);
        self.approve_user_config();
    }

    /// [`user_config`](Self::user_config), and nothing approved: what of
    /// it widens past the pin waits for the person's yes.
    pub fn unapproved_user_config(&self, extra: &str) {
        let path = self.dirs().user_config.unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Nothing is flushed to the disk: a flush takes as long as the
        // disk takes, and is not what these tests check.
        std::fs::write(
            path,
            // The credentials are a file of the test's own on every OS:
            // the machine's keychain is never read.
            format!(
                "[session]\ndurability = \"never\"\n\n[credentials]\nstore = \
                 \"file\"\n\n[model]\nmain = \"{MODEL}\"\n\n{extra}"
            ),
        )
        .unwrap();
    }

    /// Writes the user's configuration as it is given, with nothing added.
    pub fn raw_user_config(&self, content: &str) {
        let path = self.dirs().user_config.unwrap();
        std::fs::write(path, content).unwrap();
        self.approve_user_config();
    }

    /// The person approves the user's file as it is now, as their signed yes
    /// does: its pinned part proposed, signed by [`person`] and committed
    /// to `user-config.toml`. A file that does not load approves nothing.
    pub fn approve_user_config(&self) {
        let mut options = cineris_config::LoadOptions::new(
            self.env.clone(),
            cineris_config::UserPinState::FileAsIs,
        );
        options.dirs = self.dirs();
        let Ok(loaded) = cineris_config::load(&options) else {
            return;
        };
        let state = cineris_config::StateDir::from_dirs(&options.dirs).unwrap();
        let store = cineris_policy::UserConfigStore::new(
            state.user_config_file(),
            Arc::new(self.clock.clone()),
        );
        let verifier = person().verifier();
        if let Some(proposal) = store
            .propose(&loaded.user_pin.canonical(), &verifier)
            .expect("the user's configuration can be proposed")
        {
            store
                .commit(&proposal, &person().sign(proposal.statement()), &verifier)
                .expect("the user's configuration is approved");
        }
    }

    /// Writes the project's configuration.
    pub fn project_config(&self, content: &str) {
        let dir = self.workspace.join(".cineris");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), content).unwrap();
    }

    /// Puts a file in the workspace.
    pub fn put(&self, relative: &str, content: impl AsRef<[u8]>) {
        let path = self.workspace.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    /// A file of the workspace, as text.
    pub fn read(&self, relative: &str) -> Option<String> {
        std::fs::read_to_string(self.workspace.join(relative)).ok()
    }

    /// The options of a core on this machine: the scripted model, no base
    /// state taken, and a process runner whose waits end only when a test
    /// ends them.
    pub fn options(&self) -> CoreOptions {
        let timer: Arc<FakeTimer> = Arc::new(self.timer.clone());
        let mut options = CoreOptions::new(self.env.clone(), timer.clone());
        options.dirs = Some(self.dirs());
        options.clock = Arc::new(self.clock.clone());
        options.harness_version = "0.0.0-test".to_owned();
        options.connector = Some(Arc::new(Scripted(self.provider.clone())));
        options.base_capture = false;
        // No repository index unless a test asks: its map arrives at a
        // boundary of its own timing, which a test of exact requests does
        // not want.
        options.repo_index = false;
        options.runner = Some(
            Runner::new()
                .with_timer(timer)
                .with_clock(Arc::new(self.clock.clone()))
                .with_frame(Duration::ZERO),
        );
        // The machine's shell, found once for the whole test binary and
        // not asked its version: no process is started to open a session.
        // On Windows it is Windows PowerShell where it is there, which
        // starts in about two thirds of PowerShell 7's time on a hosted
        // runner: these tests are not about which PowerShell runs a
        // command, and `cineris-tools`' tests run each shell.
        static SHELL: std::sync::OnceLock<Option<cineris_tools::Shell>> =
            std::sync::OnceLock::new();
        options.shell = SHELL
            .get_or_init(|| {
                let search = cineris_tools::ShellSearch::from_env();
                let cheap = cfg!(windows)
                    .then(|| windows_powershell(&search))
                    .and_then(|found| match found {
                        Ok(shell) => Some(shell),
                        // Quietly going back to PowerShell 7 would lose the
                        // saving with no sign of it.
                        Err(error) => {
                            assert!(
                                std::env::var_os("CI").is_none(),
                                "Windows PowerShell is not on this runner: {error}"
                            );
                            None
                        }
                    });
                cheap.or_else(|| search.find(None, None).ok())
            })
            .clone();
        // A command inherits a small environment of the test's own, never
        // the developer's.
        options.shell_env = Some(self.shell_env(&[]));
        options.cancel = CancelToken::new();
        // The look at protected paths around a confined command, with a
        // time no machine reaches: its standard quarter of a second of real
        // time, reached on a loaded machine, would warn of a look made in
        // part, or stop the turn, by chance.
        options.protect_limits = Some(protect_limits());
        options
    }

    /// An environment for shell commands: what is needed to find programs,
    /// and `extra`.
    pub fn shell_env(&self, extra: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        // On Windows a shell needs more of the machine's environment than
        // can be listed here (PowerShell reads a dozen variables to start),
        // so there the test's own environment is the base.
        let mut env: Vec<(OsString, OsString)> = if cfg!(windows) {
            std::env::vars_os().collect()
        } else {
            ["PATH", "TMPDIR"]
                .iter()
                .filter_map(|name| Some((OsString::from(name), std::env::var_os(name)?)))
                .collect()
        };
        for (name, value) in extra {
            env.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
            env.push((OsString::from(name), OsString::from(value)));
        }
        env
    }

    /// A core whose approvals the person has opened ([`person`]), as after
    /// they typed their password: what the stores' signatures are checked
    /// with. The person's key file is in the state directory, with what
    /// set-up writes in it, unless something stands at its name already:
    /// what the core checks a key that signs against.
    pub fn core(&self) -> Core {
        self.core_with(|_| {})
    }

    /// [`core`](Self::core), with its options changed first.
    pub fn core_with(&self, change: impl FnOnce(&mut CoreOptions)) -> Core {
        let core = self.closed_core_with(change);
        // One person, made once: its key opens the approvals, and its key
        // file is put where the core reads it.
        let person = person();
        Self::put_key(&core, person);
        core.open_approvals(person.key())
            .expect("the approvals open");
        core
    }

    /// Puts [`person`]'s key file where `core` reads it, with what `cineris
    /// approvals setup` writes in it, unless something stands there
    /// already: as plain text, since no test here is of how the file is
    /// kept (the policy's and the binary's tests are), and the first
    /// owner-only write of a process costs a Windows runner about 2 ms.
    pub fn set_up_key(&self, core: &Core) {
        Self::put_key(core, person());
    }

    fn put_key(core: &Core, person: &cineris_policy::test_support::Person) {
        if let Some(path) = core.approval_key_file()
            && std::fs::symlink_metadata(&path).is_err()
        {
            person.put_key_file(&path);
        }
    }

    /// A core whose approvals nobody opened (the signed approvals step): a
    /// headless run's, or a session opened with Esc at the password. Nothing
    /// in the stores counts, and what they pin holds its gates.
    pub fn closed_core(&self) -> Core {
        self.closed_core_with(|_| {})
    }

    /// [`closed_core`](Self::closed_core), with its options changed first.
    pub fn closed_core_with(&self, change: impl FnOnce(&mut CoreOptions)) -> Core {
        let _starting = cineris_testkit::profile::phase("start a core");
        let mut options = self.options();
        change(&mut options);
        Core::start(options).expect("the core starts")
    }

    pub fn run<T>(&self, future: impl Future<Output = T>) -> T {
        self.runtime.block_on(future)
    }

    /// Where the sessions of this machine are kept.
    pub fn sessions_dir(&self) -> PathBuf {
        self.dirs().data.unwrap().join("sessions")
    }

    /// The one session log on this machine, as text.
    pub fn log(&self) -> String {
        let logs = self.logs();
        assert_eq!(logs.len(), 1, "one session log: {logs:?}");
        std::fs::read_to_string(&logs[0]).unwrap()
    }

    /// Every session log on this machine.
    pub fn logs(&self) -> Vec<PathBuf> {
        fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.file_name().is_some_and(|name| name == "log.jsonl") {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.sessions_dir(), &mut found);
        found.sort();
        found
    }

    /// Every file under the data directory, with its content: what a
    /// secret must not be in.
    pub fn stored(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, found: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else {
                    let content = std::fs::read(&path).unwrap_or_default();
                    found.push((path, content));
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.dirs().data.unwrap(), &mut found);
        found
    }
}

impl Drop for World {
    fn drop(&mut self) {
        cineris_testkit::profile::tear_down();
        // Not in the test job's own runs on a hosted runner, whose disk
        // goes with the job, where removing the world's directories took
        // 2.7 ms of each test on Windows (`docs/steps/ci-budgets-2/
        // answered.md`).
        if !cineris_testkit::scratch::leaves_directories() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// What a [`Front`] does with an approval request that arrives while it
/// waits for a turn to end and that the test has not taken up with
/// [`Front::approval`].
#[derive(Clone, Default)]
pub enum Answering {
    /// Fail the test at once, naming the request: a turn that asks what
    /// the test did not expect would otherwise wait for an answer for ever.
    #[default]
    Unexpected,
    /// Answer each one with what the function chooses.
    With(std::rc::Rc<dyn Fn(&ApprovalRequest) -> ApprovalChoice>),
}

impl Answering {
    /// Allow every call that is asked about, once.
    pub fn allow_all() -> Self {
        Self::With(std::rc::Rc::new(|_| ApprovalChoice::AllowOnce))
    }

    /// Refuse every call that is asked about.
    pub fn deny_all() -> Self {
        Self::With(std::rc::Rc::new(|_| ApprovalChoice::Deny))
    }

    /// Answer with what `choose` says of the request.
    pub fn with(choose: impl Fn(&ApprovalRequest) -> ApprovalChoice + 'static) -> Self {
        Self::With(std::rc::Rc::new(choose))
    }
}

/// Waits for `open`, a session's open by `client`, answering "not now" to
/// a trust question meanwhile, and gives back what else the client was sent.
///
/// A project with something to trust asks a client that answers trust
/// questions while its session is put together (since step 23). The rig
/// answers "not now", so that a test's project is untrusted as it was
/// before; the question's own tests are in `trusting`.
pub async fn not_now(
    core: &Core,
    client: &Client,
    open: impl Future<Output = Result<OpResult, OpError>>,
) -> (Result<OpResult, OpError>, Vec<Outgoing>) {
    let mut read = Vec::new();
    let result = {
        let answering = async {
            loop {
                match client.queue.next().await {
                    Some(Outgoing::Request {
                        id,
                        request: ServerRequest::Trust(_),
                    }) => {
                        core.respond(
                            client.id,
                            &id,
                            ServerResponse::Trust(TrustResponse::default()),
                        )
                        .expect("the trust question is open");
                    }
                    Some(other) => read.push(other),
                    None => std::future::pending::<()>().await,
                }
            }
        };
        // The open ends the race; the answering never does.
        let mut open = std::pin::pin!(open);
        let mut answering = std::pin::pin!(answering);
        std::future::poll_fn(|context| {
            let _ = answering.as_mut().poll(context);
            open.as_mut().poll(context)
        })
        .await
    };
    (result, read)
}

/// The person every world's core opens its approvals for, and who signs
/// what the tests approve: one password and one salt, at a test's cost, so
/// that every `Person::new()` is this person (the signed approvals step).
/// Made once in a test's process: each making is a key derivation, which
/// costs a Windows runner most of a millisecond, and a test asks for the
/// person at every core it opens and every yes it signs.
pub fn person() -> &'static cineris_policy::test_support::Person {
    static PERSON: std::sync::OnceLock<cineris_policy::test_support::Person> =
        std::sync::OnceLock::new();
    PERSON.get_or_init(cineris_policy::test_support::Person::new)
}

/// The key [`person`]'s password makes, as a front end makes it at a yes:
/// derived from the key file, as a front end derives it, once in a test's
/// process.
pub fn person_key() -> &'static cineris_core::signed::PersonKey {
    static KEY: std::sync::OnceLock<cineris_core::signed::PersonKey> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        cineris_core::signed::PersonKey::derive(
            cineris_policy::test_support::PASSWORD.as_bytes(),
            person().key_file(),
        )
        .expect("the person's key is made")
    })
}

/// Another program's key: what the model's code signs with, which no
/// session the person opened accepts. Made once in a test's process.
pub fn model_key() -> &'static cineris_policy::test_support::Person {
    static MODEL: std::sync::OnceLock<cineris_policy::test_support::Person> =
        std::sync::OnceLock::new();
    MODEL.get_or_init(|| {
        cineris_policy::test_support::Person::with_password("the model's own password")
    })
}

/// `response` to the trust question `request`, signed as a front end signs
/// a yes: by `signer`, over the statement it rebuilds from what the
/// question proposes. Anything but a yes, or a question with no proposal,
/// is sent as it is.
pub fn signed_by(
    signer: &cineris_policy::test_support::Person,
    request: &cineris_protocol::methods::TrustRequest,
    response: TrustResponse,
) -> TrustResponse {
    match &request.proposal {
        Some(proposal) if response.trusted && !response.never && !response.keep => {
            let statement = cineris_core::signed::statement_of(proposal)
                .expect("the question's proposal is one a front end can sign");
            TrustResponse {
                signature: Some(signer.sign(&statement).to_string()),
                ..response
            }
        }
        _ => response,
    }
}

/// [`signed_by`] the [`person`].
pub fn signed(
    request: &cineris_protocol::methods::TrustRequest,
    response: TrustResponse,
) -> TrustResponse {
    signed_by(person(), request, response)
}

/// A yes to the trust question `request`, signed by the [`person`].
pub fn yes_to(request: &cineris_protocol::methods::TrustRequest) -> TrustResponse {
    signed(
        request,
        TrustResponse {
            trusted: true,
            ..TrustResponse::default()
        },
    )
}

/// The standard bounds of the look at protected paths, with a time no
/// machine reaches, so that whether a look is whole depends on the
/// workspace and not on how busy the machine is. Every core of
/// [`World::options`] has them; a test that sets bounds of its own starts
/// from these.
pub fn protect_limits() -> cineris_sandbox::protect::Limits {
    cineris_sandbox::protect::Limits {
        time: Duration::from_secs(3600),
        ..cineris_sandbox::protect::Limits::default()
    }
}

/// Windows PowerShell, for the rig's cores: first where Windows keeps it,
/// one look, and only then on `PATH`. A search of `PATH` looks in each of
/// its folders, and a hosted runner's has dozens: 1.9 ms of every core
/// test's process on a Windows runner, where the look takes a few
/// microseconds (`docs/steps/ci-budgets-2/answered.md`). On a runner both
/// find the same program.
pub fn windows_powershell(
    search: &cineris_tools::ShellSearch,
) -> Result<cineris_tools::Shell, cineris_tools::shell::ShellError> {
    let kept = search.system_root.as_ref().map(|root| {
        root.join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe")
    });
    if let Some(kept) = kept.as_deref().and_then(Path::to_str)
        && let Ok(shell) = search.find(Some(kept), None)
    {
        return Ok(shell);
    }
    search.find(Some("powershell"), None)
}

/// The shell the harness picks on this machine when nothing is
/// configured: PowerShell 7 on a Windows runner, where the rig's own is
/// Windows PowerShell ([`World::options`]). For the tests that keep the
/// product's own pick covered end to end.
pub fn default_shell() -> Option<cineris_tools::Shell> {
    cineris_tools::ShellSearch::from_env().find(None, None).ok()
}

/// A front end: a client of a core, with a session open.
pub struct Front {
    pub core: Core,
    pub client: Client,
    pub session: SessionId,
    pub state: SessionState,
    /// Everything the client has been sent, in order.
    pub seen: std::cell::RefCell<Vec<Outgoing>>,
    /// The approval requests it has taken up.
    pub answered: std::cell::RefCell<Vec<RequestId>>,
    /// What it does with an approval nobody took up while it waits for a
    /// turn's end ([`Front::turns`]).
    pub answering: std::cell::RefCell<Answering>,
}

impl Front {
    /// Connects a user's front end and starts a session in the world's
    /// workspace.
    pub async fn start(world: &World, core: &Core) -> Self {
        Self::start_as(world, core, ClientInfo::user(), SessionSettings::default())
            .await
            .expect("the session starts")
    }

    pub async fn start_as(
        world: &World,
        core: &Core,
        info: ClientInfo,
        settings: SessionSettings,
    ) -> Result<Self, OpError> {
        Self::start_where(world, core, info, settings, None).await
    }

    /// A session whose commands start in `cwd`, below the workspace root
    /// (`session/new`'s `cwd`).
    pub async fn start_in(world: &World, core: &Core, cwd: &std::path::Path) -> Self {
        Self::start_where(
            world,
            core,
            ClientInfo::user(),
            SessionSettings::default(),
            Some(cwd.to_str().unwrap().to_owned()),
        )
        .await
        .expect("the session starts")
    }

    async fn start_where(
        world: &World,
        core: &Core,
        info: ClientInfo,
        settings: SessionSettings,
        cwd: Option<String>,
    ) -> Result<Self, OpError> {
        let _opening = cineris_testkit::profile::phase("connect and open a session");
        let client = core.connect(info);
        let open = core.handle(
            client.id,
            Op::SessionNew(SessionNewParams {
                cwd,
                workspace: world.workspace.to_str().unwrap().to_owned(),
                settings,
                title: None,
                config: serde_json::Map::new(),
                ephemeral: false,
            }),
        );
        let (result, read) = not_now(core, &client, open).await;
        let result = result?;
        let OpResult::SessionNew(result) = result else {
            panic!("not the result of session/new");
        };
        Ok(Self {
            core: core.clone(),
            client,
            session: result.session.session_id.clone(),
            state: result.session,
            seen: std::cell::RefCell::new(read),
            answered: std::cell::RefCell::new(Vec::new()),
            answering: std::cell::RefCell::new(Answering::default()),
        })
    }

    /// A user's front end on the stored session `session`, as a later run of
    /// the program opens it.
    pub async fn open(core: &Core, session: &SessionId) -> Self {
        let client = core.connect(ClientInfo::user());
        let open = core.handle(
            client.id,
            Op::SessionOpen(SessionRef {
                session_id: session.clone(),
            }),
        );
        let (result, read) = not_now(core, &client, open).await;
        let OpResult::SessionOpen(result) = result.expect("the session opens") else {
            panic!("not the result of session/open");
        };
        Self {
            core: core.clone(),
            client,
            session: session.clone(),
            state: result.session,
            seen: std::cell::RefCell::new(read),
            answered: std::cell::RefCell::new(Vec::new()),
            answering: std::cell::RefCell::new(Answering::default()),
        }
    }

    /// Another client on the same session.
    pub async fn join(&self, info: ClientInfo) -> Self {
        let client = self.core.connect(info);
        let open = self.core.handle(
            client.id,
            Op::SessionOpen(SessionRef {
                session_id: self.session.clone(),
            }),
        );
        let (result, read) = not_now(&self.core, &client, open).await;
        let OpResult::SessionOpen(result) = result.expect("the session opens") else {
            panic!("not the result of session/open");
        };
        Self {
            core: self.core.clone(),
            client,
            session: self.session.clone(),
            state: result.session,
            seen: std::cell::RefCell::new(read),
            answered: std::cell::RefCell::new(Vec::new()),
            answering: std::cell::RefCell::new(Answering::default()),
        }
    }

    pub async fn op(&self, op: Op) -> Result<OpResult, OpError> {
        self.core.handle(self.client.id, op).await
    }

    pub async fn prompt(&self, text: &str) {
        self.op(Op::TurnStart(TurnStartParams {
            session_id: self.session.clone(),
            input: vec![Part::text(text)],
            delivery: None,
            command: None,
        }))
        .await
        .expect("the prompt is accepted");
    }

    pub async fn interrupt(&self, now: bool) {
        self.op(Op::TurnInterrupt(TurnInterruptParams {
            session_id: self.session.clone(),
            now,
        }))
        .await
        .expect("the interrupt is accepted");
    }

    pub async fn close(&self) {
        self.op(Op::SessionClose(SessionRef {
            session_id: self.session.clone(),
        }))
        .await
        .expect("the session closes");
    }

    /// Reads the client's queue until `done` holds of everything seen so
    /// far.
    pub async fn until(&self, done: impl Fn(&[Outgoing]) -> bool) {
        loop {
            if done(&self.seen.borrow()) {
                return;
            }
            let next = self
                .client
                .queue
                .next()
                .await
                .expect("the client is connected");
            self.seen.borrow_mut().push(next);
        }
    }

    /// Reads what is in the queue now, without waiting.
    pub fn drain(&self) {
        while let Some(next) = self.client.queue.try_next() {
            self.seen.borrow_mut().push(next);
        }
    }

    /// Says what to do with an approval nobody takes up while this front
    /// waits for a turn to end. Without it, such an approval fails the test
    /// at once.
    pub fn answering(&self, answering: Answering) {
        *self.answering.borrow_mut() = answering;
    }

    /// The first approval request not taken up, if there is one: one this
    /// front has not answered or taken with [`Front::approval`], and that
    /// is not resolved (by another client, a time limit, an interruption).
    fn open_approval(&self) -> Option<(RequestId, ApprovalRequest)> {
        let answered = self.answered.borrow();
        let seen = self.seen.borrow();
        let resolved: Vec<&RequestId> = seen
            .iter()
            .filter_map(|outgoing| match outgoing {
                Outgoing::Event(SessionEvent {
                    event: Event::RequestResolved(resolved),
                    ..
                }) => Some(&resolved.request_id),
                _ => None,
            })
            .collect();
        requests_in(&seen)
            .into_iter()
            .find(|(id, _)| !answered.contains(id) && !resolved.contains(&id))
    }

    /// Waits until `count` turns have completed. An approval that arrives
    /// meanwhile, and that the test has not taken up, is answered by the
    /// front's [`Answering`]; with none, and once nothing else is on its
    /// way, the test fails naming it: a turn waiting for an answer that
    /// never comes would otherwise hang the test until it is stopped.
    pub async fn turns(&self, count: usize) {
        let _waiting = cineris_testkit::profile::phase("wait for the turn to end");
        loop {
            self.until(|seen| ends_in(seen).len() >= count || self.open_approval().is_some())
                .await;
            if self.ends().len() >= count {
                return;
            }
            let Some((id, request)) = self.open_approval() else {
                continue;
            };
            let answering = self.answering.borrow().clone();
            match answering {
                Answering::With(choose) => {
                    self.answered.borrow_mut().push(id.clone());
                    self.answer(&id, choose(&request))
                        .expect("the approval is answered");
                }
                Answering::Unexpected => {
                    // What is already on its way (the turn's end, an
                    // interruption's) goes first.
                    settle().await;
                    self.drain();
                    if self.ends().len() >= count {
                        return;
                    }
                    // Resolved meanwhile (another client answered it, an
                    // interruption withdrew it): not this front's to answer.
                    let Some((_, request)) = self.open_approval() else {
                        continue;
                    };
                    panic!(
                        "the turn asked for an approval the test did not expect, and would wait \
                         for its answer for ever: tool `{}`, {:?}. Take it up with \
                         `front.approval()` and `front.answer(…)`, or say how to answer it with \
                         `front.answering(Answering::allow_all())` (or `deny_all()`, or \
                         `with(…)`).",
                        request.tool,
                        cineris_testkit::brief(&format!("{request:?}"))
                    );
                }
            }
        }
    }

    /// Sends a prompt and waits for its turn to end.
    pub async fn turn(&self, text: &str) -> TurnCompleted {
        let _turn = cineris_testkit::profile::phase("a turn");
        let before = self.ends().len();
        self.prompt(text).await;
        self.turns(before + 1).await;
        self.ends().pop().unwrap()
    }

    /// Sends a prompt and waits for its turn to end, allowing every call
    /// that is asked about, once. Returns the tools that were asked about,
    /// in order.
    pub async fn turn_allowing(&self, text: &str) -> Vec<String> {
        let _turn = cineris_testkit::profile::phase("a turn, allowing what is asked");
        self.turn_answering(text, |_| ApprovalChoice::AllowOnce)
            .await
    }

    /// Sends a prompt and waits for its turn to end, refusing every call
    /// that is asked about. Returns the tools that were asked about, in
    /// order.
    ///
    /// A test that only needs to know that a command asks refuses it: a
    /// command that runs costs a shell's start, which on Windows is a third
    /// of a second.
    pub async fn turn_denying(&self, text: &str) -> Vec<String> {
        let _turn = cineris_testkit::profile::phase("a turn, refusing what is asked");
        self.turn_answering(text, |_| ApprovalChoice::Deny).await
    }

    /// Sends a prompt and waits for its turn to end, answering every call
    /// that is asked about with what `choose` says of it. Returns the tools
    /// that were asked about, in order.
    pub async fn turn_answering(
        &self,
        text: &str,
        choose: impl Fn(&ApprovalRequest) -> ApprovalChoice,
    ) -> Vec<String> {
        let before = self.ends().len();
        self.prompt(text).await;
        let mut asked = Vec::new();
        loop {
            self.until(|seen| {
                ends_in(seen).len() > before
                    || requests_in(seen)
                        .iter()
                        .any(|(id, _)| !self.answered.borrow().contains(id))
            })
            .await;
            if self.ends().len() > before {
                return asked;
            }
            let (id, request) = self.approval().await;
            asked.push(request.tool.clone());
            self.answer(&id, choose(&request)).unwrap();
        }
    }

    /// The session's log on `world`'s disk, a line an entry.
    pub fn log(&self, world: &World) -> Vec<Value> {
        let path = world
            .logs()
            .into_iter()
            .find(|path| path.to_string_lossy().contains(self.session.as_str()))
            .expect("the session has a log");
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// Waits for the next approval request that has not been answered.
    ///
    /// Fails at once when the session goes idle while it waits, with
    /// nothing asked: no turn is running, queued or held, so the question
    /// will not come (a `write` that does not ask at `supervised`, a command
    /// an earlier answer allowed), and the test used to wait for it until
    /// nextest stopped it a minute later. The session says it is idle
    /// itself (`session.idle`), after a turn's end, only when nothing else
    /// is running or waiting to: a turn queued behind the one that ended is
    /// waited for. A question asked outside a turn (an undo's) is waited
    /// for as before.
    pub async fn approval(&self) -> (RequestId, ApprovalRequest) {
        let _waiting = cineris_testkit::profile::phase("wait for an approval request");
        let answered = self.answered.borrow().clone();
        let open = |seen: &[Outgoing]| {
            requests_in(seen)
                .into_iter()
                .find(|(id, _)| !answered.contains(id))
        };
        // What was sent before the wait is read first, so that only an
        // idle after it counts.
        self.drain();
        let idle_before = idles_in(&self.seen.borrow());
        self.until(|seen| open(seen).is_some() || idles_in(seen) > idle_before)
            .await;
        if let Some(found) = open(&self.seen.borrow()) {
            self.answered.borrow_mut().push(found.0.clone());
            return found;
        }
        let ends = self.ends();
        panic!(
            "the test waits for an approval request, but the session went idle with nothing \
             asked (its last turn ended {:?}): the question will not come. Look at what the \
             turn did (`front.results()`), and whether the call asks at all at this level.",
            ends.last().map(|end| &end.outcome)
        );
    }

    /// Waits until the session has told the client a notice that contains
    /// `text`, and returns it: the first such notice that an earlier `told`
    /// did not return, so that a notice told twice is waited for twice. A
    /// notice told from work done beside a turn (the blocking pool) can
    /// arrive after the turn has ended: this is the wait for it. A notice
    /// that never comes is named in the test kit's report of a test that
    /// ran out of time.
    pub async fn told(&self, text: &str) -> String {
        let _waiting = cineris_testkit::watch::doing(format!("a notice that says {text:?}"));
        // The front's own record of what it was sent: two fronts of one
        // client and session (a second core, a front built by hand) are two.
        let key = std::ptr::from_ref(&self.seen) as usize;
        let taken = TOLD.with(|told| told.borrow().get(&key).cloned().unwrap_or_default());
        let found = |seen: &[Outgoing]| {
            notices_in(seen)
                .into_iter()
                .enumerate()
                .find(|(index, notice)| !taken.contains(index) && notice.contains(text))
        };
        self.until(|seen| found(seen).is_some()).await;
        let (index, notice) = found(&self.seen.borrow()).expect("the notice was seen");
        TOLD.with(|told| told.borrow_mut().entry(key).or_default().push(index));
        notice
    }

    pub fn answer(&self, id: &RequestId, choice: ApprovalChoice) -> Result<(), OpError> {
        self.core.respond(
            self.client.id,
            id,
            ServerResponse::Approval(ApprovalResponse {
                choice,
                note: None,
                signature: None,
            }),
        )
    }

    /// An allow of the held tool's question `request`, signed as a front
    /// end signs it: by the [`person`], over what it proposes (the signed
    /// approvals step).
    pub fn allow_signed(&self, id: &RequestId, request: &ApprovalRequest) -> Result<(), OpError> {
        self.allow_signed_by(person(), id, request)
    }

    /// [`allow_signed`](Self::allow_signed), by `signer`.
    pub fn allow_signed_by(
        &self,
        signer: &cineris_policy::test_support::Person,
        id: &RequestId,
        request: &ApprovalRequest,
    ) -> Result<(), OpError> {
        let cineris_protocol::methods::ApprovalDetail::ToolDefinition(detail) = &request.detail
        else {
            panic!("not a held tool's question: {:?}", request.detail);
        };
        let proposal = detail
            .proposal
            .as_ref()
            .expect("the held tool's question proposes what a yes writes");
        let statement = cineris_core::signed::statement_of(proposal)
            .expect("the question's proposal is one a front end can sign");
        self.core.respond(
            self.client.id,
            id,
            ServerResponse::Approval(ApprovalResponse {
                choice: ApprovalChoice::AllowOnce,
                note: None,
                signature: Some(signer.sign(&statement).to_string()),
            }),
        )
    }

    /// "Always allow in this project" to the question `request`, signed as a
    /// front end signs it: by the [`person`], over the stored approvals it
    /// proposes (the signed approvals' second pull request).
    pub fn always_allow_signed(
        &self,
        id: &RequestId,
        request: &ApprovalRequest,
    ) -> Result<(), OpError> {
        self.always_allow_signed_by(person(), id, request)
    }

    /// [`always_allow_signed`](Self::always_allow_signed), by `signer`.
    pub fn always_allow_signed_by(
        &self,
        signer: &cineris_policy::test_support::Person,
        id: &RequestId,
        request: &ApprovalRequest,
    ) -> Result<(), OpError> {
        let proposal = request
            .proposal
            .as_ref()
            .expect("the question proposes the project's stored approvals");
        let statement = cineris_core::signed::statement_of(proposal)
            .expect("the question's proposal is one a front end can sign");
        self.core.respond(
            self.client.id,
            id,
            ServerResponse::Approval(ApprovalResponse {
                choice: ApprovalChoice::AllowProject,
                note: None,
                signature: Some(signer.sign(&statement).to_string()),
            }),
        )
    }

    /// Every approval this client was asked for, in order.
    pub fn approvals(&self) -> Vec<ApprovalRequest> {
        requests_in(&self.seen.borrow())
            .into_iter()
            .map(|(_, request)| request)
            .collect()
    }

    pub fn events(&self) -> Vec<SessionEvent> {
        self.seen
            .borrow()
            .iter()
            .filter_map(|outgoing| match outgoing {
                Outgoing::Event(event) => Some(event.clone()),
                Outgoing::Request { .. } => None,
            })
            .collect()
    }

    pub fn ends(&self) -> Vec<TurnCompleted> {
        ends_in(&self.seen.borrow())
    }

    /// The items that completed, in order.
    pub fn items(&self) -> Vec<Item> {
        self.events()
            .into_iter()
            .filter_map(|event| match event.event {
                Event::ItemCompleted(completed) => Some(completed.item),
                _ => None,
            })
            .collect()
    }

    /// The text of every `info` and `sandbox` notice, in order.
    pub fn notices(&self) -> Vec<String> {
        notices_in(&self.seen.borrow())
    }

    /// The text of the last assistant message.
    pub fn last_text(&self) -> String {
        self.items()
            .iter()
            .rev()
            .find_map(|item| match item {
                Item::AssistantMessage(message) => Some(
                    message
                        .parts
                        .iter()
                        .filter_map(|part| match part {
                            Part::Text(text) => Some(text.text.as_str()),
                            _ => None,
                        })
                        .collect::<String>(),
                ),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The tool results, in order: the tool, how the call ended, and what
    /// the model was shown.
    pub fn results(&self) -> Vec<(String, Outcome, String)> {
        self.items()
            .into_iter()
            .filter_map(|item| match item {
                Item::ToolResult(result) => Some((
                    result.tool.clone(),
                    Outcome(result.outcome.as_str().to_owned()),
                    result
                        .content
                        .iter()
                        .filter_map(|part| match part {
                            Part::Text(text) => Some(text.text.as_str()),
                            _ => None,
                        })
                        .collect::<String>(),
                )),
                _ => None,
            })
            .collect()
    }
}

/// How a tool call ended, as [`Front::results`] gives it: the outcome's
/// name. Compared with a text, it fails the test at once when the text is
/// no outcome's name (`"ok"`): such an assertion would hold, or fail, for
/// the wrong reason, and assert nothing (step 17 found three comparing with
/// `"ok"`). The names are the protocol's own, `ToolOutcome::KNOWN`.
/// It gives no `&str` of itself: one compared as text would skip the check.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Outcome(String);

impl Outcome {
    fn known(text: &str) -> &str {
        assert!(
            cineris_protocol::item::ToolOutcome::KNOWN.contains(&text),
            "a tool's outcome is compared with {text:?}, which no outcome is: one of {:?}",
            cineris_protocol::item::ToolOutcome::KNOWN
        );
        text
    }
}

impl PartialEq<str> for Outcome {
    fn eq(&self, other: &str) -> bool {
        self.0 == Self::known(other)
    }
}

impl PartialEq<&str> for Outcome {
    fn eq(&self, other: &&str) -> bool {
        self.0 == Self::known(other)
    }
}

impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The notices among what a client was sent, in order.
fn notices_in(seen: &[Outgoing]) -> Vec<String> {
    seen.iter()
        .filter_map(|outgoing| match outgoing {
            Outgoing::Event(SessionEvent {
                event: Event::Notice(Notice::Info(info)),
                ..
            }) => Some(info.message.clone()),
            Outgoing::Event(SessionEvent {
                event: Event::Notice(Notice::Sandbox(sandbox)),
                ..
            }) => Some(sandbox.message.clone()),
            _ => None,
        })
        .collect()
}

thread_local! {
    /// The notices [`Front::told`] gave back already, by their place among
    /// a front's notices, for each front (by where its record of what it
    /// was sent is): kept beside the front, which tests also build by hand.
    static TOLD: std::cell::RefCell<std::collections::HashMap<usize, Vec<usize>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// How many times the session said it was idle, of what a client was sent.
fn idles_in(seen: &[Outgoing]) -> usize {
    seen.iter()
        .filter(|outgoing| {
            matches!(
                outgoing,
                Outgoing::Event(SessionEvent {
                    event: Event::SessionIdle(_),
                    ..
                })
            )
        })
        .count()
}

fn ends_in(seen: &[Outgoing]) -> Vec<TurnCompleted> {
    seen.iter()
        .filter_map(|outgoing| match outgoing {
            Outgoing::Event(SessionEvent {
                event: Event::TurnCompleted(completed),
                ..
            }) => Some(completed.clone()),
            _ => None,
        })
        .collect()
}

pub(crate) fn requests_in(seen: &[Outgoing]) -> Vec<(RequestId, ApprovalRequest)> {
    seen.iter()
        .filter_map(|outgoing| match outgoing {
            Outgoing::Request {
                id,
                request: ServerRequest::Approval(request),
            } => Some((id.clone(), request.clone())),
            _ => None,
        })
        .collect()
}

/// A response that calls tools.
pub fn calls(calls: &[(&str, &str, Value)]) -> Response {
    let mut response = Response::new();
    for (id, tool, arguments) in calls {
        response = response.tool_call(id, tool, arguments);
    }
    response.end(StopReason::ToolCalls)
}

/// A response that says something and ends the turn.
/// The text of a message's text parts, joined.
pub fn texts(message: &cineris_protocol::Message) -> String {
    message
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect()
}

pub fn says(text: &str) -> Response {
    Response::new().text(text).end(StopReason::End)
}

/// A shell command for the machine's own shell that prints `text`.
pub fn echo(text: &str) -> Value {
    json!({ "command": format!("echo {text}") })
}

/// Polls `future` once, by hand: what it returns now, if it is done.
pub async fn poll_once<F: Future>(future: std::pin::Pin<&mut F>) -> std::task::Poll<F::Output> {
    let mut future = future;
    std::future::poll_fn(|cx| std::task::Poll::Ready(future.as_mut().poll(cx))).await
}

/// The session's capture of the workspace's starting state, watched from
/// before the session starts, so that a test can wait for it to be over
/// (`cineris_session::BASE_STATE_HANDED_OVER`). A test that reads the
/// `base` record waits for it before the session's close, which waits for
/// the capture for only two seconds and lets a slower one go with the
/// session (by design); and one whose turn runs git waits before the turn,
/// since the turn's git can hold the index's lock while the capture's git
/// lists the untracked files, which then records itself incomplete. Both
/// failed under load when the tests leaned on the timing.
pub struct BaseCapture(cineris_testkit::Hold);

impl BaseCapture {
    /// How long [`taken`](Self::taken) waits at most: a bound only, above
    /// every tier's time limit, so that the test's own limit is what stops
    /// a capture that never ends, with the wait named in its report.
    const BOUND: Duration = Duration::from_secs(60);

    /// Watches the capture of the next session to start. Made before it
    /// starts: a capture already over is not seen.
    #[track_caller]
    pub fn watch() -> Self {
        Self(cineris_testkit::Hold::new(
            cineris_session::BASE_STATE_HANDED_OVER,
        ))
    }

    /// Waits until the capture has handed its state to the session, and
    /// lets its thread go on.
    pub async fn taken(&self) {
        let _waiting = cineris_testkit::watch::doing(format!(
            "waits for the base state to be taken: {}",
            self.0.name()
        ));
        let taken = self.0.wait_reached_times_async(1, Self::BOUND).await;
        self.0.release();
        assert!(
            taken,
            "the base state was not taken within {:?}",
            Self::BOUND
        );
    }
}

/// Lets every task that can run without the test's help run.
pub async fn settle() {
    for _ in 0..32 {
        tokio::task::yield_now().await;
    }
}
