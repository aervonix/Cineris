# After step 30: the MCP client

## Windows' tier 2, pull request by pull request

Windows' tier 2 is the tier nearest its budget (40 s), so each of the step's pull requests gives its own share of it here: both trees on one runner, from the pull request's `try --final` (the median of five rounds).

| Pull request | Run, and the runner's start of a process | Tier 2, the PR | Tier 2, `main` | Change | Of it, the step's own tests |
|---|---|---|---|---|---|
| #141, the client | `try --final` 46004391500, 7 ms | 39.7 s | 37.5 s | +2.1 s | `cineris-mcp` +1.0 s, of which three listing-cap tests 0.8 s |
| #142, the process and `[mcp]` | `try --final` 47229996098, 6 ms | 45.0 s | 43.7 s | +1.3 s | `cineris-core` +0.57 s, `cineris-config` +0.17 s, `cineris-mcp` −0.53 s (the listing cap made a client option) |
| #143, the registry and the tool | `try --final` 47235912879, 8 ms | 56.6 s | 56.7 s | −0.1 s | `cineris-mcp` +0.15 s; main's own tier 2 is over its budget on this slow runner |

**A step in `main`'s own baseline after #143:** #144 (43afde1c) runs Windows' tiers 1 and 2 one at a time, not together, which took tier 2 6.2 s lower and tier 1 6.0 s lower on one 7 ms runner (Linux unchanged). The rows above were measured before it, and those below after it: compare each row's change, not its totals across the line.

| Pull request | Run, and the runner's start of a process | Tier 2, the PR | Tier 2, `main` | Change | Of it, the step's own tests |
|---|---|---|---|---|---|
| #146, hashing and approval | `try --final` 47256993988, 7 ms | 52.6 s | 51.5 s | +1.1 s | `cineris-core` +0.87 s, the 12 held-tool tests about 0.05 s each; the paired median round by round +0.8 s |
| #151, the lifecycle | `try --final` 47272093828, 7 ms | 53.0 s | 53.0 s | +0.0 s | |
| #152, remote servers | `try --final` 47279540460, 6 ms | 40.2 s | 40.8 s | −0.6 s | |
| #154, configuring and managing | `try --final` 47292763391, 6 ms | 30.0 s | 29.7 s | +0.3 s | |
| The close | `try --final` 47298415353, 6 ms | 45.2 s | 43.0 s | +2.2 s (its own about +0.2 s) | Of tier 2's +2.2 s, the close's own is about +0.2 s: `cineris-core` alone against `main` on one runner moved +0.22 s (`try` 47303130121), its two new tests 0.07 s of it; the rest is in crates the close does not touch (`cineris-llm` +0.26 s, `cineris-ext` +0.15 s, `cineris-policy` +0.11 s), and the paired rounds ran from 0.0 to +5.0 s. |

## The first pull request: the client

<!-- written by cargo xtask ci-times, section "The first pull request: the client": it replaces this up to the end mark -->
Pull request 141, on `main` at `cdae6f8`. "Main" is main's own run at `cdae6f8` (run 46469638838).
The PR's run is 46008929333, at `1fadf42`.

| Job | Main, `cdae6f8` | The PR at `1fadf42` |
|---|---|---|
| `lint-linux` | 102 s | 87 s |
| `test-linux` | 128 s | 232 s |
| `lint-windows` | 119 s | 100 s |
| `build-windows` | 161 s | 218 s |
| `test-windows-tiers` | 84 s | 106 s |
| `test-windows-system` | 81 s | 76 s |
| `pr-size-linux` (blocks nothing) | — | 281 s |
| `ts-client` (blocks nothing) | 0 s | 7 s |
| `pr-size-windows` (blocks nothing) | — | 313 s |

