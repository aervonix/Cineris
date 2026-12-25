//! What is already known of a failure that `try-result` or `ci-log` shows
//! (`docs/testing-and-ci.md`, "What is known of a failure").
//!
//! A failed test is named as a known flake (an open item's `- Flaky:`
//! line), as failing on the base side of the same A/B, as already failing
//! in one of the main branch's recent `ci` runs, or as none of these; a
//! tier over its time budget is shown beside the main branch's own figures.
//!
//! **It only adds words.** It is given what a command found and returns
//! text: it has no way to change a count, a verdict or an exit status, and
//! nothing that goes wrong here is an error of the command.
//!
//! **It says only what was read.** A match is of the binary, the test's name
//! and the system, all three exactly. The runs it counts are those whose
//! report for that system was read; when none was, it says that the main
//! branch could not be read and why, and never that the test does not fail
//! there.
//!
//! GitHub is asked through [`MainRuns`], once a command and only when there
//! is a failure to name, so the rest is a function of what was read.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::Result;
use crate::flaky::{self, Listed};
use crate::junit::{self, TestCase};
use crate::runs::{self, CiReport, MainRun};
use crate::tiers::{self, Os, Tier};
use crate::workspace;

/// How many of the main branch's runs are read for a system at most.
const RUNS_READ: usize = 5;

/// How many of its runs are asked about to find that many: a run of a
/// documentation change ran no test and kept no report.
const RUNS_ASKED: usize = 10;

/// How many of the main branch's runs are listed: more than are asked
/// about, since some of those listed are left out (a pull request's from a
/// branch of that name).
const RUNS_LISTED: usize = 20;

/// How many of the runs a test failed in are named.
const RUNS_NAMED: usize = 3;

/// The system a job ran on, as a failure's is told from another's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum System {
    Linux,
    /// The older runner, whose kernel has a Landlock of its own.
    Linux2204,
    Windows,
}

impl System {
    /// The system of a `try` job, `try-<runner>`.
    pub(crate) fn of_try_job(name: &str) -> Option<Self> {
        match name.strip_prefix("try-")? {
            "linux" => Some(System::Linux),
            "linux-22.04" => Some(System::Linux2204),
            // A final run's two halves of the Windows A/B.
            "windows" | "windows-system" => Some(System::Windows),
            _ => None,
        }
    }

    /// The system a job's log says it ran on, by the line GitHub opens each
    /// log with: `Image: windows-2025`.
    fn of_log(lines: &[String]) -> Option<Self> {
        let image = lines
            .iter()
            .find_map(|line| without_time(line).strip_prefix("Image: "))?
            .trim();
        if image == "ubuntu-22.04" {
            Some(System::Linux2204)
        } else if image.starts_with("ubuntu-") {
            Some(System::Linux)
        } else if image.starts_with("windows-") {
            Some(System::Windows)
        } else {
            None
        }
    }

    fn name(self) -> &'static str {
        match self {
            System::Linux => "linux",
            System::Linux2204 => "linux-22.04",
            System::Windows => "windows",
        }
    }

    /// The report of the main branch's `ci` runs that is of this system.
    fn report(self) -> Option<Os> {
        match self {
            System::Linux => Some(Os::Linux),
            System::Windows => Some(Os::Windows),
            System::Linux2204 => None,
        }
    }

    /// The system a `ci` run's report of `os` is of.
    fn of_report(os: Os) -> Self {
        match os {
            Os::Linux => System::Linux,
            Os::Windows => System::Windows,
        }
    }
}

/// A test that failed in what a command shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FailedTest {
    pub(crate) binary: String,
    pub(crate) name: String,
    /// Where it failed on the base side of an A/B: `base round 2`.
    pub(crate) base: Vec<String>,
    /// It failed somewhere else than on a base side.
    pub(crate) elsewhere: bool,
}

/// A tier over its time budget in what a command shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OverTier {
    pub(crate) tier: Tier,
    pub(crate) tests: usize,
    /// The tier's time above the start of its tests' processes.
    pub(crate) seconds: f64,
    /// The budget it was held to.
    pub(crate) budget: f64,
}

/// What failed in one job.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Failures {
    pub(crate) system: Option<System>,
    pub(crate) tests: Vec<FailedTest>,
    pub(crate) tiers: Vec<OverTier>,
}

impl Failures {
    /// Adds a failure of `binary`'s test `name` at `place` of a run
    /// (`base round 2`, `the tests`): a test is listed once, by its binary
    /// and its name.
    pub(crate) fn add(&mut self, binary: &str, name: &str, place: &str) {
        let at = self
            .tests
            .iter()
            .position(|test| test.binary == binary && test.name == name)
            .unwrap_or_else(|| {
                self.tests.push(FailedTest {
                    binary: binary.to_owned(),
                    name: name.to_owned(),
                    base: Vec::new(),
                    elsewhere: false,
                });
                self.tests.len() - 1
            });
        let test = &mut self.tests[at];
        if !place.starts_with("base ") {
            test.elsewhere = true;
        } else if !test.base.iter().any(|each| each == place) {
            test.base.push(place.to_owned());
        }
    }

