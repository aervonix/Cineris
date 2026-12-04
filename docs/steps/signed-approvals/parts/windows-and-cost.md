# Signed approvals, part: Windows, and what the tests and start-up cost

An A/B run of the signed approvals against main on a hosted Windows runner (`try` run 46007848036, five rounds on one runner at 8 ms a process start) failed six tests in every round, found each tier's time grown (tier 1 +1.6 s, tier 2 +4.4 s to 59.6 s against a fail line of 60 s, tier 3 +16.1 s), and the start-up of a `dist` build on Windows rose from 7.8 to 20.5 ms for `--version` and from 27.3 to 43.7 ms for the headless run. This part finds the causes, fixes them, and cuts what it can of the cost. The maintainers set the line: tier 3 may grow by about 3 s at most, and no budget is loosened.

## The six tests that failed on Windows

| Test | Cause | Fix |
|---|---|---|
| `commands::sys_a_project_trusted_with_permissions_trust_is_trusted_on_the_next_start`, `commands::sys_permissions_trust_approves_a_projects_extensions_on_a_signed_yes`, `tui::sys_a_never_survives_a_restart_and_permissions_trust_clears_it` | **The product.** While a subcommand holds the terminal for the approvals' password it is in raw mode, and the terminal layer keeps automatic wrap off (`ESC [ ? 7 l`) while taken. What the subcommand wrote then (the project's rules, the extension's hash, "Trusted … with its permission rules and settings as shown above") was cut at the window's edge on every terminal: ConPTY renders what the screen shows, so the test's side never saw the end of a long line, while on Linux the tests read the bytes written and passed. | `print_out` and `print_err` turn wrap on while they write in raw mode and off again after (`in_raw_mode` in `crates/cineris-cli/src/main.rs`). The tests now read the screen across the rows a line was wrapped onto (`Ended::says`), so a line cut at the edge fails them on Linux too. |
| `runs::sys_exit_6_when_an_extensions_host_call_stops_the_last_call_under_fail_on_denial`, `signals::sys_ctrl_break_stops_a_running_extension_command` | **A test helper's assumption.** `Ended::json` looked for the JSON record as one line of the bytes read; ConPTY re-renders, and a record longer than a row came as rows. | `Ended::json` falls back to the screen's rows, joined as the terminal wrapped them. |
| `cineris-sandbox::it harden::sys_a_closed_process_keeps_its_console_from_what_it_starts` (its control: a target that did not close itself was found to have kept nothing) | **A test's assumption.** The probe peeked through every console input among its handle values for the target's marker. A console input handle inherited into a process with a console of its own (`CREATE_NO_WINDOW`) showed nothing of the target's console, so even a target that did not close itself was "none". | The target starts the probe and copies out of it whatever it holds at the value of the target's console input (`DuplicateHandle`), and compares the two objects (`CompareObjectHandles`): what is tested is the inheritance the hardening takes away, which holds for `serve --stdio`'s pipes alike. |

All six passed on a Windows runner: `try` run 47230662463 (`test -p cineris-cli -p cineris-sandbox`), and again in the A/B below.

## The tests' cost

**Argon2 was not it.** Every system test but set-up's and reset's already writes the person's key file in the test's own process at a cost of 64 KiB and one pass (`Machine::person`), and the binary only opens it at the file's own cost. No input was added that lowers a cost: set-up and reset always write the standard cost, and `a_reset_writes_the_standard_cost` still checks it. A key file whose cost or salt was changed, its public key kept, does not open with the right password, and the key it makes is not the person's (`a_lowered_cost_makes_another_key`, extended).

**What was cut:**

- **The trust dialog's tests waited the dialog's rule in full.** After `Trust it`, the password's prompt waits the rule's second after the key that answered the dialog. `tui::sys_a_project_is_trusted_from_its_dialog_and_its_model_is_used` and `tui::sys_a_projects_first_limit_is_listed_and_in_force_once_trusted` went from about 0.5 s to 1.6 s each for that; they, and `tui::sys_a_never_survives_a_restart_and_permissions_trust_clears_it`, now divide the rule's times as the binary's other tests that do not test the rule do (`Machine::quick_dialogs`).
- **The hardening at every start of the binary** (below): every process of the binary, the guard's and the sandbox launcher's among them, paid 8.6 ms on Windows.

**Measured** with both trees on one hosted Windows runner (`try` run 47231765707, `-f command=test -f against=16a87c58`, the branch's base on main, three rounds on a runner at 5 ms a process start, about twice as fast as the first run's):

| Tier | Before (run 46007848036, 8 ms runner) | After (run 47231765707, 5 ms runner) | Budget |
|---|---|---|---|
| 1, unit | 27.0 s against 25.4 s, +1.6 s (+6%) | 12.0 s against 11.6 s, +0.4 s (+3%) | 25 s |
| 2, integration | 59.6 s against 55.2 s, +4.4 s (+8%) | 29.8 s against 27.8 s, +2.0 s (+7%) | 40 s |
| 3, system | 108.8 s against 92.7 s, +16.1 s (+17%) | 64.9 s against 58.4 s, +6.5 s (+11%) | 90 s |

