# After the review 30 fixes: their CI times

## Part 1, a local server's process (#181)

<!-- written by cargo xtask ci-times, section "part-1": it replaces this up to the end mark -->
Pull request 181, on `main` at `7fe4df4`. "Main" is main's own run at `7fe4df4` (run 47586452183).
The PR's run is 47590939643, at `82becfd`.

| Job | Main, `7fe4df4` | The PR at `82becfd` |
|---|---|---|
| `lint-linux` | 141 s | 115 s |
| `test-linux` | 203 s | 215 s |
| `lint-windows` | 139 s | 133 s |
| `build-windows` | 264 s | 248 s |
| `test-windows-tiers` | 114 s | 121 s |
| `test-windows-system` | 120 s | 100 s |
| `pr-size-linux` (blocks nothing) | — | 314 s |
| `ts-client` (blocks nothing) | 0 s | 8 s |
| `pr-size-windows` (blocks nothing) | — | 422 s |

| Time above process start, against the budget | Linux, main (4 ms) | Linux, `82becfd` (4 ms) | Windows, main (4 ms; tier 3 7 ms) | Windows, `82becfd` (5 ms; tier 3 6 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 21.9 s | 24.3 s | 17.4 s | 14.9 s |
| Tier 2, integration (40 s) | 50.7 s | 42.7 s | 38.2 s | 40.1 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 67.7 s | 66.3 s | 133.8 s | 104.7 s |

<!-- end of what cargo xtask ci-times wrote, section "part-1" -->

## Part 1, both trees on one runner

<!-- written by cargo xtask ci-times, section "part-1-ab": it replaces this up to the end mark -->
### Windows, both trees on one runner

`try` with `-f against=main` (run 47586817911), the median of 5 runs each, on one runner at 6.0 ms a process start:

| Tier | The PR | Main | Change | Budget |
|---|---|---|---|---|
| 1, unit | 18.9 s (4,144 tests) | 19.3 s (4,142) | −0.4 s | 25 s |
| 2, integration | 50.0 s (2,194 tests) | 50.2 s (2,185) | −0.2 s | 40 s |
| 3, system | 92.3 s (325 tests) | 91.7 s (321) | +0.6 s | 90 s |

Round by round, each pair measured on one runner: base / head, in seconds above the start of a test's process (6.0 ms, both sides). The change is the median of the rounds' differences (head − base); each side's median is of its rounds.

| Tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| 1, unit | 21.8 / 19.3 | 20.1 / 20.2 | 19.6 / 19.2 | 19.6 / 19.4 | 19.7 / 19.5 | −0.2 s | 19.4 s | 19.7 s |
| 2, integration | 52.8 / 50.1 | 50.7 / 50.4 | 50.4 / 50.6 | 50.6 / 50.4 | 50.7 / 50.9 | −0.2 s | 50.4 s | 50.7 s |
| 3, system | 100.8 / 92.8 | 92.5 / 93.1 | 92.8 / 92.0 | 92.4 / 92.0 | 91.6 / 94.3 | −0.4 s | 92.8 s | 92.5 s |

Crates the diff touches (`7fe4df4...76cd91c`, 30 file(s) changed):

| Crate, tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| cineris-core, 1, unit | 1.1 / 1.1 | 1.2 / 1.1 | 1.2 / 1.1 | 1.1 / 1.1 | 1.2 / 1.1 | +0.0 s | 1.1 s | 1.2 s |
| cineris-core, 2, integration | 29.4 / 28.2 | 28.2 / 28.4 | 28.6 / 28.6 | 28.5 / 28.4 | 28.5 / 28.7 | +0.1 s | 28.4 s | 28.5 s |
| cineris-core, 3, system | 26.6 / 25.2 | 25.0 / 25.3 | 24.1 / 24.9 | 24.7 / 24.9 | 24.4 / 25.6 | +0.3 s | 25.2 s | 24.7 s |
| xtask, 1, unit | 4.3 / 4.3 | 4.3 / 4.4 | 4.2 / 4.2 | 4.4 / 4.3 | 4.3 / 4.3 | +0.0 s | 4.3 s | 4.3 s |
| xtask, 3, system | 9.3 / 8.3 | 8.2 / 8.3 | 7.8 / 8.2 | 8.2 / 8.3 | 8.2 / 8.6 | +0.1 s | 8.3 s | 8.2 s |
| cineris-tools, 1, unit | 0.6 / 0.3 | 0.3 / 0.4 | 0.3 / 0.4 | 0.3 / 0.3 | 0.3 / 0.3 | +0.0 s | 0.3 s | 0.3 s |
| cineris-tools, 2, integration | 2.7 / 2.4 | 2.4 / 2.4 | 2.3 / 2.3 | 2.3 / 2.3 | 2.3 / 2.3 | +0.0 s | 2.3 s | 2.3 s |
| cineris-tools, 3, system | 21.8 / 16.8 | 16.8 / 17.0 | 16.8 / 16.8 | 16.9 / 16.8 | 16.9 / 17.3 | +0.0 s | 16.8 s | 16.9 s |
| cineris-base, 1, unit | 0.7 / 0.6 | 0.9 / 0.6 | 0.7 / 0.6 | 0.6 / 0.6 | 0.7 / 0.6 | +0.0 s | 0.6 s | 0.7 s |
| cineris-base, 2, integration | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-base, 3, system | 1.2 / 1.0 | 1.0 / 1.1 | 1.0 / 1.0 | 1.0 / 1.0 | 1.0 / 1.0 | +0.0 s | 1.0 s | 1.0 s |
| cineris-config, 1, unit | 0.1 / 0.1 | 0.2 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-config, 2, integration | 1.3 / 1.3 | 1.5 / 1.3 | 1.3 / 1.3 | 1.3 / 1.3 | 1.3 / 1.3 | +0.0 s | 1.3 s | 1.3 s |
| cineris-config, 3, system | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-mcp, 1, unit | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | +0.0 s | 0.0 s | 0.0 s |
| cineris-mcp, 2, integration | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | +0.0 s | 0.4 s | 0.4 s |

Files in no crate's folder: `docs/architecture/12-extensions.md`, `docs/architecture/13-mcp.md`, `docs/configuration/reference.md`, `docs/configuration/schema.json`, `docs/outstanding/README.md`, ….

The other crates:

| Crate, tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| cineris-cli, 1, unit | 1.3 / 1.3 | 1.5 / 1.4 | 1.4 / 1.3 | 1.3 / 1.3 | 1.4 / 1.3 | +0.0 s | 1.3 s | 1.4 s |
| cineris-cli, 3, system | 31.7 / 31.5 | 31.6 / 31.2 | 33.1 / 31.1 | 31.5 / 31.1 | 31.3 / 31.5 | −0.4 s | 31.2 s | 31.6 s |
| cineris-session, 1, unit | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-session, 2, integration | 2.5 / 2.3 | 2.3 / 2.3 | 2.3 / 2.4 | 2.5 / 2.3 | 2.4 / 2.4 | +0.0 s | 2.3 s | 2.4 s |
| cineris-session, 3, system | 2.5 / 2.7 | 2.5 / 2.7 | 2.6 / 2.6 | 2.5 / 2.6 | 2.5 / 2.8 | +0.2 s | 2.7 s | 2.5 s |
| cineris-tui, 1, unit | 9.1 / 7.5 | 7.6 / 8.0 | 7.6 / 7.5 | 7.7 / 7.5 | 7.7 / 7.5 | −0.2 s | 7.5 s | 7.7 s |
| cineris-tui, 2, integration | 3.3 / 3.2 | 3.1 / 3.2 | 3.1 / 3.2 | 3.1 / 3.2 | 3.1 / 3.2 | +0.1 s | 3.2 s | 3.1 s |
| cineris-tui, 3, system | 0.9 / 0.8 | 0.8 / 0.8 | 0.7 / 0.8 | 0.8 / 0.7 | 0.8 / 0.7 | +0.0 s | 0.8 s | 0.8 s |
| cineris-sandbox, 1, unit | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-sandbox, 3, system | 2.7 / 3.0 | 2.9 / 3.0 | 2.9 / 2.9 | 2.9 / 2.9 | 2.9 / 3.0 | +0.1 s | 3.0 s | 2.9 s |
| cineris-agent, 1, unit | 0.0 / 0.0 | 0.1 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | +0.0 s | 0.0 s | 0.0 s |
| cineris-agent, 2, integration | 2.2 / 2.2 | 2.6 / 2.2 | 2.2 / 2.2 | 2.2 / 2.2 | 2.3 / 2.3 | +0.0 s | 2.2 s | 2.2 s |
| cineris-policy, 1, unit | 1.2 / 1.1 | 1.1 / 1.1 | 1.1 / 1.1 | 1.1 / 1.1 | 1.1 / 1.1 | +0.0 s | 1.1 s | 1.1 s |
| cineris-policy, 2, integration | 1.6 / 1.4 | 1.4 / 1.4 | 1.4 / 1.4 | 1.4 / 1.4 | 1.4 / 1.4 | +0.0 s | 1.4 s | 1.4 s |
| cineris-policy, 3, system | 1.6 / 1.6 | 1.6 / 1.5 | 1.7 / 1.6 | 1.6 / 1.6 | 1.6 / 1.6 | +0.0 s | 1.6 s | 1.6 s |
| cineris-ext, 1, unit | 0.7 / 0.7 | 0.7 / 0.8 | 0.8 / 0.7 | 0.7 / 0.7 | 0.8 / 0.8 | +0.0 s | 0.7 s | 0.7 s |
| cineris-ext, 2, integration | 1.0 / 1.0 | 1.1 / 1.0 | 1.0 / 1.0 | 1.0 / 1.1 | 1.1 / 1.0 | +0.0 s | 1.0 s | 1.0 s |
| cineris-ext, 3, system | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-rpc, 2, integration | 1.9 / 1.6 | 1.7 / 1.6 | 1.7 / 1.7 | 1.7 / 1.7 | 1.7 / 1.7 | +0.0 s | 1.7 s | 1.7 s |
| cineris-rpc, 3, system | 1.4 / 0.9 | 0.9 / 0.9 | 0.9 / 0.9 | 0.9 / 0.9 | 0.9 / 0.9 | +0.0 s | 0.9 s | 0.9 s |
| cineris-llm, 1, unit | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | +0.0 s | 0.4 s | 0.4 s |
| cineris-llm, 2, integration | 3.3 / 3.2 | 3.2 / 3.2 | 3.2 / 3.2 | 3.2 / 3.2 | 3.2 / 3.2 | +0.0 s | 3.2 s | 3.2 s |
| cineris-llm, 3, system | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-index, 1, unit | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | +0.0 s | 0.8 s | 0.8 s |
| cineris-index, 2, integration | 0.9 / 0.9 | 0.9 / 0.9 | 0.9 / 0.9 | 0.9 / 0.9 | 0.9 / 0.9 | +0.0 s | 0.9 s | 0.9 s |
| cineris-testkit, 1, unit | 0.3 / 0.1 | 0.2 / 0.1 | 0.2 / 0.1 | 0.2 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.2 s |
| cineris-testkit, 3, system | 0.4 / 0.3 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.3 | 0.4 / 0.4 | +0.0 s | 0.4 s | 0.4 s |
| cineris-knowledge, 2, integration | 0.9 / 0.9 | 0.9 / 0.9 | 1.0 / 1.0 | 1.0 / 1.0 | 1.0 / 1.0 | +0.0 s | 1.0 s | 1.0 s |
| cineris-term, 1, unit | 0.4 / 0.3 | 0.3 / 0.3 | 0.3 / 0.3 | 0.3 / 0.3 | 0.3 / 0.3 | +0.0 s | 0.3 s | 0.3 s |
| cineris-term, 2, integration | 0.8 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | +0.0 s | 0.7 s | 0.7 s |
| cineris-term, 3, system | 0.5 / 0.5 | 0.5 / 0.5 | 0.5 / 0.5 | 0.5 / 0.5 | 0.4 / 0.5 | +0.0 s | 0.5 s | 0.5 s |
| cineris-protocol, 1, unit | 0.2 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-stats, 1, unit | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-stats, 2, integration | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |

4 row(s) under 0.05 s in every round on both sides are left out.

<!-- end of what cargo xtask ci-times wrote, section "part-1-ab" -->

## Part 2, the transports (#182)

<!-- written by cargo xtask ci-times, section "part-2": it replaces this up to the end mark -->
Pull request 182, on `main` at `fb80f61`. "Main" is main's own run at `fb80f61` (run 47593610427).
The PR's run is 47594555075, at `b6f9c8c`.

| Job | Main, `fb80f61` | The PR at `b6f9c8c` |
|---|---|---|
| `lint-linux` | 117 s | 110 s |
| `test-linux` | 217 s | 223 s |
| `lint-windows` | 128 s | 135 s |
| `build-windows` | 247 s | 128 s |
| `test-windows-tiers` | 148 s | 207 s |
| `test-windows-system` | 108 s | 108 s |
| `ts-client` (blocks nothing) | 0 s | 0 s |

| Time above process start, against the budget | Linux, main (4 ms) | Linux, `b6f9c8c` (4 ms) | Windows, main (6 ms; tier 3 7 ms) | Windows, `b6f9c8c` (9 ms; tier 3 7 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 24.2 s | 25.9 s | 20.3 s | 28.7 s |
| Tier 2, integration (40 s) | 42.3 s | 45.4 s | 50.1 s | 72.8 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 64.2 s | 64.2 s | 131.5 s | 132.6 s |

<!-- end of what cargo xtask ci-times wrote, section "part-2" -->

## Part 2, both trees on one runner

<!-- written by cargo xtask ci-times, section "part-2-ab": it replaces this up to the end mark -->
### Windows, both trees on one runner

`try` with `-f against=main` (run 47587372389), the median of 5 runs each, on one runner at 6.0 ms a process start:

| Tier | The PR | Main | Change | Budget |
|---|---|---|---|---|
| 1, unit | 19.2 s (4,147 tests) | 18.8 s (4,142) | +0.4 s | 25 s |
| 2, integration | 49.0 s (2,188 tests) | 49.3 s (2,185) | −0.3 s | 40 s |
| 3, system | 90.7 s (321 tests) | 91.2 s (321) | −0.4 s | 90 s |

Round by round, each pair measured on one runner: base / head, in seconds above the start of a test's process (6.0 ms, both sides). The change is the median of the rounds' differences (head − base); each side's median is of its rounds.

| Tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| 1, unit | 21.8 / 19.8 | 18.7 / 20.1 | 18.9 / 19.5 | 19.0 / 19.4 | 22.1 / 19.7 | +0.4 s | 19.7 s | 19.0 s |
| 2, integration | 50.3 / 50.1 | 49.0 / 49.6 | 49.1 / 49.3 | 49.1 / 49.2 | 55.0 / 49.5 | +0.1 s | 49.5 s | 49.1 s |
| 3, system | 123.3 / 91.2 | 90.9 / 92.1 | 91.4 / 90.1 | 94.0 / 90.6 | 90.6 / 91.3 | −1.3 s | 91.2 s | 91.4 s |

Crates the diff touches (`7fe4df4...87b7de2`, 23 file(s) changed):

| Crate, tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| cineris-core, 1, unit | 1.4 / 1.4 | 1.1 / 1.5 | 1.0 / 1.4 | 1.1 / 1.4 | 1.5 / 1.4 | +0.3 s | 1.4 s | 1.1 s |
| cineris-core, 2, integration | 28.0 / 28.0 | 27.6 / 27.7 | 27.6 / 27.6 | 27.6 / 27.5 | 30.6 / 27.8 | +0.0 s | 27.7 s | 27.6 s |
| cineris-core, 3, system | 29.5 / 24.1 | 24.2 / 24.5 | 24.1 / 23.7 | 24.5 / 23.9 | 24.1 / 24.3 | −0.4 s | 24.1 s | 24.2 s |
| cineris-mcp, 1, unit | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | +0.0 s | 0.0 s | 0.0 s |
| cineris-mcp, 2, integration | 0.4 / 0.6 | 0.4 / 0.6 | 0.4 / 0.5 | 0.4 / 0.5 | 0.6 / 0.5 | +0.1 s | 0.5 s | 0.4 s |
| cineris-llm, 1, unit | 0.4 / 0.4 | 0.3 / 0.4 | 0.3 / 0.4 | 0.4 / 0.3 | 0.5 / 0.4 | +0.0 s | 0.4 s | 0.4 s |
| cineris-llm, 2, integration | 3.2 / 3.3 | 3.1 / 3.2 | 3.2 / 3.2 | 3.2 / 3.2 | 3.6 / 3.2 | +0.0 s | 3.2 s | 3.2 s |
| cineris-llm, 3, system | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |

Files in no crate's folder: `docs/architecture/13-mcp.md`, `docs/outstanding/README.md`, `docs/outstanding/an-mcp-message-is-parsed-whole-before-it-is-counted.md`, `docs/steps/review-30-fixes/answered.md`, `docs/steps/review-30-fixes/parts/pr2-transports.md`, ….

The other crates:

| Crate, tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| cineris-cli, 1, unit | 1.5 / 1.3 | 1.3 / 1.3 | 1.3 / 1.3 | 1.3 / 1.3 | 1.5 / 1.3 | +0.0 s | 1.3 s | 1.3 s |
| cineris-cli, 3, system | 31.7 / 31.1 | 30.9 / 31.6 | 31.2 / 30.8 | 31.7 / 31.0 | 31.0 / 31.1 | −0.4 s | 31.1 s | 31.2 s |
| cineris-tui, 1, unit | 7.6 / 7.7 | 7.4 / 7.8 | 7.5 / 7.7 | 7.4 / 7.7 | 8.1 / 7.7 | +0.2 s | 7.7 s | 7.5 s |
| cineris-tui, 2, integration | 3.1 / 3.1 | 3.1 / 3.1 | 3.1 / 3.1 | 3.1 / 3.1 | 3.1 / 3.1 | +0.0 s | 3.1 s | 3.1 s |
| cineris-tui, 3, system | 1.4 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | +0.0 s | 0.8 s | 0.8 s |
| cineris-tools, 1, unit | 0.3 / 0.3 | 0.3 / 0.3 | 0.3 / 0.3 | 0.3 / 0.3 | 0.5 / 0.3 | +0.0 s | 0.3 s | 0.3 s |
| cineris-tools, 2, integration | 2.2 / 2.3 | 2.2 / 2.3 | 2.2 / 2.2 | 2.3 / 2.2 | 2.5 / 2.2 | +0.0 s | 2.2 s | 2.2 s |
| cineris-tools, 3, system | 35.3 / 16.7 | 16.6 / 16.7 | 16.8 / 16.6 | 17.6 / 16.6 | 16.6 / 16.6 | −0.2 s | 16.6 s | 16.8 s |
| cineris-ext, 1, unit | 0.9 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | 0.8 / 0.6 | 1.0 / 0.8 | −0.1 s | 0.7 s | 0.8 s |
| cineris-ext, 2, integration | 1.0 / 1.2 | 1.0 / 1.0 | 1.1 / 1.0 | 1.0 / 1.1 | 1.2 / 1.0 | +0.0 s | 1.0 s | 1.0 s |
| cineris-ext, 3, system | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| xtask, 1, unit | 4.2 / 4.3 | 4.1 / 4.5 | 4.3 / 4.2 | 4.2 / 4.1 | 4.3 / 4.3 | +0.0 s | 4.3 s | 4.2 s |
| xtask, 3, system | 9.3 / 8.0 | 8.0 / 8.1 | 8.1 / 8.0 | 8.4 / 8.0 | 8.1 / 8.1 | −0.1 s | 8.0 s | 8.1 s |
| cineris-agent, 1, unit | 1.6 / 0.1 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.1 | 0.1 / 0.0 | +0.0 s | 0.0 s | 0.0 s |
| cineris-agent, 2, integration | 2.7 / 2.2 | 2.1 / 2.2 | 2.1 / 2.2 | 2.2 / 2.2 | 2.9 / 2.2 | +0.0 s | 2.2 s | 2.2 s |
| cineris-policy, 1, unit | 1.1 / 1.1 | 1.1 / 1.1 | 1.1 / 1.1 | 1.1 / 1.1 | 1.3 / 1.1 | +0.0 s | 1.1 s | 1.1 s |
| cineris-policy, 2, integration | 1.4 / 1.4 | 1.3 / 1.3 | 1.3 / 1.3 | 1.3 / 1.3 | 1.5 / 1.3 | +0.0 s | 1.3 s | 1.3 s |
| cineris-policy, 3, system | 2.3 / 1.6 | 1.6 / 1.6 | 1.6 / 1.6 | 1.7 / 1.6 | 1.6 / 1.6 | +0.0 s | 1.6 s | 1.6 s |
| cineris-session, 1, unit | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-session, 2, integration | 2.3 / 2.4 | 2.3 / 2.3 | 2.3 / 2.3 | 2.4 / 2.3 | 2.5 / 2.4 | +0.0 s | 2.3 s | 2.3 s |
| cineris-session, 3, system | 2.4 / 2.9 | 2.9 / 2.9 | 2.9 / 2.8 | 3.0 / 2.8 | 2.8 / 2.8 | +0.0 s | 2.8 s | 2.9 s |
| cineris-index, 1, unit | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | +0.0 s | 0.8 s | 0.8 s |
| cineris-index, 2, integration | 0.9 / 0.9 | 0.9 / 0.9 | 0.9 / 0.9 | 0.9 / 0.9 | 1.0 / 0.9 | +0.0 s | 0.9 s | 0.9 s |
| cineris-testkit, 1, unit | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.2 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-testkit, 3, system | 0.3 / 0.3 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | +0.0 s | 0.4 s | 0.4 s |
| cineris-base, 1, unit | 0.8 / 0.6 | 0.6 / 0.6 | 0.6 / 0.6 | 0.6 / 0.6 | 0.9 / 0.6 | +0.0 s | 0.6 s | 0.6 s |
| cineris-base, 2, integration | 0.2 / 0.2 | 0.1 / 0.2 | 0.1 / 0.2 | 0.1 / 0.1 | 0.2 / 0.1 | +0.0 s | 0.2 s | 0.1 s |
| cineris-base, 3, system | 1.6 / 1.0 | 1.0 / 1.0 | 1.0 / 1.0 | 1.0 / 1.0 | 1.0 / 1.0 | +0.0 s | 1.0 s | 1.0 s |
| cineris-term, 1, unit | 0.3 / 0.3 | 0.3 / 0.3 | 0.3 / 0.3 | 0.3 / 0.3 | 0.3 / 0.3 | +0.0 s | 0.3 s | 0.3 s |
| cineris-term, 2, integration | 0.7 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | 0.7 / 0.7 | +0.0 s | 0.7 s | 0.7 s |
| cineris-term, 3, system | 0.5 / 0.5 | 0.5 / 0.4 | 0.5 / 0.4 | 0.5 / 0.4 | 0.4 / 0.5 | +0.0 s | 0.4 s | 0.5 s |
| cineris-rpc, 2, integration | 1.6 / 1.6 | 1.7 / 1.7 | 1.6 / 1.7 | 1.6 / 1.6 | 1.8 / 1.6 | +0.0 s | 1.6 s | 1.6 s |
| cineris-rpc, 3, system | 6.1 / 0.8 | 0.9 / 0.9 | 0.9 / 0.9 | 0.9 / 0.9 | 0.8 / 0.8 | +0.0 s | 0.9 s | 0.9 s |
| cineris-knowledge, 1, unit | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.1 / 0.0 | +0.0 s | 0.0 s | 0.0 s |
| cineris-knowledge, 2, integration | 1.0 / 0.9 | 1.0 / 1.0 | 0.9 / 0.9 | 0.9 / 0.9 | 1.1 / 1.0 | +0.0 s | 0.9 s | 1.0 s |
| cineris-sandbox, 1, unit | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-sandbox, 3, system | 2.5 / 3.0 | 2.9 / 2.9 | 2.9 / 2.8 | 3.1 / 2.9 | 2.8 / 2.9 | +0.0 s | 2.9 s | 2.9 s |
| cineris-stats, 1, unit | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-stats, 2, integration | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-config, 1, unit | 0.2 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.3 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-config, 2, integration | 1.3 / 1.3 | 1.2 / 1.3 | 1.2 / 1.2 | 1.2 / 1.3 | 1.5 / 1.3 | +0.0 s | 1.3 s | 1.2 s |
| cineris-config, 3, system | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-protocol, 1, unit | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.2 / 0.1 | +0.0 s | 0.1 s | 0.1 s |

3 row(s) under 0.05 s in every round on both sides are left out.

<!-- end of what cargo xtask ci-times wrote, section "part-2-ab" -->
