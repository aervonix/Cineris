# Signed approvals, part: the default list

On Windows `cineris_sandbox::harden` closes the harness's process and its threads to the user's other programs. A worker the system made in the process after it closed, the loader's or the thread pool's, kept the token's default access list for its life, which on an ordinary user's machine gives the user every right on it, setting its context included (the open item this part closes, found in the signed approvals step's final run on the runners). **The owner chose route (B) on 2026-12-05** ([decision 0046](../../../decisions/0046-the-harness-closes-its-token-s-default-list-and-starts-every-process-under-an-impersonation.md)): the token's default list becomes the closed one, and every process and pipe the harness makes is made under an impersonation of a duplicate of the token that has the original list.

## What was built

- **`cineris_base::start`**, the harness's one start and pipe, in the lowest crate every start site shares ([architecture/01-workspace.md](../../../architecture/01-workspace.md)):
  - `close_default_list(closed)` keeps a handle to the process's token (query, duplicate, adjust default) and its original default list, once, then sets the closed list. `default_list_closed()` says whether it did.
  - `spawn(command, flags)` and `spawn_suspended(command, flags)`: the site's own creation flags (`Flags::NONE`, `Flags::NO_CONSOLE`, `Flags::windows(raw)`) with `CREATE_SUSPENDED` added. Once the list is closed, the start is made while the starting thread impersonates a duplicate of the kept token whose default list is the original (any earlier impersonation of the thread is put back after); then the child's own token is given the original list, and `Suspended::resume` lets it run with `NtResumeProcess` on the handle the start gave. A `Suspended` that is dropped ends its child, so a failure after the start ends it. Before the list is closed, and on Linux, it is a plain start.
  - `pipe()`: an anonymous pipe, made under the same impersonation once the list is closed.
  - The caller's flags are put back on its `Command` after the start, since the standard library's flags replace each other and cannot be read.
- **`harden`** on Windows sets the process's list, walks the running threads, and closes the default list with the threads' list. **The loader's callback (`DLL_THREAD_ATTACH`) is gone:** a thread made after the default list is closed is made closed, the system's workers among them, and with no moment between its making and its closing. If the default list cannot be closed, `harden` returns the error, which the binary's start reports.
- **The start sites** moved to it: `cineris-base` `git::start` (`NO_CONSOLE`); `cineris-sandbox` `tree::windows` (`spawn_suspended`, then the job's assignment, then the resume; the old resume of every thread by id is gone, since a closed root's first thread cannot be opened by id), `tree::windows::interrupt` (the helper), `tree::unix`, `tree::guard`, `bare` (its input pipe), `tree::Output::attach` and `attach_split` (their pipes), and `session`'s test helper; `cineris-tools` `process::brief::run` (`NO_CONSOLE`) and `process::build_command` (its pipe); `cineris-core` `mcp::process` (its input pipe; its start is a tree's); `cineris-tui` `external::run` (the editor keeps the console); and `cineris-term`'s pty start (Linux, the test kit's).
- **The lint:** `clippy.toml` refuses `std::process::Command::spawn`, `output` and `status`, tokio's three, and `std::io::pipe`. The exceptions are `allow`s with a reason: the wrapper's own two starts, and test files that start a program of their own.

## The starts and pipes found

Searched for `Command::new`, `.spawn(`, `.output(`, `.status(`, `CreatePipe`, `CreateProcess`, `io::pipe` and `Stdio::piped` across the workspace.

| Where | What | Verdict |
|---|---|---|
| The nine sites of the brief | Starts and their pipes | Moved to `start` |
| `cineris-term` `sys::unix` pty start | A start, Linux only | Moved (the lint) |
| `cineris-term` `sys::windows` (ConPTY) | `CreateProcessW`, `CreatePipe`: the test kit's pseudo-console, never in the product | Left: the tests run it unhardened |
| `cineris-cli` `launch::become_command` | `exec` on Linux, not a start | Nothing to do |
| Tests: `cineris-cli` workspace, `cineris-base` hook and nofollow, `cineris-sandbox` unfollowed, `cineris-ext` and discover, `cineris-llm` fetch | Starts of the test's own, in unhardened test processes | Left, each with an `allow` or `expect` and its reason |
| `Stdio::piped()` at a start | The pipe is made inside the start, under the impersonation | Covered |

## Named objects and pipes: the harness's own and its dependencies'

