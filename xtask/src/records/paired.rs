//! An A/B's rounds as pairs: each round measured both trees on one runner,
//! so a round's base and head are a pair, and the change is the median of
//! the pairs' differences (head − base), not the difference of two medians
//! taken apart. `ci-times --ab` prints and writes these tables below each
//! OS's tier table: each tier, then each crate's time in each tier, the
//! crates the diff touches first.
//!
//! Which crates the diff touches is read from GitHub, as `ci-times` must
//! work in a copy with no `.git`: the A/B job's own log names the commit its
//! base was checked out at ([`checkouts_of`]), the compare API lists the
//! files that changed between the two ([`compared_files`]), and a file is of
//! the crate whose folder holds it ([`crate_of_file`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::Value;

use super::{Compared, against_label, signed, thousands};
use crate::Result;
use crate::perf_ab::median;
use crate::tiers::{self, Tier};

/// A row of a paired table: what it is of, and each round's (base, head)
/// time above the start of a test's process, in seconds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub(crate) rounds: Vec<(f64, f64)>,
}

impl Row {
    /// The median of the rounds' differences, head − base, each round's
    /// pair taken together.
    pub(crate) fn change(&self) -> f64 {
        if self.rounds.is_empty() {
            return 0.0;
        }
        median(self.rounds.iter().map(|(base, head)| head - base).collect())
    }

    /// Each side's median of the rounds: (base, head).
    pub(crate) fn medians(&self) -> (f64, f64) {
        if self.rounds.is_empty() {
            return (0.0, 0.0);
        }
        (
            median(self.rounds.iter().map(|(base, _)| *base).collect()),
            median(self.rounds.iter().map(|(_, head)| *head).collect()),
        )
    }

    /// Whether every round on both sides took less than `floor` seconds.
    fn below(&self, floor: f64) -> bool {
        self.rounds
            .iter()
            .all(|(base, head)| *base < floor && *head < floor)
    }
}

/// Each tier's paired row, in the order of [`Tier::ALL`]: each round's time
/// above `one.start`, the start both sides are held to.
pub(crate) fn tier_rows(one: &Compared) -> Vec<(Tier, Row)> {
    Tier::ALL
        .iter()
        .map(|tier| {
            let rounds = one
                .base_rounds
                .iter()
                .zip(&one.head_rounds)
                .map(|(base, head)| {
                    (
                        tiers::total(base, *tier, one.start).above_start,
                        tiers::total(head, *tier, one.start).above_start,
                    )
                })
                .collect();
            (*tier, Row { rounds })
        })
        .collect()
}

/// Each crate's paired row in each tier it has a test of, on either side in
/// any round, keyed by crate and tier. A round where a side ran none of the
/// crate's tests of the tier counts it as nothing.
pub(crate) fn crate_rows(one: &Compared) -> BTreeMap<(String, Tier), Row> {
    let rounds = one.base_rounds.len().min(one.head_rounds.len());
    let mut rows: BTreeMap<(String, usize), Row> = BTreeMap::new();
    for (round, sides) in one.base_rounds.iter().zip(&one.head_rounds).enumerate() {
        for (side, cases) in [sides.0, sides.1].into_iter().enumerate() {
            for case in cases {
                let key = (
                    tiers::crate_of(&case.binary).to_owned(),
                    Tier::of(&case.binary, &case.name).index(),
                );
                let row = rows.entry(key).or_insert_with(|| Row {
                    rounds: vec![(0.0, 0.0); rounds],
                });
                let pair = &mut row.rounds[round];
                let time = case.above(one.start);
                if side == 0 {
                    pair.0 += time;
                } else {
                    pair.1 += time;
                }
            }
        }
    }
    rows.into_iter()
        .map(|((name, tier), row)| ((name, Tier::ALL[tier]), row))
        .collect()
}

