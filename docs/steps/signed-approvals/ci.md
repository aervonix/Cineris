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

## Third pull request: the user's own file, Windows A/B

<!-- written by cargo xtask ci-times, section "Third pull request: the user's own file, Windows A/B": it replaces this up to the end mark -->
### Windows, both trees on one runner

`try` with `-f against=main` (run 47530239755), the median of 5 runs each, on one runner at 6.0 ms a process start:

| Tier | The PR | Main | Change | Budget |
|---|---|---|---|---|
| 1, unit | 24.3 s (4,080 tests) | 24.1 s (4,049) | +0.2 s | 25 s |
| 2, integration | 55.5 s (2,176 tests) | 49.9 s (2,141) | +5.6 s | 40 s |
| 3, system | 92.6 s (316 tests) | 93.2 s (316) | −0.6 s | 90 s |

Round by round, each pair measured on one runner: base / head, in seconds above the start of a test's process (6.0 ms, both sides). The change is the median of the rounds' differences (head − base); each side's median is of its rounds.

| Tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| 1, unit | 25.5 / 22.4 | 21.4 / 24.4 | 25.1 / 25.3 | 23.6 / 23.2 | 26.5 / 29.3 | +0.2 s | 24.4 s | 25.1 s |
| 2, integration | 49.6 / 52.1 | 48.8 / 53.7 | 50.5 / 57.3 | 50.2 / 55.6 | 52.3 / 61.1 | +5.4 s | 55.6 s | 50.2 s |
| 3, system | 194.7 / 94.2 | 89.6 / 95.0 | 94.7 / 92.8 | 92.7 / 91.5 | 94.5 / 92.6 | −1.9 s | 92.8 s | 94.5 s |

Crates the diff touches (`a121a16...fa3a088`, 133 file(s) changed):

| Crate, tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| cineris-core, 1, unit | 1.4 / 1.4 | 1.2 / 1.6 | 1.4 / 1.7 | 1.4 / 1.6 | 1.5 / 1.8 | +0.3 s | 1.6 s | 1.4 s |
| cineris-core, 2, integration | 25.5 / 28.8 | 25.3 / 29.5 | 25.8 / 31.3 | 25.8 / 30.6 | 26.7 / 33.3 | +4.8 s | 30.6 s | 25.8 s |
| cineris-core, 3, system | 35.8 / 25.9 | 24.4 / 27.9 | 25.9 / 25.2 | 25.3 / 25.0 | 25.9 / 26.3 | −0.3 s | 25.9 s | 25.9 s |
| cineris-cli, 1, unit | 1.5 / 1.4 | 1.4 / 1.4 | 1.3 / 1.7 | 1.5 / 1.6 | 1.4 / 1.8 | +0.1 s | 1.6 s | 1.4 s |
| cineris-cli, 3, system | 34.5 / 32.0 | 29.4 / 31.1 | 30.5 / 31.5 | 30.2 / 31.4 | 30.6 / 32.4 | +1.2 s | 31.5 s | 30.5 s |
| cineris-config, 1, unit | 0.3 / 0.2 | 0.2 / 0.3 | 0.2 / 0.4 | 0.3 / 0.3 | 0.2 / 0.5 | +0.1 s | 0.3 s | 0.2 s |
| cineris-config, 2, integration | 1.1 / 1.4 | 1.2 / 1.4 | 1.1 / 1.6 | 1.2 / 1.5 | 1.1 / 1.8 | +0.3 s | 1.5 s | 1.1 s |
| cineris-config, 3, system | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.3 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-policy, 1, unit | 1.1 / 1.1 | 1.1 / 1.2 | 1.2 / 1.4 | 1.2 / 1.3 | 1.2 / 1.5 | +0.2 s | 1.3 s | 1.2 s |
| cineris-policy, 2, integration | 1.6 / 1.4 | 1.4 / 1.5 | 1.6 / 1.6 | 1.5 / 1.5 | 1.6 / 1.8 | +0.0 s | 1.5 s | 1.6 s |
| cineris-policy, 3, system | 2.1 / 1.7 | 1.6 / 1.7 | 1.8 / 1.7 | 1.8 / 1.7 | 1.8 / 1.9 | +0.0 s | 1.7 s | 1.8 s |
| cineris-rpc, 1, unit | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.1 | +0.0 s | 0.0 s | 0.0 s |
| cineris-rpc, 2, integration | 1.6 / 1.8 | 1.6 / 1.7 | 1.8 / 1.9 | 1.7 / 1.8 | 1.8 / 2.1 | +0.2 s | 1.8 s | 1.7 s |
| cineris-rpc, 3, system | 43.5 / 1.0 | 0.9 / 1.0 | 0.9 / 0.9 | 1.0 / 0.9 | 1.1 / 0.8 | −0.1 s | 0.9 s | 1.0 s |
| cineris-tui, 1, unit | 8.7 / 8.8 | 8.0 / 9.0 | 9.1 / 8.8 | 8.5 / 8.5 | 9.4 / 9.8 | +0.1 s | 8.8 s | 8.7 s |
| cineris-tui, 2, integration | 3.3 / 3.2 | 3.2 / 3.2 | 3.2 / 3.2 | 3.2 / 3.2 | 3.3 / 3.3 | +0.0 s | 3.2 s | 3.2 s |
| cineris-tui, 3, system | 1.1 / 0.8 | 0.8 / 0.8 | 0.9 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | +0.0 s | 0.8 s | 0.8 s |
| cineris-protocol, 1, unit | 0.1 / 0.0 | 0.0 / 0.1 | 0.1 / 0.1 | 0.0 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |

