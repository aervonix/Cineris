# Signed approvals, part: the console test that ran out of time

A record of why a Windows console test ran out of its time limit: node's slow first start on a fresh runner, not a hang. It says what was measured, the remedy the maintainers chose, and how the remedy was checked.

## What failed, and how often

`cineris-tools::it console::sys_ordinary_commands_work_without_the_harnesss_console` (`crates/cineris-tools/tests/it/console.rs:113`) runs one Windows PowerShell command:

```text
git --version; cargo --version; cmd /d /c echo plain-cmd; 'here: ' + (Get-Location).Path; & <shim.cmd>
```

The shim is `@node -e "console.log('shim-' + 'ran')"`, a `.cmd` file of the kind npm writes. Where there is no node it is `@cmd /d /c echo shim-ran`, but the hosted runners have node. The test's bench gives the call 30 s (`LIMIT`, `crates/cineris-tools/tests/it/main.rs:69`), and then fails it with the panic in `crates/cineris-tools/tests/it/bench.rs`, `Bench::run_with`.

It failed twice:

- **CI**, run 47382133109, job `test-windows-system`, attempt 1: `FAIL + LEAK` at 30.2 s. The re-run passed, and in that re-run the test took 12.2 s.
- **A `try` run**, 47387259571 (`test -p cineris-tools console` on Windows), with nothing else running beside it: `FAIL` at 30.4 s.

Both failures say the same. The runner was waiting only on the command's time limit, so it had not seen the command exit. Everything before the shim had printed (git's version, cargo's version, `plain-cmd`, `here: …`). The shim's line had not.

**How long it usually takes:** on 12 other `test-windows-system` runs of 4 December it took 2.3 to 5.7 s (median 2.8 s). It was one of the two slowest tests of the system tier on most of them.

## What the probes measured

The probes were throwaway tests, run on hosted Windows runners through `try`, from a probe branch since deleted. The bench's limit there is 52 s, so that the test kit's watch would report the process tree and each thread's wait reason at 48 s.