/// The crates the diff touches, or why that is not known.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Touched {
    Known {
        /// The commits compared, as the A/B checked them out.
        base: String,
        head: String,
        /// The crates whose folders hold a changed file.
        crates: BTreeSet<String>,
        /// How many files changed, and those in no crate's folder.
        files: usize,
        outside: Vec<String>,
        /// What the compare said that a reader should know: the base not
        /// where the head left it, a list GitHub cut.
        notes: Vec<String>,
    },
    Unknown(String),
}

/// What a `try` job's GitHub log says it checked out: (head, base). The
/// head is the ref of the checkout with no `path` (empty, the run's own
/// commit, when it names none); the base is the ref of the checkout into
/// `ab-base`, the A/B's other tree. Each `Run actions/checkout` step lists
/// its inputs as `  ref: …` and `  path: …` lines below it.
pub(crate) fn checkouts_of(lines: &[String]) -> (Option<String>, Option<String>) {
    let mut head = None;
    let mut base = None;
    let mut step: Option<(Option<String>, Option<String>)> = None;
    let mut finish = |step: Option<(Option<String>, Option<String>)>| {
        if let Some((reference, path)) = step {
            match path.as_deref() {
                Some("ab-base") => base = base.take().or(reference),
                None => head = head.take().or(reference),
                Some(_) => {}
            }
        }
    };
    for line in lines {
        let text = without_time(line);
        if text.starts_with("##[group]Run actions/checkout@") {
            finish(step.take());
            step = Some((None, None));
            continue;
        }
        if text.starts_with("##[endgroup]") {
            finish(step.take());
            continue;
        }
        if let Some((reference, path)) = step.as_mut() {
            let input = text.trim();
            if let Some(value) = input.strip_prefix("ref: ") {
                *reference = Some(value.trim().to_owned()).filter(|value| !value.is_empty());
            } else if let Some(value) = input.strip_prefix("path: ") {
                *path = Some(value.trim().to_owned());
            }
        }
    }
    finish(step);
    (head, base)
}

/// A GitHub log's line without the time it starts with
/// (`2026-12-05T07:56:20.7845923Z `).
pub(crate) fn without_time(line: &str) -> &str {
    match line.split_once(' ') {
        Some((first, rest))
            if first.len() >= 20
                && first.ends_with('Z')
                && first.as_bytes()[0].is_ascii_digit()
                && first.contains('T') =>
        {
            rest
        }
        _ => line,
    }
}

/// The most files GitHub's compare lists: a longer diff is cut there.
const COMPARE_MOST_FILES: usize = 300;

/// What `GET /repos/{owner}/{repo}/compare/BASE...HEAD` says: each changed
/// file's path (and a renamed file's old one), how many files changed, and
/// the notes a reader needs (the head not built on the base, a list cut at
/// GitHub's limit).
pub(crate) fn compared_files(json: &str, base: &str) -> Result<(Vec<String>, usize, Vec<String>)> {
    let value: Value =
        serde_json::from_str(json).map_err(|error| format!("the compare: {error}"))?;
    let listed = value
        .get("files")
        .and_then(Value::as_array)
        .ok_or("the compare lists no `files`")?;
    let mut files = Vec::new();
    for file in listed {
        for key in ["filename", "previous_filename"] {
            if let Some(name) = file.get(key).and_then(Value::as_str) {
                files.push(name.to_owned());
            }
        }
    }
    let mut notes = Vec::new();
    if listed.len() >= COMPARE_MOST_FILES {
        notes.push(format!(
            "GitHub lists at most {COMPARE_MOST_FILES} files of a diff, so the crates are of \
             those"
        ));
    }
    let behind = value.get("behind_by").and_then(Value::as_u64).unwrap_or(0);
    if behind > 0 {
        let merge_base: String = value
            .get("merge_base_commit")
            .and_then(|commit| commit.get("sha"))
            .and_then(Value::as_str)
            .unwrap_or("?")
            .chars()
            .take(7)
            .collect();
        notes.push(format!(
            "the head is not built on the base `{}`: it is {behind} commit(s) behind it, and \
             the files are the head's own changes since `{merge_base}`, not what the base \
             changed since",
            base.chars().take(7).collect::<String>()
        ));
    }
    Ok((files, listed.len(), notes))
}

