# Answered in the sandbox fixes, on 2026-12-04

A fix outside the numbered steps, given by the maintainers. On 2026-12-03 the maintainers surveyed what a command confined by the Linux sandbox could still reach. The survey ran at Linux 6.18 with Landlock 7 and found six holes; this change closes them. What changed, and why, is in [decision 0032](../../decisions/0032-what-the-linux-sandbox-needs.md), "After the sandbox fixes". This page is the record: what was measured, the reviews, and the breaks.

## The settled questions

- **`sandbox.sysv_ipc` is classed by its value**, a rule of its own (`ByAllowing`). A project's `false` is a preference; `true` widens access and waits for trust. A class that ignores the value would also hold a project's `false` back for trust, and would refuse a custom command's profile that turns it off. Settled by the maintainers on 2026-12-04.
- **The lease's `sysv_ipc` is written only when true, and no capability was added.** A reader that does not know the field refuses only a lease that allows System V IPC, so the change fails closed. Every other lease is written as before, and the golden transcript is untouched. [11-rpc-protocol.md](../../architecture/11-rpc-protocol.md) records the exception. Settled by the maintainers on 2026-12-04.
- **Who follows the setting:** the session's own commands and hooks. The harness's git, extensions' programs and MCP servers stay refused.
- **Locks are a stated limit.** `flock` and POSIX record locks are left alone: seccomp cannot see a path, and cargo, git and npm lock files in the workspace.

## The survey, before and after

The maintainers' survey is a throwaway test that runs a confined command under a session's policy and prints what each try reached. It ran on the reference machine (Linux 6.18, Landlock 7):

| Try | Before | After |
|---|---|---|
| An extended attribute of a file outside, by `setxattr` | refused | refused |
| The same by `setxattrat` (Linux 6.13) | **set** | refused |
| A POSIX ACL on that file, by `setxattrat` | **set** (the file's mode read 646) | refused |
| The niceness of a process outside | **set** | refused |
| The CPUs of a process outside | **set** | refused |
| A System V segment | **made** | refused |
| A POSIX message queue | refused | refused |
| Another process's environment or memory | refused | refused |
| A terminal the person types on (`/dev/pts/N`) | **read what was typed** | refused |
| A `flock` on a file outside | taken | taken (a stated limit) |
| A signal to a process outside | refused | refused |
| `F_SETOWN` toward a process outside | set, and nothing reached it | the same |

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

## Breaks

[mutations/sandbox-fixes.breaks](../../../mutations/sandbox-fixes.breaks). The step-26 breaks of the seccomp filter now point at its new module, `confine/filter.rs`.
