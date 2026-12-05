# After step 29: self-written extensions

## Windows' tier 2, pull request by pull request

Windows' tier 2 is the tier nearest its budget (40 s), so each of the step's pull requests gives its own share of it here: both trees on one runner, from the pull request's `try --final` (the median of five rounds).

| Pull request | Run, and the runner's start of a process | Tier 2, the PR | Tier 2, `main` | Change | Of it, the step's own tests |
|---|---|---|---|---|---|
| #145, the checks | `try --final` 47251850114, 8 ms | 57.8 s | 57.9 s | −0.1 s | none moved by more than the runner's noise: the checks' engine tests run in process, and the tests that start the child are system tests |
| #156, the tool and the approval | both trees on one runner, 6.0 ms ([parts/tool-and-approval.md](parts/tool-and-approval.md)) | 45.7 s | 45.8 s | −0.1 s | its 38 new integration tests, nothing measurable |
| #164, the dialog, with #156 beneath it | both trees on one runner, 6.0 ms ([parts/dialog.md](parts/dialog.md)) | 49.4 s | 47.2 s | +2.2 s | `cineris-core` +1.94 s, mostly #156's tests of proposing |
| The fourth, with #156 and #164 beneath it | `try --final` 47519649104, 8 ms | 64.2 s | 60.0 s | +4.2 s | `cineris-core` +4.28 s: the tests of proposing, approving, hand edits and the `source` read, about 0.1 s each |
| The fourth, its refusal tests folded ([parts/close.md](parts/close.md), "Windows' tier 2 brought down") | `try --final` 47527699913, 6 ms | 50.0 s | 45.5 s | +4.5 s | `cineris-core` +3.84 s; `cineris-core` alone on one runner, +3.89 s against +4.84 s before the fold (`try` 47527632199 and 47525712939) |

A pull request measured with others beneath it counts theirs too. The runs' runners and `main`s differ, so compare the change, not the seconds. Tier 2 is a conflict with its budget, recorded with a recommendation in [parts/close.md](parts/close.md), "A conflict with a budget".

## The first pull request: the checks

<!-- written by cargo xtask ci-times, section "The first pull request: the checks": it replaces this up to the end mark -->
Pull request 145, on `main` at `43afde1`. "Main" is main's own run at `43afde1` (run 47256506889).
The PR's run is 47257027215, at `a112e21`.

| Job | Main, `43afde1` | The PR at `a112e21` |
|---|---|---|
| `lint-linux` | 128 s | 117 s |
| `test-linux` | 196 s | 186 s |
| `lint-windows` | 120 s | 100 s |
| `build-windows` | 243 s | 171 s |
| `test-windows-tiers` | 110 s | 162 s |
| `test-windows-system` | 102 s | 105 s |
| `pr-size-linux` (blocks nothing) | — | 438 s |
| `ts-client` (blocks nothing) | 0 s | 82 s |
| `pr-size-windows` (blocks nothing) | — | 380 s |

| Time above process start, against the budget | Linux, main (4 ms) | Linux, `a112e21` (5 ms) | Windows, main (5 ms; tier 3 7 ms) | Windows, `a112e21` (7 ms; tier 3 7 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 20.6 s | 16.7 s | 15.1 s | 24.7 s |
| Tier 2, integration (40 s) | 33.1 s | 31.1 s | 35.2 s | 55.7 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 51.6 s | 47.3 s | 108.4 s | 110.3 s |

<!-- end of what cargo xtask ci-times wrote, section "The first pull request: the checks" -->

The pull request's Windows tiers ran on a slower runner than `main`'s (7 ms a process start against 5 ms), and hosted Windows runners differ by up to a factor of two. Both trees on one runner, the `try --final` above, read the pull request's tier 2 at −0.1 s against `main`, and its tier 3 at +1.9 s, the six new system tests.

## The fourth pull request: hand edits, the source read and the close

<!-- written by cargo xtask ci-times, section "The fourth pull request: hand edits, the source read and the close": it replaces this up to the end mark -->
Pull request 170, on `main` at `a121a16`. "Main" is main's own run at `a121a16` (run 47523043594).
The PR's run is 47531386664, at `c8530a3`.

| Job | Main, `a121a16` | The PR at `c8530a3` |
|---|---|---|
| `lint-linux` | 92 s | 108 s |
| `test-linux` | 183 s | 222 s |
| `lint-windows` | 129 s | 132 s |
| `build-windows` | 189 s | 170 s |
| `test-windows-tiers` | 137 s | 173 s |
| `test-windows-system` | 108 s | 75 s |
| `ts-client` (blocks nothing) | 0 s | — |

| Time above process start, against the budget | Linux, main (4 ms) | Linux, `c8530a3` (4 ms) | Windows, main (6 ms; tier 3 7 ms) | Windows, `c8530a3` (7 ms; tier 3 5 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 17.9 s | 23.6 s | 19.3 s | 29.4 s |
| Tier 2, integration (40 s) | 43.1 s | 38.7 s | 45.0 s | 64.8 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 59.1 s | 58.7 s | 121.7 s | 81.5 s |

<!-- end of what cargo xtask ci-times wrote, section "The fourth pull request: hand edits, the source read and the close" -->

In this run `test-windows-tiers` failed on tier 2 alone, at 162% of its budget, with every test passing. Every other blocking job passed. `main`'s run and this one ran on different runners, so their seconds are not a comparison: the step's share is in the table at the top, both trees on one runner.
