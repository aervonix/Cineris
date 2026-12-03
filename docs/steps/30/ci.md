# After step 30: the MCP client

## Windows' tier 2, pull request by pull request

Windows' tier 2 is the tier nearest its budget (40 s), so each of the step's pull requests gives its own share of it here: both trees on one runner, from the pull request's `try --final` (the median of five rounds).

| Pull request | Run, and the runner's start of a process | Tier 2, the PR | Tier 2, `main` | Change | Of it, the step's own tests |
|---|---|---|---|---|---|
| #141, the client | `try --final` 46004391500, 7 ms | 39.7 s | 37.5 s | +2.1 s | `cineris-mcp` +1.0 s, of which three listing-cap tests 0.8 s |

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
