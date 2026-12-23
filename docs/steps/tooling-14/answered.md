# Answered in the fourteenth tooling step, on 2026-12-23

This step is not a numbered step of the build plan. Three things made the last round of merges slow: Windows' tier budgets were red on `main`, so that almost every pull request failed on time alone and its size was never measured; size problems showed only as a pull request was about to merge; and the final run before a merge took 33 to 48 minutes, again each time `main` moved. The step removes them, in three pull requests, each with a record of its own in [parts/](parts/).

## The owner's decision

- **Windows' tier 2 and tier 3 budgets are raised until step 33** (2026-12-23): tier 2 from 40 to 60 s, which fails at 90 s, and tier 3 from 90 to 110 s, which fails at 165 s. Windows' tier 1 stays at 25 s, Linux's budgets at 20, 40 and 60 s, and the failure line at one and a half times the budget. It is temporary: step 33 makes the tests' work cheaper and brings both back to 40 and 90 s. The open item [the-windows-integration-tier-is-over-its-budget-on-main](../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md) holds that, with the runs of `main` the decision was made on. It answers the question of the item `windows-tier-2-at-its-budget`, which is settled; `main-windows-tiers-over-budget-on-slow-runners` is settled too, its measurements and levers folded into the one item.

## The maintainers' answers

- **What may change in `ci.yml`.** New outputs, a job's condition and steps inside existing jobs. No job is added, removed or renamed, and the six required checks keep their names and what they pass and fail on.
- **The size job after a red run.** It runs when the only thing that failed is a tier's time, and after no other failure; `ts-client` stays as it is.
