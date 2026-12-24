//! A final run's parts, decided and kept (`cargo xtask try --final`,
//! `docs/testing-and-ci.md`, "What a final run leaves out"): what the
//! commits differ by, read from GitHub; what each job then runs, by the rule
//! ([`crate::final_rule`]); and the record an A/B's job leaves of what it
//! ran, which another run may later stand on.
//!
//! **Each job decides for itself,** from its own tree and the commits it was
//! given. The dispatch works the same out to print it, and what it prints
//! binds nothing: all it can say to a job is that it may narrow, and which
//! earlier run it may stand on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Result;
use crate::combine::git;
use crate::final_rule::{self, BinaryRule, Change, Reuse, Seen, Touched, touched};
use crate::mutate::readers::{self, Index, Readers};
use crate::workspace::{self, Package};

/// An earlier A/B another run is asked to stand on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Earlier {
    pub(crate) run: u64,
    pub(crate) head: String,
    pub(crate) base: String,
    /// The crates whose tests it ran; `None`, every crate's.
    pub(crate) ran: Option<Vec<String>>,
}

fn is_hash(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

impl Earlier {
    /// As one word of the workflow's command: `RUN:HEAD:BASE:CRATES`, the
    /// crates joined with `+`, or `all`.
    pub(crate) fn word(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.run,
            self.head,
            self.base,
            self.ran
                .as_ref()
                .map_or_else(|| "all".to_owned(), |crates| crates.join("+"))
        )
    }

    /// Reads what [`Self::word`] wrote.
    pub(crate) fn parse(word: &str) -> Result<Self> {
        let refused = || {
            format!(
                "`{word}` does not name an earlier A/B (RUN:HEAD:BASE:CRATES, which `cargo xtask \
                 try --final --dispatch BRANCH --reuse RUN` writes)"
            )
        };
        let parts: Vec<&str> = word.split(':').collect();
        let [run, head, base, crates] = parts[..] else {
            return Err(refused());
        };
        let run = run.parse().map_err(|_| refused())?;
        if !is_hash(head) || !is_hash(base) || crates.is_empty() {
            return Err(refused());
        }
        Ok(Self {
            run,
            head: head.to_owned(),
            base: base.to_owned(),
            ran: (crates != "all").then(|| crates.split('+').map(str::to_owned).collect()),
        })
    }
}

/// What the A/B's two jobs do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ab {
    /// Every crate's tests, and why.
    Full(String),
    /// These crates' tests, and the notes that say why some are among them.
    Crates {
        crates: Vec<String>,
        notes: Vec<String>,
    },
    /// Nothing: no test can see the change.
    Skipped,
    /// Nothing: the earlier run's A/B stands.
    Reused(Earlier),
}

/// What a final run's jobs do for a diff, each with why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decision {
    pub(crate) ab: Ab,
    /// Whether the tests run on Linux 22.04: whole, or not at all.
    pub(crate) tests: bool,
    /// Whether the binary is built and its size taken.
    pub(crate) size: bool,
    /// Why an earlier A/B asked for does not stand, when it does not.
    pub(crate) not_reused: Option<String>,
}

impl Decision {
    /// Every part whole, and why.
    pub(crate) fn full(why: &str) -> Self {
        Self {
            ab: Ab::Full(why.to_owned()),
            tests: true,
            size: true,
            not_reused: None,
        }
    }

    /// Whether anything was left out or taken from an earlier run.
    pub(crate) fn is_full(&self) -> bool {
        matches!(self.ab, Ab::Full(_)) && self.tests && self.size
    }

    /// What it is, a line each: the first says at once whether this is a
    /// full final run.
    pub(crate) fn lines(&self, crates_of_all: usize) -> Vec<String> {
        let mut lines = vec![
            if self.is_full() {
                "FULL final run"
            } else if matches!(self.ab, Ab::Reused(_)) {
                "REUSED A/B: this final run is not a full one"
            } else {
                "NARROWED final run: it is not a full one"
            }
            .to_owned(),
        ];
        if let Some(why) = &self.not_reused {
            lines.push(format!(
                "  the earlier A/B does not stand, so it is run: {why}"
            ));
        }
        match &self.ab {
            Ab::Full(why) => lines.push(format!("  A/B: every crate's tests ({why})")),
            Ab::Crates { crates, notes } => {
                lines.push(format!(
                    "  A/B: the tests of {} of {crates_of_all} crates, those that can see the \
                     change: {}",
                    crates.len(),
                    crates.join(", ")
                ));
                lines.extend(notes.iter().map(|note| format!("    {note}")));
            }
            Ab::Skipped => lines.push(
                "  A/B: skipped, since the change is documentation no crate reads".to_owned(),
            ),
            Ab::Reused(earlier) => lines.push(format!(
                "  A/B: not run; run {}'s stands, of {} against {}: the branch's change is the \
                 same, and the main branch has gained nothing since that touches what it changes",
                earlier.run,
                short(&earlier.head),
                short(&earlier.base)
            )),
        }
        lines.push(
            if self.tests {
                "  tests on Linux 22.04: every crate's"
            } else {
                "  tests on Linux 22.04: skipped, since the change is documentation no crate reads"
            }
            .to_owned(),
        );
        lines.push(
            if self.size {
                "  size: built and measured"
            } else {
                "  size: skipped, since no file changed can change the binary \
                 (.github/actions/changes)"
            }
            .to_owned(),
        );
        lines
    }
}

pub(crate) fn short(hash: &str) -> &str {
    hash.get(..8).unwrap_or(hash)
}

/// The commits a decision is made on, fetched from GitHub into a repository
/// of its own under the build directory: a runner's checkout is one commit
/// deep, and a copy of the tree may have no repository at all. No file's
/// content is fetched, only the commits and their lists of files.
pub(crate) struct Commits {
    folder: PathBuf,
}