    /// Adds the tiers of a report of `os` that are over their budgets.
    pub(crate) fn add_tiers(&mut self, cases: &[TestCase], os: Os) {
        for tier in Tier::ALL {
            let (tests, seconds) = figure(cases, tier);
            let budget = tier.budget(os);
            if seconds > budget {
                self.tiers.push(OverTier {
                    tier,
                    tests,
                    seconds,
                    budget,
                });
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tests.is_empty() && self.tiers.is_empty()
    }
}

/// A tier's tests in a report, and their time above the start of their
/// processes, as the tier check holds it to the budget.
fn figure(cases: &[TestCase], tier: Tier) -> (usize, f64) {
    let total = tiers::total(cases, tier, tiers::start_of(cases).0);
    (total.count, total.above_start)
}

/// The main branch's `ci` runs, as they are asked for.
pub(crate) trait MainRuns {
    /// Its latest finished runs, newest first.
    fn list(&self) -> Result<Vec<MainRun>>;
    /// The tests of `run`'s report of `os`.
    fn report(&self, run: &MainRun, os: Os) -> Report;
}

/// What came of asking for one run's report of one system.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Report {
    Read(Vec<TestCase>),
    /// The run made none.
    Never,
    /// It is older than reports are kept, and so is every run before it.
    Expired,
    /// It could not be read: why.
    Unread(String),
}

/// The main branch's runs on GitHub, each run's artifacts listed once.
#[derive(Default)]
pub(crate) struct GitHub {
    listings: RefCell<BTreeMap<u64, Result<Vec<runs::Listed>>>>,
}

impl MainRuns for GitHub {
    fn list(&self) -> Result<Vec<MainRun>> {
        runs::main_ci_runs(RUNS_LISTED)
    }

    fn report(&self, run: &MainRun, os: Os) -> Report {
        let mut listings = self.listings.borrow_mut();
        let listed = match listings
            .entry(run.id)
            .or_insert_with(|| runs::listing(run.id))
        {
            Ok(listed) => listed,
            Err(error) => return Report::Unread(error.clone()),
        };
        match runs::ci_report_of(run, os, listed, runs::now_seconds()) {
            CiReport::Kept(path) => junit::read(&path).map_or_else(Report::Unread, Report::Read),
            CiReport::Never => Report::Never,
            CiReport::Expired => Report::Expired,
            CiReport::Unread(why) => Report::Unread(why),
        }
    }
}

/// What was read of the main branch for one system.
#[derive(Debug, Default)]
struct Reading {
    /// The runs whose report was read, newest first, with its tests.
    read: Vec<(MainRun, Vec<TestCase>)>,
    /// Each run whose report could not be read, and why.
    unread: Vec<String>,
    /// How many runs made no report.
    never: usize,
    /// The runs left are older than reports are kept.
    expired: bool,
}

impl Reading {
    /// Reads at most [`RUNS_READ`] of `listed`'s reports of `os`, newest
    /// first, leaving out the run `itself`: a run is no evidence about
    /// itself.
    fn of(main: &dyn MainRuns, listed: &[MainRun], os: Os, itself: u64) -> Self {
        let mut reading = Self::default();
        let others = listed.iter().filter(|run| run.id != itself);
        for run in others.take(RUNS_ASKED) {
            if reading.read.len() + reading.unread.len() == RUNS_READ {
                break;
            }
            match main.report(run, os) {
                Report::Read(cases) => reading.read.push((run.clone(), cases)),
                Report::Never => reading.never += 1,
                Report::Unread(why) => reading.unread.push(format!("run {}: {why}", run.id)),
                Report::Expired => {
                    reading.expired = true;
                    break;
                }
            }
        }
        reading
    }

    /// Why no report was read, when none was.
    fn nothing_read(&self, system: System) -> Option<String> {
        if !self.read.is_empty() {
            return None;
        }
        Some(if let Some(why) = self.unread.first() {
            match self.unread.len() - 1 {
                0 => why.clone(),
                more => format!("{why} (and {more} more run(s))"),
            }
        } else if self.expired {
            "a run's reports are kept for 14 days, and its last runs are older".to_owned()
        } else if self.never > 0 {
            format!(
                "none of its last {} run(s) kept a report of {}",
                self.never,
                system.name()
            )
        } else {
            "it has no other finished `ci` run".to_owned()
        })
    }

    /// The runs read in which this test of this binary failed.
    fn failed(&self, test: &FailedTest) -> Vec<&MainRun> {
        self.with(test, |case| case.failed)
    }

    /// The runs read that ran it.
    fn ran(&self, test: &FailedTest) -> usize {
        self.with(test, |_| true).len()
    }

    fn with(&self, test: &FailedTest, wanted: impl Fn(&TestCase) -> bool) -> Vec<&MainRun> {
        self.read
            .iter()
            .filter(|(_, cases)| {
                cases.iter().any(|case| {
                    case.binary == test.binary && case.name == test.name && wanted(case)
                })
            })
            .map(|(run, _)| run)
            .collect()
    }

    /// What is said below the failures: the runs that were not read.
    fn left_out(&self, system: System) -> Option<String> {
        if self.read.is_empty() || self.unread.is_empty() {
            return None;
        }
        Some(format!(
            "`main` on {}: {} run(s) could not be read: {}",
            system.name(),
            self.unread.len(),
            self.unread.join("; ")
        ))
    }
}

/// `run 49413999750 (2171a96, 2026-12-14)`.
fn run_text(run: &MainRun) -> String {
    format!("run {} ({}, {})", run.id, run.sha, run.date)
}

/// The first few of `runs`, named, and how many more there are.
fn runs_text(runs: &[&MainRun]) -> String {
    let mut text = runs
        .iter()
        .take(RUNS_NAMED)
        .map(|run| run_text(run))
        .collect::<Vec<_>>()
        .join(", ");
    if runs.len() > RUNS_NAMED {
        let _ = write!(text, " and {} more", runs.len() - RUNS_NAMED);
    }
    text
}

/// What is known, for one command: the open items' flakes, and the main
/// branch as far as it was asked for.
pub(crate) struct Known<'a> {
    flakes: Vec<Listed>,
    /// Why the list of flakes is short, when it is.
    short_list: Option<String>,
    main: &'a dyn MainRuns,
    /// The run whose failures are named.
    itself: &'a dyn Fn() -> Result<u64>,
    /// The main branch's runs, once asked for, and the run itself.
    listed: Option<Result<(Vec<MainRun>, u64)>>,
    linux: Option<Reading>,
    windows: Option<Reading>,
}

