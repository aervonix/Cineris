//! Running a list of named steps: every step runs even if an earlier one
//! failed, each is timed, and the timings are printed at the end. A CI round
//! trip is slow, so one run should report everything that is wrong.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::Write as _;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::Result;
use crate::workspace;

/// What a step does.
pub(crate) enum Action {
    /// `cargo <arguments>`, run in the repository root.
    Cargo(Vec<String>),
    /// A check implemented in this crate.
    Function(fn() -> Result<()>),
    /// A check implemented in this crate that was given arguments.
    Closure(Box<dyn Fn() -> Result<()>>),
}

/// One named, timed step.
pub(crate) struct Step {
    pub(crate) name: &'static str,
    pub(crate) action: Action,
}

impl Step {
    pub(crate) fn cargo(name: &'static str, arguments: &[&str]) -> Self {
        let arguments = arguments
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect();
        Self {
            name,
            action: Action::Cargo(arguments),
        }
    }

    /// `cargo <arguments>`, where the arguments were put together at run
    /// time.
    pub(crate) fn cargo_owned(name: &'static str, arguments: Vec<String>) -> Self {
        Self {
            name,
            action: Action::Cargo(arguments),
        }
    }

    pub(crate) fn function(name: &'static str, function: fn() -> Result<()>) -> Self {
        Self {
            name,
            action: Action::Function(function),
        }
    }

    pub(crate) fn closure(name: &'static str, closure: impl Fn() -> Result<()> + 'static) -> Self {
        Self {
            name,
            action: Action::Closure(Box::new(closure)),
        }
    }
}

/// The variables every cargo command of this process is given, on top of
/// its own: set once, by the command that runs the tests
/// ([`set_for_every_command`]).
static EVERY_COMMAND: Mutex<Vec<(&'static str, OsString)>> = Mutex::new(Vec::new());

/// Gives every cargo command this process runs from now on the variable
/// `name` set to `value`: how `cargo xtask test` and `ci` hand the tests
/// the folder their skips are recorded in (`crate::skips`), through every
/// run, re-run and flake's run of the job, without changing this process's
/// own environment.
pub(crate) fn set_for_every_command(name: &'static str, value: OsString) {
    let mut variables = EVERY_COMMAND
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    variables.retain(|(already, _)| *already != name);
    variables.push((name, value));
}

/// The variables of [`set_for_every_command`].
fn every_command() -> Vec<(&'static str, OsString)> {
    EVERY_COMMAND
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Runs `cargo <arguments>` in the repository root, with its output going
/// straight to the terminal.
pub(crate) fn cargo<S: AsRef<OsStr>>(arguments: &[S]) -> Result<()> {
    cargo_with(arguments, &[])
}

/// `cargo <arguments>` in the repository root, given the variables of
/// [`set_for_every_command`]: what [`cargo_code`] and [`cargo_with`] run.
fn cargo_command<S: AsRef<OsStr>>(arguments: &[S]) -> Command {
    let mut command = Command::new(workspace::cargo());
    command
        .args(arguments)
        .envs(every_command())
        .current_dir(workspace::root());
    command
}

/// [`cargo`], with the exit status of the command too: `None` when it
/// could not be started or ended by a signal.
pub(crate) fn cargo_code(arguments: &[String]) -> (Result<()>, Option<i32>) {
    let shown = arguments.join(" ");
    println!("$ cargo {shown}");
    let status = cargo_command(arguments).status();
    match status {
        Ok(status) if status.success() => (Ok(()), status.code()),
        Ok(status) => (Err(format!("`cargo {shown}` failed")), status.code()),
        Err(error) => (Err(format!("could not run cargo {shown}: {error}")), None),
    }
}

/// [`cargo`], with environment variables set for the command.
pub(crate) fn cargo_with<S: AsRef<OsStr>>(
    arguments: &[S],
    variables: &[(&str, &str)],
) -> Result<()> {
    let shown: Vec<String> = arguments
        .iter()
        .map(|argument| argument.as_ref().to_string_lossy().into_owned())
        .collect();
    let shown = shown.join(" ");
    println!("$ cargo {shown}");
    let status = cargo_command(arguments)
        .envs(variables.iter().copied())
        .status()
        .map_err(|error| format!("could not run cargo {shown}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`cargo {shown}` failed"))
    }
}

/// Runs the steps in order and reports. Fails if any step failed.
pub(crate) fn run(title: &str, steps: Vec<Step>) -> Result<()> {
    outcome(&run_all(title, steps))
}

/// [`run`]'s result, for the steps that failed.
pub(crate) fn outcome(failed: &[&str]) -> Result<()> {
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("failed: {}", failed.join(", ")))
    }
}

