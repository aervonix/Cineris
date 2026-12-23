//! `cargo xtask size --stack ENTRY…`: the size the main branch's binary will
//! have once the pull requests that wait have merged
//! (`docs/testing-and-ci.md`, "The size of what is about to merge").
//!
//! Each pull request's own size job measures it on the main branch as it was
//! when the pull request was pushed, alone: two that fit alone may not fit
//! together, and nobody saw it before the second had merged. This builds the
//! main branch as GitHub has it now, then puts each entry on top of the last,
//! in the order given, as a rebase merge would, and builds the shipped binary
//! after each. Every tree is built with its own manifest, so an entry that
//! changes the release profile is measured with its own, and so is every one
//! after it.
//!
//! The work is done in a clone of its own under the build directory
//! (`target/size-stack/`), as `combine`'s is (`crate::combine`): the
//! checkout, its branch and its repository are only read, and only for an
//! entry `.`, the checkout's own commit.

use std::path::{Path, PathBuf};

use crate::Result;
use crate::combine::{self, Layer, MAIN, Places, Put, git};
use crate::nonblocking::{budget, host_target, mebibytes};
use crate::{shipped, steps, workspace};

pub(crate) const USAGE: &str = "\
usage: cargo xtask size --stack ENTRY... [--target TRIPLE] [--repo URL] [--check]

The size the main branch's shipped binary will have once ENTRYs have merged, in
the order given: main as GitHub has it now, then each ENTRY on top of the last,
built and measured after each, a row each. An ENTRY is a pull request's number,
a branch pushed to GitHub, or `.`, this checkout's own commit (which needs a
.git; an uncommitted change is not in it). One ENTRY is that branch against
current main.

  --target TRIPLE  the target to build for (the host's when not given; the
                   budgets are of x86_64-unknown-linux-musl and
                   x86_64-pc-windows-msvc)
  --repo URL       the repository, where the checkout cannot say (no .git, and
                   no GH_REPO or runner to ask)
  --check          fail when a row is over its budget

An ENTRY that does not apply on what is before it ends the run as a failure,
with the entry, the commit and the files, and the rows already measured.";

/// What `size --stack` was asked for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Request {
    entries: Vec<String>,
    target: Option<String>,
    repo: Option<String>,
    check: bool,
}

/// Whether `arguments`, of `cargo xtask size`, ask for a stack.
pub(crate) fn asked(arguments: &[String]) -> bool {
    arguments.iter().any(|word| word == "--stack")
}

/// Whether `text` can be a branch's name in a refspec: nothing git reads as
/// an option, a range or a pattern.
fn branch_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(['-', '/', '.'])
        && !text.contains("..")
        && !text.contains("//")
        && !text.ends_with(['/', '.'])
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-./".contains(&byte))
}

impl Request {
    pub(crate) fn parse(arguments: &[String]) -> Result<Self> {
        let mut request = Self {
            entries: Vec::new(),
            target: None,
            repo: None,
            check: false,
        };
        let mut words = arguments.iter();
        while let Some(word) = words.next() {
            let mut value = |what: &str| {
                words
                    .next()
                    .filter(|value| !value.starts_with('-'))
                    .cloned()
                    .ok_or_else(|| format!("`{word}` needs {what}\n\n{USAGE}"))
            };
            match word.as_str() {
                "--stack" => {}
                "--check" => request.check = true,
                "--target" => request.target = Some(value("a target triple")?),
                "--repo" => request.repo = Some(value("a URL")?),
                "--help" | "-h" => return Err(USAGE.to_owned()),
                flag if flag.starts_with('-') => {
                    return Err(format!(
                        "`{flag}` does not go with `--stack`, which measures the shipped build of \
                         each tree\n\n{USAGE}"
                    ));
                }
                entry => {
                    let entry = entry.trim_start_matches('#');
                    if entry != "." && !branch_name(entry) {
                        return Err(format!(
                            "`{entry}` is not a pull request's number, a branch or `.`\n\n{USAGE}"
                        ));
                    }
                    if request.entries.iter().any(|each| each == entry) {
                        return Err(format!("`{entry}` is given twice"));
                    }
                    request.entries.push(entry.to_owned());
                }
            }
        }
        if request.entries.is_empty() {
            return Err(format!("name what is to merge\n\n{USAGE}"));
        }
        Ok(request)
    }

