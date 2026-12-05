# The thirteenth tooling step, part B: a start-up A/B on one runner

Item 2 of the step. One sentence a line.

## What was built

- `cargo xtask startup --profile PROFILE --base DIR [--label NAME] [--rounds N] [--runs N]` builds both trees' `cineris` in the profile, the same way, and measures every row of `startup` on each in turn, round by round, the base first in odd rounds and the head first in even ones, in `xtask/src/startup/ab.rs`.
- Each side's binary is copied to a folder of the command's own as soon as it is built, so that the other tree's build, should the two share a build directory, changes nothing measured.
- A row's figure for a side in a round is the median of its runs; the report gives each row's median over the rounds for each side, the least and the most, and the difference, in `perf-ab`'s form, and keeps the results where `perf-ab` keeps its own, so `try-result` prints them.
- `perf-ab`'s report and record now say what was measured when it is not a crate's `perf_` tests (`subject`), and its printing, summary and keeping are one function both commands call (`perf_ab::report_and_keep`).
- `try -f command=startup -f profile=dist -f against=REF` is `startup --profile dist --base ../ab-base --label REF`: `count` is each row's runs in a round, as it is for `startup` alone, and `startup --rounds N` the rounds; `--check`, `--budget`, `--workspace`, `--load` and `--cores` are refused with it, and `--rounds` without `against`.

## Outside the tooling, by the maintainers' agreement

- `perf_start_to_first_frame_under_both_names` (`crates/cineris-cli/tests/system/tui.rs`) reports each name's median with `cineris_testkit::numbers::report` (`first_frame.cineris`, `first_frame.cin`), so that `perf -p cineris-cli perf_start_to_first_frame_under_both_names` with `against` compares the two trees' first frames on one runner. It is a product crate's test, changed by the maintainers' agreement (`answered.md`); the test measures what it did, and prints its own line as before. A comparison needs the line on both sides, so it compares from the first ref that carries this change.

## The review

An independent reviewer read the whole diff before the first push. What it found, and what was done:

- **The A/B's own wiring had no test:** which binary each side measures, which tree each side is built from, and where each copy is kept could each be swapped with no test failing. The building and measuring are now given to `compare` as functions, and a test builds both sides to one path, as two trees sharing a build folder would, and holds each side to its own tree's figures; a break of each of the three is caught.
- **A base that is this tree spelled another way** (another case on Windows, a link on Linux) passed as another tree, and every row would read "within noise". It is now refused by `workspace::same_tree` and by the two folders' canonical paths, tested with a link and a `..`.
- **A run that ended before its request** (a base too old for an option a row gives it, a crash) left the A/B waiting for a connection until the job's limit. A thread now waits for the process and, when it ends first, ends the wait, so the A/B fails at once and says how the run ended; the thread is started before the clock, so nothing of it is measured. Tested with a process that ends at once.
- **`try-result` pointed a start-up A/B to the `perf_` tests' tables in the log,** which it has none of: the pointer is now only for a `perf_` A/B, tested both ways.
- **A refusal test could pass for the wrong reason:** the tests of `--check`, `--budget` and `--workspace` with `--base` named a base that was no checkout, so the base's own refusal would have stood in for a missing one. They name this tree now, which is refused only after the options.
- **The docs:** the `against` input's row, the workflow's description of it, and a note that the A/B builds both trees as the shipped build is built, with this tree's toolchain, where a plain `startup --profile release` builds with `cargo build`.
- **Left as they are, said here:** a build target set in the environment or a tree's cargo configuration (`CARGO_BUILD_TARGET`, `build.target`) puts the binary where neither `startup` nor its A/B looks, so an older binary left in the profile's folder would be measured (both read the profile's folder, as `startup` always has; the runners set no target); and the base is built with this tree's toolchain, as `perf-ab` and `ab` build theirs.

## The second review, of the fixes

- **A connection left waiting by an earlier run was taken as the next run's** (a run that connected and died before its connection was marked taken, or a client that tried again on a new connection): the next run would be timed at nothing, or fail. Every connection waiting is now taken and dropped before a run starts, outside the clock; tested with a connection left waiting, its request sent, before two runs of a helper process that sends its own.
- **Waits with no limit were left:** a run that never connected and never ended, and the wait for a run's end after a failed read. A run not ended 60 s after it started is now stopped, and the A/B fails saying so; the test above holds its runs to 5 s, so a run that took the wrong connection fails in seconds.
- **The waiter had no break:** one now removes its connection, and the test of a run that ends early catches it (by its time limit, which is what the waiter prevents).
- Nothing measured is added: the thread is started before the clock, and inside the measured time there is one send on a channel.

## Measured

`try -f command=startup -f profile=dist -f against=main`, at 8b5e692, whose `cineris` differs from main's in nothing (the branch changes `xtask` and a test): five rounds of 30 runs a row.

| Runner | Run | Job | Rows | Spread of a side's rounds |
|---|---|---:|---|---|
| Windows | 47498576395 | 14 min | 8 of 8 within noise, the largest difference +0.86 ms (+3.8%) | about 1 to 2 ms of 6 to 25 ms |
| Linux | 47498579140 | 6 min | 8 of 8 within noise, the largest difference +0.29 ms (+4.6%) | about 0.05 to 0.9 ms of 1 to 9 ms |

- **Two identical binaries read as identical,** on both systems: the check that an A/B does not invent a change.
- **What it saves:** a change's start-up against main's, on one runner, in one run of 14 minutes on Windows. Before, it was two `startup` runs on two runners, which differ in speed by up to a factor of two on Windows (`AGENTS.md`), so a change of a few percent could not be told from the runners at all.
