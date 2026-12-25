# The fourteenth tooling step, pull request 3: the size outlook

Two finished pull requests waited a day because nothing had sized them together on current `main`: each pull request's size job measures it alone, on `main` as it was at the push.

## What was built

- **`cargo xtask size --stack ENTRY…`** (`xtask/src/size_stack.rs`): current `main`, then each entry on top of the last, a row each. It stacks with `combine`'s own code (`xtask/src/combine.rs`, cut in two so that something can be done after each entry), and builds each tree with its own manifest. It works on a Windows runner through `try`, since it clones the repository and needs nothing of the runner's checkout.
- **`cargo xtask size --symbols --against REF`** (`xtask/src/size_symbols.rs`): the symbols of two builds compared by name, with rows that add up to the two files' difference.
- **`a-size-build-without-a-feature` is settled:** `size --features` and `--no-default-features` (the thirteenth tooling step) are what it asked for.

[testing-and-ci.md](../../../testing-and-ci.md) has both commands, "The size of what is about to merge" and "Two binaries' symbols compared".

## Measured

`size --stack 188 worktree-step-size-z-sizes`, on the reference machine, 2026-12-23, in a copy of the tree with no `.git` (`GH_REPO` set), about 2 min 10 s a build:

| After | Commit | Its base | Bytes | MiB | Change | Room |
|---|---|---|---:|---:|---:|---:|
| `main` | `15d558da` | - | 20405760 | 19.46 | - | 0.54 MiB |
| + #188 | `ff73f912` | current main | 20409856 | 19.46 | +4096 | 0.54 MiB |
| + worktree-step-size-z-sizes | `d0b1d037` | 1 commit behind main | 19533312 | 18.63 | -876544 | 1.37 MiB |

`size` alone gave `main` the same 20,405,760 bytes on that machine; a hosted runner's record is 20,426,232, 20,472 more.

`size --symbols --against 15d558da --at 09bfe392` (a branch that builds more of the crates for size), on the same machine: 25 symbols listed and 12,429 more in four rows, 5,019,460 and 5,258,881 bytes in no symbol, and a total of -876,544, the two files' difference. The largest: `cineris_core::assemble::assemble` +62,888, `Core::handle_op`'s closure +51,573, `cineris_rpc`'s `Connection::run` -26,190 (gone).

## The independent review

| Finding | Done |
|---|---|
| `--symbols` built both trees in one folder, where cargo judges a build script by its file's date: the second tree could be built with the first's | A folder for each side |
| A pull request that has merged was a row of +0, or "does not apply": a rebase merge writes its commits again, and the look was for the same commits | A commit whose change is there already is left out, as `git rebase` leaves it out; `combine`, which shares the code, gains it too |
| A pull request built on another in the stack was a conflict when the other changed a line twice | The same |
| The stack's test was ignored on Windows with a reason that said the nightly ran it, and it did not | It is in the nightly's list |
| A failing git after some rows lost them; with `.` the closing hint named a command that a runner refuses | The rows are kept; no hint |
| `ci-log` did not name a test tried again that ended on a signal or a failing leak: nextest writes those statuses short | Any status of a further try that is not a pass is a failure |
| A desk's size is 20 KB under a runner's | Said in testing-and-ci.md |
| Round 2: a build of this checkout after one with `--at` used that commit's folder, where the checkout's build script can be the older file and so read as unchanged | The checkout has a folder of its own |
| Round 2: the system half of a final run's Windows A/B was placed on no system, so its failures were not compared with `main`'s | It is Windows' |
| Round 2: `try-result`'s verdict on what it found before the jobs could be lost when this branch met pull request 2 | The part that reads the jobs is given what was found before them. After the rebase the whole way from the halves to the end is one function (`try_result::report_run`), and a test walks it with a final run whose jobs are green and whose A/B did not pass |
| Round 2: a pull request of several commits that merged as one is not known again | Said in testing-and-ci.md |

The breaks are in `mutations/tooling-14-size.breaks`; all of them were caught on a runner (run 51490997378). The stack's test, which Windows' blocking job leaves to the nightly, passed on a Windows runner (run 51479658621).

On a Linux runner, with `main` at 60a1e2e1 (run 51491000695): `main` 20,446,712 bytes, 520 under the 19.5 MiB line, and 19,566,072 with `worktree-step-size-z-sizes` on top, 880,640 fewer.

`combine.rs` is not on the list of files that take a pull request's size (`.github/actions/changes`): `--stack` uses it, and the size job does not run `--stack`.
