//! A run shared out among machines: `--shard K/N` runs the K-th of N shares
//! of the breaks a run chooses, and `--gather DIR --shards N` reads the N
//! records the shares left and prints the one report an unshared run would
//! have printed, with its exit status (`docs/testing-and-ci.md`, "Breaking
//! the code on purpose").
//!
//! Every share chooses the breaks as the whole run would (names, lists,
//! `--file`, `--changed`), then takes its own part of them: the breaks in
//! the order of the sets of crates whose tests they run, dealt to the
//! shares in turn, so that each share has its even part of every set's
//! breaks. A break's time is mostly its set's (a break of `cineris-core`
//! takes six times one of `cineris-policy`), so each share's time is near
//! the others', and every break is in exactly one share.
//!
//! A share writes its record ([`RECORD`]) twice: what it chose, before it
//! runs anything, and how it ended, with what it found for each break of its
//! own, when it ends. A record with no end is a share that was stopped; a
//! share with no record is one that ended before it chose. Both are named,
//! and neither is ever read as a pass.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::NotJudged;
use super::drive::{self, Finished, KeptLines};
use super::list::{Break, Expect, Os};
use super::needs;
use crate::Result;

/// The file a share's record is kept in, in the run's scratch directory.
pub(crate) const RECORD: &str = "shard.json";

/// The most shares a run may be cut into: each is a runner, and a build
/// from cold.
pub(crate) const MOST: usize = 10;

/// Which share of a run this is: the `index`-th, counted from 1, of `of`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shard {
    pub(crate) index: usize,
    pub(crate) of: usize,
}

impl Shard {
    /// `K/N`: share K of N, with N from 2 to [`MOST`].
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let refused = || {
            format!(
                "`--shard {text}`: K/N, share K of N, with N from 2 to {MOST} and K from 1 to N"
            )
        };
        let (index, of) = text.split_once('/').ok_or_else(refused)?;
        let index: usize = index.trim().parse().map_err(|_| refused())?;
        let of: usize = of.trim().parse().map_err(|_| refused())?;
        if !(2..=MOST).contains(&of) || index == 0 || index > of {
            return Err(refused());
        }
        Ok(Self { index, of })
    }
}

/// The share `shard` of `breaks`: the breaks in the order of their sets of
/// crates (each set where its first break is), each set in the lists'
/// order, dealt to the `shard.of` shares in turn, the first to share 1.
/// Each share has every set's breaks but one at most of its even part, and
/// the shares' lengths differ by one at most. A share may be empty, when
/// there are fewer breaks than shares.
///
/// Dealt, not cut: a cut into runs kept each set's breaks together, so that
/// a share ran few sets' tests with nothing broken, and put all of a slow
/// set's breaks in one or two shares. On 187 breaks of `cineris-policy`
/// and `cineris-core` in five shares, those took 24 and 28 minutes and the
/// first two 6 and 7. Dealt, each share runs the tests with nothing broken
/// of more sets, which is a run of each set's tests and no build of its
/// own: a minute or two on a runner.
pub(crate) fn share(breaks: &[Break], shard: Shard) -> Result<Vec<Break>> {
    let mut sets: Vec<(Vec<String>, Vec<&Break>)> = Vec::new();
    for one in breaks {
        let mut set = one.test_packages()?;
        set.sort();
        set.dedup();
        match sets.iter_mut().find(|(each, _)| *each == set) {
            Some((_, members)) => members.push(one),
            None => sets.push((set, vec![one])),
        }
    }
    let ordered: Vec<&Break> = sets.into_iter().flat_map(|(_, members)| members).collect();
    Ok(ordered
        .into_iter()
        .enumerate()
        .filter(|(place, _)| place % shard.of == shard.index - 1)
        .map(|(_, one)| one.clone())
        .collect())
}

/// What a share chose, kept until it ends.
#[derive(Debug)]
pub(crate) struct Plan {
    /// Every break the run chose, in the lists' order, those of the other
    /// system's code included.
    chosen: Vec<String>,
    /// What the choice said (`--changed`'s summary), to be said once.
    note: Option<String>,
    /// The chosen breaks of code only the other system builds.
    elsewhere: Vec<Break>,
    /// The chosen breaks whose needs the share's machine does not meet.
    not_judged: Vec<NotJudged>,
    /// This share's breaks.
    mine: Vec<Break>,
    /// The code the share ran, as its results are keyed.
    code: u64,
    /// What the share said when the run chose no break, said again by the
    /// gathering in place of a report.
    nothing: Option<String>,
}