impl<'a> Known<'a> {
    /// With the flakes the open items of this tree name.
    pub(crate) fn new(main: &'a dyn MainRuns, itself: &'a dyn Fn() -> Result<u64>) -> Self {
        let (flakes, short_list) = flaky::listed(&workspace::root());
        Self::with_flakes(main, itself, flakes, short_list)
    }

    pub(crate) fn with_flakes(
        main: &'a dyn MainRuns,
        itself: &'a dyn Fn() -> Result<u64>,
        flakes: Vec<Listed>,
        short_list: Option<String>,
    ) -> Self {
        Self {
            flakes,
            short_list,
            main,
            itself,
            listed: None,
            linux: None,
            windows: None,
        }
    }

    /// The main branch's reports of `os`, asked for the first time only; the
    /// error is why its runs could not be listed.
    fn reading(&mut self, os: Os) -> std::result::Result<&Reading, String> {
        let (main, itself) = (self.main, self.itself);
        let listed = self
            .listed
            .get_or_insert_with(|| Ok((main.list()?, itself()?)));
        let (listed, itself) = match listed {
            Ok((listed, itself)) => (&*listed, *itself),
            Err(error) => return Err(error.clone()),
        };
        let place = match os {
            Os::Linux => &mut self.linux,
            Os::Windows => &mut self.windows,
        };
        Ok(place.get_or_insert_with(|| Reading::of(main, listed, os, itself)))
    }

    /// The main branch's reports of `system`, with at least one read; or why
    /// there is none.
    fn main_on(&mut self, system: Option<System>) -> std::result::Result<&Reading, String> {
        let system = system.ok_or("the job's log does not say which system it ran on")?;
        let os = system.report().ok_or_else(|| {
            format!(
                "its `ci` runs run no test on {}, which only `try` and the nightly do",
                system.name()
            )
        })?;
        let reading = self.reading(os)?;
        match reading.nothing_read(system) {
            Some(why) => Err(why),
            None => Ok(reading),
        }
    }

    /// What is known of `whose` (`` `try-windows` ``) failures, as text;
    /// nothing, and nothing asked of GitHub, when it had none.
    pub(crate) fn say(&mut self, whose: &str, failures: &Failures) -> String {
        if failures.is_empty() {
            return String::new();
        }
        let system = failures.system;
        let mut text = format!(
            "Known of what {whose} shows above{} (`--no-known` leaves this out):\n",
            system.map_or_else(String::new, |system| format!(", on {}", system.name()))
        );
        for test in &failures.tests {
            let _ = writeln!(text, "  {} {}", test.binary, test.name);
            for fact in self.of_test(test, system) {
                let _ = writeln!(text, "    - {fact}");
            }
        }
        for over in &failures.tiers {
            let _ = writeln!(
                text,
                "  tier {}: {:.1} s above the start, over its budget of {:.0} s ({} tests)",
                over.tier.name(),
                over.seconds,
                over.budget,
                over.tests
            );
            let _ = writeln!(text, "    - {}", self.of_tier(over, system));
        }
        if let Some(why) = &self.short_list
            && !failures.tests.is_empty()
        {
            let _ = writeln!(text, "  (the known flakes: {why})");
        }
        if let Some(system) = system
            && let Ok(reading) = self.main_on(Some(system))
            && let Some(left_out) = reading.left_out(system)
        {
            let _ = writeln!(text, "  ({left_out})");
        }
        text.push('\n');
        text
    }

    /// What is known of one test, the best evidence first: the same run's
    /// base side, then the open items, then the main branch.
    fn of_test(&mut self, test: &FailedTest, system: Option<System>) -> Vec<String> {
        let mut facts = Vec::new();
        if !test.base.is_empty() {
            facts.push(format!(
                "failed on the base side {} in this run: {}",
                if test.elsewhere { "too" } else { "only" },
                test.base.join(", ")
            ));
        }
        // What is said of the main branch when it does not fail there opens
        // with this, for a test no open item lists.
        let mut no_flake = if self.short_list.is_some() {
            "not among the known flakes that could be read"
        } else {
            "not a known flake"
        };
        if let Some(flake) = flaky::find(&self.flakes, &test.binary, &test.name) {
            facts.push(format!(
                "a known flake: {} (an item names no system)",
                flake.file()
            ));
            no_flake = "";
        }
        let unnamed = facts.is_empty();
        let on = system.map_or("", System::name);
        let joined = |with: &'static str| if no_flake.is_empty() { "" } else { with };
        match self.main_on(system) {
            Ok(reading) => {
                let failed = reading.failed(test);
                if !failed.is_empty() {
                    facts.push(format!(
                        "already failing on `main`, on {on}: in {} of the {} run(s) read, {}",
                        failed.len(),
                        reading.read.len(),
                        runs_text(&failed)
                    ));
                    return facts;
                }
                facts.push(format!(
                    "{no_flake}{}not seen failing on `main` in {} run(s) on {on}{}{}",
                    joined(", and "),
                    reading.read.len(),
                    match reading.ran(test) {
                        0 => ", none of which ran it".to_owned(),
                        ran if ran < reading.read.len() => format!(", {ran} of which ran it"),
                        _ => String::new(),
                    },
                    match reading.unread.len() {
                        0 => String::new(),
                        unread => format!(" ({unread} more could not be read)"),
                    }
                ));
            }
            Err(why) => facts.push(format!(
                "{no_flake}{}whether it fails on `main` could not be read: {why}",
                joined("; ")
            )),
        }
        if unnamed {
            facts.extend(self.on_other_systems(test, system));
        }
        facts
    }

