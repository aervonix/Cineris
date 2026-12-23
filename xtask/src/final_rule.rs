//! What a final run (`cargo xtask try --final`) measures for a diff: the
//! rule, and nothing that runs or reads anything
//! (`docs/testing-and-ci.md`, "What a final run leaves out").
//!
//! Nearly all of a final run is the Windows A/B: both trees' tests, five
//! rounds each. A test whose program is the same on both sides measures the
//! runner, so the A/B runs the tests that can see a crate the diff changes,
//! and no others. The rule is written to be wrong in one direction only:
//! **what it does not know is a full run.** A path no line of it names, a
//! file of `xtask` that is not on its list, a file that can reach every
//! crate, a list of changes it cannot read: each is a full run, which says
//! which file made it one.
//!
//! The pull request's six required checks run every test on both systems
//! whatever this says (but for a pull request of documentation alone, which
//! runs the repository's rules and no test). What a final run adds is what
//! the tests cost.

use std::collections::{BTreeMap, BTreeSet};

use crate::Result;
use crate::dependents::dependents;
use crate::mutate::readers::Readers;
use crate::workspace::Package;

/// The package of the developer commands, whose files are read one by one
/// ([`XTASK_KNOWN`]).
const XTASK: &str = "xtask";

/// The test kit: every crate's tests are built on it, and it decides how
/// they start, wait and are timed.
const TEST_KIT: &str = "cineris-testkit";

/// The generated files under `docs/`, each folder with the crate whose code
/// writes it and whose tests hold it to that code: a change to one is a
/// change to the crate.
const GENERATED: [(&str, &str); 2] = [
    ("docs/protocol/", "cineris-protocol"),
    ("docs/configuration/", "cineris-config"),
];

/// The files and folders of `xtask` that do not build, run, choose, time or
/// read the tests of an A/B, and hold no part of this rule: a change to one
/// is seen by `xtask`'s own tests. A test holds the list to what the files
/// that do use. **Any other file of `xtask` is a full run,** a new
/// one included, until someone who has looked at it puts it here.
const XTASK_KNOWN: &[&str] = &[
    "xtask/fixtures/",
    "xtask/hooks/",
    "xtask/src/alias.rs",
    "xtask/src/api_diff.rs",
    "xtask/src/api_diff/",
    "xtask/src/apply.rs",
    "xtask/src/branch.rs",
    "xtask/src/branch/",
    "xtask/src/cache.rs",
    "xtask/src/checkout_dates.rs",
    "xtask/src/ci_log.rs",
    "xtask/src/clippy.rs",
    "xtask/src/corpus.rs",
    "xtask/src/decide.rs",
    "xtask/src/decision.rs",
    "xtask/src/git_read.rs",
    "xtask/src/last_good.rs",
    "xtask/src/like_runner.rs",
    "xtask/src/measured.rs",
    "xtask/src/nonblocking.rs",
    "xtask/src/outstanding.rs",
    "xtask/src/outside.rs",
    "xtask/src/owner_guard.rs",
    "xtask/src/owner_guard/",
    "xtask/src/pattern.rs",
    "xtask/src/perf.rs",
    "xtask/src/rebase/",
    "xtask/src/regen.rs",
    "xtask/src/rename.rs",
    "xtask/src/rename/",
    "xtask/src/replace.rs",
    "xtask/src/rules/",
    "xtask/src/runs/sizes.rs",
    "xtask/src/schema.rs",
    "xtask/src/scratch_test.rs",
    "xtask/src/screens.rs",
    "xtask/src/shipped.rs",
    "xtask/src/startup.rs",
    "xtask/src/startup/",
    "xtask/src/stress.rs",
];

/// The workflows that run no test of a pull request and no final run:
/// `xtask`'s tests read them. `try.yml` runs the final itself and `ci.yml`
/// the blocking tests: a change to either is a full run, as one to an action
/// is.
const WORKFLOWS_KNOWN: [&str; 2] = [
    ".github/workflows/main.yml",
    ".github/workflows/nightly.yml",
];

/// One side of a changed file: its mode and its content's hash, as `git
/// diff --raw` gives them. All zeros where the file is not there.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Side {
    pub(crate) mode: String,
    pub(crate) blob: String,
}

/// One file two commits have differently. A file moved is two of these, one
/// gone and one new: renames are not looked for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Change {
    pub(crate) path: String,
    pub(crate) old: Side,
    pub(crate) new: Side,
}

/// Reads `git diff --raw -z --no-renames --no-abbrev`: for each file
/// `:<old mode> <new mode> <old hash> <new hash> <status>`, a zero byte, its
/// path and a zero byte. Anything else is an error, never a shorter list.
pub(crate) fn parse_raw(text: &str) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    let mut fields = text.split('\0');
    while let Some(head) = fields.next() {
        if head.is_empty() {
            // The end of the last path. Nothing may follow it.
            if fields.any(|rest| !rest.is_empty()) {
                return Err("git's list of changed files has an empty entry".to_owned());
            }
            break;
        }
        let unread = || format!("git's list of changed files has a line that is not read: {head}");
        let words: Vec<&str> = head
            .strip_prefix(':')
            .ok_or_else(unread)?
            .split(' ')
            .collect();
        let [old_mode, new_mode, old_blob, new_blob, status] = words[..] else {
            return Err(unread());
        };
        let whole = |hash: &str| {
            matches!(hash.len(), 40 | 64) && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        };
        if !matches!(status, "A" | "D" | "M" | "T") || !whole(old_blob) || !whole(new_blob) {
            return Err(unread());
        }
        let path = fields
            .next()
            .filter(|path| !path.is_empty())
            .ok_or_else(unread)?;
        changes.push(Change {
            path: path.to_owned(),
            old: Side {
                mode: old_mode.to_owned(),
                blob: old_blob.to_owned(),
            },
            new: Side {
                mode: new_mode.to_owned(),
                blob: new_blob.to_owned(),
            },
        });
    }
    Ok(changes)
}

