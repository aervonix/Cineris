//! The tests that skipped on this machine, counted after a run of
//! `cargo xtask test` or `cargo xtask ci` (`docs/testing-and-ci.md`, "A
//! test that cannot run here").
//!
//! A test that cannot run here returns through the test kit's
//! `cineris_testkit::skip`, which prints its reason and, when [`VARIABLE`]
//! names a folder, writes a record there. [`Run::start`] makes the folder
//! and has every cargo command of this process given it; [`Run::report`]
//! reads the records after the run and prints how many tests skipped, by
//! reason. It never fails a run: the count is said, and the tests' results
//! are the tests'.
//!
//! The records are the test kit's format, read here with a copy of its
//! rules (`crates/cineris-testkit/src/skip.rs`; xtask does not depend on
//! the test kit): a file per process, `<pid>.skips`, a line per skip, the
//! test's binary, its name and the reason separated by tabs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The variable that names the folder (the test kit's `skip::VARIABLE`).
pub(crate) const VARIABLE: &str = "CINERIS_TESTKIT_SKIPS";

/// How many tests' names a reason shows; the rest are counted.
const NAMES_SHOWN: usize = 3;

/// The records of one run: where they are written.
#[derive(Clone)]
pub(crate) struct Run {
    folder: PathBuf,
}

impl Run {
    /// A fresh folder under the target directory of the tree at `root`, of
    /// this process's own, and every cargo command this process runs from
    /// now given [`VARIABLE`] naming it. `None`, said, when the folder
    /// cannot be made: the tests then run as they would without it.
    pub(crate) fn start(root: &Path) -> Option<Self> {
        let folder = root
            .join("target")
            .join("skips")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&folder);
        if let Err(error) = std::fs::create_dir_all(&folder) {
            println!(
                "warning: the skipped tests are not counted: could not make {}: {error}",
                folder.display()
            );
            return None;
        }
        crate::steps::set_for_every_command(VARIABLE, folder.clone().into_os_string());
        Some(Self { folder })
    }

    /// The records in `folder`, for a test: nothing else is told of it.
    #[cfg(test)]
    pub(crate) fn at(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// Prints the summary of the records written so far, if any, here and
    /// on the job's summary page, and removes them.
    pub(crate) fn report(&self) {
        if let Some(summary) = summary(&read(&self.folder)) {
            println!("\n{summary}");
            crate::steps::append_job_summary(&format!("```text\n{summary}\n```\n\n"));
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// One test that skipped, for one reason.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Skip {
    /// nextest's id of the test's binary (`cineris-sandbox::it`).
    pub(crate) binary: String,
    /// The test's name (`confined::sys_a_new_user_namespace_is_refused`).
    pub(crate) test: String,
    pub(crate) reason: String,
}

impl Skip {
    /// The test as a break's `caught-by` names it.
    fn name(&self) -> String {
        format!("{} {}", self.binary, self.test)
    }
}

/// The skips recorded in `folder`'s `*.skips` files, each once, in order. A
/// line that is not three fields is passed over; a folder that cannot be
/// read holds none.
pub(crate) fn read(folder: &Path) -> Vec<Skip> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found = BTreeSet::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .is_none_or(|extension| extension != "skips")
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        found.extend(parse(&text));
    }
    found.into_iter().collect()
}

/// The skips of one file's text.
fn parse(text: &str) -> Vec<Skip> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let (Some(binary), Some(test), Some(reason)) =
                (fields.next(), fields.next(), fields.next())
            else {
                return None;
            };
            Some(Skip {
                binary: binary.to_owned(),
                test: test.to_owned(),
                reason: reason.to_owned(),
            })
        })
        .collect()
}

/// What is printed for `skips`: how many tests skipped, then each reason
/// with how many tests gave it and the first of their names, the most
/// given reason first. `None` when nothing skipped.
pub(crate) fn summary(skips: &[Skip]) -> Option<String> {
    if skips.is_empty() {
        return None;
    }
    let tests: BTreeSet<String> = skips.iter().map(Skip::name).collect();
    let mut by_reason: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for skip in skips {
        by_reason
            .entry(skip.reason.as_str())
            .or_default()
            .insert(skip.name());
    }
    let mut reasons: Vec<(&str, BTreeSet<String>)> = by_reason.into_iter().collect();
    reasons.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(b.0)));
    let count = tests.len();
    let mut text = format!(
        "{count} {} skipped on this machine:",
        if count == 1 { "test" } else { "tests" }
    );
    for (reason, names) in reasons {
        text.push_str(&format!("\n  {} × {reason}", names.len()));
        for name in names.iter().take(NAMES_SHOWN) {
            text.push_str(&format!("\n      {name}"));
        }
        if names.len() > NAMES_SHOWN {
            text.push_str(&format!("\n      and {} more", names.len() - NAMES_SHOWN));
        }
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The records of two processes, as the test kit writes them.
    fn fixture(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("xtask-skips-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let landlock = "the sandbox does not enforce here: nothing to test";
        let mut first = String::new();
        for test in ["sys_a", "sys_b", "sys_c", "sys_d", "sys_e"] {
            first.push_str(&format!(
                "cineris-sandbox::it\tconfined::{test}\t{landlock}\n"
            ));
        }
        // A test that recorded its skip twice counts once.
        first.push_str(&format!(
            "cineris-sandbox::it\tconfined::sys_a\t{landlock}\n"
        ));
        std::fs::write(folder.join("101.skips"), first).unwrap();
        std::fs::write(
            folder.join("102.skips"),
            "cineris-cli::system\tserve::sys_another_user\tno second user\nnot a record\n",
        )
        .unwrap();
        // Not a record file: passed over.
        std::fs::write(folder.join("notes.txt"), "a\tb\tc\n").unwrap();
        folder
    }

    #[test]
    fn the_records_are_read_counted_and_printed_by_reason() {
        let folder = fixture("read");
        let skips = read(&folder);
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(skips.len(), 6, "{skips:?}");
        assert_eq!(
            summary(&skips).unwrap(),
            "6 tests skipped on this machine:\n  \
             5 × the sandbox does not enforce here: nothing to test\n      \
             cineris-sandbox::it confined::sys_a\n      \
             cineris-sandbox::it confined::sys_b\n      \
             cineris-sandbox::it confined::sys_c\n      \
             and 2 more\n  \
             1 × no second user\n      \
             cineris-cli::system serve::sys_another_user"
        );
    }

    #[test]
    fn the_step_that_says_the_skips_never_fails_the_run() {
        let folder = fixture("step");
        let step = crate::checks::skips_step(Some(Run::at(folder.clone())));
        let crate::steps::Action::Closure(say) = &step.action else {
            panic!("the step is a closure");
        };
        assert_eq!(say(), Ok(()));
        assert!(!folder.exists(), "the records are removed once said");
        let none = crate::checks::skips_step(None);
        let crate::steps::Action::Closure(say) = &none.action else {
            panic!("the step is a closure");
        };
        assert_eq!(say(), Ok(()));
    }

    #[test]
    fn nothing_is_printed_when_nothing_skipped() {
        assert_eq!(summary(&[]), None);
        let folder = std::env::temp_dir().join("xtask-skips-no-such-folder");
        assert!(read(&folder).is_empty());
    }

    #[test]
    fn one_test_is_said_as_one() {
        let one = Skip {
            binary: "b".to_owned(),
            test: "t".to_owned(),
            reason: "why".to_owned(),
        };
        assert!(
            summary(&[one])
                .unwrap()
                .starts_with("1 test skipped on this machine:\n  1 × why")
        );
    }
}
