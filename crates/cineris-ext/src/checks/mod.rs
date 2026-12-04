//! The checks a self-written extension's proposal passes before the person
//! is asked (step 29's design, section 2): its rules, its
//! manifest, its main module evaluated once, and its tests, each run
//! against a host that does nothing ([`StubHost`]).
//!
//! The model's code runs here before anyone approved it, so the core runs
//! [`run`] in a child process of its own (`cineris __ext-check`, which
//! reads an [`Input`] from its standard input and writes a [`Report`] to
//! its standard output), and reads the report as a claim
//! ([`Report::read`], [`Report::checked`]). Nothing here is specific to a
//! process: in the harness's own tests it runs in process, with the
//! engine's timer paused.
//!
//! **Nothing tells a check from a real call.** The script's runtime is the
//! engine's, with the same prelude and the same `cineris` object, and its
//! host calls go through [`crate::host::serve`], unchanged: the manifest is
//! asked first, exactly as at run time. Only the host behind it is a stub,
//! and its answers have the real host's shapes. A script can still guess
//! (by its arguments, by the clock, by what the stub answers), so a passing
//! test is evidence, never a guarantee.
//!
//! **Limits.** A proposal's evaluation has [`EVALUATION_TIME`], and a
//! folder's the engine's own [`FOLDER_EVALUATION_TIME`], so that a folder a
//! session would load is never refused for its time here; each test
//! [`TEST_TIME`], under the engine's interrupt, and all the checks together
//! [`TOTAL_TIME`]; the parent also ends the child's process at that. At most
//! [`MAX_TESTS`] tests.
//!
//! **A proposal or a folder.** The checks are given either a proposal of
//! the model's ([`Kind::Proposal`]: its files as text, under the proposal's
//! rules, and its tests) or a folder a person names to `cineris ext add`
//! ([`Kind::Folder`]: its files as bytes, under the folder's caps, and no
//! tests), which may be one the model wrote. A folder's checks are its
//! manifest, its parse and its registration. How an input is written for
//! the child is [`Input::to_bytes`]'s documentation.

mod encoding;
mod report;
// The stub serves the engine's calls: without the engine there are none.
#[cfg(feature = "scripts")]
mod stub;

use std::collections::BTreeMap;
use std::time::Duration;

use cineris_base::text::truncate_bytes;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::folder::Snapshot;

pub use encoding::MAX_INPUT_BYTES;
pub use report::{
    CallRecord, Evaluation, ITEM_BYTES, MAX_BYTES, MAX_CALLS, MAX_REGISTRATION_BYTES, Report,
    TestOutcome, WORDS_BYTES, WORDS_ITEM_BYTES, shown_to_the_model,
};
#[cfg(feature = "scripts")]
pub use stub::{NO_ANSWER, RECORD_BYTES, StubHost};

/// The most tests a proposal carries.
pub const MAX_TESTS: usize = 32;
/// The main module's time in the checks of a proposal.
pub const EVALUATION_TIME: Duration = Duration::from_secs(2);
/// The main module's time in the checks of a folder: the engine's own, the
/// time a session gives it when it loads the folder.
pub const FOLDER_EVALUATION_TIME: Duration = Duration::from_secs(10);
#[cfg(feature = "scripts")]
const _: () = assert!(
    FOLDER_EVALUATION_TIME.as_millis() == crate::engine::EVALUATION_TIME.as_millis(),
    "a folder's checks give it the engine's own time"
);
/// The most time one test may take.
pub const TEST_TIME: Duration = Duration::from_secs(5);
/// The most time all the checks together take.
pub const TOTAL_TIME: Duration = Duration::from_secs(30);

/// What the checks are given: the proposal (or the folder), its tests, the
/// workspace's path, and the limits. Read strictly: a field this build does
/// not know refuses it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// The extension's name, as the proposal gives it: its manifest's
    /// `name` must be it.
    pub name: String,
    /// Whose files these are: a proposal's, or a folder's.
    #[serde(default)]
    pub kind: Kind,
    /// The proposal's files, by path, each a file's text. Empty for a
    /// folder, whose files are in [`folder`](Self::folder).
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Its tests, at most [`MAX_TESTS`].
    #[serde(default)]
    pub tests: Vec<Test>,
    /// The workspace's path, as text in this system's form: what a
    /// script's path is resolved against, by its text alone.
    pub workspace: String,
    /// The limits, each at most its default.
    #[serde(default)]
    pub limits: Limits,
    /// A folder's files ([`Kind::Folder`]), as they were read. Not a field
    /// of the JSON: they follow it as bytes ([`Input::to_bytes`]).
    #[serde(skip)]
    pub folder: Option<Snapshot>,
}

/// Whose files the checks are given.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A proposal of the model's: its files as text, under the proposal's
    /// rules ([`crate::proposal`]), with its tests.
    #[default]
    Proposal,
    /// A folder a person names to `cineris ext add`: its files as bytes,
    /// under the folder's caps ([`crate::folder`]), and no tests. Its checks
    /// are its manifest, its parse and its registration.
    Folder,
}

impl Input {
    /// The input of a proposal of `name`, with `files` and `tests`, in the
    /// workspace at `workspace`, with the default limits.
    #[must_use]
    pub fn proposal(
        name: impl Into<String>,
        files: BTreeMap<String, String>,
        tests: Vec<Test>,
        workspace: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            kind: Kind::Proposal,
            files,
            tests,
            workspace: workspace.into(),
            limits: Limits::default(),
            folder: None,
        }
    }

    /// The input of the folder read as `snapshot`, whose manifest names
    /// `name`, in the workspace at `workspace`, with the default limits.
    #[must_use]
    pub fn folder(
        name: impl Into<String>,
        snapshot: Snapshot,
        workspace: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            kind: Kind::Folder,
            files: BTreeMap::new(),
            tests: Vec::new(),
            workspace: workspace.into(),
            limits: Limits {
                evaluation_ms: millis(FOLDER_EVALUATION_TIME),
                ..Limits::default()
            },
            folder: Some(snapshot),
        }
    }
}

