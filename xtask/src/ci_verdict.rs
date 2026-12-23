//! What a blocking test job came to, said to the workflow in a word
//! (`docs/testing-and-ci.md`, "Each pull request's binary size").
//!
//! A tier past its time's failure line fails its job, and says nothing of
//! whether the tree builds or its tests pass. The pull request's size job
//! (`pr-size` in `.github/workflows/ci.yml`) therefore runs after a job
//! that failed on a tier's time alone, and after no other failure. The
//! workflow cannot tell the two apart from a red job, so `cargo xtask ci
//! test` states it, as the output [`OUTPUT`] of the step that runs it:
//!
//! - `passed`: every step of the job's command succeeded;
//! - `only-time`: every step but the tier budgets succeeded, and that one
//!   read a whole report, with tests of each tier it judges and none that
//!   failed, and found a tier past its failure line;
//! - `failed`: anything else. It is said before the steps run too, so that
//!   a run that was cut off, or that broke, leaves it behind.
//!
//! The workflow takes `only-time` for a job that failed, and nothing else:
//! an output that is missing, empty or another word skips the size job.

use std::cell::Cell;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::Result;
use crate::tiers::Checked;

/// The name of the job's step that holds the tiers to their budgets.
pub(crate) const TIER_BUDGETS: &str = "tier budgets";

/// The step output the verdict is written to.
const OUTPUT: &str = "verdict";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Passed,
    OnlyTime,
    Failed,
}

impl Verdict {
    /// The word the workflow reads.
    fn word(self) -> &'static str {
        match self {
            Verdict::Passed => "passed",
            Verdict::OnlyTime => "only-time",
            Verdict::Failed => "failed",
        }
    }
}

/// Whether the tier budgets' step failed on a tier's time and on nothing
/// else (`tiers::Refused::only_time`): noted by the step, read once every step
/// has run.
#[derive(Clone, Default)]
pub(crate) struct OnlyTime(Rc<Cell<bool>>);

impl OnlyTime {
    /// Notes why the tier check failed, if it did, and gives its result as
    /// a step's.
    pub(crate) fn note(&self, checked: Checked) -> Result<()> {
        checked.map_err(|refused| {
            self.0.set(refused.only_time);
            refused.message
        })
    }
}

/// The verdict on a job whose steps named in `failed` failed.
fn of(failed: &[&str], time: &OnlyTime) -> Verdict {
    match failed {
        [] => Verdict::Passed,
        [TIER_BUDGETS] if time.0.get() => Verdict::OnlyTime,
        _ => Verdict::Failed,
    }
}

/// Where GitHub Actions reads a step's outputs; `None` outside it.
pub(crate) fn output_file() -> Option<PathBuf> {
    std::env::var_os("GITHUB_OUTPUT").map(PathBuf::from)
}

/// Runs a blocking test job's steps with `run`, which gives the names of
/// those that failed, and writes what they came to in `output`: "failed"
/// before anything runs, so that a run that never ends leaves that behind
/// it, and the verdict once every step has run.
pub(crate) fn run(
    output: Option<&Path>,
    time: &OnlyTime,
    run: impl FnOnce() -> Vec<&'static str>,
) -> Vec<&'static str> {
    say(output, Verdict::Failed);
    let failed = run();
    say(output, of(&failed, time));
    failed
}

/// Writes the verdict to `output`, over any written before it; nothing with
/// no file to write to. A verdict that cannot be written is said and
/// changes nothing else: the size job is then skipped.
fn say(output: Option<&Path>, verdict: Verdict) {
    let Some(path) = output else {
        return;
    };
    if let Err(error) = write(path, verdict) {
        println!("warning: the job's verdict was not written for the size job: {error}");
    }
}