Files in no crate's folder: `docs/architecture/06-permissions-and-sandbox.md`, `docs/architecture/08-configuration.md`, `docs/architecture/11-rpc-protocol.md`, `docs/architecture/12-extensions.md`, `docs/configuration/reference.md`, ….

The other crates:

| Crate, tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| cineris-session, 1, unit | 0.1 / 0.1 | 0.1 / 0.1 | 0.2 / 0.2 | 0.1 / 0.1 | 0.2 / 0.2 | +0.0 s | 0.1 s | 0.1 s |
| cineris-session, 2, integration | 2.4 / 2.4 | 2.4 / 2.4 | 2.5 / 2.5 | 2.5 / 2.4 | 2.7 / 2.7 | +0.0 s | 2.4 s | 2.5 s |
| cineris-session, 3, system | 3.3 / 3.0 | 3.6 / 2.9 | 3.7 / 3.0 | 3.6 / 2.9 | 3.6 / 2.6 | −0.7 s | 2.9 s | 3.6 s |
| cineris-tools, 1, unit | 0.6 / 0.4 | 0.5 / 0.6 | 0.7 / 0.7 | 0.7 / 0.6 | 0.7 / 0.8 | +0.0 s | 0.6 s | 0.7 s |
| cineris-tools, 2, integration | 2.6 / 2.5 | 2.4 / 2.8 | 2.8 / 2.7 | 2.6 / 2.7 | 2.9 / 3.0 | +0.1 s | 2.7 s | 2.6 s |
| cineris-tools, 3, system | 61.7 / 17.9 | 17.5 / 17.6 | 18.5 / 18.0 | 18.1 / 17.4 | 18.5 / 16.8 | −0.7 s | 17.6 s | 18.5 s |
| xtask, 1, unit | 7.1 / 5.3 | 4.8 / 5.6 | 6.2 / 4.9 | 5.3 / 4.7 | 6.6 / 6.6 | −0.6 s | 5.3 s | 6.2 s |
| xtask, 3, system | 7.0 / 6.3 | 6.1 / 6.5 | 6.8 / 6.2 | 6.4 / 6.0 | 6.5 / 6.0 | −0.5 s | 6.2 s | 6.5 s |
| cineris-ext, 1, unit | 0.9 / 0.8 | 0.7 / 1.0 | 0.9 / 0.9 | 0.8 / 0.9 | 1.1 / 1.2 | +0.1 s | 0.9 s | 0.9 s |
| cineris-ext, 2, integration | 1.2 / 1.1 | 1.1 / 1.1 | 1.2 / 1.2 | 1.2 / 1.2 | 1.2 / 1.3 | +0.0 s | 1.2 s | 1.2 s |
| cineris-ext, 3, system | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-agent, 1, unit | 0.2 / 0.1 | 0.2 / 0.1 | 0.1 / 0.2 | 0.2 / 0.2 | 0.1 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-agent, 2, integration | 2.9 / 2.7 | 3.1 / 2.8 | 2.6 / 3.2 | 3.1 / 3.0 | 2.9 / 3.4 | −0.1 s | 3.0 s | 2.9 s |
| cineris-sandbox, 1, unit | 0.1 / 0.1 | 0.1 / 0.1 | 0.2 / 0.2 | 0.2 / 0.1 | 0.2 / 0.2 | +0.0 s | 0.1 s | 0.2 s |
| cineris-sandbox, 3, system | 2.8 / 3.2 | 3.2 / 3.2 | 3.3 / 3.2 | 3.2 / 3.1 | 3.2 / 2.7 | −0.1 s | 3.2 s | 3.2 s |
| cineris-llm, 1, unit | 0.5 / 0.4 | 0.4 / 0.5 | 0.6 / 0.7 | 0.5 / 0.5 | 0.6 / 0.7 | +0.0 s | 0.5 s | 0.5 s |
| cineris-llm, 2, integration | 3.6 / 3.4 | 3.5 / 3.5 | 3.9 / 3.9 | 3.7 / 3.6 | 3.9 / 4.0 | +0.0 s | 3.6 s | 3.7 s |
| cineris-llm, 3, system | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-term, 1, unit | 0.4 / 0.3 | 0.3 / 0.4 | 0.5 / 0.5 | 0.4 / 0.4 | 0.5 / 0.6 | +0.0 s | 0.4 s | 0.4 s |
| cineris-term, 2, integration | 0.7 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | +0.0 s | 0.7 s | 0.7 s |
| cineris-term, 3, system | 0.5 / 0.5 | 0.5 / 0.5 | 0.5 / 0.4 | 0.5 / 0.4 | 0.5 / 0.5 | +0.0 s | 0.5 s | 0.5 s |
| cineris-mcp, 1, unit | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.1 | 0.0 / 0.0 | 0.1 / 0.1 | +0.0 s | 0.0 s | 0.0 s |
| cineris-mcp, 2, integration | 0.6 / 0.4 | 0.5 / 0.5 | 0.7 / 0.7 | 0.6 / 0.6 | 0.7 / 0.8 | +0.0 s | 0.6 s | 0.6 s |
| cineris-testkit, 1, unit | 0.3 / 0.2 | 0.2 / 0.3 | 0.4 / 0.4 | 0.3 / 0.2 | 0.4 / 0.5 | +0.0 s | 0.3 s | 0.3 s |
| cineris-testkit, 3, system | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.3 | +0.0 s | 0.4 s | 0.4 s |
| cineris-index, 1, unit | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.9 | 0.8 / 0.9 | 0.9 / 0.9 | +0.0 s | 0.9 s | 0.8 s |
| cineris-index, 2, integration | 0.9 / 0.9 | 0.9 / 1.0 | 1.0 / 1.0 | 1.0 / 1.0 | 1.1 / 1.1 | +0.0 s | 1.0 s | 1.0 s |
| cineris-knowledge, 1, unit | 0.0 / 0.0 | 0.1 / 0.0 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-knowledge, 2, integration | 1.1 / 1.0 | 1.1 / 1.0 | 1.1 / 1.2 | 1.1 / 1.1 | 1.2 / 1.3 | +0.0 s | 1.1 s | 1.1 s |
| cineris-base, 1, unit | 1.0 / 0.8 | 0.9 / 0.9 | 0.8 / 1.2 | 1.0 / 1.0 | 1.0 / 1.2 | +0.0 s | 1.0 s | 1.0 s |
| cineris-base, 2, integration | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.3 | 0.2 / 0.3 | 0.2 / 0.3 | +0.0 s | 0.3 s | 0.2 s |
| cineris-base, 3, system | 1.6 / 1.1 | 1.0 / 1.0 | 1.2 / 1.0 | 1.0 / 1.0 | 1.1 / 1.1 | +0.0 s | 1.0 s | 1.1 s |
| cineris-stats, 1, unit | 0.2 / 0.2 | 0.2 / 0.2 | 0.3 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-stats, 2, integration | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.3 / 0.3 | +0.0 s | 0.2 s | 0.2 s |