impl Commits {
    /// Fetches `commits` and their history from `url`.
    pub(crate) fn fetch(folder: &Path, url: &str, commits: &[&str]) -> Result<Self> {
        if !folder.join("HEAD").is_file() {
            std::fs::create_dir_all(folder)
                .map_err(|error| format!("could not make {}: {error}", folder.display()))?;
            git(folder, &["init", "--quiet", "--bare", "."])?;
            git(folder, &["remote", "add", "origin", url])?;
        }
        git(folder, &["remote", "set-url", "origin", url])?;
        let mut arguments = vec![
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--filter=blob:none",
            "origin",
        ];
        arguments.extend(commits);
        git(folder, &arguments)?;
        Ok(Self {
            folder: folder.to_owned(),
        })
    }

    /// The files `new` has differently from `old`.
    fn changes(&self, old: &str, new: &str) -> Result<Vec<Change>> {
        final_rule::parse_raw(&git(
            &self.folder,
            &[
                "diff",
                "--raw",
                "-z",
                "--no-renames",
                "--no-abbrev",
                "--no-ext-diff",
                old,
                new,
                "--",
            ],
        )?)
    }

    /// Whether `old` is `new` or in its history.
    fn holds(&self, new: &str, old: &str) -> Result<bool> {
        Ok(git(&self.folder, &["merge-base", old, new]).is_ok_and(|base| base == old))
    }
}

/// The tree a decision is made in: its crates, and their Rust files, which
/// say who reads what.
pub(crate) struct Tree {
    packages: Vec<Package>,
    folders: Vec<(String, String)>,
    /// Which crates name which paths in their Rust files.
    index: Index,
    binary: Result<BinaryRule>,
}

impl Tree {
    pub(crate) fn read(root: &Path) -> Result<Self> {
        Self::read_from(root, |_| true)
    }

    /// [`Tree::read`], looking for readers in the crates `of` takes alone: in
    /// every crate it is a second or two's work in a build that is not
    /// optimised.
    fn read_from(root: &Path, of: impl Fn(&str) -> bool) -> Result<Self> {
        let packages = workspace::metadata(root)?.packages;
        let folders = readers::folders(&packages);
        let mut rust: Vec<(String, String, String, String)> = Vec::new();
        for (name, folder) in folders.iter().filter(|(name, _)| of(name)) {
            let mut waiting = vec![folder.clone()];
            while let Some(at) = waiting.pop() {
                let unread = |error: std::io::Error| format!("could not read {at}: {error}");
                for entry in std::fs::read_dir(root.join(&at)).map_err(unread)? {
                    let entry = entry.map_err(unread)?;
                    let path = format!("{at}/{}", entry.file_name().to_string_lossy());
                    let kind = entry.file_type().map_err(unread)?;
                    if kind.is_dir() {
                        waiting.push(path);
                    } else if kind.is_file() && path.ends_with(".rs") {
                        let text = std::fs::read_to_string(root.join(&path))
                            .map_err(|error| format!("could not read {path}: {error}"))?;
                        rust.push((name.clone(), folder.clone(), path, text));
                    }
                }
            }
        }
        let action = root.join(".github/actions/changes/action.yml");
        let binary = std::fs::read_to_string(&action)
            .map_err(|error| format!("could not read {}: {error}", action.display()))
            .and_then(|text| BinaryRule::read(&text));
        let index = Index::new(rust.iter().map(|(name, folder, path, text)| {
            (name.as_str(), folder.as_str(), path.as_str(), text.as_str())
        }));
        Ok(Self {
            packages,
            folders,
            index,
            binary,
        })
    }

    pub(crate) fn crates(&self) -> usize {
        self.packages.len()
    }

    /// The crates that read each file of `changes`. A crate's Rust file is
    /// not looked for by the end of its path: `src/lib.rs` is a name many
    /// tests give a file of their own.
    fn readers(&self, changes: &[&[Change]]) -> BTreeMap<String, Readers> {
        changes
            .iter()
            .flat_map(|list| list.iter())
            .map(|change| {
                let by_its_end = !change.path.ends_with(".rs");
                (
                    change.path.clone(),
                    self.index.readers_of(&change.path, by_its_end),
                )
            })
            .collect()
    }

    fn touched(&self, changes: &[Change], readers: &BTreeMap<String, Readers>) -> Touched {
        touched(changes, &self.packages, &self.folders, readers)
    }
}

/// What a final run of `head` against `base` runs, `earlier` standing for
/// its A/B if it may. Whatever cannot be read is a full run.
pub(crate) fn decide(
    tree: &Tree,
    commits: &Commits,
    head: &str,
    base: &str,
    earlier: Option<&Earlier>,
) -> Decision {
    let decided = || -> Result<Decision> {
        let changes = commits.changes(base, head)?;
        let readers = tree.readers(&[&changes]);
        let now = tree.touched(&changes, &readers);
        let size = match &tree.binary {
            Ok(rule) => changes.iter().any(|change| rule.can_change(&change.path)),
            // Said by the size job's own run: a list that cannot be read
            // leaves nothing out.
            Err(_) => true,
        };
        let ab = match &now.seen {
            Seen::None => Ab::Skipped,
            Seen::Crates { crates, notes } => Ab::Crates {
                crates: crates.clone(),
                notes: notes.clone(),
            },
            Seen::Everything(why) => Ab::Full(why.clone()),
        };
        let mut decision = Decision {
            tests: now.seen != Seen::None,
            ab,
            size,
            not_reused: None,
        };
        // Nothing to run is nothing to reuse.
        if let Some(earlier) = earlier
            && decision.ab != Ab::Skipped
        {
            match stands(tree, commits, (head, base), &changes, &now, earlier) {
                Ok(()) => decision.ab = Ab::Reused(earlier.clone()),
                Err(why) => decision.not_reused = Some(why),
            }
        }
        Ok(decision)
    };
    decided().unwrap_or_else(|why| {
        Decision::full(&format!("what the branch changes could not be read: {why}"))
    })
}

