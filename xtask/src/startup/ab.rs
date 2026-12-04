//! `cargo xtask startup --profile PROFILE --base DIR [--label NAME]
//! [--rounds N] [--runs N]`: the start-up of two trees on one machine.
//!
//! Both trees' `cineris` are built in the profile, then every row of
//! `startup` is measured on each, `--rounds` times, the base first in odd
//! rounds and the head first in even ones, so that what drifts during the
//! job (a warmer disk, a busier neighbour) falls on both sides alike. A
//! row's figure for a side in a round is the median of its `--runs` runs;
//! the report gives each row's median over the rounds for each side, with
//! the least and the most, and the change, in the form `perf-ab` prints
//! (`docs/testing-and-ci.md`, "Two trees' start-up on one runner"). The
//! results are kept where `perf-ab` keeps its own, so `try-result` reads
//! them as it reads a performance A/B.

use std::fs;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::perf_ab::{self, Results};

/// The rounds when `--rounds` is not given.
pub(crate) const ROUNDS: usize = 5;

/// What the report says was measured.
pub(crate) const SUBJECT: &str = "Start-up of `cineris`";

/// Which tree a measurement is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Base,
    Head,
}

/// The order of the sides in round `round` (counted from 1): the base
/// first in odd rounds, the head first in even ones.
fn order(round: usize) -> [Side; 2] {
    if round % 2 == 1 {
        [Side::Base, Side::Head]
    } else {
        [Side::Head, Side::Base]
    }
}

/// One side's rows in one round: each row's median over its runs, in ms.
fn medians(rows: &[(String, Vec<f64>)]) -> perf_ab::Numbers {
    rows.iter()
        .filter(|(_, times)| !times.is_empty())
        .map(|(what, times)| {
            (
                (what.clone(), "ms".to_owned()),
                super::percentile(times, 50),
            )
        })
        .collect()
}

/// Runs the A/B: builds both trees' `cineris` in `profile`, measures
/// `rounds` rounds of `runs` runs a row on each, prints the report and
/// keeps the results.
pub(crate) fn run(profile: &str, base: &Path, label: &str, rounds: usize, runs: usize) -> Result<()> {
    let base = checked_base(base)?;
    let head = super::build(profile)?;
    let base_binary = build_base(profile, &base)?;
    // Each side's binary in a folder of this command's own, so that a build
    // of either tree while it runs changes nothing measured.
    let kept = std::env::temp_dir().join(format!("cineris-startup-ab-{}", std::process::id()));
    let _ = fs::remove_dir_all(&kept);
    let outcome = (|| {
        let binaries = [
            keep(&base_binary, &kept.join("base"))?,
            keep(&head, &kept.join("head"))?,
        ];
        let mut all = Vec::with_capacity(rounds);
        for round in 1..=rounds {
            let mut numbers = [perf_ab::Numbers::new(), perf_ab::Numbers::new()];
            for side in order(round) {
                let which = usize::from(side == Side::Head);
                println!(
                    "round {round} of {rounds}: the {} ({}) ...",
                    if side == Side::Head { "head" } else { "base" },
                    if side == Side::Head { "this tree" } else { label }
                );
                let rows = super::measure_once(&binaries[which], runs, None)?;
                numbers[which] = medians(&rows);
            }
            let [base_numbers, head_numbers] = numbers;
            all.push((base_numbers, head_numbers));
        }
        Ok(all)
    })();
    let _ = fs::remove_dir_all(&kept);
    let all = outcome?;
    let results = Results {
        label: label.to_owned(),
        profile: profile.to_owned(),
        packages: Vec::new(),
        rounds,
        series: perf_ab::collect(&all),
        subject: Some(format!("{SUBJECT}, {runs} runs a row in each round")),
    };
    let report = perf_ab::render(&results);
    println!("\n{report}");
    crate::steps::append_job_summary(&format!("```text\n{report}```\n"));
    perf_ab::write_record(&results)
}

/// The base tree, absolute, refused when it is no workspace or is this one.
fn checked_base(base: &Path) -> Result<PathBuf> {
    let head = crate::workspace::root();
    let base = crate::workspace::normalised(
        &std::path::absolute(base).map_err(|error| format!("{}: {error}", base.display()))?,
    );
    if !base.join("Cargo.toml").is_file() {
        return Err(format!(
            "`--base {}` is not a checkout of the workspace: it has no Cargo.toml",
            base.display()
        ));
    }
    crate::ab::refuse_base(&head, &base)?;
    Ok(base)
}

/// Builds the base tree's `cineris` in `profile`, in its own build
/// directory, and returns where it is.
fn build_base(profile: &str, base: &Path) -> Result<PathBuf> {
    super::check_profile_name(profile)?;
    crate::shipped::build_with(&crate::shipped::Options {
        profile,
        target: None,
        tree: Some(base),
        target_dir: None,
        variables: &[],
    })?;
    let metadata = crate::workspace::metadata(base)?;
    Ok(metadata
        .target_directory
        .join(super::profile_directory(profile))
        .join(format!("cineris{}", std::env::consts::EXE_SUFFIX)))
}

/// Copies `binary` into `folder` and returns the copy.
fn keep(binary: &Path, folder: &Path) -> Result<PathBuf> {
    fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let copy = folder.join(format!("cineris{}", std::env::consts::EXE_SUFFIX));
    fs::copy(binary, &copy)
        .map_err(|error| format!("could not copy {}: {error}", binary.display()))?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::{Side, medians, order};

    #[test]
    fn each_side_goes_first_in_every_other_round() {
        assert_eq!(order(1), [Side::Base, Side::Head]);
        assert_eq!(order(2), [Side::Head, Side::Base]);
        assert_eq!(order(5), [Side::Base, Side::Head]);
        let first: Vec<Side> = (1..=4).map(|round| order(round)[0]).collect();
        assert_eq!(
            first.iter().filter(|side| **side == Side::Base).count(),
            2,
            "{first:?}"
        );
    }

    #[test]
    fn a_rounds_figure_for_a_row_is_the_median_of_its_runs_in_ms() {
        let rows = vec![
            ("`cineris --version`".to_owned(), vec![3.0, 1.0, 2.0, 9.0, 4.0]),
            ("empty".to_owned(), Vec::new()),
        ];
        let numbers = medians(&rows);
        assert_eq!(numbers.len(), 1, "a row with no runs has no figure");
        let value = numbers[&("`cineris --version`".to_owned(), "ms".to_owned())];
        assert!((value - 3.0).abs() < f64::EPSILON, "{value}");
    }
}
