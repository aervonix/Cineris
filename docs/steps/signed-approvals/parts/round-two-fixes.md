# Signed approvals, part: fixes from the second review round

The second, and last full, review of the signed approvals confirmed nine findings. This part fixes them. Each has a test that fails without its fix, and a break in `mutations/signed-approvals-round-two.breaks` whose `caught-by` tests fail with it.

## The findings and their fixes

### 1. A held entry was called "approved earlier" (medium)

A held entry (`[[held]]` in `pins.toml`, `[[project.held]]` in `trust.toml`) is only the store's word, and a program other than Cineris can plant one beside a folder of the same name. The session, `ext list`, `extensions/status`, `approvals status` and the summary before signing all said it "was approved earlier", which steers the person into approving the model's extension.

- **Fix:** one phrase, `cineris_policy::trust::HELD` ("named by the store and approved by nothing your key signed, so it is not checked here, holds its gates and approves nothing; if you do not remember approving it, take it away"), is used everywhere a held entry is told of: the summaries' `held_line`, the core's `HELD_UNSIGNED` and the new public `cineris_core::HELD`, the session's notices (`ext::found::pipeline`), the hooks' notices and removal details (`ext::hooks`), the extensions' removal details (`ext::found::removed`), the gates' way out (`ext::script_hooks`, which now puts taking it away first), and the standing's words (`ext::manage`).
- **On the wire** `Held` is `ExtensionStanding::NotApproved` (it was `Changed`, "approved at another hash"). The protocol's doc of `NotApproved` now includes it; no value was added.
- **`approvals status`** counts the pins of the signed set alone (`UserPins::named`) and lists each held entry apart, with the phrase (`ApprovalsHeld::pins_held`).
- **Tests:** `ext::manage::tests::a_held_extension_is_never_said_to_have_been_approved`, `ext::hooks::tests::a_removed_held_hook_is_never_said_to_have_been_approved`, `signed::a_held_extension_whose_folder_is_gone_is_listed_as_removed_and_never_as_approved`, and `signed::a_held_entry_alone_approves_loads_and_adds_prompt_text_for_nothing` (a planted held entry with its folder, cache entry and prompt text: nothing loads, the gate holds, no notice says "approved", and the status counts only the signed pin). The tests that asserted the old words (`signed::an_unrelated_yes_keeps_the_gate_of_a_pin_it_did_not_show`, `signed::a_trust_that_leaves_an_extension_out_keeps_the_gate_an_unsigned_entry_pinned`, the policy's summaries, the CLI's status) now assert the phrase, and that "approved earlier" is said nowhere.

### 2. `permissions trust` signed git trust it never showed (medium)

- **Fix:** `TrustReading` has `git`, read once with the rules and settings. The reading's text says whether git is trusted, before the password; the password's lines name it ("letting git read the repository's own configuration, as shown above"); and `Core::trust_project_dropping` refuses with `rules_moved`, writing nothing, when the folder became a repository, or stopped being one, after the reading. The trust is written with the reading's `git`, not one worked out at the yes.
- **Docs:** `06-permissions-and-sandbox.md`, "Trusting a project from the command line".
- **Test:** `trusting::a_trust_is_refused_when_the_rules_changed_after_they_were_shown` has a case that makes the workspace a repository between the reading and the yes: refused, with a message that names git, nothing written; read again, it trusts with git.

### 3. Deleting a held entry lifted its gate while the signed set still counted (low)

- **Fix (the maintainers' answer):** the held list is in the signed statement of both units, sorted as the pins are, after them. The person's signed change already wrote it and showed it in the summary. A held entry added or taken out by anything else makes the unit stop counting, and a unit that does not count holds every pin's gates. The statement's labels changed with its form ("user pins, held signed", "project, held signed"): the format is this work's own and not released. `ApprovalProposal`'s `Project` and `UserPins` carry `held`, since a front end signs the proposal's statement; it is left out of the JSON when empty. `statement_of` refuses a name that is both signed and held.
- **Docs:** `pins.rs` and `trust.rs` module docs, `docs/security.md`, `12-extensions.md`.
- **Tests:** the policy's `trust::pins::tests::a_held_entry_taken_out_of_a_signed_set_makes_it_stop_counting` and `trust::tests::a_held_entry_taken_out_of_a_signed_entry_makes_it_stop_counting`. A held entry planted beside a signed set (`a_held_entry_written_by_another_program_only_holds_a_gate`, and the core's planted test) now makes the unit stop counting.
- **Left as it is:** a held entry taken out takes its own gate with it, as an entry deleted whole does. The unit stops counting and says so, which is the residual `docs/security.md` already names.

### 4. A thread that ended between listing and reading was read as traced (low)

- **Fix:** `harden::sys::ended` treats `ESRCH` as it treats `NotFound`, on the open and the read alike (both go through one read). The change is a few lines, beside a sibling part's work in the same file.
- **Test:** `harden::sys::tests::a_thread_that_ended_is_not_read_as_traced` (`ESRCH` and `NotFound` are ended; `EACCES` and `EIO` are not).

### 5. A password typed early leaked when no prompt followed (low)

