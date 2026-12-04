# Answered in the thirteenth tooling step, on 2026-12-04

This step is not a numbered step of the build plan. CI verification sets the pace of every pull request, and the step builds the tools that cut that time, in the maintainers' order of priority, as small pull requests. Each pull request has a record of its own in [parts/](parts/).

## The maintainers' answers

- **The order.** A `mutate` run shared out among runners first; then a start-up A/B on one runner; then reading runs without a local machine; then `try`'s checks of what it is sent; then scratch tests on runners. Each is a pull request of its own, merged as it is ready.
- **What may change.** `try.yml` and the nightly may change; `ci.yml`'s required jobs, the tier budgets and what the blocking jobs run do not. `try` stays `workflow_dispatch` only, and the rule that a pull request's workflow may not download another run's artifacts stays.
- **The first frame's A/B.** `perf_start_to_first_frame_under_both_names` (`crates/cineris-cli/tests/system/tui.rs`) is to report its two medians with `cineris_testkit::numbers::report`, so that `perf -p cineris-cli` with `against` compares it on one runner: a change to a product crate's test, outside this step's tooling, made by the maintainers' agreement with part B.
- **`try`'s inputs in use.** Other sessions use `try` while this step builds it: every input and command form they use keeps working, and a new input is told to the maintainers before it is added.

## Where the step stands (2026-12-04, paused)

- **Part A, a `mutate` run shared out** ([parts/a-sharded-mutate.md](parts/a-sharded-mutate.md)): built, reviewed once in full and fixed, with a second review of the fixes under way when the step paused. Its lints and the tests of `mutate`, `try` and `try-result` pass on Linux. Left: the second review's findings, `cargo xtask ci`, the runs on the runners (below), and the pull request.
- **The runs on the runners, to do next:** `mutate step-12-fixes step-13a` on Linux unshared and with `shards=5`, compared break by break and by wall time; and the same with `os=windows`, `shards=2`.
- **Part B, a start-up A/B on one runner:** a draft of `startup --base DIR` is on the branch `worktree-step-tooling-13-startup-ab`, not yet wired in. `perf_start_to_first_frame_under_both_names` prints its own line and no `numbers::report` figure, so `perf -p cineris-cli … -f against=REF` does not compare it yet: two lines in that test would, and that is a change to a product crate's test, for the maintainers to answer.
- **Then, in order:** reading runs without a local machine (`ci-times --ab` of a `try --final` run, `try-result --output`, `--grep` and `ci-log` on successful runs, `ci-times --sizes`); `try`'s checks of what it is sent; scratch tests on runners; then, as time allows, needs a break or a test cannot meet here, what `size` measured, and the scratch branch and worktree commands.
