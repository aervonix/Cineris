//! The run itself: the copy of the tree, the results that are kept, the
//! order of the work and the report.
//!
//! What builds and runs the tests is behind [`Runner`], so that everything
//! here is tested without cargo: with a runner that reads the copy and says
//! which tests "fail" for what it finds there.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::list::{self, Break, Expect};
use super::{apply, jobs, read_source};
use crate::Result;
use crate::flaky::{self, Listed};
use crate::junit::{self, TestCase};
use crate::stall::rerun::{self, Test, Verdict as Second};
use crate::workspace;

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Finished {
    /// Every chosen break has a result. `flagged` of them did not do what
    /// their list expects.
    Complete { flagged: usize },
    /// The time budget ran out. `left` pieces of work remain: run again.
    Unfinished { left: usize },
}

/// What a run was asked to do differently.
#[derive(Clone, Debug, Default)]
pub(crate) struct Options {
    /// Forget the chosen breaks' results first.
    pub(crate) again: bool,
    /// Compile every break before the first is run.
    pub(crate) compile_check: bool,
    /// What waits while the copy's lock is held by another: the thread's
    /// sleep when none is given. A test gives one that waits for nothing.
    pub(crate) pause: Option<fn(Duration)>,
    /// The known flaky tests (`crate::flaky`): one that fails with nothing
    /// broken, beside no other failure, is run again once.
    pub(crate) flaky: Vec<Listed>,
    /// How many of the chosen breaks were set apart as not judged here
    /// (their needs not met), for the report to count.
    pub(crate) not_judged: usize,
}

/// What a test run of the copy came to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tested {
    /// The tests were built and run. Every test that ran, passed or not.
    Ran(Vec<TestCase>),
    /// The copy does not compile.
    DoesNotCompile(String),
    /// The run failed some other way: no test is known to have failed, and
    /// none is known to have passed.
    Broken(String),
    /// Tests failed, and their timeouts ended together: the machine
    /// stalled (`crate::stall`), and what failed says nothing about the
    /// code. The text says so, with the evidence.
    Stalled(String),
}

/// What builds the copy and runs its tests. One for each job, each with a
/// copy and a build directory of its own: so it is sent to the job's
/// thread.
pub(crate) trait Runner: Send {
    /// Whether the packages and their tests compile in `tree`. The error is
    /// the compiler's.
    fn compiles(
        &mut self,
        tree: &Path,
        packages: &[String],
    ) -> Result<std::result::Result<(), String>>;

    /// Runs the packages' tests in `tree`.
    fn test(&mut self, tree: &Path, packages: &[String]) -> Result<Tested>;

    /// Runs the packages' tests in `tree` with nothing broken: as
    /// [`Runner::test`], except that a run that fails keeps what its tests
    /// left, for whoever looks ([`Runner::kept`]).
    fn test_unbroken(&mut self, tree: &Path, packages: &[String]) -> Result<Tested> {
        self.test(tree, packages)
    }

    /// Runs the tests of the packages that the filterset `filter` chooses,
    /// in `tree`: a known flake, run again with nothing broken. A runner
    /// that cannot leaves the flake failed.
    fn test_only(&mut self, tree: &Path, packages: &[String], filter: &str) -> Result<Tested> {
        let _ = (tree, packages, filter);
        Ok(Tested::Broken(
            "this runner cannot run some tests alone".to_owned(),
        ))
    }

    /// Where the last run with nothing broken left its tests' scratch
    /// folders, when it failed and they were kept. A runner that keeps
    /// nothing says nothing.
    fn kept(&self) -> Option<PathBuf> {
        None
    }

    /// Keeps the report of the last run with nothing broken, once that run
    /// is known to have failed for good: after its stall was judged and its
    /// known flakes ran again. A runner that keeps no report does nothing.
    fn keep_failed_baseline(&mut self) {}

    /// Removes what earlier commands kept: called once the copies' lock is
    /// held, so that no other command's run is in them.
    fn forget_kept(&mut self) {}

    /// The folder the runner's tests' scratch base shares with the other
    /// jobs', which the command removes once all of them are done. None for
    /// a runner whose base shares none.
    fn shared_folder(&self) -> Option<PathBuf> {
        None
    }
}

/// What the run of a set's tests with nothing broken came to, with any
/// known flake that failed run again once.
pub(crate) struct Baseline {
    tested: Tested,
    /// What happened to the known flakes, to be said.
    notes: Vec<String>,
    /// How many known flakes passed on their second run.
    again: usize,
    /// Where the tests' scratch folders were kept, when the run failed.
    kept: Option<PathBuf>,
}

/// After the tests of `packages` ran with nothing broken: when every test
/// that failed is a known flake, those are run again once, and each case of
/// one that passed is replaced by the second run's. A test that is not
/// listed is never run again, and nothing is run again beside one.
fn known_flakes_again(
    runner: &mut dyn Runner,
    tree: &Path,
    packages: &[String],
    tested: Tested,
    listed: &[Listed],
) -> Result<Baseline> {
    let unchanged = |tested| Baseline {
        tested,
        notes: Vec::new(),
        again: 0,
        kept: None,
    };
    let Tested::Ran(cases) = &tested else {
        return Ok(unchanged(tested));
    };
    let failing: Vec<&TestCase> = cases.iter().filter(|case| case.failed).collect();
    let flakes: Vec<&Listed> = failing
        .iter()
        .filter_map(|case| flaky::find(listed, &case.binary, &case.name))
        .collect();
    if flakes.is_empty() {
        return Ok(unchanged(tested));
    }
    let mut notes: Vec<String> = flakes.iter().map(|flake| flaky::named(flake)).collect();
    if flakes.len() < failing.len() {
        notes.push(format!(
            "Not run again: {} other test(s) failed beside the known flake(s).",
            failing.len() - flakes.len()
        ));
        return Ok(Baseline {
            tested,
            notes,
            again: 0,
            kept: None,
        });
    }
    let tests: Vec<Test> = flakes.iter().map(|flake| flake.test.clone()).collect();
    notes.push(format!(
        "Running the {} known flake(s) again, once.",
        tests.len()
    ));
    let second = runner.test_only(tree, packages, &rerun::filter(&tests))?;
    let again: Vec<TestCase> = match second {
        Tested::Ran(again) => again,
        Tested::Stalled(note) | Tested::Broken(note) | Tested::DoesNotCompile(note) => {
            notes.push(format!(
                "Their second run ended with no verdict, so they count as failed: {}",
                note.lines().next().unwrap_or_default()
            ));
            return Ok(Baseline {
                tested,
                notes,
                again: 0,
                kept: None,
            });
        }
    };
    let mut merged = cases.clone();
    let mut again_passed = 0;
    for test in &tests {
        let second = again
            .iter()
            .find(|case| case.binary == test.binary && case.name == test.name);
        let verdict = match second {
            None => Second::Missing,
            Some(case) if case.failed => Second::Failed,
            Some(_) => Second::Passed,
        };
        notes.push(format!(
            "  {} {} {}",
            test.binary,
            test.name,
            flaky::says(verdict)
        ));
        if let Some(second) = second.filter(|_| verdict == Second::Passed) {
            again_passed += 1;
            for case in merged
                .iter_mut()
                .filter(|case| case.binary == test.binary && case.name == test.name)
            {
                *case = second.clone();
            }
        }
    }
    Ok(Baseline {
        tested: Tested::Ran(merged),
        notes,
        again: again_passed,
        kept: None,
    })
}

// ------------------------------------------------------------------ cargo

/// The real runner: cargo and nextest, in the copy, with a build directory
/// that is the copy's own, and a folder of the job's own for its tests'
/// scratch folders.
pub(crate) struct CargoRunner {
    target: PathBuf,
    /// The tests' `CINERIS_TEST_TMPDIR` ([`tests_base`]).
    tests: TestsBase,
    /// Where the last run's tests' scratch base was moved, when it was
    /// kept ([`keeps`]).
    kept_base: Option<PathBuf>,
    /// How many runs' bases this runner has kept.
    kept_bases: usize,
    /// What cargo last printed. Every call writes it anew.
    log: PathBuf,
    /// Where the output of a call that failed is kept, one file a failure.
    logs: PathBuf,
    kept: u32,
    /// The JUnit report of the last run with nothing broken in which a test
    /// failed, held until the run is known to have failed for good
    /// ([`Runner::keep_failed_baseline`]).
    pending_report: Option<PathBuf>,
}

/// The settings of a test run that a caller may have in its environment. A
/// break's result is kept by the code and the break alone, so its tests are
/// run without them: under seed 0, with the ordinary number of property
/// cases, and writing no snapshot or generated file into the copy.
const CALLERS_SETTINGS: [&str; 6] = [
    "CINERIS_TEST_SEED",
    "CINERIS_TEST_FIRST_SEED",
    "CINERIS_PROPERTY_SEED",
    "CINERIS_PROPERTY_SCALE",
    "CINERIS_UPDATE_GENERATED",
    "CINERIS_UPDATE_SNAPSHOTS",
];

/// The variable that moves the tests' scratch folders to another parent:
/// `cineris_testkit::scratch::BASE`, which is no dependency of this binary.
const TESTS_BASE: &str = "CINERIS_TEST_TMPDIR";

/// How the name of a kept report of a run with nothing broken that failed
/// begins, in the run's logs ([`CargoRunner::keep_baseline_report`]):
/// `try-result` reads such reports by it.
pub(crate) const BASELINE_REPORT: &str = "baseline-";

/// nextest's exit status when tests failed, and when the build did.
const NEXTEST_TESTS_FAILED: i32 = 100;
const NEXTEST_BUILD_FAILED: i32 = 101;

/// Where job `job`'s tests make their scratch folders, and which folder is
/// this command's own to remove.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TestsBase {
    /// The tests' `CINERIS_TEST_TMPDIR`.
    dir: PathBuf,
    /// The folder named for the command that holds `dir`, under the
    /// caller's `CINERIS_TEST_TMPDIR`: removed once no job's folder is in
    /// it. None under the job's build directory, whose `tmp` is Cargo's.
    named: Option<PathBuf>,
}

/// The tests' scratch base of job `job` (counted from 0) of the command
/// whose copies are in `scratch`, with its build directory at `target`:
/// `job-<n>`, counted from 1, under `cineris-mutate-<hash>`
/// ([`command_folder`]) in the caller's `CINERIS_TEST_TMPDIR` when it is
/// set, and otherwise under `<target>/tmp`, the job's build directory's
/// `CARGO_TARGET_TMPDIR`, where the tests would have made their folders.
///
/// Never another job's. A test's scratch folder is
/// `<base>/<crate>-it/<test>`, so with one base for the whole command two
/// jobs running one crate's tests at once gave each test one folder, and
/// each copy of a test removed and filled the other's. A slow test failed
/// by the other job's doing, and was counted as catching a break it could
/// not see. Without the caller's variable the bases were apart already (a
/// build directory is a job's own); the folder is the job's own there too,
/// made and removed in the same way, so that this does not rest on it.
///
/// An empty variable counts as unset, as the test kit reads it. A relative
/// one is made absolute from where this command runs, since the tests run
/// in their crates' folders and would read it from there; one that cannot
/// be (the command's directory is gone) is not used.
fn tests_base(
    callers: Option<&std::ffi::OsStr>,
    scratch: &Path,
    target: &Path,
    job: usize,
) -> TestsBase {
    let job_folder = format!("job-{}", job + 1);
    let callers = callers
        .filter(|value| !value.is_empty())
        .and_then(|value| std::path::absolute(value).ok());
    match callers {
        Some(parent) => {
            let named = parent.join(command_folder(scratch));
            TestsBase {
                dir: named.join(&job_folder),
                named: Some(named),
            }
        }
        None => TestsBase {
            dir: target.join("tmp").join(&job_folder),
            named: None,
        },
    }
}

/// The folder that holds a command's jobs' folders in the caller's
/// `CINERIS_TEST_TMPDIR`: `cineris-mutate-<hash>`, by the folder of the
/// copies, which one command at a time holds (the run's lock). So two
/// commands from two checkouts given one value never meet, nothing of the
/// caller's is ever taken for a job's folder, and a command finds what an
/// earlier one of its own left there.
fn command_folder(scratch: &Path) -> String {
    let mut hash = Fnv::new();
    hash.add(scratch.as_os_str().as_encoded_bytes());
    format!("cineris-mutate-{:08x}", hash.0 >> 32)
}

impl TestsBase {
    /// Makes the folder for a run of the tests, empty: what is in it is
    /// this command's, by its name, left by a run that was killed. Returns
    /// what could not be cleared, to be said; a folder that cannot be made
    /// is an error.
    ///
    /// The command's folder it is made in is never removed while a job
    /// runs ([`RemovedWhenDone`]).
    fn make(&self) -> Result<Option<String>> {
        let note = crate::combine::remove_tree(&self.dir).err();
        fs::create_dir_all(&self.dir).map_err(|error| {
            format!(
                "could not make the tests' scratch folder {}: {error}",
                self.dir.display()
            )
        })?;
        Ok(note.map(|error| format!("The tests' scratch folder was not emptied first: {error}")))
    }

    /// Where a kept run's folder is moved, beside the job's: `job-<n>.kept`
    /// for the first this command keeps, `job-<n>.kept-2` for the next. A
    /// job's next run makes a new `job-<n>` and leaves it alone.
    fn kept_place(&self, earlier: usize) -> PathBuf {
        let name = self
            .dir
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let place = format!("{name}.kept");
        self.dir.with_file_name(jobs::numbered(&place, earlier))
    }

    /// Removes what earlier commands kept of this job's runs. The command's
    /// folder stays, for the jobs about to run. Returns what could not be
    /// removed, to be said.
    fn forget_kept(&self) -> Vec<String> {
        let (Some(parent), Some(name)) = (self.dir.parent(), self.dir.file_name()) else {
            return Vec::new();
        };
        let kept = format!("{}.kept", name.to_string_lossy());
        let mut notes = Vec::new();
        if let Ok(entries) = fs::read_dir(parent) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with(&kept)
                    && let Err(error) = crate::combine::remove_tree(&entry.path())
                {
                    notes.push(format!("An earlier run's kept folder was left: {error}"));
                }
            }
        }
        notes
    }

    /// Removes the folder, with whatever a test that failed left in it.
    /// Returns what could not be removed (a file a process still holds on
    /// Windows), to be said: the next run of the job removes it. The
    /// command's folder around it stays ([`RemovedWhenDone`]).
    fn remove(&self) -> Option<String> {
        crate::combine::remove_tree(&self.dir)
            .err()
            .map(|error| format!("The tests' scratch folder was left: {error}"))
    }
}

/// The folders the jobs' scratch bases share (each job's command folder),
/// removed when this is dropped if nothing is left in them: when every job
/// is done, and before the copies' lock is let go.
///
/// Never while a job runs. A job that removed the command's folder when it
/// found it empty, between another job's runs, raced that job's making of
/// its folder in it: on Windows a folder removed while something holds it
/// open stays, being deleted, until the last handle goes, and a folder
/// made in it meanwhile is refused (`Access is denied`), which stopped the
/// command. On Linux the race only ever met a folder that was gone.
struct RemovedWhenDone(Vec<PathBuf>);

impl Drop for RemovedWhenDone {
    fn drop(&mut self) {
        for folder in &self.0 {
            // Fails while something is left in it, a kept run's folder,
            // and is left.
            let _ = fs::remove_dir(folder);
        }
    }
}

/// Whether a run's JUnit report replaces the one held of the set's run with
/// nothing broken: only that whole run's does. A known flake's second run
/// (a run with nothing broken given a filter, `extra`) leaves the first
/// run's held, which is the one to keep if the set fails for good.
fn holds_report(unbroken: bool, extra: &[String]) -> bool {
    unbroken && extra.is_empty()
}

/// Whether a run's tests' scratch folders are kept for whoever looks: when
/// the run was one with nothing broken (`unbroken`) and a test failed, or
/// the run failed some other way. A break's run is not: its tests are meant
/// to fail. A stall is run again, and a tree that does not build ran
/// nothing.
fn keeps(unbroken: bool, tested: &Result<Tested>) -> bool {
    unbroken
        && match tested {
            Ok(Tested::Ran(cases)) => cases.iter().any(|case| case.failed),
            Ok(Tested::Broken(_)) | Err(_) => true,
            Ok(Tested::Stalled(_) | Tested::DoesNotCompile(_)) => false,
        }
}

impl CargoRunner {
    /// The runner of job `job`, counted from 0: its build directory, its
    /// tests' scratch base and its log are its own. Job 0's build directory
    /// and log are those a run without `--jobs` uses.
    pub(crate) fn new(scratch: &Path, job: usize) -> Self {
        let target = scratch.join(jobs::numbered("target", job));
        Self {
            tests: tests_base(
                std::env::var_os(TESTS_BASE).as_deref(),
                scratch,
                &target,
                job,
            ),
            kept_base: None,
            kept_bases: 0,
            target,
            log: scratch.join(format!("{}.log", jobs::numbered("last", job))),
            logs: scratch.join("logs"),
            kept: 0,
            pending_report: None,
        }
    }

    /// Keeps what cargo last printed under a name of its own, and says
    /// where: the next call writes over the log, and a message that points
    /// at it would then point at another break's output.
    fn keep_log(&mut self) -> String {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        self.kept += 1;
        let job = self
            .log
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("last");
        let kept = self.logs.join(format!("{stamp}-{job}-{}.log", self.kept));
        let copied = fs::create_dir_all(&self.logs).and_then(|()| fs::copy(&self.log, &kept));
        match copied {
            Ok(_) => format!("see {}", kept.display()),
            Err(_) => "its output could not be kept".to_owned(),
        }
    }

    /// Holds the JUnit report of a run with nothing broken in which a test
    /// failed, beside the runner's build directory, until the run is known
    /// to have failed for good: a stall is run again, and a known flake may
    /// pass on its second run ([`Runner::keep_failed_baseline`]).
    fn hold_baseline_report(&mut self, report: &Path) {
        let pending = self.target.with_extension("baseline.junit.xml");
        self.pending_report = fs::copy(report, &pending).ok().map(|_| pending);
    }

    /// The name a kept report of a run with nothing broken has in the logs:
    /// `baseline-<time>-<job>-<n>.junit.xml`.
    fn baseline_report_name(&mut self) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        self.kept += 1;
        let job = self
            .log
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("last");
        self.logs.join(format!(
            "{BASELINE_REPORT}{stamp}-{job}-{}.junit.xml",
            self.kept
        ))
    }

    /// cargo, as it is started in the copy.
    fn command(&self, tree: &Path, arguments: &[String]) -> Command {
        let mut command = Command::new(workspace::cargo());
        for setting in CALLERS_SETTINGS {
            command.env_remove(setting);
        }
        command
            .args(arguments)
            .current_dir(tree)
            // The copy never shares a build directory with the tree it was
            // copied from, whatever the caller's environment says.
            .env("CARGO_TARGET_DIR", &self.target)
            .env_remove("CARGO_BUILD_TARGET_DIR")
            // Nor a parent of its tests' scratch folders with another job.
            .env(TESTS_BASE, &self.tests.dir)
            // The log is read for the compiler's errors and by a person, not
            // shown on a terminal. CI sets `CARGO_TERM_COLOR=always`, which
            // cargo, rustc and nextest honour even into a file, and an
            // `error` wrapped in escape sequences is not found.
            .env("CARGO_TERM_COLOR", "never");
        command
    }

    /// Runs cargo in `tree` with its output in the log, and returns its
    /// exit status and what it printed.
    fn cargo(&self, tree: &Path, arguments: &[String]) -> Result<(Option<i32>, String)> {
        let shown = arguments.join(" ");
        let log = File::create(&self.log)
            .map_err(|error| format!("could not write {}: {error}", self.log.display()))?;
        let errors = log
            .try_clone()
            .map_err(|error| format!("could not write {}: {error}", self.log.display()))?;
        let status = self
            .command(tree, arguments)
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(errors)
            .status()
            .map_err(|error| format!("could not run cargo {shown}: {error}"))?;
        let output = fs::read(&self.log).unwrap_or_default();
        Ok((status.code(), String::from_utf8_lossy(&output).into_owned()))
    }

    /// `-p` for each of `packages`, and the features a build of them alone
    /// must turn on ([`workspace::implied_features`]): without them a break
    /// of `cineris-sandbox`'s confinement is judged against tests that
    /// confine nothing, so caught or missed for the wrong reason.
    fn package_arguments(packages: &[String]) -> Vec<String> {
        let mut arguments: Vec<String> = packages
            .iter()
            .flat_map(|package| ["-p".to_owned(), package.clone()])
            .collect();
        arguments.extend(workspace::implied_features(packages));
        arguments
    }
}

/// The compiler's errors in cargo's output, or failing that its last lines
/// that are not cargo's progress (`Checking …`, `Finished …`).
///
/// Escape sequences are taken out first: the runner asks for no colour,
/// and this holds if something asks for it all the same.
fn errors_of(output: &str) -> String {
    let plain = without_escapes(output);
    let lines: Vec<&str> = plain
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let errors: Vec<&str> = lines
        .iter()
        .copied()
        // `error[E0425]: ...`, or with `--message-format short`,
        // `src/lib.rs:16:20: error: ...`. Not cargo's own closing line.
        .filter(|line| {
            (line.starts_with("error") || line.contains(": error: ") || line.contains(": error["))
                && !line.starts_with("error: could not compile")
        })
        .take(3)
        .collect();
    if !errors.is_empty() {
        return errors.join(" | ");
    }
    let said: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| !is_progress(line))
        .collect();
    said[said.len().saturating_sub(5)..].join(" | ")
}

/// `text` without its ANSI escape sequences: `ESC [` up to the letter that
/// ends a control sequence, or `ESC` and one character.
fn without_escapes(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\u{1b}' {
            plain.push(character);
            continue;
        }
        if characters.next() == Some('[') {
            for inside in characters.by_ref() {
                if ('@'..='~').contains(&inside) {
                    break;
                }
            }
        }
    }
    plain
}