/// A share of a run, from the moment its arguments are read: where its
/// record goes, and what it chose once it has.
#[derive(Debug)]
pub(crate) struct State {
    pub(crate) shard: Shard,
    root: PathBuf,
    /// The run's scratch directory, where the results and the record are.
    scratch: PathBuf,
    plan: Option<Plan>,
    /// The choice's note, until the plan is made.
    note: Option<String>,
}

impl State {
    /// The state of share `shard` of a run of the tree at `root` whose
    /// results are in `scratch`. A record an earlier share left there is
    /// removed: a share stopped before it wrote its own must leave none,
    /// and never another run's.
    pub(crate) fn new(shard: Shard, root: &Path, scratch: &Path) -> Result<Self> {
        for record in [
            scratch.join(RECORD),
            scratch.join(format!("{RECORD}.partial")),
        ] {
            match fs::remove_file(&record) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "could not remove an earlier share's record {}: {error}",
                        record.display()
                    ));
                }
            }
        }
        Ok(Self {
            shard,
            root: root.to_owned(),
            scratch: scratch.to_owned(),
            plan: None,
            note: None,
        })
    }

    /// Keeps what the choice of breaks said, for the gathered report.
    pub(crate) fn note(&mut self, said: &str) {
        self.note = Some(said.to_owned());
    }

    /// Takes this share of `here` (the chosen breaks this system runs),
    /// writes what it chose, and returns its breaks. `chosen` is every break
    /// chosen, `elsewhere` those of the other system's code, `not_judged`
    /// those whose needs this machine does not meet.
    pub(crate) fn choose(
        &mut self,
        chosen: &[Break],
        elsewhere: &[Break],
        not_judged: &[NotJudged],
        here: &[Break],
    ) -> Result<Vec<Break>> {
        let mine = share(here, self.shard)?;
        self.plan = Some(Plan {
            chosen: chosen.iter().map(|one| one.id.clone()).collect(),
            note: self.note.take(),
            elsewhere: elsewhere.to_vec(),
            not_judged: not_judged.to_vec(),
            mine: mine.clone(),
            code: drive::code_of(&self.root)?,
            nothing: None,
        });
        self.write(None)?;
        Ok(mine)
    }

    /// Writes that the run chose no break, with what the share said of it
    /// (`said`), which the gathering says in its place.
    pub(crate) fn nothing(&mut self, said: &str) -> Result<()> {
        self.choose(&[], &[], &[], &[])?;
        if let Some(plan) = self.plan.as_mut() {
            plan.nothing = Some(said.to_owned());
        }
        self.write(None)
    }

    /// Writes the record with how the share ended: its exit status, the
    /// message it ended with, and what is kept for each of its breaks.
    pub(crate) fn finish(
        &self,
        outcome: &Result<Finished>,
        status: u8,
        message: Option<&str>,
    ) -> Result<()> {
        let results: Vec<Value> = match &self.plan {
            Some(plan) => drive::kept_lines(&self.scratch, &plan.mine, plan.code)?
                .iter()
                .zip(&plan.mine)
                .map(|(kept, one)| kept.to_json(&one.id))
                .collect(),
            None => Vec::new(),
        };
        let (finished, flagged, left, error) = match outcome {
            Ok(Finished::Complete { flagged }) => ("complete", *flagged, 0, None),
            Ok(Finished::Unfinished { left }) => ("unfinished", 0, *left, None),
            Err(_) => ("error", 0, 0, message),
        };
        let end = json!({
            "status": status,
            "finished": finished,
            "flagged": flagged,
            "left": left,
            "error": error,
            "message": message,
            "results": results,
        });
        self.write(Some(end))
    }

    fn write(&self, end: Option<Value>) -> Result<()> {
        let mut record = json!({
            "shard": self.shard.index,
            "of": self.shard.of,
            "os": Os::here().word(),
            "end": end,
        });
        if let Some(plan) = &self.plan {
            record["plan"] = json!({
                "chosen": plan.chosen,
                "note": plan.note,
                "elsewhere": plan.elsewhere.iter().map(summary).collect::<Vec<_>>(),
                "not_judged": plan
                    .not_judged
                    .iter()
                    .map(|each| {
                        let mut kept = summary(&each.one);
                        kept["why"] = json!(each.why);
                        kept
                    })
                    .collect::<Vec<_>>(),
                "mine": plan.mine.iter().map(summary).collect::<Vec<_>>(),
                "code": format!("{:016x}", plan.code),
                "nothing": plan.nothing,
            });
        }
        fs::create_dir_all(&self.scratch)
            .map_err(|error| format!("could not create {}: {error}", self.scratch.display()))?;
        let path = self.scratch.join(RECORD);
        let text = serde_json::to_string_pretty(&record)
            .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        // Written whole and then renamed: a share stopped while it writes
        // leaves its last record, never half of one.
        let partial = self.scratch.join(format!("{RECORD}.partial"));
        fs::write(&partial, text)
            .map_err(|error| format!("could not write {}: {error}", partial.display()))?;
        fs::rename(&partial, &path)
            .map_err(|error| format!("could not write {}: {error}", path.display()))
    }
}

