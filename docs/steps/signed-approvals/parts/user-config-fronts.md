# Signed approvals, third pull request, part: the front ends of the user's own file's pin

The user's own configuration file is pinned whole ([the design note](user-config-pin.md)), and the core puts the question about what of it waits ([user-config-core.md](user-config-core.md)). This part is where a person reads that question and answers it: the application's dialog, `cineris config approve` at a terminal, the harness's own writers of the file, `attach`, and what a headless run and a session's open say. The design as built is in [06-permissions-and-sandbox.md](../../../architecture/06-permissions-and-sandbox.md), "The user's own grants", "Where the question is put, and answered".

## What was built

- **The application's question** (`cineris-tui`'s `view::dialog::trust`, `app::dialog`). A trust request whose proposal is the unit `user_config` is drawn with its own title ("Approve what your configuration file widens?"), the note's opening words (the first question after the upgrade's text, B4 i, when the store has none yet, its revision 1; the question's otherwise), each change as a `setting` row of its key, its value and what was approved, then what narrows and applies already, and the request's summary lines. A clipped list names `cineris config approve`. Only "Approve them" and "Not now" are offered: the trust question's third answer is neither drawn nor taken. The words under the answers say what each does. A failed signature says "Your configuration file was not approved". The in-process signer (`CoreApprovals`) signs the unit with no change: it signs over `statement_of(proposal)`, which covers `UserConfig`.
- **The password at the open.** `CoreApprovals::to_use` is true when the approvals have something to use, which now counts a `user-config.toml` that carries a signature (`ApprovalsHeld::user_config_carries`), or when a key is set up and something of the file waits, so that the first open after the upgrade asks it.
- **Key bindings at the open.** The application reads its `tui` and `keys` settings again once its session opens (`State::restyle_at_open`, through the reload's own look), so that bindings approved in the file (`keys.*`, pinned) apply from the first key; each look after reads them as before.
- **`cineris config approve`** (`cineris-cli`'s `user_config`). Guard B first; then what waits, listed without the password (`Core::user_config_waiting`: the store's content read with no key and taken as the pin); with nothing waiting, says so and asks nothing; with no terminal, approves nothing and names the command; otherwise asks the password through `by_hash::signed` (set-up's choose when no key is set up), and `Core::approve_user_config` works the question out again with the key, signs only when it lists the same changes (key, value, removed, in any order), and commits. It says what now applies, or that the file changed since (nothing signed). Guard A: `nested::standing` marks it approving, and the engine's fallback refuses it (`approving::APPROVING`, rows in `CASES`).
- **`cineris ext disable`.** With a key set up and a terminal, it shows what else of the file waits, asks the password after the hooks' question (or in its place), writes the change and signs the file as it is then, its own `extensions.<name>.enabled` allowed beside what was shown. Otherwise it writes the file and says that the change waits (`DisableOutcome::Done::waits`), with `cineris approvals setup` and `cineris config approve`. `ext disable` now takes the terminal before the core starts.
- **`cineris setup`.** The mode and skill-folders answers are written as before, then it says which of the file's settings wait and the two commands; it sets up nothing and asks no password.
- **`cineris attach`** refuses the question before anything is read or asked: "`cineris attach` does not approve your own configuration file: approve it in the application (`cineris`) or with `cineris config approve` in your own terminal."
- **What a session's open says** (`assemble`'s held-back notice). The user's entries are said apart from the project's: what applies in their place and where to approve them; with no key set up, the note's "no approvals set up" text (`cineris_core::NOT_SET_UP`) and what waits.
- **Headless with no terminal** says the note's B4 ii text, chosen by `headless::without_a_terminal()` (`approvals::no_terminal_said`): reverting the owner's call's commit brings the old sentence back with it, the call's lines untouched.

## The core's accessors this part added

`cineris-core`, each for a front end:

- `Core::user_config_waiting` and `Core::approve_user_config`, with `UserConfigWaiting` and `UserConfigApproved`: what waits, listed with no key, and the signed yes at a terminal.
- `user_config::Question::entries`, `listing`, `unchecked_pin`, `assemble::user_config_load`: the listing shared by the question and the keyless list.
- `ApprovalsHeld::user_config_carries`: `to_use` counts the user's file.
- `DisableOutcome::Done::waits`: whether a disable's change waits.
- `manage::configuration_shown` (the core's load with the keyless pin), which `skill_folders_in_force` uses, so that `setup` says what is in force as a session with the approvals open would.
- `own_wanted` and `own_key` are `pub(crate)`.
- The held-back notice says the user's entries apart from the project's; it had said they were the project's.

## Tests whose behaviour changed on purpose

| Test | Change |
|---|---|
| `cineris-cli ext::tests::an_extension_is_added_listed_turned_off_and_removed` | a disable waits for the file's approval: the extension stays approved until the file is signed, then is turned off |
| `cineris-cli::system first_run::sys_the_first_run_in_an_empty_home_reaches_a_working_session` | the `compat.instructions = false` the first run writes is pinned and waits, so the unpicked `AGENTS.md` reaches the first session's prompt (raised with the maintainers) |
| `cineris-cli::system` guards, nested, `approvals::sys_a_sessions_command…`, the headless mark-failed test, `serve`'s mark-failed test | their `unrestricted` level comes from `--permission-mode` on the command line, as decision 0043 says CI gives it, not from the user's file, which a run with no terminal judges against the defaults |
| `cineris-cli::system runs::sys_exit_1…` | its data folder comes from `-c`, for the same reason |
| `cineris-cli::system` skill folders, examples, function keys, hot reload | the user's file is approved first (`Machine::approve_user_config`), and the TUI tests type the password at the open |
| `cineris-rpc::it socket::sys_a_hook_and_an_extensions_program…` | the user's file, with its hook, is approved in the probing world |
| `cineris-cli approvals::tests::a_headless_runs_password…`, `approvals::sys_a_headless_run_with_no_terminal…` | the B4 ii text |
| `cineris-cli setup::tests::the_first_run_says_when_a_managed_lock_keeps_skill_folders_read` | what the first run wrote waits, and is said before the managed lock's sentence |
| `cineris-core::it signed::a_key_signs_only_as_the_person…` | a reset's way strips the user's file's signature too, which `to_use` now counts |

## New tests

| Test | What it shows |
|---|---|
| `cineris-tui view::dialog::tests::the_users_own_file_is_asked_about_as_the_design_reads` | the title, the opening words (the first question's at revision 1), the setting's row, the summary |
| `cineris-tui app::tests::dialogs::the_users_own_file_is_answered_yes_or_not_now_and_never_never` | only yes and not now are drawn; never's key answers nothing; not now answers |
| `cineris-tui app::tests::restyle::the_key_bindings_are_read_again_when_a_session_opens` | a binding read at the open applies to the next key |
| `cineris-cli attach::approvals::tests::the_users_own_file_is_refused_with_where_to_approve_it` | attach refuses, naming the application and `cineris config approve` |
| `cineris-cli ext::tests::the_users_file_is_signed_only_as_what_waits_was_shown` | a change between the list and the password signs nothing; listed again, it is signed |
| `cineris-cli::system approvals::sys_config_approve_signs_the_users_own_file_at_a_terminal` | no terminal, `Esc`, the password, nothing waiting; the password written nowhere |
| `cineris-cli::system nested` (`config approve` added) | guard B refuses it under a session's command |
| `cineris-policy approving` (`CASES` rows) and `cineris-cli nested::tests` | guard A's two readings |

## Breaks

`mutations/signed-approvals-user-config-fronts.breaks`, one break per rule: all nine caught (`cargo xtask mutate signed-approvals-user-config-fronts`, 9 did what the list expects). Two older breaks whose code this part moved were brought to it: `step-28-fixes/setup-says-nothing-of-the-value-in-force` and `step-28/disable-of-a-gate-not-asked`.

## Left open

- `compat.*` is pinned, so a `false` the first run writes (a narrowing) waits, and instruction files are read until the file is approved. Whether `compat.*` should be protective, its `false` the narrow side, is a question for the maintainers.
- The examples' READMEs could say that a rule they offer for the user's file waits for `cineris config approve`.
