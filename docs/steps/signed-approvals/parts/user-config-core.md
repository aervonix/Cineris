# Signed approvals, third pull request, part: the user's own file's pin in the core and the engine

The user's own configuration file is pinned whole ([the design note](user-config-pin.md)). The loader judges the file against a pin it is given ([user-config-loader.md](user-config-loader.md)), and the store keeps the pin, signed ([user-config-store.md](user-config-store.md)). This part makes every caller choose the pin, reads the store at every look, puts the question, gives the engine its second check, makes the gates that wait ask, and strips the pin's signature at a reset. The front ends' dialog is another part of the same pull request. The design as built is in [06-permissions-and-sandbox.md](../../../architecture/06-permissions-and-sandbox.md), "The user's own grants".

## What was built

- **Every caller chooses** (`LoadOptions::new(env, UserPinState)`; `UserPinState` has no default).
  - The core's loads (`cineris-core`'s `user_config::options` and `pin_state`): the session's open and every look, the core's own configuration and its reload, `manage`'s loads. Each verifies `user-config.toml` with the key the person's approvals are open with, read then: `Verified` when it checks, otherwise `NoPin`. A core that starts has no person open yet, so its own load is `NoPin`, and its reload reads the pin again.
  - The command line's loads made before the approvals are open, for display settings or a password prompt's `[terminal]` settings: `NoPin` (`approvals`, `attach`, `config defaults`, `project`, `permissions`, `login`, `serve`, `ext`, `mcp`, and the interactive application's own load). The core reads the file again for every session.
  - `FileAsIs` only in tests, and through `CoreOptions::user_file_without_pin` (`UserFileWithoutPin { Defaults, AsIs }`, `Defaults` unless a front end says otherwise), which only the headless run with no terminal sets (`headless::without_a_terminal`).
- **The store is read again at every look.** `reload::load` and `judge` set the pin read now on the session's options; `Watched` watches `user-config.toml` beside the trust store, and `CoreWatched` watches it for the core's own reload, so a change to the store alone is a change.
- **The question.** `Core::user_config_for`, before the project's trust at the open, and `reload::ask_at_look` after a look (on a task of its own, never holding the look or the turn up; a session asks once for each content). `user_config::look` lists each of the user's entries that waits, the main load's and each profile's that the file defines, and asks the store for a proposal (`UserConfigStore::propose(loaded.user_pin.canonical(), verifier)`). The request is the trust question's (`user_config::request`). A signed yes is committed (`user_config::commit`) and the session is then put together, or looked at again, with the pin read anew; a store that moved asks again, three rounds at most.
- **The protocol** (`11-rpc-protocol.md`): `TrustResourceKind::UserSetting` (`user_setting`), an addition; no new method. The golden values file has an example `TrustRequest` of the question. `clients::trust_answer_problem` holds a question's subject (`Subject::Project(key)` or `Subject::UserConfig`): a yes must fit the subject and be the open key's signature over the proposal, and `never` and `keep` are refused for the user's file.
- **The engine's second check.** `Parts::user_allows: Option<Vec<Rule>>`, passed to `RuleSet::compile` as `RuleContext::user_allows`: a user's `allow` rule not among the pin's (effect, match and action together) is set aside into `withheld`. The core fills it at `engine_parts` and `reloaded_parts` from the pin read then: the pin's allow rules (`UserPin::allow_rules`), none with no pin, `None` (nothing set aside) where the file is taken as it is.
- **The gates that wait.** `SessionHooks::waiting` holds `Loaded::user_gates_waiting`; `hook_points::waiting` puts a `Waiting` hook on each gate's event: on `tool.before` it answers `ask` with why, on the tools named (every tool when none is named), which headless becomes a refusal naming the hook; on `prompt.submit` it gives the prompt back once, naming the hook, and lets the same prompt through when it is sent again. The session is told each gate once. In the loader, `user_pin::gated_beyond` puts a pinned gate that now names more tools in the waiting list with the tools added, and one whose list was emptied with every tool.
- **`held_back`'s words.** A user's entry is said to wait for the person's yes (`user_config::waits`): its key and value, what is in force meanwhile (what was approved, the default, or nothing), and the file and line; a removal says what still applies. `held_back_settings` leaves the user's entries out of the project's trust question.
- **Small decisions.** `tui.*` is free in the user's file; `keys.*` stays pinned; `mcp.servers.*` stays free. The user-class snapshot and the configuration reference were written again.
- **A reset** strips the pin's signature (`UserConfigStore::strip_signature`, under the store's lock, which the reset frees first), and says so in `ResetReport::user_config`; a store it cannot strip is named in `left`.
- **The headless switch.** A headless run with no terminal judges the file against the defaults (`UserFileWithoutPin::Defaults`): the owner's call (B4 ii), in a commit of its own at the branch's end. Reverting that commit gives `AsIs`, the file as it is.