/// What the report needs of a break, and its result's place.
fn summary(one: &Break) -> Value {
    json!({
        "id": one.id,
        "list": one.list,
        "line": one.line,
        "rule": one.rule,
        "file": one.file,
        "caught_by": one.caught_by,
        "survives": one.expect == Expect::Survives,
        "os": one.os.map(Os::word),
        "needs": (!one.needs.is_empty()).then(|| needs::words(&one.needs)),
    })
}

/// A break as [`summary`] kept it: enough of it to judge and report.
fn from_summary(value: &Value) -> Result<Break> {
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("a break in a share's record has no `{key}`"))
    };
    let os = match value.get("os").and_then(Value::as_str) {
        None => None,
        Some("linux") => Some(Os::Linux),
        Some("windows") => Some(Os::Windows),
        Some(other) => return Err(format!("a break in a share's record is for `{other}`")),
    };
    let needs = match value.get("needs").and_then(Value::as_str) {
        None => Vec::new(),
        Some(text) => needs::parse(text)
            .map_err(|why| format!("a break in a share's record needs `{text}`: {why}"))?,
    };
    Ok(Break {
        id: text("id")?,
        list: text("list")?,
        line: value
            .get("line")
            .and_then(Value::as_u64)
            .and_then(|line| usize::try_from(line).ok())
            .unwrap_or(0),
        rule: text("rule")?,
        file: text("file")?,
        caught_by: value
            .get("caught_by")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        expect: if value.get("survives").and_then(Value::as_bool) == Some(true) {
            Expect::Survives
        } else {
            Expect::Caught
        },
        os,
        needs,
        ..unknown(String::new())
    })
}

/// A break known only by its id: one of a share whose record is missing.
fn unknown(id: String) -> Break {
    Break {
        id,
        list: String::new(),
        line: 0,
        rule: String::new(),
        file: String::new(),
        anchor: None,
        find: String::new(),
        in_string: false,
        replace: String::new(),
        occurrence: None,
        packages: Vec::new(),
        caught_by: Vec::new(),
        expect: Expect::Caught,
        os: None,
        needs: Vec::new(),
    }
}

/// One share's record, read.
#[derive(Debug)]
struct Record {
    shard: usize,
    of: usize,
    os: String,
    plan: Option<ReadPlan>,
    end: Option<End>,
}

#[derive(Debug)]
struct ReadPlan {
    chosen: Vec<String>,
    note: Option<String>,
    elsewhere: Vec<Break>,
    not_judged: Vec<NotJudged>,
    mine: Vec<Break>,
    code: String,
    nothing: Option<String>,
}

#[derive(Debug)]
struct End {
    status: u64,
    finished: String,
    error: Option<String>,
    /// What is kept for each break of the share, by its id.
    results: BTreeMap<String, KeptLines>,
}