/// Whether a trimmed line is one of cargo's or nextest's progress lines:
/// a status word, then what it is about.
fn is_progress(line: &str) -> bool {
    const STATUS: [&str; 16] = [
        "Adding",
        "Blocking",
        "Building",
        "Checking",
        "Compiling",
        "Downloaded",
        "Downloading",
        "Finished",
        "Fresh",
        "Locking",
        "Running",
        "Starting",
        "Summary",
        "Updating",
        "Waiting",
        "Executable",
    ];
    line.split_once(' ')
        .is_some_and(|(word, _)| STATUS.contains(&word))
}

impl Runner for CargoRunner {
    fn compiles(
        &mut self,
        tree: &Path,
        packages: &[String],
    ) -> Result<std::result::Result<(), String>> {
        let mut arguments: Vec<String> =
            ["check", "--locked", "--tests", "--message-format", "short"]
                .map(str::to_owned)
                .to_vec();
        arguments.extend(Self::package_arguments(packages));
        let (status, output) = self.cargo(tree, &arguments)?;
        Ok(if status == Some(0) {
            Ok(())
        } else {
            Err(errors_of(&output))
        })
    }

    fn test(&mut self, tree: &Path, packages: &[String]) -> Result<Tested> {
        self.run_tests(tree, packages, &[], false)
    }

    fn test_unbroken(&mut self, tree: &Path, packages: &[String]) -> Result<Tested> {
        self.run_tests(tree, packages, &[], true)
    }

    fn test_only(&mut self, tree: &Path, packages: &[String], filter: &str) -> Result<Tested> {
        // Once: no retry, whatever the profile gives the test. It is only
        // ever a known flake's second run, with nothing broken.
        let extra = ["-E", filter, "--retries", "0"].map(str::to_owned);
        self.run_tests(tree, packages, &extra, true)
    }

    fn kept(&self) -> Option<PathBuf> {
        self.kept_base.clone()
    }

    fn keep_failed_baseline(&mut self) {
        let Some(pending) = self.pending_report.take() else {
            return;
        };
        let kept = self.baseline_report_name();
        let _ = fs::create_dir_all(&self.logs).and_then(|()| fs::rename(&pending, &kept));
    }

    fn forget_kept(&mut self) {
        let notes = self.tests.forget_kept();
        self.note(&notes);
    }

    fn shared_folder(&self) -> Option<PathBuf> {
        self.tests.named.clone()
    }
}

impl CargoRunner {
    /// Runs the packages' tests in `tree`, with `extra` arguments for
    /// nextest, in their scratch base: made empty before the run, and
    /// removed after it unless it is kept ([`keeps`]; `unbroken` is a run
    /// with nothing broken).
    fn run_tests(
        &mut self,
        tree: &Path,
        packages: &[String],
        extra: &[String],
        unbroken: bool,
    ) -> Result<Tested> {
        self.in_base(unbroken, |runner| {
            runner.run_tests_in_base(tree, packages, extra, unbroken)
        })
    }

    /// Runs `run`, a run of the tests, in their scratch base: made empty
    /// before it, and removed after it unless it is kept ([`keeps`];
    /// `unbroken` is a run with nothing broken).
    fn in_base(
        &mut self,
        unbroken: bool,
        run: impl FnOnce(&mut Self) -> Result<Tested>,
    ) -> Result<Tested> {
        self.kept_base = None;
        let cleared = self.tests.make()?;
        let tested = run(self);
        self.after_run(unbroken, &tested, cleared);
        tested
    }

    /// What follows a run of the tests: their scratch base kept, moved
    /// aside where the job's next run does not touch it, or removed; and
    /// what could not be cleared before it, moved or removed, noted.
    fn after_run(&mut self, unbroken: bool, tested: &Result<Tested>, cleared: Option<String>) {
        let mut notes: Vec<String> = cleared.into_iter().collect();
        if keeps(unbroken, tested) {
            let place = self.tests.kept_place(self.kept_bases);
            self.kept_bases += 1;
            self.kept_base = Some(match fs::rename(&self.tests.dir, &place) {
                Ok(()) => place,
                Err(error) => {
                    // Kept where it is, until the job's next run.
                    notes.push(format!(
                        "A kept scratch folder could not be moved to {}: {error}",
                        place.display()
                    ));
                    self.tests.dir.clone()
                }
            });
        } else {
            self.kept_base = None;
            notes.extend(self.tests.remove());
        }
        self.note(&notes);
    }

    /// Writes `notes` about the tests' scratch folders to
    /// `logs/scratch-folders.log`, which nothing writes over. The file is
    /// for a person: a note that cannot be written changes nothing of the
    /// run.
    fn note(&self, notes: &[String]) {
        if notes.is_empty() {
            return;
        }
        let opened = fs::create_dir_all(&self.logs).and_then(|()| {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.logs.join("scratch-folders.log"))
        });
        if let Ok(mut log) = opened {
            for note in notes {
                // One write a line, so that two jobs' lines do not mix.
                let _ = log.write_all(format!("{note}\n").as_bytes());
            }
        }
    }

    /// The run itself, in the scratch base made for it.
    fn run_tests_in_base(
        &mut self,
        tree: &Path,
        packages: &[String],
        extra: &[String],
        unbroken: bool,
    ) -> Result<Tested> {
        let report = workspace::nextest_report(tree, "mutate");
        // A report left by the run before must not be read as this run's.
        workspace::forget_report(&report)?;
        let watch = crate::stall::Watch::start();
        let mut arguments: Vec<String> = ["nextest", "run", "--locked", "--profile", "mutate"]
            .map(str::to_owned)
            .to_vec();
        arguments.extend(Self::package_arguments(packages));
        arguments.extend(extra.iter().cloned());
        let (status, output) = self.cargo(tree, &arguments)?;
        let read = (status == Some(0) || status == Some(NEXTEST_TESTS_FAILED))
            .then(|| junit::read(&report));
        if holds_report(unbroken, extra) {
            self.pending_report = None;
            if let Some(Ok(cases)) = &read
                && cases.iter().any(|case| case.failed)
            {
                self.hold_baseline_report(&report);
            }
        }
        let agree =
            |cases: &[TestCase]| (status == Some(0)) != cases.iter().any(|case| case.failed);
        if let Some(Ok(cases)) = &read
            && agree(cases)
        {
            let stalled = cases
                .iter()
                .any(|case| case.failed)
                .then(|| fs::read_to_string(&report).ok())
                .flatten()
                .and_then(|xml| watch.explain(&junit::failures(&xml)));
            return Ok(match stalled {
                Some(note) => Tested::Stalled(note),
                None => Tested::Ran(cases.clone()),
            });
        }
        if status == Some(NEXTEST_BUILD_FAILED) {
            return Ok(Tested::DoesNotCompile(errors_of(&output)));
        }
        let see_log = self.keep_log();
        Ok(match (status, read) {
            (_, Some(Err(error))) => Tested::Broken(format!("{error}; {see_log}")),
            (_, Some(Ok(_))) => Tested::Broken(format!(
                "nextest's exit status and its report disagree about whether a test failed; \
                 {see_log}"
            )),
            (other, None) => Tested::Broken(format!(
                "nextest ended with {}: {}; {see_log}",
                other.map_or_else(|| "a signal".to_owned(), |code| format!("status {code}")),
                errors_of(&output)
            )),
        })
    }
}

// ------------------------------------------------------------------- copy

/// The files of the tree at `root`, relative to it, with `/`: what git
/// tracks and what it does not ignore; or, where there is no repository (a
/// copy made for a remote build), every file outside `.git` and any
/// `target` directory.
pub(crate) fn tree_files(root: &Path) -> Result<Vec<String>> {
    if root.join(".git").exists() {
        return workspace::repository_files(root);
    }
    let mut files = Vec::new();
    walk(root, "", &mut files, true)?;
    files.sort();
    Ok(files)
}