| Time above process start, against the budget | Linux, main (3 ms) | Linux, `1fadf42` (4 ms) | Windows, main (6 ms; tier 3 6 ms) | Windows, `1fadf42` (8 ms; tier 3 5 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 11.6 s | 19.4 s | 18.3 s | 26.2 s |
| Tier 2, integration (40 s) | 20.9 s | 41.2 s | 40.3 s | 56.6 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 34.5 s | 58.0 s | 85.4 s | 79.0 s |

<!-- end of what cargo xtask ci-times wrote, section "The first pull request: the client" -->

## The second pull request: the process and the configuration

<!-- written by cargo xtask ci-times, section "The second pull request: the process and the configuration": it replaces this up to the end mark -->
Pull request 142, on `main` at `9abe433`. "Main" is main's own run at `9abe433` (run 47228367508).
The PR's run is 47233834250, at `d8b2fb7`.

| Job | Main, `9abe433` | The PR at `d8b2fb7` |
|---|---|---|
| `lint-linux` | 128 s | 131 s |
| `test-linux` | 185 s | 262 s |
| `lint-windows` | 216 s | 105 s |
| `build-windows` | 273 s | 131 s |
| `test-windows-tiers` | 88 s | 113 s |
| `test-windows-system` | 74 s | 74 s |
| `pr-size-linux` (blocks nothing) | — | 229 s |
| `ts-client` (blocks nothing) | 0 s | 12 s |
| `pr-size-windows` (blocks nothing) | — | 455 s |

| Time above process start, against the budget | Linux, main (3 ms) | Linux, `d8b2fb7` (4 ms) | Windows, main (6 ms; tier 3 5 ms) | Windows, `d8b2fb7` (9 ms; tier 3 5 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 10.1 s | 21.1 s | 21.7 s | 29.1 s |
| Tier 2, integration (40 s) | 19.0 s | 33.4 s | 42.9 s | 59.9 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 32.2 s | 47.1 s | 70.8 s | 66.5 s |

<!-- end of what cargo xtask ci-times wrote, section "The second pull request: the process and the configuration" -->

## The third pull request: the registry and the tool

<!-- written by cargo xtask ci-times, section "The third pull request: the registry and the tool": it replaces this up to the end mark -->
Pull request 143, on `main` at `a72dd51`. "Main" is main's own run at `a72dd51` (run 47235679952).
The PR's run is 47244504455, at `9e32f09`.

| Job | Main, `a72dd51` | The PR at `9e32f09` |
|---|---|---|
| `lint-linux` | 146 s | 102 s |
| `test-linux` | 146 s | 194 s |
| `lint-windows` | 118 s | 120 s |
| `build-windows` | 235 s | 97 s |
| `test-windows-tiers` | 105 s | 93 s |
| `test-windows-system` | 84 s | 88 s |
| `pr-size-linux` (blocks nothing) | — | 259 s |
| `ts-client` (blocks nothing) | — | 9 s |
| `pr-size-windows` (blocks nothing) | — | 422 s |

| Time above process start, against the budget | Linux, main (4 ms) | Linux, `9e32f09` (5 ms) | Windows, main (8 ms; tier 3 6 ms) | Windows, `9e32f09` (8 ms; tier 3 6 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 13.0 s | 18.9 s | 21.5 s | 20.8 s |
| Tier 2, integration (40 s) | 26.9 s | 32.6 s | 46.6 s | 45.0 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 40.7 s | 46.6 s | 82.4 s | 83.4 s |

<!-- end of what cargo xtask ci-times wrote, section "The third pull request: the registry and the tool" -->

## The fourth pull request: hashing and approval

<!-- written by cargo xtask ci-times, section "The fourth pull request: hashing and approval": it replaces this up to the end mark -->
Pull request 146, on `main` at `8c25f9e`. "Main" is main's own run at `8c25f9e` (run 47263012663).
The PR's run is 47265393362, at `7b1ba57`.

| Job | Main, `8c25f9e` | The PR at `7b1ba57` |
|---|---|---|
| `lint-linux` | 100 s | 96 s |
| `test-linux` | 162 s | 147 s |
| `lint-windows` | 119 s | 80 s |
| `build-windows` | 254 s | 150 s |
| `test-windows-tiers` | 108 s | 132 s |
| `test-windows-system` | 99 s | 86 s |
| `pr-size-linux` (blocks nothing) | — | 373 s |
| `ts-client` (blocks nothing) | 0 s | 83 s |
| `pr-size-windows` (blocks nothing) | — | 372 s |

| Time above process start, against the budget | Linux, main (4 ms) | Linux, `7b1ba57` (3 ms) | Windows, main (5 ms; tier 3 6 ms) | Windows, `7b1ba57` (6 ms; tier 3 5 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 13.3 s | 10.2 s | 12.8 s | 15.6 s |
| Tier 2, integration (40 s) | 39.1 s | 19.4 s | 31.3 s | 39.6 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 41.1 s | 33.8 s | 82.4 s | 82.2 s |

<!-- end of what cargo xtask ci-times wrote, section "The fourth pull request: hashing and approval" -->
