# Answered in the change to Windows' tiers 1 and 2 one at a time, on 2026-12-04

A change outside the numbered steps, given by the maintainers: every session's pull requests read Windows' integration tier (tier 2: 40 s, a warning above it, a failure at 60 s) near its failure line on slow hosted runners ([outstanding/main-windows-tiers-over-budget-on-slow-runners.md](../../outstanding/main-windows-tiers-over-budget-on-slow-runners.md)). The Windows tier 2 fix measured the lever and left it to the owner ([steps/windows-tier2/answered.md](../windows-tier2/answered.md), "Left for the maintainers"): tiers 1 and 2 one at a time in place of two. The owner took it on 2026-12-04.

## What changed

- `.config/nextest.toml`: the group `tiers-windows`, which the `ci` profile chooses for every test on Windows that is not a system test, is `max-threads = 1` (it was 2). Linux's `tiers-linux` stays at two, and the system tests' groups are unchanged.
- The start probe of the system tests' job (`checks::START_PROBE`) is tier 1's tests of three crates, so on Windows it runs one at a time too, as the tiers it measures for do.
- `cargo xtask ci --tiers --like-runner` reads no thread count for Windows' tiers: its factors (`like_runner::FACTORS`) were measured with Windows' tiers 1 and 2 four at a time, and are stale since. They want measuring again, as [testing-and-ci.md](../../testing-and-ci.md), "How it was measured, and how to measure it again", says; until then the estimate for Windows' tiers 1 and 2 overstates.
- [testing-and-ci.md](../../testing-and-ci.md): "Each tier is measured under its own load", the start probe, and the nextest configuration's groups.

## What was measured

**Before the decision** (the Windows tier 2 fix, `try` 45987739680, five rounds on one 7 ms runner): tier 2 60.3 to 53.6 s (−6.7 s), tier 1 29.5 to 23.0 s, tier 3 unchanged, for 51 s more of the wall time of the tiers' runs.

**This change against `main`** (`try` 47251279880, five rounds on one runner): to come, from the run.