    /// The main branch's failures of the same test on the other systems,
    /// said as those. Nothing when a system is not known: no other can be
    /// told from it.
    fn on_other_systems(&mut self, test: &FailedTest, system: Option<System>) -> Vec<String> {
        let Some(system) = system else {
            return Vec::new();
        };
        let mut facts = Vec::new();
        for other in [Os::Linux, Os::Windows].map(System::of_report) {
            if other == system {
                continue;
            }
            let Ok(reading) = self.main_on(Some(other)) else {
                continue;
            };
            let failed = reading.failed(test);
            if !failed.is_empty() {
                facts.push(format!(
                    "on {}, another system, it fails on `main`: in {} of the {} run(s) read, {}",
                    other.name(),
                    failed.len(),
                    reading.read.len(),
                    runs_text(&failed)
                ));
            }
        }
        facts
    }

    /// The main branch's own figures of a tier, against the budget the tier
    /// was held to.
    fn of_tier(&mut self, over: &OverTier, system: Option<System>) -> String {
        let on = system.map_or("", System::name);
        let reading = match self.main_on(system) {
            Ok(reading) => reading,
            Err(why) => return format!("`main`'s own figures could not be read: {why}"),
        };
        let figures: Vec<(&MainRun, f64)> = reading
            .read
            .iter()
            .map(|(run, cases)| (run, figure(cases, over.tier)))
            .filter(|(_, (tests, _))| *tests > 0)
            .map(|(run, (_, seconds))| (run, seconds))
            .collect();
        if figures.is_empty() {
            return format!(
                "`main`'s own figures: none, no run read on {on} has a test of the tier"
            );
        }
        let beyond = figures
            .iter()
            .filter(|(_, seconds)| *seconds > over.budget)
            .count();
        format!(
            "`main` on {on}, over that budget in {beyond} of the {} run(s) read: {}",
            figures.len(),
            figures
                .iter()
                .map(|(run, seconds)| format!("{seconds:.1} s in {}", run_text(run)))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

/// A log's line without the time GitHub writes before it
/// (`2026-12-14T22:59:51.5918260Z `).
fn without_time(line: &str) -> &str {
    match line.split_once(' ') {
        Some((time, rest))
            if time.ends_with('Z')
                && time.contains('T')
                && time.starts_with(|c: char| c.is_ascii_digit()) =>
        {
            rest
        }
        _ => line,
    }
}

/// How wide nextest writes a test's status, ending at the same column.
const STATUS_WIDTH: usize = 12;

/// The test a line of nextest's says has failed, its binary and its name:
/// `        FAIL [  30.486s] (210/321) cineris-cli::system tui::sys_x`. The
/// status must be where nextest writes it: a test's own output, which
/// nextest indents, may hold such a line of another run. `tried` is that
/// the line is of the list after a run's summary, where a test that was
/// tried again has its last try's status (`TRY 2 FAIL`); before it, a try
/// that failed may yet be followed by one that passed.
fn failed_line(line: &str, tried: bool) -> Option<(&str, &str)> {
    let (left, rest) = without_time(line).split_once(" [")?;
    let status = left.trim_start();
    if left.chars().count() != STATUS_WIDTH.max(status.chars().count()) {
        return None;
    }
    let failed = match status.strip_prefix("TRY ") {
        None => {
            matches!(
                status,
                "FAIL" | "TIMEOUT" | "TMT" | "XFAIL" | "FAIL + LEAK" | "LEAK-FAIL" | "FL+LK"
            ) || status.starts_with("SIG")
                || status.starts_with("ABORT")
        }
        Some(again) => {
            let (number, status) = again.split_once(' ')?;
            if !tried || number.parse::<u32>().ok()? < 2 {
                return None;
            }
            // After a try's number nextest writes a status short: a signal by
            // its bare name (`ABRT`, `SEGV`), a leak that fails as `LKFAIL`.
            // What passed has one of these few.
            !matches!(status, "PASS" | "LEAK" | "TMPASS" | "SLOW")
        }
    };
    if !failed {
        return None;
    }
    let (_, test) = rest.split_once("s] ")?;
    let test = match test.strip_prefix('(') {
        Some(numbered) => numbered.split_once(") ")?.1,
        None => test,
    };
    let mut words = test.split_whitespace();
    match (words.next(), words.next(), words.next()) {
        (Some(binary), Some(name), None) => Some((binary, name)),
        _ => None,
    }
}

/// The side and the round an A/B's log says it runs next:
/// `== round 2 of 5: the base (main) ==` is `base round 2`.
fn side_line(line: &str) -> Option<String> {
    let rest = without_time(line).strip_prefix("== round ")?;
    let (round, rest) = rest.split_once(" of ")?;
    let (_, side) = rest.split_once(": the ")?;
    let side = ["base", "head"]
        .into_iter()
        .find(|name| side.starts_with(&format!("{name} (")))?;
    Some(format!("{side} round {round}"))
}

/// The tier a line of the tier check's table says is over its budget:
/// `  2, integration    2269   81.2 s       63.0 s    40 s  158%  FAR OVER
/// BUDGET`.
fn over_line(line: &str) -> Option<OverTier> {
    let line = without_time(line).strip_prefix("  ")?;
    let tier = Tier::ALL
        .into_iter()
        .find(|tier| line.starts_with(tier.name()))?;
    let row = line
        .strip_suffix("  FAR OVER BUDGET")
        .or_else(|| line.strip_suffix("  over budget (warning)"))?;
    let words: Vec<&str> = row[tier.name().len()..].split_whitespace().collect();
    let [tests, _, "s", seconds, "s", budget, "s", _] = words[..] else {
        return None;
    };
    Some(OverTier {
        tier,
        tests: tests.parse().ok()?,
        seconds: seconds.parse().ok()?,
        budget: budget.parse().ok()?,
    })
}

/// The failed tests and the tiers over budget that a job's log names, those
/// on a line `shown` says the command showed. Where a test failed is read
/// from the whole log all the same.
pub(crate) fn failures_in_log(lines: &[String], shown: &dyn Fn(&str) -> bool) -> Failures {
    let mut found = Failures {
        system: System::of_log(lines),
        ..Failures::default()
    };
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut place = "the log".to_owned();
    let mut summarised = false;
    for line in lines {
        if let Some(side) = side_line(line) {
            place = side;
        } else if let Some((binary, name)) = failed_line(line, summarised) {
            found.add(binary, name, &place);
            if shown(line) {
                seen.push((binary.to_owned(), name.to_owned()));
            }
        } else if let Some(over) = over_line(line) {
            if shown(line) {
                found.tiers.push(over);
            }
        } else {
            let line = without_time(line).trim_start();
            if line.starts_with("Summary [") {
                summarised = true;
            } else if line.starts_with("Nextest run ID ") {
                summarised = false;
            }
        }
    }
    found.tests.retain(|test| {
        seen.iter()
            .any(|(binary, name)| *binary == test.binary && *name == test.name)
    });
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use super::{
        Failures, Known, MainRuns, OverTier, RUNS_ASKED, RUNS_READ, Report, System, failures_in_log,
    };
    use crate::Result;
    use crate::flaky::Listed;
    use crate::junit::TestCase;
    use crate::junit::tests::case;
    use crate::runs::MainRun;
    use crate::stall::rerun::Test;
    use crate::tiers::{Os, Tier};

    /// The main branch as a test sets it: its runs, and what each one's
    /// report of a system comes to. It keeps what was asked of it.
    pub(crate) struct Fake {
        pub(crate) runs: Result<Vec<MainRun>>,
        pub(crate) reports: Vec<(u64, Os, Report)>,
        pub(crate) asked: RefCell<Vec<String>>,
    }

    impl Fake {
        /// Runs 101, 102, … newest first, with what `windows` says of each
        /// one's Windows report; no run made a Linux one.
        pub(crate) fn windows(windows: Vec<Report>) -> Self {
            let ids = 101..;
            Self {
                runs: Ok(ids
                    .clone()
                    .take(windows.len())
                    .map(|id| MainRun {
                        id,
                        sha: format!("c0ffe{id}").chars().take(7).collect(),
                        date: "2026-12-14".to_owned(),
                        created: None,
                    })
                    .collect()),
                reports: ids
                    .zip(windows)
                    .map(|(id, report)| (id, Os::Windows, report))
                    .collect(),
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl MainRuns for Fake {
        fn list(&self) -> Result<Vec<MainRun>> {
            self.asked.borrow_mut().push("the runs".to_owned());
            self.runs.clone()
        }

        fn report(&self, run: &MainRun, os: Os) -> Report {
            self.asked.borrow_mut().push(format!("{} {os:?}", run.id));
            self.reports
                .iter()
                .find(|(id, of, _)| *id == run.id && *of == os)
                .map_or(Report::Never, |(_, _, report)| report.clone())
        }
    }

    pub(crate) fn failed(binary: &str, name: &str) -> TestCase {
        TestCase {
            failed: true,
            ..case(binary, name, 0.5)
        }
    }

    pub(crate) fn flake(binary: &str, name: &str, item: &str) -> Listed {
        Listed {
            test: Test {
                binary: binary.to_owned(),
                name: name.to_owned(),
            },
            item: item.to_owned(),
        }
    }

    /// One failure of `demo::it a::b` on `system`.
    fn one(system: Option<System>) -> Failures {
        let mut failures = Failures {
            system,
            ..Failures::default()
        };
        failures.add("demo::it", "a::b", "the tests");
        failures
    }

    /// What is said of `failures` in run 7, with these flakes listed.
    fn said(main: &Fake, flakes: Vec<Listed>, failures: &Failures) -> String {
        Known::with_flakes(main, &|| Ok(7), flakes, None).say("`try-windows`", failures)
    }

    /// The lines below a failure's own.
    fn facts(text: &str) -> Vec<&str> {
        text.lines()
            .filter_map(|line| line.strip_prefix("    - "))
            .collect()
    }

    #[test]
    fn a_failure_is_named_only_by_its_binary_and_its_name_exactly() {
        let near = || {
            vec![
                failed("demo", "a::b"),
                failed("demo::it", "a::b_more"),
                failed("demo::it", "z::a::b"),
                case("demo::it", "a::b", 0.5),
            ]
        };
        let near_flakes = vec![
            flake("demo", "a::b", "another-binary"),
            flake("demo::it", "a::b_more", "another-name"),
        ];
        let main = Fake::windows(vec![Report::Read(near())]);
        let text = said(&main, near_flakes, &one(Some(System::Windows)));
        assert_eq!(
            facts(&text),
            ["not a known flake, and not seen failing on `main` in 1 run(s) on windows"],
            "{text}"
        );
        // The test itself, listed and failing there.
        let mut cases = near();
        cases.push(failed("demo::it", "a::b"));
        let main = Fake::windows(vec![Report::Read(near()), Report::Read(cases)]);
        let text = said(
            &main,
            vec![flake("demo::it", "a::b", "a-flake")],
            &one(Some(System::Windows)),
        );
        assert_eq!(
            text,
            "Known of what `try-windows` shows above, on windows (`--no-known` leaves this out):\n\
             \x20 demo::it a::b\n\
             \x20   - a known flake: docs/outstanding/a-flake.md (an item names no system)\n\
             \x20   - already failing on `main`, on windows: in 1 of the 2 run(s) read, \
             run 102 (c0ffe10, 2026-12-14)\n\n"
        );
    }

    #[test]
    fn a_failure_on_another_system_is_said_as_that_and_is_no_match() {
        let mut main = Fake::windows(vec![Report::Read(vec![failed("demo::it", "a::b")])]);
        main.reports.push((
            101,
            Os::Linux,
            Report::Read(vec![case("demo::it", "a::b", 0.1)]),
        ));
        let text = said(&main, Vec::new(), &one(Some(System::Linux)));
        assert_eq!(
            facts(&text),
            [
                "not a known flake, and not seen failing on `main` in 1 run(s) on linux",
                "on windows, another system, it fails on `main`: in 1 of the 1 run(s) read, run \
                 101 (c0ffe10, 2026-12-14)",
            ]
        );
        // The older Linux runner is a system of its own, which main's runs
        // do not test on: a failure there is not matched with Linux's.
        main.reports = vec![(
            101,
            Os::Linux,
            Report::Read(vec![failed("demo::it", "a::b")]),
        )];
        let text = said(&main, Vec::new(), &one(Some(System::Linux2204)));
        let facts = facts(&text);
        assert!(
            facts[0].starts_with(
                "not a known flake; whether it fails on `main` could not be read: its `ci` runs \
                 run no test on linux-22.04"
            ),
            "{text}"
        );
        assert!(facts[1].starts_with("on linux, another system"), "{text}");
        assert!(!text.contains("already failing"), "{text}");
    }

    #[test]
    fn main_not_read_is_said_with_why_and_never_as_not_on_main() {
        let unread = |main: &Fake, system: Option<System>, why: &str| {
            let text = said(main, Vec::new(), &one(system));
            assert!(
                facts(&text)[0].starts_with(
                    "not a known flake; whether it fails on `main` could not be read: "
                ),
                "{text}"
            );
            assert!(text.contains(why), "{why}: {text}");
            assert!(!text.contains("not seen failing"), "{text}");
        };
        let windows = Some(System::Windows);
        let mut offline = Fake::windows(Vec::new());
        offline.runs = Err("`gh run list` failed: no route".to_owned());
        unread(&offline, windows, "no route");
        unread(
            &Fake::windows(Vec::new()),
            windows,
            "no other finished `ci` run",
        );
        unread(
            &Fake::windows(vec![
                Report::Expired,
                Report::Read(vec![failed("demo::it", "a::b")]),
            ]),
            windows,
            "kept for 14 days",
        );
        unread(
            &Fake::windows(vec![Report::Never, Report::Never]),
            windows,
            "none of its last 2 run(s) kept a report of windows",
        );
        unread(
            &Fake::windows(vec![
                Report::Unread("a bad zip".to_owned()),
                Report::Unread("another".to_owned()),
            ]),
            windows,
            "run 101: a bad zip (and 1 more run(s))",
        );
        // A log that does not say its system is compared with no run.
        let main = Fake::windows(vec![Report::Read(vec![failed("demo::it", "a::b")])]);
        unread(&main, None, "does not say which system");
        // The run a job is of could not be told: it might be one of main's.
        let mut known =
            Known::with_flakes(&main, &|| Err("no such job".to_owned()), Vec::new(), None);
        let text = known.say("job 3", &one(windows));
        assert!(text.contains("could not be read: no such job"), "{text}");
        // A short list of flakes is not a list the test is not on.
        let mut known = Known::with_flakes(
            &main,
            &|| Ok(101),
            Vec::new(),
            Some("one is bad".to_owned()),
        );
        let text = known.say("`x`", &one(windows));
        assert!(
            text.contains("not among the known flakes that could be read; ")
                && text.contains("(the known flakes: one is bad)")
                && !text.contains("not a known flake"),
            "{text}"
        );
    }

    #[test]
    fn the_runs_counted_are_those_whose_report_was_read() {
        let passed = || Report::Read(vec![case("demo::it", "a::b", 0.1)]);
        let other = || Report::Read(vec![case("demo::it", "a::other", 0.1)]);
        let main = Fake::windows(vec![
            passed(),
            Report::Never,
            Report::Unread("a bad zip".to_owned()),
            other(),
            Report::Expired,
            passed(),
        ]);
        let text = said(&main, Vec::new(), &one(Some(System::Windows)));
        assert_eq!(
            facts(&text),
            [
                "not a known flake, and not seen failing on `main` in 2 run(s) on windows, 1 of \
                 which ran it (1 more could not be read)"
            ]
        );
        assert!(
            text.contains("  (`main` on windows: 1 run(s) could not be read: run 103: a bad zip)"),
            "{text}"
        );
        // A test main does not have yet.
        let main = Fake::windows(vec![other(), other()]);
        let text = said(&main, Vec::new(), &one(Some(System::Windows)));
        assert!(
            text.contains("in 2 run(s) on windows, none of which ran it"),
            "{text}"
        );
    }

    #[test]
    fn a_run_is_no_evidence_about_itself() {
        let main = Fake::windows(vec![
            Report::Read(vec![failed("demo::it", "a::b")]),
            Report::Read(vec![case("demo::it", "a::b", 0.1)]),
        ]);
        let mut known = Known::with_flakes(&main, &|| Ok(101), Vec::new(), None);
        let text = known.say("`test-windows`", &one(Some(System::Windows)));
        assert_eq!(
            facts(&text),
            ["not a known flake, and not seen failing on `main` in 1 run(s) on windows"]
        );
    }

    #[test]
    fn main_is_asked_once_a_command_a_few_runs_and_only_for_a_failure() {
        let passed = || Report::Read(vec![case("demo::it", "a::b", 0.1)]);
        let main = Fake::windows((0..20).map(|_| passed()).collect());
        let mut known = Known::with_flakes(&main, &|| Ok(7), Vec::new(), None);
        let none = Failures {
            system: Some(System::Windows),
            ..Failures::default()
        };
        assert_eq!(known.say("`try-windows`", &none), "");
        assert!(main.asked.borrow().is_empty(), "no failure, nothing asked");
        for _ in 0..2 {
            known.say("`try-windows`", &one(Some(System::Windows)));
        }
        let asked = main.asked.borrow().clone();
        let of = |what: &str| asked.iter().filter(|each| each.ends_with(what)).count();
        assert_eq!(of("the runs"), 1, "{asked:?}");
        assert_eq!(of("Windows"), RUNS_READ, "{asked:?}");
        // The other system is looked at for a failure nothing explains, and
        // a run that kept no report is not asked about for ever.
        assert_eq!(of("Linux"), RUNS_ASKED, "{asked:?}");
        // A failure that is explained asks nothing of the other system.
        let main = Fake::windows(vec![Report::Read(vec![failed("demo::it", "a::b")])]);
        said(&main, Vec::new(), &one(Some(System::Windows)));
        assert_eq!(*main.asked.borrow(), ["the runs", "101 Windows"]);
    }

    #[test]
    fn the_base_side_of_the_same_run_comes_first() {
        let main = Fake::windows(vec![Report::Read(vec![failed("demo::it", "a::b")])]);
        let mut failures = one(Some(System::Windows));
        failures.add("demo::it", "a::b", "base round 2");
        failures.add("demo::it", "a::b", "base job round 3");
        failures.add("demo::it", "a::c", "base round 1");
        failures.add("demo::it", "a::d", "head round 1");
        let text = said(&main, vec![flake("demo::it", "a::b", "a-flake")], &failures);
        let facts = facts(&text);
        assert_eq!(
            facts[0],
            "failed on the base side too in this run: base round 2, base job round 3"
        );
        assert!(facts[1].starts_with("a known flake: "), "{text}");
        assert!(facts[2].starts_with("already failing on `main`"), "{text}");
        assert_eq!(
            facts[3..5],
            [
                "failed on the base side only in this run: base round 1",
                "not a known flake, and not seen failing on `main` in 1 run(s) on windows, none \
                 of which ran it",
            ]
        );
        assert!(facts[5].starts_with("not a known flake, and "), "{text}");
    }

    #[test]
    fn a_flake_is_said_with_what_was_read_of_main_too() {
        let flakes = || vec![flake("demo::it", "a::b", "a-flake")];
        let of = |main: &Fake| {
            let text = said(main, flakes(), &one(Some(System::Windows)));
            facts(&text)[1].to_owned()
        };
        let passed = Report::Read(vec![case("demo::it", "a::b", 0.1)]);
        assert_eq!(
            of(&Fake::windows(vec![passed])),
            "not seen failing on `main` in 1 run(s) on windows"
        );
        assert_eq!(
            of(&Fake::windows(vec![Report::Unread("a bad zip".to_owned())])),
            "whether it fails on `main` could not be read: run 101: a bad zip"
        );
    }

    /// A report whose integration tests take `seconds` above the start.
    fn integration(seconds: f64) -> Report {
        let mut cases: Vec<TestCase> = (0..200)
            .map(|at| case("demo", &format!("u{at}"), 0.01))
            .collect();
        cases.push(case("demo::it", "slow", seconds + 0.01));
        Report::Read(cases)
    }

    #[test]
    fn a_tier_over_its_budget_is_shown_beside_mains_own_figures_on_that_system() {
        let budget = Tier::Integration.budget(Os::Windows);
        let mut main = Fake::windows(vec![
            integration(budget + 21.0),
            integration(budget - 5.0),
            Report::Read(vec![case("demo", "unit", 0.1)]),
        ]);
        main.reports.push((101, Os::Linux, integration(1.0)));
        let mut failures = Failures {
            system: Some(System::Windows),
            ..Failures::default()
        };
        let Report::Read(cases) = integration(budget + 30.0) else {
            unreachable!()
        };
        failures.add_tiers(&cases, Os::Windows);
        assert_eq!(failures.tiers.len(), 1, "the tier over its budget alone");
        let text = said(&main, Vec::new(), &failures);
        assert!(
            text.contains(&format!(
                "  tier 2, integration: {:.1} s above the start, over its budget of {budget:.0} s \
                 (1 tests)\n    - `main` on windows, over that budget in 1 of the 2 run(s) read: \
                 {:.1} s in run 101 (c0ffe10, 2026-12-14), {:.1} s in run 102 (c0ffe10, \
                 2026-12-14)\n",
                budget + 30.0,
                budget + 21.0,
                budget - 5.0
            )),
            "{text}"
        );
        // None read: said so.
        let text = said(&Fake::windows(vec![Report::Expired]), Vec::new(), &failures);
        assert!(
            text.contains("- `main`'s own figures could not be read: a run's reports"),
            "{text}"
        );
    }

    #[test]
    fn a_log_names_a_failed_test_by_nextests_own_line_and_the_side_it_ran_on() {
        let log = "\
2026-12-05T23:34:53.0816870Z Image: windows-2025-vs2026
2026-12-05T23:41:37.0070570Z == round 1 of 5: the base (main) ==
2026-12-05T23:41:37.7744364Z  Nextest run ID 6155dbf2 with nextest profile: ci
2026-12-05T23:44:04.0184300Z         FAIL [   1.266s] (162/321) demo::it changes::sys_git
2026-12-05T23:44:04.0187869Z     test changes::sys_git ... FAILED
2026-12-05T23:44:04.0187870Z             FAIL [   0.100s] (1/2) demo::it printed::by_a_test
2026-12-05T23:44:05.0184300Z   TRY 1 FAIL [   1.000s] (163/321) demo::it timing::passes_again
2026-12-05T23:44:06.0184300Z   TRY 2 PASS [   1.000s] (163/321) demo::it timing::passes_again
2026-12-05T23:44:07.0184300Z         PASS [   1.000s] (164/321) demo::it fine
2026-12-05T23:44:58.9697609Z      Summary [  91.121s] 321 tests run: 319 passed, 1 failed
2026-12-05T23:44:58.9950959Z         FAIL [   1.266s] (162/321) demo::it changes::sys_git
2026-12-05T23:44:58.9950960Z   TRY 2 FAIL [   1.266s] (165/321) demo::it timing::fails_twice
2026-12-05T23:44:58.9950961Z   TRY 2 ABRT [   1.266s] (166/321) demo::it timing::aborts_twice
2026-12-05T23:44:58.9950962Z TRY 2 LKFAIL [   1.266s] (167/321) demo::it timing::leaks_twice
2026-12-05T23:44:58.9950963Z TRY 2 TMPASS [   1.266s] (168/321) demo::it timing::is_slow_and_passes
2026-12-05T23:44:59.0129774Z == round 1 of 5: the head (this tree) ==
2026-12-05T23:44:59.7585595Z  Nextest run ID 2e7b7e36 with nextest profile: ci
2026-12-05T23:45:00.0184300Z      TIMEOUT [  10.000s] (9/321) demo a::hangs
2026-12-05T23:45:00.0184301Z      SIGABRT [   0.100s] ( 10/321) demo a::aborts
2026-12-05T23:45:01.0184300Z   TRY 2 FAIL [   1.000s] (163/321) demo::it timing::may_pass_on_its_third
2026-12-05T23:45:02.4059423Z   1, unit           4290   61.2 s       31.1 s    25 s  125%  over budget (warning)
2026-12-05T23:45:02.4060562Z   2, integration    2269   87.9 s       72.1 s    40 s  180%  FAR OVER BUDGET
2026-12-05T23:45:02.4060563Z   3, system          336   45.3 s       42.7 s    90 s   47%
";
        let lines = crate::ci_log::log_lines(log);
        let found = failures_in_log(&lines, &|_| true);
        assert_eq!(found.system, Some(System::Windows));
        let tests: Vec<(&str, &str, &[String], bool)> = found
            .tests
            .iter()
            .map(|test| {
                (
                    test.binary.as_str(),
                    test.name.as_str(),
                    test.base.as_slice(),
                    test.elsewhere,
                )
            })
            .collect();
        let base = ["base round 1".to_owned()];
        assert_eq!(
            tests,
            [
                ("demo::it", "changes::sys_git", &base[..], false),
                ("demo::it", "timing::fails_twice", &base[..], false),
                ("demo::it", "timing::aborts_twice", &base[..], false),
                ("demo::it", "timing::leaks_twice", &base[..], false),
                ("demo", "a::hangs", &[][..], true),
                ("demo", "a::aborts", &[][..], true),
            ]
        );
        assert_eq!(
            found.tiers,
            [
                OverTier {
                    tier: Tier::Unit,
                    tests: 4290,
                    seconds: 31.1,
                    budget: 25.0
                },
                OverTier {
                    tier: Tier::Integration,
                    tests: 2269,
                    seconds: 72.1,
                    budget: 40.0
                },
            ]
        );
        // Only what the command showed is named.
        let found = failures_in_log(&lines, &|line| line.contains("hangs"));
        assert_eq!(found.tests.len(), 1);
        assert_eq!(found.tests[0].name, "a::hangs");
        assert!(found.tiers.is_empty());
    }

    #[test]
    fn a_system_is_told_by_the_runner_and_no_other_way() {
        let of = |line: &str| System::of_log(&[format!("2026-12-05T23:34:53.0816870Z {line}")]);
        assert_eq!(of("Image: ubuntu-26.04"), Some(System::Linux));
        assert_eq!(of("Image: ubuntu-22.04"), Some(System::Linux2204));
        assert_eq!(of("Image: windows-2025"), Some(System::Windows));
        assert_eq!(of("Image: macos-15"), None);
        assert_eq!(of("the windows job"), None);
        assert_eq!(System::of_try_job("try-linux"), Some(System::Linux));
        assert_eq!(
            System::of_try_job("try-linux-22.04"),
            Some(System::Linux2204)
        );
        assert_eq!(System::of_try_job("try-windows"), Some(System::Windows));
        assert_eq!(
            System::of_try_job("try-windows-system"),
            Some(System::Windows)
        );
        assert_eq!(System::of_try_job("shard-windows-1"), None);
        // Each job a final run has, one added later included.
        for name in crate::try_run::final_jobs() {
            assert!(System::of_try_job(&name).is_some(), "{name}");
        }
    }
}
