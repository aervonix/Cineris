# The thirteenth tooling step, part E: a scratch test on the runners

Item 5 of the step. One sentence a line.

## What was built

- `cargo xtask try --scratch CRATE FILE` is the command `scratch-test CRATE FILE`, and `--command "scratch-test CRATE FILE [--ignored|--include-ignored] [--no-capture]"` says the same; `--ignored` as a flag of `try` goes only with `--scratch`.
- A dry run and a dispatch read FILE locally, and refuse one that is empty or over 32,000 characters, naming its size and the limit: GitHub takes 65,535 characters of a dispatch's inputs in all, and Windows a variable of 32,767.
- The file is sent as `NAME.rs`, NAME made of its file's name as `scratch-test` makes a module's, and refused unless it is of `a-z`, `0-9` and `_` and starts with a letter.
- Its text goes, unencoded, in a new input of the `try` workflow, `scratch`, which reaches both run steps as the variable `TRY_SCRATCH`, through `env:` and never a script; the dry run says `NAME.rs, N characters, goes in the scratch input`, and the dispatch prints the input's size, not its text.
- In the job, `try` checks NAME again from the command, reads `TRY_SCRATCH`, refuses it empty (saying how a dispatch by hand gives it, and that an older commit's `try` does not know it), and writes it to `$RUNNER_TEMP/scratch/NAME.rs` and nowhere else.
- Without `against`, the job runs `scratch-test CRATE <that file> …`, with the `profile` input `release` or `dist` as `--cargo-profile`.
- With `against`, the file must be run with `--ignored`, and the job runs `perf-ab --base ../ab-base --label REF --cargo-profile P [--count N] -p CRATE --scratch <that file>`; `try-result` reads its record as it reads any performance A/B.
- `perf-ab --scratch FILE -p CRATE` (one crate, no names) syncs a copy of each tree under that tree's `target/perf-ab-scratch/tree`, with its build beside it, puts the file in each with `scratch-test`'s own code, builds both and runs the file's ignored tests in turn, and makes each copy like its tree again afterwards, pass or fail.
- A run of a scratch file's ignored tests fetches the corpus of real code first, and the workflow's corpus step runs for `scratch-test` as it does for `perf`.
- A dry run and a dispatch refuse a scratch test's crate that is not the workspace's.
- `cargo xtask rules` holds any workflow that reads `inputs.scratch` to no `pull_request` or `pull_request_target` trigger, no `secrets.`, every `github.token` in an expression that says `startsWith(inputs.command, 'size')`, and no `: write` in any job.

## Measured

- **A dry run** (`try --dry-run --os linux --scratch cineris-base FILE`, a file of 158 characters): 0.07 s on the reference machine, building nothing; with `--ignored --against main`, the same, and the command is `perf-ab … --scratch $RUNNER_TEMP/scratch/NAME.rs`.
- **What it spares:** a commit, a push and its removal for each throwaway test run on a runner; the run itself costs what `scratch-test` costs there, after the job's set-up.
- **The runners themselves** were not measured here: the first run on a runner is the one dispatched on the branch that adds this.

## The review

To be filled by the session.
