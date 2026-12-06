# 0044: The harness closes its token's default list and starts every process under an impersonation

- **Status:** Accepted by the owner on 2026-12-05
- **Date:** 2026-12-05

## Context

On Windows `cineris_sandbox::harden` closes the harness's process and each of its threads to the user's other programs ([security.md](../security.md), section 3). It gave a thread made later its list in a callback the loader runs in every new thread. The loader does not run that callback in its own workers, and the system made one in the process after it closed in 59 of 60 starts of `serve --stdio` on a loaded runner. Such a worker kept the token's default access list for its life. On an ordinary user's machine that list gives the user every right, setting the thread's context included, so code of another program's choosing could run inside the harness, where the person's password and key are. The signed approvals step's final run found it, and the open item that tracked it named three ways to close it.

The token's default list closes it: every thread made after the list is set, the system's workers included, is made closed. But every process the harness starts, and every object made without a list of its own, copies the default list. A command started plainly under it cannot open its own token, make a named object or use its pipes, and the harness's own `CreatePipe` fails. So the change needs a way to start processes, and to make pipes, that gives them the user's original list.

## Options

Measured on the hosted Windows runners (Server 2025) under a standard user's token made for the purpose (Medium integrity, Administrators deny-only, privileges removed), alone and under `stress --cores 2 --load 6`:

| | What it does | Measured |
|---|---|---|
| **(d1)** A start of the harness's own, `CreateProcessAsUserW` with a duplicate of the token whose default list is the original | The child is ordinary, its root process and first thread included; about 4 µs per start | App execution aliases (`winget.exe`, Microsoft Store Python) fail to start (error 1920). It needs a port of the standard library's quoting (`cmd.exe`'s rules included), environment block and program search, and the duty to follow their security fixes |
| **(B)** The standard library's `Command`, the start made while the starting thread impersonates a duplicate of the token whose default list is the original, suspended; the child's token's default list set back; then resumed | The child is ordinary but for its root process and first thread, which keep the closed list; Git for Windows' `bash`, PowerShell, `cmd` pipelines and aliases run; 50 to 90 µs per start on a start of about 1.2 ms. A pipe made under the same impersonation works | The root's list cannot be set afterwards: the closed list's `OWNER RIGHTS` entry takes `WRITE_DAC` from the creator's handle |
| Parallel loading off (`MaxLoaderThreads`) | An administrator's registry value for every program of the name | Closes the loader's workers only, not the thread pool's |
| A second walk of the threads before each start and each prompt | Narrows the window | Leaves a worker open while a command runs |
| The harness's own list swapped around each start | | A worker made in that moment stays open |

## Decision

Route (B). `cineris_sandbox::harden` sets the token's default list to the threads' closed list, through `cineris_base::start::close_default_list`, which first keeps a handle to the token and the original list. Every process and every pipe the harness makes goes through `cineris_base::start` (`spawn`, `spawn_suspended`, `pipe`): the start is made suspended while the starting thread impersonates a duplicate of the kept token whose default list is the original; the impersonation ends; the child's token's default list is set back to the original; and the child is resumed with `NtResumeProcess` on the handle the start gave. On any failure after the start the child is ended. A pipe is made under the same impersonation. The workspace's lints refuse the standard library's `spawn`, `output` and `status`, tokio's, and `std::io::pipe` outside it. The loader's callback is gone: the default list covers every thread made after it.

## Why

1. It closes every thread made after `harden`, the system's included, from its making, which no other way does.
2. It keeps the standard library's `Command` at every start site: no port of quoting and program search, whose security fixes would have to be followed by hand.
3. App execution aliases run.
4. Its cost is small beside a start: 64 µs on a start of about a millisecond on a hosted runner, and start-up within noise of `main` (the part record has the runs).

## What is given up

- **A command's root process and its first thread keep the closed list.** The user's other programs may wait on them and suspend them, nothing else: a task manager cannot end them, a debugger cannot attach, and the limited questions are refused. The harness keeps the handle the start gave, and its stop and its job end them; what the root starts has the user's own lists. An approving subcommand's check of its line of parents ends at a command's root and finds the session by its job.
- **A file or folder the harness makes in a folder that gives nothing to inherit takes the closed list.** Windows' own folders all give something to inherit; only a list set by hand without one makes such a folder.
- `NtResumeProcess` is an undocumented call of ntdll's.

## Revisit when

- The standard library's `Command` can give a process its security attributes at its making, which would let the root take the user's list too.
- The owner wants a command's root open to the user's own tools: (d1) then, with its port and its refused aliases.
- A dependency is found that makes a pipe or a named object and opens it again in the harness's process.
