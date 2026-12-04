//! What the checks found, as the child writes it and the core reads it
//! (step 29's design, section 2, "The core trusts nothing in the
//! report").
//!
//! The report is JSON, read strictly within [`MAX_BYTES`]: every object
//! refuses a field it does not know. Its shape is a contract between a
//! build's child and the same build's core; a field added is a field both
//! sides know.

use cineris_base::visible::visible_to_the_model;
use serde::{Deserialize, Serialize};

#[cfg(feature = "scripts")]
use super::Expect;
use super::cut;
use crate::cache::Entry;
use crate::folder::Snapshot;
use crate::manifest::Manifest;
use crate::registration::Registration;

/// The most bytes a report is, written; and the most read.
pub const MAX_BYTES: usize = 256 * 1024;
/// The most bytes of what a registration is as JSON that a report carries:
/// what it registered is never cut, so one larger than this is refused.
pub const MAX_REGISTRATION_BYTES: usize = 192 * 1024;
/// The most bytes of one item a test's outcome keeps: its result, its
/// error, an expectation.
pub const ITEM_BYTES: usize = 2048;
/// The most bytes of one item of the words for the model.
pub const WORDS_ITEM_BYTES: usize = 2048;
/// The most bytes of the words for the model in all.
pub const WORDS_BYTES: usize = 16 * 1024;
/// The most calls one test's outcome counts, those left out included: more
/// than a test's script can make in its time within the child's memory, so
/// a report that counts more is a forgery.
pub const MAX_CALLS: usize = 1 << 24;

/// What the checks found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// How the proposal and its main module's first evaluation went.
    pub evaluation: Evaluation,
    /// What the main module registered, when it was evaluated and its
    /// registration taken.
    pub registration: Option<Registration>,
    /// Each test's outcome, in the order the tests were given.
    pub tests: Vec<TestOutcome>,
    /// How many tests' outcomes were left out to keep the report within
    /// [`MAX_BYTES`].
    #[serde(default)]
    pub tests_left_out: usize,
}

/// How the evaluation went. Every text in it is the child's: a claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case", tag = "outcome")]
pub enum Evaluation {
    /// It registered, and what it registered passed the checks.
    Registered,
    /// The proposal broke one of its rules (`crate::proposal`).
    Proposal {
        /// Why.
        reason: String,
    },
    /// The manifest was refused, or does not fit the proposal.
    Manifest {
        /// Why, in the strict reader's words.
        reason: String,
    },
    /// A module did not parse.
    Syntax {
        /// The file, relative to the extension's folder.
        file: String,
        /// The line, from 1.
        line: u32,
        /// The column, from 1.
        column: u32,
        /// What the engine said.
        message: String,
    },
    /// The main module threw while it was evaluated.
    Threw {
        /// What it threw, and where.
        message: String,
    },
    /// What it registered was refused.
    Refused {
        /// Why.
        reason: String,
    },
    /// A limit stopped it: its time, or its memory.
    Limit {
        /// Which, in words.
        message: String,
    },
    /// The checks ran out of their time before the evaluation ended.
    OutOfTime,
}

/// One test's outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestOutcome {
    /// The test's name.
    pub name: String,
    /// Whether it passed: it ran, and gave what was expected, or no
    /// expectation was given.
    pub passed: bool,
    /// What came back, as compact JSON, cut at [`ITEM_BYTES`].
    pub returned: Option<String>,
    /// The error it failed with, cut at [`ITEM_BYTES`].
    pub error: Option<String>,
    /// What was expected, cut at [`ITEM_BYTES`].
    pub expected: Option<String>,
    /// Why it did not pass, beyond what came back: the test was not one
    /// that can run, its answers were left, the checks' time ran out.
    pub problem: Option<String>,
    /// The host calls it made, in order.
    pub calls: Vec<CallRecord>,
    /// How many calls were left out to keep the report within
    /// [`MAX_BYTES`].
    #[serde(default)]
    pub calls_left_out: usize,
}

/// One host call a test's script made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallRecord {
    /// The function: `exec`, `fs.read`, `http.fetch`, `state.set`, ….
    pub function: String,
    /// Its arguments as JSON, cut at 1 KiB.
    pub arguments: String,
    /// When the manifest refused it: why, in the refusal's words.
    pub refused: Option<String>,
    /// What the script was given: a result as JSON, or an error's text,
    /// each cut at 1 KiB.
    pub answer: Result<String, String>,
    /// A word on the answer given: the test's next answer named another
    /// function.
    pub note: Option<String>,
}

