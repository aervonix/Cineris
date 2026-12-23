# The fourteenth tooling step, pull request 1: Windows' budgets and the size after a red run

Windows' tier budgets were past their failure line on `main` itself, so almost every pull request failed on time it had not added, was merged past the check, and had no size: `pr-size` waited on jobs that had failed.

## What was built

- **Windows' tier 2 has 60 s and tier 3 has 110 s until step 33** (`Tier::budget`, `xtask/src/tiers.rs`), by the owner's decision ([answered.md](../answered.md)). Three open items covered it and would have contradicted each other: one is left, [the-windows-integration-tier-is-over-its-budget-on-main](../../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md), step 33's, widened to tier 3, with the runs, what must come back, where the time goes and the levers tried. `windows-tier-2-at-its-budget` and `main-windows-tiers-over-budget-on-slow-runners` are settled, and the records that linked them lead to it.
- **`pr-size` runs when a tier's time is the only thing that failed** ([testing-and-ci.md](../../../testing-and-ci.md), "Each pull request's binary size"):
  - The tier check says of its own failure whether it is the time alone (`tiers::Refused::only_time`): only of a report it read whole, with tests of each tier it judges and none that failed. A missing report, a start probe that failed or was too small, a tier with no test are failures of another kind.
  - `cargo xtask ci test` turns that and the names of the failed steps into one word, `passed`, `only-time` or `failed` (`xtask/src/ci_verdict.rs`), and writes it as its step's output, `failed` before anything runs and the verdict at the end.
  - Each test job hands the word on in its last step, once its report is kept, under a name of its own (`linux`; `tiers` and `system` for the two parts of Windows' tests).
  - `pr-size`'s condition takes a red test job only with `only-time`, and needs lint and the Windows build to have passed. Its summary says which jobs' time had failed.
- **Nothing else changed:** a tier past its line still fails its job, the jobs and the required checks are the same six, `pr-size`'s verdict is what it was, and `ts-client` still waits for all six to pass.

## What holds it

The tests read `ci.yml` itself: `ci_verdict::tests` evaluates the job's condition with a small reader of GitHub's expressions, for each way the required jobs can end, and checks that each test job hands its verdict on from its last step. The breaks are in `mutations/tooling-14.breaks`.

## The independent review

Round 1 read the whole diff before the first push. It found no way for the size to be measured on a tree that does not build or whose tests failed. What it confirmed, and what was done:

| Finding | Done |
|---|---|
| Windows' red job counted when both parts said `passed` and neither said `only-time`: a step after the tests had failed, and the size ran on a reason nobody had stated | The condition asks for one part that said `only-time`; a job hands `passed` on only when nothing in it failed. A test for each, and the break `size-job-runs-when-no-part-of-windows-said-time` |
| Nothing tested that the verdict is written: without it the size would never run after a tier's time, silently | The steps are run through `ci_verdict::run`, tested to say `failed` while they run and the verdict after, with a break for each; and the note of the tier check comes with the steps it is of, so that the two cannot be of different runs |
| The evidence left out a sixth run of `main` at the same commit (48646292628: 31.3, 72.1 and 113.9 s) | It is in the open item |
| Windows' tier 1 is now the closest to its failure line (33.7 s of 37.5 at worst) | Said in the open item; the budget is the owner's to change |
| `ts-client`'s comment still said that `pr-size` waits for a pass | Corrected |
| The one open item had lost some of what step 33 needs from the two it replaced, and what became of the job's five-minute limit | Added |
| "A tier that ran no test" skips the size on Windows alone: on Linux such a job passes, as it did before | The page said Windows' tiers, and the third pull request then made the Linux job fail as Windows' do ([its record](pr3-empty-tier.md)) |
| Round 2: a break named a test that passes with the break made, and the open item gave a session's open two costs without dating the older | The break names the test that catches it, and the older figure is dated |
| The size job's `needs` was not held by a test, and Windows' tier 3 budget had no break | Both added |
