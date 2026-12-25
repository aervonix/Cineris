# After the size z step: the shipped binary at "z"

The step changes no test's tier. Its rule's tests are in `xtask`, whose tests the `test` job already runs.

## The sizes, run by run

`try` runs of `size --check --against-main` on hosted runners, each on one commit; the bytes are the `dist` binary's. The trials that led here are in [measurements/binary-size.md](../../measurements/binary-size.md), "The size z step".

| Run | What it built | `main` it was compared with | Linux musl | Windows |
|---|---|---|---:|---:|
| 51481450929 | The step's levels | `60efddc1` (20,434,424; 25,147,904) | 19,795,448 | 24,122,368 |
| 51481454706 | The same without `cineris-tui` at "s" | the same | 19,561,976 | 23,791,616 |
| 51485228879 | The step's levels | `53a22868` (20,446,712; 25,160,704) | 19,803,640 | 24,132,096 |
| 51713476736 | The final checks, on `60a1e2e1` | `53a22868`, the last measured | 19,803,640 | |
| 51715998210 | The pull request (its `pr-size` jobs), on `60a1e2e1` | the same | 19,803,640 | 24,132,096 |
| 51489614974 | The same with `cineris-cli` at "s" | the same | 25,291,072, over the budget | 24,377,344 |

## The runs that decided the levels

Each compares the tree before the step with the step's levels, both on one runner, in turn; what they found is on the measurement page.

| Runs | What |
|---|---|
| 51481458704, 51489394309 | Decision 0036's four tests in the shipped musl build, before and after the rebase onto `53a22868` |
| 51489405212, 51490611898 | A key while idle, the first frame and a long session resumed, by the shipped binary, ten rounds |
| 51481462738, 51481466970, 51481470934 | The interface, the permission engine and the session log's append, ten rounds, both systems |
| 51481474729 | Starting a shell command (Windows reached its time limit in the fifth round) |
| 51483880521, 51483889313, 51483897447, 51483905585, 51483913711, 51483922014, 51483938575, 51483947376, 51484037760, 51489416214 | Everything else, five rounds (the 200 turns three) |
| 51481478780, 51481482134, 51481486582, 51481490282, 51481494245, 51481497609, 51481501866 | Each exception left out alone |
| 51485241153, 51487780204, 51487802478, 51488259388, 51489084243; aligned: 51490271253, 51713489718, 51713479543 | Opening a session, where one build of the tests was 19% slower |
| 51485253276 | The whole suite in a `release` build. Linux: 7,215 of 7,216 passed; the other fails on `main` too ([the item](../../outstanding/the-interrupt-guard-told-by-its-address.md)). Windows: 6,959 of 6,959. |

## The final checks

`try --final` 51713476736, green, with the code as it merges: 7,266 tests on Linux 22.04, and the Windows A/B against `main` over five rounds, where each side's runs took 119.5 and 121.0 s from start to end at the median in one job, and 73.9 and 74.5 s in the other. The first pull request run took 3 min 36 s for Linux's tests and 3 min 27 s, 3 min 22 s and 1 min 26 s for Windows' build and two test jobs.