impl Report {
    /// Reads a report the child wrote: strictly, every field known, within
    /// [`MAX_BYTES`].
    ///
    /// # Errors
    ///
    /// Why it is not a report this build reads.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err(format!(
                "the checks' report is {} bytes, more than the {MAX_BYTES} one may be",
                bytes.len()
            ));
        }
        let report: Self = serde_json::from_slice(bytes)
            .map_err(|error| super::where_it_stops("report", &error))?;
        if report.tests.len().saturating_add(report.tests_left_out) > super::MAX_TESTS {
            return Err(format!(
                "the checks' report counts more tests than the {} a proposal carries",
                super::MAX_TESTS
            ));
        }
        if report
            .tests
            .iter()
            .any(|test| test.calls.len().saturating_add(test.calls_left_out) > MAX_CALLS)
        {
            return Err(format!(
                "the checks' report counts more calls of one test than the {MAX_CALLS} a test \
                 can make"
            ));
        }
        Ok(report)
    }

    /// The report written as JSON, within [`MAX_BYTES`]: what
    /// [`fit`](Self::fit) left.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Whether the person may be asked: it registered, and every test
    /// passed.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.evaluation == Evaluation::Registered
            && self.registration.is_some()
            && self.tests.iter().all(|test| test.passed)
            && self.tests_left_out == 0
    }

    /// The report checked again in the core, which trusts nothing the child
    /// says, and the registration cache's entry of the proposal of
    /// `manifest` and `snapshot`: what it registered is checked by the code
    /// a live registration meets ([`Registration::check`]) and by the
    /// cache's own checks of an entry, and the entry is built from the
    /// manifest, that registration, and the prompt file read from
    /// `snapshot`, never from the report. A report that registered nothing
    /// is refused. The tests' outcomes are not judged here: they decide
    /// only whether the person is asked ([`passed`](Self::passed)).
    ///
    /// A lie the core cannot see (a registration other than the script's)
    /// fails closed later: the session that loads the approved extension
    /// evaluates it, finds what it registers unequal to the entry, and
    /// refuses the load.
    ///
    /// # Errors
    ///
    /// Why the report's registration is not one to take, in words.
    pub fn checked(&self, manifest: &Manifest, snapshot: &Snapshot) -> Result<Entry, String> {
        if self.evaluation != Evaluation::Registered {
            return Err("the checks did not end in a registration".to_owned());
        }
        let registration = self
            .registration
            .clone()
            .ok_or("the checks' report gives no registration")?;
        registration.check()?;
        let prompt = manifest
            .prompt
            .as_deref()
            .and_then(|file| snapshot.file(file))
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        let entry = Entry::new(manifest, registration, prompt);
        entry.check()?;
        entry.fits(manifest, snapshot)?;
        Ok(entry)
    }

    /// Leaves out what keeps the report's JSON over [`MAX_BYTES`]: the
    /// later calls of each test first, then the items' texts cut shorter,
    /// then the later tests. What it registered is never cut.
    #[cfg(feature = "scripts")]
    pub(crate) fn fit(&mut self) {
        let fits = |report: &Self| report.to_bytes().len() <= MAX_BYTES;
        if fits(self) {
            return;
        }
        let mut keep = self
            .tests
            .iter()
            .map(|test| test.calls.len())
            .max()
            .unwrap_or(0);
        while !fits(self) && keep > 0 {
            keep /= 2;
            for test in &mut self.tests {
                if test.calls.len() > keep {
                    test.calls_left_out += test.calls.len() - keep;
                    test.calls.truncate(keep);
                }
            }
        }
        if !fits(self) {
            for test in &mut self.tests {
                for text in [
                    &mut test.returned,
                    &mut test.error,
                    &mut test.expected,
                    &mut test.problem,
                ]
                .into_iter()
                .flatten()
                {
                    *text = cut(text, 256);
                }
            }
        }
        while !fits(self) && !self.tests.is_empty() {
            self.tests.pop();
            self.tests_left_out += 1;
        }
    }

    /// The words for the model: for a failed check, what failed and why;
    /// for a passed one, each test's result and its calls. Every text the
    /// child gave is shown with each character that acts unseen escaped,
    /// variation selectors included, cut at [`WORDS_ITEM_BYTES`] an item,
    /// and the whole at [`WORDS_BYTES`]. The test results are labelled as
    /// the checks' report.
    #[must_use]
    pub fn words(&self) -> String {
        let mut words = Words::default();
        match &self.evaluation {
            Evaluation::Registered => {
                words.line("The extension's main module was evaluated and registered.")
            }
            Evaluation::Proposal { reason } => {
                words.item("The proposal was refused: ", reason);
            }
            Evaluation::Manifest { reason } => words.item("The manifest was refused: ", reason),
            Evaluation::Syntax {
                file,
                line,
                column,
                message,
            } => words.item(
                "A module does not parse: ",
                &format!("{file}:{line}:{column}: {message}"),
            ),
            Evaluation::Threw { message } => {
                words.item("The main module threw while it was evaluated: ", message);
            }
            Evaluation::Refused { reason } => {
                words.item("What it registered was refused: ", reason)
            }
            Evaluation::Limit { message } => {
                words.item("The main module was stopped: ", message);
            }
            Evaluation::OutOfTime => {
                words.line(
                    "The checks ran out of their 30 seconds before the main module was evaluated.",
                );
            }
        }
        if !self.tests.is_empty() {
            let passed = self.tests.iter().filter(|test| test.passed).count();
            words.line(&format!(
                "The tests, as the checks report them: {passed} of {} passed.",
                self.tests.len().saturating_add(self.tests_left_out)
            ));
        }
        let failed = !self.passed();
        for test in &self.tests {
            if failed && test.passed {
                words.item("- passed: ", &test.name);
                continue;
            }
            words.item(
                if test.passed {
                    "- passed: "
                } else {
                    "- failed: "
                },
                &test.name,
            );
            if let Some(expected) = &test.expected {
                words.item("  expected: ", expected);
            }
            if let Some(returned) = &test.returned {
                words.item("  returned: ", returned);
            }
            if let Some(error) = &test.error {
                words.item("  error: ", error);
            }
            if let Some(problem) = &test.problem {
                words.item("  problem: ", problem);
            }
            for call in &test.calls {
                let answer = match &call.answer {
                    Ok(result) => format!("gave {result}"),
                    Err(error) => format!("failed: {error}"),
                };
                let refused = if call.refused.is_some() {
                    " (refused by the manifest)"
                } else {
                    ""
                };
                let note = call
                    .note
                    .as_deref()
                    .map(|note| format!(" ({note})"))
                    .unwrap_or_default();
                words.item(
                    "  call: ",
                    &format!(
                        "{} {}{refused}{note}: {answer}",
                        call.function, call.arguments
                    ),
                );
            }
            if test.calls_left_out > 0 {
                words.line(&format!("  ({} more calls left out)", test.calls_left_out));
            }
        }
        if self.tests_left_out > 0 {
            words.line(&format!(
                "({} more tests left out of the report)",
                self.tests_left_out
            ));
        }
        words.text
    }
}

