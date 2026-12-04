# Answered in the sandbox fixes, on 2026-12-04

A fix outside the numbered steps, given by the maintainers. On 2026-12-03 the maintainers surveyed what a command confined by the Linux sandbox could still reach. The survey ran at Linux 6.18 with Landlock 7 and found six holes; this change closes them. What changed, and why, is in [decision 0032](../../decisions/0032-what-the-linux-sandbox-needs.md), "After the sandbox fixes". This page is the record: what was measured, the reviews, and the breaks.

## The settled questions

- **`sandbox.sysv_ipc` is classed by its value**, a rule of its own (`ByAllowing`). A project's `false` is a preference; `true` widens access and waits for trust. A class that ignores the value would also hold a project's `false` back for trust, and would refuse a custom command's profile that turns it off. Settled by the maintainers on 2026-12-04.
- **The lease's `sysv_ipc` is written only when true, and no capability was added.** A reader that does not know the field refuses only a lease that allows System V IPC, so the change fails closed. Every other lease is written as before, and the golden transcript is untouched. [11-rpc-protocol.md](../../architecture/11-rpc-protocol.md) records the exception. Settled by the maintainers on 2026-12-04.
- **Who follows the setting:** the session's own commands and hooks. The harness's git, extensions' programs and MCP servers stay refused.
- **Above the ceiling the answer is `ENOSYS`, not the brief's `EPERM`** (settled by the maintainers on 2026-12-04, after the full review). A C library or a runtime falls back to an older call only on `ENOSYS`, and the main filter judges that call. Docker's profile answered `EPERM` for `clone3` and `faccessat2`, and broke images with glibc 2.33 and 2.34. The three attribute calls keep `EPERM`.
- **The CPUs of another process stay changeable** (settled by the maintainers on 2026-12-04). The brief refused `sched_setaffinity` for any process but the command's own. glibc names a thread by its own id for it, so every thread but the first, and every thread of a child, was refused: OpenMP with `OMP_PROC_BIND` fails at a thread's start. It is allowed, as a stated limit. The full review's first answer allowed `sched_setparam`, `sched_setscheduler` and `sched_setattr` with it; its round found that they set a niceness or `SCHED_IDLE` on any process, and they stay held to the command's own, with `setpriority`, `ioprio_set` and `prlimit64`.
- **btrfs's subvolume, snapshot and defragmentation requests, and fscrypt's policy and key requests, are refused** (settled by the maintainers on 2026-12-04; beyond the survey, found by the full review and its round). This is reasoned from the kernel's source. Seeing it on a btrfs volume is left to step 32 ([outstanding/btrfs-subvolumes-made-from-the-sandbox.md](../../outstanding/btrfs-subvolumes-made-from-the-sandbox.md)).
- **Locks are a stated limit.** `flock` and POSIX record locks are left alone: seccomp cannot see a path, and cargo, git and npm lock files in the workspace.

## The survey, before and after

The maintainers' survey is a throwaway test that runs a confined command under a session's policy and prints what each try reached. It ran on the reference machine (Linux 6.18, Landlock 7):