fn write(path: &Path, verdict: Verdict) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)?;
    // One write, on a line of its own whatever the file ends in.
    file.write_all(format!("\n{OUTPUT}={}\n", verdict.word()).as_bytes())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::tiers::Refused;

    fn refused(only_time: bool) -> Checked {
        Err(Refused {
            message: "tier 3".to_owned(),
            only_time,
        })
    }

    #[test]
    fn only_the_tier_budgets_failing_on_time_alone_is_only_time() {
        let time = OnlyTime::default();
        assert_eq!(of(&[], &time), Verdict::Passed);
        assert_eq!(time.note(refused(true)), Err("tier 3".to_owned()));
        assert_eq!(of(&[TIER_BUDGETS], &time), Verdict::OnlyTime);
        // A test failed beside the tier's time, or the start probe did, or
        // the archive was not extracted, or the build failed.
        for other in [
            "run tiers 1 and 2",
            "run the system tests",
            "measure the start of a test's process",
            "extract the tests",
            "build tests",
            "skipped tests",
        ] {
            assert_eq!(of(&[other, TIER_BUDGETS], &time), Verdict::Failed);
            assert_eq!(of(&[other], &time), Verdict::Failed, "{other}");
        }
        // The tier check failed for another reason: no report, a tier that
        // ran no test, a probe that failed.
        let other = OnlyTime::default();
        assert_eq!(other.note(refused(false)), Err("tier 3".to_owned()));
        assert_eq!(of(&[TIER_BUDGETS], &other), Verdict::Failed);
        // And a tier check that never ran said nothing.
        assert_eq!(of(&[TIER_BUDGETS], &OnlyTime::default()), Verdict::Failed);
    }

    #[test]
    fn the_last_verdict_written_is_the_steps_output() {
        let path = std::env::temp_dir().join(format!("xtask-ci-verdict-{}", std::process::id()));
        // What a test of the run left there, with no line end.
        std::fs::write(&path, "verdict=passed").unwrap();
        write(&path, Verdict::Failed).unwrap();
        write(&path, Verdict::OnlyTime).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(
            lines,
            ["verdict=passed", "verdict=failed", "verdict=only-time"]
        );
    }

    #[test]
    fn a_job_says_failed_while_it_runs_and_its_verdict_once_it_has() {
        let path =
            std::env::temp_dir().join(format!("xtask-ci-verdict-run-{}", std::process::id()));
        let last = || {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            text.lines()
                .rev()
                .find(|line| !line.is_empty())
                .unwrap_or_default()
                .to_owned()
        };
        for (failed, only_time, said) in [
            (vec![], false, "verdict=passed"),
            (vec![TIER_BUDGETS], true, "verdict=only-time"),
            (vec![TIER_BUDGETS], false, "verdict=failed"),
            (
                vec!["run the system tests", TIER_BUDGETS],
                true,
                "verdict=failed",
            ),
        ] {
            let _ = std::fs::remove_file(&path);
            let time = OnlyTime::default();
            let named = run(Some(&path), &time, || {
                assert_eq!(last(), "verdict=failed", "while the steps run");
                if !failed.is_empty() {
                    let _ = time.note(refused(only_time));
                }
                failed.clone()
            });
            assert_eq!(named, failed);
            assert_eq!(last(), said, "{failed:?}");
        }
        std::fs::remove_file(&path).unwrap();
    }

    // ------------------------------------ the workflow's side of it

    /// A value of GitHub's expressions, as much of them as `ci.yml` uses.
    #[derive(Clone, Debug, PartialEq)]
    enum Value {
        Text(String),
        Is(bool),
    }

    impl Value {
        fn truth(&self) -> bool {
            match self {
                Value::Text(text) => !text.is_empty(),
                Value::Is(is) => *is,
            }
        }
    }

    /// An expression read by its tokens: `||`, `&&`, `==`, `!=`, `!`,
    /// parentheses, text in quotes, the status functions and the contexts'
    /// names. A name the context lacks is empty text, as GitHub has it. As
    /// GitHub does, `success()` is added to a condition that names no
    /// status function.
    struct Expression<'a> {
        tokens: Vec<String>,
        at: usize,
        context: &'a BTreeMap<String, String>,
        cancelled: bool,
        /// What `success()` looks at: the jobs a job needs, or the steps
        /// before a step.
        passed: bool,
    }

    impl Expression<'_> {
        fn next_is(&mut self, token: &str) -> bool {
            let is = self.tokens.get(self.at).is_some_and(|next| next == token);
            self.at += usize::from(is);
            is
        }

        fn either(&mut self) -> Value {
            let mut left = self.both();
            while self.next_is("||") {
                let right = self.both();
                left = Value::Is(left.truth() || right.truth());
            }
            left
        }

        fn both(&mut self) -> Value {
            let mut left = self.compared();
            while self.next_is("&&") {
                let right = self.compared();
                left = Value::Is(left.truth() && right.truth());
            }
            left
        }

        fn compared(&mut self) -> Value {
            let left = self.one();
            if self.next_is("==") {
                let right = self.one();
                return Value::Is(left == right);
            }
            if self.next_is("!=") {
                let right = self.one();
                return Value::Is(left != right);
            }
            left
        }

        fn one(&mut self) -> Value {
            if self.next_is("!") {
                return Value::Is(!self.one().truth());
            }
            if self.next_is("(") {
                let inner = self.either();
                assert!(self.next_is(")"), "{:?} at {}", self.tokens, self.at);
                return inner;
            }
            let token = self.tokens[self.at].clone();
            self.at += 1;
            if let Some(text) = token.strip_prefix('\'') {
                return Value::Text(text.to_owned());
            }
            if self.next_is("(") {
                assert!(self.next_is(")"), "{token} takes no argument here");
                return Value::Is(match token.as_str() {
                    "cancelled" => self.cancelled,
                    "always" => true,
                    "success" => !self.cancelled && self.passed,
                    "failure" => !self.cancelled && !self.passed,
                    other => panic!("the function {other} is not known here"),
                });
            }
            Value::Text(self.context.get(&token).cloned().unwrap_or_default())
        }
    }

    fn tokens(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut rest = text.trim_start();
        while let Some(first) = rest.chars().next() {
            let length = if first == '\'' {
                let end = 1 + rest[1..].find('\'').unwrap();
                // The text with its opening quote, to tell it from a name.
                found.push(rest[..end].to_owned());
                rest = rest[end + 1..].trim_start();
                continue;
            } else if ["||", "&&", "==", "!="]
                .iter()
                .any(|two| rest.starts_with(two))
            {
                2
            } else if "!()".contains(first) {
                1
            } else {
                rest.find(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)))
                    .unwrap_or(rest.len())
            };
            assert!(length > 0, "not read: {rest}");
            found.push(rest[..length].to_owned());
            rest = rest[length..].trim_start();
        }
        found
    }

    /// Whether a job's or a step's condition holds in `context`, in a run
    /// that was `cancelled` or not, after jobs or steps that `passed`.
    fn holds(
        condition: &str,
        context: &BTreeMap<String, String>,
        cancelled: bool,
        passed: bool,
    ) -> bool {
        let condition = condition
            .trim()
            .strip_prefix("${{")
            .and_then(|rest| rest.strip_suffix("}}"))
            .unwrap_or(condition);
        let tokens = tokens(condition);
        let names_status = ["success", "failure", "cancelled", "always"]
            .iter()
            .any(|status| tokens.windows(2).any(|two| two == [*status, "("]));
        let count = tokens.len();
        let mut expression = Expression {
            tokens,
            at: 0,
            context,
            cancelled,
            passed,
        };
        let value = expression.either().truth();
        assert_eq!(expression.at, count, "read to its end: {condition}");
        value && (names_status || (!cancelled && passed))
    }

    fn workflow() -> String {
        std::fs::read_to_string(crate::workspace::root().join(".github/workflows/ci.yml"))
            .unwrap()
            .replace("\r\n", "\n")
    }

    /// The lines of the job `id`, without its comments.
    fn job(workflow: &str, id: &str) -> String {
        let (_, rest) = workflow.split_once(&format!("\n  {id}:\n")).unwrap();
        let mut found = String::new();
        for line in rest.lines() {
            let indent = line.len() - line.trim_start().len();
            if !line.trim().is_empty() && indent <= 2 {
                break;
            }
            if !line.trim_start().starts_with('#') {
                found.push_str(line);
                found.push('\n');
            }
        }
        found
    }

    /// The value of the first `key:` at `indent` in `text`: the rest of its
    /// line, or, for a folded block, the lines below it joined.
    fn value(text: &str, indent: usize, key: &str) -> String {
        let start = format!("{}{key}: ", " ".repeat(indent));
        let mut lines = text.lines();
        let first = lines
            .by_ref()
            .find_map(|line| line.strip_prefix(&start))
            .unwrap_or_else(|| panic!("no `{key}` in:\n{text}"));
        if first != ">-" {
            return first.to_owned();
        }
        lines
            .take_while(|line| line.len() - line.trim_start().len() > indent)
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The step of a job named `name`, to the next step.
    fn step(job: &str, name: &str) -> String {
        let (_, rest) = job.split_once(&format!("- name: {name}\n")).unwrap();
        rest.split("\n      - ").next().unwrap().to_owned()
    }

    /// How one of the test jobs went: how GitHub says it ended, and the
    /// word its outputs carry.
    type Ended = (&'static str, &'static str);

    const PASSED: Ended = ("success", "passed");
    const TIME: Ended = ("failure", "only-time");
    const TEST_FAILED: Ended = ("failure", "failed");
    /// Red with nothing stated: a step before the tests or after them
    /// failed, or the job was cut off.
    const SILENT: Ended = ("failure", "");

    /// Whether `pr-size` runs, by `ci.yml`'s own condition, when the
    /// required jobs ended so. A matrix job's result is the worst of its
    /// legs'.
    fn size_runs(lint: &str, build: &str, linux: Ended, tiers: Ended, system: Ended) -> bool {
        let condition = value(&job(&workflow(), "pr-size"), 4, "if");
        let windows = if tiers.0 == "success" {
            system.0
        } else {
            tiers.0
        };
        let context: BTreeMap<String, String> = [
            ("github.event_name", "pull_request"),
            ("needs.lint.result", lint),
            ("needs.build-windows.result", build),
            ("needs.test.result", linux.0),
            ("needs.test.outputs.linux", linux.1),
            ("needs.test-windows.result", windows),
            ("needs.test-windows.outputs.tiers", tiers.1),
            ("needs.test-windows.outputs.system", system.1),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        let passed = [lint, build, linux.0, windows]
            .iter()
            .all(|result| *result == "success");
        assert!(
            !holds(&condition, &context, true, passed),
            "a cancelled run starts no size job"
        );
        let mut pushed = context.clone();
        pushed.insert("github.event_name".to_owned(), "push".to_owned());
        assert!(
            !holds(&condition, &pushed, false, passed),
            "a pull request's job"
        );
        holds(&condition, &context, false, passed)
    }

    #[test]
    fn the_size_job_runs_after_a_pass_and_after_a_tiers_time_alone() {
        let ok = "success";
        assert!(size_runs(ok, ok, PASSED, PASSED, PASSED));
        // A documentation-only pull request: every job passes, and states
        // nothing.
        let quiet = ("success", "");
        assert!(size_runs(ok, ok, quiet, quiet, quiet));
        // Each job's time alone, and several together.
        assert!(size_runs(ok, ok, TIME, PASSED, PASSED), "Linux");
        assert!(size_runs(ok, ok, PASSED, TIME, PASSED), "Windows' tiers");
        assert!(size_runs(ok, ok, PASSED, PASSED, TIME), "Windows' system");
        assert!(size_runs(ok, ok, PASSED, TIME, TIME));
        assert!(size_runs(ok, ok, TIME, TIME, TIME));
    }

    #[test]
    fn the_size_job_is_skipped_after_any_other_failure() {
        let ok = "success";
        for bad in ["failure", "cancelled", "skipped", ""] {
            assert!(!size_runs(bad, ok, PASSED, PASSED, PASSED), "lint {bad}");
            assert!(!size_runs(bad, ok, TIME, TIME, TIME), "lint {bad}");
            assert!(!size_runs(ok, bad, PASSED, PASSED, PASSED), "build {bad}");
            assert!(!size_runs(ok, bad, TIME, TIME, TIME), "build {bad}");
        }
        // A test failed, alone or beside a tier's time in its own job or
        // another; a job that is red and stated nothing; one that says it
        // passed and is red for a step after its tests; one cut off at its
        // time limit, which never came to the step that states it.
        let said_passed = ("failure", "passed");
        let cut_off = ("cancelled", "");
        let odd = ("failure", "only-time-maybe");
        for bad in [TEST_FAILED, SILENT, cut_off, odd] {
            for other in [PASSED, TIME] {
                assert!(!size_runs(ok, ok, bad, other, other), "Linux {bad:?}");
                assert!(!size_runs(ok, ok, other, bad, other), "tiers {bad:?}");
                assert!(!size_runs(ok, ok, other, other, bad), "system {bad:?}");
            }
        }
        assert!(!size_runs(ok, ok, said_passed, PASSED, PASSED));
        // Windows' tests are red, and neither part says it was a tier's time.
        assert!(!size_runs(ok, ok, PASSED, said_passed, PASSED));
        assert!(!size_runs(ok, ok, PASSED, PASSED, said_passed));
        assert!(!size_runs(ok, ok, TIME, said_passed, said_passed));
        assert!(!size_runs(ok, ok, ("cancelled", "only-time"), TIME, TIME));
        // One part of Windows' tests failed on time, and the other said
        // nothing.
        assert!(!size_runs(ok, ok, PASSED, TIME, SILENT));
        assert!(!size_runs(ok, ok, PASSED, SILENT, TIME));
    }

    /// The words are the ones the workflow compares with, and each job
    /// hands on the verdict of its own step, last and only when every other
    /// step of it that runs after the tests passed.
    #[test]
    fn each_test_job_hands_its_verdict_on_from_its_last_step() {
        let workflow = workflow();
        for (id, outputs, say) in [
            (
                "test",
                "      linux: ${{ steps.verdict.outputs.linux }}\n",
                "echo \"linux=$VERDICT\" >> \"$GITHUB_OUTPUT\"",
            ),
            (
                "test-windows",
                "      tiers: ${{ steps.verdict.outputs.tiers }}\n      \
                 system: ${{ steps.verdict.outputs.system }}\n",
                "echo \"$PART=$VERDICT\" >> \"$GITHUB_OUTPUT\"",
            ),
        ] {
            let job = job(&workflow, id);
            assert!(job.contains(&format!("    outputs:\n{outputs}")), "{job}");
            assert!(step(&job, "Tests").contains("        id: tests\n"), "{job}");
            assert!(
                step(&job, "Keep the JUnit report").contains("        id: report\n"),
                "{job}"
            );
            let last = job.rsplit("\n      - ").next().unwrap();
            assert!(last.starts_with("name: Hand on what the tests came to\n"));
            assert_eq!(value(last, 8, "id"), "verdict");
            assert_eq!(value(last, 8, "run"), say);
            assert_eq!(
                value(last, 10, "VERDICT"),
                format!("${{{{ steps.tests.outputs.{OUTPUT} }}}}")
            );
            let condition = value(last, 8, "if");
            let after = |verdict: Verdict, report: &str, cancelled, passed| {
                let context = [
                    ("steps.report.outcome", report),
                    ("steps.tests.outputs.verdict", verdict.word()),
                ]
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect();
                holds(&condition, &context, cancelled, passed)
            };
            let (passed, time) = (Verdict::Passed, Verdict::OnlyTime);
            assert!(after(passed, "success", false, true), "{condition}");
            assert!(after(time, "success", false, false), "{condition}");
            // Its tests passed, and a step after them failed: red for
            // another reason, and nothing is said.
            assert!(!after(passed, "success", false, false), "{condition}");
            for (verdict, passes) in [(passed, true), (time, false)] {
                assert!(!after(verdict, "success", true, passes), "cut off");
                assert!(!after(verdict, "failure", false, false), "{condition}");
                assert!(!after(verdict, "skipped", false, passes), "{condition}");
            }
        }
        assert_eq!(
            value(&job(&workflow, "test-windows"), 10, "PART"),
            "${{ matrix.part }}"
        );
        // A job the condition reads and `needs` does not name has an empty
        // result, and the size would never be measured.
        assert_eq!(
            value(&job(&workflow, "pr-size"), 4, "needs"),
            "[lint, test, build-windows, test-windows]"
        );
        let condition = value(&job(&workflow, "pr-size"), 4, "if");
        for verdict in [Verdict::Passed, Verdict::OnlyTime] {
            assert!(condition.contains(&format!("'{}'", verdict.word())));
        }
    }
}