fn walk(root: &Path, relative: &str, files: &mut Vec<String>, skip_builds: bool) -> Result<()> {
    let directory = root.join(relative);
    let entries = fs::read_dir(&directory)
        .map_err(|error| format!("could not list {}: {error}", directory.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("could not list {}: {error}", directory.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if relative.is_empty() {
            name.clone()
        } else {
            format!("{relative}/{name}")
        };
        let file_type = entry
            .file_type()
            .map_err(|error| format!("could not read {path}: {error}"))?;
        if file_type.is_dir() {
            if skip_builds && (name == "target" || (relative.is_empty() && name == ".git")) {
                continue;
            }
            walk(root, &path, files, skip_builds)?;
        } else if file_type.is_file() {
            files.push(path);
        }
    }
    Ok(())
}

/// 64-bit FNV-1a: small, and the same on every machine and toolchain, which
/// is what a key that outlives a run needs.
#[derive(Clone, Copy)]
pub(super) struct Fnv(pub(super) u64);

impl Fnv {
    pub(super) fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub(super) fn add(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
        // A mark between two pieces, so that "ab", "c" is not "a", "bc".
        self.0 ^= 0xff;
        self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// A key for something kept between runs: the code it was found for, what
/// kind of thing it is, and what it is about.
fn key(code: u64, kind: &str, about: &str) -> String {
    let mut hash = Fnv::new();
    hash.add(&code.to_le_bytes());
    hash.add(kind.as_bytes());
    hash.add(about.as_bytes());
    format!("{kind}-{:016x}", hash.0)
}

/// What the code of the tree at `root` is, as one number: every file but
/// the break lists, by name and content. A result is kept for the code it
/// was found with, and a change to a break list must not throw away the
/// results of the breaks it did not change.
fn code_hash(root: &Path, files: &[String]) -> Result<u64> {
    let mut hash = Fnv::new();
    for file in files {
        if file.starts_with(&format!("{}/", list::DIRECTORY)) {
            continue;
        }
        let path = root.join(file);
        let content = fs::read(&path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        hash.add(file.as_bytes());
        hash.add(&content);
    }
    Ok(hash.0)
}

/// Makes `copy` the same as the tree at `root`: writes the files that
/// differ, and removes what the tree no longer has. A file that is already
/// the same is not touched, so its build stays valid. A break left in the
/// copy by a run that was killed is undone here.
pub(crate) fn sync(root: &Path, copy: &Path, files: &[String]) -> Result<()> {
    for file in files {
        let from = root.join(file);
        let to = copy.join(file);
        let content = fs::read(&from)
            .map_err(|error| format!("could not read {}: {error}", from.display()))?;
        if fs::read(&to).is_ok_and(|existing| existing == content) {
            continue;
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        // A copy, so that a script stays executable.
        fs::copy(&from, &to)
            .map_err(|error| format!("could not write {}: {error}", to.display()))?;
    }
    let wanted: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    if copy.is_dir() {
        prune(copy, "", &wanted)?;
    }
    Ok(())
}

/// Removes the files under `copy` that are not wanted, and the directories
/// that are then empty: an empty `crates/<name>` is a workspace member with
/// no manifest, to cargo. Returns whether the directory is empty now.
fn prune(copy: &Path, relative: &str, wanted: &BTreeSet<&str>) -> Result<bool> {
    let directory = copy.join(relative);
    let failed = |error: std::io::Error| format!("could not tidy {}: {error}", directory.display());
    let mut empty = true;
    for entry in fs::read_dir(&directory).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if relative.is_empty() {
            name
        } else {
            format!("{relative}/{name}")
        };
        if entry.file_type().map_err(failed)?.is_dir() {
            // nextest keeps its report in the copy's own `target`. The
            // build is elsewhere.
            if path == "target" {
                empty = false;
                continue;
            }
            if prune(copy, &path, wanted)? {
                fs::remove_dir(copy.join(&path)).map_err(failed)?;
            } else {
                empty = false;
            }
        } else if wanted.contains(path.as_str()) {
            empty = false;
        } else {
            fs::remove_file(copy.join(&path)).map_err(failed)?;
        }
    }
    Ok(empty)
}

/// A file of the copy with a break made in it. The file is put back when
/// this is dropped, whatever happened in between.
///
/// Putting it back is a write, so the file is newer than anything built
/// from the broken one and cargo builds it again. That relies on a file
/// system whose times are finer than a build is quick, which ext4, NTFS and
/// APFS all are.
struct Broken {
    path: PathBuf,
    original: String,
    restored: bool,
}

impl Broken {
    fn make(copy: &Path, one: &Break) -> Result<Self> {
        let original = read_source(copy, one)?;
        // The copy holds what the tree held when the breaks were checked,
        // so this cannot fail unless the tree changed under the run. If it
        // does, the run stops: a break is never run without being made.
        let broken = apply(one, &original)?;
        let path = copy.join(&one.file);
        fs::write(&path, broken)
            .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        Ok(Self {
            path,
            original,
            restored: false,
        })
    }

    fn restore(mut self) -> Result<()> {
        self.restored = true;
        fs::write(&self.path, &self.original)
            .map_err(|error| format!("could not put {} back: {error}", self.path.display()))
    }
}

impl Drop for Broken {
    fn drop(&mut self) {
        if !self.restored {
            // Reached on an error or a panic. The next run's sync puts the
            // file back too, so a failure here loses nothing.
            let _ = fs::write(&self.path, &self.original);
        }
    }
}

// ---------------------------------------------------------------- results

/// What a break's test run came to.
#[derive(Clone, Debug, PartialEq)]
enum Outcome {
    /// These tests failed (`<binary> <name>`). None: the break survived.
    Ran {
        failed: Vec<String>,
        seconds: f64,
    },
    DoesNotCompile(String),
    Broken(String),
}

/// Everything known so far, by key. It is a file of lines, one for each
/// thing learnt, added to as the run goes: a run that is killed loses at
/// most the piece of work it was in.
struct Results {
    path: PathBuf,
    lines: BTreeMap<String, Value>,
}

impl Results {
    fn load(path: &Path) -> Self {
        let mut lines = BTreeMap::new();
        for line in fs::read_to_string(path).unwrap_or_default().lines() {
            // A line cut short by a kill is not JSON, and is skipped.
            if let Ok(value) = serde_json::from_str::<Value>(line)
                && let Some(key) = value.get("key").and_then(Value::as_str)
            {
                if value.get("forgotten").is_some() {
                    lines.remove(key);
                } else {
                    lines.insert(key.to_owned(), value.clone());
                }
            }
        }
        Self {
            path: path.to_owned(),
            lines,
        }
    }

    fn put(&mut self, key: &str, mut value: Value) -> Result<()> {
        value["key"] = json!(key);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|error| format!("could not write {}: {error}", self.path.display()))?;
        // A line of its own even after a line that was cut short.
        writeln!(file, "\n{value}")
            .map_err(|error| format!("could not write {}: {error}", self.path.display()))?;
        if value.get("forgotten").is_some() {
            self.lines.remove(key);
        } else {
            self.lines.insert(key.to_owned(), value);
        }
        Ok(())
    }

    fn forget(&mut self, key: &str) -> Result<()> {
        if self.lines.contains_key(key) {
            self.put(key, json!({ "forgotten": true }))?;
        }
        Ok(())
    }

    /// The tests that ran, and passed, with nothing broken.
    fn baseline(&self, key: &str) -> Option<Vec<String>> {
        let tests = self.lines.get(key)?.get("tests")?.as_array()?;
        Some(
            tests
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        )
    }

    /// Whether a break compiles: `Some(None)` when it does, `Some(Some(_))`
    /// with the error when it does not, `None` when it is not known.
    fn compiled(&self, key: &str) -> Option<Option<String>> {
        let line = self.lines.get(key)?;
        Some(line.get("error").and_then(Value::as_str).map(str::to_owned))
    }

    fn outcome(&self, key: &str) -> Option<Outcome> {
        let line = self.lines.get(key)?;
        let detail = || {
            line.get("detail")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        match line.get("status")?.as_str()? {
            "ran" => Some(Outcome::Ran {
                failed: line
                    .get("failed")?
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                seconds: line.get("seconds").and_then(Value::as_f64).unwrap_or(0.0),
            }),
            "does-not-compile" => Some(Outcome::DoesNotCompile(detail())),
            "broken" => Some(Outcome::Broken(detail())),
            _ => None,
        }
    }

    /// Keeps a break's outcome, with how long its run took (`seconds`),
    /// which a gathering of shares prints as the run did.
    fn put_outcome(&mut self, key: &str, id: &str, outcome: &Outcome, seconds: f64) -> Result<()> {
        let value = match outcome {
            Outcome::Ran { failed, seconds } => {
                json!({ "break": id, "status": "ran", "failed": failed, "seconds": seconds })
            }
            Outcome::DoesNotCompile(detail) => {
                json!({ "break": id, "status": "does-not-compile", "detail": detail, "seconds": seconds })
            }
            Outcome::Broken(detail) => {
                json!({ "break": id, "status": "broken", "detail": detail, "seconds": seconds })
            }
        };
        self.put(key, value)
    }
}

/// What is to be said of a break whose result is known.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Verdict {
    /// It did what its list expects. The words say what that was.
    Good(String),
    /// It did not: a label for the list of flagged breaks, and what to do.
    Flagged(&'static str, String),
}

/// Judges a break by what happened when it was made. `tests` is every test
/// that ran with nothing broken.
fn judge(one: &Break, outcome: &Outcome, tests: &[String]) -> Verdict {
    let named = list::names_id;
    match outcome {
        Outcome::DoesNotCompile(detail) => Verdict::Flagged(
            "DOES NOT COMPILE",
            format!(
                "With this break made the code does not build, so no test was run: {detail}\n\
                 Correct its `replace`."
            ),
        ),
        Outcome::Broken(detail) => Verdict::Flagged(
            "COULD NOT BE JUDGED",
            format!("The test run failed without naming a failed test: {detail}"),
        ),
        Outcome::Ran { failed, .. } if one.expect == Expect::Survives => {
            if failed.is_empty() {
                Verdict::Good("survived, as its list expects: no test failed".to_owned())
            } else {
                Verdict::Flagged(
                    "CAUGHT, AND EXPECTED TO SURVIVE",
                    format!(
                        "Its list says no test can catch it, and these did: {}.\nTake \
                         `expect: survives` off it, and name the tests in `caught-by`.",
                        some_of(failed)
                    ),
                )
            }
        }
        Outcome::Ran { failed, .. } if failed.is_empty() && !one.caught_by.is_empty() => {
            Verdict::Flagged(
                "NOT CAUGHT",
                format!(
                    "No test failed with this break made, though its list names {}. If they \
                     still test this rule, another guard in the code may now stop what the \
                     break lets through (step 13a closed a file by name, then its whole \
                     folder, and the break of the first could no longer fail). Break both \
                     guards in one break, or mark it `expect: survives` and name the other \
                     guard in its `rule`. Otherwise write a test that fails with it.",
                    quoted(&one.caught_by.iter().map(String::as_str).collect::<Vec<_>>())
                ),
            )
        }
        Outcome::Ran { failed, .. } if failed.is_empty() => Verdict::Flagged(
            "NOT CAUGHT",
            "No test failed with this break made. Write a test that fails with it. If nothing \
             a test can see is changed by it, mark it `expect: survives` and say why in its \
             `rule`."
                .to_owned(),
        ),
        Outcome::Ran { failed, .. } => {
            // A name that no test has is a test that was renamed or
            // removed, and would otherwise look like a test that passed.
            let unknown: Vec<&str> = one
                .caught_by
                .iter()
                .filter(|entry| !tests.iter().any(|id| named(entry, id)))
                .map(String::as_str)
                .collect();
            if !unknown.is_empty() {
                return Verdict::Flagged(
                    "NAMES A TEST THAT DOES NOT EXIST",
                    format!(
                        "No test of its packages is called {}. It was caught by: {}.\nCorrect \
                         its `caught-by`.",
                        quoted(&unknown),
                        some_of(failed)
                    ),
                );
            }
            let missed: Vec<&str> = one
                .caught_by
                .iter()
                .filter(|entry| !failed.iter().any(|id| named(entry, id)))
                .map(String::as_str)
                .collect();
            if !missed.is_empty() {
                return Verdict::Flagged(
                    "NOT CAUGHT BY ITS OWN TESTS",
                    format!(
                        "Its list says {} must fail, and with the break made it passed. It was \
                         caught by: {}.\nA test that used to catch this no longer does.",
                        quoted(&missed),
                        some_of(failed)
                    ),
                );
            }
            Verdict::Good(format!(
                "caught by {} test(s): {}",
                failed.len(),
                some_of(failed)
            ))
        }
    }
}

fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The first few of a list of tests, and how many more there are.
fn some_of(tests: &[String]) -> String {
    const SHOWN: usize = 4;
    let mut text = tests
        .iter()
        .take(SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if tests.len() > SHOWN {
        text.push_str(&format!(", and {} more", tests.len() - SHOWN));
    }
    text
}

// -------------------------------------------------------------------- run

/// Takes the copy for this run, for as long as the file returned is held.
///
/// Two runs on one copy would undo each other's breaks: the second brings
/// the copy up to date while the first is running a break's tests, and the
/// first then reports a break as survived that was no longer made. A lock
/// held by a child another thread forked is waited out for a moment
/// ([`workspace::lock_for_one_run`]); `pause` waits between the tries.
fn lock(scratch: &Path, pause: &mut dyn FnMut(Duration)) -> Result<File> {
    workspace::lock_for_one_run(scratch, pause, || {
        format!(
            "another `cargo xtask mutate` is running on the copy in {}. Two runs on one copy \
             would undo each other's breaks. Wait for it to end and run this again.",
            scratch.display()
        )
    })
}

/// The keys of what is kept for one break.
struct Keys {
    compile: String,
    run: String,
    /// The tests of the break's packages with nothing broken.
    baseline: String,
    /// The packages the break's tests are run for.
    packages: Vec<String>,
}

impl Keys {
    fn of(code: u64, one: &Break) -> Result<Self> {
        let packages = one.test_packages()?;
        // The same packages in another order are the same build.
        let mut set = packages.clone();
        set.sort();
        set.dedup();
        Ok(Self {
            compile: key(code, "compile", &one.definition()),
            run: key(code, "run", &one.definition()),
            baseline: key(code, "baseline", &set.join(",")),
            packages,
        })
    }

    fn all(code: u64, breaks: &[Break]) -> Result<Vec<Self>> {
        breaks.iter().map(|one| Self::of(code, one)).collect()
    }
}

/// The work of a run, for counting what is left of it.
struct Plan<'a> {
    keys: &'a [Keys],
    compile_check: bool,
}

impl Plan<'_> {
    /// The pieces of work not done yet: the tests with nothing broken, once
    /// for each set of packages a break runs, a compile for each break, and
    /// a test run for each break that compiles.
    fn left(&self, results: &Results) -> usize {
        let to_compile = self
            .keys
            .iter()
            .filter(|keys| self.compile_check && results.compiled(&keys.compile).is_none())
            .count();
        let to_run = self
            .keys
            .iter()
            .filter(|keys| {
                results.outcome(&keys.run).is_none()
                    && !matches!(results.compiled(&keys.compile), Some(Some(_)))
            })
            .count();
        let to_try = self
            .keys
            .iter()
            .map(|keys| &keys.baseline)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|key| results.baseline(key).is_none())
            .count();
        to_try + to_compile + to_run
    }

    /// Says that the time ran out, and how much is left.
    fn stop(&self, results: &Results, say: &mut dyn FnMut(&str)) -> Finished {
        let left = self.left(results);
        say(&format!(
            "\nOut of time with {left} piece(s) of work left. Everything so far is kept."
        ));
        Finished::Unfinished { left }
    }
}

/// Runs the breaks: see the module's description for the order of the
/// work. `out_of_time` is asked before each piece of work is started.
#[cfg(test)]
pub(crate) fn drive(
    root: &Path,
    scratch: &Path,
    breaks: &[Break],
    options: &Options,
    runner: &mut dyn Runner,
    out_of_time: &mut dyn FnMut() -> bool,
    say: &mut dyn FnMut(&str),
) -> Result<Finished> {
    drive_jobs(
        root,
        scratch,
        breaks,
        options,
        &mut [runner],
        out_of_time,
        say,
    )
}

/// [`drive`], with the work shared out among `runners`, one job each, in a
/// copy of the tree of its own (`--jobs`). The pieces of work are the same
/// and come in the same three rounds, each finished before the next
/// begins: the tests with nothing broken, every break compiled, every
/// break's tests. With more than one job `out_of_time` is asked as each
/// piece finishes and a few times a second, and no piece is started after
/// it says yes.
pub(crate) fn drive_jobs(
    root: &Path,
    scratch: &Path,
    breaks: &[Break],
    options: &Options,
    runners: &mut [&mut dyn Runner],
    out_of_time: &mut dyn FnMut() -> bool,
    say: &mut dyn FnMut(&str),
) -> Result<Finished> {
    fs::create_dir_all(scratch)
        .map_err(|error| format!("could not create {}: {error}", scratch.display()))?;
    let pause = options.pause.unwrap_or(std::thread::sleep);
    let _lock = lock(scratch, &mut |time| pause(time))?;
    for runner in runners.iter_mut() {
        runner.forget_kept();
    }
    // Declared after the lock, so removed before it is let go, and after
    // every job is done whichever way the run ends.
    let _shared = RemovedWhenDone(
        runners
            .iter()
            .filter_map(|runner| runner.shared_folder())
            .collect(),
    );
    let files = tree_files(root)?;
    let code = code_hash(root, &files)?;
    let copies: Vec<PathBuf> = (0..runners.len())
        .map(|job| jobs::copy(scratch, job))
        .collect();
    for copy in &copies {
        sync(root, copy, &files)?;
    }
    let mut results = Results::load(&scratch.join("results.jsonl"));
    let keys = Keys::all(code, breaks)?;
    for keys in &keys {
        // What failed without a verdict is tried again by every run: the
        // cause may have been the machine's (a full disk, a killed
        // process), and a result that is kept for good would then be wrong
        // for good. A break that really does not compile costs a second.
        let no_verdict = matches!(
            results.outcome(&keys.run),
            Some(Outcome::Broken(_) | Outcome::DoesNotCompile(_))
        );
        if options.again || no_verdict {
            results.forget(&keys.run)?;
        }
        if options.again || matches!(results.compiled(&keys.compile), Some(Some(_))) {
            results.forget(&keys.compile)?;
        }
    }

    let plan = Plan {
        keys: &keys,
        compile_check: options.compile_check,
    };

    // The tests, with nothing broken: once for each set of packages that a
    // break runs. Which tests there are depends on what is built together
    // (a feature one crate's tests turn on in another), so a break is
    // judged against the tests of exactly the build it runs in. And what
    // is learnt holds whichever breaks are chosen next time.
    let mut sets: Vec<(&[String], &str)> = Vec::new();
    for one in &keys {
        let wanted = results.baseline(&one.baseline).is_none()
            && !sets.iter().any(|(_, key)| *key == one.baseline);
        if wanted {
            sets.push((&one.packages, &one.baseline));
        }
    }
    // A set whose run stalled is run again with one job, once the others
    // are done: a stall is a machine with more on it than it can take.
    let test_set = |runner: &mut dyn Runner, copy: &Path, set: &(&[String], &str)| {
        let baseline = runner
            .test_unbroken(copy, set.0)
            .and_then(|tested| known_flakes_again(runner, copy, set.0, tested, &options.flaky));
        match baseline {
            Ok(mut baseline) => {
                baseline.kept = runner.kept();
                // What failed for good, after the known flakes ran again,
                // is kept for whoever reads the run; a stall is run again.
                if let Tested::Ran(cases) = &baseline.tested
                    && cases.iter().any(|case| case.failed)
                {
                    runner.keep_failed_baseline();
                }
                Ok(baseline)
            }
            Err(error) => Err(format!("{error}{}", kept_note(runner.kept()))),
        }
    };
    let mut stalled = Vec::new();
    let finished = jobs::for_each(
        runners,
        &copies,
        &sets,
        &test_set,
        out_of_time,
        &mut |set, tested| {
            if !take_baseline(&mut results, set, tested?, say)? {
                stalled.push(*set);
            }
            Ok(())
        },
    )?;
    if !finished {
        return Ok(plan.stop(&results, say));
    }
    if !stalled.is_empty() && runners.len() > 1 {
        say(&format!(
            "{} set(s) of tests stalled with nothing broken, with {} jobs at a time: running \
             them again with one job.",
            stalled.len(),
            runners.len()
        ));
        let mut again = Vec::new();
        let finished = jobs::for_each(
            &mut runners[..1],
            &copies[..1],
            &stalled,
            &test_set,
            out_of_time,
            &mut |set, tested| {
                if !take_baseline(&mut results, set, tested?, say)? {
                    again.push(*set);
                }
                Ok(())
            },
        )?;
        if !finished {
            return Ok(plan.stop(&results, say));
        }
        stalled = again;
    }
    if !stalled.is_empty() {
        let names: Vec<String> = stalled
            .iter()
            .map(|(packages, _)| packages.join(", "))
            .collect();
        return Err(format!(
            "the tests of {} stalled with nothing broken, with one job: the machine is too \
             busy to judge a break on. Run again when it is quieter.",
            names.join("; ")
        ));
    }

    // Every break compiles, before any is run.
    if options.compile_check {
        let unknown: Vec<(&Break, &Keys)> = breaks
            .iter()
            .zip(&keys)
            .filter(|(_, keys)| results.compiled(&keys.compile).is_none())
            .collect();
        if !unknown.is_empty() {
            say(&format!("Compiling {} break(s) ...", unknown.len()));
        }
        let finished = jobs::for_each(
            runners,
            &copies,
            &unknown,
            &|runner, copy, (one, keys)| {
                let broken = Broken::make(copy, one)?;
                let compiled = runner.compiles(copy, &keys.packages);
                broken.restore()?;
                compiled
            },
            out_of_time,
            &mut |(one, keys), compiled| match compiled? {
                Ok(()) => results.put(&keys.compile, json!({ "break": one.id })),
                Err(error) => {
                    say(&format!("  does not compile: {}: {error}", one.id));
                    results.put(&keys.compile, json!({ "break": one.id, "error": error }))
                }
            },
        )?;
        if !finished {
            return Ok(plan.stop(&results, say));
        }
    }

    // Each break's tests.
    let total = breaks.len();
    let width = total.to_string().len();
    let to_run: Vec<(usize, &Break, &Keys)> = breaks
        .iter()
        .zip(&keys)
        .enumerate()
        .filter(|(_, (_, keys))| {
            results.outcome(&keys.run).is_none()
                && !matches!(results.compiled(&keys.compile), Some(Some(_)))
        })
        .map(|(index, (one, keys))| (index, one, keys))
        .collect();
    let finished = jobs::for_each(
        runners,
        &copies,
        &to_run,
        &|runner, copy, (_, one, keys)| -> Result<(Tested, f64)> {
            let started = Instant::now();
            let broken = Broken::make(copy, one)?;
            let tested = runner.test(copy, &keys.packages);
            broken.restore()?;
            Ok((tested?, started.elapsed().as_secs_f64()))
        },
        out_of_time,
        &mut |(index, one, keys), tested| {
            let (tested, seconds) = tested?;
            let outcome = match tested {
                Tested::Ran(cases) => {
                    // In name order: a report lists tests as they
                    // finished, which is not the same from one run to the
                    // next.
                    let mut failed: Vec<String> = cases
                        .iter()
                        .filter(|case| case.failed)
                        .map(TestCase::id)
                        .collect();
                    failed.sort();
                    Outcome::Ran { failed, seconds }
                }
                Tested::DoesNotCompile(detail) => Outcome::DoesNotCompile(detail),
                Tested::Broken(detail) => Outcome::Broken(detail),
                // Not a verdict: the next run tries it again.
                Tested::Stalled(note) => Outcome::Broken(format!("the machine stalled. {note}")),
            };
            results.put_outcome(&keys.run, &one.id, &outcome, seconds)?;
            let tests = results.baseline(&keys.baseline).unwrap_or_default();
            let line = match judge(one, &outcome, &tests) {
                Verdict::Good(words) => words,
                Verdict::Flagged(label, _) => label.to_owned(),
            };
            say(&format!(
                "[{:>width$}/{total}] {}  {line}  ({seconds:.1} s)",
                index + 1,
                one.id,
            ));
            Ok(())
        },
    )?;
    if !finished {
        return Ok(plan.stop(&results, say));
    }

    Ok(report(breaks, &keys, &results, options.not_judged, say))
}

/// Where a run with nothing broken that failed left what its tests wrote,
/// to be said with the failure; nothing when nothing was kept.
fn kept_note(kept: Option<PathBuf>) -> String {
    kept.map_or_else(String::new, |kept| {
        format!(
            "\nWhat its tests left is kept in {}; the next run removes it.",
            kept.display()
        )
    })
}

/// What a run of a set's tests with nothing broken came to: kept in
/// `results`, or `false` when it stalled and must be run again. A test that
/// fails by itself, or a tree that does not build, is an error.
fn take_baseline(
    results: &mut Results,
    (packages, baseline_key): &(&[String], &str),
    baseline: Baseline,
    say: &mut dyn FnMut(&str),
) -> Result<bool> {
    let package = packages.join(", ");
    say(&format!("The tests of {package} with nothing broken ..."));
    for note in &baseline.notes {
        say(note);
    }
    let again = baseline.again;
    let kept = kept_note(baseline.kept);
    let cases = match baseline.tested {
        Tested::Ran(cases) => cases,
        Tested::Stalled(note) => {
            say(note.trim_end());
            return Ok(false);
        }
        Tested::DoesNotCompile(detail) => {
            return Err(format!(
                "the tree does not compile with nothing broken: {detail}"
            ));
        }
        Tested::Broken(detail) => {
            return Err(format!(
                "the tests of {package} could not be run with nothing broken: {detail}{kept}"
            ));
        }
    };
    let failing: Vec<String> = cases
        .iter()
        .filter(|case| case.failed)
        .map(TestCase::id)
        .collect();
    if !failing.is_empty() {
        return Err(format!(
            "{} test(s) fail with nothing broken: {}.\nA test that fails by itself is no \
             evidence about a break. Fix it first; if it fails only sometimes, find it with \
             `cargo xtask stress`.{kept}",
            failing.len(),
            some_of(&failing)
        ));
    }
    let tests: Vec<String> = cases.iter().map(TestCase::id).collect();
    if again > 0 {
        say(&format!(
            "  {} tests pass, {again} of them a known flake on its second run.",
            tests.len()
        ));
    } else {
        say(&format!("  {} tests pass.", tests.len()));
    }
    results.put(baseline_key, json!({ "tests": tests }))?;
    Ok(true)
}

/// `--flagged`: of `breaks`, the ones the last run left **without a
/// verdict**, each with what happened, for the tree as it is.
///
/// A break has no verdict when what was kept for it says only that the run
/// failed, and not what the tests did: its tests were run and the run
/// failed naming no failed test (`COULD NOT BE JUDGED`, which is also what
/// a stall is kept as), or the code did not build with it made (`DOES NOT
/// COMPILE`, found by the compile of every break or by its test run). A
/// break that has a verdict, good or flagged (`NOT CAUGHT` and the rest are
/// judgments of the tests, and asking again gives the same), and one that
/// has not been run, are not chosen: the first is for `--again`, and the
/// second is for the same command run again, which carries on. These are
/// the results the next run forgets and tries anew whichever breaks it
/// runs, so the command that runs the chosen ones is the same one that
/// would have run them in the full run. Nothing is run here.
pub(crate) fn without_a_verdict(
    root: &Path,
    scratch: &Path,
    breaks: &[Break],
) -> Result<Vec<(Break, String)>> {
    let files = tree_files(root)?;
    let code = code_hash(root, &files)?;
    let results = Results::load(&scratch.join("results.jsonl"));
    let keys = Keys::all(code, breaks)?;
    let mut chosen = Vec::new();
    for (one, keys) in breaks.iter().zip(&keys) {
        let outcome = match results.compiled(&keys.compile) {
            Some(Some(error)) => Some(Outcome::DoesNotCompile(error)),
            _ => results.outcome(&keys.run),
        };
        let why = match outcome {
            Some(Outcome::DoesNotCompile(detail)) => Some(("DOES NOT COMPILE", detail)),
            Some(Outcome::Broken(detail)) => Some(("COULD NOT BE JUDGED", detail)),
            Some(Outcome::Ran { .. }) | None => None,
        };
        if let Some((label, detail)) = why {
            let first = detail.lines().find(|line| !line.trim().is_empty());
            let said = match first {
                Some(line) if line.chars().count() > 100 => {
                    format!("{label}: {}...", line.chars().take(97).collect::<String>())
                }
                Some(line) => format!("{label}: {line}"),
                None => label.to_owned(),
            };
            chosen.push((one.clone(), said));
        }
    }
    Ok(chosen)
}

/// Whether each of `breaks` has a result kept for the tree as it is: a
/// verdict, or what stopped one being given (it does not compile, it could
/// not be judged). What `--budget` counts as reached. Nothing is run.
pub(crate) fn with_result(root: &Path, scratch: &Path, breaks: &[Break]) -> Result<Vec<bool>> {
    let files = tree_files(root)?;
    let code = code_hash(root, &files)?;
    let results = Results::load(&scratch.join("results.jsonl"));
    let keys = Keys::all(code, breaks)?;
    Ok(keys
        .iter()
        .map(|keys| {
            matches!(results.compiled(&keys.compile), Some(Some(_)))
                || results.outcome(&keys.run).is_some()
        })
        .collect())
}

/// `--report`: what is known for the tree as it is, without running
/// anything.
pub(crate) fn report_only(
    root: &Path,
    scratch: &Path,
    breaks: &[Break],
    not_judged: usize,
    say: &mut dyn FnMut(&str),
) -> Result<Finished> {
    let files = tree_files(root)?;
    let code = code_hash(root, &files)?;
    let results = Results::load(&scratch.join("results.jsonl"));
    let keys = Keys::all(code, breaks)?;
    Ok(report(breaks, &keys, &results, not_judged, say))
}

/// What the code of the tree at `root` is, as kept results are keyed by
/// it: what a share of a run records, so that its gathering can tell that
/// every share ran the same tree.
pub(crate) fn code_of(root: &Path) -> Result<u64> {
    let files = tree_files(root)?;
    code_hash(root, &files)
}

/// What is kept for one break, as the lines of `results.jsonl` say it: its
/// compile, its tests' run, and the run of its crates' tests with nothing
/// broken. What a share of a run hands to its gathering.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct KeptLines {
    compile: Option<Value>,
    run: Option<Value>,
    baseline: Option<Value>,
}

impl KeptLines {
    /// The lines kept for the break `id`, as a share's record holds them.
    pub(crate) fn to_json(&self, id: &str) -> Value {
        json!({
            "id": id,
            "compile": self.compile,
            "run": self.run,
            "baseline": self.baseline,
        })
    }

    pub(crate) fn from_json(value: &Value) -> Self {
        let line = |key: &str| value.get(key).filter(|line| !line.is_null()).cloned();
        Self {
            compile: line("compile"),
            run: line("run"),
            baseline: line("baseline"),
        }
    }
}

/// What is kept for each of `breaks`, for the code `code` (the tree's, as
/// [`code_of`] gave it when the breaks were chosen), from the results in
/// `scratch`. Nothing is run.
pub(crate) fn kept_lines(scratch: &Path, breaks: &[Break], code: u64) -> Result<Vec<KeptLines>> {
    let results = Results::load(&scratch.join("results.jsonl"));
    let keys = Keys::all(code, breaks)?;
    Ok(keys
        .iter()
        .map(|keys| KeptLines {
            compile: results.lines.get(&keys.compile).cloned(),
            run: results.lines.get(&keys.run).cloned(),
            baseline: results.lines.get(&keys.baseline).cloned(),
        })
        .collect())
}

/// What a run of `breaks` would say once it had their results, from what
/// was kept for each by the shares that ran them (`--gather`): a line for
/// each break with a result, in their order, as a run says it when the
/// break's tests end, then the report, which counts `not_judged` breaks set
/// apart as the run's does. Nothing is run or written.
pub(crate) fn gathered(
    breaks: &[(Break, KeptLines)],
    not_judged: usize,
    say: &mut dyn FnMut(&str),
) -> Finished {
    let mut results = Results {
        path: PathBuf::new(),
        lines: BTreeMap::new(),
    };
    let mut keys = Vec::new();
    for (index, (_, kept)) in breaks.iter().enumerate() {
        let each = Keys {
            compile: format!("compile-{index}"),
            run: format!("run-{index}"),
            baseline: format!("baseline-{index}"),
            packages: Vec::new(),
        };
        for (key, line) in [
            (&each.compile, &kept.compile),
            (&each.run, &kept.run),
            (&each.baseline, &kept.baseline),
        ] {
            if let Some(line) = line {
                results.lines.insert(key.clone(), line.clone());
            }
        }
        keys.push(each);
    }
    let total = breaks.len();
    let width = total.to_string().len();
    for (index, ((one, _), keys)) in breaks.iter().zip(&keys).enumerate() {
        let Some(outcome) = results.outcome(&keys.run) else {
            continue;
        };
        let seconds = results
            .lines
            .get(&keys.run)
            .and_then(|line| line.get("seconds"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let tests = results.baseline(&keys.baseline).unwrap_or_default();
        let line = match judge(one, &outcome, &tests) {
            Verdict::Good(words) => words,
            Verdict::Flagged(label, _) => label.to_owned(),
        };
        say(&format!(
            "[{:>width$}/{total}] {}  {line}  ({seconds:.1} s)",
            index + 1,
            one.id,
        ));
    }
    let breaks: Vec<Break> = breaks.iter().map(|(one, _)| one.clone()).collect();
    report(&breaks, &keys, &results, not_judged, say)
}

/// Prints what is known of every break, and the flagged ones with what to
/// do about each. `not_judged` breaks were chosen and set apart, their needs
/// not met here: they are counted, apart, and are neither good nor flagged.
fn report(
    breaks: &[Break],
    keys: &[Keys],
    results: &Results,
    not_judged: usize,
    say: &mut dyn FnMut(&str),
) -> Finished {
    let mut good = 0;
    let mut unknown = 0;
    let mut flagged: Vec<(&Break, &'static str, String)> = Vec::new();
    for (one, keys) in breaks.iter().zip(keys) {
        let outcome = match results.compiled(&keys.compile) {
            Some(Some(error)) => Some(Outcome::DoesNotCompile(error)),
            _ => results.outcome(&keys.run),
        };
        let tests = results.baseline(&keys.baseline).unwrap_or_default();
        match outcome.map(|outcome| judge(one, &outcome, &tests)) {
            None => unknown += 1,
            Some(Verdict::Good(_)) => good += 1,
            Some(Verdict::Flagged(label, what)) => flagged.push((one, label, what)),
        }
    }
    say(&format!(
        "\n{} break(s): {good} did what the list expects, {} flagged{}{}.",
        breaks.len() + not_judged,
        flagged.len(),
        if unknown > 0 {
            format!(", {unknown} not run yet")
        } else {
            String::new()
        },
        if not_judged > 0 {
            format!(", {not_judged} not judged here")
        } else {
            String::new()
        }
    ));
    for (one, label, what) in &flagged {
        say(&format!(
            "\n{label}: {}  ({})\n  rule: {}\n  {}",
            one.id,
            one.place(),
            one.rule,
            what.replace('\n', "\n  ")
        ));
    }
    if unknown > 0 {
        Finished::Unfinished { left: unknown }
    } else {
        Finished::Complete {
            flagged: flagged.len(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::super::list::{self, Break};
    use super::super::tests::breaks;
    use super::{
        BASELINE_REPORT, CargoRunner, Finished, KeptLines, Options, Outcome, Results, Runner,
        Tested, TestsBase, Verdict, drive, gathered, report_only,
    };
    use crate::Result;
    use crate::junit::TestCase;

    #[test]
    fn a_break_of_the_sandbox_is_built_with_the_features_its_tests_need() {
        let sandbox = CargoRunner::package_arguments(&["cineris-sandbox".to_owned()]);
        let features = sandbox
            .iter()
            .position(|argument| argument == "--features")
            .map(|at| sandbox[at + 1].as_str());
        if cfg!(target_os = "linux") {
            assert_eq!(features, Some("cineris-sandbox/backends"), "{sandbox:?}");
        } else {
            assert_eq!(features, None, "{sandbox:?}");
        }
        assert_eq!(
            CargoRunner::package_arguments(&["cineris-tools".to_owned()]),
            ["-p", "cineris-tools"]
        );
    }

    /// A tree of the test's own, made new, outside any repository.
    pub(crate) fn tree(test: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "cineris-xtask-mutate-{test}-{}",
            std::process::id()
        ));
        if root.exists() {
            fs::remove_dir_all(&root).unwrap();
        }
        for (path, content) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        root
    }

    const LIB: &str = "\
pub fn over(seconds: f64, budget: f64) -> bool {
    seconds > budget
}

pub fn far_over(seconds: f64, budget: f64) -> bool {
    seconds > 1.5 * budget
}

pub fn label(over: bool) -> &'static str {
    if over { \"over\" } else { \"within\" }
}
";

    const LIST: &str = "\
[break] over-is-strict
rule: A tier at its budget is not over it.
file: crates/demo/src/lib.rs
in: over
find: seconds > budget
replace: seconds >= budget
caught-by:
    tests::at_the_budget_is_not_over

[break] far-over-factor
rule: Far over is one and a half budgets.
file: crates/demo/src/lib.rs
find: 1.5 * budget
replace: 1.0 * budget
caught-by:
    demo tests::the_line_is_one_and_a_half
    tests::far_*

[break] label-unseen
rule: The label of a tier inside its budget. Nothing tests it.
file: crates/demo/src/lib.rs
find: \"within\"
replace: \"inside\"
";

    /// A runner that reads the copy and decides, from what the library
    /// holds, which of four tests fail: what the real tests would do.
    #[derive(Default)]
    struct Pretend {
        /// What was asked of it, in order: `compile` or `test`, and the
        /// packages.
        asked: Vec<String>,
        /// A test that fails whatever the code is.
        always_failing: Option<&'static str>,
        /// A test that fails in a run of every test and passes run alone,
        /// unless `flaky_fails_alone`: a flake.
        flaky: Option<&'static str>,
        flaky_fails_alone: bool,
        /// The run of the flake alone stalls.
        flaky_alone_stalls: bool,
        /// How many test runs of a broken tree fail without a verdict, as
        /// a run does when the machine gets in its way.
        runs_to_lose: usize,
        /// How many test runs, of any tree, stall: their timeouts ended
        /// together.
        runs_to_stall: usize,
        /// How many runs with nothing broken stall, counted across every
        /// job, whichever job runs them.
        baselines_to_stall: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
        /// How many runs with nothing broken this runner made.
        baselines: usize,
        /// Where it says it kept the folders of a run with nothing broken
        /// that failed.
        keeps: Option<PathBuf>,
        /// How many times it was told to keep a run's report, the run with
        /// nothing broken having failed for good.
        reports_kept: usize,
    }

    impl Pretend {
        fn library(tree: &Path) -> String {
            fs::read_to_string(tree.join("crates/demo/src/lib.rs")).unwrap()
        }
    }

    impl Runner for Pretend {
        fn compiles(
            &mut self,
            tree: &Path,
            packages: &[String],
        ) -> Result<std::result::Result<(), String>> {
            self.asked.push(format!("compile {}", packages.join(",")));
            Ok(if Self::library(tree).contains("does not compile") {
                Err("error[E0425]: cannot find value".to_owned())
            } else {
                Ok(())
            })
        }

        fn test(&mut self, tree: &Path, packages: &[String]) -> Result<Tested> {
            self.asked.push(format!("test {}", packages.join(",")));
            let library = Self::library(tree);
            if library.contains("does not compile") {
                return Ok(Tested::DoesNotCompile("error[E0425]".to_owned()));
            }
            if library.contains("breaks the run") {
                return Ok(Tested::Broken("no report".to_owned()));
            }
            if library == LIB {
                self.baselines += 1;
            }
            let shared_stall = library == LIB
                && self.baselines_to_stall.as_ref().is_some_and(|left| {
                    left.try_update(
                        std::sync::atomic::Ordering::SeqCst,
                        std::sync::atomic::Ordering::SeqCst,
                        |left| left.checked_sub(1),
                    )
                    .is_ok()
                });
            if shared_stall {
                return Ok(Tested::Stalled(
                    "STALL: 3 tests timed out within 90 ms of each other".to_owned(),
                ));
            }
            if self.runs_to_stall > 0 {
                self.runs_to_stall -= 1;
                return Ok(Tested::Stalled(
                    "STALL: 3 tests timed out within 90 ms of each other".to_owned(),
                ));
            }
            if library != LIB && self.runs_to_lose > 0 {
                self.runs_to_lose -= 1;
                return Ok(Tested::Broken("the disk was full".to_owned()));
            }
            let case = |name: &str, failed: bool| TestCase {
                binary: "demo".to_owned(),
                name: name.to_owned(),
                seconds: 0.01,
                failed: failed || self.always_failing == Some(name) || self.flaky == Some(name),
                retried: false,
                repeat: None,
                start: None,
            };
            Ok(Tested::Ran(vec![
                case(
                    "tests::at_the_budget_is_not_over",
                    !library.contains("seconds > budget"),
                ),
                case(
                    "tests::the_line_is_one_and_a_half",
                    !library.contains("1.5 * budget"),
                ),
                case("tests::far_over_is_over", !library.contains("1.5 * budget")),
                case("tests::unrelated", false),
            ]))
        }

        fn kept(&self) -> Option<PathBuf> {
            self.keeps.clone()
        }

        fn keep_failed_baseline(&mut self) {
            self.reports_kept += 1;
        }

        fn test_only(&mut self, _tree: &Path, packages: &[String], filter: &str) -> Result<Tested> {
            self.asked
                .push(format!("test only {} {filter}", packages.join(",")));
            if self.flaky_alone_stalls {
                return Ok(Tested::Stalled(
                    "STALL: 3 tests timed out within 90 ms of each other".to_owned(),
                ));
            }
            Ok(Tested::Ran(
                self.flaky
                    .iter()
                    .map(|name| TestCase {
                        binary: "demo".to_owned(),
                        name: (*name).to_owned(),
                        seconds: 0.01,
                        failed: self.flaky_fails_alone,
                        retried: false,
                        repeat: None,
                        start: None,
                    })
                    .collect(),
            ))
        }
    }

    /// The options of a run whose known flake is `name` of `demo`.
    fn with_flake(name: &str) -> Options {
        Options {
            pause: Some(|_| {}),
            flaky: vec![crate::flaky::Listed {
                test: crate::stall::rerun::Test {
                    binary: "demo".to_owned(),
                    name: name.to_owned(),
                },
                item: "a-flaky-demo".to_owned(),
            }],
            ..Options::default()
        }
    }

    /// Runs `list` with nothing but `runner`, under `options`: what it came
    /// to and what it said.
    fn run_with(
        run: &Run,
        list: &[Break],
        options: &Options,
        runner: &mut Pretend,
    ) -> (Result<Finished>, String) {
        let mut said = String::new();
        let finished = drive(
            &run.root,
            &run.scratch,
            list,
            options,
            runner,
            &mut || false,
            &mut |line| {
                said.push_str(line);
                said.push('\n');
            },
        );
        (finished, said)
    }

    #[test]
    fn a_known_flake_that_fails_with_nothing_broken_is_run_again_once_and_the_run_goes_on() {
        let run = Run::new("flake-passes");
        let list = breaks("demo", LIST);
        let mut runner = Pretend {
            flaky: Some("tests::unrelated"),
            ..Pretend::default()
        };
        let (finished, said) = run_with(&run, &list, &with_flake("tests::unrelated"), &mut runner);
        assert!(finished.is_ok(), "{said}");
        assert!(
            said.contains(
                "demo tests::unrelated failed, and is a known flake: \
                 docs/outstanding/a-flaky-demo.md"
            ),
            "{said}"
        );
        assert!(
            said.contains("demo tests::unrelated passed when run again"),
            "{said}"
        );
        assert!(
            said.contains("4 tests pass, 1 of them a known flake on its second run"),
            "{said}"
        );
        // Its report is not kept: the run did not fail in the end.
        assert_eq!(runner.reports_kept, 0);
        assert_eq!(
            runner
                .asked
                .iter()
                .filter(|asked| asked.starts_with("test only"))
                .collect::<Vec<_>>(),
            ["test only demo (binary_id(=demo) and test(=tests::unrelated))"]
        );
    }

    #[test]
    fn a_known_flake_that_fails_again_or_beside_another_failure_stops_the_run() {
        let list = breaks("demo", LIST);
        // It fails when run again.
        let run = Run::new("flake-again");
        let mut runner = Pretend {
            flaky: Some("tests::unrelated"),
            flaky_fails_alone: true,
            ..Pretend::default()
        };
        let (finished, said) = run_with(&run, &list, &with_flake("tests::unrelated"), &mut runner);
        let error = finished.unwrap_err();
        assert!(error.contains("fail with nothing broken"), "{error}");
        assert!(said.contains("FAILED AGAIN"), "{said}");
        assert_eq!(
            runner.reports_kept, 1,
            "the report of a run that failed for good is kept"
        );

        // Another test failed beside it: nothing is run again.
        let run = Run::new("flake-beside");
        let mut runner = Pretend {
            flaky: Some("tests::unrelated"),
            always_failing: Some("tests::far_over_is_over"),
            ..Pretend::default()
        };
        let (finished, said) = run_with(&run, &list, &with_flake("tests::unrelated"), &mut runner);
        assert!(finished.is_err());
        assert!(
            said.contains("Not run again: 1 other test(s) failed"),
            "{said}"
        );
        assert!(
            !runner
                .asked
                .iter()
                .any(|asked| asked.starts_with("test only"))
        );

        // Its second run stalls: no verdict, so it counts as failed.
        let run = Run::new("flake-stalls");
        let mut runner = Pretend {
            flaky: Some("tests::unrelated"),
            flaky_alone_stalls: true,
            ..Pretend::default()
        };
        let (finished, said) = run_with(&run, &list, &with_flake("tests::unrelated"), &mut runner);
        assert!(finished.unwrap_err().contains("fail with nothing broken"));
        assert!(
            said.contains("ended with no verdict, so they count as failed"),
            "{said}"
        );

        // Not listed: never run again.
        let run = Run::new("flake-unlisted");
        let mut runner = Pretend {
            flaky: Some("tests::unrelated"),
            ..Pretend::default()
        };
        let (finished, said) = run_with(&run, &list, &with_flake("tests::other"), &mut runner);
        assert!(finished.is_err());
        assert!(!said.contains("known flake"), "{said}");
        assert!(
            !runner
                .asked
                .iter()
                .any(|asked| asked.starts_with("test only"))
        );
    }

    struct Run {
        root: PathBuf,
        scratch: PathBuf,
        runner: Pretend,
        said: String,
        /// The breaks set apart as not judged here, for the report.
        not_judged: usize,
    }

    impl Drop for Run {
        fn drop(&mut self) {
            // What a failed test left is the evidence, and the next run of
            // the test removes it.
            if !std::thread::panicking() {
                let _ = fs::remove_dir_all(&self.root);
                let _ = fs::remove_dir_all(&self.scratch);
            }
        }
    }

    impl Run {
        fn new(test: &str) -> Self {
            let root = tree(
                test,
                &[
                    ("crates/demo/Cargo.toml", "[package]\nname = \"demo\"\n"),
                    ("crates/demo/src/lib.rs", LIB),
                    ("README.md", "A demo.\n"),
                ],
            );
            let scratch = root.with_extension("scratch");
            if scratch.exists() {
                fs::remove_dir_all(&scratch).unwrap();
            }
            fs::create_dir_all(&scratch).unwrap();
            Self {
                scratch,
                root,
                runner: Pretend::default(),
                said: String::new(),
                not_judged: 0,
            }
        }

        /// Runs the breaks, with time for `pieces` pieces of work.
        fn go_for(&mut self, list: &[Break], pieces: usize) -> Result<Finished> {
            let mut started = 0;
            let options = Options {
                again: false,
                compile_check: true,
                pause: Some(|_| {}),
                flaky: Vec::new(),
                not_judged: self.not_judged,
            };
            drive(
                &self.root,
                &self.scratch,
                list,
                &options,
                &mut self.runner,
                &mut || {
                    started += 1;
                    started > pieces
                },
                &mut |line| {
                    self.said.push_str(line);
                    self.said.push('\n');
                },
            )
        }

        fn go(&mut self, list: &[Break]) -> Result<Finished> {
            self.go_for(list, usize::MAX)
        }

        fn copy_of_the_library(&self) -> String {
            fs::read_to_string(self.scratch.join("tree/crates/demo/src/lib.rs")).unwrap()
        }
    }

    #[test]
    fn cargo_is_started_in_the_copy_with_its_own_build_directory_and_none_of_the_callers_test_settings()
     {
        let scratch = Path::new("scratch");
        let runner = CargoRunner::new(scratch, 0);
        let command = runner.command(&scratch.join("tree"), &["check".to_owned()]);
        let variable = |name: &str| {
            command
                .get_envs()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()))
        };

        assert_eq!(
            command.get_current_dir(),
            Some(scratch.join("tree").as_path())
        );
        assert_eq!(
            variable("CARGO_TARGET_DIR"),
            Some(Some(scratch.join("target").to_string_lossy().into_owned()))
        );
        for removed in [
            "CARGO_BUILD_TARGET_DIR",
            "CINERIS_TEST_SEED",
            "CINERIS_PROPERTY_SCALE",
            "CINERIS_UPDATE_GENERATED",
            "CINERIS_UPDATE_SNAPSHOTS",
        ] {
            assert_eq!(variable(removed), Some(None), "{removed}");
        }
        // Whatever the caller asked for, a log with no colour in it.
        assert_eq!(variable("CARGO_TERM_COLOR"), Some(Some("never".to_owned())));
    }

    #[test]
    fn each_job_has_a_build_directory_and_a_log_of_its_own() {
        let scratch = Path::new("scratch");
        let first = CargoRunner::new(scratch, 0);
        assert_eq!(first.target, scratch.join("target"));
        assert_eq!(first.log, scratch.join("last.log"));
        let third = CargoRunner::new(scratch, 2);
        assert_eq!(third.target, scratch.join("target-3"));
        assert_eq!(third.log, scratch.join("last-3.log"));
        assert_eq!(super::jobs::copy(scratch, 2), scratch.join("tree-3"));
    }

    #[test]
    fn no_two_jobs_give_their_tests_one_scratch_base() {
        // The variable is the test kit's.
        assert_eq!(super::TESTS_BASE, cineris_testkit::scratch::BASE);
        let scratch = Path::new("checkout/target/mutate");
        let target = |job| scratch.join(super::jobs::numbered("target", job));
        let bases = |callers: Option<&str>| -> Vec<TestsBase> {
            (0..3)
                .map(|job| super::tests_base(callers.map(OsStr::new), scratch, &target(job), job))
                .collect()
        };
        let job = |parent: &Path, n: usize| parent.join(format!("job-{n}"));

        // Under the caller's, set once for the whole command to put the
        // tests on another disk: a folder for each job, in a folder named
        // for the command, so that nothing of the caller's is taken for one.
        let callers = if cfg!(windows) { r"D:\fast" } else { "/fast" };
        let name = super::command_folder(scratch);
        let named = Path::new(callers).join(&name);
        let expected: Vec<TestsBase> = (1..=3)
            .map(|n| TestsBase {
                dir: job(&named, n),
                named: Some(named.clone()),
            })
            .collect();
        assert_eq!(bases(Some(callers)), expected);

        // The command's folder is the same for every run of one command's
        // copies, and another for another checkout's.
        assert!(
            name.strip_prefix("cineris-mutate-").is_some_and(
                |hash| hash.len() == 8 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            ),
            "{name}"
        );
        assert_eq!(super::command_folder(scratch), name);
        assert_ne!(
            super::command_folder(Path::new("another/target/mutate")),
            name
        );

        // A relative one is made absolute, so that the folder the tests are
        // given is the one made and removed.
        let relative = &bases(Some("relative"))[1].dir;
        assert!(relative.is_absolute(), "{}", relative.display());
        assert!(
            relative.ends_with(Path::new("relative").join(&name).join("job-2")),
            "{}",
            relative.display()
        );

        // Without it, or with it empty (the test kit's reading), under each
        // job's own build directory, where the tests would have put them.
        for unset in [None, Some("")] {
            let expected: Vec<TestsBase> = (0..3)
                .map(|n| TestsBase {
                    dir: job(&target(n).join("tmp"), n + 1),
                    named: None,
                })
                .collect();
            assert_eq!(bases(unset), expected, "{unset:?}");
        }
    }

    #[test]
    fn each_jobs_cargo_is_given_the_jobs_own_scratch_base_for_its_tests() {
        let scratch = Path::new("scratch");
        let callers = std::env::var_os(super::TESTS_BASE);
        let mut given = Vec::new();
        for job in [0, 2] {
            let runner = CargoRunner::new(scratch, job);
            let command = runner.command(&super::jobs::copy(scratch, job), &["test".to_owned()]);
            let variable = command
                .get_envs()
                .find(|(key, _)| *key == super::TESTS_BASE)
                .and_then(|(_, value)| value.map(Path::new));
            assert_eq!(variable, Some(runner.tests.dir.as_path()), "job {job}");
            assert_eq!(
                runner.tests,
                super::tests_base(callers.as_deref(), scratch, &runner.target, job)
            );
            given.push(runner.tests.dir);
        }
        assert_ne!(given[0], given[1]);
    }

    /// A job's base in a folder named for the command, beside a `job-1` of
    /// the caller's own.
    fn named_base(test: &str) -> (PathBuf, TestsBase) {
        let root = tree(test, &[("job-1/the-callers.txt", "not a job's")]);
        let named = root.join("cineris-mutate-0123abcd");
        let base = TestsBase {
            dir: named.join("job-1"),
            named: Some(named),
        };
        (root, base)
    }

    #[test]
    fn the_tests_scratch_base_is_made_empty_before_a_run_and_removed_after_it() {
        let (root, base) = named_base("tests-base");
        let named = base.named.clone().unwrap();

        assert_eq!(base.make(), Ok(None));
        assert!(base.dir.is_dir(), "the base is made before the run");
        // What a test that failed leaves, read-only as some tests' files
        // are.
        let left = base.dir.join("cineris-demo-it/a_test/left.txt");
        fs::create_dir_all(left.parent().unwrap()).unwrap();
        fs::write(&left, "left").unwrap();
        let mut permissions = fs::metadata(&left).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&left, permissions).unwrap();
        assert_eq!(base.remove(), None);
        assert!(!base.dir.exists(), "the base is removed after the run");
        // The command's folder stays while the command runs, though no
        // job's folder is in it: another job may be making its own there.
        assert!(named.is_dir(), "the command's folder is left");

        // What a run that was killed left, or a run that was kept, is the
        // command's by its name, and is emptied before the next run.
        let killed = base.dir.join("cineris-demo-it/killed/left.txt");
        fs::create_dir_all(killed.parent().unwrap()).unwrap();
        fs::write(&killed, "left").unwrap();
        assert_eq!(base.make(), Ok(None));
        assert_eq!(
            fs::read_dir(&base.dir).unwrap().count(),
            0,
            "what was left is gone before the run"
        );

        // Another job's folder is left.
        let other = named.join("job-2");
        fs::create_dir_all(&other).unwrap();
        assert_eq!(base.remove(), None);
        assert!(!base.dir.exists());
        assert!(other.is_dir(), "another job's folder is left");

        // The command removes its folder once its jobs are done, and only
        // when nothing is left in it.
        drop(super::RemovedWhenDone(vec![named.clone()]));
        assert!(other.is_dir() && named.is_dir());
        fs::remove_dir(&other).unwrap();
        drop(super::RemovedWhenDone(vec![named.clone()]));
        assert!(!named.exists());

        // The caller's own `job-1` was never touched.
        assert_eq!(
            fs::read_to_string(root.join("job-1/the-callers.txt")).unwrap(),
            "not a job's"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn one_case(failed: bool) -> TestCase {
        TestCase {
            binary: "demo".to_owned(),
            name: "tests::t".to_owned(),
            seconds: 0.01,
            failed,
            retried: false,
            repeat: None,
            start: None,
        }
    }

    #[test]
    fn only_a_failed_run_with_nothing_broken_keeps_its_tests_folders() {
        let passed = Ok(Tested::Ran(vec![one_case(false)]));
        let failed = Ok(Tested::Ran(vec![one_case(false), one_case(true)]));
        let broken = Ok(Tested::Broken("no report".to_owned()));
        let stalled = Ok(Tested::Stalled("STALL".to_owned()));
        let not_built = Ok(Tested::DoesNotCompile("error[E0425]".to_owned()));
        let error: Result<Tested> = Err("could not run cargo".to_owned());

        // With nothing broken, what failed is for whoever looks.
        assert!(super::keeps(true, &failed));
        assert!(super::keeps(true, &broken));
        assert!(super::keeps(true, &error));
        assert!(!super::keeps(true, &passed));
        // A stall is run again, and a tree that does not build ran nothing.
        assert!(!super::keeps(true, &stalled));
        assert!(!super::keeps(true, &not_built));
        // A break's tests are meant to fail.
        for tested in [&passed, &failed, &broken, &error] {
            assert!(!super::keeps(false, tested), "{tested:?}");
        }
    }

    /// The real runner of job 0, its scratch base the one given.
    fn runner_with(scratch: &Path, base: &TestsBase) -> CargoRunner {
        fs::create_dir_all(scratch).unwrap();
        let mut runner = CargoRunner::new(scratch, 0);
        runner.tests = base.clone();
        runner
    }

    #[test]
    fn a_runner_keeps_a_failed_baselines_folders_removes_a_breaks_and_notes_what_it_could_not() {
        let (root, base) = named_base("after-run");
        let scratch = root.join("scratch");
        let mut runner = runner_with(&scratch, &base);
        let named = base.named.clone().unwrap();
        let failed = Ok(Tested::Ran(vec![one_case(true)]));

        // With nothing broken, a failure's folders are moved aside, and the
        // runner says where.
        base.make().unwrap();
        runner.after_run(true, &failed, None);
        let kept = named.join("job-1.kept");
        assert!(kept.is_dir(), "kept");
        assert!(!base.dir.exists(), "moved aside");
        assert_eq!(runner.kept(), Some(kept.clone()));

        // A break's run that failed: removed, and nothing is kept. The
        // command's folder stays while a kept folder is in it.
        base.make().unwrap();
        runner.after_run(false, &failed, None);
        assert!(!base.dir.exists(), "removed");
        assert_eq!(runner.kept(), None);
        assert!(kept.is_dir() && named.is_dir());

        // What could not be emptied or removed is noted in a file nothing
        // writes over, and never in the job's log, which the next call of
        // cargo writes anew. A file where the folder is cannot be removed
        // as one.
        fs::write(&runner.log, "what cargo printed\n").unwrap();
        fs::write(&base.dir, "not a folder").unwrap();
        runner.after_run(
            false,
            &failed,
            Some("The tests' scratch folder was not emptied first: why".to_owned()),
        );
        let notes = fs::read_to_string(scratch.join("logs/scratch-folders.log")).unwrap();
        assert!(
            notes.contains("The tests' scratch folder was not emptied first: why\n"),
            "{notes}"
        );
        assert!(
            notes.contains(&format!(
                "The tests' scratch folder was left: could not remove {}: ",
                base.dir.display()
            )),
            "{notes}"
        );
        assert_eq!(
            fs::read_to_string(&runner.log).unwrap(),
            "what cargo printed\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_kept_folder_outlasts_the_jobs_next_runs_and_goes_with_the_next_command() {
        let (root, base) = named_base("kept-folder");
        let mut runner = runner_with(&root.join("scratch"), &base);
        let named = base.named.clone().unwrap();
        let run = |runner: &mut CargoRunner, unbroken: bool, failed: bool, what: &str| {
            runner
                .in_base(unbroken, |runner| {
                    fs::write(runner.tests.dir.join("what.txt"), what).unwrap();
                    Ok(Tested::Ran(vec![one_case(failed)]))
                })
                .unwrap();
        };
        let what = |folder: &Path| fs::read_to_string(folder.join("what.txt")).unwrap();

        // A run with nothing broken fails: its folder is moved aside.
        run(&mut runner, true, true, "the first failure");
        let first = runner.kept().unwrap();
        assert_eq!(first, named.join("job-1.kept"));
        // The job's next runs, a baseline that passes and a break's, start
        // in a new folder and leave the kept one alone.
        run(&mut runner, true, false, "a pass");
        assert_eq!(runner.kept(), None);
        run(&mut runner, false, true, "a break's");
        assert_eq!(what(&first), "the first failure");
        assert!(!base.dir.exists());
        // Another failure is kept beside it, never over it.
        run(&mut runner, true, true, "the second failure");
        let second = runner.kept().unwrap();
        assert_eq!(second, named.join("job-1.kept-2"));
        assert_eq!(what(&first), "the first failure");
        assert_eq!(what(&second), "the second failure");

        // The next command removes them, and leaves the command's folder
        // for its jobs. The caller's own `job-1` stays.
        runner.forget_kept();
        assert!(!first.exists() && !second.exists());
        assert!(named.is_dir());
        assert_eq!(runner.shared_folder(), Some(named.clone()));
        assert_eq!(
            fs::read_to_string(root.join("job-1/the-callers.txt")).unwrap(),
            "not a job's"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A runner with the real runner's scratch base, around tests that
    /// write which set of packages they are into it. With nothing broken
    /// the set `failing` fails, or cannot be run at all.
    struct Scratching {
        real: CargoRunner,
        failing: &'static str,
        cannot_run: bool,
    }

    impl Scratching {
        fn new(run: &Run, job: usize, failing: &'static str) -> Self {
            let mut real = CargoRunner::new(&run.scratch, job);
            let named = run.scratch.join("tests").join("cineris-mutate-test");
            real.tests = TestsBase {
                dir: named.join(format!("job-{}", job + 1)),
                named: Some(named),
            };
            Self {
                real,
                failing,
                cannot_run: false,
            }
        }

        fn run(&mut self, packages: &[String], unbroken: bool) -> Result<Tested> {
            let set = packages.join(",");
            let failing = unbroken && set == self.failing;
            let cannot_run = self.cannot_run;
            self.real.in_base(unbroken, |real| {
                fs::write(real.tests.dir.join("set.txt"), &set).unwrap();
                if failing && cannot_run {
                    return Err("nextest could not be started".to_owned());
                }
                Ok(Tested::Ran(vec![one_case(failing)]))
            })
        }
    }

    impl Runner for Scratching {
        fn compiles(&mut self, _: &Path, _: &[String]) -> Result<std::result::Result<(), String>> {
            Ok(Ok(()))
        }

        fn test(&mut self, _: &Path, packages: &[String]) -> Result<Tested> {
            self.run(packages, false)
        }

        fn test_unbroken(&mut self, _: &Path, packages: &[String]) -> Result<Tested> {
            self.run(packages, true)
        }

        fn kept(&self) -> Option<PathBuf> {
            self.real.kept()
        }

        fn forget_kept(&mut self) {
            self.real.forget_kept();
        }

        fn shared_folder(&self) -> Option<PathBuf> {
            self.real.shared_folder()
        }
    }

    fn scratching_options() -> Options {
        Options {
            again: false,
            compile_check: true,
            pause: Some(|_| {}),
            flaky: Vec::new(),
            not_judged: 0,
        }
    }

    /// The folder a run's message says it kept.
    fn kept_in(error: &str) -> PathBuf {
        error
            .split_once("What its tests left is kept in ")
            .and_then(|(_, rest)| rest.split_once("; the next run removes it."))
            .map(|(path, _)| PathBuf::from(path))
            .unwrap_or_else(|| panic!("no kept folder in: {error}"))
    }

    #[test]
    fn with_two_jobs_a_failed_baselines_folder_is_still_there_when_the_run_stops() {
        let run = Run::new("kept-with-jobs");
        let text: String = ["pa", "pb", "pc", "pd", "pe"]
            .iter()
            .map(|set| {
                format!(
                    "[break] in-{set}\nrule: r\nfile: crates/demo/src/lib.rs\nfind: seconds > \
                     budget\nreplace: seconds >= budget\npackages: {set}\n\n"
                )
            })
            .collect();
        let list = breaks("demo", &text);
        let go = |failing| {
            let mut first = Scratching::new(&run, 0, failing);
            let mut second = Scratching::new(&run, 1, failing);
            super::drive_jobs(
                &run.root,
                &run.scratch,
                &list,
                &scratching_options(),
                &mut [&mut first, &mut second],
                &mut || false,
                &mut |_| {},
            )
        };
        let named = run.scratch.join("tests").join("cineris-mutate-test");

        // Five sets of tests with nothing broken, one of which fails: the
        // job that ran it goes on to its next set before the run stops,
        // and what the failure left is still there.
        let error = go("pc").unwrap_err();
        assert!(
            error.contains("1 test(s) fail with nothing broken: demo tests::t"),
            "{error}"
        );
        let kept = kept_in(&error);
        assert_eq!(
            fs::read_to_string(kept.join("set.txt")).unwrap(),
            "pc",
            "{}",
            kept.display()
        );
        assert!(!named.join("job-1").exists() && !named.join("job-2").exists());

        // The next command removes it, once it holds the copies, and its
        // own folder once its jobs are done.
        go("none").unwrap();
        assert!(!kept.exists(), "{}", kept.display());
        assert!(!named.exists());
    }

    #[test]
    fn a_run_with_nothing_broken_that_cannot_be_run_says_where_its_folder_is_kept() {
        let run = Run::new("kept-error");
        let mut only = Scratching::new(&run, 0, "demo");
        only.cannot_run = true;

        let error = super::drive_jobs(
            &run.root,
            &run.scratch,
            &breaks("demo", LIST),
            &scratching_options(),
            &mut [&mut only],
            &mut || false,
            &mut |_| {},
        )
        .unwrap_err();

        assert!(error.starts_with("nextest could not be started"), "{error}");
        let kept = kept_in(&error);
        assert_eq!(fs::read_to_string(kept.join("set.txt")).unwrap(), "demo");
    }

    #[test]
    fn the_compilers_errors_are_picked_out_of_cargos_output() {
        let short = "    Checking demo v0.0.0 (/somewhere/crates/demo)
crates/demo/src/lib.rs:16:20: error: expected one of `!` or `.`, found `the`
crates/demo/src/lib.rs:20:1: error[E0425]: cannot find value `x` in this scope
error: could not compile `demo` (lib test) due to 2 previous errors
";
        assert_eq!(
            super::errors_of(short),
            "crates/demo/src/lib.rs:16:20: error: expected one of `!` or `.`, found `the` | \
             crates/demo/src/lib.rs:20:1: error[E0425]: cannot find value `x` in this scope"
        );
        assert_eq!(
            super::errors_of("error[E0308]: mismatched types\n  --> src/lib.rs:1:1\n"),
            "error[E0308]: mismatched types"
        );
        // With no error to quote, the end of what cargo said.
        assert_eq!(
            super::errors_of("one\ntwo\nthree\nfour\nfive\nsix\n"),
            "two | three | four | five | six"
        );
    }

    /// The nightly run of 2026-11-14 (issue #40): CI sets
    /// `CARGO_TERM_COLOR=always`, every `error` came wrapped in escape
    /// sequences, none was found, and the message was cargo's last lines,
    /// `Checking demo …` first. This is that run's output, as it was.
    #[test]
    fn coloured_output_still_gives_the_compilers_errors_and_never_cargos_progress() {
        let coloured = "\u{1b}[1m\u{1b}[92m    Checking\u{1b}[0m demo v0.0.0 (/runner/tree/crates/demo)\n\
            crates/demo/src/lib.rs:16:20: \u{1b}[1m\u{1b}[91merror\u{1b}[0m: expected one of `!`, `.`, \
            or an operator, found `the`: expected one of 8 possible tokens\n\
            \u{1b}[1m\u{1b}[91merror\u{1b}[0m: could not compile `demo` (lib test) due to 1 previous error\n";
        assert_eq!(
            super::errors_of(coloured),
            "crates/demo/src/lib.rs:16:20: error: expected one of `!`, `.`, or an operator, \
             found `the`: expected one of 8 possible tokens"
        );
        // No error to quote: the last lines, without cargo's progress.
        let progress = "\u{1b}[1m\u{1b}[92m   Compiling\u{1b}[0m demo v0.0.0 (/tree)\n\
            linker `cc` not found\n\
            \u{1b}[1m\u{1b}[92m    Finished\u{1b}[0m `test` profile [unoptimized] target(s) in 0.1s\n\
            note: something else\n";
        assert_eq!(
            super::errors_of(progress),
            "linker `cc` not found | note: something else"
        );
        assert_eq!(
            super::without_escapes("a\u{1b}[1;31mb\u{1b}[0mc\u{1b}=d"),
            "abcd"
        );
    }

    /// Runs `list` with `jobs` runners that pretend, and time for
    /// `pieces` pieces of work. Returns what each runner was asked.
    fn go_with_jobs(
        run: &mut Run,
        list: &[Break],
        jobs: usize,
        pieces: usize,
    ) -> (Result<Finished>, Vec<Vec<String>>) {
        let mut pretenders: Vec<Pretend> = (0..jobs).map(|_| Pretend::default()).collect();
        let mut runners: Vec<&mut dyn Runner> = pretenders
            .iter_mut()
            .map(|runner| runner as &mut dyn Runner)
            .collect();
        let mut asked_for_time = 0;
        let finished = super::drive_jobs(
            &run.root,
            &run.scratch,
            list,
            &Options {
                again: false,
                compile_check: true,
                pause: Some(|_| {}),
                flaky: Vec::new(),
                not_judged: 0,
            },
            &mut runners,
            &mut || {
                asked_for_time += 1;
                asked_for_time > pieces
            },
            &mut |line| {
                run.said.push_str(line);
                run.said.push('\n');
            },
        );
        drop(runners);
        (
            finished,
            pretenders.into_iter().map(|runner| runner.asked).collect(),
        )
    }

    #[test]
    fn three_jobs_judge_the_breaks_as_one_does() {
        let mut run = Run::new("jobs");
        let list = breaks("demo", LIST);

        let (finished, asked) = go_with_jobs(&mut run, &list, 3, usize::MAX);

        assert_eq!(finished.unwrap(), Finished::Complete { flagged: 1 });
        for line in [
            "[1/3] demo/over-is-strict  caught by 1 test(s): demo tests::at_the_budget_is_not_over",
            "[2/3] demo/far-over-factor  caught by 2 test(s): demo tests::far_over_is_over, demo \
             tests::the_line_is_one_and_a_half",
            "[3/3] demo/label-unseen  NOT CAUGHT",
            "3 break(s): 2 did what the list expects, 1 flagged.",
        ] {
            assert!(run.said.contains(line), "{line}\n{}", run.said);
        }
        // Every piece of work was done once, by one job or another: the
        // tests with nothing broken, three compiles and three runs.
        let mut all: Vec<&String> = asked.iter().flatten().collect();
        all.sort();
        assert_eq!(
            all,
            [
                "compile demo",
                "compile demo",
                "compile demo",
                "test demo",
                "test demo",
                "test demo",
                "test demo"
            ]
        );
        // Each job had a copy of its own, and every copy is back as the
        // tree is: no break is left in one.
        for copy in ["tree", "tree-2", "tree-3"] {
            let library = run.scratch.join(copy).join("crates/demo/src/lib.rs");
            assert_eq!(fs::read_to_string(&library).unwrap(), LIB, "{copy}");
        }

        // What three jobs learnt, one job knows: nothing is run again.
        let mut again = Pretend::default();
        let finished = drive(
            &run.root,
            &run.scratch,
            &list,
            &Options {
                again: false,
                compile_check: true,
                pause: Some(|_| {}),
                flaky: Vec::new(),
                not_judged: 0,
            },
            &mut again,
            &mut || false,
            &mut |_| {},
        );
        assert_eq!(finished.unwrap(), Finished::Complete { flagged: 1 });
        assert_eq!(again.asked, Vec::<String>::new());
    }

    #[test]
    fn jobs_start_nothing_once_the_time_is_up_and_the_next_run_carries_on() {
        let mut run = Run::new("jobs-time");
        let list = breaks("demo", LIST);

        // Time for nothing at all.
        let (finished, asked) = go_with_jobs(&mut run, &list, 2, 0);
        assert_eq!(finished.unwrap(), Finished::Unfinished { left: 7 });
        assert!(asked.iter().all(Vec::is_empty), "{asked:?}");

        // Then all the time there is: the run finishes the work.
        let (finished, _) = go_with_jobs(&mut run, &list, 2, usize::MAX);
        assert_eq!(finished.unwrap(), Finished::Complete { flagged: 1 });
    }

    #[test]
    fn a_job_that_finds_a_failing_test_with_nothing_broken_stops_the_run() {
        let mut run = Run::new("jobs-failing");
        let list = breaks("demo", LIST);
        let mut first = Pretend {
            always_failing: Some("tests::unrelated"),
            ..Pretend::default()
        };
        let mut second = Pretend {
            always_failing: Some("tests::unrelated"),
            ..Pretend::default()
        };
        let mut runners: Vec<&mut dyn Runner> = vec![&mut first, &mut second];
        let error = super::drive_jobs(
            &run.root,
            &run.scratch,
            &list,
            &Options::default(),
            &mut runners,
            &mut || false,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(error.contains("fail with nothing broken"), "{error}");
        drop(runners);
        let breaks_run = first.asked.len() + second.asked.len();
        assert_eq!(breaks_run, 1, "only the tests with nothing broken ran");
        run.said.clear();
    }

    #[test]
    fn breaks_that_are_caught_pass_and_the_one_no_test_sees_is_flagged() {
        let mut run = Run::new("caught");
        let list = breaks("demo", LIST);

        let finished = run.go(&list).unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 1 });
        assert!(
            run.said.contains(
                "[1/3] demo/over-is-strict  caught by 1 test(s): demo \
                 tests::at_the_budget_is_not_over"
            ),
            "{}",
            run.said
        );
        assert!(
            run.said.contains(
                "[2/3] demo/far-over-factor  caught by 2 test(s): demo \
                 tests::far_over_is_over, demo tests::the_line_is_one_and_a_half"
            ),
            "{}",
            run.said
        );
        assert!(
            run.said.contains("[3/3] demo/label-unseen  NOT CAUGHT"),
            "{}",
            run.said
        );
        assert!(
            run.said
                .contains("3 break(s): 2 did what the list expects, 1 flagged."),
            "{}",
            run.said
        );
        assert!(
            run.said.contains(
                "NOT CAUGHT: demo/label-unseen  (mutations/demo.breaks:19)\n  rule: The label \
                 of a tier inside its budget."
            ),
            "{}",
            run.said
        );
    }

    /// A break its list says is caught, which nothing catches now, may have
    /// been made unable to fail by a second guard in the code: the message
    /// says so, and what to do.
    #[test]
    fn a_break_with_tests_named_that_nothing_catches_points_at_a_second_guard() {
        let named = list::parse(
            "mutations/demo.breaks",
            "[break] b\nrule: r\nfile: f.rs\nfind: x\nreplace: y\ncaught-by:\n    t::one\n",
        )
        .unwrap()
        .remove(0);
        let unnamed = list::parse(
            "mutations/demo.breaks",
            "[break] b\nrule: r\nfile: f.rs\nfind: x\nreplace: y\n",
        )
        .unwrap()
        .remove(0);
        let nothing = Outcome::Ran {
            failed: Vec::new(),
            seconds: 1.0,
        };
        let tests = ["demo t::one".to_owned()];
        let Verdict::Flagged(label, advice) = super::judge(&named, &nothing, &tests) else {
            panic!("not flagged");
        };
        assert_eq!(label, "NOT CAUGHT");
        assert!(
            advice.contains("though its list names `t::one`"),
            "{advice}"
        );
        assert!(advice.contains("another guard in the code"), "{advice}");
        let Verdict::Flagged(_, advice) = super::judge(&unnamed, &nothing, &tests) else {
            panic!("not flagged");
        };
        assert!(!advice.contains("another guard"), "{advice}");
    }

    #[test]
    fn the_work_is_done_in_this_order_and_each_break_is_compiled_before_any_is_run() {
        let mut run = Run::new("order");

        run.go(&breaks("demo", LIST)).unwrap();

        assert_eq!(
            run.runner.asked,
            [
                "test demo",
                "compile demo",
                "compile demo",
                "compile demo",
                "test demo",
                "test demo",
                "test demo"
            ]
        );
    }

    #[test]
    fn the_tree_is_only_read_and_the_copy_is_put_back_after_every_break() {
        let mut run = Run::new("untouched");
        let before = fs::metadata(run.root.join("crates/demo/src/lib.rs"))
            .unwrap()
            .modified()
            .unwrap();

        run.go(&breaks("demo", LIST)).unwrap();

        let library = run.root.join("crates/demo/src/lib.rs");
        assert_eq!(fs::read_to_string(&library).unwrap(), LIB);
        assert_eq!(fs::metadata(&library).unwrap().modified().unwrap(), before);
        assert_eq!(run.copy_of_the_library(), LIB);
        // Nothing of the run is in the tree.
        let mut entries: Vec<String> = fs::read_dir(&run.root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        entries.sort();
        assert_eq!(entries, ["README.md", "crates"]);
    }

    #[test]
    fn a_run_out_of_time_carries_on_where_it_stopped() {
        let mut run = Run::new("resume");
        let list = breaks("demo", LIST);

        // Time for the tests with nothing broken, three compiles and one
        // break.
        let first = run.go_for(&list, 5).unwrap();

        assert_eq!(first, Finished::Unfinished { left: 2 });
        assert!(
            run.said.contains("Out of time with 2 piece(s)"),
            "{}",
            run.said
        );
        assert_eq!(run.runner.asked.len(), 5);

        let second = run.go(&list).unwrap();

        assert_eq!(second, Finished::Complete { flagged: 1 });
        // Two more pieces of work, and none of the first five again.
        assert_eq!(run.runner.asked.len(), 7);
        assert_eq!(run.runner.asked[5..], ["test demo", "test demo"]);
        assert!(
            run.said.contains("[2/3] demo/far-over-factor"),
            "{}",
            run.said
        );

        // A third run has nothing to do, and says the same.
        let third = run.go(&list).unwrap();
        assert_eq!(third, Finished::Complete { flagged: 1 });
        assert_eq!(run.runner.asked.len(), 7);
    }

    #[test]
    fn with_no_time_at_all_nothing_is_run() {
        let mut run = Run::new("no-time");

        let finished = run.go_for(&breaks("demo", LIST), 0).unwrap();

        assert_eq!(finished, Finished::Unfinished { left: 7 });
        assert_eq!(run.runner.asked, [] as [&str; 0]);
    }

    #[test]
    fn a_result_cut_short_by_a_kill_is_run_again_and_the_rest_are_kept() {
        let mut run = Run::new("torn");
        let list = breaks("demo", LIST);
        run.go(&list).unwrap();
        let results = run.scratch.join("results.jsonl");
        let text = fs::read_to_string(&results).unwrap();
        // The last line is the last break's result. Cut it in the middle.
        let cut = text.trim_end().len() - 20;
        fs::write(&results, &text[..cut]).unwrap();
        run.runner.asked.clear();

        let finished = run.go(&list).unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 1 });
        assert_eq!(run.runner.asked, ["test demo"]);
    }

    #[test]
    fn a_break_left_in_the_copy_by_a_killed_run_is_undone_first() {
        let mut run = Run::new("left-over");
        let list = breaks("demo", LIST);
        run.go_for(&list, 1).unwrap();
        fs::write(
            run.scratch.join("tree/crates/demo/src/lib.rs"),
            LIB.replace("seconds > budget", "true"),
        )
        .unwrap();

        // With the break still there the tests "with nothing broken" would
        // fail, and every break after it would be judged against it.
        let finished = run.go(&list).unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 1 });
        assert_eq!(run.copy_of_the_library(), LIB);
    }

    #[test]
    fn a_change_to_the_code_runs_everything_again_and_a_change_to_a_list_only_what_changed() {
        let mut run = Run::new("keys");
        let list = breaks("demo", LIST);
        run.go(&list).unwrap();
        run.runner.asked.clear();

        // A new break, and a new rule for an old one: one compile and one
        // run, for the new break only.
        let longer = format!(
            "{}\n[break] another\nrule: r\nfile: crates/demo/src/lib.rs\nfind: \"over\"\nreplace: \"above\"\n",
            LIST.replace("A tier at its budget is not over it.", "Reworded.")
        );
        fs::create_dir_all(run.root.join("mutations")).unwrap();
        fs::write(run.root.join("mutations/demo.breaks"), &longer).unwrap();
        run.go(&breaks("demo", &longer)).unwrap();
        assert_eq!(run.runner.asked, ["compile demo", "test demo"]);
        run.runner.asked.clear();

        // The code changes: nothing known is about this code any more.
        fs::write(run.root.join("README.md"), "A demo, changed.\n").unwrap();
        run.go(&list).unwrap();
        assert_eq!(run.runner.asked.len(), 7);
    }

    #[test]
    fn asking_again_forgets_the_chosen_breaks_and_no_others() {
        let mut run = Run::new("again");
        let list = breaks("demo", LIST);
        run.go(&list).unwrap();
        run.runner.asked.clear();
        let options = Options {
            again: true,
            compile_check: true,
            pause: Some(|_| {}),
            flaky: Vec::new(),
            not_judged: 0,
        };

        drive(
            &run.root,
            &run.scratch,
            &list[1..2],
            &options,
            &mut run.runner,
            &mut || false,
            &mut |_| {},
        )
        .unwrap();

        // The tests with nothing broken are not forgotten: the code is the same.
        assert_eq!(run.runner.asked, ["compile demo", "test demo"]);
        run.runner.asked.clear();
        run.go(&list).unwrap();
        assert_eq!(run.runner.asked, [] as [&str; 0]);
    }

    #[test]
    fn a_break_that_does_not_compile_is_reported_before_any_break_is_run() {
        let mut run = Run::new("no-compile");
        let list = format!(
            "{LIST}\n[break] bad\nrule: r\nfile: crates/demo/src/lib.rs\nfind: \"over\"\nreplace: does not compile\n"
        );

        let finished = run.go_for(&breaks("demo", &list), 5).unwrap();

        // Out of time after the four compiles: no break has been run, and
        // the one that does not compile has been named.
        assert_eq!(finished, Finished::Unfinished { left: 3 });
        assert!(
            run.said
                .contains("does not compile: demo/bad: error[E0425]: cannot find value"),
            "{}",
            run.said
        );
        assert!(!run.said.contains("[1/4]"), "{}", run.said);

        let finished = run.go(&breaks("demo", &list)).unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 2 });
        assert!(
            run.said.contains("DOES NOT COMPILE: demo/bad"),
            "{}",
            run.said
        );
        // It was never run.
        let tests = run
            .runner
            .asked
            .iter()
            .filter(|asked| asked.starts_with("test"))
            .count();
        assert_eq!(tests, 4);
    }

    #[test]
    fn without_the_compile_check_a_break_that_does_not_compile_is_still_not_caught() {
        let mut run = Run::new("no-check");
        let list = breaks(
            "demo",
            "[break] bad\nrule: r\nfile: crates/demo/src/lib.rs\nfind: \"over\"\nreplace: does not compile\n",
        );
        let options = Options {
            again: false,
            compile_check: false,
            pause: Some(|_| {}),
            flaky: Vec::new(),
            not_judged: 0,
        };

        let finished = drive(
            &run.root,
            &run.scratch,
            &list,
            &options,
            &mut run.runner,
            &mut || false,
            &mut |line| run.said.push_str(line),
        )
        .unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 1 });
        assert!(run.said.contains("DOES NOT COMPILE"), "{}", run.said);
        assert_eq!(run.runner.asked, ["test demo", "test demo"]);

        // It has no verdict, so the next run tries it again.
        run.runner.asked.clear();
        drive(
            &run.root,
            &run.scratch,
            &list,
            &options,
            &mut run.runner,
            &mut || false,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(run.runner.asked, ["test demo"]);
    }

    #[test]
    fn a_run_that_names_no_failed_test_is_not_a_break_that_was_caught() {
        let mut run = Run::new("broken");
        let list = breaks(
            "demo",
            "[break] odd\nrule: r\nfile: crates/demo/src/lib.rs\nfind: \"over\"\nreplace: \"breaks the run\"\n",
        );

        let finished = run.go(&list).unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 1 });
        assert!(
            run.said.contains("COULD NOT BE JUDGED: demo/odd"),
            "{}",
            run.said
        );
    }

    #[test]
    fn a_run_that_failed_without_a_verdict_is_tried_again_the_next_time() {
        let mut run = Run::new("lost");
        run.runner.runs_to_lose = 1;
        let list = breaks("demo", LIST);

        // The first break's run is lost. It is flagged, not called caught
        // and not called survived.
        let first = run.go(&list).unwrap();
        assert_eq!(first, Finished::Complete { flagged: 2 });
        assert!(
            run.said
                .contains("COULD NOT BE JUDGED: demo/over-is-strict"),
            "{}",
            run.said
        );
        run.runner.asked.clear();
        run.said.clear();

        // The next run tries that one again, and only that one.
        let second = run.go(&list).unwrap();
        assert_eq!(second, Finished::Complete { flagged: 1 });
        assert_eq!(run.runner.asked, ["test demo"]);
        assert!(
            run.said
                .contains("[1/3] demo/over-is-strict  caught by 1 test(s)"),
            "{}",
            run.said
        );
        run.runner.asked.clear();
        run.go(&list).unwrap();
        assert_eq!(run.runner.asked, [] as [&str; 0]);
    }

    #[test]
    fn a_break_that_did_not_compile_is_compiled_again_the_next_time() {
        let mut run = Run::new("recompiled");
        let list = breaks(
            "demo",
            "[break] bad\nrule: r\nfile: crates/demo/src/lib.rs\nfind: \"over\"\nreplace: does not compile\n",
        );
        assert_eq!(run.go(&list).unwrap(), Finished::Complete { flagged: 1 });
        run.runner.asked.clear();

        assert_eq!(run.go(&list).unwrap(), Finished::Complete { flagged: 1 });

        assert_eq!(run.runner.asked, ["compile demo"]);
    }

    #[test]
    fn a_second_run_on_the_same_copy_is_refused_while_the_first_holds_it() {
        let mut run = Run::new("locked");
        let list = breaks("demo", LIST);
        let held = super::lock(&run.scratch, &mut |_| {}).unwrap();

        let error = run.go(&list).unwrap_err();

        assert!(
            error.contains("another `cargo xtask mutate` is running on the copy"),
            "{error}"
        );
        assert_eq!(run.runner.asked, [] as [&str; 0]);
        // Nothing of the copy was touched.
        assert!(!run.scratch.join("tree").exists());

        // A run that ends, or is killed, lets go.
        drop(held);
        assert_eq!(run.go(&list).unwrap(), Finished::Complete { flagged: 1 });
    }

    #[test]
    fn a_lock_a_forked_child_still_holds_for_a_moment_is_taken_when_it_lets_go() {
        let run = Run::new("lock-retry");
        let mut held = Some(super::lock(&run.scratch, &mut |_| {}).unwrap());
        let mut waited = Vec::new();

        // The holder lets go during the third wait, as a child that has
        // run its program does.
        let taken = super::lock(&run.scratch, &mut |time| {
            waited.push(time);
            if waited.len() == 3 {
                held = None;
            }
        });

        assert!(taken.is_ok(), "{:?}", taken.err());
        assert_eq!(waited, [crate::workspace::LOCK_EVERY; 3]);
        assert!(held.is_none());
    }

    #[test]
    fn a_lock_that_stays_held_is_refused_after_a_short_wait_that_took_no_time() {
        let run = Run::new("lock-refused");
        let _held = super::lock(&run.scratch, &mut |_| {}).unwrap();
        let mut waited = std::time::Duration::ZERO;

        let error = super::lock(&run.scratch, &mut |time| waited += time).unwrap_err();

        assert!(
            error.contains("another `cargo xtask mutate` is running"),
            "{error}"
        );
        // 20 tries, 10 ms apart, counted and not slept.
        assert_eq!(waited, std::time::Duration::from_millis(200));
    }

    #[test]
    fn a_file_that_is_already_the_same_is_not_written_again() {
        let mut run = Run::new("unwritten");
        let list = breaks("demo", LIST);
        run.go_for(&list, 0).unwrap();
        let tree = run.scratch.join("tree");
        let modified = |file: &str| fs::metadata(tree.join(file)).unwrap().modified().unwrap();
        let (readme, manifest) = (modified("README.md"), modified("crates/demo/Cargo.toml"));
        fs::write(run.root.join("README.md"), "A demo, changed.\n").unwrap();

        run.go_for(&list, 0).unwrap();

        // The file that changed is the tree's now. The one that did not
        // keeps its time, and with it everything built from it.
        assert_eq!(
            fs::read_to_string(run.scratch.join("tree/README.md")).unwrap(),
            "A demo, changed.\n"
        );
        assert_eq!(modified("crates/demo/Cargo.toml"), manifest);
        assert!(modified("README.md") >= readme);
    }

    #[test]
    fn a_break_that_is_dropped_without_being_put_back_is_put_back() {
        let run = Run::new("dropped");
        let list = breaks("demo", LIST);
        let copy = run.root.clone();

        let broken = super::Broken::make(&copy, &list[0]).unwrap();
        assert_ne!(
            fs::read_to_string(copy.join("crates/demo/src/lib.rs")).unwrap(),
            LIB
        );
        // As when an error or a panic ends the run between the two.
        drop(broken);

        assert_eq!(
            fs::read_to_string(copy.join("crates/demo/src/lib.rs")).unwrap(),
            LIB
        );
    }

    /// `go_with_jobs`, with `jobs` runners whose first `stalls` runs with
    /// nothing broken stall, whichever job runs them. Returns how many such
    /// runs each job made.
    fn go_with_stalling_jobs(
        run: &mut Run,
        list: &[Break],
        jobs: usize,
        stalls: usize,
    ) -> (Result<Finished>, Vec<usize>) {
        let left = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(stalls));
        let mut pretenders: Vec<Pretend> = (0..jobs)
            .map(|_| Pretend {
                baselines_to_stall: Some(std::sync::Arc::clone(&left)),
                ..Pretend::default()
            })
            .collect();
        let mut runners: Vec<&mut dyn Runner> = pretenders
            .iter_mut()
            .map(|runner| runner as &mut dyn Runner)
            .collect();
        let finished = super::drive_jobs(
            &run.root,
            &run.scratch,
            list,
            &Options {
                again: false,
                compile_check: false,
                pause: Some(|_| {}),
                flaky: Vec::new(),
                not_judged: 0,
            },
            &mut runners,
            &mut || false,
            &mut |line| {
                run.said.push_str(line);
                run.said.push('\n');
            },
        );
        drop(runners);
        (
            finished,
            pretenders.iter().map(|runner| runner.baselines).collect(),
        )
    }

    #[test]
    fn a_baseline_that_stalled_is_run_again_with_one_job_and_said_so() {
        let mut run = Run::new("stalled_baseline");
        let list = breaks("demo", LIST);
        // The one set of tests with nothing broken stalls on whichever job
        // takes it, and is run again by the first job, alone.
        let (finished, baselines) = go_with_stalling_jobs(&mut run, &list, 2, 1);
        assert!(
            run.said.contains(
                "1 set(s) of tests stalled with nothing broken, with 2 jobs at a time: running \
                 them again with one job."
            ),
            "{}",
            run.said
        );
        assert!(
            run.said.contains("STALL: 3 tests timed out"),
            "{}",
            run.said
        );
        assert!(run.said.contains("  4 tests pass."), "{}", run.said);
        // Judged as with nothing stalled: one break nothing catches.
        assert_eq!(finished, Ok(Finished::Complete { flagged: 1 }));
        assert!(!run.said.contains("COULD NOT BE JUDGED"), "{}", run.said);
        assert_eq!(baselines.iter().sum::<usize>(), 2, "{baselines:?}");
        assert!(
            baselines[0] >= 1,
            "the first job ran it again: {baselines:?}"
        );
    }

    #[test]
    fn a_baseline_that_stalls_with_one_job_stops_the_run() {
        let mut run = Run::new("stalled_alone");
        let (finished, baselines) = go_with_stalling_jobs(&mut run, &breaks("demo", LIST), 1, 1);
        let error = finished.unwrap_err();
        assert!(
            error.contains("the tests of demo stalled with nothing broken, with one job"),
            "{error}"
        );
        assert_eq!(baselines, [1]);
        // With two jobs, a set that stalls again alone stops the run too.
        let mut run = Run::new("stalled_twice");
        let (finished, baselines) = go_with_stalling_jobs(&mut run, &breaks("demo", LIST), 2, 2);
        assert!(finished.unwrap_err().contains("with one job"));
        assert_eq!(baselines.iter().sum::<usize>(), 2, "{baselines:?}");
    }

    #[test]
    fn a_break_whose_run_stalled_is_not_judged_and_is_tried_again() {
        let mut run = Run::new("stalled_break");
        let list = breaks("demo", LIST);
        let first = &list[..1];
        // The tests with nothing broken first, with nothing stalled; then
        // the break's own run stalls.
        assert!(run.go_for(first, 1).is_ok());
        run.runner.runs_to_stall = 1;
        let finished = run.go(first).unwrap();
        assert_eq!(finished, Finished::Complete { flagged: 1 });
        assert!(run.said.contains("COULD NOT BE JUDGED"), "{}", run.said);
        assert!(
            run.said.contains("the machine stalled. STALL:"),
            "{}",
            run.said
        );
        // The next run tries it again, and judges it.
        let finished = run.go(first).unwrap();
        assert_eq!(finished, Finished::Complete { flagged: 0 });
    }

    #[test]
    fn a_test_that_fails_with_nothing_broken_stops_the_run() {
        let mut run = Run::new("baseline");
        run.runner.always_failing = Some("tests::unrelated");

        let error = run.go(&breaks("demo", LIST)).unwrap_err();

        assert!(
            error.contains("1 test(s) fail with nothing broken: demo tests::unrelated"),
            "{error}"
        );
        assert!(error.contains("cargo xtask stress"), "{error}");
        assert!(!error.contains("is kept in"), "{error}");
        assert_eq!(run.runner.asked, ["test demo"]);
        assert_eq!(
            run.runner.reports_kept, 1,
            "its report is kept for try-result"
        );
    }

    #[test]
    fn the_real_runner_keeps_a_held_report_only_when_told_and_a_flakes_second_run_holds_none() {
        let scratch =
            std::env::temp_dir().join(format!("cineris-xtask-held-report-{}", std::process::id()));
        let _ = fs::remove_dir_all(&scratch);
        fs::create_dir_all(&scratch).unwrap();
        let report = scratch.join("junit.xml");
        fs::write(&report, "<testsuites/>").unwrap();
        let mut runner = CargoRunner::new(&scratch, 0);
        let logs = || -> Vec<String> {
            fs::read_dir(scratch.join("logs"))
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default()
        };
        // Nothing held: nothing kept.
        runner.keep_failed_baseline();
        assert!(logs().is_empty(), "{:?}", logs());
        runner.hold_baseline_report(&report);
        assert!(logs().is_empty(), "held, not kept: {:?}", logs());
        runner.keep_failed_baseline();
        let kept = logs();
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(
            kept[0].starts_with(BASELINE_REPORT) && kept[0].ends_with("-1.junit.xml"),
            "{kept:?}"
        );
        assert_eq!(
            fs::read_to_string(scratch.join("logs").join(&kept[0])).unwrap(),
            "<testsuites/>"
        );
        // Kept once: told again, it keeps nothing more.
        runner.keep_failed_baseline();
        assert_eq!(logs().len(), 1);
        // Only the whole run with nothing broken holds its report.
        assert!(super::holds_report(true, &[]));
        assert!(!super::holds_report(false, &[]));
        let flake = ["-E".to_owned(), "test(=x)".to_owned()];
        assert!(!super::holds_report(true, &flake));
        let _ = fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_breaks_time_is_kept_whatever_its_outcome_and_the_gathering_says_it() {
        let scratch =
            std::env::temp_dir().join(format!("cineris-xtask-kept-times-{}", std::process::id()));
        let _ = fs::remove_dir_all(&scratch);
        fs::create_dir_all(&scratch).unwrap();
        let mut results = Results {
            path: scratch.join("results.jsonl"),
            lines: BTreeMap::new(),
        };
        let list = breaks("demo", LIST);
        let outcomes = [
            Outcome::Ran {
                failed: vec!["demo tests::at_the_budget_is_not_over".to_owned()],
                seconds: 1.3,
            },
            Outcome::DoesNotCompile("error[E0425]".to_owned()),
            Outcome::Broken("the disk was full".to_owned()),
        ];
        let mut gathered_in = Vec::new();
        for (index, (one, outcome)) in list.iter().zip(&outcomes).enumerate() {
            let key = format!("run-{index}");
            let seconds = 10.0 * (index as f64 + 1.0) + 0.5;
            results
                .put_outcome(&key, &one.id, outcome, seconds)
                .unwrap();
            gathered_in.push((
                one.clone(),
                KeptLines {
                    run: results.lines.get(&key).cloned(),
                    ..KeptLines::default()
                },
            ));
        }
        let mut said = String::new();
        let _ = gathered(&gathered_in, 0, &mut |line| {
            said.push_str(line);
            said.push('\n');
        });
        // A run's own time is the one its outcome holds; the others', the
        // time kept beside them.
        for expected in ["(1.3 s)", "(20.5 s)", "(30.5 s)"] {
            assert!(said.contains(expected), "`{expected}` is not in:\n{said}");
        }
        let _ = fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_stalled_run_with_nothing_broken_keeps_no_report() {
        let mut run = Run::new("stalled-keeps-none");
        run.runner.runs_to_stall = 1;
        let list = breaks("demo", LIST);
        // One job: the stalled set is not run again, and the run ends
        // without a verdict; either way nothing is kept.
        let _ = run.go(&list[..1]);
        assert!(run.said.contains("STALL:"), "{}", run.said);
        assert_eq!(run.runner.reports_kept, 0);
    }

    #[test]
    fn a_run_with_nothing_broken_that_fails_says_where_its_tests_left_their_folders() {
        let mut run = Run::new("baseline-kept");
        run.runner.always_failing = Some("tests::unrelated");
        let kept = Path::new("kept").join("job-1");
        run.runner.keeps = Some(kept.clone());

        let error = run.go(&breaks("demo", LIST)).unwrap_err();

        assert!(
            error.contains("1 test(s) fail with nothing broken: demo tests::unrelated"),
            "{error}"
        );
        assert!(
            error.contains(&format!(
                "What its tests left is kept in {}; the next run removes it.",
                kept.display()
            )),
            "{error}"
        );
    }

    #[test]
    fn a_break_caught_only_by_other_tests_than_its_own_is_flagged() {
        let mut run = Run::new("missed");
        let list = breaks(
            "demo",
            "[break] wrong-test\nrule: r\nfile: crates/demo/src/lib.rs\nfind: 1.5 * budget\nreplace: 2.0 * budget\ncaught-by:\n    tests::at_the_budget_is_not_over\n    tests::far_over_is_over\n",
        );

        let finished = run.go(&list).unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 1 });
        assert!(
            run.said.contains(
                "NOT CAUGHT BY ITS OWN TESTS: demo/wrong-test  (mutations/demo.breaks:1)"
            ),
            "{}",
            run.said
        );
        assert!(
            run.said.contains(
                "Its list says `tests::at_the_budget_is_not_over` must fail, and with the \
                 break made it passed."
            ),
            "{}",
            run.said
        );
    }

    #[test]
    fn a_break_that_names_a_test_nothing_is_called_is_flagged() {
        let mut run = Run::new("renamed");
        let list = breaks(
            "demo",
            "[break] renamed\nrule: r\nfile: crates/demo/src/lib.rs\nfind: 1.5 * budget\nreplace: 2.0 * budget\ncaught-by:\n    tests::the_old_name\n",
        );

        let finished = run.go(&list).unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 1 });
        assert!(
            run.said
                .contains("NAMES A TEST THAT DOES NOT EXIST: demo/renamed"),
            "{}",
            run.said
        );
        assert!(
            run.said
                .contains("No test of its packages is called `tests::the_old_name`"),
            "{}",
            run.said
        );
    }

    #[test]
    fn a_break_expected_to_survive_passes_when_it_does_and_is_flagged_when_it_is_caught() {
        let mut run = Run::new("survives");
        let list = breaks(
            "demo",
            "[break] unseen\nrule: Nothing can see it.\nfile: crates/demo/src/lib.rs\nfind: \"within\"\nreplace: \"inside\"\nexpect: survives\n\n[break] seen\nrule: r\nfile: crates/demo/src/lib.rs\nfind: 1.5 * budget\nreplace: 2.0 * budget\nexpect: survives\n",
        );

        let finished = run.go(&list).unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 1 });
        assert!(
            run.said
                .contains("[1/2] demo/unseen  survived, as its list expects: no test failed"),
            "{}",
            run.said
        );
        assert!(
            run.said
                .contains("CAUGHT, AND EXPECTED TO SURVIVE: demo/seen"),
            "{}",
            run.said
        );
    }

    #[test]
    fn a_file_the_tree_no_longer_has_leaves_the_copy_with_its_directory() {
        let mut run = Run::new("removed");
        let list = breaks("demo", LIST);
        fs::create_dir_all(run.root.join("crates/old/src")).unwrap();
        fs::write(run.root.join("crates/old/src/lib.rs"), "pub fn old() {}\n").unwrap();
        run.go_for(&list, 0).unwrap();
        assert!(run.scratch.join("tree/crates/old/src/lib.rs").is_file());

        fs::remove_dir_all(run.root.join("crates/old")).unwrap();
        run.go_for(&list, 0).unwrap();

        assert!(!run.scratch.join("tree/crates/old").exists());
        assert!(run.scratch.join("tree/crates/demo/src/lib.rs").is_file());
    }

    #[test]
    fn a_build_directory_in_the_tree_is_not_copied() {
        let mut run = Run::new("target");
        fs::create_dir_all(run.root.join("target/debug")).unwrap();
        fs::write(run.root.join("target/debug/big"), "built").unwrap();
        fs::create_dir_all(run.root.join("fuzz/target")).unwrap();
        fs::write(run.root.join("fuzz/target/big"), "built").unwrap();

        run.go_for(&breaks("demo", LIST), 0).unwrap();

        assert!(!run.scratch.join("tree/target").exists());
        assert!(!run.scratch.join("tree/fuzz").exists());

        // What nextest leaves in the copy's own `target` stays there.
        fs::create_dir_all(run.scratch.join("tree/target/nextest/mutate")).unwrap();
        fs::write(
            run.scratch.join("tree/target/nextest/mutate/junit.xml"),
            "x",
        )
        .unwrap();
        run.go_for(&breaks("demo", LIST), 0).unwrap();
        assert!(
            run.scratch
                .join("tree/target/nextest/mutate/junit.xml")
                .is_file()
        );
        assert!(run.scratch.join("tree/README.md").is_file());
    }

    #[test]
    fn what_is_known_of_a_break_does_not_depend_on_which_breaks_it_was_run_with() {
        let mut run = Run::new("subset");
        fs::write(
            run.root.join("crates/demo/Cargo.toml"),
            "[package]\nname = \"demo\"\n",
        )
        .unwrap();
        fs::create_dir_all(run.root.join("crates/other/src")).unwrap();
        fs::write(
            run.root.join("crates/other/src/lib.rs"),
            "pub fn other() -> u8 { 7 }\n",
        )
        .unwrap();
        let list = format!(
            "{LIST}\n[break] elsewhere\nrule: r\nfile: crates/other/src/lib.rs\nfind: 7\nreplace: 8\n"
        );
        let all = breaks("demo", &list);
        assert_eq!(run.go(&all).unwrap(), Finished::Complete { flagged: 2 });
        // One package's tests at a time with nothing broken, then the rest.
        assert_eq!(run.runner.asked[..2], ["test demo", "test other"]);
        run.runner.asked.clear();
        let mut said = String::new();

        // One break of the four, by itself: its tests are still known, so
        // it is still "caught", and nothing is run for it.
        let finished = report_only(&run.root, &run.scratch, &all[..1], 0, &mut |line| {
            said.push_str(line);
        })
        .unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 0 }, "{said}");
        assert_eq!(
            run.go(&all[1..2]).unwrap(),
            Finished::Complete { flagged: 0 }
        );
        assert_eq!(run.runner.asked, [] as [&str; 0]);
    }

    #[test]
    fn a_break_is_judged_against_the_tests_of_the_packages_it_runs_together() {
        // `tests::only_with_other` is there only when `other` is in the
        // build, as a test behind a feature that another crate's tests
        // turn on is.
        struct Together(Pretend);
        impl Runner for Together {
            fn compiles(
                &mut self,
                tree: &Path,
                packages: &[String],
            ) -> Result<std::result::Result<(), String>> {
                self.0.compiles(tree, packages)
            }

            fn test(&mut self, tree: &Path, packages: &[String]) -> Result<Tested> {
                let mut tested = self.0.test(tree, packages)?;
                if let Tested::Ran(cases) = &mut tested
                    && packages.contains(&"other".to_owned())
                {
                    cases.push(TestCase {
                        binary: "demo".to_owned(),
                        name: "tests::only_with_other".to_owned(),
                        seconds: 0.01,
                        failed: !Pretend::library(tree).contains("1.5 * budget"),
                        retried: false,
                        repeat: None,
                        start: None,
                    });
                }
                Ok(tested)
            }
        }
        let mut run = Run::new("together");
        let list = breaks(
            "demo",
            "[break] both\nrule: r\nfile: crates/demo/src/lib.rs\nfind: 1.5 * budget\nreplace: 2.0 * budget\npackages: other, demo\ncaught-by:\n    tests::only_with_other\n\n[break] alone\nrule: r\nfile: crates/demo/src/lib.rs\nfind: seconds > budget\nreplace: seconds >= budget\n\n[break] other-order\nrule: r\nfile: crates/demo/src/lib.rs\nfind: 1.5 * budget\nreplace: 3.0 * budget\npackages: demo, other\ncaught-by:\n    tests::only_with_other\n",
        );
        let options = Options {
            again: false,
            compile_check: false,
            pause: Some(|_| {}),
            flaky: Vec::new(),
            not_judged: 0,
        };
        let mut runner = Together(Pretend::default());

        let finished = drive(
            &run.root,
            &run.scratch,
            &list,
            &options,
            &mut runner,
            &mut || false,
            &mut |line| {
                run.said.push_str(line);
                run.said.push('\n');
            },
        )
        .unwrap();

        // The test is known for the first break, which runs both packages,
        // and so it is "caught" and not "names a test that does not exist".
        assert_eq!(finished, Finished::Complete { flagged: 0 }, "{}", run.said);
        assert_eq!(
            runner.0.asked,
            // Nothing broken, once for each set of packages: the third
            // break's packages are the first's in another order, and are
            // not run again for it. Then the three breaks.
            [
                "test other,demo",
                "test demo",
                "test other,demo",
                "test demo",
                "test demo,other"
            ]
        );
    }

    #[test]
    fn a_report_is_of_what_is_known_and_runs_nothing() {
        let mut run = Run::new("report");
        let list = breaks("demo", LIST);
        run.go_for(&list, 5).unwrap();
        run.runner.asked.clear();
        let mut said = String::new();

        let finished = report_only(&run.root, &run.scratch, &list, 0, &mut |line| {
            said.push_str(line);
        })
        .unwrap();

        assert_eq!(finished, Finished::Unfinished { left: 2 });
        assert!(
            said.contains("3 break(s): 1 did what the list expects, 0 flagged, 2 not run yet."),
            "{said}"
        );
        assert_eq!(run.runner.asked, [] as [&str; 0]);
    }

    #[test]
    fn only_the_breaks_left_without_a_verdict_are_chosen_and_each_says_why() {
        let mut run = Run::new("flagged");
        run.runner.runs_to_lose = 1;
        let list = breaks("demo", LIST);
        // Nothing run yet: nothing was left without a verdict.
        assert!(
            super::without_a_verdict(&run.root, &run.scratch, &list)
                .unwrap()
                .is_empty()
        );
        run.go(&list).unwrap();

        let picked = super::without_a_verdict(&run.root, &run.scratch, &list).unwrap();

        // The lost run is chosen. The break no test catches has a verdict
        // (NOT CAUGHT), flagged as it is, and is not chosen; nor is the one
        // that was caught.
        let ids: Vec<&str> = picked.iter().map(|(one, _)| one.id.as_str()).collect();
        assert_eq!(ids, ["demo/over-is-strict"]);
        assert_eq!(
            picked[0].1, "COULD NOT BE JUDGED: the disk was full",
            "{picked:?}"
        );
        // Named alone, and in another order, the same.
        let one = &list[..1];
        assert_eq!(
            super::without_a_verdict(&run.root, &run.scratch, one)
                .unwrap()
                .len(),
            1
        );
        assert!(
            super::without_a_verdict(&run.root, &run.scratch, &list[1..])
                .unwrap()
                .is_empty()
        );

        // Run again, it has its verdict, and nothing is left.
        run.go(&list).unwrap();
        assert!(
            super::without_a_verdict(&run.root, &run.scratch, &list)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_break_that_does_not_compile_is_chosen_and_a_change_to_the_code_forgets_what_was_left() {
        let mut run = Run::new("flagged-compile");
        let list = breaks(
            "demo",
            "[break] wont-build\nrule: r\nfile: crates/demo/src/lib.rs\nfind: seconds > budget\n\
             replace: does not compile\n\n[break] builds\nrule: r\nfile: crates/demo/src/lib.rs\n\
             find: 1.5 * budget\nreplace: 1.0 * budget\n",
        );
        run.go(&list).unwrap();

        let picked = super::without_a_verdict(&run.root, &run.scratch, &list).unwrap();

        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].0.id, "demo/wont-build");
        assert!(
            picked[0].1.starts_with("DOES NOT COMPILE: error[E0425]"),
            "{picked:?}"
        );
        // The code is not what it was: what was known is not known.
        fs::write(
            run.root.join("crates/demo/src/lib.rs"),
            format!("{LIB}// changed\n"),
        )
        .unwrap();
        assert!(
            super::without_a_verdict(&run.root, &run.scratch, &list)
                .unwrap()
                .is_empty()
        );
    }

    /// The one-off break that is the first break of `LIST` to the letter.
    fn the_first_break_of_the_list_given_on_its_own() -> Break {
        list::OneOff {
            file: Some("crates/demo/src/lib.rs".to_owned()),
            anchor: Some("over".to_owned()),
            find: Some("seconds > budget".to_owned()),
            replace: Some("seconds >= budget".to_owned()),
            tests: vec!["tests::at_the_budget_is_not_over".to_owned()],
            ..list::OneOff::default()
        }
        .to_break()
        .unwrap()
    }

    #[test]
    fn a_break_given_on_its_own_is_run_once_and_its_result_is_never_a_lists() {
        let mut run = Run::new("one-off");
        let listed = breaks("demo", LIST);
        let given = the_first_break_of_the_list_given_on_its_own();
        // The same code, the same tests: its own name and its own results.
        assert_eq!(given.find, listed[0].find);
        assert_eq!(given.caught_by, listed[0].caught_by);
        assert!(given.id.starts_with("one-off/lib-"), "{}", given.id);

        run.go(&listed[..1]).unwrap();
        run.runner.asked.clear();
        run.said.clear();
        // Run as a list's break, it is not served by the list's result:
        // the tests with nothing broken are the same and are kept, its own
        // compile and run are not.
        let finished = run.go(std::slice::from_ref(&given)).unwrap();
        assert_eq!(finished, Finished::Complete { flagged: 0 });
        assert_eq!(run.runner.asked, ["compile demo", "test demo"]);
        assert!(
            run.said
                .contains(&format!("{}  caught by 1 test(s)", given.id)),
            "{}",
            run.said
        );
        // Given again, the result is there.
        run.runner.asked.clear();
        run.go(std::slice::from_ref(&given)).unwrap();
        assert_eq!(run.runner.asked, [] as [&str; 0]);
        // And the list's own is as it was.
        run.go(&listed[..1]).unwrap();
        assert_eq!(run.runner.asked, [] as [&str; 0]);
    }

    /// The whole of it against the real cargo and nextest: the workspace in
    /// `xtask/fixtures/mutate`, with two breaks that are caught, one that
    /// nothing catches, one that is expected to survive and one that does
    /// not compile.
    ///
    /// It builds that workspace about ten times, which is seconds on Linux
    /// and too long for a blocking tier on Windows, so it is ignored: run
    /// it after a change to the driver, with
    /// `cargo nextest run -p xtask --run-ignored only sys_the_real`.
    #[test]
    #[ignore = "runs cargo about ten times; run it after changing the driver"]
    fn sys_the_real_cargo_and_nextest_catch_what_is_caught_and_flag_the_rest() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/mutate");
        let library = root.join("crates/demo/src/lib.rs");
        let before = fs::read_to_string(&library).unwrap();
        let scratch = crate::workspace::metadata(&crate::workspace::root())
            .unwrap()
            .target_directory
            .join("tmp")
            .join("xtask-mutate-fixture");
        if scratch.exists() {
            fs::remove_dir_all(&scratch).unwrap();
        }
        fs::create_dir_all(&scratch).unwrap();
        let breaks = list::load_all(&root).unwrap();
        assert_eq!(breaks.len(), 5);
        assert_eq!(super::super::check(&root, &breaks), [] as [String; 0]);
        let options = Options {
            again: false,
            compile_check: true,
            pause: Some(|_| {}),
            flaky: Vec::new(),
            not_judged: 0,
        };
        let mut said = String::new();

        let finished = drive(
            &root,
            &scratch,
            &breaks,
            &options,
            &mut CargoRunner::new(&scratch, 0),
            &mut || false,
            &mut |line| {
                said.push_str(line);
                said.push('\n');
            },
        )
        .unwrap();

        assert_eq!(finished, Finished::Complete { flagged: 2 }, "{said}");
        for expected in [
            "  6 tests pass.",
            "  does not compile: demo/not-rust: crates/demo/src/lib.rs:16:20: error: expected one of",
            "[1/5] demo/over-is-strict  caught by 1 test(s): demo \
             tests::at_the_budget_is_not_over  (",
            "[2/5] demo/far-over-factor  caught by 2 test(s): demo tests::far_over_is_over, \
             demo tests::the_line_is_one_and_a_half  (",
            "[3/5] demo/label-unseen  NOT CAUGHT  (",
            "[4/5] demo/sum-backwards  survived, as its list expects: no test failed  (",
            "5 break(s): 3 did what the list expects, 2 flagged.",
            "NOT CAUGHT: demo/label-unseen  (mutations/demo.breaks:23)",
            "DOES NOT COMPILE: demo/not-rust  (mutations/demo.breaks:37)",
        ] {
            assert!(said.contains(expected), "`{expected}` is not in:\n{said}");
        }
        // The break that does not compile was never run.
        assert!(!said.contains("[5/5]"), "{said}");

        // The fixture was only read: nothing was built in it, and the copy
        // is as it was before the first break.
        assert_eq!(fs::read_to_string(&library).unwrap(), before);
        assert!(!root.join("target").exists());
        assert_eq!(
            fs::read_to_string(scratch.join("tree/crates/demo/src/lib.rs")).unwrap(),
            before
        );

        // A second run says the same. It compiles the break that did not
        // compile once more, and runs no break's tests again.
        let runs = |results: &str| results.matches("\"status\":\"ran\"").count();
        let results = fs::read_to_string(scratch.join("results.jsonl")).unwrap();
        assert_eq!(runs(&results), 4);
        let again = drive(
            &root,
            &scratch,
            &breaks,
            &options,
            &mut CargoRunner::new(&scratch, 0),
            &mut || false,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(again, Finished::Complete { flagged: 2 });
        let after = fs::read_to_string(scratch.join("results.jsonl")).unwrap();
        assert_eq!(runs(&after), 4);
        assert!(after.starts_with(&results));

        // With no compile check, the break that does not compile is met in
        // its test run, and is still not a break that survived.
        let unchecked = Options {
            again: true,
            compile_check: false,
            pause: Some(|_| {}),
            flaky: Vec::new(),
            not_judged: 0,
        };
        let mut said = String::new();
        let met_in_its_run = drive(
            &root,
            &scratch,
            &breaks[4..],
            &unchecked,
            &mut CargoRunner::new(&scratch, 0),
            &mut || false,
            &mut |line| said.push_str(line),
        )
        .unwrap();
        assert_eq!(met_in_its_run, Finished::Complete { flagged: 1 }, "{said}");
        assert!(
            said.contains("[1/1] demo/not-rust  DOES NOT COMPILE"),
            "{said}"
        );

        // Two jobs, from nothing: the same verdicts, each job in a copy
        // and a build directory of its own.
        fs::remove_dir_all(&scratch).unwrap();
        fs::create_dir_all(&scratch).unwrap();
        let mut first = CargoRunner::new(&scratch, 0);
        let mut second = CargoRunner::new(&scratch, 1);
        let mut said = String::new();
        let two_jobs = super::drive_jobs(
            &root,
            &scratch,
            &breaks,
            &options,
            &mut [&mut first, &mut second],
            &mut || false,
            &mut |line| {
                said.push_str(line);
                said.push('\n');
            },
        )
        .unwrap();
        assert_eq!(two_jobs, Finished::Complete { flagged: 2 }, "{said}");
        for expected in [
            "demo/over-is-strict  caught by 1 test(s)",
            "demo/far-over-factor  caught by 2 test(s)",
            "demo/label-unseen  NOT CAUGHT",
            "demo/sum-backwards  survived, as its list expects",
            "5 break(s): 3 did what the list expects, 2 flagged.",
        ] {
            assert!(said.contains(expected), "`{expected}` is not in:\n{said}");
        }
        for copy in ["tree", "tree-2"] {
            assert_eq!(
                fs::read_to_string(scratch.join(copy).join("crates/demo/src/lib.rs")).unwrap(),
                before,
                "{copy}"
            );
        }
        assert!(scratch.join("target-2").is_dir(), "the second job's build");
        // The fixture's own test found its job's base made; after the runs
        // neither is left, nor the command's folder around them.
        for job in [&first, &second] {
            assert!(!job.tests.dir.exists(), "{}", job.tests.dir.display());
            if let Some(named) = &job.tests.named {
                assert!(!named.exists(), "{}", named.display());
            }
        }
    }

    // ------------------------------------------------------------ shares

    use super::super::needs;
    use super::super::shard::{self, Shard};

    /// A list whose verdicts are known: two breaks caught, one that no test
    /// catches, one its list expects to survive, and one that does not
    /// compile.
    const KNOWN: &str = "\
[break] over-is-strict
rule: A tier at its budget is not over it.
file: crates/demo/src/lib.rs
in: over
find: seconds > budget
replace: seconds >= budget
caught-by:
    tests::at_the_budget_is_not_over