- **Warm, with nothing to wait for, every way of starting node is quick.** In try 47387935497, `node -e` run straight from PowerShell, the node shim alone, the shim through `cmd /d /c`, a shim that only exits, the shim under PowerShell 7, and a shim running only `cmd echo` each took 0.20 to 0.35 s as a whole test. Repeated 30 times in a row on one runner (try 47388325720, a `stress` of the crate's `console::` tests), every test passed every time, at 1.5 to 2.4 s a round for all twelve.
- **Cold, it is node's first start.** Each try run is a fresh runner, so the test's first run there is cold.
  - **The original test alone,** cold, in five runs (47389438200, 47389443229, 47389450613, 47389456512, 47389462262): 42.6, 4.6, 11.0, 8.1 and 17.1 s. **All five passed:** the run that took 42.6 s ended by itself, past the 30 s the test allows in the ordinary build.
  - **With a stopwatch in the command,** in six cold runs (47390123842, 47390128560, 47390134594, 47390139769, 47390145219, 47390150425):
    - git, cargo and `cmd /d /c echo` together took 81 to 110 ms after PowerShell's start;
    - `& shim.cmd`, which is `cmd.exe` running node, took 2.1 to 10.2 s;
    - the whole call took 3.7 to 16.1 s, the rest being PowerShell's own start.
- **A console of its own does not change node's cold start.** In six cold runs (47390639746, 47390645375, 47390650523, 47390655658, 47390660322, 47390665366), the probe started `cmd /d /c node -e …` from the test three times in a row, with the standard library alone. Some runs had `CREATE_NO_WINDOW` on the first start, and some had it off:

  | Run | First start (cold) | Second | Third |
  |---|---|---|---|
  | 47390639746 | 2.50 s, sharing the test's console | 51 ms, its own | 44 ms, sharing |
  | 47390645375 | 2.24 s, its own | 43 ms, sharing | 48 ms, its own |
  | 47390650523 | 5.67 s, sharing | 70 ms, its own | 65 ms, sharing |
  | 47390655658 | 6.16 s, its own | 54 ms, sharing | 66 ms, its own |
  | 47390660322 | 2.63 s, sharing | 62 ms, its own | 50 ms, sharing |
  | 47390665366 | 2.39 s, its own | 65 ms, sharing | 77 ms, its own |

  The first start costs seconds whichever way it is made, and a warm start costs 43 to 77 ms either way.

**No run waited long enough for the watch.** No probe run went past the watch's 48 s, so there is no process tree and no wait reason to read. A `stress` of the same tests, 60 rounds on two cores beside six busy loops (try 47388411253), was still running after more than half an hour and was cancelled unread.

## What was ruled out in the harness

By reading the code at `main` (6f28b3916):

- **The exit wait cannot miss an exit.** The tree waits on the command's process handle, held from its start, with no time limit (`crates/cineris-sandbox/src/tree/windows.rs:385`, `Inner::wait`). The runner's waiter thread tells the run under the lock the run waits under (`crates/cineris-tools/src/process/mod.rs:669`, `waiter`; tested by `process::tests::an_exit_or_an_end_told_after_the_run_went_to_wait_wakes_it`).
- **The output pipe is always read.** One thread reads the command's one pipe until it closes, and goes on reading when the content store fails (`crates/cineris-tools/src/process/mod.rs:780`, `read_output`). A command is never left writing into a pipe nobody drains.
- **Nothing waits for a console.** The command's standard input is the null device (`crates/cineris-tools/src/process/mod.rs:655`). Its console exists, has no window and is its own (`crates/cineris-sandbox/src/tree/windows.rs:150`), so a console program finds one at once.
- **The helper is not on this path.** It runs only after the time limit or a cancel, and is waited for at most 5 s (`crates/cineris-sandbox/src/tree/windows.rs:110`).
- **The job makes nothing wait.** Its limits (1,024 processes, `crates/cineris-sandbox/src/tree/mod.rs:109`, and three quarters of memory; `create_job`, `crates/cineris-sandbox/src/tree/windows.rs:632`) make a start or an allocation fail, never wait. The command's job has no UI limits.

## The other suspects

- **`CREATE_NO_WINDOW`** (commit 287000962: the command's tree, `crates/cineris-sandbox/src/tree/windows.rs:150`, and `cineris_base::program::without_console`, `crates/cineris-base/src/program.rs:344`). Not supported by the measurements:
  - node's cold start was the same with the flag and without it (the table above);
  - warm, a shim under the flag ran in a quarter of a second, 30 times over.
- **The access list on the harness's process** (the same commit, the process-hardening part). Ruled out for this test: it is set only by the `cineris` binary (`crates/cineris-cli/src/main.rs:86`), and the test binary of `cineris-tools` never sets it.

So the evidence points to slowness, not a hang: node's first start on a fresh hosted runner, which here took 2 to 10 s and once 42.6 s, against a call limit of 30 s. The 42.6 s run ended by itself. No run caught the process while it was waiting, so a rare stall inside node's first start is not excluded by these runs; the check below that stays in the test is what would catch one.

## The remedy: warm node outside the timed call

The maintainers chose to start node once before the timed call. When the test finds `node` on the `PATH`, it runs `node --version` itself, through `std::process::Command`, before `bench.command(…)`, with no time limit of the bench's own. The shim's node is then a warm start (43 to 77 ms in the table above), and the call times what the test is about: the commands and the console they run on. With no node the shim runs `cmd`, which needs no warming, and the test starts nothing extra.

**Why only the test changes.** The time went to node's own first start on a fresh runner's disk, which the harness neither causes nor can shorten: a console of the command's own, or none, made no difference to it. The harness's code is left as it is.

**The stalled-process check stays.** The bench's 30 s call limit is not raised, and the test kit's watch, which prints the process tree and each thread's wait reason, is unchanged. A real stall of a command in the call still fails the test, with the tree printed. The warm-up is a real start of node, not a wait, so it does not touch the rule against real sleeps in tests.

The other two choices were not taken: a longer limit of the test's own would have kept timing the runner's disk and hidden a stall for longer, and a known flake would have run a failing test again rather than remove the cause.

**Breaks:** none. A warm-up has no rule of the harness to break, so this part adds nothing to `mutations/`.

## The regression runs

Five `try` runs of `test -p cineris-tools console` on Windows, each dispatched on its own so that each is a fresh runner and node's first start there is cold:

| Run | Result | The test's time |
|---|---|---|
| 47491208657 | passed | 3.82 s |
| 47491211180 | passed | 4.35 s |
| 47491213549 | passed | 3.65 s |
| 47491215985 | passed | 4.32 s |
| 47491218245 | passed | 8.35 s |

All five passed, at commit 6c799a78d. The test's time is the whole test as nextest reports it, so it includes the warm-up: node's cold first start is still paid, but outside the call's 30 s limit. Five runs cannot show that the old failure rate (about 2 in 14) is gone; what the remedy removes is the cause the probes measured, the cold start inside the timed call.