/// Whether `earlier`'s A/B stands for one of `head` against `base`, which
/// differ by `changes`: the conditions that are the commits' (that its run
/// finished and passed is the dispatch's to read, and `try-result`'s).
fn stands(
    tree: &Tree,
    commits: &Commits,
    (head, base): (&str, &str),
    changes: &[Change],
    now: &Touched,
    earlier: &Earlier,
) -> Result<()> {
    if !commits.holds(head, base)? {
        return Err(format!(
            "the branch does not sit on the main branch's {}: rebase it",
            short(base)
        ));
    }
    if !commits.holds(&earlier.head, &earlier.base)? || !commits.holds(base, &earlier.base)? {
        return Err(format!(
            "run {}'s base {} is not a commit both that branch and the main branch were built on",
            earlier.run,
            short(&earlier.base)
        ));
    }
    let then = commits.changes(&earlier.base, &earlier.head)?;
    let gained = commits.changes(&earlier.base, base)?;
    let readers = tree.readers(&[changes, &then, &gained]);
    Reuse {
        own_then: &then,
        own_now: changes,
        now,
        gained: &tree.touched(&gained, &readers),
        ran: earlier.ran.as_deref(),
        folders: &tree.folders,
        readers: &readers,
    }
    .check()
}

/// The two halves of a final run's A/B, each both trees on one Windows
/// runner: tiers 1 and 2 on one, the system tests on the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Half {
    Tiers,
    System,
}

impl Half {
    pub(crate) const BOTH: [Half; 2] = [Half::Tiers, Half::System];

    /// The part's name, as the workflow's matrix gives it.
    pub(crate) fn part(self) -> &'static str {
        match self {
            Half::Tiers => "ab-tiers",
            Half::System => "ab-system",
        }
    }

    /// The job, and its artifact.
    pub(crate) fn job(self) -> &'static str {
        match self {
            Half::Tiers => "try-windows",
            Half::System => "try-windows-system",
        }
    }

    pub(crate) fn of_part(part: &str) -> Option<Self> {
        Self::BOTH.into_iter().find(|half| half.part() == part)
    }

    pub(crate) fn what(self) -> &'static str {
        match self {
            Half::Tiers => "tiers 1 and 2",
            Half::System => "tier 3",
        }
    }

    /// The crates to build and the filter that chooses this half's tests:
    /// of `crates`, or of every crate. The system half runs the start probe
    /// too, as the blocking job's does: its own tests cannot say what the
    /// start of a test's process costs on their runner.
    pub(crate) fn selection(self, crates: Option<&[String]>) -> (Vec<String>, String) {
        use crate::checks::{START_PROBE, START_PROBE_CRATES, SYSTEM_TESTS};
        let named = crates.unwrap_or_default().to_vec();
        match self {
            Half::Tiers => (named, format!("not {SYSTEM_TESTS}")),
            Half::System if named.is_empty() => {
                (named, format!("({SYSTEM_TESTS}) or ({START_PROBE})"))
            }
            Half::System => {
                let of: Vec<String> = named
                    .iter()
                    .map(|name| format!("package(={name})"))
                    .collect();
                let filter = format!(
                    "({SYSTEM_TESTS} and ({})) or ({START_PROBE})",
                    of.join(" or ")
                );
                let mut built = named;
                for probe in START_PROBE_CRATES {
                    if !built.iter().any(|name| name == probe) {
                        built.push(probe.to_owned());
                    }
                }
                (built, filter)
            }
        }
    }
}

/// The file, under the tree's `target/ab/`, an A/B's job of a final run
/// says what it did in.
pub(crate) const RECORD_FILE: &str = "final.json";

/// What an A/B's job of a final run did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Did {
    /// It began to run the two trees and has not said it ended: what a job
    /// that failed or was cut off leaves.
    Began,
    /// It ran them, and nothing failed.
    Ran,
    Skipped,
    /// It stood on another run's.
    Reused(Earlier),
}

/// One half's record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) part: String,
    pub(crate) head: String,
    pub(crate) base: String,
    /// What the run calls the base: the ref it was dispatched against.
    pub(crate) label: String,
    /// `None`: every crate's tests.
    pub(crate) crates: Option<Vec<String>>,
    pub(crate) did: Did,
    /// The decision as it was printed.
    pub(crate) said: Vec<String>,
}

impl Record {
    pub(crate) fn json(&self) -> String {
        let did = match &self.did {
            Did::Began => json!("began"),
            Did::Ran => json!("ran"),
            Did::Skipped => json!("skipped"),
            Did::Reused(earlier) => json!({ "reused": earlier.word() }),
        };
        format!(
            "{:#}\n",
            json!({
                "part": self.part,
                "head": self.head,
                "base": self.base,
                "label": self.label,
                "crates": self.crates,
                "did": did,
                "said": self.said,
            })
        )
    }

    pub(crate) fn parse(text: &str) -> Result<Self> {
        let value: Value =
            serde_json::from_str(text).map_err(|error| format!("a final run's record: {error}"))?;
        let word = |name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("a final run's record with no `{name}`"))
        };
        let words = |list: &Value| -> Option<Vec<String>> {
            list.as_array()?
                .iter()
                .map(|each| each.as_str().map(str::to_owned))
                .collect()
        };
        let did = match value.get("did") {
            Some(Value::String(did)) if did == "began" => Did::Began,
            Some(Value::String(did)) if did == "ran" => Did::Ran,
            Some(Value::String(did)) if did == "skipped" => Did::Skipped,
            Some(Value::Object(did)) => Did::Reused(Earlier::parse(
                did.get("reused")
                    .and_then(Value::as_str)
                    .ok_or("a final run's record that reused nothing it names")?,
            )?),
            other => return Err(format!("a final run's record that did {other:?}")),
        };
        let crates = match value.get("crates") {
            Some(Value::Null) => None,
            Some(list) => {
                Some(words(list).ok_or("a final run's record whose `crates` is no list")?)
            }
            None => return Err("a final run's record with no `crates`".to_owned()),
        };
        Ok(Self {
            part: word("part")?,
            head: word("head")?,
            base: word("base")?,
            label: word("label")?,
            crates,
            did,
            said: value.get("said").and_then(words).unwrap_or_default(),
        })
    }

    /// Writes it under the tree at `root`.
    pub(crate) fn write(&self, root: &Path) -> Result<()> {
        let folder = root.join("target").join("ab");
        std::fs::create_dir_all(&folder)
            .map_err(|error| format!("could not make {}: {error}", folder.display()))?;
        let file = folder.join(RECORD_FILE);
        std::fs::write(&file, self.json())
            .map_err(|error| format!("could not write {}: {error}", file.display()))
    }
}

