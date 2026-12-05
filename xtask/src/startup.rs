//! `cargo xtask startup BINARY [--runs N] [--budget desktop|linux|windows]`:
//! the start-up budgets of `docs/performance-budgets.md`, "Start-up",
//! measured on a built binary (step 13b). `--profile PROFILE` in place of
//! `BINARY` builds `cineris` in that cargo profile first (`release`, `dist`)
//! and measures that: what the `try` workflow runs.
//!
//! - **`--version`**, from starting the process to its exit, under both of
//!   its names: the binary itself, and a hard link (or a copy) named `cin`
//!   beside it in a directory of its own (`docs/decisions/0038-the-project-is-named-cineris.md`).
//! - **A trivial headless run**, from starting the process to its request
//!   reaching the network: `cineris -p hi` against a listener of this
//!   command's own on the loopback interface, which reads the request's
//!   head and closes the connection. The run then ends with its own error;
//!   only the time to the request is counted. Its home, configuration,
//!   state and data are in a temporary directory, so nothing of the
//!   machine's own set-up is read.
//!
//! Three more headless rows show where its time goes, and have no budget:
//! the run with `--no-session`, with a shell that starts fast, and with
//! both.
//!
//! `--workspace DIR` runs the headless rows in `DIR` in place of an empty
//! directory, so that what a session starts in the background (the
//! repository index's first pass, since step 18) runs beside them on a
//! real tree. The index's cache is in the temporary state directory, so
//! the first run indexes cold and the rest warm.
//!
//! Each is run `--runs` times (30 by default); the median and the 95th
//! percentile are printed against the budget of the column `--budget`
//! names, and added to the job's summary in CI. With `--check` a median
//! over its budget fails the command.
//!
//! `--base DIR` with `--profile` measures two trees on one machine in place
//! of one against the budgets: [`ab`].

mod ab;

use std::fs;
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::Result;
use crate::{steps, workspace};

/// The budgets, in milliseconds: `--version`, and a headless run to its
/// request (`docs/performance-budgets.md`, "Start-up").
fn budget(column: &str) -> Result<(f64, f64)> {
    match column {
        "desktop" => Ok((5.0, 15.0)),
        "linux" => Ok((15.0, 40.0)),
        "windows" => Ok((50.0, 100.0)),
        other => Err(format!(
            "`{other}` is not a column of the start-up budgets: desktop, linux or windows"
        )),
    }
}

