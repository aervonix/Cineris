# After the signed approvals step: its CI times

## On the pull request

<!-- written by cargo xtask ci-times: it replaces this up to the end mark -->
Pull request 153, on `main` at `d1783ba`. "Main" is main's own run at `d1783ba` (run 47306728171).
The PR's run is 47308234359, at `4df209a`.

| Job | Main, `d1783ba` | The PR at `4df209a` |
|---|---|---|
| `lint-linux` | 97 s | 107 s |
| `test-linux` | 186 s | 152 s |
| `lint-windows` | 110 s | 86 s |
| `build-windows` | 158 s | 256 s |
| `test-windows-tiers` | 157 s | 127 s |
| `test-windows-system` | 80 s | 97 s |
| `pr-size-linux` (blocks nothing) | — | 519 s |
| `ts-client` (blocks nothing) | — | 82 s |
| `pr-size-windows` (blocks nothing) | — | 486 s |

| Time above process start, against the budget | Linux, main (3 ms) | Linux, `4df209a` (3 ms) | Windows, main (6 ms; tier 3 5 ms) | Windows, `4df209a` (6 ms; tier 3 6 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 18.2 s | 13.6 s | 20.5 s | 16.3 s |
| Tier 2, integration (40 s) | 30.8 s | 28.9 s | 45.9 s | 44.1 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 48.5 s | 43.9 s | 76.9 s | 97.6 s |

<!-- end of what cargo xtask ci-times wrote -->

## Windows, both trees on one runner: the second A/B

<!-- written by cargo xtask ci-times, section "Windows, both trees on one runner: the second A/B": it replaces this up to the end mark -->
### Windows, both trees on one runner

`try` with `-f against=main` (run 47308368531), the median of 5 runs each, on one runner at 7.0 ms a process start:

| Tier | The PR | Main | Change | Budget |
|---|---|---|---|---|
| 1, unit | 15.5 s (3,920 tests) | 15.0 s (3,791) | +0.6 s | 25 s |
| 2, integration | 41.9 s (2,103 tests) | 39.7 s (2,090) | +2.2 s | 40 s |
| 3, system | 84.4 s (310 tests) | 77.0 s (295) | +7.4 s | 90 s |

<!-- end of what cargo xtask ci-times wrote, section "Windows, both trees on one runner: the second A/B" -->

## Windows, both trees on one runner: the first A/B

From `try --final` (run 47308296225), whose Windows job is the same A/B; `ci-times --ab` reads a run every job of which is an A/B, and `try --final`'s Linux jobs are not, so this table is copied from `cargo xtask try-result 47308296225`. The median of 5 runs each, on one runner at 7.0 ms a process start:

| Tier | The PR | Main | Change | Budget |
|---|---|---|---|---|
| 1, unit | 15.6 s (3,920 tests) | 14.4 s (3,791) | +1.2 s | 25 s |
| 2, integration | 43.2 s (2,103 tests) | 40.0 s (2,090) | +3.2 s | 40 s |
| 3, system | 86.5 s (310 tests) | 78.4 s (295) | +8.1 s | 90 s |

The same run's tests on Linux 22.04 and the Linux binary's size against `main` passed.

## What the growth is

The maintainers held the pull request at tier 2 at most about 3 s and tier 3 at most about 6 s over `main` on one runner, and count the console host each command now starts on Windows as the product's cost of [the console change](parts/windows-console.md), not the tests'. Measured directly (`try` 47294262908: the branch against itself with the change taken out, five rounds, a runner at 5 ms a process start), it is 4.2 s of tier 3: `cineris-core` 1.5 s (the harness's own git), `cineris-tools` 1.0 s, `cineris-cli` 0.85 s, `cineris-sandbox` 0.5 s, `cineris-session` 0.2 s ([performance-budgets.md](../../performance-budgets.md); [the second pass on the tests' cost](parts/test-cost-two.md)).

| On one runner, the PR against `main` | The first A/B | The second A/B |
|---|---|---|
| Tier 2 | +3.2 s | +2.2 s |
| Tier 3 | +8.1 s | +7.4 s |
| Tier 3 less the console host's 4.2 s | +3.9 s | +3.2 s |

By crate, tier 3 moved most in `cineris-cli` (+2.7 s and +2.2 s: the password prompts at a pseudo-terminal, about 0.4 s a start, and its share of the console host), `cineris-core` (+2.1 s and +1.8 s, most of it the harness's git with a console of its own), `cineris-tools` (+1.6 s twice, the console host), `cineris-sandbox` (+0.8 s and +0.7 s, the process hardening's tests and the console host) and `cineris-session` (+0.5 s twice). Tier 2's is `cineris-core`'s (+2.6 s and +2.1 s), its signed tests after [the fold](parts/test-cost-two.md).

The pull request's own run had Windows' tier 3 at 97.6 s, over its 90 s budget (a warning; it fails at one and a half times), against `main`'s 76.9 s on another runner (6 ms a process start against 5 ms). Runners differ by up to a factor of two, so the A/Bs above, each with both trees on one runner, are the measure: the PR's tier 3 there is 86.5 s and 84.4 s, under the budget.

## Pull request 158: the registration bound to its pin, serve's password and attach's signing

<!-- written by cargo xtask ci-times, section "Pull request 158: the registration bound to its pin, serve's password and attach's signing": it replaces this up to the end mark -->
Pull request 158, on `main` at `6009c95`. "Main" is main's own run at `6009c95` (run 47337784510).
The PR's run is 47354394937, at `ed309f0`.

| Job | Main, `6009c95` | The PR at `ed309f0` |
|---|---|---|
| `lint-linux` | 126 s | 84 s |
| `test-linux` | 171 s | 151 s |
| `lint-windows` | 147 s | 141 s |
| `build-windows` | 285 s | 204 s |
| `test-windows-tiers` | 163 s | 165 s |
| `test-windows-system` | 114 s | 95 s |
| `pr-size-linux` (blocks nothing) | — | 303 s |
| `ts-client` (blocks nothing) | 0 s | 85 s |
| `pr-size-windows` (blocks nothing) | — | 441 s |

| Time above process start, against the budget | Linux, main (3 ms) | Linux, `ed309f0` (4 ms) | Windows, main (7 ms; tier 3 7 ms) | Windows, `ed309f0` (7 ms; tier 3 5 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 13.7 s | 11.6 s | 24.6 s | 24.8 s |
| Tier 2, integration (40 s) | 26.4 s | 31.4 s | 57.1 s | 55.3 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 46.7 s | 49.1 s | 120.6 s | 90.1 s |

<!-- end of what cargo xtask ci-times wrote, section "Pull request 158: the registration bound to its pin, serve's password and attach's signing" -->

The two runs drew runners of the same start (7 ms a process on Windows), and the pull request's tiers are within a few seconds of `main`'s on both systems. `main`'s own Windows tier 3 was at 120.6 s on that run, past its 90 s budget, and its tier 2 at 57.1 s (143%): that is `main`'s, not this pull request's, and the tier 2 part is [an open item](../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md).