fn read_record(path: &Path) -> Result<Record> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| format!("{} is not a share's record: {error}", path.display()))?;
    let number = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_u64)
            .and_then(|number| usize::try_from(number).ok())
            .ok_or_else(|| format!("{} has no `{key}`", path.display()))
    };
    let breaks = |plan: &Value, key: &str| -> Result<Vec<Break>> {
        plan.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(from_summary)
            .collect()
    };
    let plan = match value.get("plan").filter(|plan| !plan.is_null()) {
        Some(plan) => Some(ReadPlan {
            chosen: plan
                .get("chosen")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            note: plan.get("note").and_then(Value::as_str).map(str::to_owned),
            elsewhere: breaks(plan, "elsewhere")?,
            not_judged: plan
                .get("not_judged")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|each| {
                    Ok(NotJudged {
                        one: from_summary(each)?,
                        why: each
                            .get("why")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect::<Result<Vec<_>>>()?,
            mine: breaks(plan, "mine")?,
            code: plan
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            nothing: plan
                .get("nothing")
                .and_then(Value::as_str)
                .map(str::to_owned),
        }),
        None => None,
    };
    let end = match value.get("end").filter(|end| !end.is_null()) {
        Some(end) => {
            let mut results = BTreeMap::new();
            for each in end
                .get("results")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let kept = KeptLines::from_json(each);
                if let Some(id) = each.get("id").and_then(Value::as_str) {
                    results.insert(id.to_owned(), kept);
                }
            }
            Some(End {
                status: end.get("status").and_then(Value::as_u64).unwrap_or(1),
                finished: end
                    .get("finished")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                error: end.get("error").and_then(Value::as_str).map(str::to_owned),
                results,
            })
        }
        None => None,
    };
    Ok(Record {
        shard: number("shard")?,
        of: number("of")?,
        os: value
            .get("os")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        plan,
        end,
    })
}

/// Every share's record under `directory`: a file named [`RECORD`] in it or
/// in a folder of it (an artifact is downloaded into a folder of its own).
fn records_under(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    // No folder: no share kept a record, which each share is named for.
    if !directory.exists() {
        return Ok(found);
    }
    let direct = directory.join(RECORD);
    if direct.is_file() {
        found.push(direct);
    }
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("could not list {}: {error}", directory.display()))?;
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    for folder in folders {
        let record = folder.join(RECORD);
        if record.is_file() {
            found.push(record);
        }
    }
    Ok(found)
}