/// Where a changed file is, for the rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// Documentation by where it is: under `docs/` (but for the generated
    /// folders), a Markdown file at the repository's root, or a list of
    /// breaks. Markdown anywhere else is what the place it is in is: under
    /// `crates/` its crate's (a fixture, a compiled-in text), under
    /// `examples/` everyone's.
    Docs,
    /// A crate's, by its name.
    Crate(String),
    /// Everyone's, or nobody the rule knows: a full run, and why.
    Everything(&'static str),
}

/// Where `path` is. `folders` is each package's name and folder
/// ([`crate::mutate::readers::folders`]).
pub(crate) fn place(path: &str, folders: &[(String, String)]) -> Place {
    if let Some((_, owner)) = GENERATED
        .iter()
        .find(|(folder, _)| path.starts_with(folder))
    {
        return Place::Crate((*owner).to_owned());
    }
    let markdown_at_the_root = !path.contains('/') && path.ends_with(".md");
    if path.starts_with("docs/") || path.starts_with("mutations/") || markdown_at_the_root {
        return Place::Docs;
    }
    if path.ends_with("/Cargo.toml") || path == "Cargo.toml" || path == "Cargo.lock" {
        return Place::Everything("a manifest or the lockfile, which every build reads");
    }
    if WORKFLOWS_KNOWN.contains(&path) {
        return Place::Crate(XTASK.to_owned());
    }
    if path.starts_with("xtask/") {
        let known = XTASK_KNOWN.iter().any(|known| {
            if known.ends_with('/') {
                path.starts_with(known)
            } else {
                path == *known
            }
        });
        return if known {
            Place::Crate(XTASK.to_owned())
        } else {
            Place::Everything(
                "a file of xtask that builds, runs or times the tests or holds this rule, or one \
                 the rule does not know",
            )
        };
    }
    let owner = folders
        .iter()
        .filter(|(_, folder)| {
            path.strip_prefix(folder.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        })
        .max_by_key(|(_, folder)| folder.len());
    match owner {
        Some((name, _)) if name == TEST_KIT => {
            Place::Everything("the test kit, which every crate's tests are built on")
        }
        Some((name, _)) => Place::Crate(name.clone()),
        None if path.starts_with(".github/") => Place::Everything(
            "a workflow, an action or a script of one, which the tests or the final run itself go \
             through",
        ),
        None => Place::Everything("in no crate, and a path the rule does not know"),
    }
}

/// The crates whose tests can see a list of changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Seen {
    /// No crate's: documentation no crate reads.
    None,
    /// These, in name order, and why each file counts for the crate it does
    /// when its place does not say so.
    Crates {
        crates: Vec<String>,
        notes: Vec<String>,
    },
    /// Every crate's: a full run, and why.
    Everything(String),
}

/// What a list of changes touches: the crates changed themselves, and what
/// their dependents add.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Touched {
    /// The crates whose files changed, or who read a file that did: `xtask`
    /// only when its own did. Its code names the folders of many crates,
    /// whose sources its rules read as text, and two changes that have only
    /// that reader in common do not touch each other.
    pub(crate) own: BTreeSet<String>,
    /// A file changed that can reach every crate, so that whatever another
    /// change touches, this one touches too.
    pub(crate) reaches_all: bool,
    pub(crate) seen: Seen,
}

/// The crates whose tests can see `changes`.
///
/// `readers` says which crates read each changed file by its path
/// ([`crate::mutate::readers::readers`]): a crate can read another's
/// fixture, a file of `docs/`, a data file. **`xtask` alone is not counted
/// as a reader, and of documentation alone** ([`Place::Docs`]): its tests
/// hold the pages, the records and the lists of breaks to the repository's
/// rules, which cannot change what the A/B compares. A product crate that reads the same file counts, and
/// `xtask` counts as any crate does for a file that is not documentation.
pub(crate) fn touched(
    changes: &[Change],
    packages: &[Package],
    folders: &[(String, String)],
    readers: &BTreeMap<String, Readers>,
) -> Touched {
    let mut placed: BTreeSet<String> = BTreeSet::new();
    let mut own: BTreeSet<String> = BTreeSet::new();
    let mut read_in_tests: BTreeSet<String> = BTreeSet::new();
    let mut notes = Vec::new();
    let mut everything: Vec<String> = Vec::new();
    for change in changes {
        // A link, a submodule, or a kind of file the rule does not know.
        let odd = [&change.old.mode, &change.new.mode]
            .into_iter()
            .find(|mode| !matches!(mode.as_str(), "000000" | "100644" | "100755"));
        if let Some(mode) = odd {
            everything.push(format!("`{}`: not a plain file (mode {mode})", change.path));
            continue;
        }
        let place = place(&change.path, folders);
        match &place {
            Place::Docs => {}
            Place::Crate(name) => {
                own.insert(name.clone());
                placed.insert(name.clone());
            }
            Place::Everything(why) => {
                everything.push(format!("`{}`: {why}", change.path));
                continue;
            }
        }
        let Some(by) = readers.get(&change.path) else {
            everything.push(format!(
                "`{}`: which crates read it was not looked up",
                change.path
            ));
            continue;
        };
        let counts = |name: &&String| !(place == Place::Docs && name.as_str() == XTASK);
        let built: Vec<&String> = by.built.iter().filter(counts).collect();
        let tests: Vec<&String> = by.tests.iter().filter(counts).collect();
        for name in built.iter().chain(&tests) {
            if place != Place::Crate((*name).clone()) {
                notes.push(format!("`{}` is read by {name}", change.path));
            }
        }
        own.extend(built.into_iter().cloned());
        read_in_tests.extend(tests.into_iter().cloned());
    }
    let reaches_all = !everything.is_empty();
    let seen = if let Some(first) = everything.first() {
        let more = everything.len() - 1;
        Seen::Everything(if more == 0 {
            first.clone()
        } else {
            format!("{first}; and {more} more such file(s)")
        })
    } else {
        let built: Vec<String> = own.iter().cloned().collect();
        match dependents(packages, &built) {
            Err(error) => Seen::Everything(error),
            Ok(all) => {
                let mut all: BTreeSet<String> = all.into_iter().collect();
                all.extend(read_in_tests.iter().cloned());
                if all.is_empty() {
                    Seen::None
                } else if packages.iter().all(|package| all.contains(&package.name)) {
                    Seen::Everything("every crate's tests can see it".to_owned())
                } else {
                    Seen::Crates {
                        crates: all.into_iter().collect(),
                        notes,
                    }
                }
            }
        }
    };
    own.extend(read_in_tests);
    if !placed.contains(XTASK) {
        own.remove(XTASK);
    }
    Touched {
        own,
        reaches_all,
        seen,
    }
}