In tier 3 `cineris-cli` grew +4.95 s (+11.3 s before), `cineris-tools` +0.79 s (+2.2), `cineris-sandbox` +0.57 s (+1.0), `cineris-core` +0.42 s (+1.6), `cineris-session` +0.34 s (+1.0). The new pseudo-terminal tests cost, on that runner: `approvals::sys_the_application_asks_no_password_while_a_debugger_is_attached` 0.94 s, `approvals::sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why` 0.64 s, `approvals::sys_approvals_reset_and_status` 0.54 s, `commands::sys_permissions_trust_approves_a_projects_extensions_on_a_signed_yes` 0.42 s; `commands::sys_a_project_trusted_with_permissions_trust_is_trusted_on_the_next_start` grew 0.66 to 1.20 s, `examples::sys_the_examples_run_as_their_readmes_say` 0.66 to 1.09 s and `signals::sys_ctrl_break_stops_a_running_extension_command` 0.13 to 0.54 s, each for a signed trust at a terminal before what it tests.

**Left open, for the maintainers.** Scaled to the first run's runner, tier 3 still grows by about 10 s and tier 2 by about 3 s, above the line of about 3 s. Tier 2's growth is `cineris-core`'s: 35 new `signed::` tests at 40 to 100 ms each on Windows, 5 to 30 ms on Linux, so the cost is in what each test does on Windows (a core started, stores written owner-only and flushed), not in a slow step any one test takes. Tier 3's is the new pseudo-terminal runs, each a start of the binary through ConPTY. What would cut them, not done here: a trusted project written by the test kit in the test's own process, signed with the person's key, in place of a `permissions trust` at a terminal before the tests that only need one (about ten of them); the prompt's refusals and words tested against the application's fake terminal, keeping one true pseudo-terminal run for each front end; and the core's `signed::` tests that tell one story folded so that they share a core.

## `harden()` and the start-up on Windows

The call took a snapshot of every thread of the system (`CreateToolhelp32Snapshot`) to find the process's own. It now walks the process's own threads (`NtGetNextThread`), each opened with the one right it needs, and reads the system's list only where the walk cannot start. Every property holds: the process's list, every thread there at the call given the threads' list, a thread made later giving itself the list as it starts, and the standard handles made not inheritable.

`--version` and help no longer close themselves (`needs_closing`): they print text built into the binary and end, reading no configuration, state, key file or password and starting nothing, so nothing secret is ever in them and no process of theirs inherits a handle. Every other command closes itself as before, usage errors included. The arguments are read first, which opens nothing: a process's command line is among the limited questions any process of the user may ask.

| | Before | After |
|---|---|---|
| `harden.call`, a release build, median of 50 (`perf_closing_a_process`) | 8,632 µs (run 46007883119) | 19.7 µs, 13.4 to 20.3 over the rounds (run 47230681306) |
| `cineris --version`, `dist`, median / 95th percentile | 20.5 ms (run 46007944712) | 7.82 / 8.27 ms (run 47231790333) |
| headless `cineris -p`, to its request | 43.7 ms | 29.16 / 33.43 ms |

Main on its own runner was 7.8 ms and 27.3 ms (run 46007973082); Windows runners differ by up to a factor of two, so the headless run's 1.9 ms more is within what separate runners show. A start-up A/B on one runner was not run: `try` cannot compare `startup` against a ref, and the `perf_` test step 28 timed its rows with was a scratch test that is not in the tree.

## The breaks

- **Repointed** to the tests a Linux `mutate` run found catching them (run 46008001216): `signed-approvals-core-wiring/uncounted-pins-taken-as-counting` (`signed::a_reset_lifts_no_extension_gate` out, `signed::a_pinned_users_extension_gone_holds_its_gates_without_the_key` in) and `signed-approvals-managed-config/linux-owner-not-asked` (the four `managed::tests` the run named).
- **`signed-approvals-full-review-fronts/the-question-takes-what-was-typed-before-it`** is `expect: survives`, its other guard named (run 46008029768): leaving the terminal (`Terminal::end`, `drain_replies`) reads until the replies to the terminal's start queries have come, when nothing read them yet, as nothing has before the question; a read takes every byte that has arrived, so what was typed before the question goes with the replies. The drain is for input that comes after the replies were read. The guard in the terminal layer is shared with every program that leaves it and is not broken.
- **`signed-approvals-full-review-fronts/the-binary-does-not-close-itself`** finds the call where it now is.
- **Added**, in `mutations/signed-approvals-windows-and-cost.breaks`: `text-while-taken-is-cut-at-the-edge`, `every-command-left-open`, `the-version-closes-itself`, and, on Windows, `running-threads-keep-the-default-list` and `the-standard-handles-stay-inheritable`.
