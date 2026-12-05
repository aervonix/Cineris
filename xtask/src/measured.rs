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
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The ref a measured commit is compared with.
const MAIN: &str = "refs/remotes/origin/main";

/// The commit a size is of.
#[derive(Debug, PartialEq)]
pub(crate) enum Commit {
    /// Read from git: the short hash and the subject.
    Git { short: String, subject: String },
    /// From `GITHUB_SHA`, the run's commit, where git could not say: it may
    /// not be the one built (`try`'s `commit` input checks out another).
    Github(String),
    /// The tree has a `.git`, and git could not read it (git is not
    /// installed, or refuses the repository as another user's).
    Unreadable,
    /// Neither: a copy of the tree with no `.git`.
    Unknown,
}

/// How the commit stands against `origin/main`.
#[derive(Debug, PartialEq)]
pub(crate) enum Main {
    /// The commits `origin/main` has that the measured one lacks
    /// (`behind`), those it has that `origin/main` lacks (`ahead`), and how
    /// long ago `origin/main` last moved here, when its reflog says.
    Counted {
        behind: u64,
        ahead: u64,
        moved: Option<Duration>,
    },
    /// A pull request's merge into its base (`--base`, the short hash): the
    /// checkout is the merge, and has no `origin/main` to compare with.
    PullRequest(String),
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
/// the commit; without either, it is not known. `base`, a pull request's
/// base, says the checkout is its merge, which is not compared with
/// `origin/main`. `now` is the time an age is counted to.
pub(crate) fn gather(
    repository: &Path,
    at: Option<&str>,
    base: Option<&str>,
    github_sha: Option<&str>,
    now: SystemTime,
) -> Measured {
    let has_git = repository.join(".git").exists();
    let from_git = has_git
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
    // A pull request's merge is measured against its base whatever git can
    // say: never compared with `origin/main`, never warned of.
    let pull_request = base.map(|base| Main::PullRequest(base.chars().take(8).collect()));
    let Some((hash, short, subject)) = from_git else {
        let commit = match github_sha.map(str::trim).filter(|sha| !sha.is_empty()) {
            Some(sha) => Commit::Github(sha.to_owned()),
            None if has_git => Commit::Unreadable,
            None => Commit::Unknown,
        };
        return Measured {
            commit,
            uncommitted: false,
            main: pull_request.unwrap_or(Main::NotCompared),
        };
    };
    // A commit's own tree has no changes but its own.
    let uncommitted = at.is_none()
        && git(
            repository,
            &["--no-optional-locks", "status", "--porcelain"],
        )
        .is_some_and(|status| !status.is_empty());
    let main = if let Some(pull_request) = pull_request {
        pull_request
    } else if git(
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
                    moved: moved(repository, now),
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

/// How long ago `origin/main` last moved here: the time of the newest entry
/// of its reflog, which a fetch that moves it writes, and which every linked
/// worktree shares. A fetch of another branch, which leaves it where it was,
/// writes none. `None` when it has no reflog.
fn moved(repository: &Path, now: SystemTime) -> Option<Duration> {
    // `%gd` with `--date=unix` is the entry's own time
    // (`refs/remotes/origin/main@{1700000000}`); `%ct` would be the commit's.
    let entry = git(
        repository,
        &["log", "-g", "-1", "--date=unix", "--format=%gd", MAIN],
    )?;
    let seconds = entry_time(&entry)?;
    Some(
        now.duration_since(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap_or_default(),
    )
}

/// The time, in seconds since 1970, of a reflog entry's name as `%gd` with
/// `--date=unix` gives it.
fn entry_time(entry: &str) -> Option<u64> {
    entry.rsplit_once("@{")?.1.strip_suffix('}')?.parse().ok()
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
            "measured: commit {} (GITHUB_SHA, the run's commit, which may not be the one built: \
             git could not read this checkout)",
            sha.chars().take(10).collect::<String>()
        ),
        Commit::Unreadable => {
            "measured: the commit is not known here: git could not read this checkout".to_owned()
        }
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
            moved,
        } => {
            let moved = moved.map_or_else(String::new, |moved| {
                format!("; origin/main here last moved {} ago", age(moved))
            });
            format!(
                "  {} behind origin/main, {} ahead of it{moved}",
                commits(*behind),
                commits(*ahead)
            )
        }
        Main::PullRequest(base) => format!("  the pull request merged into its base {base}"),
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
/// commit is behind `origin/main`, or is not known. Never for a pull
/// request's merge, which is measured against its own base.
pub(crate) fn warning(measured: &Measured) -> Option<String> {
    const MISLEADS: &str = "a size compared with main's, or with a budget set on main, may \
                            mislead";
    if matches!(measured.main, Main::PullRequest(_)) {
        return None;
    }
    match (&measured.commit, &measured.main) {
        (Commit::Unknown | Commit::Unreadable, _) => Some(format!(
            "the commit measured is not known (git could not tell), and the tree may be far \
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

    fn counted(behind: u64, ahead: u64, moved: Option<u64>) -> Main {
        Main::Counted {
            behind,
            ahead,
            moved: moved.map(Duration::from_secs),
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

    fn without_git(commit: Commit) -> Measured {
        Measured {
            commit,
            uncommitted: false,
            main: Main::NotCompared,
        }
    }

    #[test]
    fn the_header_says_the_commit_its_changes_and_its_distance_from_main() {
        // Behind main, with the age of origin/main's last move.
        assert_eq!(
            header(&at_git(false, counted(3, 1, Some(7300))), None),
            [
                "measured: commit a121a16e \"Expect the tests' folder\"",
                "  3 commits behind origin/main, 1 commit ahead of it; origin/main here last \
                 moved 2 h ago",
            ]
        );
        // Up to date, and no reflog to say when origin/main moved.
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
        assert!(dirty[2].ends_with("last moved 30 s ago"), "{dirty:?}");
        // No origin/main.
        assert_eq!(
            header(&at_git(false, Main::Missing), None)[1],
            "  origin/main is not in this repository: how far behind it the commit is is not \
             known"
        );
        // A pull request's merge, measured against its base.
        assert_eq!(
            header(
                &at_git(false, Main::PullRequest("e73ef24a".to_owned())),
                None
            )[1],
            "  the pull request merged into its base e73ef24a"
        );
        // A runner with no usable git.
        assert_eq!(
            header(
                &without_git(Commit::Github("0123456789abcdef0123".to_owned())),
                None
            ),
            [
                "measured: commit 0123456789 (GITHUB_SHA, the run's commit, which may not be the \
                 one built: git could not read this checkout)",
                "  not compared with origin/main: there is no git to ask",
            ]
        );
        // A `.git` that git could not read, and none at all.
        assert_eq!(
            header(&without_git(Commit::Unreadable), None)[0],
            "measured: the commit is not known here: git could not read this checkout"
        );
        let unknown = without_git(Commit::Unknown);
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
    fn a_reflog_entrys_time_is_read_from_its_name() {
        assert_eq!(
            entry_time("refs/remotes/origin/main@{981173106}"),
            Some(981_173_106)
        );
        assert_eq!(entry_time("refs/remotes/origin/main@{0}x"), None);
        assert_eq!(entry_time("refs/remotes/origin/main"), None);
        assert_eq!(entry_time(""), None);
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
        for commit in [Commit::Unknown, Commit::Unreadable] {
            let unknown = warning(&without_git(commit)).unwrap();
            assert!(unknown.contains("not known"), "{unknown}");
            assert!(unknown.contains("may mislead"), "{unknown}");
        }
        for quiet in [
            at_git(false, counted(0, 4, None)),
            at_git(true, counted(0, 0, None)),
            at_git(false, Main::Missing),
            at_git(false, Main::PullRequest("e73ef24a".to_owned())),
            without_git(Commit::Github("abc".to_owned())),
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

    /// Runs git in `repository`, dated `date` when one is given, as a test
    /// identity and with no global configuration.
    fn run_at(repository: &Path, date: Option<&str>, arguments: &[&str]) -> String {
        let mut command = Command::new("git");
        command
            .args(arguments)
            .current_dir(repository)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            );
        if let Some(date) = date {
            command
                .env("GIT_AUTHOR_DATE", date)
                .env("GIT_COMMITTER_DATE", date);
        }
        let output = command.output().expect("git runs");
        assert!(output.status.success(), "git {arguments:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn run(repository: &Path, arguments: &[&str]) -> String {
        run_at(repository, None, arguments)
    }

    fn commit(repository: &Path, file: &str, subject: &str) -> String {
        std::fs::write(repository.join(file), subject).unwrap();
        run(repository, &["add", "-A"]);
        run(repository, &["commit", "-q", "-m", subject]);
        run(repository, &["rev-parse", "HEAD"])
    }

    fn behind_and_moved(measured: &Measured) -> (u64, Option<Duration>) {
        match measured.main {
            Main::Counted { behind, moved, .. } => (behind, moved),
            _ => panic!("not counted: {measured:?}"),
        }
    }

    /// A remote with a `main` of three commits and another branch, cloned
    /// long ago, and a branch of the clone from the first commit with one of
    /// its own.
    #[test]
    #[cfg_attr(
        windows,
        ignore = "starts git about forty times, seconds on a Windows runner, for a tool run locally or on Linux CI: the nightly runs it on Windows"
    )]
    fn sys_a_real_repository_gives_the_commit_its_changes_and_its_distance_from_main() {
        const LONG_AGO: &str = "2001-02-03T04:05:06+00:00";
        let directory = std::env::temp_dir().join(format!("xtask-measured-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let (remote, repository) = (directory.join("remote"), directory.join("repo"));
        std::fs::create_dir_all(&remote).unwrap();
        run(&remote, &["init", "-q", "-b", "main"]);
        let first = commit(&remote, "a.txt", "The first");
        run(&remote, &["branch", "other"]);
        run(
            &directory,
            &["clone", "-q", &remote.to_string_lossy(), "repo"],
        );
        run(&repository, &["checkout", "-q", "-b", "mine", &first]);
        commit(&repository, "d.txt", "Mine");
        let now = SystemTime::now();
        let years = Duration::from_secs(365 * 86_400);
        // A clone writes no reflog for origin/main: no age is said.
        assert_eq!(
            gather(&repository, None, None, None, now).main,
            counted(0, 1, None)
        );
        // A fetch long ago moved origin/main two commits on.
        commit(&remote, "b.txt", "The second");
        commit(&remote, "c.txt", "The third");
        run_at(&repository, Some(LONG_AGO), &["fetch", "-q", "origin"]);

        // Behind main and ahead of it, and when origin/main moved.
        let mine = gather(&repository, None, None, Some("ignored"), now);
        assert_eq!(
            mine.commit,
            Commit::Git {
                short: run(&repository, &["rev-parse", "--short", "HEAD"]),
                subject: "Mine".to_owned(),
            }
        );
        assert!(!mine.uncommitted);
        assert!(
            matches!(mine.main, Main::Counted { behind: 2, ahead: 1, moved: Some(moved) } if moved > years),
            "{mine:?}"
        );
        // A fetch of another branch writes `FETCH_HEAD` and leaves
        // origin/main, and its age, as they were.
        run(&remote, &["checkout", "-q", "other"]);
        commit(&remote, "e.txt", "On the other branch");
        run(&remote, &["checkout", "-q", "main"]);
        run(&repository, &["fetch", "-q", "origin", "other"]);
        let (behind, moved) = behind_and_moved(&gather(&repository, None, None, None, now));
        assert_eq!(behind, 2);
        assert!(moved.is_some_and(|moved| moved > years), "{moved:?}");
        // A fetch that moves origin/main is the age, counted to a time the
        // test gives.
        commit(&remote, "f.txt", "The fourth");
        run(&repository, &["fetch", "-q", "origin", "main"]);
        let later = SystemTime::now() + Duration::from_secs(7200);
        let (behind, moved) = behind_and_moved(&gather(&repository, None, None, None, later));
        assert_eq!(behind, 3);
        assert!(
            moved.is_some_and(|moved| moved >= Duration::from_secs(7200) && moved < years),
            "{moved:?}"
        );
        // A linked worktree shares origin/main and its reflog.
        run(
            &repository,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                "../linked",
                "origin/main~1",
            ],
        );
        let linked = gather(&directory.join("linked"), None, None, None, later);
        assert_eq!(behind_and_moved(&linked), (1, moved));
        // Up to date, then with a change no commit holds.
        run(&repository, &["checkout", "-q", "--detach", "origin/main"]);
        let on_main = gather(&repository, None, None, None, now);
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
        assert!(gather(&repository, None, None, None, now).uncommitted);
        // A commit named is its own tree: the changes are not its.
        let old = gather(&repository, Some(&first), None, None, now);
        assert!(
            matches!(
                old.main,
                Main::Counted {
                    behind: 3,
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
        // A pull request's merge is measured against its base, not compared.
        assert_eq!(
            gather(&repository, None, Some("e73ef24ab"), None, now).main,
            Main::PullRequest("e73ef24a".to_owned())
        );
        // No origin/main.
        run(&repository, &["update-ref", "-d", MAIN]);
        assert_eq!(
            gather(&repository, None, None, None, now).main,
            Main::Missing
        );
        // A copy with no `.git`: `GITHUB_SHA`, or nothing.
        let copy = directory.join("copy");
        std::fs::create_dir_all(&copy).unwrap();
        assert_eq!(
            gather(&copy, None, None, Some("0123abc"), now),
            without_git(Commit::Github("0123abc".to_owned()))
        );
        assert_eq!(gather(&copy, None, None, None, now).commit, Commit::Unknown);
        assert_eq!(
            gather(&copy, None, None, Some(" "), now).commit,
            Commit::Unknown
        );
        // A pull request's merge with no git is still measured against its
        // base, and not warned of.
        let pull_request = [
            "measured: the commit is not known here: not a git checkout",
            "  the pull request merged into its base e73ef24a",
        ];
        let none = gather(&copy, None, Some("e73ef24ab"), None, now);
        assert_eq!(header(&none, None), pull_request);
        assert_eq!(warning(&none), None);
        // A `.git` git cannot read.
        std::fs::write(copy.join(".git"), "not a repository\n").unwrap();
        assert_eq!(
            gather(&copy, None, None, None, now).commit,
            Commit::Unreadable
        );
        let unreadable = gather(&copy, None, Some("e73ef24ab"), None, now);
        assert_eq!(
            header(&unreadable, None),
            [
                "measured: the commit is not known here: git could not read this checkout",
                pull_request[1],
            ]
        );
        assert_eq!(warning(&unreadable), None);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