/// The checks' limits, in milliseconds. Each is at most its default: an
/// input can only narrow them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// The main module's evaluation: at most [`EVALUATION_TIME`] for a
    /// proposal, and [`FOLDER_EVALUATION_TIME`] for a folder.
    pub evaluation_ms: u64,
    /// Each test: at most [`TEST_TIME`].
    pub test_ms: u64,
    /// All the checks together: at most [`TOTAL_TIME`].
    pub total_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            evaluation_ms: millis(EVALUATION_TIME),
            test_ms: millis(TEST_TIME),
            total_ms: millis(TOTAL_TIME),
        }
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

impl Limits {
    /// The main module's time, in the checks of a `kind`.
    #[must_use]
    pub fn evaluation(&self, kind: Kind) -> Duration {
        let most = match kind {
            Kind::Proposal => EVALUATION_TIME,
            Kind::Folder => FOLDER_EVALUATION_TIME,
        };
        Duration::from_millis(self.evaluation_ms).min(most)
    }

    /// Each test's time.
    #[must_use]
    pub fn test(&self) -> Duration {
        Duration::from_millis(self.test_ms).min(TEST_TIME)
    }

    /// All the checks' time.
    #[must_use]
    pub fn total(&self) -> Duration {
        Duration::from_millis(self.total_ms).min(TOTAL_TIME)
    }
}

/// One test of a proposal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Test {
    /// Its name, shown with its outcome.
    pub name: String,
    /// What it runs.
    pub target: TestTarget,
    /// The tool's or the command's arguments, or the hook's event payload:
    /// `{}` unless given.
    #[serde(default = "empty_object")]
    pub input: Json,
    /// What the stubbed host answers to each host call that acts, in turn.
    #[serde(default)]
    pub answers: Vec<Answer>,
    /// What is expected, if anything. A test with none just runs, its calls
    /// shown; it passes when its call returns.
    #[serde(default)]
    pub expect: Option<Expect>,
}

fn empty_object() -> Json {
    Json::Object(serde_json::Map::new())
}

/// What a test runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum TestTarget {
    /// A tool of the extension, by its name.
    Tool(String),
    /// A command of the extension, by its name.
    Command(String),
    /// A hook of the extension, by its event and its place among that
    /// event's hooks, from 0.
    Hook {
        /// The event, as written (`tool.before`).
        event: String,
        /// Its place among the hooks on that event, in the order they were
        /// registered.
        #[serde(default)]
        place: usize,
    },
}

/// A host function that acts, which a test's answer answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Function {
    /// `cineris.exec`.
    #[serde(rename = "exec")]
    Exec,
    /// `cineris.fs.read`.
    #[serde(rename = "fs.read")]
    FsRead,
    /// `cineris.fs.write`.
    #[serde(rename = "fs.write")]
    FsWrite,
    /// `cineris.fs.list`.
    #[serde(rename = "fs.list")]
    FsList,
    /// `cineris.fs.search`.
    #[serde(rename = "fs.search")]
    FsSearch,
    /// `cineris.http.fetch`.
    #[serde(rename = "http.fetch")]
    HttpFetch,
    /// `cineris.ask`.
    #[serde(rename = "ask")]
    Ask,
}

impl Function {
    /// Its name, as a test writes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exec => "exec",
            Self::FsRead => "fs.read",
            Self::FsWrite => "fs.write",
            Self::FsList => "fs.list",
            Self::FsSearch => "fs.search",
            Self::HttpFetch => "http.fetch",
            Self::Ask => "ask",
        }
    }
}

/// The stubbed host's answer to one call: its result, in the shape the real
/// host gives (`exec`: `{code, stdout, stderr, stdoutCut, stderrCut,
/// timedOut}`; `fs.read`: the text; `fs.write`: `null`; `fs.list` and
/// `fs.search`: `{text, details}`; `http.fetch`: `{status, headers, body,
/// cut}`; `ask`: the answer or `null`), or an error's text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// The function it answers.
    pub function: Function,
    /// Its result.
    #[serde(default)]
    pub result: Option<Json>,
    /// Or the error it fails with.
    #[serde(default)]
    pub error: Option<String>,
}

/// What a test expects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Expect {
    /// A result equal to this, as JSON.
    Result(Json),
    /// An error whose text contains this.
    ErrorContains(String),
}

/// Why the checks' `what` (their input, or their report) is not one this
/// build reads, from the JSON reader's `error`: only where it stopped. The
/// reader's own words quote what it was given (a field's name, a word of
/// an enum), which may be the child's, at any length and with anything in
/// it.
pub(crate) fn where_it_stops(what: &str, error: &serde_json::Error) -> String {
    format!(
        "the checks' {what} is not one this build reads (it stops being one at line {}, column \
         {})",
        error.line(),
        error.column()
    )
}

/// `text` cut to at most `most` bytes, at a character's edge, with `…`
/// where it was cut.
pub(crate) fn cut(text: &str, most: usize) -> String {
    if text.len() <= most {
        text.to_owned()
    } else {
        format!(
            "{}…",
            truncate_bytes(text, most.saturating_sub('…'.len_utf8()))
        )
    }
}

#[cfg(feature = "scripts")]
mod running;

#[cfg(feature = "scripts")]
pub use running::run;