    /// Whether a runner of this system can run the request: it builds for its
    /// own system, and its checkout has no commit of its own to add that a
    /// branch's name does not say.
    pub(crate) fn check_on_a_runner(&self, linux: bool) -> Result<()> {
        if self.entries.iter().any(|entry| entry == ".") {
            return Err(
                "`.` is this checkout's own commit: name the pushed branch, which a run on a \
                 runner fetches from GitHub"
                    .to_owned(),
            );
        }
        if let Some(target) = &self.target
            && target.contains("windows") == linux
        {
            return Err(format!(
                "`--target {target}` is not a target this runner builds for: `os` chooses it"
            ));
        }
        Ok(())
    }

    /// The layers, `own` the checkout's own commit, for an entry `.`.
    fn layers(&self, own: Option<&str>) -> Vec<Layer> {
        self.entries
            .iter()
            .enumerate()
            .map(|(at, entry)| {
                if entry == "." {
                    return Layer {
                        label: "this checkout's commit".to_owned(),
                        fetch: None,
                        head: own.unwrap_or("HEAD").to_owned(),
                    };
                }
                let (label, fetch) = if entry.bytes().all(|byte| byte.is_ascii_digit()) {
                    (format!("#{entry}"), Some(format!("refs/pull/{entry}/head")))
                } else {
                    (entry.clone(), Some(format!("refs/heads/{entry}")))
                };
                Layer {
                    label,
                    fetch,
                    head: format!("refs/combine/entry-{at}"),
                }
            })
            .collect()
    }
}

/// One tree measured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// `main`, or the entry put on last.
    pub(crate) what: String,
    /// The main branch's commit, or the entry's own head.
    pub(crate) commit: String,
    /// How many commits the main branch has that the entry was not built on.
    pub(crate) behind: Option<u64>,
    pub(crate) bytes: u64,
}

/// The table: each row's size, its change from the row above and the room it
/// leaves in `limit`.
pub(crate) fn table(rows: &[Row], limit: u64) -> String {
    let mut text = String::from(
        "| After | Commit | Its base | Bytes | MiB | Change | Room |\n\
         |---|---|---|---:|---:|---:|---:|\n",
    );
    let mut before: Option<u64> = None;
    for row in rows {
        let base = match row.behind {
            None => "-".to_owned(),
            Some(0) => "current main".to_owned(),
            Some(1) => "1 commit behind main".to_owned(),
            Some(behind) => format!("{behind} commits behind main"),
        };
        let change = before.map_or_else(
            || "-".to_owned(),
            |before| format!("{:+}", i128::from(row.bytes) - i128::from(before)),
        );
        let room = if row.bytes <= limit {
            format!("{:.2} MiB", mebibytes(limit - row.bytes))
        } else {
            format!("**{:.2} MiB over**", mebibytes(row.bytes - limit))
        };
        text.push_str(&format!(
            "| {} | `{}` | {base} | {} | {:.2} | {change} | {room} |\n",
            row.what,
            row.commit,
            row.bytes,
            mebibytes(row.bytes)
        ));
        before = Some(row.bytes);
    }
    text
}

/// How a stack ended: the rows measured, and what stopped it, if anything
/// did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stacked {
    pub(crate) rows: Vec<Row>,
    pub(crate) stopped: Option<String>,
}

