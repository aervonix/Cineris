# The thirteenth tooling step, part H: what `size` measured

Item 7 of the step: `cargo xtask size` says what it measured, and measures other feature sets. Once, a size measured on a copy of the tree whose base was far behind `main` misled the owner, and nothing in the output said so. One sentence a line.

## What was built

- `xtask/src/measured.rs` reads what a size was measured on, and every report of `size` (plain, `--check`, `--breakdown`, `--profile release`, `--at`) opens with it, on standard output and in the job's summary:
  - the commit's short hash and subject, from git in a git checkout, or of the commit `--at` names;
  - where git cannot read the checkout, a runner's `GITHUB_SHA`, said as "the run's commit, which may not be the one built" (`try`'s `commit` input builds another); where neither is there, "the commit is not known here: not a git checkout", or "… git could not read this checkout" when there is a `.git` git refused;
  - git is asked only when the tree has a `.git` of its own, so that a copy with none, inside some other repository, is not read as that repository;
  - uncommitted changes, when `git status --porcelain` lists any (run with `--no-optional-locks`, so that it writes nothing): the size is then not any commit's; a commit `--at` names has none;
  - the commits `origin/main` has that the commit lacks, and those it has that `origin/main` lacks, from `git rev-list --left-right --count`, or that the repository has no `origin/main`;
  - how long ago `origin/main` last moved here, from the newest entry of its own reflog (the entry's time, `%gd` with `--date=unix`), and nothing when it has none;
  - with `--base` (the pull-request size job, whose checkout is GitHub's merge and has no `origin/main`), "the pull request merged into its base <base>" in place of the comparison, which is not made, and never a warning;
  - the feature set, when it is not the shipped one.
- Nothing is fetched and nothing in the repository is written.
- A commit behind `origin/main`, or one not known, gets a warning on standard error, and a `::warning::` annotation on a runner (`GITHUB_ACTIONS` set): a size compared with main's, or with a budget set on main, may mislead; measure on top of current main.
- None of it changes the exit status: `--check` decides as before.
- `size --features LIST` and `--no-default-features` build `cineris-cli` with that feature set:
  - each name of the list is letters, digits and `_-/`, with no space and nothing that starts with `-`, and `--features` may be given more than once;
  - a name with no `/` must be one of `cineris-cli`'s own features, read from `cargo metadata` of the tree measured; a dependency's `crate/feature` is left to cargo;
  - the build, the count of crates (`cargo tree`) and the breakdown's second build all take the same arguments (`shipped::build_arguments` puts them after the shipped build's own);
  - each feature set is built in a build directory of its own, `size-features/<set>` under the build directory (`none`, `default+mcp`, `none+mcp+scripts`), or under the commit's own one with `--at`, so that it and the shipped build never rebuild each other; `--breakdown` builds under it.
- **`--check` and `--against-main` are refused with a feature set that is not the shipped one**, as they are with `--profile release`, and a plain run reports "not the shipped build: no budget", with the feature set beside the profile in the printed line and in the summary's table. This is how the existing code handles a profile that is not shipped, so the two agree.
- `size` decides what it builds and reads in one pure step, `SizeRequest::plan`: the tree, the build directory, the breakdown's directory, the feature arguments of every build and of `cargo tree`, the commit measured and the base. `size` only carries the plan out.
- `.github/actions/changes/action.yml` counts `xtask/src/measured.rs` among the files that can change the size job's report.
- `try`'s `size` command takes both flags: its word check already let `--features mcp,scripts` through, and its check of the command is `size`'s own parsing, so it refuses what `size` refuses before anything is built. No input of the `try` workflow changed.
- Tests:
  - `measured::tests`: the header's text for a commit behind main, one up to date, uncommitted changes, `GITHUB_SHA` only, a commit not known, no `origin/main` and a feature set; the age of a fetch in its units; the warning, given for a commit behind main or not known and for no other, and the annotation; and a real repository the test makes (a `main` of three commits, `origin/main` at its head, a branch from the first with one of its own), read behind and ahead, with a `FETCH_HEAD` whose age is counted to a time the test gives, up to date, with a change no commit holds, at a commit named, with no `origin/main`, and as a copy with no `.git`, with and without `GITHUB_SHA`. It starts git about thirty times, and is ignored on Windows and run by the nightly there, as the other tests that start git that often are.
  - `nonblocking::tests`: the feature flags read, alone, together, given twice and with `--breakdown`, `--profile release` and `--at`; the cargo arguments and the build folder of each; the refusals (no list, an option, an empty name, a space, a `;`, `--check` and `--against-main` with a feature set); the names checked against the package's; and the report of a feature set that is not shipped.
  - `try_run::tests`: a feature set reaches the command as given, and a bad name and `--check` with one are refused.

## Measured

**After the review's round 1** (`--at a121a16e`, then the branch with round 1's changes not yet committed):

