# Signed approvals, part: what its tests cost

[windows-and-cost.md](windows-and-cost.md) left the signed approvals' tests above the maintainers' line on a hosted Windows runner: on one runner, the branch's tier 2 at most about 1 s over `main`'s and its tier 3 at most about 3 s over. Its A/B (`try` run 47231765707, a runner at 5 ms a process start, three rounds) had tier 3 at +6.5 s, about +10 s scaled to an 8 ms runner, and tier 2 at +2.0 s, about +3 s scaled. This part cuts what the system tests pay for a trusted project they do not test, and the starts of the binary that other tests already make. No budget is loosened, and every rule stays tested.

## A trusted project from the test kit

**`Machine::trusted(approving)`** (`crates/cineris-cli/tests/system/approvals.rs`) trusts the workspace's project as `cineris permissions trust`'s yes at a terminal trusts it, with no terminal and no start of the binary. A core of the machine is started in the test's own process, on the machine's directories and variables, as a subcommand starts its own. It reads the project's rules and settings (`Core::trust_reading`), and with `approving` its extensions and hooks (`project_extensions`, `project_hook_commands`), as the command shows them. The key is made from the test's password against the key file `Machine::person` wrote (`Core::person_key`), as the command's prompt makes it. Then the core's own trust, the call the command's yes makes (`Core::trust_project_with`), proposes the change to the trust store, signs the statement with the key and commits it. Nothing of the entry, its statement or its signature is assembled in the test, so the helper stays what the command writes when the statement changes.

**`Machine::added(folder)`** does the same for `cineris ext add`'s yes: the core's steps of the command, in order (`extension_to_add`, `evaluate_extension`, `add_extension` with the key, which signs and commits the pin).

**It writes what the command writes.** `commands::sys_permissions_trust_approves_a_projects_extensions_on_a_signed_yes` keeps the trust store's file after the command's no (the rules trusted alone, revision 1) and after its yes (the extension approved, revision 2). It then forgets the project, trusts it with the helper, and compares; it then approves its extensions with the helper, and compares again. Every line of the file is the same, the signature's included, but the time the project was trusted at, which is the clock's and is not signed. The helper's change is a `Trust` where the command's no was one, and an `Approve` where its yes was one.

**Only the system tests' binary holds it,** beside the Argon2 tests of the earlier part (`a_lowered_cost_makes_another_key`, `a_reset_writes_the_standard_cost`), which keep the cost of the person's key the binary's and not the test's:

- It lives in `crates/cineris-cli/tests/system/`, an integration test binary, which no build of the product links; it is reached through no crate, feature or dependency, so `cargo xtask rules`' crate graph has no edge to hold for it.
- Each of its failures names `TRUSTED_BY_THE_TEST_KIT`, `CINERIS_TEST_KIT_SIGNED_TRUST`. The check of the shipped binary (`xtask/src/shipped.rs`, `TEST_KIT_MARKS`, run by `cargo xtask size` and `home-paths`) refuses a binary that holds it, as it refuses the test hooks' names. Its test, `shipped::tests::a_binary_holding_the_test_kits_signed_trust_is_refused`, finds the mark in a binary's bytes and holds the list to the helper's own text, so that a rename of the mark there fails it.

## The tests that use it

The tests that only need a trusted project to start from now take it from the helper. Each still types the password where what it tests asks for it.

