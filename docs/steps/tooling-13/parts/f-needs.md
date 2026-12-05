# The thirteenth tooling step, part F: what a break needs

Item 6 of the step, its first half (A): a break says what the machine must have to judge it. One sentence a line.

## What was built

- A break may say `needs:`, one or more of `user-namespaces`, `mount-namespaces`, `landlock>=N`, `btrfs`, `windows-admin` and `sudo-on-runner`, separated by commas, each of which must be met; one of them may be alternatives separated by `|`, any of which meets it.
- An unknown need, a need given twice and an empty `needs:` are errors naming the break, its line and the accepted words, which `mutate --check` and `check` report.
- `--break` takes `--needs NEEDS`, as a list's `needs:`.
- `xtask/src/mutate/needs.rs` has a probe for each need, run at most once in a run and only when a chosen break has the need:
  - `user-namespaces` runs `unshare --user true` in a child process, as the test that needs it asks;
  - `mount-namespaces` runs `unshare -Urm true`, as the bind test asks, and where it fails names the kernel's switch that holds it back (AppArmor's, Debian's, the count) in its reason;
  - `landlock>=N` asks the kernel with `landlock_create_ruleset` and its version flag, through `python3 -I` and `ctypes` in a child process, since `xtask` has no unsafe code and no `libc`: without `python3` the need is not met, and any failure to ask is not met, never met;
  - `btrfs` asks `stat -f -c %T` of the folder `CINERIS_TEST_TMPDIR` names, alone, when it is set, as that is where the tests' folders go; otherwise of `mutate`'s own folder under the target directory, the temporary directory and the tree;
  - `windows-admin` asks `net session`;
  - `sudo-on-runner` needs `GITHUB_ACTIONS` to be `true` or `CINERIS_TEST_ROOT_NAMESPACE` to be `1`, as the sandbox's tests read them to take root, and `sudo -n true` and `setpriv --version` to succeed, as the test asks both; `sudo -n` can succeed on cached credentials and fail later in the run, so a desk's answer is not a runner's.