/// A text of the child's as the words for the model show it: each
/// character that acts unseen escaped, variation selectors included, and
/// cut at [`WORDS_ITEM_BYTES`].
#[must_use]
pub fn shown_to_the_model(text: &str) -> String {
    cut(&visible_to_the_model(text), WORDS_ITEM_BYTES)
}

/// Words for the model, kept within [`WORDS_BYTES`].
#[derive(Default)]
struct Words {
    text: String,
    full: bool,
}

impl Words {
    fn line(&mut self, line: &str) {
        self.push(line);
    }

    /// A label of this build's, then a text of the child's, made visible
    /// and cut.
    fn item(&mut self, label: &str, text: &str) {
        self.push(&format!("{label}{}", shown_to_the_model(text)));
    }

    fn push(&mut self, line: &str) {
        const MORE: &str = "(the rest is left out)";
        if self.full {
            return;
        }
        if self.text.len() + line.len() + 1 + MORE.len() + 1 > WORDS_BYTES {
            self.text.push_str(MORE);
            self.text.push('\n');
            self.full = true;
            return;
        }
        self.text.push_str(line);
        self.text.push('\n');
    }
}

/// An expectation as a report shows it.
#[cfg(feature = "scripts")]
pub(crate) fn shown_expectation(expect: &Expect) -> String {
    match expect {
        Expect::Result(value) => cut(&value.to_string(), ITEM_BYTES),
        Expect::ErrorContains(text) => cut(&format!("an error containing {text:?}"), ITEM_BYTES),
    }
}