2 row(s) under 0.05 s in every round on both sides are left out.

<!-- end of what cargo xtask ci-times wrote, section "Third pull request: the user's own file, Windows A/B" -->

## Third pull request: the user's own file, its budgets

Each against `main` on one hosted runner, at the pull request's head (2026-12-05). Repeat with `cargo xtask startup`, `cargo xtask perf -p cineris-cli perf_start_to_first_frame_under_both_names` and `cargo xtask size --check --against-main`, or their `try` forms with `-f against=main`.

| Budget | Linux | Windows |
|---|---|---|
| Start-up, headless `cineris -p` to its request (`dist`, 5 rounds of 30) | 12.80 ms against 12.70 (+0.8%, within noise); `cin -p` 12.93 against 12.69 (+1.9%, apart) | 18.38 ms against 18.34 (+0.2%, within noise); `cin -p` 17.44 against 16.95 (within noise) |
| `cineris --version` | 1.27 ms against 1.27 | 4.92 ms against 4.90 |
| First frame (`release`, 3 rounds) | `cineris` 3.42 ms against 3.29, `cin` 3.43 against 3.30 (+0.13 ms) | `cineris` 16.03 ms against 15.51, `cin` 15.92 against 15.60 (within noise) |
| Size | +200.1 KiB (`cineris_config` +34.5, std +33.5, `cineris` +31.4), within budget | 23.47 MiB of 25 MiB, +254.5 KiB |
| Tiers (Windows A/B above, median of 5) | | unit +0.2 s, integration +5.6 s (55.5 s, budget 40 s; accepted, [the-cores-judgment-tests-need-a-rig-in-tier-1](../../outstanding/the-cores-judgment-tests-need-a-rig-in-tier-1.md)), system −0.6 s |