/// `cargo xtask startup …`
pub(crate) fn run(arguments: &[String]) -> Result<()> {
    let mut binary = None;
    let mut runs = 30_usize;
    let mut column = if cfg!(windows) { "windows" } else { "linux" }.to_owned();
    let mut check = false;
    let mut profile = None;
    let mut tree: Option<PathBuf> = None;
    let mut base: Option<PathBuf> = None;
    let mut label: Option<String> = None;
    let mut rounds: Option<usize> = None;
    let mut budget_given = false;
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        match argument.as_str() {
            "--runs" => {
                runs = rest
                    .next()
                    .and_then(|value| value.parse().ok())
                    .filter(|runs| *runs > 0)
                    .ok_or("`--runs` takes a number above zero")?;
            }
            "--budget" => {
                column = rest.next().ok_or("`--budget` takes a column")?.clone();
                budget_given = true;
            }
            "--base" => {
                base = Some(PathBuf::from(
                    rest.next()
                        .ok_or("`--base` takes a checkout of the workspace")?,
                ));
            }
            "--label" => {
                label = Some(
                    rest.next()
                        .ok_or("`--label` takes what to call the base")?
                        .clone(),
                );
            }
            "--rounds" => {
                rounds = Some(
                    rest.next()
                        .and_then(|value| value.parse().ok())
                        .filter(|rounds| (ab::FEWEST_ROUNDS..=ab::MOST_ROUNDS).contains(rounds))
                        .ok_or(format!(
                            "`--rounds` takes a number from {} to {}",
                            ab::FEWEST_ROUNDS,
                            ab::MOST_ROUNDS
                        ))?,
                );
            }
            "--check" => check = true,
            "--workspace" => {
                tree = Some(PathBuf::from(
                    rest.next().ok_or("`--workspace` takes a directory")?,
                ));
            }
            "--profile" => {
                profile = Some(
                    rest.next()
                        .ok_or("`--profile` takes a cargo profile")?
                        .clone(),
                );
            }
            flag if flag.starts_with('-') => return Err(format!("unknown flag `{flag}`")),
            path => binary = Some(PathBuf::from(path)),
        }
    }
    const USAGE: &str = "usage: cargo xtask startup BINARY|--profile PROFILE [--runs N] \
                         [--budget desktop|linux|windows] [--check] [--workspace DIR]\n       \
                         cargo xtask startup --profile PROFILE --base DIR [--label NAME] \
                         [--rounds N] [--runs N]";
    if let Some(base) = base {
        let refused = [
            (
                binary.is_some(),
                "a binary: an A/B builds both trees, so give --profile",
            ),
            (
                check,
                "--check: an A/B compares two trees, and holds neither to a budget",
            ),
            (
                budget_given,
                "--budget: an A/B compares two trees, and holds neither to a budget",
            ),
            (
                tree.is_some(),
                "--workspace: an A/B measures both trees' rows in an empty directory",
            ),
        ];
        if let Some((_, what)) = refused.iter().find(|(given, _)| *given) {
            return Err(format!("`--base` does not go with {what}\n{USAGE}"));
        }
        let profile = profile.ok_or(format!("`--base` needs --profile\n{USAGE}"))?;
        return ab::run(&ab::Request {
            profile: &profile,
            base: &base,
            label: label.as_deref(),
            rounds: rounds.unwrap_or(ab::ROUNDS),
            runs,
        });
    }
    for (given, flag) in [(label.is_some(), "--label"), (rounds.is_some(), "--rounds")] {
        if given {
            return Err(format!(
                "`{flag}` goes with `--base`, an A/B of two trees\n{USAGE}"
            ));
        }
    }
    let binary = match (binary, profile) {
        (Some(binary), None) => binary,
        (None, Some(profile)) => build(&profile)?,
        (Some(_), Some(_)) => {
            return Err(format!(
                "give a binary or a profile to build it in, not both\n{USAGE}"
            ));
        }
        (None, None) => return Err(USAGE.to_owned()),
    };
    let (version_budget, headless_budget) = budget(&column)?;
    // Absolute, not canonical: on Windows a canonical path is the
    // extended-length form, which is no working directory (AGENTS.md).
    let tree = tree
        .map(|tree| {
            std::path::absolute(&tree).map_err(|error| format!("{}: {error}", tree.display()))
        })
        .transpose()?;
    let rows = measure_once(&binary, runs, tree.as_deref())?;

    let mut table = format!(
        "### Start-up, against the `{column}` budgets\n\n| What | Median | 95th percentile | Budget |\n|---|---:|---:|---:|\n"
    );
    let mut over = Vec::new();
    for (what, times) in &rows {
        let (median, p95) = (percentile(times, 50), percentile(times, 95));
        if what.starts_with(BREAKDOWN) {
            table.push_str(&format!("| {what} | {median:.2} ms | {p95:.2} ms | |\n"));
            continue;
        }
        let limit = if what.starts_with("headless") {
            headless_budget
        } else {
            version_budget
        };
        table.push_str(&format!(
            "| {what} | {median:.2} ms | {p95:.2} ms | {limit:.0} ms |\n"
        ));
        if median > limit {
            over.push(format!("{what}: {median:.2} ms against {limit:.0} ms"));
        }
    }
    println!("\n{table}");
    steps::append_job_summary(&format!("{table}\n{runs} runs each.\n\n"));
    if check && !over.is_empty() {
        return Err(format!("over the start-up budget: {}", over.join("; ")));
    }
    Ok(())
}