/// `--gather DIRECTORY --shards N`: reads the records of the N shares of a
/// run under `directory`, says how each ended, and prints what an unshared
/// run prints of its breaks: a line for each break with a result, in the
/// lists' order, and the report. It ends as that run would: what it says
/// of the breaks decides, unless a share is missing, did not finish, ended
/// with an error, or ran other code or another choice than the rest, each
/// of which is an error that names it.
pub(crate) fn gather(directory: &Path, of: usize, say: &mut dyn FnMut(&str)) -> Result<Finished> {
    let mut problems: Vec<String> = Vec::new();
    let mut records: BTreeMap<usize, Record> = BTreeMap::new();
    for path in records_under(directory)? {
        let record = read_record(&path)?;
        if record.of != of {
            problems.push(format!(
                "{} is share {} of {}, not of {of}: a record of another run",
                path.display(),
                record.shard,
                record.of
            ));
            continue;
        }
        if records.contains_key(&record.shard) {
            problems.push(format!(
                "two records of share {} of {of}: a record of another run is among them",
                record.shard
            ));
            continue;
        }
        records.insert(record.shard, record);
    }
    let oses: std::collections::BTreeSet<&str> =
        records.values().map(|record| record.os.as_str()).collect();
    if oses.len() > 1 {
        problems.push(format!(
            "the records are of more than one system ({}): each system's shares are gathered \
             apart",
            oses.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }

    say(&format!(
        "Gathering the {of} shares of the run{}:",
        records
            .values()
            .next()
            .map_or_else(String::new, |record| format!(" on {}", record.os))
    ));
    for index in 1..=of {
        let line = match records.get(&index) {
            None => {
                problems.push(format!(
                    "share {index} of {of} left no record: its job ended before it chose its \
                     breaks, or its record was not kept. Its log says why"
                ));
                "no record".to_owned()
            }
            Some(record) => {
                let breaks = record.plan.as_ref().map_or_else(
                    || "chose nothing".to_owned(),
                    |plan| format!("{} break(s)", plan.mine.len()),
                );
                match &record.end {
                    None => {
                        problems.push(format!(
                            "share {index} of {of} did not finish: it was stopped while it ran \
                             (its job's time limit, or a cancel), or failed before it chose \
                             its breaks, and its breaks have no verdict here; its log says why"
                        ));
                        format!("{breaks}, stopped before it ended")
                    }
                    Some(end) => {
                        if let Some(error) = &end.error {
                            let no_diff =
                                end.status == u64::from(super::NO_DIFF) && record.plan.is_none();
                            // Every break chosen is the other system's: each
                            // share refused as the run would, and the
                            // gathering says it once, below.
                            let all_elsewhere = record.plan.as_ref().is_some_and(|plan| {
                                plan.mine.is_empty()
                                    && !plan.elsewhere.is_empty()
                                    && plan.elsewhere.len() == plan.chosen.len()
                            });
                            if !no_diff && !all_elsewhere {
                                problems.push(format!("share {index} of {of}: {error}"));
                            }
                        } else if end.finished == "unfinished" {
                            problems.push(format!(
                                "share {index} of {of} ran out of time with work left"
                            ));
                        }
                        format!("{breaks}, ended with exit status {}", end.status)
                    }
                }
            }
        };
        say(&format!("  share {index}/{of}: {line}"));
    }

    // Every share that could not read the diff, and none that could: what
    // the run itself would have ended with.
    let no_diff: Vec<&Record> = records
        .values()
        .filter(|record| {
            record.plan.is_none()
                && record
                    .end
                    .as_ref()
                    .is_some_and(|end| end.status == u64::from(super::NO_DIFF))
        })
        .collect();
    if no_diff.len() == of {
        let why = no_diff[0]
            .end
            .as_ref()
            .and_then(|end| end.error.clone())
            .unwrap_or_default();
        let why = why
            .strip_prefix("nothing was run: `--changed` could not read the diff. ")
            .unwrap_or(&why)
            .to_owned();
        return Err(format!("{}{why}", super::NO_DIFF_MARK));
    } else if !no_diff.is_empty() {
        problems.push(format!(
            "{} share(s) could not read the diff and the others could",
            no_diff.len()
        ));
    }

    let plans: Vec<(usize, &ReadPlan)> = records
        .iter()
        .filter_map(|(index, record)| record.plan.as_ref().map(|plan| (*index, plan)))
        .collect();
    let Some((_, first)) = plans.first() else {
        say("");
        if problems.is_empty() {
            return Err(format!(
                "no share chose its breaks, and none said why: {}",
                directory.display()
            ));
        }
        return Err(problems.join("; "));
    };
    for (index, plan) in &plans[1..] {
        if plan.code != first.code {
            problems.push(format!(
                "share {index} ran other code than share {}: the shares did not check out one \
                 tree",
                plans[0].0
            ));
        }
        let ids = |plan: &ReadPlan| -> Vec<String> {
            plan.not_judged
                .iter()
                .map(|each| each.one.id.clone())
                .collect()
        };
        if ids(plan) != ids(first) {
            problems.push(format!(
                "share {index} could not judge other breaks than share {}: the shares ran on \
                 machines that differ in what the breaks need",
                plans[0].0
            ));
        }
        if plan.chosen != first.chosen {
            problems.push(format!(
                "share {index} chose other breaks than share {}: the shares were not given one \
                 command",
                plans[0].0
            ));
        }
    }

    // Each chosen break this system runs, with the share that ran it.
    let mut whose: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, plan) in &plans {
        for one in &plan.mine {
            whose.entry(one.id.as_str()).or_default().push(*index);
        }
    }
    let elsewhere: Vec<&str> = first
        .elsewhere
        .iter()
        .map(|one| one.id.as_str())
        .chain(first.not_judged.iter().map(|each| each.one.id.as_str()))
        .collect();
    let mut entries: Vec<(Break, KeptLines)> = Vec::new();
    for id in &first.chosen {
        if elsewhere.contains(&id.as_str()) {
            continue;
        }
        let shares = whose.get(id.as_str()).cloned().unwrap_or_default();
        if shares.len() > 1 {
            problems.push(format!(
                "`{id}` was run by more than one share ({shares:?})"
            ));
        }
        let found = shares.first().and_then(|index| {
            let record = &records[index];
            let one = record
                .plan
                .as_ref()?
                .mine
                .iter()
                .find(|one| one.id == *id)?
                .clone();
            let kept = record
                .end
                .as_ref()
                .and_then(|end| end.results.get(id).cloned())
                .unwrap_or_default();
            Some((one, kept))
        });
        match found {
            Some(entry) => entries.push(entry),
            None => {
                if shares.is_empty() && plans.len() == of {
                    problems.push(format!("`{id}` was chosen and no share ran it"));
                }
                entries.push((unknown(id.clone()), KeptLines::default()));
            }
        }
    }
    for id in whose.keys() {
        if !first.chosen.iter().any(|chosen| chosen == id) {
            problems.push(format!(
                "`{id}` was run by a share and is not among the breaks chosen"
            ));
        }
    }

    say("");
    if let Some(note) = &first.note {
        say(note);
    }
    let elsewhere_breaks = first.elsewhere.clone();
    if let Some(said) = super::left_elsewhere(&elsewhere_breaks) {
        say(&said);
    }
    let not_judged = first.not_judged.clone();
    if let Some(said) = super::not_judged_here(&not_judged) {
        say(&said);
    }
    if entries.is_empty() {
        if elsewhere_breaks.is_empty() && not_judged.is_empty() {
            say(first
                .nothing
                .as_deref()
                .unwrap_or("Nothing to run: no break was chosen."));
        }
    } else {
        let finished = drive::gathered(&entries, not_judged.len(), say);
        let all_ended_complete = records.len() == of
            && records.values().all(|record| {
                record
                    .end
                    .as_ref()
                    .is_some_and(|end| end.finished == "complete")
            });
        if let Finished::Unfinished { left } = finished
            && all_ended_complete
        {
            problems.push(format!(
                "every share said it finished, and {left} break(s) have no result in their \
                 records"
            ));
        }
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        // Said, as the run says it, only of a run that ended.
        if !elsewhere_breaks.is_empty() {
            say(&super::left_elsewhere_at_the_end(elsewhere_breaks.len()));
        }
        if !not_judged.is_empty() {
            say(&super::not_judged_at_the_end(not_judged.len()));
        }
        return Ok(finished);
    }
    if problems.is_empty() {
        if let Some(refusal) = super::nothing_run_here(&[], &not_judged, &elsewhere_breaks) {
            return Err(refusal);
        }
        if !not_judged.is_empty() {
            say(&super::not_judged_at_the_end(not_judged.len()));
        }
        return Ok(Finished::Complete { flagged: 0 });
    }
    Err(problems.join("; "))
}

#[cfg(test)]
mod tests {
    use super::super::tests::breaks;
    use super::{Shard, share};

    #[test]
    fn a_share_is_k_of_n_with_n_from_two_to_ten() {
        assert_eq!(Shard::parse("2/5"), Ok(Shard { index: 2, of: 5 }));
        assert_eq!(Shard::parse("10/10"), Ok(Shard { index: 10, of: 10 }));
        for refused in ["1/1", "0/3", "4/3", "1/11", "3", "a/b", "1/", "/2", ""] {
            assert!(Shard::parse(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn every_break_is_in_one_share_and_each_share_has_its_part_of_every_set() {
        let body = |crate_name: &str| {
            format!("rule: r\nfile: crates/{crate_name}/src/lib.rs\nfind: x\nreplace: y\n")
        };
        // Interleaved in the list: a, b, a, c, b, a, c.
        let mut text = String::new();
        for (index, crate_name) in ["a", "b", "a", "c", "b", "a", "c"].iter().enumerate() {
            text.push_str(&format!("[break] n{index}\n{}\n", body(crate_name)));
        }
        let all = breaks("mixed", &text);
        for of in 2..=10 {
            let shares: Vec<Vec<String>> = (1..=of)
                .map(|index| {
                    share(&all, Shard { index, of })
                        .unwrap()
                        .into_iter()
                        .map(|one| one.id)
                        .collect()
                })
                .collect();
            let mut seen: Vec<&String> = shares.iter().flatten().collect();
            seen.sort();
            let mut ids: Vec<&String> = all.iter().map(|one| &one.id).collect();
            ids.sort();
            assert_eq!(seen, ids, "{of} shares: every break once");
            // Each share has its even part of each set: a's three, b's two
            // and c's two breaks, dealt in turn.
            for set in [
                ["mixed/n0", "mixed/n2", "mixed/n5"].as_slice(),
                &["mixed/n1", "mixed/n4"],
                &["mixed/n3", "mixed/n6"],
            ] {
                let parts: Vec<usize> = shares
                    .iter()
                    .map(|share| share.iter().filter(|id| set.contains(&id.as_str())).count())
                    .collect();
                let most = parts.iter().max().copied().unwrap_or(0);
                let least = parts.iter().min().copied().unwrap_or(0);
                assert!(most - least <= 1, "{of} shares, set {set:?}: {parts:?}");
            }
            let lengths: Vec<usize> = shares.iter().map(Vec::len).collect();
            let most = lengths.iter().max().copied().unwrap_or(0);
            let least = lengths.iter().min().copied().unwrap_or(0);
            assert!(most - least <= 1, "{of} shares: {lengths:?}");
        }
        // Two shares: the sets in order (a's n0 n2 n5, b's n1 n4, c's n3
        // n6), dealt in turn.
        let first: Vec<String> = share(&all, Shard { index: 1, of: 2 })
            .unwrap()
            .into_iter()
            .map(|one| one.id)
            .collect();
        assert_eq!(first, ["mixed/n0", "mixed/n5", "mixed/n4", "mixed/n6"]);
    }
}