| Test | Before | Now |
|---|---|---|
| `approvals::sys_approvals_reset_and_status` | `permissions trust` at a terminal | `Machine::trusted(false)` |
| `approvals::sys_the_application_asks_for_the_password_when_a_session_has_approvals_to_use` | the same | the same |
| `approvals::sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why` | the same | the same |
| `approvals::sys_no_password_is_asked_at_a_subcommand_or_a_run_while_a_debugger_is_attached` | the same, after the refused one (which stays at a terminal: it is the debugger's refusal at a subcommand) | the same |
| `approvals::sys_the_application_asks_no_password_while_a_debugger_is_attached` | the same | the same |
| `runs::sys_exit_6_when_an_extensions_host_call_stops_the_last_call_under_fail_on_denial` | `permissions trust` at a terminal, `y` to its extension | `Machine::trusted(true)` |
| `signals::sys_ctrl_c_stops_a_running_extension_command`, and `sys_ctrl_break_stops_a_running_extension_command` on Windows (`spinning_command`) | the same | the same |
| `examples::sys_the_examples_run_as_their_readmes_say` | `ext add` at a terminal, three times | the first at a terminal, as its README says; the other two with `Machine::added` |

**Kept at a terminal, one each:** `commands::sys_a_project_trusted_with_permissions_trust_is_trusted_on_the_next_start` (a trust, a change of the rules approved, the rules moved while the password was asked), `commands::sys_permissions_trust_approves_a_projects_extensions_on_a_signed_yes` (its extensions' question: a no, a yes, and a no that keeps the pin), `tui::sys_a_never_survives_a_restart_and_permissions_trust_clears_it` (the trust that lifts a never), `approvals::sys_a_yes_typed_before_the_question_does_not_answer_it` (Unix), and `approvals::sys_ext_add_is_signed_with_the_password_at_a_terminal`.

## Starts of the binary that told a story twice

- **`approvals::sys_the_application_asks_for_the_password_when_a_session_has_approvals_to_use`** opened the application once with the password, to see the project's model in its header, before its `Esc`. `commands::sys_a_project_trusted_with_permissions_trust_is_trusted_on_the_next_start` does the same twice (`header_with_the_password`), after the trust and after the change approved. The first start was taken out; the test keeps `Esc`, the default model, and that nothing is asked about the project.
- **`approvals::sys_approvals_reset_and_status`** ended with `permissions trust` at a terminal, the old password typed and refused, then `Ctrl+C`. That the old password no longer signs is now asked of a core of the machine: the key it makes is refused as not the password (`KeyRefusal::NotThePassword`). That a prompt that signs asks again at a password that is not the person's is `approvals::sys_ext_add_is_signed_with_the_password_at_a_terminal`'s at a terminal, through the same prompt (`key_at_terminal`), and `cineris-tui`'s `a_wrong_password_at_the_yes_asks_again_and_esc_is_not_now` on the fake terminal. `Ctrl+C` at a subcommand's prompt is a no, as `Esc` is, by the command's own match (`NotSigned::Declined | NotSigned::Interrupted`); the true pseudo-terminal run of `Ctrl+C` kept is the headless run's, in `sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why`.

No break named either start as what catches it; no break was repointed.

## The core's `signed::` tests that tell one story

Tier 2's growth was `cineris-core`'s, from `signed::` tests at 40 to 100 ms each on Windows: a world, a core started, the stores written owner-only and flushed. Fourteen of them told four stories, and are four tests now, each on one world, each step on its own core where a core keeps what it was answered (a question answered not now is asked no more in that core). Every assertion is kept, in the order it was made; each step is numbered in the test and its documentation, which says what it was. The file has 26 tests where it had 36.

| Now | Was |
|---|---|
| `a_yes_trusts_only_signed_by_the_person` | itself, and `an_unsigned_or_wrongly_signed_yes_trusts_nothing` (its open, with a core of its own, before the person's yes) |
| `a_projects_pinned_hook_holds_its_gate_wherever_its_trust_does_not_count`, six steps | `a_project_with_no_entry_holds_no_gate`, `an_older_trust_store_trusts_nothing_and_keeps_its_hooks_gate`, `a_projects_pinned_hook_holds_its_gate_without_the_key`, `under_trust_project_without_the_key_a_pinned_hooks_gate_holds`, `under_trust_project_with_the_key_the_pinned_hook_runs`, `a_reset_lifts_no_hook_gate` |
| `a_users_pinned_extension_counts_only_signed_by_the_open_key`, four steps | `an_extension_pinned_with_another_key_is_not_loaded` (its two steps), `a_pinned_extension_holds_its_gates_without_the_key`, `a_reset_lifts_no_extension_gate` |
| `a_key_that_may_not_sign_is_refused_and_writes_nothing` | `the_cores_key_refusals`, `a_key_that_may_not_sign_writes_nothing`, and `an_extension_is_neither_added_nor_removed_with_a_key_that_may_not_sign` (with the script engine) |

The steps the older trust store's test needed of the project (a model that waits for trust) are written for its step alone, and the file it wrote is taken away after it, so that the person's trust after it starts from no entry, as it did.

## Typed early, with nothing to use

The second review's finding 5 (a password typed early, with a key file and no prompt after it) had no test on a real terminal. Two steps were added at the start of `approvals::sys_a_password_typed_before_a_subcommand_or_a_run_asks_is_never_echoed` (Unix, as the other tests of typing early), which starts the binary held before its core already:

- **A headless run with a key file and nothing to use:** the password and `Enter` typed while it is held are never echoed, are not in what the model is sent, and are not left for the shell after it. The shell says how many bytes the binary left unread on the terminal (the test kit's `ModeShell::reporting_what_is_left`, `LEFT_ON_THE_TERMINAL`, through `Machine::tui_saying_what_is_left`): a read of the terminal's next line, which counts and never prints them; 0.
- **The application with nothing to use:** it opens with no dialog, what was typed is nowhere on its screen (its input box), and nothing is sent.

## The breaks

- **Repointed** to the folded tests, each applied by hand on the reference machine, the folded test run and failing, and the code put back: in `signed-approvals-core-wiring.breaks`, `uncounted-pins-taken-as-counting`, `an-uncounted-entry-holds-no-hook-gate`, `an-unopened-entry-is-asked-about`, `an-unsigned-yes-is-taken` and `another-keys-yes-is-taken`; in `signed-approvals-review-fixes-core.breaks`, `trust-project-reads-no-entry`, `trust-project-hook-of-an-uncounted-entry-runs-or-lapses`, `person-key-takes-another-password`, `open-approvals-takes-another-key`, `set-up-replaces-a-key`, `a-key-that-does-not-open-the-file-signs`, `a-key-not-open-signs`, `trust-project-signs-before-checking-the-key`, `add-extension-signs-before-checking-the-key` and `remove-extension-signs-before-checking-the-key`. A list that named two of the folded tests names their fold once.
- **Caught by the new steps too,** checked the same way: `signed-approvals-round-two.breaks`' `what-was-typed-is-left-in-the-terminal` and `what-was-typed-reaches-the-input-box` name `approvals::sys_a_password_typed_before_a_subcommand_or_a_run_asks_is_never_echoed` beside their `cineris-tui` tests, with `packages: cineris-tui,cineris-cli`.

## What was not done here

- **The prompt's refusals and words on a fake terminal** (the second of the earlier part's three ideas). The application's own (the question, a wrong password, `Esc`, a debugger before the dialog, a chosen password's rules) are on `cineris-tui`'s fake terminal already. What only the system tests reach is the binary's side: `CoreApprovals`' calls in `crates/cineris-cli/src/interactive.rs` that refuse a password read while a debugger was attached (`unlock`, `sign`, `set_up`: three of the four starts of `sys_the_application_asks_no_password_while_a_debugger_is_attached`), and the headless prompt (`open_at_start`), which reads a real `PasswordTerminal`. Moving them needs a seam in the product's code (`CoreApprovals` driven with no terminal, or a prompt over a fake terminal), which this part was not to change: left for the maintainers, below.
- **`cineris-tools` (+0.79 s in tier 3)** is the product's cost, not a test's: every command a session starts on Windows starts with a console of its own (`CREATE_NO_WINDOW`), which costs a console host, about 6 ms a command ([windows-console.md](windows-console.md)), and `cineris-tools`' tests start some 130 commands. **`cineris-session` (+0.34 s)** is the same for the harness's own git (`without_console`). **`cineris-sandbox` (+0.57 s)** is the new hardening tests, each a process that closes itself and a probe that opens it. Each tests a rule of the console or the hardening; none was cut.

## Measured

The A/B of this branch against `main` on one Windows runner, three rounds each, medians of the time above the start of the tests' processes:

| Tier | Before this part (`try` 47248030243, a 6 ms runner, `main` at 82ac5299) | After it, rebased (`try` 47257401629, a 6 ms runner, `main` at 43afde1c) |
|---|---|---|
| 1, unit | 23.4 s against 19.7 s: +3.8 s | 15.0 s against 14.3 s: +0.8 s |
| 2, integration | 50.5 s against 42.3 s: +8.2 s | 39.8 s against 36.5 s: +3.3 s |
| 3, system | 88.3 s against 78.2 s: +10.1 s | 83.0 s against 73.4 s: +9.7 s |

`main` ran Windows' tiers 1 and 2 one at a time between the two (pull request 144), which took about 6 s off each of them on both sides. Most of tier 2's fall is this part's: `cineris-core`'s share went from +5.2 s to +2.9 s, about 3 ms less in each test that opens a core. A hosted Windows runner showed what the reference machine had not (each part of a core test's set-up under a millisecond there): a cold process paid 8.0 ms for `World::core()` against 2.4 ms for `closed_core()`. Of that, 2.2 ms was the key file's first owner-only write under its lock, and 0.8 ms each was making the test's person and its key (`try` 47254267549, a probe of each step in a process of its own). `World::core()` now makes one person, and puts the key file as plain text (`Person::put_key_file`), as the person's set-up would have left it.

Tier 3 stayed over the line: [prompt-tests.md](prompt-tests.md) reads it test by test, with what the maintainers settled.

On the reference machine (Linux), the tests changed, in one run: `approvals::sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why` 0.77 s, `sys_approvals_reset_and_status` 0.58 s, `sys_the_application_asks_no_password_while_a_debugger_is_attached` 0.99 s, `examples::sys_the_examples_run_as_their_readmes_say` 1.12 s, `runs::sys_exit_6_when_an_extensions_host_call_stops_the_last_call_under_fail_on_denial` 0.20 s. Linux's pseudo-terminal is cheap; the saving is Windows', where each start through ConPTY cost the earlier part's 0.4 to 0.5 s.

## Left open, for the maintainers

- **A seam for the binary's password prompts**: made, with the prompts' system tests run on Windows by the nightly ([prompt-tests.md](prompt-tests.md)).