/// Measures every row once on `binary`, `runs` runs each, in a scratch
/// folder of its own that is removed after (`tree`: the headless rows'
/// working directory in place of an empty one).
fn measure_once(
    binary: &Path,
    runs: usize,
    tree: Option<&Path>,
) -> Result<Vec<(String, Vec<f64>)>> {
    let binary =
        fs::canonicalize(binary).map_err(|error| format!("{}: {error}", binary.display()))?;
    let scratch = std::env::temp_dir().join(format!("cineris-startup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).map_err(|error| format!("{}: {error}", scratch.display()))?;
    let outcome = measure(&binary, &scratch, runs, tree);
    let _ = fs::remove_dir_all(&scratch);
    outcome
}

/// Refuses what is not the name of a cargo profile, so that nothing else
/// reaches cargo.
fn check_profile_name(profile: &str) -> Result<()> {
    if profile.is_empty()
        || !profile
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(format!("`{profile}` is not the name of a cargo profile"));
    }
    Ok(())
}

/// Builds `cineris` in `profile` and returns where it is.
fn build(profile: &str) -> Result<PathBuf> {
    check_profile_name(profile)?;
    if profile == crate::shipped::PROFILE {
        // The shipped binary, built as it is shipped.
        crate::shipped::build(None)?;
        return built(profile);
    }
    steps::cargo(&[
        "build",
        "--locked",
        "--profile",
        profile,
        "--package",
        "cineris-cli",
        "--bin",
        "cineris",
    ])?;
    built(profile)
}

/// Where `cineris` built in `profile` is.
fn built(profile: &str) -> Result<PathBuf> {
    let metadata = workspace::metadata(&workspace::root())?;
    Ok(metadata
        .target_directory
        .join(profile_directory(profile))
        .join(format!("cineris{}", std::env::consts::EXE_SUFFIX)))
}

/// The directory under `target/` that cargo builds a profile into: `dev`
/// and `test` share `debug`, `bench` is `release`'s, and every other
/// profile has its own name.
fn profile_directory(profile: &str) -> &str {
    match profile {
        "dev" | "test" => "debug",
        "bench" => "release",
        other => other,
    }
}

fn measure(
    binary: &Path,
    scratch: &Path,
    runs: usize,
    tree: Option<&Path>,
) -> Result<Vec<(String, Vec<f64>)>> {
    let alias_dir = scratch.join("bin");
    fs::create_dir_all(&alias_dir).map_err(|error| error.to_string())?;
    let alias = alias_dir.join(format!("cin{}", std::env::consts::EXE_SUFFIX));
    if fs::hard_link(binary, &alias).is_err() {
        fs::copy(binary, &alias).map_err(|error| format!("could not make `cin`: {error}"))?;
    }
    let home = scratch.join("home");
    let workspace = match tree {
        Some(tree) => tree.to_path_buf(),
        None => {
            let workspace = scratch.join("work");
            fs::create_dir_all(&workspace).map_err(|error| error.to_string())?;
            workspace
        }
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|error| error.to_string())?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let environment = environment(&home, port)?;

    let mut rows = Vec::new();
    for (name, program) in [("cineris", binary), ("cin", alias.as_path())] {
        // The first run fills the file cache; it is not counted.
        let mut times = Vec::with_capacity(runs);
        for run in 0..=runs {
            let started = Instant::now();
            let status = Command::new(program)
                .arg("--version")
                .stdout(Stdio::null())
                .status()
                .map_err(|error| format!("could not run {}: {error}", program.display()))?;
            let elapsed = started.elapsed();
            if !status.success() {
                return Err(format!("`{name} --version` failed: {status}"));
            }
            if run > 0 {
                times.push(millis(elapsed));
            }
        }
        rows.push((format!("`{name} --version`"), times));
    }
    let headless = |program: &Path, extra: &[&str]| -> Result<Vec<f64>> {
        let mut times = Vec::with_capacity(runs);
        for run in 0..=runs {
            let mut command = Command::new(program);
            command
                .args(["-p", "hi", "-q"])
                .args(extra)
                .current_dir(&workspace)
                .envs(environment.iter().map(|(name, value)| (name, value)))
                .env_remove("CINERIS_LOG")
                .env_remove("CINERIS_CONFIG")
                .env_remove("CINERIS_DATA_DIR");
            let elapsed = to_request(command, &listener)?;
            if run > 0 {
                times.push(millis(elapsed));
            }
        }
        Ok(times)
    };
    for (name, program) in [("cineris", binary), ("cin", alias.as_path())] {
        rows.push((
            format!("headless `{name} -p`, to its request"),
            headless(program, &[])?,
        ));
    }
    // Where the headless run's time goes: the same run without a session
    // log (the session's files are owner-only, which costs on Windows),
    // and with a shell that starts fast (a session asks its shell for its
    // version before the first request: PowerShell on Windows).
    rows.push((
        format!("{BREAKDOWN} with `--no-session`"),
        headless(binary, &["--no-session"])?,
    ));
    // An MCP server configured (step 30): its entry judged as the session
    // opens, and, not approved, never started. A server that is approved
    // starts in the background once the session is open: nothing before
    // the request waits for one.
    rows.push((
        format!("{BREAKDOWN} with an MCP server configured"),
        headless(binary, &["-c", "mcp.servers.probe.command=probe-mcp"])?,
    ));
    // In a real tree, the share of the repository index's first pass,
    // which runs beside the run when the map is on.
    if tree.is_some() {
        rows.push((
            format!("{BREAKDOWN} with `-c index.map=false`"),
            headless(binary, &["-c", "index.map=false"])?,
        ));
    }
    let quick_shell = if cfg!(windows) {
        "shell.program=cmd"
    } else {
        "shell.program=sh"
    };
    rows.push((
        format!("{BREAKDOWN} with `-c {quick_shell}`"),
        headless(binary, &["-c", quick_shell])?,
    ));
    rows.push((
        format!("{BREAKDOWN} with both"),
        headless(binary, &["--no-session", "-c", quick_shell])?,
    ));
    Ok(rows)
}

/// What a row that only shows where the time goes starts with. It has no
/// budget of its own.
const BREAKDOWN: &str = "breakdown: headless `cineris -p`";

/// The environment of a headless run: a home of its own, a configuration
/// that sends the request to `port`, and a key.
fn environment(home: &Path, port: u16) -> Result<Vec<(String, String)>> {
    let path = |parts: &[&str]| {
        let mut path = home.to_path_buf();
        path.extend(parts);
        path.to_string_lossy().into_owned()
    };
    let variables = vec![
        ("HOME".to_owned(), path(&[])),
        ("USERPROFILE".to_owned(), path(&[])),
        ("XDG_CONFIG_HOME".to_owned(), path(&[".config"])),
        ("XDG_STATE_HOME".to_owned(), path(&[".local", "state"])),
        ("XDG_DATA_HOME".to_owned(), path(&[".local", "share"])),
        ("XDG_CACHE_HOME".to_owned(), path(&[".cache"])),
        ("APPDATA".to_owned(), path(&["AppData", "Roaming"])),
        ("LOCALAPPDATA".to_owned(), path(&["AppData", "Local"])),
        ("ANTHROPIC_API_KEY".to_owned(), "sk-startup".to_owned()),
    ];
    let config = if cfg!(windows) {
        PathBuf::from(path(&["AppData", "Roaming", "cineris"]))
    } else {
        PathBuf::from(path(&[".config", "cineris"]))
    };
    fs::create_dir_all(&config).map_err(|error| error.to_string())?;
    fs::write(
        config.join("config.toml"),
        format!(
            "session.durability = \"never\"\ncredentials.store = \"file\"\nmodel.main = \
             \"claude-haiku-5-5\"\nretry.attempts = 1\nproviders.anthropic.base_url = \
             \"http://127.0.0.1:{port}\"\n"
        ),
    )
    .map_err(|error| error.to_string())?;
    Ok(variables)
}

/// How long a headless run may take from its start to its end before it is
/// stopped: a run takes tens of milliseconds, so this is a run that hangs.
const RUN_LIMIT: Duration = Duration::from_secs(60);

/// Runs `command` and returns the time from its start to its request's
/// head reaching `listener`.
///
/// A run that ends before it sends a request (a base too old for an option
/// a row gives it, a configuration key it does not know, a crash), or that
/// has not ended [`RUN_LIMIT`] after it started, is an error that says so,
/// never a wait with no end: a thread watches the process, stops it at the
/// limit, and when it ends before its connection was taken, connects to
/// `listener` itself so that the wait for a connection ends. The thread is
/// started before the clock, so that what is measured is the run's. A
/// connection left waiting by an earlier run is taken and dropped before
/// the run starts, so that it is never read as this run's.
fn to_request(command: Command, listener: &TcpListener) -> Result<Duration> {
    to_request_within(command, listener, RUN_LIMIT)
}

/// [`to_request`] with the limit given.
fn to_request_within(
    mut command: Command,
    listener: &TcpListener,
    limit: Duration,
) -> Result<Duration> {
    let program = command.get_program().to_string_lossy().into_owned();
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    drain(listener)?;
    let accepted = Arc::new(AtomicBool::new(false));
    let (send, receive) = mpsc::channel::<std::process::Child>();
    let waiter = {
        let accepted = Arc::clone(&accepted);
        std::thread::spawn(move || {
            let mut child = receive.recv().ok()?;
            let since = Instant::now();
            let ended = loop {
                match child.try_wait() {
                    Ok(Some(status)) => break Ended::Exited(status),
                    Ok(None) if since.elapsed() >= limit => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Ended::Stopped;
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                    Err(error) => break Ended::Unknown(error.to_string()),
                }
            };
            if !accepted.load(Ordering::SeqCst) {
                let _ = TcpStream::connect(address);
            }
            Some(ended)
        })
    };
    let started = Instant::now();
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("could not run {program}: {error}"));
    let child = match child {
        Ok(child) => child,
        Err(error) => {
            drop(send);
            let _ = waiter.join();
            return Err(error);
        }
    };
    let _ = send.send(child);
    let accepted_connection = listener.accept();
    accepted.store(true, Ordering::SeqCst);
    let read = accepted_connection
        .map_err(|error| error.to_string())
        .and_then(|(mut connection, _)| read_head(&mut connection));
    let elapsed = started.elapsed();
    let ended = waiter
        .join()
        .map_err(|_| format!("the wait for {program} failed"))?;
    match (read, ended) {
        (_, Some(Ended::Stopped)) => Err(format!(
            "`{program}` had not ended {} s after it started, and was stopped",
            limit.as_secs()
        )),
        (Ok(()), _) => Ok(elapsed),
        (Err(error), Some(Ended::Exited(status))) => Err(format!(
            "`{program}` ended ({status}) before its request arrived: {error}"
        )),
        (Err(error), Some(Ended::Unknown(why))) => Err(format!(
            "`{program}`: {error} (how it ended could not be read: {why})"
        )),
        (Err(error), None) => Err(format!("`{program}`: {error}")),
    }
}

