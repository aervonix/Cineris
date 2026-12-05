//! What `cargo xtask size` measured, said at the head of its report: the
//! commit, whether the tree had changes no commit holds, and how far the
//! commit is from `origin/main` (`docs/testing-and-ci.md`, "The binary's size
//! by crate and at a commit").
//!
//! A size measured on a tree far behind `main` reads like one of `main`'s,
//! and nothing in the number says otherwise. This reads git and nothing else:
//! it fetches nothing and writes nothing in the repository (`git status` is
//! run with `--no-optional-locks`, which leaves the index alone).

use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

/// The ref a measured commit is compared with.
const MAIN: &str = "refs/remotes/origin/main";

/// The commit a size is of.
#[derive(Debug, PartialEq)]
pub(crate) enum Commit {
    /// Read from git: the short hash and the subject.
    Git { short: String, subject: String },
    /// From `GITHUB_SHA`: a runner where git could not say.
    Github(String),
    /// Neither: a copy of the tree with no `.git`.
    Unknown,
}

/// How the commit stands against `origin/main`.
#[derive(Debug, PartialEq)]
pub(crate) enum Main {
    /// The commits `origin/main` has that the measured one lacks
    /// (`behind`), those it has that `origin/main` lacks (`ahead`), and how
    /// long ago the repository last fetched, when git's files say.
    Counted {
        behind: u64,
        ahead: u64,
        fetched: Option<Duration>,
    },
    /// The repository has no `origin/main`.
    Missing,
    /// There is no git to ask.
    NotCompared,
}

/// What a size was measured on.
#[derive(Debug, PartialEq)]
pub(crate) struct Measured {
    pub(crate) commit: Commit,
    /// The tree had changes that no commit holds.
    pub(crate) uncommitted: bool,
    pub(crate) main: Main,
}

/// What git prints for `arguments` in `directory`, trimmed, or `None` when it
/// cannot run or fails.
fn git(directory: &Path, arguments: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(directory)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// What was measured in the checkout at `repository`: its `HEAD` and its
/// changes, or the commit `at` (a full hash, whose tree is the commit's
/// alone). Git is asked only when `repository` has a `.git` of its own, so
/// that a copy with none, inside some other repository, is not taken for
/// that repository. Without git, `github_sha` (a runner's `GITHUB_SHA`) is
/// the commit; without either, it is not known. `now` is the time a fetch's
/// age is counted to.
pub(crate) fn gather(
    repository: &Path,
    at: Option<&str>,
    github_sha: Option<&str>,
    now: SystemTime,
) -> Measured {
    let from_git = repository
        .join(".git")
        .exists()
        .then(|| {
            let name = at.unwrap_or("HEAD");
            let read = git(
                repository,
                &[
                    "log",
                    "-1",
                    "--no-show-signature",
                    "--format=%H%n%h%n%s",
                    &format!("{name}^{{commit}}"),
                ],
            )?;
            let mut lines = read.lines();
            let (hash, short, subject) = (lines.next()?, lines.next()?, lines.next().unwrap_or(""));
            Some((hash.to_owned(), short.to_owned(), subject.to_owned()))
        })
        .flatten();
    let Some((hash, short, subject)) = from_git else {
        let commit = match github_sha.map(str::trim).filter(|sha| !sha.is_empty()) {
            Some(sha) => Commit::Github(sha.to_owned()),
            None => Commit::Unknown,
        };
        return Measured {
            commit,
            uncommitted: false,
            main: Main::NotCompared,
        };
    };
    // A commit's own tree has no changes but its own.
    let uncommitted = at.is_none()
        && git(
            repository,
            &["--no-optional-locks", "status", "--porcelain"],
        )
        .is_some_and(|status| !status.is_empty());
    let main = if git(
        repository,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{MAIN}^{{commit}}"),
        ],
    )
    .is_none()
    {
        Main::Missing
    } else {
        git(
            repository,
            &[
                "rev-list",
                "--left-right",
                "--count",
                &format!("{hash}...{MAIN}"),
            ],
        )
        .and_then(|counts| {
            let mut counts = counts.split_whitespace().map(str::parse::<u64>);
            match (counts.next(), counts.next()) {
                (Some(Ok(ahead)), Some(Ok(behind))) => Some(Main::Counted {
                    behind,
                    ahead,
                    fetched: fetched(repository, now),
                }),
                _ => None,
            }
        })
        .unwrap_or(Main::Missing)
    };
    Measured {
        commit: Commit::Git { short, subject },
        uncommitted,
        main,
    }
}

