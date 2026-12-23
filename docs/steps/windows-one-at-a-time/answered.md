# Answered in the change to Windows' tiers 1 and 2 one at a time, on 2026-12-04

A change outside the numbered steps, given by the maintainers: every session's pull requests read Windows' integration tier (tier 2: 40 s, a warning above it, a failure at 60 s) near its failure line on slow hosted runners (`main-windows-tiers-over-budget-on-slow-runners`, now in [the-windows-integration-tier-is-over-its-budget-on-main](../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md)). The Windows tier 2 fix measured the lever and left it to the owner ([steps/windows-tier2/answered.md](../windows-tier2/answered.md), "Left for the maintainers"): tiers 1 and 2 one at a time in place of two. The owner took it on 2026-12-04.

## What changed

- `.config/nextest.toml`: the group `tiers-windows`, which the `ci` profile chooses for every test on Windows that is not a system test, is `max-threads = 1` (it was 2). Linux's `tiers-linux` stays at two, and the system tests' groups are unchanged.
- The start probe of the system tests' job (`checks::START_PROBE`) is tier 1's tests of three crates, so on Windows it runs one at a time too, as the tiers it measures for do.
- `cargo xtask ci --tiers --like-runner` reads no thread count for Windows' tiers: its factors (`like_runner::FACTORS`) were measured with Windows' tiers 1 and 2 four at a time, and are stale since. They want measuring again, as [testing-and-ci.md](../../testing-and-ci.md), "How it was measured, and how to measure it again", says; until then the estimate for Windows' tiers 1 and 2 overstates.
- [testing-and-ci.md](../../testing-and-ci.md): "Each tier is measured under its own load", the start probe, and the nextest configuration's groups.

## What was measured

**Before the decision** (the Windows tier 2 fix, `try` 45987739680, five rounds on one 7 ms runner): tier 2 60.3 to 53.6 s (−6.7 s), tier 1 29.5 to 23.0 s, tier 3 unchanged, for 51 s more of the wall time of the tiers' runs.

**This change against `main`** at `82ac5299`, five rounds on one Windows runner at 7 ms a process start, alternating which side ran first (`try` 47251279880):

| Tier, the median of five | `main` | One at a time | Change | Budget |
|---|---|---|---|---|
| 1, unit | 28.9 s | 22.9 s | −6.0 s | 25 s |
| 2, integration | 58.1 s | 51.9 s | −6.2 s | 40 s |
| 3, system | 96.5 s | 97.8 s | +1.3 s | 90 s |
| The runs' wall time, start to end | 118.0 s | 170.1 s | +52.1 s | |

- **Tiers 1 and 2** fall by about the same as the Windows tier 2 fix measured.
- **The rounds:** each head round read tier 2 at 52.0 to 53.4 s, and each base round at 56.3 to 58.2 s.
- **Tier 3** moved within each side's spread: the head's rounds read 97.0 to 98.9 s and the base's 95.4 to 96.8 s, past one cold 142.2 s. Its tests run as before.
- **The start figure is lower:** each head round read a process start of 7 ms and each base round 8 ms, since the start is measured on tests that now run alone.
- **This pull request's own `test-windows-tiers` job** took 2 min 8 s, within the job's five minutes.
