# The fourteenth tooling step, pull request 2: a lighter final run

A final run (`cargo xtask try --final`) took 33 to 48 minutes and was run again whenever `main` moved. Nearly all of it is the Windows A/B: in run 47613616725 that job took 48 minutes, about 8 of them the two builds and 38 the ten runs of the tests, while the tests on Linux 22.04 and the size took about 4 each.

## What was built

The rule, its table and its options are in [testing-and-ci.md](../../../testing-and-ci.md), "What a final run leaves out".

- **`xtask/src/final_rule.rs`** is the rule and runs nothing: where a changed file is, which crates' tests can see it, whether the binary can change (read from `.github/actions/changes`, so that there is one list), and whether an earlier A/B stands.
- **`xtask/src/final_run.rs`** reads the commits' lists of files from GitHub, makes the decision each job acts on, and keeps and reads each A/B job's record of what it did.
- **The A/B is in two halves on two Windows runners**, tiers 1 and 2 on one and tier 3 on the other, five rounds each.
- **`try` has a new input, `narrow`**, empty by default: a run dispatched by hand is whole. `command` stays `final`, so that the workflow's conditions, and the rule that gives the token to a `size` command alone, are as they were.
- **`try-result`** says in its first line whether the run was full, narrowed or reused, and gives the two halves one verdict and one set of tables; `ci-times --ab` reads the two as one A/B too.

## Decided on the way

- **`xtask` is no reader of documentation, and no crate two changes have in common by reading.** Its rules read pages, records, lists of breaks and other crates' sources as text. Counted as a reader of documentation it would put its tests in the A/B of every pull request that touches an open item, and make nearly every reuse fail, since the index of the open items differs after a rebase; the maintainers agreed to leave it out there. Its code also names the folders of many crates, so that two product changes with nothing in common would both "touch" it: its tests are run for them, and it does not count as a crate the branch changes unless its own files did. A product crate that reads a file counts in both.
- **The comparison is by content.** Each file's mode and content hash, before and after, must be the same, and the set of files with them. `git patch-id` ignores whitespace unless told otherwise, and compares patches where the A/B compared trees.

## The independent review

Round 1 was asked first for a diff that gets less than it should, and found none for a narrowed run. What it confirmed, each fixed with a test:

| Finding | Done |
|---|---|
| **An A/B was reused when `main` had changed a crate the branch changes,** if the branch's own file there was one that means a full run (`crates/cineris-cli/Cargo.toml`): the file was set aside before its crate was noted | A branch that changes a file every crate can see has no A/B to stand on once `main` has gained any crate's file (`reuse-reaches-all-and-main-gained-a-crate`) |
| **The look for a file's readers took 0.75 to 0.9 s a file:** every string of every crate against every path, 46 s for 50 files, in each job | The strings are read once into an index, and a path is looked up in it; `mutate --changed` uses the same |
| **`ci-times --ab` wrote a narrowed A/B as a full one,** and a split one as on one runner | Every table says which crates it is of, that its halves ran on two runners and each one's start; a reused run is said to be that |
| `ci --tiers --factors-from` read one round of a split final, with tier 3 at nothing | It reads the A/B whole, and refuses a narrowed one or one with a half missing |
| `try-result` showed the start probe's tests as a tier, called the base `main` whatever it was, and with `--os linux` did not say first that a run was narrowed | Each half's own last round is not shown as a tier report, the base has the name the run was given, and the first line is always said |
| The one test of the whole decision was ignored on Windows with a reason that said the nightly ran it, and it did not | It is in the nightly's list, which a test holds to the reason's words |
| Three files of `xtask` on the list of those that no A/B needs are ones it does | They are off the list, and a test looks at what the files that build and read an A/B use |
| `src/lib.rs` is a name many tests give a file of their own, so that a crate's own `lib.rs` counted nine crates as readers | A crate's Rust file is not looked for by the end of its path |
| A break named a test that passes with it made; the usage texts and two pages still said three jobs, one job or no tests | Corrected |
| Round 2: only the tiers half's record was asked what was left out, and a missing half was said on the screen and not in the page | Both records are asked, and what is written says when the halves differ or one is missing |
| Round 3, of the Windows step and of 22.04's time: no way was found for a failing command to pass, nor for the unjudged time to reach a required job | - |
| Round 3: the names left out of the leftovers could not hold, and an error or a hang in the look for them could fail a green job or lose its artifact | Told by the parent's age; the look fails nothing, and its step has a limit of 5 minutes and cannot fail the job |
| Round 3: an `xtask` that does not build was said to be an old commit, and a `cargo` that could not be started would have passed | Said as it is; no exit code is a failure |
| Round 3: the unjudged report showed no table when a test had failed, and `try` took the option in any command | The tables come first; `try` refuses it |
| Round 3: that `try` reads the name of its log is held by the runs on a runner alone, and by no test | Left: the test binary is not `xtask`, so it cannot start itself as `xtask` does |
| Round 2: the test of the list missed a grouped `use` and the list's folders, and the paired tables gave one start for two runners | It reads both, over two more files, and the tables give both starts |

## Measured on the runners

All on commit 5dbab519, before its rebase onto a later `main`; 2026-12-23. The times are the jobs' own, without the wait for a runner.