/// One half of an A/B as a run left it: how its job ended, and its record,
/// when it kept one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HalfRead {
    pub(crate) half: Half,
    /// GitHub's conclusion of the job; `None` when the run has no such job
    /// or it has not ended.
    pub(crate) ended: Option<String>,
    pub(crate) record: Result<Record>,
}

/// The A/B of a final run that passed: both halves did the same thing, on
/// the same two commits, and neither failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Passed {
    pub(crate) head: String,
    pub(crate) base: String,
    pub(crate) crates: Option<Vec<String>>,
    pub(crate) did: Did,
}

/// The record among an artifact's files; `None` when it is of no final run's
/// A/B.
pub(crate) fn record_in(files: &[PathBuf]) -> Option<Result<Record>> {
    let file = files
        .iter()
        .find(|file| crate::runs::ends_with_names(file, &["ab", RECORD_FILE]))?;
    Some(
        std::fs::read_to_string(file)
            .map_err(|error| format!("could not read {}: {error}", file.display()))
            .and_then(|text| Record::parse(&text)),
    )
}

/// What an A/B's tables must say when they are not of every crate's tests:
/// a sentence, or `None` when they are (or are of no final run).
pub(crate) fn left_out_of(files: &[PathBuf]) -> Option<String> {
    match record_in(files)? {
        Ok(Record { crates: None, .. }) => None,
        Ok(Record {
            crates: Some(crates),
            ..
        }) => Some(format!(
            "NARROWED A/B: the tests of {} crate(s) only, those that can see the change: {}. Its \
             tiers leave out every other crate's",
            crates.len(),
            crates.join(", ")
        )),
        Err(error) => Some(format!("what this A/B left out is not known: {error}")),
    }
}

/// The two halves as one verdict: what passed, or every reason it did not.
/// A half that is missing, was cut off, failed or did another thing than
/// the other makes the A/B not passed.
pub(crate) fn verdict(halves: &[HalfRead]) -> std::result::Result<Passed, Vec<String>> {
    let mut why = Vec::new();
    let mut records: Vec<&Record> = Vec::new();
    for wanted in Half::BOTH {
        let name = format!("`{}` ({})", wanted.job(), wanted.what());
        let Some(read) = halves.iter().find(|read| read.half == wanted) else {
            why.push(format!("{name} is not in the run"));
            continue;
        };
        match read.ended.as_deref() {
            Some("success") => {}
            Some(ended) => why.push(format!("{name} ended as {ended}")),
            None => why.push(format!("{name} did not run, or has not ended")),
        }
        match &read.record {
            Err(error) => why.push(format!("{name} left no record of what it did: {error}")),
            Ok(record) if record.part != wanted.part() => {
                why.push(format!("{name} left the record of part {}", record.part));
            }
            Ok(record) if record.did == Did::Began => {
                why.push(format!("{name} did not finish its rounds"));
            }
            Ok(record) => records.push(record),
        }
    }
    if let [one, other] = records[..]
        && (&one.head, &one.base, &one.crates, &one.did)
            != (&other.head, &other.base, &other.crates, &other.did)
    {
        why.push("its two halves are not of the same commits, crates and kind".to_owned());
    }
    match (&why[..], &records[..]) {
        ([], [one, _]) => Ok(Passed {
            head: one.head.clone(),
            base: one.base.clone(),
            crates: one.crates.clone(),
            did: one.did.clone(),
        }),
        _ => Err(why),
    }
}

/// The earlier A/B `run`'s halves offer another run to stand on, or why
/// they offer none.
pub(crate) fn earlier_of(run: u64, halves: &[HalfRead]) -> Result<Earlier> {
    let passed = verdict(halves)
        .map_err(|why| format!("run {run}'s A/B did not pass: {}", why.join("; ")))?;
    match passed.did {
        Did::Ran => Ok(Earlier {
            run,
            head: passed.head,
            base: passed.base,
            ran: passed.crates,
        }),
        // Never a chain: the comparison is with the commits an A/B ran on.
        Did::Reused(from) => Err(format!(
            "run {run} did not run its A/B: it stood on run {}'s. Name that one",
            from.run
        )),
        Did::Skipped | Did::Began => Err(format!("run {run} ran no A/B")),
    }
}

/// The halves of `run`'s A/B, read from GitHub: its jobs' conclusions, and
/// the records in their artifacts. A run of another workflow, or one still
/// going, is an error.
pub(crate) fn read_halves(run: u64) -> Result<Vec<HalfRead>> {
    let viewed = crate::runs::gh(&[
        "run",
        "view",
        &run.to_string(),
        "--json",
        "workflowName,status,conclusion,headSha,jobs",
    ])?;
    let status = crate::try_result::parse_status(&viewed)?;
    if status.workflow != "try" {
        return Err(format!(
            "run {run} is of the `{}` workflow, not a final run of `try`",
            status.workflow
        ));
    }
    if status.status != "completed" {
        return Err(format!(
            "run {run} is {}, not finished: `gh run watch {run}` waits for it",
            status.status
        ));
    }
    halves_of(&status, &|name| crate::runs::artifact_dir(run, name)).ok_or_else(|| {
        format!(
            "run {run} is no final run whose A/B can be read: it has no `{}` job (a final run \
                 from before its A/B was split has none)",
            Half::System.job()
        )
    })
}