Runs: start-up 47530257891 (Windows) and 47530260219 (Linux), first frame 47533852135 and 47533855034, size 47530239755 (Linux) and 47535812703 (Windows), the A/B 47530239755.

## Fourth pull request: the administrator's anchor, its budgets

Each against `main` on one hosted runner, at the pull request's head after the start-up fix (db9e0613, against `main` at c68f513e, 2026-12-06). Repeat with `cargo xtask startup`, `cargo xtask perf -p cineris-cli perf_start_to_first_frame_under_both_names` and `cargo xtask size --check --against-main`, or their `try` forms with `-f against=main`.

| Budget | Linux | Windows |
|---|---|---|
| Start-up, headless `cineris -p` to its request (`dist`, 5 rounds of 30) | 10.72 ms against 10.47 (+2.3%, within noise); `cin -p` 10.84 against 11.09 (within noise) | 23.45 ms against 23.49 (−0.2%, within noise); `cin -p` 21.92 against 21.90 (within noise) |
| `cineris --version` | 1.05 ms against 1.05 | 5.97 ms against 6.00 |
| First frame (`release`, 3 rounds) | `cineris` 4.46 ms against 4.40 (+0.06 ms, +1.4%), `cin` 4.46 against 4.09 (+0.37 ms); both apart. At 4430a148: +0.15 and +0.19 ms (+3.6%, +4.5%), apart | Both trees' figures fell on the system timer's 15.6 ms steps (`cin` 15.97 ms against 10.42, `cineris` 10.44 against 15.92) and show nothing either way; at 4430a148 +0.58 and +0.68 ms on about 16 ms, apart |
| Size | 20,483,576 bytes (19.53 MiB), +45,056 bytes against `main`'s 20,438,520; over the 19.5 MiB line by 36,344 bytes, which step 29's cut of `cineris-protocol` makes room for (the core record's "Start-up and size, before the merge") | 25,110,016 bytes (23.95 MiB of 25 MiB), +54,784 bytes |
| Tiers (Windows A/B, median of 5, one runner at 5 ms a process start) | | unit +0.5 s (16.0 s), integration +0.9 s (41.6 s, budget 40 s: `main`'s own is 40.7 s on the same runner), system −0.4 s (78.7 s) |

**On `main` after step 29** (0fdfde54, with its size cut; the pull request's head 270088fc, then 8e6cc3d9 for the final, whose later commits change only tests):

| Budget | Linux | Windows |
|---|---|---|
| Start-up, headless `cineris -p` to its request (`dist`, 5 rounds of 30) | 10.78 ms against 10.71 (+0.7%, within noise); `cin -p` 10.83 against 11.02 (within noise); every row within noise | 30.08 ms against 30.38 (−1.0%, within noise); `cin -p` 29.24 against 29.32 (within noise); every row within noise |
| First frame (`release`, 5 rounds, ae0cd75a against 6d56f900) | `cineris` 4.22 ms against 4.17 (+1.1%), `cin` 4.21 against 4.16 (+1.0%), both within noise | (as above) |
| Size | 20,426,232 bytes (19.48 MiB), +45,056 bytes against `main`'s 20,381,176: 21,000 bytes under the 19.5 MiB line | (as above) |
| Tiers (Windows A/B, median of 5, one runner at 8 ms a process start) | | unit +0.1 s (29.6 s against 29.5), integration +0.4 s (74.5 s against 74.1), system +0.4 s (124.9 s against 124.5): over the budgets on both sides, as `main` is on that runner |

Runs: start-up 47609577920 (Windows) and 47609579880 (Linux), first frame 47603284432, the final 47613616725 (size, the Windows A/B and Linux 22.04's tests, all passed).

**Windows' start-up before the fix**, at 4430a148 against `main` at 2ad06987 (try run 47591139514): headless `cineris -p` 31.98 ms against 29.79 (+2.19 ms, +7.3%), `cin -p` 31.47 against 29.09 (+8.2%), each breakdown row +2.1 to +2.5 ms, all apart; `--version` within noise. A core's start made the anchor's place check before it looked for the file, and on Windows the check named the token's privileges through the system's security service: 2.0 ms warm, 2.8 ms cold (try run 47597580399). Linux was within noise (try run 47591141629).

**Linux's tiers** in the final run were on a slow runner (5 ms a process start, about 1.8 times a usual runner's tiers): 132%, 110% and 113% of the budgets, warnings. On the earlier final run's usual runner (3 ms, try run 47591137385, at 4430a148): 90%, 89% and 86%.

Runs: start-up 47599222993 (Windows) and 47599225143 (Linux), first frame 47599227218 and 47599229752, size 47599220973 (Linux, the final run's) and 47599231843 (Windows), the A/B 47599220973; before the fix, start-up 47591139514 and 47591141629, first frame 47591143810 and 47591146011.

## Fifth pull request: the default list, its budgets

Against `main` at 43d19d6c (after the fourth pull request) on one hosted runner each, at the pull request's head 1854dde5, 2026-12-06. Repeat with `cargo xtask startup`, `cargo xtask size --check --against-main` and `cargo xtask perf -p cineris-sandbox`, or their `try` forms with `-f against=main`.

| Budget | Linux | Windows |
|---|---|---|
| Start-up, headless `cineris -p` to its request (`dist`, 5 rounds of 30) | 14.33 ms against 14.08 (+1.7%, within noise); `cin -p` 14.31 against 14.16 (within noise); every row within noise | 18.79 ms against 18.58 (+1.1%, within noise); `cin -p` 17.89 against 17.57 (within noise); every row within noise |
| A start with the default list closed (`perf -p cineris-sandbox`) | (a plain start) | +64 µs, 1089 µs against 1024 (the part's record) |
| Size | 20,426,232 bytes (19.48 MiB), the same as `main`'s: 21,000 bytes under the 19.5 MiB line | 25,163,264 bytes (24.00 MiB of 25 MiB), +11,264 bytes |
| Tiers (Windows A/B, median of 5, one runner at 6 ms a process start) | Linux 22.04: 70%, 70% and 76% of the budgets | unit +0.0 s (19.8 s), integration −0.1 s (52.6 s against 52.7), system +2.6 s (96.4 s against 93.8, nine new `default_list` tests): integration and system over their budgets on both sides on that runner |

Runs: start-up 47618381897 (Windows) and 47618383812 (Linux), size 47618379873 (Linux, the final's) and 47621410210 (Windows), the A/B 47618379873.
