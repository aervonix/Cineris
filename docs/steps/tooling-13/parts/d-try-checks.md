# The thirteenth tooling step, part D: what `try` checks before it sends a run

Item 4 of the step. One sentence a line.

## What was built

- `try --dry-run` and `try --dispatch` refuse a crate named with `-p` for `test`, `stress` or `perf` that is not one of the workspace's, and list the workspace's crates; cargo would stop on it only after the runner's set-up.
- They refuse a name given to `perf -p CRATE` that no `fn perf_…` of the crates named could match, and list the crate's perf tests; nextest would find no test to run only after a release build.
- A perf name is read as nextest reads its filter: a part of the test's name, which is its modules from the test binary's root and its function's name. The words of the test's file path count as modules, without the target's folder and binary name (`src`, `tests/it`, `src/bin/NAME`) and without a `lib`, `main` or `mod` file's own name. A file that a `#[path = "…"] mod NAME;` includes is the module NAME.
- An option's value (`--test-threads 1`, `--partition count:1/2`, `--skip X`) is no name. A flag (`--no-capture`, `--exact`) takes none. The words after `--` are names as well. A run with a filter expression (`-E`, `--filter-expr`, `--filterset`) leaves its names to nextest, which reads the two together.
- `mutate --changed REF`, on a dry run and in the job, takes a commit (7 to 40 hexadecimal digits), `HEAD`, `origin/…` or `refs/…`, each with a `~N` after it. It refuses a bare branch name such as `main`, which a runner's checkout keeps only as `origin/main`, and names `origin/main`, `refs/tags/…` and the dispatch's form.
- On a dispatch, `--changed REF` is resolved on GitHub, which knows `main` and not `origin/main`. Its `HEAD` is the default branch's, not the dispatched branch's. So a dispatch refuses `origin/…`, naming the branch, and refuses `HEAD~N`, naming `BRANCH~N`.
- A run with no `--os` goes to both systems (the workflow's default), and the dry run and the dispatch say so: "os: not given, so both, a job on Linux and one on Windows".

## Measured

- **A refused perf name** (`try --dry-run --os linux --command "perf -p cineris-index perf_nope"`): refused in 0.16 s on the reference machine, with the crate's perf tests listed.
- **What it spares:** on a runner, the same mistake fails only after the job's set-up. That was 33 s on a Windows job of run 47505716586: checkout 11 s, toolchain 8 s, rust-cache 9 s, nextest 3 s, before the command's own build. Add the time the run sat queued, and, for `perf`, the release build of the crate's tests. That build's time was not measured here.
- **A crate that isn't the workspace's, and a bare `--changed main` on a dry run:** both are refused at once, before anything is sent.

## The review

An independent reviewer read the change twice, and showed each finding with a probe test or a dry run. What it found, and what was done:

- **Round 1: `try --dispatch B --command "mutate … --changed main"` was refused, though the dispatch resolves `main` on GitHub.** The advice it gave, `origin/main`, is a ref GitHub refuses. The runner's check now runs only where nothing resolves the ref first; a dispatch refuses `origin/…` and names the branch. Tested with `main`, `main~1` and `refs/heads/main` dispatched.
- **Round 1: `perf -p CRATE -E EXPR` read EXPR as a test name and refused it.** A filter expression now leaves the names to nextest, and an option's value is no name. Tested.
- **Round 1: a perf name that matched only a folder of the test's file (`tests`, `it`) passed, though nextest matches its modules alone.** The path words are now the test's modules. Tested for every target layout of the workspace.
- **Round 1: two doc comments sat above the wrong items.** Moved.
- **Round 2: on a dispatch, `--changed HEAD~3` meant main's HEAD~3, because GitHub resolves `HEAD` to the default branch.** A dispatch now refuses it and names `BRANCH~3`. Tested.
- **Round 2: a flag (`--no-capture`), or `--`, hid the name after it from the check.** Only the options that take a value now hide one, and the words after `--` are checked. Tested.
- **Round 2: the dry run told a user to write `origin/main`, the one form a dispatch refuses.** Its refusal now says a dispatch takes `main` as it is. Tested.
- **Round 2: a file that a `#[path]` module includes (`examples/editor-demo/app.rs` as `demo` in `cineris-tui`'s tests) was named by its file.** It is named by its module now. Tested.
- **Round 2: some forms of the filter-expression skip were untested.** Cases added.
- Breaks for each, in `mutations/tooling-13.breaks`: all caught.