/// Puts `layers` on the main branch one by one in the clone `places` names,
/// and measures the tree after each with `measure`. A layer that does not
/// apply stops it, with the rows before it.
pub(crate) fn stack(
    places: &Places,
    layers: &[Layer],
    measure: &mut dyn FnMut(&Path) -> Result<u64>,
) -> Result<Stacked> {
    combine::start(places, layers)?;
    let tree = &places.tree;
    let short = |commit: &str| git(tree, &["rev-parse", "--short=8", commit]);
    let mut stacked = Stacked {
        rows: vec![Row {
            what: "`main`".to_owned(),
            commit: short(MAIN)?,
            behind: None,
            bytes: measure(tree)?,
        }],
        stopped: None,
    };
    for layer in layers {
        let put = || -> Result<(String, u64, Put)> {
            let commit = short(&layer.head)?;
            let behind = git(
                tree,
                &["rev-list", "--count", &format!("{}..{MAIN}", layer.head)],
            )?
            .parse()
            .map_err(|_| "git counted no commits".to_owned())?;
            Ok((commit, behind, combine::put_on(tree, layer)?))
        };
        // What was measured before is kept, whatever stops the next.
        let (commit, behind, put) = match put() {
            Ok(put) => put,
            Err(error) => {
                stacked.stopped = Some(format!("{} was not put on: {error}", layer.label));
                return Ok(stacked);
            }
        };
        match put {
            Put::On { commits: 0 } => {
                stacked.stopped = Some(format!(
                    "{} (`{commit}`) has no change that is not there already: has it merged? The \
                     rows above are what was measured before it",
                    layer.label
                ));
                return Ok(stacked);
            }
            Put::On { .. } => {}
            Put::Conflict {
                commit: picked,
                files,
            } => {
                stacked.stopped = Some(format!(
                    "{} does not apply on what is above it: its commit {picked} conflicts in {}",
                    layer.label,
                    files.join(", ")
                ));
                return Ok(stacked);
            }
        }
        match measure(tree) {
            Ok(bytes) => stacked.rows.push(Row {
                what: format!("+ {}", layer.label),
                commit,
                behind: Some(behind),
                bytes,
            }),
            Err(error) => {
                stacked.stopped = Some(format!(
                    "the tree with {} on it was not measured: {error}",
                    layer.label
                ));
                return Ok(stacked);
            }
        }
    }
    Ok(stacked)
}

/// Where the main branch and the pull requests are: `--repo`, the
/// checkout's `origin`, or the repository `gh` and a runner know.
fn repository(request: &Request, root: &Path) -> Result<String> {
    if let Some(repo) = &request.repo {
        return Ok(repo.clone());
    }
    if root.join(".git").exists()
        && let Ok(url) = git(root, &["remote", "get-url", "origin"])
        && !url.is_empty()
    {
        return Ok(url);
    }
    crate::runs::gh(&["api", "repos/{owner}/{repo}", "--jq", ".clone_url"])
        .map(|url| url.trim().to_owned())
        .map_err(|error| {
            format!(
                "which repository the main branch is of is not known here (no `.git` with an \
                 `origin`, and `gh` could not say: {error}). Give `--repo URL`"
            )
        })
}

/// `cargo xtask size --stack …`
pub(crate) fn run(arguments: &[String]) -> Result<()> {
    let request = Request::parse(arguments)?;
    let target = match &request.target {
        Some(target) => target.clone(),
        None => host_target()?,
    };
    let root = workspace::root();
    let own = request
        .entries
        .iter()
        .any(|entry| entry == ".")
        .then(|| own_commit(&root))
        .transpose()?;
    let layers = request.layers(own.as_deref());
    let url = repository(&request, &root)?;
    let base = workspace::metadata(&root)?
        .target_directory
        .join("size-stack");
    let places = Places {
        tree: base.join("tree"),
        // The checkout's own commit is in no other repository.
        source: if own.is_some() {
            root.to_string_lossy().into_owned()
        } else {
            url.clone()
        },
        remote: url,
    };
    let build = base.join("target");
    let mut measure = |tree: &Path| -> Result<u64> { measured(tree, &build, &target) };
    let stacked = stack(&places, &layers, &mut measure);
    let removed = combine::remove_tree(&places.tree);
    let stacked = stacked?;
    removed?;

    let limit = budget(&target);
    let table = table(&stacked.rows, limit);
    let head = format!(
        "{target}, `{}` profile, each tree built with its own `Cargo.toml`; the budget is {:.0} \
         MiB. `main` is GitHub's at this moment.",
        shipped::PROFILE,
        mebibytes(limit)
    );
    println!("\n{head}\n\n{table}");
    if !target.contains("windows") && own.is_none() {
        println!(
            "Windows' sizes come from a Windows runner: gh workflow run try --ref BRANCH -f \
             os=windows -f command=\"size --stack {}\"",
            request.entries.join(" ")
        );
    }
    steps::append_job_summary(&format!(
        "### The binary once these have merged\n\n{head}\n\n{table}\n"
    ));
    if let Some(stopped) = stacked.stopped {
        steps::append_job_summary(&format!("**Stopped:** {stopped}\n\n"));
        return Err(format!("the stack stopped: {stopped}"));
    }
    let over: Vec<&str> = stacked
        .rows
        .iter()
        .filter(|row| row.bytes > limit)
        .map(|row| row.what.as_str())
        .collect();
    if request.check && !over.is_empty() {
        return Err(format!("over the budget after: {}", over.join(", ")));
    }
    Ok(())
}

