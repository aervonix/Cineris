# Answered in the thirteenth tooling step, on 2026-12-04

This step is not a numbered step of the build plan. CI verification sets the pace of every pull request, and the step builds the tools that cut that time, in the maintainers' order of priority, as small pull requests. Each pull request has a record of its own in [parts/](parts/).

## The maintainers' answers

- **The order.** A `mutate` run shared out among runners first; then a start-up A/B on one runner; then reading runs without a local machine; then `try`'s checks of what it is sent; then scratch tests on runners. Each is a pull request of its own, merged as it is ready.
- **What may change.** `try.yml` and the nightly may change; `ci.yml`'s required jobs, the tier budgets and what the blocking jobs run do not. `try` stays `workflow_dispatch` only, and the rule that a pull request's workflow may not download another run's artifacts stays.
- **The first frame's A/B.** `perf_start_to_first_frame_under_both_names` (`crates/cineris-cli/tests/system/tui.rs`) is to report its two medians with `cineris_testkit::numbers::report`, so that `perf -p cineris-cli` with `against` compares it on one runner: a change to a product crate's test, outside this step's tooling, made by the maintainers' agreement with part B.
- **The scratch input's limit.** 32,000 characters, sent as they are: no compression, and the docs say so.
- **`landlock>=N` asked through `python3`.** Accepted, as a failure to ask is "not judged here", never "met"; the docs say `python3` must be present for that need to be judged.
- **Counting the tests that skip (part G).** Test code only; each skip's condition kept word for word, only the print and the `return` swapped; a skip changes no test's pass or fail, it is counted and printed only; a rule that a `sys_` test cannot skip by a bare `return` again; a pull request of its own, apart from part F. A record that means the whole test did not run, and `ci --tiers` counting skips (a `try` run of `test` is one), were accepted after the fact.
- **What `size` measured (part H).** A `try` run's checkout keeps its shallow fetch: a stale branch measured on a runner is said as not compared, not warned of.
- **Item 8 held.** The scratch branch and the list of working trees are designed, not built: an open item for a later tooling step.
- **`try`'s inputs in use.** Other sessions use `try` while this step builds it: every input and command form they use keeps working, and a new input is told to the maintainers before it is added.

## Where the step stands (2026-12-05, at its close)

- **Part A, a `mutate` run shared out** ([parts/a-sharded-mutate.md](parts/a-sharded-mutate.md)): merged.
- **Part B, a start-up A/B on one runner** ([parts/b-startup-ab.md](parts/b-startup-ab.md)): merged.
- **Part C, reading runs without a local machine** ([parts/c-reading-runs.md](parts/c-reading-runs.md)): merged.
- **Part D, what `try` checks before it sends a run** ([parts/d-try-checks.md](parts/d-try-checks.md)): merged.
- **Part E, a scratch test on the runners** ([parts/e-scratch-on-runners.md](parts/e-scratch-on-runners.md)): merged.
- **Part F, what a break needs** ([parts/f-needs.md](parts/f-needs.md)): its first half, `needs:` and the probes, merged. Counting the tests that skip at run time is part G.
- **Part G, counted skips** ([parts/g-counted-skips.md](parts/g-counted-skips.md)): merged. `mutate` reading the skip records is open: [mutate-does-not-read-the-skip-records.md](../../outstanding/mutate-does-not-read-the-skip-records.md).
- **Part H, what `size` measured** ([parts/h-size-says.md](parts/h-size-says.md)): merged.
- **Item 8, a scratch branch for a run and a list of the working trees:** designed, not built: [a-scratch-branch-for-a-run-and-a-list-of-the-working-trees.md](../../outstanding/a-scratch-branch-for-a-run-and-a-list-of-the-working-trees.md).

## The close (2026-12-05)

Every part was built by a session's agents, read by an independent reviewer in two rounds (the whole diff, then the changes since), fixed with a test and a caught break for each finding, run on the runners, and merged on the main branch as it stood, with `--rebase`: part A in #161, B in #163, C in #165, D in #167, E in #168, F in #169, G in #171 and H in #172. Each part's record says what was measured and what the review found. Two items are left open, named above; the rest of the step is done.
