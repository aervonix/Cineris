# After tooling-14: its CI times

Pull request 192, the step's last, holds this page, so its own times are not here. The build cache's proof runs are in [its record](parts/linux-build-cache.md), and the final runs' times in [pull request 2's](parts/pr2-a-lighter-final.md).

**Pull request 1's size job after a red run,** shown on a branch made for it, with runs that were red on purpose:

| The run | What failed | The size jobs |
|---|---|---|
| 51396211803 | a tier's time alone, on both systems | ran, and passed |
| 51398735985 | a test | skipped |
| 51400836835 | the build | skipped |

## Pull request 1: the budgets, and the size after a failure on time alone

<!-- written by cargo xtask ci-times, section "pr1": it replaces this up to the end mark -->
Pull request 187, on `main` at `2171a96`. "Main" is main's own run at `2171a96` (run 50808467468).
The PR's run is 51396812271, at `49cc840`.

| Job | Main, `2171a96` | The PR at `49cc840` |
|---|---|---|
| `lint-linux` | 135 s | 102 s |
| `test-linux` | 191 s | 235 s |
| `lint-windows` | 107 s | 118 s |
| `build-windows` | 183 s | 79 s |
| `test-windows-tiers` | 126 s | 162 s |
| `test-windows-system` | 103 s | 122 s |
| `pr-size-linux` (blocks nothing) | — | 307 s |
| `ts-client` (blocks nothing) | 0 s | 69 s |
| `pr-size-windows` (blocks nothing) | — | 520 s |

| Time above process start, against the budget | Linux, main (4 ms) | Linux, `49cc840` (5 ms) | Windows, main (5 ms; tier 3 6 ms) | Windows, `49cc840` (6 ms; tier 3 7 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 20.6 s | 22.1 s | 17.0 s | 23.4 s |
| Tier 2, integration (40 s on Linux, 60 s on Windows) | 45.1 s | 42.4 s | 42.3 s | 58.6 s |
| Tier 3, system (60 s on Linux, 110 s on Windows) | 60.6 s | 66.0 s | 117.0 s | 138.7 s |

<!-- end of what cargo xtask ci-times wrote, section "pr1" -->

## The Linux build cache

<!-- written by cargo xtask ci-times, section "linux-cache": it replaces this up to the end mark -->
Pull request 189, on `main` at `60efddc`. "Main" is main's own run at `60efddc` (run 51420286998).
The PR's run is 51421051521, at `1fa5d6a`.

| Job | Main, `60efddc` | The PR at `1fa5d6a` |
|---|---|---|
| `lint-linux` | 137 s | 118 s |
| `test-linux` | 233 s | 188 s |
| `lint-windows` | 184 s | 129 s |
| `build-windows` | 356 s | 108 s |
| `test-windows-tiers` | 189 s | 135 s |
| `test-windows-system` | 119 s | 108 s |
| `pr-size-linux` (blocks nothing) | — | 325 s |
| `ts-client` (blocks nothing) | 0 s | 81 s |
| `pr-size-windows` (blocks nothing) | — | 525 s |

| Time above process start, against the budget | Linux, main (3 ms) | Linux, `1fa5d6a` (4 ms) | Windows, main (7 ms; tier 3 7 ms) | Windows, `1fa5d6a` (5 ms; tier 3 5 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 14.0 s | 18.0 s | 31.7 s | 19.5 s |
| Tier 2, integration (40 s on Linux, 60 s on Windows) | 25.8 s | 42.0 s | 72.0 s | 45.8 s |
| Tier 3, system (60 s on Linux, 110 s on Windows) | 54.4 s | 55.9 s | 124.8 s | 119.3 s |

<!-- end of what cargo xtask ci-times wrote, section "linux-cache" -->

## Pull request 2: a lighter final run

<!-- written by cargo xtask ci-times, section "pr2": it replaces this up to the end mark -->
Pull request 191, on `main` at `53a2286`. "Main" is main's own run at `53a2286` (run 51482533779).
The PR's run is 51488211549, at `7d70212`.

| Job | Main, `53a2286` | The PR at `7d70212` |
|---|---|---|
| `lint-linux` | 133 s | 116 s |
| `test-linux` | 211 s | 114 s |
| `lint-windows` | 145 s | 131 s |
| `build-windows` | 213 s | 80 s |
| `test-windows-tiers` | 155 s | 193 s |
| `test-windows-system` | 101 s | 115 s |
| `pr-size-linux` (blocks nothing) | — | 339 s |
| `ts-client` (blocks nothing) | — | 9 s |
| `pr-size-windows` (blocks nothing) | — | 449 s |

| Time above process start, against the budget | Linux, main (4 ms) | Linux, `7d70212` (3 ms) | Windows, main (6 ms; tier 3 6 ms) | Windows, `7d70212` (7 ms; tier 3 7 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 22.1 s | 14.8 s | 21.4 s | 33.7 s |
| Tier 2, integration (40 s on Linux, 60 s on Windows) | 51.3 s | 28.3 s | 54.6 s | 75.2 s |
| Tier 3, system (60 s on Linux, 110 s on Windows) | 62.5 s | 47.8 s | 115.9 s | 126.2 s |

<!-- end of what cargo xtask ci-times wrote, section "pr2" -->