## Tests

Core (`crates/cineris-core/tests/it/user_config.rs`):

| Test | What it shows |
|---|---|
| `an_open_with_a_widened_file_waits_and_a_yes_applies_it` | an open with a widened file asks, with the resource's key, value, file and line; not now leaves it out; a signed yes commits and applies it; nothing is asked after |
| `a_yes_to_the_file_must_be_signed_and_neither_never_nor_keep_is_an_answer` | an unsigned yes, another key's, `never` and `keep` are refused and the question stays open |
| `a_narrowing_applies_with_no_password` | nobody is asked, and the narrower file applies |
| `a_widening_edit_at_a_look_waits_and_is_asked_about` | an edit seen at a reload waits, is asked about without holding the reload, and a yes applies it at the look that follows |
| `the_store_rewritten_mid_session_is_read_again` | a store signed or removed mid-session counts at the next look |
| `with_the_approvals_closed_the_file_is_judged_against_the_defaults` | a core whose approvals are not open (`serve --stdio` before anyone opens them) uses no pin and asks nothing |
| `an_unpinned_tool_gate_makes_its_tools_ask` | the gate's tool asks; headless it is refused, naming the hook |
| `an_unpinned_prompt_gate_makes_prompts_wait` | a prompt is given back once and goes when sent again; headless it is refused |
| `a_reset_strips_the_pins_signature` | the reset strips the signature and keeps the content |

Policy: `rules::tests::a_users_allow_rule_the_pin_lacks_is_set_aside` (the engine's check, with the loader bypassed), `user_config::tests::a_reset_strips_the_signature_and_keeps_the_content`. Config: `user_pin::hooks_run_as_pinned` (a pinned gate covering more tools, emptied, narrowed), `a_free_key_grants_nothing` (`tui.` free, `keys.editor` pinned). CLI: `headless::tests::without_a_terminal_the_file_is_judged_against_the_defaults`.

Two changes outside the user's file, which these needed:

- **The core's own configuration and its model catalog are read again when the approvals open** (`user_config::approvals_opened`, from `open_approvals`, a new key and a reset): both are made at the core's start, before anyone could open the approvals, so a model entry or a provider the person approved in their own file (pinned) would never be in force. `Providers::catalog` can now be replaced. A catalog entry that does not read is found at the start only where the file is taken as it is; otherwise it is logged when the approvals open, and the catalog left as it was.
- **A refusal with nobody to ask names the hooks that asked** (`policy.rs`): the hooks' reasons are added to the engine's, so a headless refusal of a gate that waits names it.

## Breaks

`mutations/signed-approvals-user-config-core.breaks`, one per rule. Run with `cargo xtask mutate signed-approvals-user-config-core --jobs 2`: twelve caught, by the tests each names; `the-engine-is-given-no-pin` survives, as its list expects: the loader already leaves out what the engine would set aside, so no test of the core reaches the engine with such a rule, and the engine's own test (`the-engine-keeps-a-users-allow-the-pin-lacks`) covers it with the loader bypassed.

Breaks of other lists whose code this part moved were brought up to date: `signed-approvals-review-fixes-core/a-yes-signs-another-unit`, `signed-approvals-user-config-loader/an-unpinned-gate-is-simply-not-run`, `step-13a/nobody-to-ask-allows`.

## Left open

- **Command-line tests that depend on a widening in the user's file.** With no pin open, the user's file is judged against the defaults, and the command line's own tests write such files with no pin: `setup`'s and `ext`'s unit tests, the first run, the examples, the interactive tests of key bindings, `serve`'s held mark, and, with the headless switch, the nested runs, the guards and `runs`; and `cineris-rpc`'s socket test of a hook's program. They need their fixtures to sign the pin, or the flows they test (the first run, which writes the user's file; `ext`'s turning off) to ask for the yes. That is the front ends' part.
- `08-configuration.md`'s free list names `terminal.*` and not yet `tui.*`: a one-word change outside this part's files.
- The interactive application's own load is `NoPin`, so a key binding the user changed (`keys.*`, pinned) is the default's until the core puts the question and the application starts again.
- The front ends' dialog for the question (`user_setting` resources, the `user_config` unit) is the next part.