An object the harness makes without a list of its own takes the closed default list. One it makes and never opens again by name works; one it opens again (a pipe's other end, a named object) is refused.

| Where | What | Verdict |
|---|---|---|
| `cineris-rpc` named pipe | Made with a list of its own | Unaffected |
| `cineris-sandbox` session's named job | Made with a list of its own | Unaffected |
| `cineris-base` private files and folders | Lists of their own; folders give theirs to what is made in them | Unaffected |
| `cineris-term` `CreateEventW` | Unnamed, never opened again | Unaffected |
| tokio named-pipe client | Opens a pipe another harness made, with that pipe's list | Unaffected |
| tokio and mio | I/O completion ports, sockets through AFD; no pipes in the product (tokio's `process` feature is off) | Unaffected |
| socket2 | Sockets, opened once | Unaffected |
| memmap2 | Unnamed mappings of files | Unaffected |
| getrandom | `ProcessPrng`, no object | Unaffected |
| walkdir, ignore, same-file, the file watch | Files the user's folders give lists to | Unaffected |
| rustls-platform-verifier (schannel, CryptoAPI chain building) | Uses system services over RPC | Not seen to break; not run under the closed list on a runner |
| windows-native-keyring-store (Credential Manager) | Talks to the credential service over RPC | Not seen to break; not run under the closed list on a runner |

## Files and folders

A file or folder the harness makes takes its folder's inheritable entries where the folder gives any, and the closed default list where it gives none. `default_list::sys_a_file_takes_its_folders_list_or_the_closed_one` measures both under a standard user's token: in a folder that gives its contents an entry, the file is written, read, and opened again; in a folder that gives nothing, the file is written through the handle that made it, and opening it again by name is refused (error 5). Every folder Windows makes gives something to inherit, and the harness's own private folders have lists of their own, so only a folder whose list was set by hand without an inheritable entry is such a folder. Stated in [security.md](../../../security.md), section 3; not fixed.

## What a command is now

A command's root process and first thread keep the closed list (the creator's handle has every right but `WRITE_DAC` and `WRITE_OWNER`, which the closed list's `OWNER RIGHTS` entry takes from the owner, so their lists cannot be set afterwards). The user's other programs may wait on the root and suspend it, nothing else. What the root starts has the user's lists. Nothing of the harness opens its own direct children by id for more than that:

- **The job's member check** (`tree::windows`'s `others_running` and `has_exited_by_id`) opens members by id for `SYNCHRONIZE` and the limited questions. Members are the root's descendants, which have the user's lists; the root itself is known by the handle the start gave. Tested: `default_list::sys_the_interrupt_and_the_member_check_work_under_the_closed_list`.
- **The guard of decision 0030** signals a process group on Linux; on Windows the tree's job ends the tree.
- **The interrupt helper** attaches to the command's console (`AttachConsole`, which asks no right of the process) and sends Ctrl-Break to its group. Tested by the same test.
- **The old resume of a suspended tree** walked every thread of the system and opened the child's by id. A closed root's first thread cannot be opened by id, so it was replaced by `NtResumeProcess` on the creator's handle.
- **An approving subcommand's check of its line of parents** asks each parent the limited questions; a command's root refuses them, so the line ends there, and the session's harness is found by its named job. Tested: `default_list::sys_a_commands_own_child_is_known_to_be_under_the_session`.

## Tests

The tests of `cineris-sandbox`'s `default_list` run a harness role under a standard user's token made as the probe made it (Medium integrity, Administrators deny-only, privileges removed but change-notify, the user as owner, the user's default list), since a runner's administrator token hides every failure of a closed list. The test grants that user the window station `WinSta0` and its `Default` desktop first.

| Test | What it holds |
|---|---|
| `sys_each_kind_of_start_is_an_ordinary_process_under_the_closed_list` | A plain pipe is refused under the closed list (the control); `start::pipe` works; a start through `start::spawn` and through a `Tree` each gives a child that opens its own token, has the original default list, makes a semaphore its own child opens, sends its output through its pipes; the root by id gives only `SYNCHRONIZE` and `PROCESS_SUSPEND_RESUME`; the harness's handle opens it as before |
| `sys_no_thread_of_the_harness_is_open_while_it_starts_children` | 40 starts while a thread makes pool work and threads; after each start, no thread of the harness opens for set or get context, suspend or `WRITE_DAC` |
| `sys_git_shells_and_aliases_run_under_the_closed_list` | The harness's own git; a `cmd` pipeline; PowerShell; Git for Windows' `bash` pipeline where present; `winget.exe --version` through its app execution alias where present |
| `sys_the_interrupt_and_the_member_check_work_under_the_closed_list` | Ctrl-Break through the helper ends a command that listens; the member check sees and ends a stubborn grandchild |
| `sys_a_file_takes_its_folders_list_or_the_closed_one` | Above |
| `sys_a_commands_own_child_is_known_to_be_under_the_session` | Above |

`cineris-cli`'s `hardened::sys_the_binary_closes_the_systems_workers_too` lost its `#[ignore]` and judges every thread of `serve --stdio`, the system's workers included; `sys_the_binary_closes_its_own_process_and_every_thread` passes over none, and a thread is probed once (the second asking, for the moment before the loader's callback, is gone with the callback).

## Measured

`perf_a_start_with_the_default_list_closed` (`cineris-sandbox`, `cargo xtask perf -p cineris-sandbox`) times 200 starts of a program that ends at once with the list open, then 200 with it closed, in one process.

On a hosted Windows runner (`try` run 47585156643, `perf -p cineris-sandbox`, release build): **a start costs 64 µs more with the list closed**, median 1089 µs against 1024 µs open (200 starts each of `cmd /d /c exit 0`). `harden` itself, the closing of the default list included, takes 8.4 µs (`harden.call`). A tree of one command from start to end is 12.8 ms median, and an interrupt to the command's end 6.5 ms.

**Start-up** against `main` (1f19c8a9) on one runner (`try` run 47585154863, `startup`, `dist`, 5 rounds of 30): every measurement within noise, from −0.9% to +0.8% (`cineris --version` 7.79 ms against 7.72 ms; headless `cineris -p` to its request 28.99 ms against 28.80 ms).

**On `main` at 43d19d6c** (try runs 47618381897, 47618383812 and 47621410210, the final 47618379873): start-up within noise on every row of both systems (headless `cineris -p` to its request 18.79 ms against 18.58 on Windows, 14.33 against 14.08 on Linux); the Linux binary the same size as `main`'s (20,426,232 bytes), the Windows one 11,264 bytes larger (25,163,264, 24.00 MiB of 25); the Windows system tier 2.6 s longer on one runner (96.4 s against 93.8, the nine `default_list` tests among the 336), unit and integration unchanged.

## Runs on the runners

| Run | What | Result |
|---|---|---|
| 47585148962 | Every Windows test, at 8888aed2 | Two failures, both of the tests themselves, fixed in the next commit: `default_list`'s grandchild's answer was read from the test runner's first line, and `harden::sys_a_closed_process_keeps_out_another_process_of_its_user` expected a command it started to be as open as any process of the user, where it is now a closed root (above) |
| 47585150731 | `stress -p cineris-cli --count 30 --cores 2 --load 6`, `hardened::` | Both tests, the system's workers judged, passed all 30 times under load |
| 47585152755 | `stress -p cineris-sandbox --count 20 --cores 2 --load 6`, `default_list::`, `harden::`, `tree::` | 26 of 28 tests passed all 20 times; the same two, every time |
| 47585154863 | `startup`, `dist`, against `main` | Within noise |
| 47585156643 | `perf -p cineris-sandbox` | Above |
| 47587837764 | Every Windows test, at 2932a64c | One failure, now and then: `default_list::sys_the_interrupt_and_the_member_check_work_under_the_closed_list` counted 2 processes left where the command left 1 |
| 47587839640 | `stress -p cineris-sandbox --count 20 --cores 2 --load 6`, `default_list::`, `harden::`, at 2932a64c | Every test 20/20, the two fixed tests among them |
| 47589856850 | 200 rounds of the interrupt test under load, at c3ea0c69 (what was near the command) | 1 of 200 failed; the processes near the command were open to the harness, so no closed console host was the cause; the second member had gone by the snapshot |
| 47591162681 | 200 rounds of `tree::sys_a_detached_process_the_command_left_is_counted_and_killed` under load, on `main`'s code | 200/200: the plain member check, run by an elevated test process, does not show it |
| 47591165194 | The same, on this branch | 200/200 |
| 47593739354 | 200 rounds of the interrupt test under load, at 722326ce (what the check found of each member) | 1 of 200 failed: **the cause.** The command's console host was ending: it opened, it was not yet signalled, and only Windows' own form of its program's name answered (the usual form: error 5, as the console part recorded). But the closed harness had not learned that form of the console host: asked by the volume's letter (`QueryDosDeviceW`), it got nothing. So the host was counted. Fixed: the form is now learned from the file itself (`GetFinalPathNameByHandleW` with the volume's device), with the letter's device as the fallback; `default_list::sys_a_closed_harness_knows_the_console_host_in_windows_own_form` holds it without the race |
| 47595128576 | 200 rounds of the interrupt test under load (`--cores 2 --load 6`), at 5d095a6e (the console host's form learned from its file) | 200 of 200 passed |
| 47595131053 | Every Windows test, at 5d095a6e | Every test passed |
| 47595133242 | `default_list::sys_a_closed_harness_knows_the_console_host_in_windows_own_form`, at 5d095a6e | Passed: the closed standard user's harness knows the console host's own form |
| 47600037820 | `mutate signed-approvals-default-list --jobs 2`, on #178 | 3 of 5 caught; `a-start-not-impersonated` and `a-pipe-made-under-the-closed-list` did not build (`Ok(())` with no error type): their `replace` now names it |
| 47600431373 | The same, after that | 4 of 5 as listed; `a-pipe-made-under-the-closed-list` was caught, by the starts' test and a command's own child's, but its list named the shells' test too, whose pipes are made inside the start: the list now names the two that catch it |
| 47600910337 | The same, after that | **All 5 caught**, each by the tests its list names |
| 47618379873 | The final, on `main` at 43d19d6c (after the anchor's pull request) | Passed: every Windows and Linux 22.04 test; the Windows A/B below |
| 47618385714 | `mutate signed-approvals-default-list`, on `main` at 43d19d6c | **All 5 caught**, as listed |

## Left open

- Credential Manager and the platform's TLS verifier were not run under the closed list on a runner; they use system services, and nothing in them is known to make and reopen an object in the harness's process.
- A command's root process is closed to the user's own tools (a task manager, a debugger); route (d1) of the decision would lift it at the cost it states.
- Many product modules allow `clippy::disallowed_methods` module-wide for blocking I/O, so the new lint does not reach inside them; a start written there plainly would pass the lint, though not the tests of the closed list.