/// Runs the steps in order and reports, and names those that failed.
pub(crate) fn run_all(title: &str, steps: Vec<Step>) -> Vec<&'static str> {
    let in_actions = env::var_os("GITHUB_ACTIONS").is_some();
    let mut results: Vec<(&'static str, Duration, Result<()>)> = Vec::new();

    for step in steps {
        if in_actions {
            println!("::group::{}", step.name);
        } else {
            println!("\n== {} ==", step.name);
        }
        let started = Instant::now();
        let outcome = match &step.action {
            Action::Cargo(arguments) => cargo(arguments),
            Action::Function(function) => function(),
            Action::Closure(closure) => closure(),
        };
        let elapsed = started.elapsed();
        if in_actions {
            println!("::endgroup::");
        }
        if let Err(message) = &outcome {
            // Outside the group, so that it is visible without expanding it.
            println!("{}: FAILED: {message}", step.name);
        }
        results.push((step.name, elapsed, outcome));
    }

    let total: Duration = results.iter().map(|(_, elapsed, _)| *elapsed).sum();
    let width = results
        .iter()
        .map(|(name, _, _)| name.len())
        .max()
        .unwrap_or(0)
        .max("total".len());
    println!("\n{title}");
    for (name, elapsed, outcome) in &results {
        let mark = if outcome.is_ok() { "ok" } else { "FAILED" };
        println!("  {name:width$}  {:>6.1} s  {mark}", elapsed.as_secs_f64());
    }
    println!("  {:width$}  {:>6.1} s", "total", total.as_secs_f64());

    write_job_summary(title, &results, total);

    results
        .iter()
        .filter(|(_, _, outcome)| outcome.is_err())
        .map(|(name, _, _)| *name)
        .collect()
}

/// In GitHub Actions, the timings also go on the run's summary page, which is
/// where the job breakdown in docs/testing-and-ci.md is read from.
fn write_job_summary(
    title: &str,
    results: &[(&'static str, Duration, Result<()>)],
    total: Duration,
) {
    let mut table = format!("### {title}\n\n| Step | Seconds | Result |\n|---|---:|---|\n");
    for (name, elapsed, outcome) in results {
        let mark = if outcome.is_ok() { "ok" } else { "**failed**" };
        table.push_str(&format!(
            "| {name} | {:.1} | {mark} |\n",
            elapsed.as_secs_f64()
        ));
    }
    table.push_str(&format!("| total | {:.1} | |\n\n", total.as_secs_f64()));
    append_job_summary(&table);
}

/// Adds Markdown to the run's summary page. Does nothing outside GitHub
/// Actions.
pub(crate) fn append_job_summary(markdown: &str) {
    let Some(path) = env::var_os("GITHUB_STEP_SUMMARY") else {
        return;
    };
    // The summary is a convenience. Failing to write it must not fail the job.
    if let Ok(mut file) = OpenOptions::new().append(true).create(true).open(path) {
        let _ = file.write_all(markdown.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cargo_command_is_given_the_variables_set_for_every_command() {
        set_for_every_command("XTASK_STEPS_PROBE", OsString::from("one"));
        // Set again, the newer value is the one given.
        set_for_every_command("XTASK_STEPS_PROBE", OsString::from("two"));
        let command = cargo_command(&["nextest", "run"]);
        let given: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(
            given,
            [("XTASK_STEPS_PROBE".to_owned(), Some("two".to_owned()))],
            "{command:?}"
        );
    }
}