/// The checkout's own commit, for an entry `.`.
fn own_commit(root: &Path) -> Result<String> {
    if !root.join(".git").exists() {
        return Err(
            "`.` is this checkout's own commit, and this tree has no .git: run it in a git \
             checkout, or name the pushed branch"
                .to_owned(),
        );
    }
    if !git(root, &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        println!("note: uncommitted changes are not in the stack: commit them first");
    }
    git(root, &["rev-parse", "HEAD"])
}

/// The shipped binary's size, of the tree at `tree` built in `build` for
/// `target`.
fn measured(tree: &Path, build: &Path, target: &str) -> Result<u64> {
    let head = git(tree, &["log", "-1", "--format=%h %s"])?;
    println!("\n== {head} ==");
    shipped::build_with(&shipped::Options {
        profile: shipped::PROFILE,
        target: Some(target),
        tree: Some(tree),
        target_dir: Some(build),
        variables: &[],
        features: &[],
    })?;
    let binary: PathBuf = crate::nonblocking::binary_in(build, target, shipped::PROFILE);
    let bytes = std::fs::metadata(&binary)
        .map_err(|error| format!("could not read {}: {error}", binary.display()))?
        .len();
    println!("{bytes} bytes ({:.2} MiB)", mebibytes(bytes));
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn row(what: &str, behind: Option<u64>, bytes: u64) -> Row {
        Row {
            what: what.to_owned(),
            commit: "1a2b3c4d".to_owned(),
            behind,
            bytes,
        }
    }

    #[test]
    fn a_stack_is_read_in_the_order_given_and_what_it_cannot_measure_is_refused() {
        let request = Request::parse(&strings(&[
            "--stack",
            "#41",
            "my-branch",
            "7",
            ".",
            "--target",
            "t",
            "--check",
        ]))
        .unwrap();
        let layers = request.layers(Some("abc"));
        let named: Vec<(&str, Option<&str>)> = layers
            .iter()
            .map(|layer| (layer.label.as_str(), layer.fetch.as_deref()))
            .collect();
        assert_eq!(
            named,
            [
                ("#41", Some("refs/pull/41/head")),
                ("my-branch", Some("refs/heads/my-branch")),
                ("#7", Some("refs/pull/7/head")),
                ("this checkout's commit", None),
            ]
        );
        assert_eq!(layers[3].head, "abc");
        assert!(request.check);
        for (words, said) in [
            (&["--stack"][..], "name what is to merge"),
            (&["--stack", "41", "#41"], "given twice"),
            (&["--stack", "41", "--at", "x"], "`--at` does not go"),
            (
                &["--stack", "41", "--profile", "release"],
                "`--profile` does not go",
            ),
            (
                &["--stack", "41", "--against-main"],
                "`--against-main` does not go",
            ),
            (
                &["--stack", "a..b"],
                "is not a pull request's number, a branch",
            ),
            (
                &["--stack", "a b"],
                "is not a pull request's number, a branch",
            ),
            (
                &["--stack", "x:refs/heads/main"],
                "is not a pull request's number, a branch",
            ),
            (
                &["--stack", "41", "--target", "--check"],
                "needs a target triple",
            ),
        ] {
            let error = Request::parse(&strings(words)).unwrap_err();
            assert!(error.contains(said), "{words:?}: {error}");
        }
    }

    #[test]
    fn a_runner_takes_only_what_github_has_and_its_own_system() {
        let check = |words: &[&str], linux| {
            Request::parse(&strings(words))
                .unwrap()
                .check_on_a_runner(linux)
        };
        assert_eq!(check(&["--stack", "41", "b"], false), Ok(()));
        assert!(
            check(&["--stack", "."], true)
                .unwrap_err()
                .contains("name the pushed branch")
        );
        let windows = ["--stack", "41", "--target", "x86_64-pc-windows-msvc"];
        assert_eq!(check(&windows, false), Ok(()));
        assert!(check(&windows, true).is_err());
    }

    #[test]
    fn each_row_is_its_change_from_the_one_above_and_the_room_it_leaves() {
        const MIB: u64 = 1024 * 1024;
        let text = table(
            &[
                row("`main`", None, 19 * MIB),
                row("+ #41", Some(0), 19 * MIB + 524_288),
                row("+ #42", Some(3), 21 * MIB),
                row("+ b", Some(1), 18 * MIB),
            ],
            20 * MIB,
        );
        assert_eq!(
            text,
            "| After | Commit | Its base | Bytes | MiB | Change | Room |
|---|---|---|---:|---:|---:|---:|
| `main` | `1a2b3c4d` | - | 19922944 | 19.00 | - | 1.00 MiB |
| + #41 | `1a2b3c4d` | current main | 20447232 | 19.50 | +524288 | 0.50 MiB |
| + #42 | `1a2b3c4d` | 3 commits behind main | 22020096 | 21.00 | +1572864 | **1.00 MiB over** |
| + b | `1a2b3c4d` | 1 commit behind main | 18874368 | 18.00 | -3145728 | 2.00 MiB |
"
        );
    }

    /// A repository standing for GitHub's: a main branch that has moved on,
    /// two pull requests from its first commit that change different files,
    /// and one that conflicts with the first.
    struct Remote(PathBuf);

    impl Remote {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("xtask-size-stack-{label}-{}", std::process::id()));
            combine::remove_tree(&root).unwrap();
            let remote = Self(root);
            std::fs::create_dir_all(remote.at()).unwrap();
            remote.git(&["init", "--quiet", "--initial-branch=main", "."]);
            remote.commit("size", "100");
            remote.commit("a", "1");
            for (number, file, text) in [(1, "a", "22"), (2, "b", "333"), (3, "a", "4444")] {
                remote.git(&["checkout", "--quiet", "-B", "work", "main"]);
                remote.commit(file, text);
                remote.git(&["update-ref", &format!("refs/pull/{number}/head"), "HEAD"]);
            }
            remote.git(&["checkout", "--quiet", "main"]);
            remote.commit("c", "main moved");
            remote
        }

        fn at(&self) -> PathBuf {
            self.0.join("remote")
        }

        fn git(&self, arguments: &[&str]) -> String {
            git(&self.at(), arguments).unwrap()
        }

        fn commit(&self, file: &str, text: &str) {
            std::fs::write(self.at().join(file), text).unwrap();
            self.git(&["add", "--all"]);
            self.git(&["commit", "--quiet", "--message", file]);
        }

        /// The stack of `entries`, a tree's size the bytes of its files, and
        /// the files each measurement saw.
        fn stack(&self, entries: &[&str]) -> (Stacked, Vec<Vec<String>>) {
            let mut words = strings(&["--stack"]);
            words.extend(strings(entries));
            let remote = self.at().to_string_lossy().into_owned();
            let places = Places {
                tree: self.0.join("stack").join("tree"),
                source: remote.clone(),
                remote,
            };
            let mut trees = Vec::new();
            let stacked = stack(
                &places,
                &Request::parse(&words).unwrap().layers(None),
                &mut |tree| {
                    let mut bytes = 0;
                    let mut files = Vec::new();
                    for name in ["a", "b", "c", "size"] {
                        if let Ok(text) = std::fs::read_to_string(tree.join(name)) {
                            bytes += u64::try_from(text.len()).unwrap();
                            files.push(format!("{name}={text}"));
                        }
                    }
                    trees.push(files);
                    Ok(bytes)
                },
            )
            .unwrap();
            (stacked, trees)
        }
    }

    impl Drop for Remote {
        fn drop(&mut self) {
            let _ = combine::remove_tree(&self.0);
        }
    }

    #[test]
    #[cfg_attr(
        windows,
        ignore = "starts git some hundred times, seconds on a Windows runner, for a tool run locally or by hand: the nightly runs it on Windows"
    )]
    fn sys_a_stack_measures_main_and_each_entry_on_top_of_the_last() {
        let remote = Remote::new("order");
        let (stacked, trees) = remote.stack(&["1", "2"]);
        assert_eq!(stacked.stopped, None);
        // Main as the remote has it now, not as the pull requests left it.
        assert_eq!(
            trees,
            [
                vec!["a=1", "c=main moved", "size=100"],
                vec!["a=22", "c=main moved", "size=100"],
                vec!["a=22", "b=333", "c=main moved", "size=100"],
            ]
        );
        let bytes: Vec<u64> = stacked.rows.iter().map(|row| row.bytes).collect();
        assert_eq!(bytes, [14, 15, 18]);
        let what: Vec<(&str, Option<u64>)> = stacked
            .rows
            .iter()
            .map(|row| (row.what.as_str(), row.behind))
            .collect();
        assert_eq!(
            what,
            [("`main`", None), ("+ #1", Some(1)), ("+ #2", Some(1))]
        );
        // Each row names its own commit.
        assert_eq!(
            stacked.rows[0].commit,
            remote.git(&["rev-parse", "--short=8", "main"])
        );
        assert_eq!(
            stacked.rows[2].commit,
            remote.git(&["rev-parse", "--short=8", "refs/pull/2/head"])
        );

        // One that does not apply stops it, named with its files, and the
        // rows before it are kept.
        let (stacked, _) = remote.stack(&["1", "3", "2"]);
        assert_eq!(stacked.rows.len(), 2);
        let stopped = stacked.stopped.unwrap();
        assert!(
            stopped.starts_with("#3 does not apply on what is above it")
                && stopped.ends_with(" in a"),
            "{stopped}"
        );

        // One built on another in the stack adds its own change alone, though
        // the other changes one line twice.
        remote.git(&["checkout", "--quiet", "-B", "work", "main"]);
        remote.commit("a", "first");
        remote.commit("a", "second!");
        remote.git(&["update-ref", "refs/pull/5/head", "HEAD"]);
        remote.commit("b", "its own");
        remote.git(&["update-ref", "refs/pull/6/head", "HEAD"]);
        remote.git(&["checkout", "--quiet", "main"]);
        let (stacked, trees) = remote.stack(&["5", "6"]);
        assert_eq!(stacked.stopped, None);
        assert_eq!(stacked.rows.len(), 3);
        assert_eq!(
            trees[2],
            ["a=second!", "b=its own", "c=main moved", "size=100"]
        );

        // One that has merged, its commits written again as a rebase merge
        // writes them, and the main branch gone on from there on the same
        // line: it is said, and is neither a row nor a conflict.
        remote.git(&["cherry-pick", "refs/pull/1/head"]);
        assert_ne!(
            remote.git(&["rev-parse", "main"]),
            remote.git(&["rev-parse", "refs/pull/1/head"])
        );
        remote.commit("a", "and on");
        let (stacked, _) = remote.stack(&["1"]);
        assert_eq!(stacked.rows.len(), 1);
        assert!(stacked.stopped.unwrap().contains("has it merged?"));

        // A git that fails half way keeps the rows it had.
        let (stacked, _) = {
            remote.git(&["update-ref", "refs/pull/7/head", "main^{tree}"]);
            remote.stack(&["2", "7"])
        };
        assert_eq!(stacked.rows.len(), 2);
        assert!(stacked.stopped.unwrap().contains("#7 was not put on"));
    }
}
