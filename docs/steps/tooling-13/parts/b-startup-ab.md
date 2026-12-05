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
