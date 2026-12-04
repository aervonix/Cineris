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
| `mutations/step-29-bare-child.breaks` | 23 (17 Linux, 6 Windows) | Linux: 17 caught at the desk. Windows: 8 of 9 caught on a hosted runner; the ninth's replacement did not compile, was corrected, and is re-run below |
| `mutations/step-29-wiring.breaks` | 22 | 22 caught |

## Measured

<!-- filled from the final runs -->

## What only Windows can show, and was shown

- The bare child's tests (environment, folder, job limits, low integrity, the console it cannot attach to) on a hosted runner: passed.
- The whole test suite at the wiring's commit: passed. The core's tests with a real child at the deadline: below.

## Open items

Added: [the-checks-child-on-windows-is-held-by-its-integrity-and-its-job-alone](../../../outstanding/the-checks-child-on-windows-is-held-by-its-integrity-and-its-job-alone.md) (reads, the network, the low places and the screen, for step 49), and [approving-a-self-written-extension-for-a-project](../../../outstanding/approving-a-self-written-extension-for-a-project.md) (the maintainers' call 6).
