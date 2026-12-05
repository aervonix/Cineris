//! `cargo xtask startup --profile PROFILE --base DIR [--label NAME]
//! [--rounds N] [--runs N]`: the start-up of two trees on one machine.
//!
//! Both trees' `cineris` are built in the profile, the same way, then every
//! row of `startup` is measured on each, `--rounds` times, the base first in
//! odd rounds and the head first in even ones, so that what drifts during
//! the job (a warmer disk, a busier neighbour) falls on both sides alike. A
//! row's figure for a side in a round is the median of its `--runs` runs;
//! the report gives each row's median over the rounds for each side, with
//! the least and the most, and the change, in the form `perf-ab` prints
//! (`docs/testing-and-ci.md`, "Two trees' start-up on one runner"). The
//! results are kept where `perf-ab` keeps its own, so `try-result` reads
//! them as it reads a performance A/B.

use std::fs;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::perf_ab::{self, Numbers, Results};

/// The rounds when `--rounds` is not given.
pub(crate) const ROUNDS: usize = 5;

/// The fewest and the most rounds `--rounds` takes: with fewer than two,
/// one side would never go first.
pub(crate) const FEWEST_ROUNDS: usize = 2;
pub(crate) const MOST_ROUNDS: usize = 20;

/// What the report says was measured.
const SUBJECT: &str = "Start-up of `cineris`";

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
fn medians(rows: &[(String, Vec<f64>)]) -> Numbers {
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

/// The rounds: `measure(side)` measures one side's rows once. Each round's
/// two sides go in [`order`]; the first measurement that fails ends it.
fn drive(
    rounds: usize,
    mut measure: impl FnMut(Side, usize) -> Result<Vec<(String, Vec<f64>)>>,
) -> Result<Vec<(Numbers, Numbers)>> {
    let mut all = Vec::with_capacity(rounds);
    for round in 1..=rounds {
        let mut numbers = [Numbers::new(), Numbers::new()];
        for side in order(round) {
            numbers[usize::from(side == Side::Head)] = medians(&measure(side, round)?);
        }
        let [base, head] = numbers;
        all.push((base, head));
    }
    Ok(all)
}

/// What an A/B is asked for.
pub(crate) struct Request<'a> {
    pub(crate) profile: &'a str,
    pub(crate) base: &'a Path,
    pub(crate) label: Option<&'a str>,
    pub(crate) rounds: usize,
    pub(crate) runs: usize,
}

/// Runs the A/B: builds both trees' `cineris` in the profile, measures the
/// rounds, prints the report and keeps the results.
pub(crate) fn run(request: &Request) -> Result<()> {
    super::check_profile_name(request.profile)?;
    let base = checked_base(request.base)?;
    let label = request
        .label
        .map_or_else(|| base.display().to_string(), str::to_owned);
    // Each side's binary is copied to a folder of this command's own as
    // soon as it is built, so that the other tree's build, should the two
    // share a build directory, changes nothing measured.
    let kept = std::env::temp_dir().join(format!("cineris-startup-ab-{}", std::process::id()));
    let _ = fs::remove_dir_all(&kept);
    let outcome = (|| {
        println!("== building the head (this tree) ==");
        let head = keep(&build(request.profile, None)?, &kept.join("head"))?;
        println!("== building the base ({label}) ==");
        let base = keep(&build(request.profile, Some(&base))?, &kept.join("base"))?;
        drive(request.rounds, |side, round| {
            let (name, binary) = match side {
                Side::Head => ("head (this tree)".to_owned(), &head),
                Side::Base => (format!("base ({label})"), &base),
            };
            println!("== round {round} of {}: the {name} ==", request.rounds);
            super::measure_once(binary, request.runs, None)
        })
    })();
    let _ = fs::remove_dir_all(&kept);
    let results = Results {
        label,
        profile: request.profile.to_owned(),
        packages: Vec::new(),
        rounds: request.rounds,
        series: perf_ab::collect(&outcome?),
        subject: Some(format!(
            "{SUBJECT}, {} runs a row in each round",
            request.runs
        )),
    };
    perf_ab::report_and_keep(&results, "Start-up of two trees on one runner")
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

/// Builds `tree`'s `cineris` (this tree's when `None`) in `profile`, the
/// same way for both sides, and returns where it is.
fn build(profile: &str, tree: Option<&Path>) -> Result<PathBuf> {
    crate::shipped::build_with(&crate::shipped::Options {
        profile,
        target: None,
        tree,
        target_dir: None,
        variables: &[],
    })?;
    let root = tree.map_or_else(crate::workspace::root, Path::to_path_buf);
    Ok(crate::workspace::metadata(&root)?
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
    use super::{Side, drive, medians, order};
    use crate::perf_ab;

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
            (
                "`cineris --version`".to_owned(),
                vec![3.0, 1.0, 2.0, 9.0, 4.0],
            ),
            ("empty".to_owned(), Vec::new()),
        ];
        let numbers = medians(&rows);
        assert_eq!(numbers.len(), 1, "a row with no runs has no figure");
        let value = numbers[&("`cineris --version`".to_owned(), "ms".to_owned())];
        assert!((value - 3.0).abs() < f64::EPSILON, "{value}");
    }

    #[test]
    fn each_round_measures_both_sides_in_turn_and_each_rows_figures_go_to_its_side() {
        let mut seen = Vec::new();
        let rounds = drive(3, |side, round| {
            seen.push((round, side));
            // The base is 10 ms a run, the head 12, and a round adds its
            // number, so that each figure says where it came from.
            let base = if side == Side::Base { 10.0 } else { 12.0 };
            let at = base + round as f64;
            Ok(vec![("`cineris --version`".to_owned(), vec![at, at, at])])
        })
        .unwrap();
        assert_eq!(
            seen,
            [
                (1, Side::Base),
                (1, Side::Head),
                (2, Side::Head),
                (2, Side::Base),
                (3, Side::Base),
                (3, Side::Head),
            ]
        );
        let series = perf_ab::collect(&rounds);
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].unit, "ms");
        assert_eq!(series[0].base, [11.0, 12.0, 13.0]);
        assert_eq!(series[0].head, [13.0, 14.0, 15.0]);

        // A measurement that fails ends the A/B with its error.
        let error = drive(3, |side, round| {
            if round == 2 && side == Side::Base {
                return Err("the base did not start".to_owned());
            }
            Ok(Vec::new())
        })
        .unwrap_err();
        assert_eq!(error, "the base did not start");
    }
}