| Run | The longest job | Tiers 1 and 2 | Tier 3 | Linux 22.04 | Size |
|---|---:|---:|---:|---:|---:|
| Full, the A/B split over two runners (51414836600) | 28 min | 28 min | 23 min | 5 min | 5 min |
| The same A/B, unsplit, on one runner (51414855097) | 44 min | in one job | in one job | not run | not run |
| Narrowed to 2 of 21 crates, `cineris-cli` and `xtask` (51417348635) | 15 min | 10 min | 15 min | 5 min | 5 min |

- **The split changes the wait and not the answer.** Each tier's change against `main`, split and unsplit: tier 1 −0.1 s and −0.1 s, tier 2 −0.1 s and −1.1 s, tier 3 −0.6 s and +0.8 s. All are within what a tier's rounds differ by among themselves. The tiers' own times differ more (tier 2 was 52.5 s and 65.1 s), because the runners do; that is why both trees run on one runner in each half.
- The unsplit run's 44 minutes are up to the end of its report. The job then sat until its limit of 50, held by two `git` processes, as the next section tells.
- The narrowed run was a replay of a merged change to the CLI, on a branch without it. **Both halves of its A/B passed and the run was red,** by tier 2's time on Linux 22.04: 70.0 s above the start of its processes, against 43.7 s for the same commit in the full run and a budget of 40 s, with every test passed. That job is never narrowed.

**Linux 22.04's tiers in those two runs,** each above the start of its processes, which was 6 ms and 5 ms:

| Tier | Budget | Full (51414836600) | Narrowed (51417348635) |
|---|---:|---:|---:|
| 1, unit | 20 s | 23.6 s | 24.3 s |
| 2, integration | 40 s | 43.7 s | 70.0 s |
| 3, system | 60 s | 74.8 s | 75.9 s |

The same commit and the same 6,696 and 493 tests, all passed. The cause of tier 2's difference was not looked for. The maintainers decided that a final run does not judge time there: `test-linux`, its budgets and the line at which a tier fails are as they were, and the job reports its tiers beside their budgets with a warning (`tiers::report_unjudged`, which shares no verdict with the required jobs' check).

On commit 986a334a, rebased onto a later `main`, the full final run took 22 minutes (51483447129: tiers 1 and 2 in 22, tier 3 in 18, the other two in 5 each), and on commit de715fb43 29 (51479696746). Linux 22.04 was over its budgets in both, and passed. The full final run of pull request 192 took 36 (51713370772), on slower runners: tier 2 read 71.8 and 72.6 s above the start on its two sides, where the first run of this table read 52.5 and 52.6. So a full final run takes 22 to 36 minutes, by the runners it draws, and its two trees agree on each.

**`--reuse` on a real branch refused, as it should** (run 51725023124, 2026-12-25). Pull request 192's final run (51713370772) had passed when `main` gained two pull requests, one of which changed the root `Cargo.toml` and one it and `Cargo.lock`. Asked to stand on that run after the rebase, the new one said `the earlier A/B does not stand, so it is run: the branch's change is not the one that was measured: docs/testing-and-ci.md differs`, and began a full run, which was cancelled. The manifests would have refused it next: the first reason found is the one said. The page counts as more than documentation because a test of `cineris-tools` has its path as sample text, which the look for readers cannot tell from a file that is read; `main` and the branch had both changed it. That errs towards measuring again. An A/B that was reused has not been seen on a runner yet; the tests hold when one stands.

## A run that ends when its command does

The final run of pull request 188 waited 13 minutes after its report was printed, until its step's limit, with a `git` still running, and so did the unsplit run above for 7: `try.yml` piped the command's output on Windows, and the leftover held the pipe. The maintainers asked for the fix here. `try` now puts its whole output in the file `TRY_LOG` names, by starting itself again with that file as its output, and the step waits for it alone, ends with its exit code, and is let go by the runner within about 5 seconds of it. The next step prints the file whatever became of the run, so the log is no longer live on Windows, and names every process begun since the run and still there, as a warning and in the summary. Linux's step is as it was.

Shown on a Windows runner, on commit 027f4d569:

| The run | What it did |
|---|---|
| The old step, with a test that passes and leaves a `ping` behind (51422863597) | Held until its limit of 14 minutes, 13 after the test had passed |
| The new step, the same test (51456238017) | Ended green in 2 minutes, and named `PING.EXE` with its command line |
| A test made to fail (51456242364) | Red, with exit code 1 and the test's message in the log |
| `stress` cut off by a limit of 5 minutes (51456247286) | Red, with its 152 passed rounds printed and its log kept |

Those runs, and the final run after them, also named processes no test had left: `vctip.exe`, which Microsoft's linker starts, and Windows' own (`svchost.exe`, `OpenConsole.exe`, `smartscreen.exe`, `RuntimeBroker.exe` and three more). A list of names could not hold them, so a process that something older than the run started is left out since: what a test leaves has lost its parent, or has one that began in the run. Three are still told by name: a console's host, the linker's reporter, and Windows Defender's `DefenderSessionHelper.exe`, which has lost its parent and shows no command line; it was in every long run.

**It has named the leftover it was built for:** the system half of the final run on commit de715fb43 (51479696746) ended green and named a `git.exe`, which is the harness's own call; the open item below has it.

What leaves it is an open item: [a-test-leaves-a-git-behind-on-windows](../../../outstanding/a-test-leaves-a-git-behind-on-windows.md).