/// How a headless run's process ended.
enum Ended {
    Exited(std::process::ExitStatus),
    /// Stopped at the limit.
    Stopped,
    /// Its state could not be read.
    Unknown(String),
}

/// Takes and drops every connection waiting on `listener`.
fn drain(listener: &TcpListener) -> Result<()> {
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let drained = loop {
        match listener.accept() {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break Ok(()),
            Err(error) => break Err(error.to_string()),
        }
    };
    listener
        .set_nonblocking(false)
        .map_err(|error| error.to_string())?;
    drained
}

/// Reads until the end of a request's head.
fn read_head(connection: &mut std::net::TcpStream) -> Result<()> {
    connection
        .set_read_timeout(Some(Duration::from_secs(30)))
        .map_err(|error| error.to_string())?;
    let mut head = Vec::new();
    let mut buffer = [0_u8; 4096];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = connection
            .read(&mut buffer)
            .map_err(|error| format!("the request did not arrive: {error}"))?;
        if read == 0 {
            return Err("the connection closed before the request arrived".to_owned());
        }
        head.extend_from_slice(&buffer[..read]);
    }
    Ok(())
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The `percent` percentile of `times`, by the nearest rank.
fn percentile(times: &[f64], percent: usize) -> f64 {
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (percent * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

#[cfg(test)]
mod tests {
    use super::{percentile, profile_directory, run};

    fn strings(arguments: &[&str]) -> Vec<String> {
        arguments
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect()
    }

    #[test]
    fn a_profile_builds_into_its_own_directory() {
        assert_eq!(profile_directory("dev"), "debug");
        assert_eq!(profile_directory("test"), "debug");
        assert_eq!(profile_directory("bench"), "release");
        assert_eq!(profile_directory("release"), "release");
        assert_eq!(profile_directory("dist"), "dist");
    }

    #[test]
    fn startup_needs_one_binary_or_one_profile() {
        let error = run(&[]).unwrap_err();
        assert!(error.contains("--profile PROFILE"), "{error}");
        let error = run(&strings(&["target/cineris", "--profile", "dist"])).unwrap_err();
        assert!(error.contains("not both"), "{error}");
        // Nothing reaches cargo that is not a profile's name.
        let error = run(&strings(&["--profile", "dist --config x"])).unwrap_err();
        assert!(error.contains("not the name of a cargo profile"), "{error}");
    }

    #[test]
    fn an_ab_of_two_trees_takes_its_own_options_and_refuses_the_budgets() {
        let refused = |words: &[&str], expected: &str| {
            let error = run(&strings(words)).unwrap_err();
            assert!(error.contains(expected), "{words:?}: {error}");
        };
        // A base that is a real checkout, so that a refusal that did not
        // happen would not be hidden by the base's own: this tree itself,
        // which the A/B refuses only after the options.
        let tree = crate::workspace::root().display().to_string();
        let base = tree.as_str();
        refused(&["--base", base], "`--base` needs --profile");
        refused(&["target/cineris", "--base", base], "a binary");
        refused(&["--profile", "dist", "--base", base, "--check"], "--check");
        refused(
            &["--profile", "dist", "--base", base, "--budget", "linux"],
            "--budget",
        );
        refused(
            &["--profile", "dist", "--base", base, "--workspace", "."],
            "--workspace",
        );
        refused(
            &["--profile", "dist", "--base", base],
            "is this tree: an A/B compares two checkouts",
        );
        refused(
            &["--profile", "dist", "--label", "main"],
            "goes with `--base`",
        );
        refused(
            &["--profile", "dist", "--rounds", "3"],
            "goes with `--base`",
        );
        refused(
            &["--profile", "dist", "--base", "../b", "--rounds", "1"],
            "from 2 to 20",
        );
        refused(
            &["--profile", "dist", "--base", "../b", "--rounds", "21"],
            "from 2 to 20",
        );
        // Nothing reaches cargo that is not a profile's name, and a base
        // that is no checkout is refused before anything is built.
        refused(
            &["--profile", "dist --config x", "--base", "../b"],
            "not the name of a cargo profile",
        );
        refused(
            &["--profile", "dist", "--base", "no-such-tree-here"],
            "is not a checkout of the workspace",
        );
    }

    /// The variable that tells [`as_a_headless_run`] where to send its
    /// request.
    const HELPER_PORT: &str = "CINERIS_XTASK_STARTUP_HELPER_PORT";

    /// A headless run as `startup` sees one, as the system test below starts
    /// it: connects, sends a request's head, and waits for the connection
    /// to close. Outside that test it does nothing.
    #[test]
    #[ignore = "run by sys_a_run_is_timed_to_its_own_request_and_not_to_one_left_waiting"]
    fn as_a_headless_run() {
        use std::io::{Read, Write};
        let Some(port) = std::env::var_os(HELPER_PORT) else {
            return;
        };
        let port: u16 = port.to_string_lossy().parse().unwrap();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(b"POST /v1/messages HTTP/1.1\r\nhost: startup\r\n\r\n")
            .unwrap();
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
    }

    #[test]
    fn sys_a_run_is_timed_to_its_own_request_and_not_to_one_left_waiting() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        // A connection an earlier run left, its request already sent: taken
        // as this run's, the run would be timed at nothing, and this run's
        // own connection would be left for the next.
        let mut left = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        left.write_all(b"POST /v1/messages HTTP/1.1\r\n\r\n")
            .unwrap();
        let run = || {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", "startup::tests::as_a_headless_run", "--ignored"])
                .env(HELPER_PORT, port.to_string());
            command
        };
        // Its own connection taken, it ends when that closes, well within
        // the limit; a run that took the one left waiting would leave its
        // own unread, wait for an answer, and be stopped at the limit.
        let limit = std::time::Duration::from_secs(5);
        let elapsed = super::to_request_within(run(), &listener, limit).unwrap();
        assert!(elapsed > std::time::Duration::ZERO);
        // The one left waiting was taken and closed, not answered.
        let mut rest = Vec::new();
        let _ = left.read_to_end(&mut rest);
        // And a second run is timed to its own request too.
        super::to_request_within(run(), &listener, limit).unwrap();
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err(), "nothing is left waiting");
    }

    #[test]
    fn sys_a_run_that_ends_before_its_request_is_an_error_and_not_a_wait() {
        // This test binary, given an option it does not know, ends at once
        // and connects to nothing: as a base too old for a row's option.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.arg("--no-such-option-here");
        let error = super::to_request(command, &listener).unwrap_err();
        assert!(
            error.contains("ended (") && error.contains("before its request arrived"),
            "{error}"
        );
        // The listener is left with nothing waiting: the next run's
        // connection is the next one taken.
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err());
    }

    #[test]
    fn percentiles_are_by_the_nearest_rank() {
        let times: Vec<f64> = (1..=20).map(f64::from).collect();
        assert!((percentile(&times, 50) - 10.0).abs() < f64::EPSILON);
        assert!((percentile(&times, 95) - 19.0).abs() < f64::EPSILON);
        assert!((percentile(&[3.0], 95) - 3.0).abs() < f64::EPSILON);
    }
}