```text
measured: commit a121a16e "Expect the tests' folder made absolute as the system makes it"
  6 commits behind origin/main, 0 commits ahead of it; origin/main here last moved 32 s ago
...
warning: the measured commit a121a16e is 6 commits behind origin/main: a size compared with main's, or with a budget set on main, may mislead. Measure on top of current main (fetch it, then rebase or merge)
```

```text
measured: commit 649b23f9 "Say what size measured, and let it measure other feature sets"
  with uncommitted changes: the size is not that commit's, nor any commit's
  0 commits behind origin/main, 1 commit ahead of it; origin/main here last moved 73 s ago
```

The copy's `origin/main` was written by the import of the bundle just before, hence its age. The pull request's line and the unreadable `.git` were not run on a real build; the tests hold their text.

**Before the review** (these say "the repository last fetched", from `FETCH_HEAD`, which round 1 replaced):

All on the reference machine, 2026-12-05, `cargo xtask size --profile release` (the host's gnu target), in a copy of the checkout whose `.git` was made from a bundle of the checkout's refs just before each run: that import is why the repository "last fetched" seconds before.

- **This branch, on current main** (`origin/main` at 630af5c5):

  ```text
  measured: commit 46456417 "Say what size measured, and let it measure other feature sets"
    0 commits behind origin/main, 1 commit ahead of it; the repository last fetched 20 s ago

  x86_64-unknown-linux-gnu, `release` profile (not the shipped build: no budget)
    binary   27376680 bytes (26.11 MiB)
    crates   164
  ```
- **An older commit, measured against the same main** (`--at a121a16e`); the warning is on standard error:

  ```text
  measured: commit a121a16e "Expect the tests' folder made absolute as the system makes it"
    6 commits behind origin/main, 0 commits ahead of it; the repository last fetched 31 s ago
  ...
  warning: the measured commit a121a16e is 6 commits behind origin/main: a size compared with main's, or with a budget set on main, may mislead. Measure on top of current main (fetch it, then rebase or merge)
  ```
- **The same branch before it was rebased,** when main had moved on by six commits since it was made: `6 commits behind origin/main, 1 commit ahead of it`, and the warning. That is the case this part is for: the branch had been made on main a few hours before.
- **A copy with no `.git`:**

  ```text
  measured: the commit is not known here: not a git checkout
    not compared with origin/main: there is no git to ask
  ...
  warning: the commit measured is not known (not a git checkout), and the tree may be far behind main: a size compared with main's, or with a budget set on main, may mislead. Measure in a git checkout on top of current main
  ```
- **Another feature set** (`--no-default-features --features mcp`, before the rebase), built in `size-features/none+mcp` beside the shipped build: 25,074,808 bytes and 158 crates, against 27,376,680 bytes and 164 crates with the default features; the script engine is about 2.3 MB of the `release` build here.

  ```text
    features: --no-default-features --features mcp (not the shipped feature set: no budget)

  x86_64-unknown-linux-gnu, `release` profile, `--no-default-features --features mcp` (not the shipped build: no budget)
  ```
- **On the runners** (2026-12-05, `try` with `-f os=both -f command="size --check --against-main"`, at the head that merged, run 47535191846): green on both systems and within the budgets (Linux 24,345,600 bytes, Windows 19,873,080 bytes), with no warning; the header said `origin/main` is not in the runner's checkout, whose fetch is one commit deep. A stale branch measured on a runner is therefore not warned of there; the maintainers chose to keep `try`'s shallow fetch.
- **The pull request's own size job** did not run on its pull request: it waits on the required jobs, and Windows' tier 2 was over its time on both runs (the open item [the-windows-integration-tier-is-over-its-budget-on-main.md](../../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md)). Its header with `--base` is held by the unit tests, the `sys_` test and the breaks; its first run on a pull request is the next one that changes the binary.
- **What it costs:** five or six short git commands before the report, none of which touches the network; not timed apart from the build.
- **The breaks of this part:** the 15 under `# Part H` in `mutations/tooling-13.breaks`, and `tooling-8/a-build-that-is-not-shipped-has-a-budget`, whose code this part changed, were each caught by the tests they name ("16 break(s): 16 did what the list expects, 0 flagged.", before the rebase onto part G, which changed none of their code).
- **`xtask`'s tests:** 1,073 after the rebase onto part G, every one passed; `mutate --check` finds that every one of the 6,082 breaks in `mutations/` applies.

## The review

An independent reviewer read the whole diff. Every finding is fixed with a test and a break under `# Part H` in `mutations/tooling-13.breaks`, and every break is caught.

**Round 1:**
1. The age came from `FETCH_HEAD`, which a fetch of any branch writes and which a linked worktree has of its own, so a stale `origin/main` could read "last fetched 0 s ago". It now comes from `origin/main`'s own reflog, shared by every worktree, as the entry's time (`%gd` with `--date=unix`; `%ct` would be the time of the commit it points at), worded "origin/main here last moved N ago", and nothing when there is no reflog (a clone writes none). The test clones a repository, fetches `origin/main` on a date long ago, then fetches another branch and finds the age unchanged, then fetches a move of `origin/main` and reads it, in a linked worktree too.
2. How `size` put its parts together was not tested: the commit `--at` names, the breakdown's features, the features of `cargo tree` and the feature set's folder could each be dropped with every test passing. They are decided in `SizeRequest::plan` now, tested for the shipped build, another feature set, another commit and both, and four breaks hold them.
3. `measured.rs` was not among the files that make a pull request run the size job. The `changes` action counts it now, and `testing-and-ci.md` says so.
4. A `.git` git could not read was said as "not a git checkout"; it is "git could not read this checkout" now, and is warned of as a commit not known. `GITHUB_SHA` is said as "the run's commit, which may not be the one built".
5. In the pull-request size job (`--base`), whose checkout is GitHub's merge with no `origin/main`, every report would have said `origin/main` is missing. With `--base` the line says "the pull request merged into its base", nothing is compared, and nothing is warned.

The ten breaks of round 1, with `size-unknown-not-warned` (whose code round 1 changed) and the two earlier feature breaks whose tests round 1 added to, were caught ("13 break(s): 13 did what the list expects, 0 flagged.").

**Round 2:**
1. With `--base`, a checkout git could not read, or one with no `.git`, still warned: the base was looked at only after git had answered. It is decided first now, so such a run says "the pull request merged into its base" and is never warned of; the test calls `gather` on a folder with no `.git` and on one with a `.git` git cannot read, each with a base, where round 1's test built the value by hand.
2. `testing-and-ci.md` named `%ct`, which is the commit's time; it names `git log -g -1 --date=unix --format=%gd refs/remotes/origin/main` now, and says that is the entry's time.
3. `size` still passed some of the plan's fields on by hand: the binary's path, built from the build directory, the stripping variables and what `gather` is told. They are the plan's now (`Plan::binary`, `Plan::build_variables`, `Plan::measured_inputs`), each tested, so a feature set's run cannot read the shipped build's binary.
4. `--at C --against-main --base X` said C was the pull request's merge. `--base` is refused with `--at`.

The six breaks of round 2, with `size-base-warned` (now held by the test that goes through `gather`), `size-base-compared-with-main` (whose code moved) and the two earlier breaks whose code round 2 touched, were caught ("10 break(s): 10 did what the list expects, 0 flagged.").