/// How long ago the repository last fetched: the age of its `FETCH_HEAD`,
/// which every fetch writes. `None` when there is none.
fn fetched(repository: &Path, now: SystemTime) -> Option<Duration> {
    let path = git(repository, &["rev-parse", "--git-path", "FETCH_HEAD"])?;
    let modified = std::fs::metadata(repository.join(path))
        .ok()?
        .modified()
        .ok()?;
    Some(now.duration_since(modified).unwrap_or_default())
}

/// An age as a person reads it: seconds, minutes, hours or days.
fn age(age: Duration) -> String {
    let seconds = age.as_secs();
    match seconds {
        0..90 => format!("{seconds} s"),
        90..5400 => format!("{} min", seconds / 60),
        5400..172_800 => format!("{} h", seconds / 3600),
        _ => format!("{} days", seconds / 86_400),
    }
}

fn commits(count: u64) -> String {
    if count == 1 {
        "1 commit".to_owned()
    } else {
        format!("{count} commits")
    }
}

/// The lines that open a report: what was measured, and, when `features`
/// (the cargo arguments of a feature set that is not the default) are given,
/// the feature set.
pub(crate) fn header(measured: &Measured, features: Option<&str>) -> Vec<String> {
    let mut lines = vec![match &measured.commit {
        Commit::Git { short, subject } => format!("measured: commit {short} \"{subject}\""),
        Commit::Github(sha) => format!(
            "measured: commit {} (from GITHUB_SHA: git cannot read this checkout)",
            sha.chars().take(10).collect::<String>()
        ),
        Commit::Unknown => "measured: the commit is not known here: not a git checkout".to_owned(),
    }];
    if measured.uncommitted {
        lines.push(
            "  with uncommitted changes: the size is not that commit's, nor any commit's"
                .to_owned(),
        );
    }
    lines.push(match &measured.main {
        Main::Counted {
            behind,
            ahead,
            fetched,
        } => {
            let fetched = fetched.map_or_else(String::new, |fetched| {
                format!("; the repository last fetched {} ago", age(fetched))
            });
            format!(
                "  {} behind origin/main, {} ahead of it{fetched}",
                commits(*behind),
                commits(*ahead)
            )
        }
        Main::Missing => {
            "  origin/main is not in this repository: how far behind it the commit is is not \
             known"
                .to_owned()
        }
        Main::NotCompared => "  not compared with origin/main: there is no git to ask".to_owned(),
    });
    if let Some(features) = features {
        lines.push(format!(
            "  features: {features} (not the shipped feature set: no budget)"
        ));
    }
    lines
}

/// The warning a measurement gets when a size read from it may mislead: its
/// commit is behind `origin/main`, or is not known.
pub(crate) fn warning(measured: &Measured) -> Option<String> {
    const MISLEADS: &str = "a size compared with main's, or with a budget set on main, may \
                            mislead";
    match (&measured.commit, &measured.main) {
        (Commit::Unknown, _) => Some(format!(
            "the commit measured is not known (not a git checkout), and the tree may be far \
             behind main: {MISLEADS}. Measure in a git checkout on top of current main"
        )),
        (Commit::Git { short, .. }, Main::Counted { behind, .. }) if *behind > 0 => Some(format!(
            "the measured commit {short} is {} behind origin/main: {MISLEADS}. Measure on \
                 top of current main (fetch it, then rebase or merge)",
            commits(*behind)
        )),
        _ => None,
    }
}