/// The halves of the A/B of the run `status` is of, or `None` when it is not
/// a final run with a split A/B. `artifact` gives the folder a job's
/// artifact was downloaded to.
pub(crate) fn halves_of(
    status: &crate::try_result::Status,
    artifact: &dyn Fn(&str) -> Result<Option<PathBuf>>,
) -> Option<Vec<HalfRead>> {
    let record_of = |half: Half| -> Result<Record> {
        let folder = artifact(half.job())?.ok_or("its job kept no artifact")?;
        record_in(&crate::runs::files_under(&folder)?)
            .unwrap_or_else(|| Err("its artifact holds none".to_owned()))
    };
    let job = |half: Half| status.jobs.iter().find(|job| job.name == half.job());
    let tiers = record_of(Half::Tiers);
    // The system half's job, or the other half's record, says it is one.
    if job(Half::System).is_none() && tiers.is_err() {
        return None;
    }
    let mut halves = Vec::new();
    for (half, record) in [
        (Half::Tiers, tiers),
        (Half::System, record_of(Half::System)),
    ] {
        if let Some(job) = job(half) {
            halves.push(HalfRead {
                half,
                ended: job.conclusion.clone(),
                record,
            });
        }
    }
    Some(halves)
}

/// What a final run calls its base, as either half's record has it.
pub(crate) fn against_of(halves: &[HalfRead]) -> Option<String> {
    halves
        .iter()
        .find_map(|half| half.record.as_ref().ok())
        .map(|record| record.label.clone())
}