/// The crate whose folder holds `file`, a path from the repository's root
/// with `/`: the package of the longest folder that is a prefix of it.
/// `packages` are (name, folder) pairs, the folder relative to the root
/// with no `/` at its end (`crates/cineris-agent`; `` for a package at the
/// root).
pub(crate) fn crate_of_file<'a>(file: &str, packages: &'a [(String, String)]) -> Option<&'a str> {
    packages
        .iter()
        .filter(|(_, folder)| {
            folder.is_empty()
                || file
                    .strip_prefix(folder.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|(_, folder)| folder.len())
        .map(|(name, _)| name.as_str())
}

/// The crates `files` touch, and the files in no crate's folder.
pub(crate) fn touched_crates(
    files: &[String],
    packages: &[(String, String)],
) -> (BTreeSet<String>, Vec<String>) {
    let mut crates = BTreeSet::new();
    let mut outside = Vec::new();
    for file in files {
        match crate_of_file(file, packages) {
            Some(name) => {
                crates.insert(name.to_owned());
            }
            None => outside.push(file.clone()),
        }
    }
    (crates, outside)
}

/// The workspace's packages as (name, folder) pairs, from manifests
/// relative to the root (`crates/cineris-agent/Cargo.toml`).
pub(crate) fn package_folders(manifests: &[(String, String)]) -> Vec<(String, String)> {
    manifests
        .iter()
        .map(|(name, manifest)| {
            let folder = manifest
                .rsplit_once('/')
                .map_or("", |(folder, _)| folder)
                .to_owned();
            (name.clone(), folder)
        })
        .collect()
}

/// Rows a crate's table leaves out: under this many seconds in every
/// round on both sides, they are noise. The crates the diff touches keep
/// every row.
const FLOOR: f64 = 0.05;

/// The paired tables of one OS's A/B: each tier, then each crate in each
/// tier, the crates the diff touches first under a heading of their own.
pub(crate) fn tables(one: &Compared, against: &str, touched: &Touched) -> String {
    let base = against_label(against);
    let mut text = String::new();
    let start = match one.own_start() {
        None => format!("{:.1} ms, both sides", one.start * 1000.0),
        Some(own) => format!(
            "{:.1} ms for tiers 1 and 2, {:.1} ms on tier 3's own runner, both sides",
            one.start * 1000.0,
            own * 1000.0
        ),
    };
    let _ = writeln!(
        text,
        "Round by round, each pair measured on one runner: base / head, in seconds above the \
         start of a test's process ({start}). The change is the median of the rounds' \
         differences (head − base); each side's median is of its rounds.\n"
    );
    let tier_rows: Vec<(String, Row)> = tier_rows(one)
        .into_iter()
        .map(|(tier, row)| (tier.name().to_owned(), row))
        .collect();
    text.push_str(&table(one, "Tier", &base, &tier_rows));

    let mut rows: Vec<((String, Tier), Row)> = crate_rows(one).into_iter().collect();
    // The crates that moved most first, each crate's tiers in order.
    let mut largest: BTreeMap<String, f64> = BTreeMap::new();
    for ((name, _), row) in &rows {
        let most = largest.entry(name.clone()).or_insert(0.0);
        *most = most.max(row.change().abs());
    }
    rows.sort_by(|((a_name, a_tier), _), ((b_name, b_tier), _)| {
        largest[b_name]
            .total_cmp(&largest[a_name])
            .then_with(|| a_name.cmp(b_name))
            .then_with(|| a_tier.index().cmp(&b_tier.index()))
    });
    let labelled = |rows: Vec<((String, Tier), Row)>| -> Vec<(String, Row)> {
        rows.into_iter()
            .map(|((name, tier), row)| (format!("{name}, {}", tier.name()), row))
            .collect()
    };
    let (crates, rest): (Vec<_>, Vec<_>) = match touched {
        Touched::Known { crates, .. } => rows
            .into_iter()
            .partition(|((name, _), _)| crates.contains(name)),
        Touched::Unknown(_) => (Vec::new(), rows),
    };
    match touched {
        Touched::Known {
            base: from,
            head: to,
            crates: names,
            files,
            outside,
            notes,
        } => {
            let _ = writeln!(
                text,
                "\nCrates the diff touches (`{}...{}`, {} file(s) changed):\n",
                short(from),
                short(to),
                thousands(*files)
            );
            if crates.is_empty() {
                let _ = writeln!(
                    text,
                    "{}",
                    if names.is_empty() {
                        "None: the diff changes no crate's files.".to_owned()
                    } else {
                        format!(
                            "None with a test: {}.",
                            names.iter().cloned().collect::<Vec<_>>().join(", ")
                        )
                    }
                );
            } else {
                text.push_str(&table(one, "Crate, tier", &base, &labelled(crates)));
            }
            if !outside.is_empty() {
                let shown: Vec<String> = outside
                    .iter()
                    .take(5)
                    .map(|file| format!("`{file}`"))
                    .collect();
                let _ = writeln!(
                    text,
                    "\nFiles in no crate's folder: {}{}.",
                    shown.join(", "),
                    if outside.len() > 5 { ", …" } else { "" }
                );
            }
            for note in notes {
                let _ = writeln!(text, "\nNote: {note}.");
            }
            let _ = writeln!(text, "\nThe other crates:\n");
        }
        Touched::Unknown(why) => {
            let _ = writeln!(
                text,
                "\nEach crate (which crates the diff touches is not known: {why}):\n"
            );
        }
    }
    let (kept, quiet): (Vec<_>, Vec<_>) = rest.into_iter().partition(|(_, row)| !row.below(FLOOR));
    if !kept.is_empty() {
        text.push_str(&table(one, "Crate, tier", &base, &labelled(kept)));
    }
    if !quiet.is_empty() {
        let _ = writeln!(
            text,
            "\n{} row(s) under {FLOOR} s in every round on both sides are left out.",
            quiet.len()
        );
    }
    text
}

fn short(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// One paired table: a row's label, each round's pair, the change and each
/// side's median.
fn table(one: &Compared, first: &str, base: &str, rows: &[(String, Row)]) -> String {
    let mut text = format!("| {first} |");
    for number in &one.numbers {
        let _ = write!(text, " Round {number} |");
    }
    let _ = writeln!(text, " Change | The PR | {base} |");
    let _ = writeln!(
        text,
        "|---|{}---|---|---|",
        "---|".repeat(one.numbers.len())
    );
    for (label, row) in rows {
        let _ = write!(text, "| {label} |");
        for (old, new) in &row.rounds {
            let _ = write!(text, " {old:.1} / {new:.1} |");
        }
        let (old, new) = row.medians();
        let _ = writeln!(
            text,
            " {} | {new:.1} s | {old:.1} s |",
            signed(row.change())
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::junit::TestCase;
    use crate::junit::tests::case;
    use crate::records::{Sides, compare};
    use crate::tiers::Os;

    /// A round's report: a hundred quick unit tests of `cineris-base` (the
    /// start, 4 ms), and one test of each other kind, each `n` s above it.
    fn round(unit: f64, core: f64, system: f64) -> Vec<TestCase> {
        let mut cases: Vec<TestCase> = (0..100)
            .map(|index| case("cineris-base", &format!("t::quick_{index}"), 0.004))
            .collect();
        cases.push(case("cineris-base", "t::slow", unit + 0.004));
        cases.push(case("cineris-core::it", "a::b", core + 0.004));
        cases.push(case("cineris-cli::system", "sys_c", system + 0.004));
        cases
    }

    /// Three rounds where the base's second round is slow: a median of
    /// differences sees the head 1 s slower in every pair, while the medians
    /// taken apart would see less.
    fn three_rounds() -> Compared {
        let sides = Sides {
            base: vec![
                round(1.0, 2.0, 3.0),
                round(5.0, 2.0, 3.0),
                round(2.0, 2.0, 3.0),
            ],
            head: vec![
                round(2.0, 1.0, 3.0),
                round(6.0, 1.0, 3.0),
                round(3.0, 1.0, 3.0),
            ],
            numbers: vec![1, 2, 4],
            ..Sides::default()
        };
        compare(Os::Windows, &sides)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn a_change_is_the_median_of_each_rounds_pair_and_each_side_has_its_own_median() {
        let row = Row {
            rounds: vec![(1.0, 2.0), (5.0, 6.0), (2.0, 3.0), (9.0, 1.0)],
        };
        // Differences 1, 1, 1, −8: the median is 1.
        assert!(close(row.change(), 1.0), "{}", row.change());
        // Base 1, 2, 5, 9 → 3.5; head 1, 2, 3, 6 → 2.5.
        let (base, head) = row.medians();
        assert!(close(base, 3.5) && close(head, 2.5), "{base} {head}");
        // Paired, not apart: 2.5 − 3.5 would be −1.
        assert!(!close(row.change(), head - base));
        assert!(close(Row { rounds: Vec::new() }.change(), 0.0));
    }

    #[test]
    fn each_tier_and_each_crate_is_paired_round_by_round_above_one_start() {
        let one = three_rounds();
        let tiers = tier_rows(&one);
        assert_eq!(tiers[0].0, Tier::Unit);
        let unit = &tiers[0].1;
        assert_eq!(unit.rounds.len(), 3);
        assert!(close(unit.rounds[1].0, 5.0) && close(unit.rounds[1].1, 6.0));
        assert!(close(unit.change(), 1.0));
        let integration = &tiers[1].1;
        assert!(close(integration.change(), -1.0));
        assert!(close(tiers[2].1.change(), 0.0));

        let crates = crate_rows(&one);
        let base_unit = &crates[&("cineris-base".to_owned(), Tier::Unit)];
        assert!(close(base_unit.rounds[0].0, 1.0) && close(base_unit.rounds[0].1, 2.0));
        let core = &crates[&("cineris-core".to_owned(), Tier::Integration)];
        assert!(close(core.change(), -1.0));
        assert!(crates.contains_key(&("cineris-cli".to_owned(), Tier::System)));
        assert!(!crates.contains_key(&("cineris-core".to_owned(), Tier::Unit)));
    }

    #[test]
    fn a_crate_one_side_did_not_run_in_a_round_counts_as_nothing_there() {
        let sides = Sides {
            base: vec![round(1.0, 2.0, 3.0)],
            head: vec![{
                let mut cases = round(1.0, 2.0, 3.0);
                cases.push(case("cineris-new", "n::t", 0.504));
                cases
            }],
            ..Sides::default()
        };
        let one = compare(Os::Linux, &sides);
        let new = &crate_rows(&one)[&("cineris-new".to_owned(), Tier::Unit)];
        assert!(close(new.rounds[0].0, 0.0) && close(new.rounds[0].1, 0.5));
    }

    #[test]
    fn the_tables_put_the_crates_the_diff_touches_first_and_leave_out_quiet_rows() {
        let one = three_rounds();
        let touched = Touched::Known {
            base: "8bac0cd3b0fc917c8e9b8b0e8f9aeec0a7e3f9ba".to_owned(),
            head: "4604788abc606c7747a5b9a9c8f09d9b0f0958f6".to_owned(),
            crates: ["cineris-core".to_owned()].into(),
            files: 2,
            outside: vec!["Cargo.lock".to_owned()],
            notes: Vec::new(),
        };
        let text = tables(&one, "main", &touched);
        assert!(
            text.contains(
                "| Tier | Round 1 | Round 2 | Round 4 | Change | The PR | Main |\n\
                 |---|---|---|---|---|---|---|\n\
                 | 1, unit | 1.0 / 2.0 | 5.0 / 6.0 | 2.0 / 3.0 | +1.0 s | 3.0 s | 2.0 s |\n\
                 | 2, integration | 2.0 / 1.0 | 2.0 / 1.0 | 2.0 / 1.0 | −1.0 s | 1.0 s | 2.0 s |\n"
            ),
            "{text}"
        );
        let touched_at = text
            .find("Crates the diff touches (`8bac0cd...4604788`, 2 file(s) changed):")
            .expect(&text);
        let core = text.find("| cineris-core, 2, integration |").expect(&text);
        let others = text.find("The other crates:").expect(&text);
        let base = text.find("| cineris-base, 1, unit |").expect(&text);
        assert!(
            touched_at < core && core < others && others < base,
            "{text}"
        );
        assert!(
            text.contains("Files in no crate's folder: `Cargo.lock`."),
            "{text}"
        );
        // cineris-base's unit row moved; cineris-cli's system row is 3 s in
        // every round and is kept; the quick tests are all of base's unit.
        assert!(text.contains("| cineris-cli, 3, system |"), "{text}");

        // Unknown: every crate in one table, with why.
        let unknown = tables(&one, "main", &Touched::Unknown("no log".to_owned()));
        assert!(
            unknown.contains("Each crate (which crates the diff touches is not known: no log):"),
            "{unknown}"
        );
        assert!(!unknown.contains("Crates the diff touches ("), "{unknown}");
        assert!(
            unknown.contains("| cineris-core, 2, integration |"),
            "{unknown}"
        );
    }

    #[test]
    fn a_row_under_the_floor_in_every_round_is_left_out_unless_its_crate_is_touched() {
        let sides = Sides {
            base: vec![{
                let mut cases = round(1.0, 2.0, 3.0);
                cases.push(case("cineris-quiet", "q", 0.014));
                cases
            }],
            head: vec![{
                let mut cases = round(1.0, 2.0, 3.0);
                cases.push(case("cineris-quiet", "q", 0.024));
                cases
            }],
            ..Sides::default()
        };
        let one = compare(Os::Linux, &sides);
        let none = tables(&one, "main", &Touched::Unknown("x".to_owned()));
        assert!(!none.contains("cineris-quiet"), "{none}");
        assert!(
            none.contains("row(s) under 0.05 s in every round on both sides are left out"),
            "{none}"
        );
        let touched = Touched::Known {
            base: "a".repeat(40),
            head: "b".repeat(40),
            crates: ["cineris-quiet".to_owned()].into(),
            files: 1,
            outside: Vec::new(),
            notes: vec!["a note".to_owned()],
        };
        let kept = tables(&one, "main", &touched);
        assert!(kept.contains("| cineris-quiet, 1, unit |"), "{kept}");
        assert!(kept.contains("Note: a note."), "{kept}");
    }

    /// A `try` job's log as GitHub keeps it, cut to its two checkouts.
    const LOG: &str = "\
2026-12-05T07:55:47.1098467Z ##[group]Run actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1
2026-12-05T07:55:47.1099959Z with:
2026-12-05T07:55:47.1100456Z   persist-credentials: false
2026-12-05T07:55:47.1107032Z   ssh-strict: true
2026-12-05T07:55:47.1110000Z ##[endgroup]
2026-12-05T07:56:20.7845279Z ##[group]Run actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1
2026-12-05T07:56:20.7845707Z with:
2026-12-05T07:56:20.7845923Z   ref: 8bac0cd3b0fc917c8e9b8b0e8f9aeec0a7e3f9ba
2026-12-05T07:56:20.7846209Z   path: ab-base
2026-12-05T07:56:20.7846402Z   persist-credentials: false
2026-12-05T07:56:20.7850000Z ##[endgroup]
";

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn the_jobs_log_names_the_base_it_checked_out_and_a_head_only_when_one_was_given() {
        assert_eq!(
            checkouts_of(&lines(LOG)),
            (
                None,
                Some("8bac0cd3b0fc917c8e9b8b0e8f9aeec0a7e3f9ba".to_owned())
            )
        );
        // A run given `commit`: its own checkout names it.
        let given = LOG.replacen(
            "  persist-credentials: false\n2026-12-05T07:55:47.1107032Z",
            "  ref: 1111111111111111111111111111111111111111\n2026-12-05T07:55:47.1107032Z",
            1,
        );
        assert_eq!(
            checkouts_of(&lines(&given)).0.as_deref(),
            Some("1111111111111111111111111111111111111111")
        );
        // A job with no A/B has no base.
        assert_eq!(checkouts_of(&lines("no checkout")), (None, None));
        assert_eq!(
            without_time("2026-12-05T07:56:20.7845923Z   ref: x"),
            "  ref: x"
        );
        assert_eq!(without_time("  ref: x"), "  ref: x");
    }

    #[test]
    fn a_file_is_of_the_crate_whose_folder_holds_it_the_deepest_one_first() {
        let packages = package_folders(&[
            (
                "cineris-agent".to_owned(),
                "crates/cineris-agent/Cargo.toml".to_owned(),
            ),
            (
                "cineris-agent-x".to_owned(),
                "crates/cineris-agent-x/Cargo.toml".to_owned(),
            ),
            (
                "nested".to_owned(),
                "crates/cineris-agent/nested/Cargo.toml".to_owned(),
            ),
            ("xtask".to_owned(), "xtask/Cargo.toml".to_owned()),
        ]);
        assert_eq!(packages[3], ("xtask".to_owned(), "xtask".to_owned()));
        assert_eq!(
            crate_of_file("crates/cineris-agent/src/lib.rs", &packages),
            Some("cineris-agent")
        );
        assert_eq!(
            crate_of_file("crates/cineris-agent-x/src/lib.rs", &packages),
            Some("cineris-agent-x")
        );
        assert_eq!(
            crate_of_file("crates/cineris-agent/nested/src/a.rs", &packages),
            Some("nested")
        );
        assert_eq!(crate_of_file("xtask/src/runs.rs", &packages), Some("xtask"));
        assert_eq!(crate_of_file("xtaskish/a.rs", &packages), None);
        assert_eq!(crate_of_file("Cargo.lock", &packages), None);
        let (crates, outside) = touched_crates(
            &[
                "xtask/src/runs.rs".to_owned(),
                "docs/README.md".to_owned(),
                "crates/cineris-agent/Cargo.toml".to_owned(),
            ],
            &packages,
        );
        assert_eq!(
            crates.into_iter().collect::<Vec<_>>(),
            ["cineris-agent", "xtask"]
        );
        assert_eq!(outside, ["docs/README.md"]);
    }

    #[test]
    fn the_compare_lists_each_file_a_renamed_ones_old_path_and_what_a_reader_must_know() {
        let json = r#"{"behind_by":0,"ahead_by":3,"merge_base_commit":{"sha":"8bac0cd3"},
            "files":[{"filename":"xtask/src/runs.rs"},
                     {"filename":"crates/b/x.rs","previous_filename":"crates/a/x.rs"}]}"#;
        let (files, count, notes) = compared_files(json, "8bac0cd3").unwrap();
        assert_eq!(
            files,
            ["xtask/src/runs.rs", "crates/b/x.rs", "crates/a/x.rs"]
        );
        assert_eq!(count, 2);
        assert!(notes.is_empty(), "{notes:?}");
        let behind = r#"{"behind_by":2,"merge_base_commit":{"sha":"0123456789"},"files":[]}"#;
        let (_, _, notes) = compared_files(behind, "fedcba9876").unwrap();
        assert_eq!(notes.len(), 1);
        assert!(
            notes[0].contains("not built on the base `fedcba9`: it is 2 commit(s) behind"),
            "{notes:?}"
        );
        assert!(notes[0].contains("since `0123456`"), "{notes:?}");
        let many = format!(
            r#"{{"behind_by":0,"files":[{}]}}"#,
            vec![r#"{"filename":"a"}"#; 300].join(",")
        );
        let (_, _, notes) = compared_files(&many, "x").unwrap();
        assert!(notes[0].contains("at most 300 files"), "{notes:?}");
        assert!(compared_files("{}", "x").is_err());
    }
}