/// Which files can change the shipped binary, as the pull request's size job
/// has it: the `case` of `.github/actions/changes/action.yml`, read from the
/// file, so that there is one list. Each arm is its patterns and whether it
/// says `binary=true`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BinaryRule(Vec<(Vec<String>, bool)>);

impl BinaryRule {
    /// Reads the action's text. A file whose `case` is not the shape this
    /// reads, or that has no arm for any other file, is an error.
    pub(crate) fn read(action: &str) -> Result<Self> {
        let unread = |what: &str| {
            format!("the list of files that can change the binary (.github/actions/changes) {what}")
        };
        let action = action.replace("\r\n", "\n");
        let (_, rest) = action
            .split_once("case \"$file\" in\n")
            .ok_or_else(|| unread("has no `case` of the file's path"))?;
        let (body, _) = rest
            .split_once("\n              esac")
            .ok_or_else(|| unread("does not end its `case`"))?;
        let joined: String = body
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with('#'))
            .collect::<Vec<_>>()
            .join(" ")
            .replace("\\ ", "");
        let mut arms = Vec::new();
        for arm in joined.split(";;").map(str::trim) {
            if arm.is_empty() {
                continue;
            }
            let (patterns, does) = arm
                .split_once(')')
                .ok_or_else(|| unread(&format!("has an arm that is not read: {arm}")))?;
            let patterns: Vec<String> = patterns
                .split('|')
                .map(|pattern| pattern.trim().trim_matches('"').to_owned())
                .collect();
            for word in does.split(';').map(str::trim) {
                if !matches!(word, "" | "code=true" | "binary=true") {
                    return Err(unread(&format!("does what is not read: {word}")));
                }
            }
            arms.push((patterns, does.contains("binary=true")));
        }
        match arms.last() {
            Some((patterns, true)) if patterns == &["*"] => Ok(Self(arms)),
            _ => Err(unread("does not end with every other file changing it")),
        }
    }

    /// Whether a change to `path` can change the binary: the first arm that
    /// matches it, as the shell takes it.
    pub(crate) fn can_change(&self, path: &str) -> bool {
        self.0
            .iter()
            .find(|(patterns, _)| patterns.iter().any(|pattern| matches(pattern, path)))
            .is_none_or(|(_, binary)| *binary)
    }
}

/// Whether the shell's `case` takes `path` for `pattern`, whose only
/// wildcard is `*`: any text, `/` included.
fn matches(pattern: &str, path: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == path,
        Some((before, after)) => path.strip_prefix(before).is_some_and(|rest| {
            (0..=rest.len())
                .filter(|at| rest.is_char_boundary(*at))
                .any(|at| matches(after, &rest[at..]))
        }),
    }
}

/// Why an earlier run's A/B does not stand for this one, or that it does.
///
/// The A/B is of `earlier.1` (the base) and `earlier.0` (the head); the new
/// one would be of `now`. `own` lists what each pair differs by, `gained`
/// what the main branch gained between the bases, each with what it touches,
/// and `ran` is the crates the earlier A/B ran (`None`: every one).
pub(crate) struct Reuse<'a> {
    pub(crate) own_then: &'a [Change],
    pub(crate) own_now: &'a [Change],
    pub(crate) now: &'a Touched,
    pub(crate) gained: &'a Touched,
    pub(crate) ran: Option<&'a [String]>,
    pub(crate) folders: &'a [(String, String)],
    pub(crate) readers: &'a BTreeMap<String, Readers>,
}

