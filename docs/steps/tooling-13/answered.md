# Answered in the thirteenth tooling step, on 2026-12-04

This step is not a numbered step of the build plan. CI verification sets the pace of every pull request, and the step builds the tools that cut that time, in the maintainers' order of priority, as small pull requests. Each pull request has a record of its own in [parts/](parts/).

## The maintainers' answers

- **The order.** A `mutate` run shared out among runners first; then a start-up A/B on one runner; then reading runs without a local machine; then `try`'s checks of what it is sent; then scratch tests on runners. Each is a pull request of its own, merged as it is ready.
- **What may change.** `try.yml` and the nightly may change; `ci.yml`'s required jobs, the tier budgets and what the blocking jobs run do not. `try` stays `workflow_dispatch` only, and the rule that a pull request's workflow may not download another run's artifacts stays.
- **The first frame's A/B.** `perf_start_to_first_frame_under_both_names` (`crates/cineris-cli/tests/system/tui.rs`) is to report its two medians with `cineris_testkit::numbers::report`, so that `perf -p cineris-cli` with `against` compares it on one runner: a change to a product crate's test, outside this step's tooling, made by the maintainers' agreement with part B.
- **`try`'s inputs in use.** Other sessions use `try` while this step builds it: every input and command form they use keeps working, and a new input is told to the maintainers before it is added.

## Where the step stands (2026-12-05)

- **Part A, a `mutate` run shared out** ([parts/a-sharded-mutate.md](parts/a-sharded-mutate.md)): merged.
- **Part B, a start-up A/B on one runner** ([parts/b-startup-ab.md](parts/b-startup-ab.md)): merged.
- **Part C, reading runs without a local machine** ([parts/c-reading-runs.md](parts/c-reading-runs.md)): merged.
- **Part D, what `try` checks before it sends a run** ([parts/d-try-checks.md](parts/d-try-checks.md)): merged.
- **Part E, a scratch test on the runners** ([parts/e-scratch-on-runners.md](parts/e-scratch-on-runners.md)): merged.
- **Part F, what a break needs** ([parts/f-needs.md](parts/f-needs.md)): its first half, `needs:` and the probes, merged. Counting the tests that skip at run time is part G.
- **Part G, counted skips** ([parts/g-counted-skips.md](parts/g-counted-skips.md)): built; its review and pull request are next. `mutate` reading the skip records is left to a follow-up.
- **Part H, what `size` measured** ([parts/h-size-says.md](parts/h-size-says.md)): built; its review and pull request are next.
- **Then, as time allows:** the scratch branch and worktree commands.
