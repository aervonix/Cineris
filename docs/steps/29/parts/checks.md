# Step 29, part 1: the checks before any approval

The first of step 29's four pull requests ([../answered.md](../answered.md), "The pull requests"). It builds the checks a self-written extension passes before a person is asked, and runs them, with the model's code, in a child process of the harness's own that sheds what the system lets it. No tool, dialog or approval comes in this part: `cineris ext add` is its only user, and it now evaluates a folder in that child.

## What was built

- **`cineris_ext::proposal`**: a proposal's rules (section 1 of the design): at most 64 files and 256 KiB, paths of ASCII names, no two differing only in case, at most 16 deep, files of text that keeps its lines (no control character but tab and line feed, a carriage return only before a line feed, no U+2028 or U+2029). A property test over 150 seeded proposals holds the round trip: a proposal that passes, written as files and read back through handles that follow no link, has the same hash.
- **`cineris_ext::checks`**: the runner as a library. The manifest read strictly and linted; every module parsed, a module nothing imports included (`engine::parse_modules`); the main module evaluated once, at most 2 s for a proposal and the engine's 10 s for a folder (`ScriptRuntime::start_within`); up to 32 tests, at most 5 s each and 30 s in all, each calling a tool, a command or a hook with the host's answers given by the test. The host behind step 28's `host::serve`, unchanged, is `StubHost`: the manifest is asked first, exactly as at run time, and a call with no answer is rejected. Every call is recorded (`ScriptRuntime::call_observed`). `Input` and `Report` are read strictly; a folder's files cross as the bytes its hash is taken over.
- **`Report::checked`**: the core's re-check of a report the child wrote, which is a claim. The registration is checked by the code a live one meets and by the registration cache's checks, and the cache entry is built in the core, its prompt read from the core's own snapshot. A report whose counts are not the input's is refused. A lie that passes the checks fails at load (`LoadError::Mismatch`), which a test shows.
- **`cineris_ext::broad`**: the broad capabilities of section 4, each rule with a test on each side of its line; guard A's lists of programs that run other code, exported from `cineris_policy::approving` without changing what it decides.
- **`cineris_ext::approved::ApprovedCopy`**: the approved copy's format, the bytes the folder's hash is taken over, read strictly and only if they hash to their name, with no way to become a snapshot or a runtime's source. Writing it is the second part's.
- **`cineris_ext::cache::Entry::hash`**: the registration's hash, as agreed with the signed approvals for their second pull request (the answers, call 8), with a golden test.
- **`cineris_sandbox::bare`**: the bare child. The parent's side starts it with an empty environment, an empty folder of its own, its three streams and no other handle, in a tree of one process with a memory cap; on Windows with no console and a job held to every limit of the user interface; on Linux, where the sandbox enforces, through a launcher with no write root, no network and reads of only what the binary needs to start (`Launcher::bare`, `start_reads`). The child's side, `shed()`, is its first call: on Linux it closes every descriptor but its streams and loads, for every thread, `PR_SET_NO_NEW_PRIVS` and a seccomp filter that lists what it may call, everything else refused with `EPERM`, and nothing opened after it; on Windows it lowers its token to low integrity and reads it back. Either fails closed.
- **`cineris __ext-check`** (`cineris_core::ext::checks::child_main`): sheds, reads its input within 8 MiB, runs the checks on a current-thread runtime with a timer and no I/O driver, and writes the report. **`ext::checks::Checks`**, the parent: starts the child from a thread that lives until it is reaped, under the tree guard on Linux; holds a deadline of 35 s on the session's timer (the checks' 30 s and 5 for the start), then ends the tree; reads at most 256 KiB of report and 4 KiB of errors; ends the tree before its folder is removed, and a start nobody waits for any longer is ended too. The checks are refused where they cannot run in a child (a Linux build without the sandbox's backends, or with no guard); only a build with the test hooks runs them in process, for tests that start no process.
- **`cineris ext add`** evaluates the folder the person names in that child (12-extensions). What it asks, writes and pins is as before.
- **Guard A** refuses `__ext-check` as the harness's own, and so does the CLI's grammar.

## The reviews

- **The early review of the sandbox** (an independent reviewer, the maintainers' first ask). The first filter was a list of what it refused, and a test showed what that left a shed child: `setxattrat` (Linux 6.13) on any file of the user's, through the launcher too; a descriptor's owner set so that the kernel sent `SIGKILL` to another process, where Landlock's signal scope is missing; another process's priority; inter-process objects; `/proc/<harness>/environ`; and keystrokes read from a terminal the user owns. The filter was rewritten as a list of what the child may call, with no file opened after it sheds, and the review's test made a system test; on Windows the job gained every limit of the user interface, and the console's test asserts. The same survey run against the session's command sandbox found its own holes; that is the maintainers' separate fix, and nothing here changes it.
- **The review of the whole pull request** found no unapproved code running outside the shed child, and four medium findings, each fixed with a test and a break: text from a forged report reached the words raw and uncut (the readers now give a fixed sentence with a line and column, and every reason is made visible and cut); a forged count overflowed when the words were made (refused when read); a start the caller stopped waiting for left the child running (it is ended); and no test exercised the real kill at the deadline (two tests with a real child, on the fake timer). The lower findings: a folder's evaluation time, an over-long path refused only in the child, the error kinds of `ext add` (all now stated in 12-extensions), a marker for the core's test hooks in the shipped-binary check, `fstat` taken off the child's list (the C libraries make it a call with a path), the x32 table's kill given a test and a break, and the broad rules' missed forms of this machine and of every file.

## Breaks

| List | Breaks | Verdicts |
|---|---|---|
| `mutations/step-29-checks-lib.breaks` | 19 | 19 caught |
| `mutations/step-29-bare-child.breaks` | 23 (14 of Linux only, 6 of Windows only, 3 of both) | Linux: 17 caught locally. Windows: 9 caught on a hosted runner, one of them once its replacement, which did not compile, was corrected |
| `mutations/step-29-wiring.breaks` | 22 | 22 caught |

## Measured

- **Start-up and the first frame:** untouched by design, not measured. Nothing of this part runs before a session's first turn; the binary's only new work on every start is one comparison of its first argument with `__ext-check`, beside the two it made already. `ext add`'s check costs one more process start.
- **The tiers on Windows,** the pull request against `main` on one hosted runner, the median of five rounds each (a slow runner, 8 ms a process start, where `main` too reads over the budgets' lines):

  | Tier | This part | `main` | Change |
  |---|---|---|---|
  | 1, unit | 26.6 s (3,741 tests) | 26.9 s (3,709) | −0.2 s |
  | 2, integration | 57.8 s (2,044 tests) | 57.9 s (2,024) | −0.1 s |
  | 3, system | 99.9 s (292 tests) | 98.0 s (286) | +1.9 s |

  Tier 2 does not grow: the checks' engine tests run in process on the paused timer, and only the six new system tests start a child.
- **The binary's size,** the `dist` profile against `main`'s latest:
  - Linux (`x86_64-unknown-linux-musl`): +304 KB, within its budget (`size --check` passed): `cineris_ext` +113.7 KB, the standard library +57.5 KB, `cineris_core` +33.6 KB.
  - Windows: 21,956,608 bytes (20.94 MB of a 25 MB budget), +427,008 bytes against `main`'s 21,529,600.
  - **Against the estimate:** the design estimated 150 to 300 KB on Linux and 200 to 400 KB on Windows for the whole step; this part alone is about that. The budgets hold with room (Windows 4.06 MB under its own), so the part is not cut; the estimate for the whole step was raised to about 0.6 to 0.9 MB, measured again with each part, which the maintainers accepted.

## What only Windows can show, and was shown

On hosted Windows runners:

- The bare child's tests (an empty environment and folder, the job's limits and every limit of the user interface, low integrity read back, the console it cannot attach to): passed.
- The whole test suite at the wiring's commit, and the core's checks' tests with a real child ended at the deadline and a start nobody waited for: passed.
- The breaks that run on Windows: 9 of 9 caught, once one replacement that did not compile was corrected.
- The system test of `cineris __ext-check` itself, which reads the child token's integrity: passed in the whole suite.

## Open items

Added: [the-checks-child-on-windows-is-held-by-its-integrity-and-its-job-alone](../../../outstanding/the-checks-child-on-windows-is-held-by-its-integrity-and-its-job-alone.md) (reads, the network, the low places and the screen, for step 49), and [approving-a-self-written-extension-for-a-project](../../../outstanding/approving-a-self-written-extension-for-a-project.md) (the maintainers' call 6).

## After it merged

`sys_a_bare_child_that_sheds_can_neither_start_a_program_write_nor_reach_another_process` failed `cargo xtask mutate`'s baseline on hosted Linux runners, wherever a break's list names `cineris-sandbox` alone. Such a build has no `backends`, so no system-call filter: `bare::shed` refuses, as it must, and the child ran nothing. The test assumed a filter, where its x32 neighbour was already built only with the backends. It is now built where the system holds the filter, and a new test, `sys_a_build_without_the_filter_runs_nothing_in_a_child_that_must_shed`, holds a Linux build without the backends to running nothing in a child that must shed. Breaking that refusal (the build without a filter answering `Ok(())`) was caught by it, run once with `cargo xtask mutate --break` on the crate alone; it has no entry in a list, because it holds only while `mutate` builds the crate alone without its backends, which `test` and `stress` turn on for it, and with them on that code is not built.