/// What `try-result` says of a final run before anything else, and what is
/// wrong with its A/B. The first line says whether the run was whole.
/// `earlier` reads the run a reused A/B stands on.
pub(crate) fn report(
    halves: &[HalfRead],
    earlier: &dyn Fn(u64) -> Result<Vec<HalfRead>>,
) -> (String, Vec<String>) {
    let mut text = String::new();
    let mut problems = Vec::new();
    let said = halves
        .iter()
        .find_map(|half| half.record.as_ref().ok().map(|record| &record.said))
        .filter(|said| !said.is_empty());
    match said {
        Some(said) => {
            for line in said {
                text.push_str(line);
                text.push('\n');
            }
        }
        None => {
            text.push_str("Final run: what it left out is not known, no half kept its record\n")
        }
    }
    match verdict(halves) {
        Err(why) => {
            text.push_str(&format!("A/B: NOT PASSED: {}\n", why.join("; ")));
            problems.push(format!("the A/B did not pass: {}", why.join("; ")));
        }
        Ok(passed) => match passed.did {
            Did::Reused(from) => {
                match earlier(from.run).and_then(|halves| earlier_of(from.run, &halves)) {
                    Ok(read) if read == from => text.push_str(&format!(
                        "A/B: PASSED BY REUSE: it was not run here. Run {} ran it, of {} against \
                         {}, and passed: `cargo xtask try-result {}` has its tables\n",
                        from.run,
                        short(&from.head),
                        short(&from.base),
                        from.run
                    )),
                    Ok(_) => {
                        let why = format!(
                            "run {}'s A/B is not of the commits and crates this run stood on",
                            from.run
                        );
                        text.push_str(&format!("A/B: NOT PASSED: {why}\n"));
                        problems.push(why);
                    }
                    Err(why) => {
                        let why = format!("the run its A/B stands on could not be taken: {why}");
                        text.push_str(&format!("A/B: NOT PASSED: {why}\n"));
                        problems.push(why);
                    }
                }
            }
            Did::Skipped => text.push_str("A/B: skipped, nothing to run\n"),
            Did::Ran | Did::Began => text.push_str(&format!(
                "A/B: PASSED, both halves, {} against {}{}\n",
                short(&passed.head),
                short(&passed.base),
                passed.crates.map_or_else(
                    || ", every crate's tests".to_owned(),
                    |crates| format!(", the tests of {} crates only", crates.len())
                )
            )),
        },
    }
    (text, problems)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const HEAD: &str = "1111111111111111111111111111111111111111";
    const BASE: &str = "2222222222222222222222222222222222222222";

    fn earlier(ran: Option<&[&str]>) -> Earlier {
        Earlier {
            run: 42,
            head: HEAD.to_owned(),
            base: BASE.to_owned(),
            ran: ran.map(|crates| crates.iter().map(|name| (*name).to_owned()).collect()),
        }
    }

    #[test]
    fn an_earlier_ab_is_one_word_and_anything_else_is_refused() {
        for one in [
            earlier(None),
            earlier(Some(&["cineris-cli", "cineris-core"])),
        ] {
            assert_eq!(Earlier::parse(&one.word()), Ok(one));
        }
        assert_eq!(earlier(None).word(), format!("42:{HEAD}:{BASE}:all"));
        for bad in [
            "",
            "yes",
            "42",
            &format!("x:{HEAD}:{BASE}:all"),
            &format!("42:{HEAD}:main:all"),
            &format!("42:{}:{BASE}:all", &HEAD[..7]),
            &format!("42:{HEAD}:{BASE}:"),
            &format!("42:{HEAD}:{BASE}:all:more"),
        ] {
            assert!(Earlier::parse(bad).is_err(), "{bad:?}");
        }
    }

    fn record(half: Half, did: Did) -> Record {
        Record {
            part: half.part().to_owned(),
            head: HEAD.to_owned(),
            base: BASE.to_owned(),
            label: "main".to_owned(),
            crates: None,
            did,
            said: vec!["FULL final run".to_owned()],
        }
    }

    #[test]
    fn a_record_is_read_as_it_was_written_and_half_a_record_is_none() {
        let mut narrowed = record(Half::Tiers, Did::Ran);
        narrowed.crates = Some(vec!["cineris-cli".to_owned()]);
        for one in [
            narrowed,
            record(Half::Tiers, Did::Began),
            record(Half::System, Did::Skipped),
            record(Half::System, Did::Reused(earlier(None))),
        ] {
            assert_eq!(Record::parse(&one.json()), Ok(one));
        }
        let whole = record(Half::Tiers, Did::Ran).json();
        for field in ["part", "head", "base", "label", "crates", "did"] {
            let cut = whole.replace(&format!("\"{field}\""), "\"other\"");
            assert!(Record::parse(&cut).is_err(), "{field}");
        }
        assert!(Record::parse(&whole.replace("\"ran\"", "\"passed\"")).is_err());
    }

    pub(crate) fn read(half: Half, ended: &str, did: Did) -> HalfRead {
        HalfRead {
            half,
            ended: Some(ended.to_owned()),
            record: Ok(record(half, did)),
        }
    }

    pub(crate) fn both(did: &Did) -> Vec<HalfRead> {
        Half::BOTH
            .iter()
            .map(|half| read(*half, "success", did.clone()))
            .collect()
    }

    #[test]
    fn an_ab_passes_only_when_both_its_halves_did() {
        assert_eq!(
            verdict(&both(&Did::Ran)).map(|passed| passed.did),
            Ok(Did::Ran)
        );
        let not = |halves: &[HalfRead], said: &str| {
            let why = verdict(halves).unwrap_err().join("; ");
            assert!(why.contains(said), "{why}");
        };
        for (at, name) in [
            (0, "try-windows` (tiers 1 and 2)"),
            (1, "try-windows-system` (tier 3)"),
        ] {
            // Missing, failed, cut off, not run.
            let mut halves = both(&Did::Ran);
            halves.remove(at);
            not(&halves, &format!("{name} is not in the run"));
            for ended in ["failure", "cancelled", "timed_out", "skipped"] {
                let mut halves = both(&Did::Ran);
                halves[at].ended = Some(ended.to_owned());
                not(&halves, &format!("{name} ended as {ended}"));
            }
            let mut halves = both(&Did::Ran);
            halves[at].ended = None;
            not(&halves, "did not run, or has not ended");
            // No record, or one that says it never finished, or another's.
            let mut halves = both(&Did::Ran);
            halves[at].record = Err("its artifact holds none".to_owned());
            not(&halves, "left no record of what it did");
            let mut halves = both(&Did::Ran);
            halves[at].record = Ok(record(halves[at].half, Did::Began));
            not(&halves, "did not finish its rounds");
            let mut halves = both(&Did::Ran);
            halves[at].record = Ok(record(Half::BOTH[1 - at], Did::Ran));
            not(&halves, "left the record of part");
            // Both passed, and not the same A/B.
            for change in [
                (|record: &mut Record| record.head = BASE.to_owned()) as fn(&mut Record),
                |record| record.base = HEAD.to_owned(),
                |record| record.crates = Some(vec!["cineris-cli".to_owned()]),
                |record| record.did = Did::Skipped,
            ] {
                let mut halves = both(&Did::Ran);
                let mut other = record(halves[at].half, Did::Ran);
                change(&mut other);
                halves[at].record = Ok(other);
                not(&halves, "not of the same commits, crates and kind");
            }
        }
        not(&[], "is not in the run");
    }

    #[test]
    fn only_an_ab_that_ran_and_passed_is_stood_on() {
        assert_eq!(earlier_of(42, &both(&Did::Ran)), Ok(earlier(None)));
        // Never one that stood on another: it is named.
        let error = earlier_of(43, &both(&Did::Reused(earlier(None)))).unwrap_err();
        assert!(
            error.contains("it stood on run 42's. Name that one"),
            "{error}"
        );
        let error = earlier_of(43, &both(&Did::Skipped)).unwrap_err();
        assert!(error.contains("ran no A/B"), "{error}");
        let mut halves = both(&Did::Ran);
        halves[1].ended = Some("failure".to_owned());
        let error = earlier_of(42, &halves).unwrap_err();
        assert!(error.contains("did not pass"), "{error}");
    }

    #[test]
    fn a_report_says_first_what_kind_of_final_run_it_was() {
        let none = |_: u64| -> Result<Vec<HalfRead>> { Err("not asked".to_owned()) };
        let (text, problems) = report(&both(&Did::Ran), &none);
        assert!(text.starts_with("FULL final run\n"), "{text}");
        assert!(text.contains("A/B: PASSED, both halves, 11111111 against 22222222, every"));
        assert_eq!(problems, [] as [String; 0]);
        // A half that failed is one verdict, and a problem of the run.
        let mut halves = both(&Did::Ran);
        halves[1].ended = Some("failure".to_owned());
        let (text, problems) = report(&halves, &none);
        assert!(
            text.contains("A/B: NOT PASSED: `try-windows-system`"),
            "{text}"
        );
        assert_eq!(problems.len(), 1);
        // Reused: the run it stands on is read again, and must be that one.
        let mut reused = both(&Did::Reused(earlier(None)));
        for half in &mut reused {
            if let Ok(record) = &mut half.record {
                record.said = vec!["REUSED A/B: this final run is not a full one".to_owned()];
            }
        }
        let (text, problems) = report(&reused, &|run| {
            assert_eq!(run, 42);
            Ok(both(&Did::Ran))
        });
        assert!(text.starts_with("REUSED A/B"), "{text}");
        assert!(text.contains("A/B: PASSED BY REUSE") && text.contains("Run 42 ran it"));
        assert_eq!(problems, [] as [String; 0]);
        let (text, problems) = report(&reused, &none);
        assert!(text.contains("NOT PASSED: the run its A/B stands on could not be taken"));
        assert_eq!(problems.len(), 1);
        let (_, problems) = report(&reused, &|_| {
            let mut other = both(&Did::Ran);
            for half in &mut other {
                if let Ok(record) = &mut half.record {
                    record.base = HEAD.to_owned();
                }
            }
            Ok(other)
        });
        assert!(
            problems[0].contains("is not of the commits"),
            "{problems:?}"
        );
        // With no record at all, nothing is claimed.
        let mut lost = both(&Did::Ran);
        for half in &mut lost {
            half.record = Err("lost".to_owned());
        }
        let (text, _) = report(&lost, &none);
        assert!(text.starts_with("Final run: what it left out is not known"));
    }

    #[test]
    fn each_half_runs_its_own_tiers_and_the_system_half_its_start_probe() {
        use crate::checks::{START_PROBE, SYSTEM_TESTS};
        assert_eq!(
            Half::Tiers.selection(None),
            (Vec::new(), format!("not {SYSTEM_TESTS}"))
        );
        assert_eq!(
            Half::System.selection(None),
            (Vec::new(), format!("({SYSTEM_TESTS}) or ({START_PROBE})"))
        );
        let named = ["cineris-cli".to_owned(), "cineris-tools".to_owned()];
        assert_eq!(
            Half::Tiers.selection(Some(&named)),
            (named.to_vec(), format!("not {SYSTEM_TESTS}"))
        );
        // The probe's crates are built, and only their probe is run.
        assert_eq!(
            Half::System.selection(Some(&named)),
            (
                [
                    "cineris-cli",
                    "cineris-tools",
                    "cineris-base",
                    "cineris-term"
                ]
                .map(str::to_owned)
                .to_vec(),
                format!(
                    "({SYSTEM_TESTS} and (package(=cineris-cli) or package(=cineris-tools))) or \
                     ({START_PROBE})"
                )
            )
        );
        for name in crate::checks::START_PROBE_CRATES {
            assert!(START_PROBE.contains(&format!("package({name})")), "{name}");
        }
        assert_eq!(START_PROBE.matches("package(").count(), 3);
    }

    #[test]
    fn a_decision_says_at_once_whether_the_run_is_whole() {
        let full = Decision::full("`Cargo.lock`: a manifest");
        assert!(full.is_full());
        assert_eq!(full.lines(21)[0], "FULL final run");
        let narrowed = Decision {
            ab: Ab::Crates {
                crates: vec!["cineris-cli".to_owned()],
                notes: vec!["`docs/a.md` is read by cineris-cli".to_owned()],
            },
            ..full.clone()
        };
        let lines = narrowed.lines(21);
        assert!(lines[0].starts_with("NARROWED"), "{lines:?}");
        assert!(
            lines[1].contains("the tests of 1 of 21 crates"),
            "{lines:?}"
        );
        // The size alone left out is not a full run either.
        let sizeless = Decision {
            size: false,
            ..full.clone()
        };
        assert!(sizeless.lines(21)[0].starts_with("NARROWED"));
        let reused = Decision {
            ab: Ab::Reused(earlier(None)),
            ..full.clone()
        };
        let lines = reused.lines(21);
        assert!(lines[0].starts_with("REUSED A/B"), "{lines:?}");
        assert!(lines[1].contains("run 42's stands, of 11111111 against 22222222"));
        let refused = Decision {
            not_reused: Some("the branch does not sit on main".to_owned()),
            ..full
        };
        assert!(refused.lines(21)[1].contains("does not stand, so it is run"));
    }

    /// A repository on this machine: a main branch, a branch on it, and the
    /// branch again on a main branch that moved.
    struct Repository {
        root: PathBuf,
    }

    impl Repository {
        fn new(label: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("xtask-final-{label}-{}", std::process::id()));
            let _ = crate::combine::remove_tree(&root);
            std::fs::create_dir_all(root.join("work")).unwrap();
            let repository = Self { root };
            repository.git(&["init", "--quiet", "--initial-branch=main", "."]);
            repository.git(&["config", "uploadpack.allowFilter", "true"]);
            repository.git(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
            repository
        }

        fn work(&self) -> PathBuf {
            self.root.join("work")
        }

        fn git(&self, arguments: &[&str]) -> String {
            git(&self.work(), arguments).unwrap()
        }

        /// Writes `files` and commits them: the commit.
        fn commit(&self, files: &[(&str, &str)]) -> String {
            for (path, text) in files {
                let path = self.work().join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            self.git(&["add", "--all"]);
            self.git(&["commit", "--quiet", "--message", "a change"]);
            self.git(&["rev-parse", "HEAD"])
        }

        fn commits(&self, commits: &[&str]) -> Result<Commits> {
            Commits::fetch(
                &self.root.join("commits.git"),
                &self.work().to_string_lossy(),
                commits,
            )
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = crate::combine::remove_tree(&self.root);
        }
    }

    /// The whole decision on real commits, with this workspace's own crates.
    #[test]
    #[cfg_attr(
        windows,
        ignore = "starts git some forty times, seconds on a Windows runner, for a rule whose own tests run there: the nightly runs it on Windows"
    )]
    fn sys_a_final_run_is_decided_from_the_commits_and_an_ab_stands_after_a_clean_rebase() {
        let small = ["cineris-stats", "cineris-rpc"];
        let tree = Tree::read_from(&workspace::root(), |name| small.contains(&name)).unwrap();
        let repository = Repository::new("decide");
        // Names no crate's code holds: one that did would count as its reader.
        let cli = "crates/cineris-cli/src/zz_final.rs";
        let stats = "crates/cineris-stats/src/zz_final.rs";
        let base =
            repository.commit(&[(cli, "one"), (stats, "one"), ("docs/zz-final-a.md", "one")]);
        repository.git(&["checkout", "--quiet", "-b", "branch"]);
        let head = repository.commit(&[(cli, "two"), ("docs/zz-final-a.md", "two")]);
        let decided = |head: &str, base: &str, earlier: Option<&Earlier>| {
            let mut wanted = vec![head, base];
            if let Some(earlier) = earlier {
                wanted.extend([earlier.head.as_str(), earlier.base.as_str()]);
            }
            decide(
                &tree,
                &repository.commits(&wanted).unwrap(),
                head,
                base,
                earlier,
            )
        };
        let narrowed = decided(&head, &base, None);
        let Ab::Crates { crates, .. } = &narrowed.ab else {
            panic!("{narrowed:?}");
        };
        assert_eq!(crates, &["cineris-cli"]);
        assert!(narrowed.tests && narrowed.size);

        // The main branch gains a change of another crate, and the branch is
        // rebased onto it: its A/B stands.
        let on = Earlier {
            run: 42,
            head: head.clone(),
            base: base.clone(),
            ran: Some(crates.clone()),
        };
        repository.git(&["checkout", "--quiet", "main"]);
        let moved = repository.commit(&[(stats, "two"), ("docs/zz-final-b.md", "one")]);
        repository.git(&["checkout", "--quiet", "branch"]);
        repository.git(&["rebase", "--quiet", "main"]);
        let rebased = repository.git(&["rev-parse", "HEAD"]);
        let stands = decided(&rebased, &moved, Some(&on));
        assert_eq!(stands.ab, Ab::Reused(on.clone()), "{stands:?}");
        assert!(
            stands.tests && stands.size,
            "both run again on the new head"
        );
        // Not rebased, it does not.
        let behind = decided(&head, &moved, Some(&on));
        assert!(
            behind
                .not_reused
                .as_ref()
                .is_some_and(|why| why.contains("does not sit on the main branch")),
            "{behind:?}"
        );
        assert!(!matches!(behind.ab, Ab::Reused(_)));
        // Changed since, or standing on commits that are not its line, no.
        let changed = repository.commit(&[(cli, "three")]);
        let other = decided(&changed, &moved, Some(&on));
        assert!(
            other
                .not_reused
                .as_ref()
                .is_some_and(|why| why.contains("is not the one that was measured")),
            "{other:?}"
        );
        let swapped = Earlier {
            head: base.clone(),
            base: head.clone(),
            ..on
        };
        let odd = decided(&rebased, &moved, Some(&swapped));
        assert!(
            odd.not_reused
                .as_ref()
                .is_some_and(|why| why.contains("is not a commit both")),
            "{odd:?}"
        );
        // Documentation alone runs nothing.
        repository.git(&["checkout", "--quiet", "main"]);
        let pages = repository.commit(&[("docs/zz-final-a.md", "three")]);
        let nothing = decided(&pages, &moved, None);
        assert_eq!(
            (&nothing.ab, nothing.tests, nothing.size),
            (&Ab::Skipped, false, false)
        );
        // A commit that is not there is a full run, or no fetch at all.
        assert!(repository.commits(&[HEAD]).is_err());
        let commits = repository.commits(&[&head, &base]).unwrap();
        assert!(decide(&tree, &commits, HEAD, &base, None).is_full());
    }

    /// A diff of hundreds of files is looked up as fast as one of a few, a
    /// crate that reads another's file is found, and a name many tests give a
    /// file of their own is nobody's.
    #[test]
    fn the_readers_of_hundreds_of_files_are_looked_up_at_once() {
        let framing =
            std::fs::read_to_string(workspace::root().join("crates/cineris-base/src/framing.rs"))
                .unwrap();
        let own_file =
            "fn f(ws: &Ws) { ws.file(\"src/lib.rs\", \"\"); ws.file(\"src/a.rs\", \"\"); }";
        let tree = Tree {
            packages: Vec::new(),
            folders: Vec::new(),
            index: Index::new([
                (
                    "cineris-base",
                    "crates/cineris-base",
                    "crates/cineris-base/src/framing.rs",
                    framing.as_str(),
                ),
                (
                    "cineris-tools",
                    "crates/cineris-tools",
                    "crates/cineris-tools/tests/it/list.rs",
                    own_file,
                ),
            ]),
            binary: Err(String::new()),
        };
        let change = |path: &str| {
            let side = |blob: &str| final_rule::Side {
                mode: "100644".to_owned(),
                blob: blob.to_owned(),
            };
            Change {
                path: path.to_owned(),
                old: side(HEAD),
                new: side(BASE),
            }
        };
        let golden = "crates/cineris-protocol/tests/golden/v1-session.jsonl";
        let mut changes: Vec<Change> = (0..5000)
            .map(|at| change(&format!("crates/cineris-stats/src/zz_{at}.rs")))
            .collect();
        changes.push(change(golden));
        changes.push(change("crates/cineris-core/src/lib.rs"));
        let readers = tree.readers(&[&changes]);
        assert_eq!(readers.len(), 5002);
        // The base's framing test reads the protocol's golden session.
        assert!(
            readers[golden].tests.contains("cineris-base"),
            "{:?}",
            readers[golden]
        );
        assert!(readers["crates/cineris-core/src/lib.rs"].is_empty());
        assert!(readers["crates/cineris-stats/src/zz_7.rs"].is_empty());
    }

    #[test]
    fn a_run_is_a_final_run_by_its_jobs_or_its_record() {
        use crate::try_result::{Job, Status};
        let status = |names: &[&str]| Status {
            workflow: "try".to_owned(),
            status: "completed".to_owned(),
            conclusion: Some("success".to_owned()),
            sha: "abc".to_owned(),
            jobs: names
                .iter()
                .map(|name| Job {
                    id: 1,
                    name: (*name).to_owned(),
                    conclusion: Some("success".to_owned()),
                })
                .collect(),
        };
        let nothing = |_: &str| -> Result<Option<PathBuf>> { Ok(None) };
        assert_eq!(
            halves_of(&status(&["try-windows", "try-linux"]), &nothing),
            None,
            "an ordinary run on both systems"
        );
        let halves = halves_of(&status(&["try-windows", "try-windows-system"]), &nothing).unwrap();
        assert_eq!(halves.len(), 2);
        assert!(halves.iter().all(|half| half.record.is_err()));
        // The system half's job is not listed, and the other's record says
        // what the run was: a final run with a half missing.
        let folder = std::env::temp_dir().join(format!("xtask-final-half-{}", std::process::id()));
        record(Half::Tiers, Did::Ran).write(&folder).unwrap();
        let halves = halves_of(&status(&["try-windows"]), &|name| {
            Ok((name == "try-windows").then(|| folder.clone()))
        });
        std::fs::remove_dir_all(&folder).unwrap();
        let halves = halves.unwrap();
        assert_eq!(halves.len(), 1);
        let why = verdict(&halves).unwrap_err().join("; ");
        assert!(why.contains("is not in the run"), "{why}");
    }
}