- `CINERIS_NEEDS_OVERRIDE="landlock=4,user-namespaces=no"` gives probes' answers in their place; the tests give the same text to `Probes::with_override` and run no probe.
- A break whose needs are not met here is not built or run: it is said in a block of its own before the run, with what it lacks and the `try` command for the first hosted runner that has every need, or the machine it needs where none has.
- The report's line counts such breaks on their own (`…, 2 flagged, 1 not judged here.`); they are neither good nor flagged, and the exit status is as if they were not there.
- A run that ends with its report and had breaks not judged says so on its last line; a run that stops on an error ends with its error; a run whose every chosen break is not judged runs nothing and fails, as a run whose every break is of the other system does: a run that judged nothing is no pass.
- A share of a run probes its own machine and keeps the breaks it could not judge, and why, in its record; the gathering says and counts them as the run whole does, and names shares whose machines differed in what the breaks need.
- `needs` is not part of what a break does: a result is kept without it, so adding `needs:` to a break keeps its result, and `--changed` does not count it as changed.
- The seeds:
  - `step-26/signals-not-scoped` needs `landlock>=6`: on `ubuntu-22.04`'s Landlock 4 the code it breaks never runs;
  - `sandbox-fixes/a-closed-mount-granted`, `a-bind-of-dev-not-closed` and `the-mount-table-not-read`, the three breaks `confined::sys_a_bind_of_dev_elsewhere_is_left_out` catches, need `landlock>=3, mount-namespaces | sudo-on-runner`: the test makes its mount namespace as an unprivileged user, or as root through `sudo` on a CI runner, and skips where it can do neither, or where Landlock is below 3;
  - `step-26/user-namespaces-allowed` and `step-26/seccomp-not-applied`, caught by `sys_a_new_user_namespace_is_refused`, need `landlock>=3, user-namespaces`: the test skips where `unshare --user true` fails;
  - every other break whose `caught-by` names at least one test that skips below Landlock 3 needs `landlock>=3`: the sandbox's confined tests, the bare child's launched test, and the core's tests that return early when the sandbox does not enforce (its sandbox, harness `git`, programs, hooks, commands, checks, adversary and MCP servers' tests). That is 147 breaks in 12 lists: `sandbox-fixes` 17, `security-fix-3` 36, `signed-approvals-process-hardening` 1, `step-12-redecide` 1, `step-13a-fixes` 1, `step-15-fixes` 1, `step-26` 26 (and `signals-not-scoped`, which keeps `landlock>=6`), `step-26-fixes` 5, `step-28` 43, `step-29-bare-child` 2, `step-30-pr1-process-config` 12, `stop-ends-turn` 2;
  - none of them is `os: windows`, and none is caught by a test that runs on Windows: the tests they name build only on Linux;
  - a test of `xtask` (`mutate::needs::skips`) reads the test functions of `cineris-sandbox`, `cineris-core` and `cineris-cli` from their source, token by token, and finds the 94 that return early without Landlock, a user namespace or a mount namespace; it then holds every break of every list to exactly what the tests it names need, both ways: a break that names one needs it, and a break that names none does not;
  - breaks whose tests skip on things no need covers (Windows' right to make symbolic links, root, a second user through `sudo`, `ptrace`, a missing `git` or `setsid`) are known and not covered by this part.

## Measured

- **On the reference machine** (Linux 6.18 under WSL 2, Landlock 8, no AppArmor switch, `python3` 3.12): `cargo xtask mutate step-26/signals-not-scoped sandbox-fixes/the-mount-table-not-read` probed both needs as met, ran both, and both were caught by the tests their lists name ("2 break(s): 2 did what the list expects, 0 flagged."), exit 0.
- **The same machine told it has Landlock 4** (`CINERIS_NEEDS_OVERRIDE=landlock=4 cargo xtask mutate --minutes 0 step-26/signals-not-scoped`, run again after the review): nothing was built or run; the run said "step-26/signals-not-scoped (mutations/step-26.breaks:73) not judged here: needs landlock>=6 (the kernel has Landlock ABI 4)", named `-f os=linux` (ubuntu-24.04) as where it can be judged, and ended "every break chosen (1) needs what this machine has not, so none was judged here: judge them where they can be, as said above. This is not a pass.", exit 1. (Before the review it exited 0; the refusal of a run that judged nothing came after that measurement.)
- **The breaks of this part:** the 17 under `# Part F` in `mutations/tooling-13.breaks`, and the two earlier breaks whose code this part moved (`tooling-13/share-told-another-choice`, `tooling-7/mutate-of-other-system-breaks-alone-passes`), were each caught by the tests they name, on the reference machine ("19 break(s): 19 did what the list expects, 0 flagged.").
- **The review's breaks:** the six of round 1 under `# Part F`, and `tooling-12-c/review-budget-counts-the-other-system`, whose code round 1 moved, were each caught by the tests they name, on the reference machine ("7 break(s): 7 did what the list expects, 0 flagged.").
- **Round 2's breaks:** the six under `# Part F` that break each direction of the check and the reading of `enforcing_here()` were each caught by the tests they name, on the reference machine ("6 break(s): 6 did what the list expects, 0 flagged."); round 1's `needs-confined-test-list-unread` went with the list it broke.
- **`xtask`'s tests:** 1,049 after round 2, every one passed; `mutate --check` finds every one of the 6,039 breaks in `mutations/` applies.
- **What a probe costs** was not timed: each is one short child process, run once in a run and only for a need a chosen break has; a run whose breaks need nothing runs none.
- **On the runners** (2026-12-05, at 061d6abe; `try --command "mutate step-26/signals-not-scoped sandbox-fixes/the-mount-table-not-read"`):
  - `ubuntu-22.04` (Landlock 4), run 47520947338: `signals-not-scoped` was not built or run: "not judged here: needs landlock>=6 (the kernel has Landlock ABI 4)", with the command to judge it on `ubuntu-24.04`; the bind test caught `the-mount-table-not-read`; "2 break(s): 1 did what the list expects, 0 flagged, 1 not judged here.", and the job passed. Before this part, that runner reported `signals-not-scoped` NOT CAUGHT, a hole in the tests that was the kernel (`docs/steps/sandbox-fixes/answered.md`).
  - `ubuntu-24.04` (Landlock 8, AppArmor's restriction, `sudo`), run 47520956810: both were judged and caught, the bind test taking root through `sudo`; "2 break(s): 2 did what the list expects, 0 flagged."
  - **What it spares:** on a machine that cannot judge a break, the break's build and run (77.6 s for `signals-not-scoped` on the 24.04 runner) and the time a reader spends on a NOT CAUGHT that is not a hole.

## The review

An independent reviewer read the whole diff. Every finding is fixed with a test and a break under `# Part F` in `mutations/tooling-13.breaks`, and every break is caught.

**Round 1:**
1. Only the seeds said what they need, but about 145 breaks are caught only by tests that skip below Landlock 3, and would pass as not caught on such a machine. Now each says `landlock>=3` (counts above, as round 2 corrected them), `user-namespaces` was split from a new `mount-namespaces` so that each asks what its test asks, the bind breaks need `mount-namespaces | sudo-on-runner`, the two breaks of the user-namespace test need `user-namespaces`, and the runners' table sends them where they can be judged; a test reads the lists and holds the confined and bare tests' breaks to it.
2. The record's run with Landlock 4 given in place of the probe was out of date: such a run now refuses and exits 1. It was run again, and its output is above.
3. `sudo-on-runner` did not ask for `setpriv`, which the bind test needs beside `sudo`. It asks `setpriv --version` now, and the docs say `sudo -n` can succeed on cached credentials and fail later.
4. `btrfs` asked the temporary directory and the tree, though the tests' folders go under `CINERIS_TEST_TMPDIR` when it is set. It asks that folder alone then, and otherwise `mutate`'s own folder first.
5. `--budget`'s order line counted breaks that would not be judged here. It counts only those whose needs are met now.
6. The docs said the line about breaks not judged ends a run whatever its status; a run that stops on an error ends with its error. They say so now.

**Round 2:**
1. Three breaks caught only by core tests that return early on `enforcing_here()` were still untagged: `step-26/a-protected-change-does-not-stop-the-turn` (the check's test in `verify`), and `step-28/a-commands-programs-may-write` and `a-second-interrupt-does-not-kill-a-commands-programs` (the commands' test). They need `landlock>=3` now; the count is 147.
2. The list test named only the confined and bare tests, and only asked that a break have at least their needs: a break over-tagged `landlock>=6, btrfs`, and a core break with its tag deleted, both passed. Now the tests that skip are read from the source (every test function whose body returns and calls `enforcing()`, `enforcing_here()`, `detect().assess()` or the adversary's `Reach::run`, or compares `landlock <` an ABI, or asks `--user`, or calls the bind test's `own_mount_namespace`), a function that is not a test and skips the same way fails the test until it is named, and each break must need exactly what its tests need: the Landlock ABI, `user-namespaces` and `mount-namespaces | sudo-on-runner`, each where a test asks it and nowhere else. The review's two cases fail it, as do a need no test asks and the wrong Landlock ABI.
3. This record said "names only" where the rule is "names at least one", named the agent's tests, which do not check that the sandbox enforces, and gave 144 breaks and a test that left the core's out. It says what is built now.