[break] far-over-factor
rule: Far over is one and a half budgets.
file: crates/demo/src/lib.rs
find: 1.5 * budget
replace: 1.0 * budget
caught-by:
    demo tests::the_line_is_one_and_a_half
    tests::far_*

[break] label-unseen
rule: The label of a tier inside its budget. Nothing tests it.
file: crates/demo/src/lib.rs
find: \"within\"
replace: \"inside\"

[break] label-flipped
rule: The label's choice. No test reads the label.
file: crates/demo/src/lib.rs
find: if over
replace: if !over
expect: survives

[break] not-rust
rule: The label's function.
file: crates/demo/src/lib.rs
find: pub fn label
replace: const _: &str = \"does not compile\"; pub fn label
";

    /// What a run said that its gathering says too: each break's line, less
    /// the time its run took (each share's own run is timed apart), and the
    /// report from its count of the breaks to its end.
    fn said_of_breaks(said: &str) -> (Vec<String>, String) {
        let lines = said
            .lines()
            .filter(|line| line.starts_with('['))
            .map(|line| {
                assert!(line.ends_with(" s)"), "a break's line with no time: {line}");
                line[..line.rfind("  (").unwrap()].to_owned()
            })
            .collect();
        let at = said
            .find(" break(s): ")
            .and_then(|at| said[..at].rfind('\n'))
            .unwrap_or_else(|| panic!("no report in:\n{said}"));
        (lines, said[at..].to_owned())
    }

    fn options() -> Options {
        Options {
            again: false,
            compile_check: true,
            pause: Some(|_| {}),
            flaky: Vec::new(),
            not_judged: 0,
        }
    }

    /// `KNOWN` with a break of code only the other system builds, which a
    /// run here leaves to a run there.
    fn known() -> String {
        let other = if cfg!(windows) { "linux" } else { "windows" };
        format!(
            "{KNOWN}
[break] other-system
rule: A break of the other system's code is left to a run there.
file: crates/demo/src/lib.rs
find: 1.5 * budget
replace: 2.5 * budget
os: {other}
"
        )
    }

    /// What `mutate` says and ends with, run whole on `list`, as its `run`
    /// does: the breaks of the other system's code left aside and said so.
    fn whole(test: &str, list: &[Break]) -> (Result<Finished>, String) {
        whole_on(test, list, "")
    }

    /// [`whole`], on a machine whose probes answer as `machine` (the
    /// override's text) says: the breaks whose needs it does not meet set
    /// apart and said so, as `run` does.
    fn whole_on(test: &str, list: &[Break], machine: &str) -> (Result<Finished>, String) {
        let mut run = Run::new(test);
        let (here, elsewhere): (Vec<Break>, Vec<Break>) =
            list.iter().cloned().partition(Break::runs_here);
        if let Some(said) = super::super::left_elsewhere(&elsewhere) {
            run.said.push_str(&said);
            run.said.push('\n');
        }
        let mut probes = needs::Probes::with_override(machine).unwrap();
        let (here, not_judged) = super::super::set_apart_needs(here, &mut probes);
        if let Some(said) = super::super::not_judged_here(&not_judged) {
            run.said.push_str(&said);
            run.said.push('\n');
        }
        run.not_judged = not_judged.len();
        let finished = match super::super::nothing_run_here(&here, &not_judged, &elsewhere) {
            Some(refusal) => Err(refusal),
            None if here.is_empty() => Ok(Finished::Complete { flagged: 0 }),
            None => run.go(&here),
        };
        if !elsewhere.is_empty() && finished.is_ok() {
            run.said
                .push_str(&super::super::left_elsewhere_at_the_end(elsewhere.len()));
            run.said.push('\n');
        }
        if !not_judged.is_empty() && finished.is_ok() {
            run.said
                .push_str(&super::super::not_judged_at_the_end(not_judged.len()));
            run.said.push('\n');
        }
        let said = run.said.clone();
        (finished, said)
    }

    /// Runs `list` cut into `of` shares, each on a tree and a scratch
    /// directory of its own as a runner has, as `mutate`'s `run` runs a
    /// share, and puts each share's record in a folder of its own under
    /// `records`, as the workflow downloads them. `skip` is the shares that
    /// leave no record; `unfinished` those stopped before they ended.
    fn run_shares(
        test: &str,
        list: &[Break],
        of: usize,
        records: &Path,
        skip: &[usize],
        unfinished: &[usize],
    ) {
        run_shares_on(test, list, of, records, skip, unfinished, "");
    }

    /// [`run_shares`], each share on a machine whose probes answer as
    /// `machine` says.
    fn run_shares_on(
        test: &str,
        list: &[Break],
        of: usize,
        records: &Path,
        skip: &[usize],
        unfinished: &[usize],
        machine: &str,
    ) {
        for index in 1..=of {
            let mut run = Run::new(&format!("{test}-share-{index}"));
            let mut state =
                shard::State::new(Shard { index, of }, &run.root, &run.scratch).unwrap();
            let (here, elsewhere): (Vec<Break>, Vec<Break>) =
                list.iter().cloned().partition(Break::runs_here);
            let mut probes = needs::Probes::with_override(machine).unwrap();
            let (here, not_judged) = super::super::set_apart_needs(here, &mut probes);
            let mine = super::super::take_share(
                &mut state,
                list,
                &elsewhere,
                &not_judged,
                &here,
                &mut |_| {},
            )
            .unwrap();
            if !unfinished.contains(&index) {
                let outcome = match mine {
                    None => Ok(Finished::Complete { flagged: 0 }),
                    // A share refuses nothing for drawing nothing: the
                    // gathering does, as `mutate` does.
                    Some(mine) => match mine.is_empty() {
                        true => Ok(Finished::Complete { flagged: 0 }),
                        false => drive(
                            &run.root,
                            &run.scratch,
                            &mine,
                            &Options {
                                not_judged: not_judged.len(),
                                ..options()
                            },
                            &mut run.runner,
                            &mut || false,
                            &mut |_| {},
                        ),
                    },
                };
                let (status, message) = super::super::conclusion(&outcome, false);
                state.finish(&outcome, status, message.as_deref()).unwrap();
            }
            if !skip.contains(&index) {
                let folder = records.join(format!("shard-record-linux-{index}"));
                fs::create_dir_all(&folder).unwrap();
                fs::copy(run.scratch.join(shard::RECORD), folder.join(shard::RECORD)).unwrap();
            }
        }
    }

    /// A folder for a test's records, made new.
    fn records(test: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!(
            "cineris-xtask-shards-{test}-{}",
            std::process::id()
        ));
        if folder.exists() {
            fs::remove_dir_all(&folder).unwrap();
        }
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn gather(records: &Path, of: usize) -> (Result<Finished>, String) {
        let mut said = String::new();
        let gathered = shard::gather(records, of, &mut |line| {
            said.push_str(line);
            said.push('\n');
        });
        (gathered, said)
    }

    #[test]
    fn a_run_cut_into_shares_and_gathered_says_and_ends_as_the_run_whole_does() {
        let list = breaks("demo", &known());
        let (finished, said_whole) = whole("shares-whole", &list);
        let (status, message) = super::super::conclusion(&finished, false);
        assert_eq!(
            finished,
            Ok(Finished::Complete { flagged: 2 }),
            "{said_whole}"
        );
        assert!(
            said_whole.contains("1 break(s) were left to a run on the other system"),
            "{said_whole}"
        );
        let (lines, report) = said_of_breaks(&said_whole);
        assert_eq!(lines.len(), 4, "the break that does not compile has no run");
        for expected in [
            "NOT CAUGHT: demo/label-unseen",
            "DOES NOT COMPILE: demo/not-rust",
            "5 break(s): 3 did what the list expects, 2 flagged.",
        ] {
            assert!(
                report.contains(expected),
                "`{expected}` is not in:\n{report}"
            );
        }

        // More shares than breaks included: two shares are empty.
        for of in [2, 3, 5, 7] {
            let records = records(&format!("same-{of}"));
            run_shares(&format!("same-{of}"), &list, of, &records, &[], &[]);
            let (gathered, said) = gather(&records, of);
            let (gathered_status, gathered_message) = super::super::conclusion(&gathered, false);
            assert_eq!(gathered, finished, "{of} shares:\n{said}");
            assert_eq!(
                (gathered_status, gathered_message.as_deref()),
                (status, message.as_deref()),
                "{of} shares"
            );
            assert_eq!(
                said_of_breaks(&said),
                (lines.clone(), report.clone()),
                "{of} shares"
            );
            assert_eq!(
                said.matches(", ended with exit status").count(),
                of,
                "{said}"
            );
            assert!(
                said.contains("demo/other-system"),
                "the break left to the other system is named:\n{said}"
            );
            fs::remove_dir_all(&records).unwrap();
        }

        // Every break chosen is the other system's: each share refuses as
        // the run does, and the gathering says it once.
        let only_elsewhere: Vec<Break> = list
            .iter()
            .filter(|one| !one.runs_here())
            .cloned()
            .collect();
        assert_eq!(only_elsewhere.len(), 1);
        let (alone, _) = whole("shares-elsewhere-whole", &only_elsewhere);
        let folder = records("elsewhere");
        run_shares("elsewhere", &only_elsewhere, 2, &folder, &[], &[]);
        let (gathered, said) = gather(&folder, 2);
        assert_eq!(gathered, alone, "{said}");
        assert!(alone.is_err());
        fs::remove_dir_all(&folder).unwrap();

        // No break chosen: the share's own words, and nothing run.
        let folder = records("nothing");
        for index in 1..=2 {
            let run = Run::new(&format!("nothing-share-{index}"));
            let mut state =
                shard::State::new(Shard { index, of: 2 }, &run.root, &run.scratch).unwrap();
            state
                .nothing("Nothing to run: no break is affected by the diff.")
                .unwrap();
            let outcome = Ok(Finished::Complete { flagged: 0 });
            state.finish(&outcome, 0, None).unwrap();
            let folder = folder.join(format!("{index}"));
            fs::create_dir_all(&folder).unwrap();
            fs::copy(run.scratch.join(shard::RECORD), folder.join(shard::RECORD)).unwrap();
        }
        let (gathered, said) = gather(&folder, 2);
        assert_eq!(gathered, Ok(Finished::Complete { flagged: 0 }), "{said}");
        assert!(
            said.ends_with("Nothing to run: no break is affected by the diff.\n"),
            "{said}"
        );
        fs::remove_dir_all(&folder).unwrap();
    }

    /// `KNOWN` with two breaks that need what a machine may not have: one
    /// that needs Landlock 6, and one that needs a mount namespace made
    /// either way.
    fn needing() -> String {
        format!(
            "{KNOWN}
[break] needs-landlock
rule: Caught where it can be judged.
file: crates/demo/src/lib.rs
find: 1.5 * budget
replace: 3.5 * budget
needs: landlock>=6

[break] needs-a-namespace
rule: Not caught: no test reads the label.
file: crates/demo/src/lib.rs
find: if over
replace: if !over || false
needs: user-namespaces | sudo-on-runner
"
        )
    }

    #[test]
    fn a_break_whose_needs_are_not_met_is_not_judged_counted_apart_and_fails_nothing() {
        let list = breaks("demo", &needing());
        assert_eq!(list.len(), 7);

        // Landlock 4, no namespace: both set apart, neither run.
        let machine = "landlock=4,user-namespaces=no,sudo-on-runner=no";
        let (finished, said) = whole_on("needs-unmet", &list, machine);
        let (status, message) = super::super::conclusion(&finished, false);
        assert_eq!(finished, Ok(Finished::Complete { flagged: 2 }), "{said}");
        assert_eq!(
            status, 1,
            "the two flagged of KNOWN, and not these: {message:?}"
        );
        for expected in [
            "2 break(s) are not judged here",
            "demo/needs-landlock  (mutations/demo.breaks:",
            ")  not judged here: needs landlock>=6 (the kernel has Landlock ABI 4)",
            "-f os=linux -f command=\"mutate demo/needs-landlock\"",
            ")  not judged here: needs user-namespaces | sudo-on-runner (no (set by \
             CINERIS_NEEDS_OVERRIDE); no (set by CINERIS_NEEDS_OVERRIDE))",
            "7 break(s): 3 did what the list expects, 2 flagged, 2 not judged here.",
        ] {
            assert!(said.contains(expected), "`{expected}` is not in:\n{said}");
        }
        assert!(!said.contains("NOT CAUGHT: demo/needs"), "{said}");
        assert!(
            said.trim_end().ends_with(
                "2 break(s) were not judged here, as listed above: this machine does not have \
                 what they need. They are neither a pass nor a failure of this run."
            ),
            "the last line says it:\n{said}"
        );
        let (lines, _) = said_of_breaks(&said);
        assert!(
            lines.iter().all(|line| !line.contains("needs-")),
            "{lines:?}"
        );

        // Met: both run, and judged as any break is.
        let machine = "landlock=8,user-namespaces=no,sudo-on-runner=yes";
        let (finished, said) = whole_on("needs-met", &list, machine);
        assert_eq!(finished, Ok(Finished::Complete { flagged: 3 }), "{said}");
        assert!(
            said.contains("NOT CAUGHT: demo/needs-a-namespace"),
            "{said}"
        );
        assert!(!said.contains("not judged here"), "{said}");
        assert!(
            said.contains("7 break(s): 4 did what the list expects, 3 flagged."),
            "{said}"
        );

        // Every break chosen not judged: nothing run, and the run fails,
        // saying why it is not a pass.
        let only: Vec<Break> = list
            .iter()
            .filter(|one| !one.needs.is_empty())
            .cloned()
            .collect();
        let (finished, said) = whole_on("needs-only", &only, "landlock=4,user-namespaces=no");
        let refusal = finished.clone().unwrap_err();
        assert!(
            refusal.contains("every break chosen (2) needs what this machine has not")
                && refusal.ends_with("This is not a pass."),
            "{refusal}"
        );
        assert_ne!(super::super::conclusion(&finished, false).0, 0);
        assert!(said.contains("Judge it on ubuntu-24.04"), "{said}");

        // Cut into shares on the same machine, and gathered: the same lines,
        // report, verdicts and exit status as the run whole.
        for (machine, name) in [
            ("landlock=4,user-namespaces=no,sudo-on-runner=no", "unmet"),
            ("landlock=8,sudo-on-runner=yes", "met"),
        ] {
            let (finished, said_whole) = whole_on(&format!("needs-whole-{name}"), &list, machine);
            let whole_said = said_of_breaks(&said_whole);
            for of in [2, 3, 7] {
                let folder = records(&format!("needs-{name}-{of}"));
                run_shares_on(
                    &format!("needs-{name}-{of}"),
                    &list,
                    of,
                    &folder,
                    &[],
                    &[],
                    machine,
                );
                let (gathered, said) = gather(&folder, of);
                assert_eq!(gathered, finished, "{name}, {of} shares:\n{said}");
                assert_eq!(
                    super::super::conclusion(&gathered, false),
                    super::super::conclusion(&finished, false)
                );
                assert_eq!(said_of_breaks(&said), whole_said, "{name}, {of} shares");
                let block = |text: &str| {
                    text.find(" are not judged here")
                        .map(|at| text[at..].split("\n\n").next().unwrap_or("").to_owned())
                };
                assert_eq!(block(&said), block(&said_whole), "{name}, {of} shares");
                assert_eq!(
                    said.trim_end().lines().last(),
                    said_whole.trim_end().lines().last(),
                    "{name}, {of} shares"
                );
                fs::remove_dir_all(&folder).unwrap();
            }
        }

        // Every break chosen not judged, in shares: each share draws nothing
        // and ends, and the gathering fails as the run whole does.
        let folder = records("needs-only");
        run_shares_on(
            "needs-only",
            &only,
            2,
            &folder,
            &[],
            &[],
            "landlock=4,user-namespaces=no",
        );
        let (gathered, said) = gather(&folder, 2);
        assert_eq!(gathered, Err(refusal.clone()), "{said}");
        assert!(!said.contains("ended with exit status 1"), "{said}");
        fs::remove_dir_all(&folder).unwrap();
        // A share that draws no break to judge, beside one that does, ends
        // well: the run judged some.
        let mixed: Vec<Break> = list
            .iter()
            .filter(|one| !one.needs.is_empty())
            .chain(list.iter().filter(|one| one.needs.is_empty()).take(1))
            .cloned()
            .collect();
        let folder = records("needs-mixed");
        run_shares_on(
            "needs-mixed",
            &mixed,
            3,
            &folder,
            &[],
            &[],
            "landlock=4,user-namespaces=no",
        );
        let (gathered, said) = gather(&folder, 3);
        assert!(gathered.is_ok(), "{said}");
        assert!(!said.contains("ended with exit status 1"), "{said}");
        fs::remove_dir_all(&folder).unwrap();

        // Shares that judged on machines that differ are named.
        let folder = records("needs-differ");
        run_shares_on("needs-differ", &list, 2, &folder, &[1], &[], "landlock=4");
        run_shares_on(
            "needs-differ-b",
            &list,
            2,
            &folder,
            &[2],
            &[],
            "landlock=8,user-namespaces=yes",
        );
        let (gathered, said) = gather(&folder, 2);
        let error = gathered.unwrap_err();
        assert!(error.contains("machines that differ"), "{error}\n{said}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_share_is_told_its_part_and_one_with_none_of_several_runs_nothing() {
        let list = breaks("demo", KNOWN);
        let run = Run::new("take-share");
        let mut said = String::new();
        let mut state =
            shard::State::new(Shard { index: 2, of: 2 }, &run.root, &run.scratch).unwrap();
        let mine = super::super::take_share(&mut state, &list, &[], &[], &list, &mut |line| {
            said.push_str(line);
            said.push('\n');
        })
        .unwrap()
        .unwrap();
        let ids: Vec<&str> = mine.iter().map(|one| one.id.as_str()).collect();
        assert_eq!(ids, ["demo/far-over-factor", "demo/label-flipped"]);
        assert_eq!(
            said,
            "Share 2 of 2: 2 of the 5 break(s) run on this system.\n"
        );
        // Written down before anything runs: a plan, and no end.
        let record: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(run.scratch.join(shard::RECORD)).unwrap())
                .unwrap();
        assert!(record["end"].is_null(), "{record}");
        assert_eq!(record["plan"]["chosen"].as_array().unwrap().len(), 5);
        assert_eq!(record["plan"]["mine"].as_array().unwrap().len(), 2);

        // Share 3 of 4 of one break has none, and says so.
        let mut said = String::new();
        let mut state =
            shard::State::new(Shard { index: 3, of: 4 }, &run.root, &run.scratch).unwrap();
        let none =
            super::super::take_share(&mut state, &list[..1], &[], &[], &list[..1], &mut |line| {
                said.push_str(line);
                said.push('\n');
            })
            .unwrap();
        assert_eq!(none, None);
        assert!(said.contains("This share has none"), "{said}");
    }

    #[test]
    fn a_share_that_left_no_record_or_did_not_end_fails_the_gathering_and_is_named() {
        let list = breaks("demo", KNOWN);
        let records = records("missing");
        run_shares("missing", &list, 3, &records, &[2], &[3]);
        let (gathered, said) = gather(&records, 3);
        let error = gathered.unwrap_err();
        assert!(error.contains("share 2 of 3 left no record"), "{error}");
        assert!(error.contains("share 3 of 3 did not finish"), "{error}");
        assert_eq!(super::super::conclusion(&Err(error), false).0, 1);
        // What the share that ended found is still said, and the rest are
        // not run yet: none is read as a pass.
        assert!(said.contains("not run yet"), "{said}");

        // A share that failed before it chose: the record the workflow
        // marks it begun with, as it writes it, and nothing more.
        let begun = records.join("shard-record-linux-2");
        fs::create_dir_all(&begun).unwrap();
        fs::write(
            begun.join(shard::RECORD),
            "{\"shard\":2,\"of\":3,\"os\":\"linux\",\"end\":null}\n",
        )
        .unwrap();
        let error = gather(&records, 3).0.unwrap_err();
        assert!(!error.contains("share 2 of 3 left no record"), "{error}");
        assert!(
            error.contains("share 2 of 3 did not finish")
                && error.contains("failed before it chose"),
            "{error}"
        );
        fs::remove_dir_all(&records).unwrap();

        // No record at all, and no folder.
        let none = records.join("none");
        let (gathered, said) = gather(&none, 2);
        let error = gathered.unwrap_err();
        assert!(
            error.contains("share 1 of 2 left no record"),
            "{error}\n{said}"
        );
    }

    #[test]
    fn shares_of_other_code_or_another_choice_or_another_run_are_refused() {
        let list = breaks("demo", KNOWN);
        let records = records("mixed");
        run_shares("mixed", &list, 2, &records, &[], &[]);
        let second = records.join("shard-record-linux-2").join(shard::RECORD);
        let text = fs::read_to_string(&second).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();

        value["plan"]["code"] = serde_json::json!("0000000000000000");
        fs::write(&second, value.to_string()).unwrap();
        let error = gather(&records, 2).0.unwrap_err();
        assert!(error.contains("share 2 ran other code"), "{error}");

        let mut chose_more = serde_json::from_str::<serde_json::Value>(&text).unwrap();
        chose_more["plan"]["chosen"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!("demo/another"));
        fs::write(&second, chose_more.to_string()).unwrap();
        let error = gather(&records, 2).0.unwrap_err();
        assert!(error.contains("share 2 chose other breaks"), "{error}");

        // A share that says it finished, with a break of its own that has
        // no result in its record.
        let mut lost = serde_json::from_str::<serde_json::Value>(&text).unwrap();
        let id = lost["plan"]["mine"][0]["id"].as_str().unwrap().to_owned();
        lost["end"]["results"]
            .as_array_mut()
            .unwrap()
            .retain(|kept| kept["id"] != id.as_str());
        fs::write(&second, lost.to_string()).unwrap();
        let (gathered, said) = gather(&records, 2);
        let error = gathered.unwrap_err();
        assert!(
            error.contains("every share said it finished, and 1 break(s) have no result"),
            "{error}\n{said}"
        );

        // A break of share 1's run by share 2 too, and one nobody chose.
        let first_path = records.join("shard-record-linux-1").join(shard::RECORD);
        let first_record: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&first_path).unwrap()).unwrap();
        let mut twice = serde_json::from_str::<serde_json::Value>(&text).unwrap();
        let mut stranger = first_record["plan"]["mine"][0].clone();
        twice["plan"]["mine"]
            .as_array_mut()
            .unwrap()
            .push(first_record["plan"]["mine"][0].clone());
        stranger["id"] = serde_json::json!("demo/stranger");
        twice["plan"]["mine"].as_array_mut().unwrap().push(stranger);
        fs::write(&second, twice.to_string()).unwrap();
        let error = gather(&records, 2).0.unwrap_err();
        assert!(
            error.contains("was run by more than one share ([1, 2])"),
            "{error}"
        );
        assert!(
            error.contains("`demo/stranger` was run by a share and is not among the breaks chosen"),
            "{error}"
        );

        // A record of another system among them.
        let mut other_os = serde_json::from_str::<serde_json::Value>(&text).unwrap();
        other_os["os"] = serde_json::json!("plan-9");
        fs::write(&second, other_os.to_string()).unwrap();
        let error = gather(&records, 2).0.unwrap_err();
        assert!(
            error.contains("the records are of more than one system"),
            "{error}"
        );

        // Two records of one share.
        fs::write(&second, &text).unwrap();
        let again = records.join("again");
        fs::create_dir_all(&again).unwrap();
        fs::write(again.join(shard::RECORD), &text).unwrap();
        let error = gather(&records, 2).0.unwrap_err();
        assert!(error.contains("two records of share 2 of 2"), "{error}");
        fs::remove_dir_all(&again).unwrap();

        assert!(
            gather(&records, 2).0.is_ok(),
            "the records as written gather"
        );
        let error = gather(&records, 3).0.unwrap_err();
        assert!(error.contains("not of 3"), "{error}");
        fs::remove_dir_all(&records).unwrap();
    }

    #[test]
    fn a_share_whose_tests_fail_with_nothing_broken_fails_the_gathering_with_its_error() {
        let list = breaks("demo", KNOWN);
        let records = records("baseline");
        for index in 1..=2 {
            let mut run = Run::new(&format!("baseline-share-{index}"));
            if index == 2 {
                run.runner.always_failing = Some("tests::unrelated");
            }
            let mut state =
                shard::State::new(Shard { index, of: 2 }, &run.root, &run.scratch).unwrap();
            let mine = state.choose(&list, &[], &[], &list).unwrap();
            let outcome = drive(
                &run.root,
                &run.scratch,
                &mine,
                &options(),
                &mut run.runner,
                &mut || false,
                &mut |_| {},
            );
            let (status, message) = super::super::conclusion(&outcome, false);
            state.finish(&outcome, status, message.as_deref()).unwrap();
            let folder = records.join(format!("{index}"));
            fs::create_dir_all(&folder).unwrap();
            fs::copy(run.scratch.join(shard::RECORD), folder.join(shard::RECORD)).unwrap();
        }
        let error = gather(&records, 2).0.unwrap_err();
        assert!(error.contains("share 2 of 2: "), "{error}");
        assert!(error.contains("fail with nothing broken"), "{error}");
        fs::remove_dir_all(&records).unwrap();
    }

    #[test]
    fn shares_that_could_not_read_the_diff_end_as_the_run_would() {
        let records = records("no-diff");
        for index in 1..=2 {
            let run = Run::new(&format!("no-diff-share-{index}"));
            let state = shard::State::new(Shard { index, of: 2 }, &run.root, &run.scratch).unwrap();
            let outcome: Result<Finished> =
                Err(format!("{}no history here", super::super::NO_DIFF_MARK));
            let (status, message) = super::super::conclusion(&outcome, false);
            assert_eq!(status, super::super::NO_DIFF);
            state.finish(&outcome, status, message.as_deref()).unwrap();
            let folder = records.join(format!("{index}"));
            fs::create_dir_all(&folder).unwrap();
            fs::copy(run.scratch.join(shard::RECORD), folder.join(shard::RECORD)).unwrap();
        }
        let gathered = gather(&records, 2).0;
        let (status, message) = super::super::conclusion(&gathered, false);
        assert_eq!(status, super::super::NO_DIFF, "{message:?}");
        assert!(message.unwrap().contains("no history here"));

        // One share read it and the other could not: they did not run one
        // command on one tree.
        let run = Run::new("no-diff-share-read");
        let mut state =
            shard::State::new(Shard { index: 2, of: 2 }, &run.root, &run.scratch).unwrap();
        state
            .nothing("Nothing to run: no break is affected by the diff.")
            .unwrap();
        state
            .finish(&Ok(Finished::Complete { flagged: 0 }), 0, None)
            .unwrap();
        fs::copy(
            run.scratch.join(shard::RECORD),
            records.join("2").join(shard::RECORD),
        )
        .unwrap();
        let error = gather(&records, 2).0.unwrap_err();
        assert!(
            error.contains("1 share(s) could not read the diff and the others could"),
            "{error}"
        );
        fs::remove_dir_all(&records).unwrap();
    }
}