| Try | Before | After |
|---|---|---|
| An extended attribute of a file outside, by `setxattr` | refused | refused |
| The same by `setxattrat` (Linux 6.13) | **set** | refused |
| A POSIX ACL on that file, by `setxattrat` | **set** (the file's mode read 646) | refused |
| The niceness of a process outside | **set** | refused |
| The CPUs of a process outside | **set** | set (a stated limit, settled after the full review; refused in the survey's run, before it) |
| The niceness of a process outside, by `sched_setattr` | **set** | refused |
| A System V segment | **made** | refused |
| A POSIX message queue | refused | refused |
| Another process's environment or memory | refused | refused |
| A terminal the person types on (`/dev/pts/N`) | **read what was typed** | refused |
| A `flock` on a file outside | taken | taken (a stated limit) |
| A signal to a process outside | refused | refused |
| `F_SETOWN` toward a process outside | set, and nothing reached it | the same |

**On the hosted runners**, the same survey ran before (on `main`) and after, on `ubuntu-24.04` (Linux 7.0, Landlock 8) and `ubuntu-22.04` (Linux 6.8, Landlock 4). The rows that differ from the reference machine, or between the two:

| Try | 7.0 before | 7.0 after | 6.8 before | 6.8 after |
|---|---|---|---|---|
| A terminal the person types on | **read what was typed** | refused | **read what was typed** | refused |
| An extended attribute by `setxattrat`; an ACL by it | **set** (mode 646) | refused | no such call (6.8 has none) | refused |
| The niceness of a process outside | **set** | refused | **set** | refused |
| A System V segment | **made** | refused | **made** | refused |
| The CPUs of a process outside | set | set (a stated limit) | set | set (a stated limit) |
| A signal to a process outside | refused | refused | sent | sent (Landlock 4 has no signal scope; [decision 0032](../../decisions/0032-what-the-linux-sandbox-needs.md)) |

The rest is as on the reference machine: `setxattr`, a POSIX message queue, another process's environment and memory refused; a `flock` taken; `F_SETOWN` set.

## The build tools, confined

Each tool ran under a session's policy (everything read, the workspace and the temporary folder written, the network off) in a throwaway test:

| Tool | The reference machine (6.18, Landlock 7) | The second machine (7.0) |
|---|---|---|
| `cargo new`, `build`, `test` (offline) | passes | passes |
| `git` init, commit, checkout, status | passes | passes |
| `make`, building C | passes | passes |
| `bun test` | passes | passes |
| `pytest` | not installed there | passes |
| `npm test` | its `npm` does not run there outside the sandbox either | passes |
| The repository's `cineris-base` and `cineris-tools` tests, the checkout writable | 781 pass and 25 fail, the same as on `main` | |

The 25 failures on both trees are tests that bind a Unix socket or need a terminal, which the network rule already refused.

## Performance

The launcher's start, on one hosted Linux runner (Linux 7.0, Landlock 8), release build, three rounds of 200 runs each side, against `main` (`perf -p cineris-cli` with `against=main`):

| | `main` | The sandbox fixes |
|---|---|---|
| `bash` alone | 1.04 ms | 1.03 ms |
| Through the launcher | 2.64 ms | 3.15 ms |
| The launcher adds | **1.61 ms** (1.59 to 1.62) | **2.12 ms** (2.12 to 2.17) |

0.5 ms more, about 2.5 ms in all with the runner and the tool against the 5 ms budget. A second run on one runner, with each change turned off by a switch made for it (not merged), put the 0.5 ms on the longer main filter (about 0.3 ms: every call the command makes passes it), the split around `/dev` (about 0.2 ms) and the ceiling's filter (about 0.1 ms); with all three off the launcher added 0.57 ms less than with them on. None is a cheap cut. The maintainers accepted the cost, inside the budget, and left the cut to step 33 ([outstanding/the-seccomp-filter-as-a-tree.md](../../outstanding/the-seccomp-filter-as-a-tree.md)). The rest of `cineris-cli`'s `perf_` tests moved within noise.

## Reviews

**The early review of the terminal fix**, by an independent reviewer who had not seen the reasoning. It ran probes on the reference machine:

| # | Finding | What was done |
|---|---|---|
| 1 | A bind of `/dev` made after a confined command started, under a tree it was granted, is reachable until that command ends. Landlock cannot take a grant back. | Stated, in decision 0032, [security.md](../../security.md) and the module docs. A command started after the bind is planned around it. |
| 2 | A mount point whose name is not UTF-8 made every confined command refuse: the table was read as text. | The table is read as bytes, with a unit test. |
| 3 | A terminal's node made with `mknod` outside `/dev` and outside every closed mount is granted. | Stated, as for 1. A user cannot make one. |
| 4 | Three of the terminal test's paths are refused anyway: by Landlock's scope, or by their modes. Nothing at system level tested a bind of `/dev`. | The test says which paths tell the fix apart. `sys_a_bind_of_dev_elsewhere_is_left_out` was added; it binds in a user namespace of its own where the system allows one. |
| 5 | A terminal named inside `/dev` was known by its name and by a list of major numbers only. | Its class in sysfs is asked too (`/sys/dev/char/M:m/subsystem` leads to `tty`). |

Nothing it tried read a terminal: roots written with `//`, `.`, `..` or a trailing slash, `/dev/char`, `/proc/self/root`, the `ListOnly` grants, or `/proc/<pid>/fd`.

**The full review of the whole change**, by a second independent reviewer:

| # | Finding | What was done |
|---|---|---|
| 1 | The ceiling answered `EPERM`. A C library falls back to an older call only on `ENOSYS`, and Docker's `EPERM` for `clone3` and `faccessat2` broke images with glibc 2.33 and 2.34. | `ENOSYS` above the ceiling, settled by the maintainers. The three attribute calls keep `EPERM`. |
| 2 | btrfs makes a subvolume or snapshot through a descriptor opened only to read the directory, outside Landlock's hooks; so may `FS_IOC_SET_ENCRYPTION_POLICY` act on an empty directory. | Refused by number, settled by the maintainers, with a unit test of the numbers. It is reasoned from the kernel's source; seeing it on btrfs is an open item. A search of the class for other such requests added `EXT4_IOC_MIGRATE`. |
| 3 | Holding `sched_setaffinity` and its kin to the command's own id refused every thread but the first: glibc names a thread by its own id. OpenMP with `OMP_PROC_BIND` fails. The docs' "the C library uses `0`" was wrong. | Allowed again, as a stated limit, settled by the maintainers. A system test sets a thread's CPUs by its id. The docs are corrected. |
| 4 | `same_scope`'s `sysv_ipc` term was tested by nothing. | A test, and a break. |
| 5 | The `ioctl` numbers were written by hand, and the x32 `ioctl`'s rules were not checked against the native ones. | A unit test pins each number to libc's where libc names it, and to the kernel's `_IOC` encoding where it does not. It also checks the x32 rules against the native ones. |
| 6 | ext4's own `EXT4_IOC_SETVERSION` is a second number for `FS_IOC_SETVERSION`. A jump in the ceiling's program too long for a byte was cut to 255, not refused. `fakeroot` needs System V IPC too. | Refused; an error, with a test; named in the docs and the setting's description. |

**The round on the changes since the full review**, by a third independent reviewer. It checked every `ioctl` number against Linux 7.0's headers, walked the ceiling's program by hand, and ran the new system tests:

| # | Finding | What was done |
|---|---|---|
| 1 | With `sched_setattr` and `sched_setscheduler` allowed for any process, a command could set another's niceness or `SCHED_IDLE`, undoing the refusal of `setpriority`. | Held to the command's own again, settled by the maintainers; only `sched_setaffinity` is allowed for any process. |
| 2 | `FS_IOC_REMOVE_ENCRYPTION_KEY` locks a user's encrypted directories; `FS_IOC_ADD_ENCRYPTION_KEY` is the file system's `add_key`; btrfs's defragmentation unshares a snapshot's extents. | Refused by number, settled by the maintainers. The requests looked at and allowed are listed in decision 0032; bcachefs's are added to the open item. |
| 3 | One number, `EXT4_IOC32_SETVERSION`, was checked only by the count. | Pinned. |
| 4 | The ceiling's test counted the process's filters as exactly four, which fails under a container's or a service's filter. | Counted on top of the filters outside. |
| 5 | Where `/dev/ptmx` is a link (in a container), naming it as a root refused the command. | Named only where it is the device. |

**Found by the breaks:** four of the terminal fix's system tests did not tell their break from the fix, though a unit test caught each one. The terminal test now names `/dev/tty` and `/dev/ptmx` as roots. The bind test reads `fuse` through the bind and names roots inside it. Landlock's rules belong to inodes, so a build device is reached through a bind of `/dev` (the bind's `null` is `/dev/null`): that is stated in decision 0032.

## Breaks

[mutations/sandbox-fixes.breaks](../../../mutations/sandbox-fixes.breaks). The step-26 breaks of the seccomp filter now point at its new module, `confine/filter.rs`.

On the reference machine every break of `sandbox-fixes`, `step-26` and `step-26-fixes` was caught by the tests its list names (`cargo xtask mutate sandbox-fixes step-26 step-26-fixes`), once the four system tests above were made to tell their breaks apart. On the hosted runners, `mutate sandbox-fixes step-26 step-26-fixes` ran once step 29's fix of a test that failed under `mutate` with nothing broken was on `main`:

- **`ubuntu-22.04`** (Linux 6.8, Landlock 4): 96 of 97 breaks did what their lists expect. `step-26/signals-not-scoped` is not caught there, as on `main`: Landlock 4 has no signal scope to break.
- **`ubuntu-24.04`** (Linux 7.0, Landlock 8): 94 of 97. The three breaks of the closed trees went uncaught, because `sys_a_bind_of_dev_elsewhere_is_left_out` skipped: that runner's AppArmor holds unprivileged user namespaces back, so CI's Linux job never ran the test either. On a CI runner (`GITHUB_ACTIONS=true`, or `CINERIS_TEST_ROOT_NAMESPACE=1` set by a person who means it), where `sudo` asks for no password, root now makes the mount namespace and the bind, and `setpriv` gives the launcher the test's own user and group again. Elsewhere the test skips and says why: it never takes root because `sudo` happens to work (the maintainers' condition). The three are caught there now.
- **With `cineris-sandbox`'s `backends` turned on in `mutate`'s builds** (#149), the same runs gave the same verdicts on both kernels: no break's verdict changed.