/// The annotation a runner shows for `warning`, when `in_actions`.
pub(crate) fn annotation(warning: &str, in_actions: bool) -> Option<String> {
    in_actions.then(|| format!("::warning::{warning}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counted(behind: u64, ahead: u64, fetched: Option<u64>) -> Main {
        Main::Counted {
            behind,
            ahead,
            fetched: fetched.map(Duration::from_secs),
        }
    }

    fn at_git(uncommitted: bool, main: Main) -> Measured {
        Measured {
            commit: Commit::Git {
                short: "a121a16e".to_owned(),
                subject: "Expect the tests' folder".to_owned(),
            },
            uncommitted,
            main,
        }
    }

    #[test]
    fn the_header_says_the_commit_its_changes_and_its_distance_from_main() {
        // Behind main, with the age of the last fetch.
        assert_eq!(
            header(&at_git(false, counted(3, 1, Some(7300))), None),
            [
                "measured: commit a121a16e \"Expect the tests' folder\"",
                "  3 commits behind origin/main, 1 commit ahead of it; the repository last \
                 fetched 2 h ago",
            ]
        );
        // Up to date, and git cannot say when it fetched.
        assert_eq!(
            header(&at_git(false, counted(0, 2, None)), None)[1],
            "  0 commits behind origin/main, 2 commits ahead of it"
        );
        // Changes no commit holds.
        let dirty = header(&at_git(true, counted(0, 0, Some(30))), None);
        assert_eq!(
            dirty[1],
            "  with uncommitted changes: the size is not that commit's, nor any commit's"
        );
        assert!(dirty[2].ends_with("last fetched 30 s ago"), "{dirty:?}");
        // No origin/main.
        assert_eq!(
            header(&at_git(false, Main::Missing), None)[1],
            "  origin/main is not in this repository: how far behind it the commit is is not \
             known"
        );
        // A runner with no usable git.
        let runner = Measured {
            commit: Commit::Github("0123456789abcdef0123".to_owned()),
            uncommitted: false,
            main: Main::NotCompared,
        };
        assert_eq!(
            header(&runner, None),
            [
                "measured: commit 0123456789 (from GITHUB_SHA: git cannot read this checkout)",
                "  not compared with origin/main: there is no git to ask",
            ]
        );
        // A copy with no `.git`.
        let unknown = Measured {
            commit: Commit::Unknown,
            uncommitted: false,
            main: Main::NotCompared,
        };
        assert_eq!(
            header(&unknown, None)[0],
            "measured: the commit is not known here: not a git checkout"
        );
        // A feature set that is not the default is said beside the commit.
        assert_eq!(
            header(&unknown, Some("--no-default-features --features mcp"))[2],
            "  features: --no-default-features --features mcp (not the shipped feature set: no \
             budget)"
        );
    }

    #[test]
    fn an_age_is_said_in_the_unit_a_person_reads() {
        assert_eq!(age(Duration::from_secs(0)), "0 s");
        assert_eq!(age(Duration::from_secs(89)), "89 s");
        assert_eq!(age(Duration::from_secs(90)), "1 min");
        assert_eq!(age(Duration::from_secs(5399)), "89 min");
        assert_eq!(age(Duration::from_secs(5400)), "1 h");
        assert_eq!(age(Duration::from_secs(172_800)), "2 days");
    }

    #[test]
    fn a_commit_behind_main_or_unknown_is_warned_of_and_no_other() {
        let behind = warning(&at_git(false, counted(1, 0, None))).unwrap();
        assert!(
            behind.starts_with("the measured commit a121a16e is 1 commit behind origin/main"),
            "{behind}"
        );
        assert!(
            behind.contains("compared with main's, or with a budget set on main, may mislead"),
            "{behind}"
        );
        assert!(behind.contains("on top of current main"), "{behind}");
        let unknown = warning(&Measured {
            commit: Commit::Unknown,
            uncommitted: false,
            main: Main::NotCompared,
        })
        .unwrap();
        assert!(unknown.contains("not known"), "{unknown}");
        assert!(unknown.contains("may mislead"), "{unknown}");
        for quiet in [
            at_git(false, counted(0, 4, None)),
            at_git(true, counted(0, 0, None)),
            at_git(false, Main::Missing),
            Measured {
                commit: Commit::Github("abc".to_owned()),
                uncommitted: false,
                main: Main::NotCompared,
            },
        ] {
            assert_eq!(warning(&quiet), None, "{quiet:?}");
        }
        assert_eq!(
            annotation("w", true).as_deref(),
            Some("::warning::w"),
            "a runner shows it"
        );
        assert_eq!(annotation("w", false), None);
    }

    fn run(repository: &Path, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .args(arguments)
            .current_dir(repository)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .output()
            .expect("git runs");
        assert!(output.status.success(), "git {arguments:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn commit(repository: &Path, file: &str, subject: &str) -> String {
        std::fs::write(repository.join(file), subject).unwrap();
        run(repository, &["add", "-A"]);
        run(repository, &["commit", "-q", "-m", subject]);
        run(repository, &["rev-parse", "HEAD"])
    }

    /// A repository the test makes: `main` of three commits, `origin/main`
    /// at its head, and a branch from the first with one of its own.
    #[test]
    #[cfg_attr(
        windows,
        ignore = "starts git about thirty times, seconds on a Windows runner, for a tool run locally or on Linux CI: the nightly runs it on Windows"
    )]
    fn sys_a_real_repository_gives_the_commit_its_changes_and_its_distance_from_main() {
        let directory = std::env::temp_dir().join(format!("xtask-measured-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let repository = directory.join("repo");
        std::fs::create_dir_all(&repository).unwrap();
        run(&repository, &["init", "-q", "-b", "main"]);
        let first = commit(&repository, "a.txt", "The first");
        commit(&repository, "b.txt", "The second");
        commit(&repository, "c.txt", "The third");
        run(&repository, &["update-ref", MAIN, "HEAD"]);
        run(&repository, &["checkout", "-q", "-b", "mine", &first]);
        commit(&repository, "d.txt", "Mine");
        let now = SystemTime::now();

        // Behind main and ahead of it, with no fetch ever.
        assert_eq!(
            gather(&repository, None, Some("ignored"), now),
            Measured {
                commit: Commit::Git {
                    short: run(&repository, &["rev-parse", "--short", "HEAD"]),
                    subject: "Mine".to_owned(),
                },
                uncommitted: false,
                main: counted(2, 1, None),
            }
        );
        // A fetch's age, counted to a time the test gives.
        let fetch_head =
            repository.join(run(&repository, &["rev-parse", "--git-path", "FETCH_HEAD"]));
        std::fs::write(&fetch_head, "").unwrap();
        let later = SystemTime::now() + Duration::from_secs(7200);
        let Main::Counted { fetched, .. } = gather(&repository, None, None, later).main else {
            panic!("not counted");
        };
        assert!(
            fetched.is_some_and(|fetched| fetched >= Duration::from_secs(7200)),
            "{fetched:?}"
        );
        // Up to date, then with a change no commit holds.
        run(&repository, &["checkout", "-q", "main"]);
        let on_main = gather(&repository, None, None, now);
        assert!(
            matches!(
                on_main.main,
                Main::Counted {
                    behind: 0,
                    ahead: 0,
                    ..
                }
            ),
            "{on_main:?}"
        );
        assert!(!on_main.uncommitted);
        std::fs::write(repository.join("a.txt"), "changed").unwrap();
        assert!(gather(&repository, None, None, now).uncommitted);
        // A commit named is its own tree: the changes are not its.
        let old = gather(&repository, Some(&first), None, now);
        assert!(
            matches!(
                old.main,
                Main::Counted {
                    behind: 2,
                    ahead: 0,
                    ..
                }
            ),
            "{old:?}"
        );
        assert!(!old.uncommitted);
        assert!(
            matches!(&old.commit, Commit::Git { subject, .. } if subject == "The first"),
            "{old:?}"
        );
        // No origin/main.
        run(&repository, &["update-ref", "-d", MAIN]);
        assert_eq!(gather(&repository, None, None, now).main, Main::Missing);
        // A copy with no `.git`: `GITHUB_SHA`, or nothing.
        let copy = directory.join("copy");
        std::fs::create_dir_all(&copy).unwrap();
        assert_eq!(
            gather(&copy, None, Some("0123abc"), now),
            Measured {
                commit: Commit::Github("0123abc".to_owned()),
                uncommitted: false,
                main: Main::NotCompared,
            }
        );
        assert_eq!(gather(&copy, None, None, now).commit, Commit::Unknown);
        assert_eq!(gather(&copy, None, Some(" "), now).commit, Commit::Unknown);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
