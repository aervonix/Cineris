# Answered in the fourteenth tooling step, on 2026-12-23

This step is not a numbered step of the build plan. Three things made the last round of merges slow: Windows' tier budgets were red on `main`, so that almost every pull request failed on time alone and its size was never measured; size problems showed only as a pull request was about to merge; and the final run before a merge took 33 to 48 minutes, again each time `main` moved. The step removes them, in three pull requests, each with a record of its own in [parts/](parts/).

## The owner's decision

- **Windows' tier 2 and tier 3 budgets are raised until step 33** (2026-12-23): tier 2 from 40 to 60 s, which fails at 90 s, and tier 3 from 90 to 110 s, which fails at 165 s. Windows' tier 1 stays at 25 s, Linux's budgets at 20, 40 and 60 s, and the failure line at one and a half times the budget. It is temporary: step 33 makes the tests' work cheaper and brings both back to 40 and 90 s. The open item [the-windows-integration-tier-is-over-its-budget-on-main](../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md) holds that, with the runs of `main` the decision was made on. It answers the question of the item `windows-tier-2-at-its-budget`, which is settled; `main-windows-tiers-over-budget-on-slow-runners` is settled too, its measurements and levers folded into the one item.

## The maintainers' answers

- **What may change in `ci.yml`.** New outputs, a job's condition and steps inside existing jobs. No job is added, removed or renamed, and the six required checks keep their names and what they pass and fail on.
- **The size job after a red run.** It runs when the only thing that failed is a tier's time, and after no other failure; `ts-client` stays as it is.
- **What a final run leaves out.** Documentation is told by its place and not by `.md`; a change to the workflows, the actions or the rule's own files is a full run; `xtask` does not count as a reader of documentation; a dispatched run is narrow unless `--full` is given, and an A/B is reused only when `--reuse` names it. The first line always says which of the three a run was. The Linux 22.04 tests are never narrowed.
- **Linux 22.04's time in a final run** is reported beside its budgets and not judged: a final run asks whether the tests pass on that kernel. `test-linux`, its budgets and the failure line stay as they are.
- **A `try` run on Windows writes its output to a file,** and a log that is not live is a fair price for a job that ends when its command does. What a run leaves behind is named and never ended in silence.
- **The Linux test job keeps the main branch's build** as Windows' does, saved by `main` alone: added to the step when a pull request that changed `Cargo.lock` was stopped at its five minutes twice.

## The close (2026-12-25)

| Part | Merged in | Its record |
|---|---|---|
| Windows' budgets, and the size after a failure on time alone | #187 | [pr1-budgets-and-size.md](parts/pr1-budgets-and-size.md) |
| The Linux build cache | #189 | [linux-build-cache.md](parts/linux-build-cache.md) |
| A lighter final run, 22.04's time, and a Windows run that ends | #191 | [pr2-a-lighter-final.md](parts/pr2-a-lighter-final.md) |
| The size outlook, known failures named, and a Linux tier that ran no test | #192 | [pr3-size-outlook.md](parts/pr3-size-outlook.md), [pr3-known-failures.md](parts/pr3-known-failures.md), [pr3-empty-tier.md](parts/pr3-empty-tier.md) |

Each was read by an independent reviewer, and the changes since were read again; each finding was fixed with a test, or is said in the record to be left. The CI times are in [ci.md](ci.md).

**Left open:** what leaves a `git` running on Windows ([a-test-leaves-a-git-behind-on-windows](../../outstanding/a-test-leaves-a-git-behind-on-windows.md)); Windows' tier budgets, until step 33 ([the-windows-integration-tier-is-over-its-budget-on-main](../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md)); and what remains of the build cache after a new lockfile ([rust-cache-drops-third-party-crates-a-week-old-on-a-new-lockfile](../../outstanding/rust-cache-drops-third-party-crates-a-week-old-on-a-new-lockfile.md)). `a-size-build-without-a-feature`, `windows-tier-2-at-its-budget` and `main-windows-tiers-over-budget-on-slow-runners` are settled.