impl Reuse<'_> {
    /// The changes that are compared: all but documentation no crate reads.
    fn compared<'b>(&self, changes: &'b [Change]) -> BTreeSet<&'b Change> {
        changes
            .iter()
            .filter(|change| {
                place(&change.path, self.folders) != Place::Docs
                    || self.readers.get(&change.path).is_none_or(|by| {
                        by.built
                            .iter()
                            .chain(&by.tests)
                            .any(|name| name.as_str() != XTASK)
                    })
            })
            .collect()
    }

    /// `Ok` when the earlier A/B stands; otherwise the first condition that
    /// does not hold.
    pub(crate) fn check(&self) -> Result<()> {
        // The branch's change is the same: the same files, each with the
        // same content and mode before and after.
        let (then, now) = (self.compared(self.own_then), self.compared(self.own_now));
        if let Some(change) = then.symmetric_difference(&now).next() {
            return Err(format!(
                "the branch's change is not the one that was measured: `{}` differs",
                change.path
            ));
        }
        if let Seen::Everything(why) = &self.gained.seen {
            return Err(format!(
                "what the main branch gained since can reach every crate: {why}"
            ));
        }
        if self.now.reaches_all && !self.gained.own.is_empty() {
            let gained: Vec<&str> = self.gained.own.iter().map(String::as_str).collect();
            return Err(format!(
                "the branch changes a file that can reach every crate, and the main branch has \
                 changed one since: {}",
                gained.join(", ")
            ));
        }
        let both: Vec<&str> = self
            .gained
            .own
            .intersection(&self.now.own)
            .map(String::as_str)
            .collect();
        if !both.is_empty() {
            return Err(format!(
                "the main branch has changed what the branch changes since: {}",
                both.join(", ")
            ));
        }
        match (self.ran, &self.now.seen) {
            // The earlier A/B ran every crate's tests.
            (None, _) | (_, Seen::None) => Ok(()),
            (Some(_), Seen::Everything(why)) => Err(format!(
                "the earlier A/B was narrowed, and this one is not: {why}"
            )),
            (Some(ran), Seen::Crates { crates, .. }) => {
                let left: Vec<&str> = crates
                    .iter()
                    .filter(|name| !ran.contains(name))
                    .map(String::as_str)
                    .collect();
                if left.is_empty() {
                    Ok(())
                } else {
                    Err(format!(
                        "the earlier A/B did not run the tests of {}",
                        left.join(", ")
                    ))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{DepKind, Dependency};

    const OLD: &str = "1111111111111111111111111111111111111111";
    const NEW: &str = "2222222222222222222222222222222222222222";
    const NONE: &str = "0000000000000000000000000000000000000000";

    fn side(mode: &str, blob: &str) -> Side {
        Side {
            mode: mode.to_owned(),
            blob: blob.to_owned(),
        }
    }

    /// `path`, edited.
    fn edit(path: &str) -> Change {
        Change {
            path: path.to_owned(),
            old: side("100644", OLD),
            new: side("100644", NEW),
        }
    }

    fn package(name: &str, depends: &[(&str, DepKind)]) -> Package {
        Package {
            name: name.to_owned(),
            manifest: if name == XTASK {
                "xtask/Cargo.toml".to_owned()
            } else {
                format!("crates/{name}/Cargo.toml")
            },
            publish_disabled: false,
            dependencies: depends
                .iter()
                .map(|(name, kind)| Dependency {
                    name: (*name).to_owned(),
                    kind: *kind,
                    in_workspace: true,
                    default_features: true,
                    features: Vec::new(),
                    optional: false,
                })
                .collect(),
            targets: Vec::new(),
            features: Vec::new(),
        }
    }

    /// A small workspace: `base` under everything but `xtask` and `lone`,
    /// `core` on `tools`, `cli` on `core`, and `index` whose tests use
    /// `tools`.
    fn workspace() -> Vec<Package> {
        use DepKind::{Dev, Normal};
        vec![
            package("cineris-base", &[]),
            package("cineris-protocol", &[("cineris-base", Normal)]),
            package("cineris-config", &[("cineris-base", Normal)]),
            package("cineris-tools", &[("cineris-base", Normal)]),
            package("cineris-core", &[("cineris-tools", Normal)]),
            package("cineris-cli", &[("cineris-core", Normal)]),
            package("cineris-index", &[("cineris-tools", Dev)]),
            package("cineris-lone", &[]),
            package(TEST_KIT, &[("cineris-base", Normal)]),
            package(XTASK, &[]),
        ]
    }

    fn folders() -> Vec<(String, String)> {
        crate::mutate::readers::folders(&workspace())
    }

    /// No crate reads any of `changes`.
    fn unread(changes: &[Change]) -> BTreeMap<String, Readers> {
        changes
            .iter()
            .map(|change| (change.path.clone(), Readers::default()))
            .collect()
    }

    fn read_by(path: &str, built: &[&str], tests: &[&str]) -> BTreeMap<String, Readers> {
        let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        [(
            path.to_owned(),
            Readers {
                built: names(built),
                tests: names(tests),
            },
        )]
        .into_iter()
        .collect()
    }

    fn seen(changes: &[Change], readers: &BTreeMap<String, Readers>) -> Seen {
        touched(changes, &workspace(), &folders(), readers).seen
    }

    /// The crates that see `paths` edited, that no crate reads.
    fn crates_of(paths: &[&str]) -> Vec<String> {
        let changes: Vec<Change> = paths.iter().map(|path| edit(path)).collect();
        match seen(&changes, &unread(&changes)) {
            Seen::Crates { crates, .. } => crates,
            other => panic!("{paths:?}: {other:?}"),
        }
    }

    fn why_everything(paths: &[&str]) -> String {
        let changes: Vec<Change> = paths.iter().map(|path| edit(path)).collect();
        match seen(&changes, &unread(&changes)) {
            Seen::Everything(why) => why,
            other => panic!("{paths:?}: {other:?}"),
        }
    }

    #[test]
    fn a_crates_change_is_seen_by_it_and_by_every_crate_whose_tests_can_see_it() {
        assert_eq!(
            crates_of(&["crates/cineris-cli/src/main.rs"]),
            ["cineris-cli"]
        );
        assert_eq!(
            crates_of(&["crates/cineris-tools/src/shell.rs"]),
            [
                "cineris-cli",
                "cineris-core",
                "cineris-index",
                "cineris-tools"
            ]
        );
        assert_eq!(
            crates_of(&["crates/cineris-lone/a.rs", "crates/cineris-cli/b.rs"]),
            ["cineris-cli", "cineris-lone"]
        );
    }

    #[test]
    fn documentation_is_told_by_its_place_and_not_by_its_ending() {
        for path in [
            "docs/testing-and-ci.md",
            "docs/steps/33/ci.md",
            "docs/picture.svg",
            "README.md",
            "AGENTS.md",
            "mutations/step-01.breaks",
        ] {
            assert_eq!(place(path, &folders()), Place::Docs, "{path}");
            assert_eq!(seen(&[edit(path)], &unread(&[edit(path)])), Seen::None);
        }
        // Markdown under a crate is its crate's: a fixture, a prompt.
        assert_eq!(
            place(
                "crates/cineris-index/fixtures/outlines/sample.md",
                &folders()
            ),
            Place::Crate("cineris-index".to_owned())
        );
        assert_eq!(
            crates_of(&["crates/cineris-cli/README.md"]),
            ["cineris-cli"]
        );
        // And under `examples/` it is everyone's: the test kit compiles some
        // in.
        assert!(
            why_everything(&["examples/release/commands/release-notes.md"])
                .contains("release-notes.md")
        );
    }

    #[test]
    fn a_generated_file_under_docs_is_its_crates() {
        assert_eq!(
            place("docs/protocol/schema/x.json", &folders()),
            Place::Crate("cineris-protocol".to_owned())
        );
        assert_eq!(
            place("docs/configuration/reference.md", &folders()),
            Place::Crate("cineris-config".to_owned())
        );
    }

    #[test]
    fn a_file_another_crate_reads_counts_for_that_crate_documentation_too() {
        // A fixture of one crate that another's tests read.
        let path = "crates/cineris-lone/fixtures/a.json";
        let Seen::Crates { crates, notes } =
            seen(&[edit(path)], &read_by(path, &[], &["cineris-index"]))
        else {
            panic!("it is seen by two crates");
        };
        assert_eq!(crates, ["cineris-index", "cineris-lone"]);
        assert_eq!(notes, [format!("`{path}` is read by cineris-index")]);
        // Read by a crate's own code, it is seen by those built on it too.
        let page = "docs/guide.md";
        let Seen::Crates { crates, .. } =
            seen(&[edit(page)], &read_by(page, &["cineris-core"], &[]))
        else {
            panic!("a page a crate reads is seen");
        };
        assert_eq!(crates, ["cineris-cli", "cineris-core"]);
        // xtask's tests hold every page to the repository's rules: a page or
        // a list of breaks it reads is still documentation. A file that is
        // not documentation counts for it.
        assert_eq!(
            seen(&[edit(page)], &read_by(page, &[XTASK], &[])),
            Seen::None
        );
        // A product crate that reads the same page still counts.
        let both = read_by(page, &[XTASK], &["cineris-lone"]);
        let Seen::Crates { crates, .. } = seen(&[edit(page)], &both) else {
            panic!("a page a crate reads beside xtask is seen");
        };
        assert_eq!(crates, ["cineris-lone"]);
        let Seen::Crates { crates, .. } = seen(&[edit(path)], &read_by(path, &[], &[XTASK])) else {
            panic!("xtask reads a crate's file");
        };
        assert_eq!(crates, ["cineris-lone", "xtask"]);
    }

    #[test]
    fn what_can_reach_every_crate_or_is_not_known_is_a_full_run() {
        for path in [
            "Cargo.toml",
            "Cargo.lock",
            "crates/cineris-cli/Cargo.toml",
            "xtask/Cargo.toml",
            "rust-toolchain.toml",
            "clippy.toml",
            "rustfmt.toml",
            "deny.toml",
            ".cargo/config.toml",
            ".config/nextest.toml",
            ".gitattributes",
            ".github/workflows/ci.yml",
            ".github/workflows/try.yml",
            ".github/workflows/new.yml",
            ".github/actions/changes/action.yml",
            ".github/scripts/date-the-checkout.sh",
            "crates/cineris-testkit/src/lib.rs",
            "examples/release/README.md",
            "catalog/models.toml",
            "assets/logo.png",
            "corpus/PIN",
            "fuzz/src/lib.rs",
            "interop/src/main.rs",
            "x",
            "LICENSE",
            "crates/notes.md",
            "crates/cineris-new/src/lib.rs",
            "crates/cineris-cli-extra/src/lib.rs",
            "a folder/nobody knows.txt",
        ] {
            let why = why_everything(&[path]);
            assert!(why.starts_with(&format!("`{path}`")), "{why}");
            // Whatever else changed beside it.
            let why = why_everything(&["crates/cineris-cli/src/main.rs", "docs/a.md", path]);
            assert!(why.starts_with(&format!("`{path}`")), "{why}");
        }
        // A change every crate can see is a full run too.
        let mut packages = workspace();
        packages.retain(|package| !["cineris-lone", XTASK].contains(&package.name.as_str()));
        let changes = [edit("crates/cineris-base/src/lib.rs")];
        let all = touched(&changes, &packages, &folders(), &unread(&changes));
        assert_eq!(
            all.seen,
            Seen::Everything("every crate's tests can see it".to_owned())
        );
    }

    /// Files on the list that those that read an A/B use for something else:
    /// a `ci` run's log, for the crates a diff touches; the pull requests'
    /// sizes; a stress run's summary; and the A/B's own `perf-ab` for its
    /// tables.
    const READS_NO_ROUND: [&str; 3] = ["ci_log", "runs::sizes", "stress"];

    /// What `code` names of this crate: each module after `crate::`, alone or
    /// in braces, and the module in it when it is a folder's, with the file
    /// or the folder it may be.
    fn used_by(code: &str) -> Vec<(String, String)> {
        let word = |text: &str| -> String {
            text.trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect()
        };
        let mut used = Vec::new();
        for after in code.split("crate::").skip(1) {
            let group = after.strip_prefix('{').map(|rest| {
                let end = rest.find('}').unwrap_or(rest.len());
                rest[..end].split(',').collect::<Vec<_>>()
            });
            for item in group.unwrap_or_else(|| vec![after]) {
                let name = word(item);
                used.push((name.clone(), format!("xtask/src/{name}.rs")));
                used.push((name.clone(), format!("xtask/src/{name}/mod.rs")));
                if let Some(inner) = item.trim_start()[name.len()..].strip_prefix("::") {
                    let inner = word(inner);
                    used.push((
                        format!("{name}::{inner}"),
                        format!("xtask/src/{name}/{inner}.rs"),
                    ));
                }
            }
        }
        used
    }

    /// The files that hold this rule, and those that build, run and time
    /// the tests of an A/B, are a full run; so is a file of xtask nobody has
    /// put on the list. The list names files that are there.
    #[test]
    fn xtasks_files_are_known_one_by_one() {
        for path in [
            "xtask/src/ab.rs",
            "xtask/src/job_ab.rs",
            "xtask/src/checks.rs",
            "xtask/src/compare.rs",
            "xtask/src/dependents.rs",
            "xtask/src/final_rule.rs",
            "xtask/src/final_run.rs",
            "xtask/src/flaky.rs",
            "xtask/src/junit.rs",
            "xtask/src/main.rs",
            "xtask/src/mutate/lex.rs",
            "xtask/src/mutate/readers.rs",
            "xtask/src/records.rs",
            "xtask/src/runs.rs",
            "xtask/src/skips.rs",
            "xtask/src/stall/rerun.rs",
            "xtask/src/steps.rs",
            "xtask/src/tiers.rs",
            "xtask/src/try_run.rs",
            "xtask/src/workspace.rs",
            "xtask/src/a_file_made_tomorrow.rs",
        ] {
            assert!(
                why_everything(&[path]).contains("a file of xtask"),
                "{path}"
            );
        }
        // What reads the commits, the runs and the rounds holds the rule too.
        for path in [
            "xtask/src/combine.rs",
            "xtask/src/try_result.rs",
            "xtask/src/perf_ab.rs",
            "xtask/src/records/paired.rs",
        ] {
            assert!(
                why_everything(&[path]).contains("a file of xtask"),
                "{path}"
            );
        }
        assert_eq!(
            used_by("use crate::{ab, rules::links}; crate::runs::sizes::x()")
                .into_iter()
                .map(|(name, _)| name)
                .collect::<BTreeSet<_>>(),
            ["ab", "rules", "rules::links", "runs", "runs::sizes"]
                .map(str::to_owned)
                .into()
        );
        // No file on the list is used by one that builds, runs or reads an
        // A/B, or that holds the rule.
        let source = crate::workspace::root().join("xtask").join("src");
        for user in [
            "ab.rs",
            "final_rule.rs",
            "final_run.rs",
            "records.rs",
            "records/paired.rs",
            "runs.rs",
            "try_result.rs",
        ] {
            let text = std::fs::read_to_string(source.join(user)).unwrap();
            let code = text.split("#[cfg(test)]\nmod ").next().unwrap();
            for (name, file) in used_by(code) {
                let listed = XTASK_KNOWN.iter().any(|known| {
                    if known.ends_with('/') {
                        file.starts_with(known)
                    } else {
                        file == *known
                    }
                });
                assert!(
                    !listed || READS_NO_ROUND.contains(&name.as_str()),
                    "{user} uses {file}, which the list says no A/B needs"
                );
            }
        }
        assert_eq!(crates_of(&["xtask/src/decision.rs"]), [XTASK]);
        assert_eq!(crates_of(&["xtask/src/rules/links.rs"]), [XTASK]);
        assert_eq!(crates_of(&[".github/workflows/nightly.yml"]), [XTASK]);
        let root = crate::workspace::root();
        for known in XTASK_KNOWN.iter().chain(&WORKFLOWS_KNOWN) {
            let path = root.join(known);
            assert!(
                if known.ends_with('/') {
                    path.is_dir()
                } else {
                    path.is_file()
                },
                "{known} is not there"
            );
        }
    }

    #[test]
    fn a_link_a_file_not_looked_up_and_an_unknown_kind_are_a_full_run() {
        let link = Change {
            new: side("120000", NEW),
            ..edit("docs/a.md")
        };
        let Seen::Everything(why) = seen(
            std::slice::from_ref(&link),
            &unread(std::slice::from_ref(&link)),
        ) else {
            panic!("a link");
        };
        assert!(why.contains("mode 120000"), "{why}");
        let Seen::Everything(why) = seen(&[edit("docs/a.md")], &BTreeMap::new()) else {
            panic!("a file whose readers were not looked up");
        };
        assert!(why.contains("not looked up"), "{why}");
        assert_eq!(seen(&[], &BTreeMap::new()), Seen::None);
    }

    #[test]
    fn gits_list_is_read_whole_or_not_at_all() {
        let text = format!(
            ":100644 100755 {OLD} {NEW} M\0x\0:000000 100644 {NONE} {NEW} A\0docs/a b.md\0\
             :100644 000000 {OLD} {NONE} D\0gone.rs\0"
        );
        let changes = parse_raw(&text).unwrap();
        assert_eq!(
            changes
                .iter()
                .map(|change| change.path.as_str())
                .collect::<Vec<_>>(),
            ["x", "docs/a b.md", "gone.rs"]
        );
        assert_eq!(changes[0].old, side("100644", OLD));
        assert_eq!(changes[0].new, side("100755", NEW));
        assert_eq!(changes[2].new, side("000000", NONE));
        assert_eq!(parse_raw("").unwrap(), []);
        for bad in [
            "M\0x\0".to_owned(),
            format!(":100644 100644 {OLD} {NEW} M"),
            format!(":100644 100644 {OLD} {NEW} M\0"),
            format!(":100644 100644 {OLD} {NEW} R100\0a\0b\0"),
            format!(":100644 100644 {OLD} {NEW} U\0a\0"),
            ":100644 100644 1111111 2222222 M\0a\0".to_owned(),
            format!(":100644 100644 {OLD} {NEW} M\0a\0\0b\0"),
        ] {
            assert!(parse_raw(&bad).is_err(), "{bad:?}");
        }
    }

    /// The size follows the pull request's own list, read from the action,
    /// and a list this cannot read is an error, never a shorter one.
    #[test]
    fn the_size_follows_the_list_the_pull_requests_job_has() {
        let action = std::fs::read_to_string(
            crate::workspace::root().join(".github/actions/changes/action.yml"),
        )
        .unwrap();
        let rule = BinaryRule::read(&action).unwrap();
        for path in [
            "crates/cineris-cli/src/main.rs",
            "crates/cineris-core/tests/it/main.rs",
            "Cargo.lock",
            "catalog/models.toml",
            "xtask/src/shipped.rs",
            "xtask/src/rules/home_paths.rs",
            "xtask/src/measured.rs",
            ".github/workflows/ci.yml",
            ".github/actions/changes/action.yml",
            "a file nobody knows",
        ] {
            assert!(rule.can_change(path), "{path}");
        }
        for path in [
            "docs/testing-and-ci.md",
            "docs/protocol/ts/cineris-protocol.d.ts",
            "docs/configuration/reference.md",
            "README.md",
            "crates/cineris-cli/README.md",
            "examples/release/README.md",
            "mutations/step-01.breaks",
            "xtask/src/decision.rs",
            ".github/workflows/try.yml",
            ".github/scripts/touch-base.sh",
        ] {
            assert!(!rule.can_change(path), "{path}");
        }
        for (cut, by) in [
            ("case \"$file\" in\n", "case \"$path\" in\n"),
            (
                "\n                *) code=true; binary=true ;;",
                "\n                *) code=true ;;",
            ),
            (
                "\n                *) code=true; binary=true ;;",
                "\n                other) binary=true ;;",
            ),
            ("examples/*) code=true ;;", "examples/*) code=maybe ;;"),
        ] {
            assert!(action.contains(cut), "{cut}");
            assert!(
                BinaryRule::read(&action.replacen(cut, by, 1)).is_err(),
                "{by}"
            );
        }
    }

    /// What the reuse of an A/B is asked with: what the branch changed then
    /// and now, what the main branch gained, and the crates the earlier A/B
    /// ran.
    struct Asked {
        then: Vec<Change>,
        now: Vec<Change>,
        gained: Vec<Change>,
        ran: Option<Vec<String>>,
        readers: BTreeMap<String, Readers>,
    }

    impl Asked {
        /// A branch that changes the CLI and a page, a main branch that
        /// gained a change of `lone`'s, and an A/B that ran every crate.
        fn new() -> Self {
            let own = vec![
                edit("crates/cineris-cli/src/main.rs"),
                edit("docs/steps/33/ci.md"),
            ];
            Self {
                then: own.clone(),
                now: own,
                gained: vec![edit("crates/cineris-lone/src/lib.rs")],
                ran: None,
                readers: BTreeMap::new(),
            }
        }

        fn check(&self) -> Result<()> {
            let every: Vec<Change> = [&self.then, &self.now, &self.gained]
                .into_iter()
                .flatten()
                .cloned()
                .collect();
            let mut readers = unread(&every);
            readers.extend(self.readers.clone());
            let of = |changes: &[Change]| touched(changes, &workspace(), &folders(), &readers);
            Reuse {
                own_then: &self.then,
                own_now: &self.now,
                now: &of(&self.now),
                gained: &of(&self.gained),
                ran: self.ran.as_deref(),
                folders: &folders(),
                readers: &readers,
            }
            .check()
        }
    }

    #[test]
    fn an_ab_stands_after_a_rebase_that_moved_nothing_it_measured() {
        assert_eq!(Asked::new().check(), Ok(()));
        // The branch's pages may change with the rebase (an index written
        // again), and the main branch's.
        let mut asked = Asked::new();
        asked.now[1].new.blob = OLD.to_owned();
        asked.now.push(edit("docs/outstanding/README.md"));
        asked.gained.push(edit("docs/outstanding/README.md"));
        assert_eq!(asked.check(), Ok(()));
        // A narrowed A/B stands for what it ran.
        let mut asked = Asked::new();
        asked.ran = Some(vec!["cineris-cli".to_owned()]);
        assert_eq!(asked.check(), Ok(()));
    }

    #[test]
    fn an_ab_does_not_stand_when_the_branchs_change_is_not_the_same() {
        let differs = |change: &dyn Fn(&mut Asked)| {
            let mut asked = Asked::new();
            change(&mut asked);
            let why = asked.check().unwrap_err();
            assert!(why.contains("is not the one that was measured"), "{why}");
        };
        // Its content, what it was made on, its mode.
        differs(&|asked| asked.now[0].new.blob = OLD.to_owned());
        differs(&|asked| asked.now[0].old.blob = NEW.to_owned());
        differs(&|asked| asked.now[0].new.mode = "100755".to_owned());
        // A file more, a file fewer, a file under another name.
        differs(&|asked| asked.now.push(edit("crates/cineris-cli/src/more.rs")));
        differs(&|asked| asked.then.push(edit("crates/cineris-cli/src/more.rs")));
        differs(&|asked| asked.now[0].path = "crates/cineris-cli/src/other.rs".to_owned());
        // Markdown that is a crate's is not documentation.
        differs(&|asked| asked.now.push(edit("crates/cineris-cli/src/help.md")));
        // Nor is a page a crate reads.
        differs(&|asked| {
            asked.now[1].new.blob = OLD.to_owned();
            asked.readers = read_by("docs/steps/33/ci.md", &[], &["cineris-cli"]);
        });
    }

    #[test]
    fn an_ab_does_not_stand_when_the_main_branch_moved_under_it() {
        let refused = |gained: Vec<Change>, said: &str| {
            let asked = Asked {
                gained,
                ..Asked::new()
            };
            let why = asked.check().unwrap_err();
            assert!(why.contains(said), "{why}");
        };
        // It changed a crate the branch changes.
        refused(
            vec![edit("crates/cineris-cli/src/other.rs")],
            "has changed what the branch changes since: cineris-cli",
        );
        // Or something every crate can see.
        for path in ["Cargo.lock", ".config/nextest.toml", "xtask/src/ab.rs"] {
            refused(vec![edit(path)], "can reach every crate");
        }
        // A branch's file that can reach every crate touches whatever crate
        // the main branch changed, its own folder's among them.
        for (ours, theirs) in [
            (
                "crates/cineris-cli/Cargo.toml",
                "crates/cineris-cli/src/main.rs",
            ),
            ("catalog/models.toml", "crates/cineris-core/build.rs"),
            (
                "examples/md-outline/main.js",
                "crates/cineris-core/tests/it/reload.rs",
            ),
            ("Cargo.lock", "crates/cineris-lone/src/lib.rs"),
            ("xtask/src/ab.rs", "xtask/src/stress.rs"),
            (
                "crates/cineris-testkit/src/lib.rs",
                "crates/cineris-lone/src/lib.rs",
            ),
        ] {
            let mut asked = Asked {
                then: vec![edit(ours)],
                now: vec![edit(ours)],
                gained: vec![edit(theirs)],
                ..Asked::new()
            };
            let why = asked.check().unwrap_err();
            assert!(why.contains("can reach every crate"), "{ours}: {why}");
            // What it does not touch is documentation.
            asked.gained = vec![edit("docs/a.md")];
            assert_eq!(asked.check(), Ok(()), "{ours}");
        }
        // xtask reading a file of each, as its rules read sources, is
        // nothing they have in common; a change of its own is.
        let (ours, theirs) = (
            "crates/cineris-cli/src/main.rs",
            "crates/cineris-lone/src/lib.rs",
        );
        let mut readers = read_by(ours, &[XTASK], &[]);
        readers.extend(read_by(theirs, &[XTASK], &[]));
        let mut asked = Asked {
            readers,
            ..Asked::new()
        };
        assert_eq!(asked.check(), Ok(()));
        for list in [&mut asked.then, &mut asked.now, &mut asked.gained] {
            list.push(edit("xtask/src/decision.rs"));
        }
        assert!(asked.check().unwrap_err().ends_with("since: xtask"));
        // Or a file one of the branch's crates reads.
        let path = "crates/cineris-lone/fixtures/a.json";
        let asked = Asked {
            gained: vec![edit(path)],
            readers: read_by(path, &[], &["cineris-cli"]),
            ..Asked::new()
        };
        assert!(asked.check().unwrap_err().contains("cineris-cli"));
    }

    #[test]
    fn a_narrowed_ab_does_not_stand_for_crates_it_did_not_run() {
        let mut asked = Asked::new();
        asked.ran = Some(vec!["cineris-core".to_owned()]);
        let why = asked.check().unwrap_err();
        assert!(
            why.contains("did not run the tests of cineris-cli"),
            "{why}"
        );
        // A change that is a full run is not stood for by a narrowed one.
        let mut asked = Asked::new();
        for list in [&mut asked.then, &mut asked.now] {
            list.push(edit("Cargo.lock"));
        }
        asked.gained = vec![edit("docs/a.md")];
        asked.ran = Some(vec!["cineris-cli".to_owned()]);
        let why = asked.check().unwrap_err();
        assert!(why.contains("was narrowed, and this one is not"), "{why}");
        asked.ran = None;
        assert_eq!(asked.check(), Ok(()));
    }
}