- **Headless and the CLI:** `PasswordTerminal::put_back` reads and throws away what is queued (a paste written over), then puts the terminal back. It is used on every path that leaves the taken terminal: `open_at_start` when nothing is to be used or nothing may be asked, its end, `Taken`'s drop, and in a headless run the capped run and a core that fails to start. Every y/N answer of a command that may sign (`commands.rs`'s fallbacks, `ext.rs`'s) is read by `approvals::read_yes`: one read into a buffer of its own, larger than standard input's, so that the bytes go straight there and never sit in standard input's buffer, written over once judged.
- **The application:** when the first open's approvals are decided and no dialog asks for the password while one is set up (none to use, or a debugger attached), the loop reads and throws away what was typed (`App::take_typed_ahead`, then `secret::password::drain_on`), so it never reaches the input box.
- **Tests:** `secret::password::tests::what_was_typed_and_never_asked_for_is_thrown_away_before_the_terminal_is_left` (keys and a paste on the fake terminal: all read, the paste written over, nothing left), and `app::state::approvals::tests::what_was_typed_before_an_open_that_asks_nothing_is_thrown_away` (thrown away once, with none to use and with a debugger attached; not with none set up, nor while a dialog asks, since the dialog drops its own).
- **Not tested here:** the wiring on a real terminal (a pty test that types a password before a headless run with a key file and nothing to use, and before the application opens). `crates/cineris-cli/tests/system/**` was being changed by another part at the same time. Those steps are left to a follow-up, added to the existing `sys_` tests that already start the binary.

### 6. No named way to let go of a project's held pin (low, docs)

Since the rebase onto step 28's fixes C, a held pin of a trusted project whose hook or extension is gone is listed as removed by the trust question and `permissions trust`, and the person's signed yes lets it go. That is now said in `docs/security.md` and `12-extensions.md`, in words that never say it was approved. Both also say that a held name that duplicates a signed one makes the file refused, and that an unreadable trust store holds the gates of the project extensions and hooks the session loaded (tested already: `an_unreadable_trust_store_holds_the_gates_of_a_projects_extensions`). **Test:** `signed::a_held_extension_whose_folder_is_gone_is_listed_as_removed_and_never_as_approved`.

### 7. Backticks were not escaped in held names (low)

- **Fix:** `held_line`, the "let go" lines, the approval and take-away lines of both stores' summaries, and the status's held lines put a store's name in a code span through `cineris_base::in_code`.
- **Test:** the two policy tests of finding 3 hold a name with a backtick and assert it escaped.

### 8. The password's line over-claimed for settings

- **Fix:** the password's lines say what is signed: "trusting … with its permission rules as shown above, pinned", git when it is trusted, and "its settings, shown above, apply while it is trusted, and are not asked about again when they change". The reading's text says the settings are not pinned; the line after the trust says the same.
- **Test:** `commands::tests::the_passwords_lines_say_what_a_trust_signs`.

### 9. The build without the engine did not use `UserNames::owns`

- **Fix:** `without_engine::uncounted_gates` takes the same `owns` the engine's build uses (`ext::manage::owns`), and an uncounted pin of a name the user's own extension owns holds nothing.
- **Test:** `ext::without_engine::tests::an_uncounted_pin_whose_name_the_user_owns_holds_nothing_without_the_engine`. `a_held_pin_and_a_name_the_users_key_does_not_own_hold_their_gates` now makes its held entries through a signed change.

## Breaks

`mutations/signed-approvals-round-two.breaks`, 15 breaks: the held list left out of each unit's statement; the phrase made "approved earlier"; a held name not escaped; `Held` as `Changed` on the wire; the held list counted in the status; a removed held hook and a removed held extension said approved; git changed after the reading signed; the password's lines without git, and saying the settings are pinned; `ESRCH` read as traced (`os: linux`); an owned name holding gates without the engine; nothing drained before the terminal is put back; the type-ahead let into the input box. Each was applied by hand, its `caught-by` tests run and failing for that break, and the code put back.

Moved to the code as it is now, and checked the same way:
- the full review's `a-reading-the-files-no-longer-hold-is-pinned` (the reading taken again is now the whole check, rules, settings and git);
- step 23's follow-ups' `permissions-trust-leaves-git-out` (the trust's `git` is the reading's).

## What ran

On the reference machine, on the final tree:
- `cargo xtask check`: every check passes (fmt, rules, breaks, generated, clippy, no-scripts, deny).
- `cargo xtask test --dependents -p cineris-policy` (`cineris-cli`, `cineris-core`, `cineris-ext`, `cineris-policy`, `cineris-rpc`): 1547 tests, all pass.
- `cargo xtask test -p cineris-tui -p cineris-sandbox`: 1015 tests, all pass.
- `cargo xtask test -p cineris-core --no-default-features --features cineris-core/mcp,cineris-core/sandbox` (the core without the engine): 606 tests, all pass.
- `cargo xtask check no-scripts`: passes.
- `cargo xtask mutate --check --tests`: every break applies (5285), and every `caught-by` names a test that exists.
- The Windows lint (`cargo xwin clippy --target x86_64-pc-windows-msvc --workspace --all-targets --locked -- -D warnings`): clean.
- No `stress` and no `mutate` run was made. No `sys_` test was added, so tier 3 is unchanged.
