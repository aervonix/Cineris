# The thirteenth tooling step, part F: what a break needs

Item 6 of the step, its first half (A): a break says what the machine must have to judge it. One sentence a line.

## What was built

- A break may say `needs:`, one or more of `user-namespaces`, `landlock>=N`, `btrfs`, `windows-admin` and `sudo-on-runner`, separated by commas, each of which must be met; one of them may be alternatives separated by `|`, any of which meets it.
- An unknown need, a need given twice and an empty `needs:` are errors naming the break, its line and the accepted words, which `mutate --check` and `check` report.
- `--break` takes `--needs NEEDS`, as a list's `needs:`.
- `xtask/src/mutate/needs.rs` has a probe for each need, run at most once in a run and only when a chosen break has the need:
  - `user-namespaces` reads the kernel's switches that hold unprivileged user namespaces back (AppArmor's, Debian's, the count), then runs `unshare -Urm true` in a child process;
  - `landlock>=N` asks the kernel with `landlock_create_ruleset` and its version flag, through `python3 -I` and `ctypes` in a child process, since `xtask` has no unsafe code and no `libc`: without `python3` the need is not met, and any failure to ask is not met, never met;
  - `btrfs` asks `stat -f -c %T` of the temporary directory and the tree;
  - `windows-admin` asks `net session`;
  - `sudo-on-runner` needs `GITHUB_ACTIONS` to be `true` or `CINERIS_TEST_ROOT_NAMESPACE` to be `1`, as the sandbox's tests read them to take root, and `sudo -n true` to succeed.
- `CINERIS_NEEDS_OVERRIDE="landlock=4,user-namespaces=no"` gives probes' answers in their place; the tests give the same text to `Probes::with_override` and run no probe.
- A break whose needs are not met here is not built or run: it is said in a block of its own before the run, with what it lacks and the `try` command for the first hosted runner that has every need, or the machine it needs where none has.
- The report's line counts such breaks on their own (`…, 2 flagged, 1 not judged here.`); they are neither good nor flagged, and the exit status is as if they were not there.
- A run that ends with breaks not judged says so on its last line, whatever its status; a run whose every chosen break is not judged runs nothing and fails, as a run whose every break is of the other system does: a run that judged nothing is no pass.
- A share of a run probes its own machine and keeps the breaks it could not judge, and why, in its record; the gathering says and counts them as the run whole does, and names shares whose machines differed in what the breaks need.
- `needs` is not part of what a break does: a result is kept without it, so adding `needs:` to a break keeps its result, and `--changed` does not count it as changed.
- The seeds:
  - `step-26/signals-not-scoped` needs `landlock>=6`: on `ubuntu-22.04`'s Landlock 4 the code it breaks never runs;
  - `sandbox-fixes/a-closed-mount-granted`, `a-bind-of-dev-not-closed` and `the-mount-table-not-read`, the three breaks `confined::sys_a_bind_of_dev_elsewhere_is_left_out` catches, need `user-namespaces | sudo-on-runner`: the test makes its mount namespace as an unprivileged user, or as root through `sudo` on a CI runner, and skips where it can do neither.
  - No other break of `mutations/` was found to depend on the machine: the lists and the step records were searched for breaks not caught on one runner, skipped tests, AppArmor, Landlock 4, btrfs and elevation.

## Measured

- **On the reference machine** (Linux 6.18 under WSL 2, Landlock 8, no AppArmor switch, `python3` 3.12): `cargo xtask mutate step-26/signals-not-scoped sandbox-fixes/the-mount-table-not-read` probed both needs as met, ran both, and both were caught by the tests their lists name ("2 break(s): 2 did what the list expects, 0 flagged."), exit 0.
- **The same machine told it has Landlock 4** (`CINERIS_NEEDS_OVERRIDE=landlock=4 cargo xtask mutate step-26/signals-not-scoped`): nothing was built or run; the run said "not judged here: needs landlock>=6 (the kernel has Landlock ABI 4)", named `-f os=linux` as where it can be judged, ended with the line that says one break was not judged, and exited 0.
- **The breaks of this part:** the 17 under `# Part F` in `mutations/tooling-13.breaks`, and the two earlier breaks whose code this part moved (`tooling-13/share-told-another-choice`, `tooling-7/mutate-of-other-system-breaks-alone-passes`), were each caught by the tests they name, on the reference machine ("19 break(s): 19 did what the list expects, 0 flagged.").
- **`xtask`'s tests:** 1,042, every one passed.
- **What a probe costs** was not timed: each is one short child process, run once in a run and only for a need a chosen break has; a run whose breaks need nothing runs none.

## The review

To be filled by the session.
