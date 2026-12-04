# Signed approvals, part: the registration cache bound to its pin

The first review's finding 8 left the registration cache open ([answered.md](../answered.md), "The answers", finding 8): `extensions/registered.json` is not signed, and a session took an approved extension's tools, commands, hooks and prompt text from it at the pin's hash, so an entry written there that fits the manifest could add or change tools and leave out a gate the script registers. The first pull request signed each pin's `registration` field and left it empty. This part fills it and makes the cache count only at it ([12-extensions.md](../../../architecture/12-extensions.md), "The registration bound to its pin").

## The rule

- **`cineris ext add` binds the registration.** The pin it signs carries `registration: Some(entry.hash())`, the hash of the entry its evaluation made (`Core::add_extension`). `cineris_ext::cache::Entry::hash` and its golden test are unchanged. The trust question and `cineris permissions trust` evaluate nothing before the yes, so a project's pins carry none, as do pins made before this part.
- **A session takes an entry only at the signed registration.** In `decide` (`crates/cineris-core/src/ext/found/pipeline.rs`), an approved extension's cache entry is used only where it fits the manifest and `entry.hash()` is the registration its pin carries under a signature that counts. Otherwise the pinned snapshot is evaluated, the existing miss. Where the pin carries none, this happens at each session's start and nothing is said; where it carries one the cache does not match (a real miss or a forged entry), the session says "Registering the extension …". A fresh evaluation is used even where its hash differs from the one signed: it is of the pinned, signed bytes.
- **A project's extension approved by the trust question is evaluated from the bytes the question read.** `Looked` keeps each snapshot, so that a yes followed by the session's start reads the folder once, as before.
- **A held gate narrows only from a signed registration.** Changed, unreadable, gone, held, taken and uncounted extensions take their hooks from the cache only at the registration the signed pin carries. Otherwise, where the folder is found at the pinned hash, a gate on each gating event its manifest lists; elsewhere both gates. A held (unsigned) pin, and a project's entry that does not count, always hold both.
- **With nothing signed to check, the cache never narrows** (the maintainers' call, as recommended). While the pins cannot be read or do not count, an extension of the user's found at the hash its pin names, signed or not, holds the gating events its manifest lists, and both gates otherwise. The cache's entries of its name only add to that. The choice is in one function, `ext::found::unverified_events`, which both builds use. So a `-p` run with no terminal (no key open) and a gating user extension pinned holds that extension's gates on every tool call or prompt its manifest lists.
- **A build without the engine follows the same rules** (`ext::without_engine::gates`, through `Judging::signed_entry`).
- **What is shown counts the cache only at the signed registration too, and is otherwise not known:** `cineris ext list` and `inspect` and `extensions/status` (`manage::judged`), the gates `cineris ext disable` asks about (`Core::extension_gates`; with no key open in a subcommand's core, "may hold gates"), and what a removed project's extension gated, as the trust question and `cineris permissions trust` list it (`found::removed`).

Every site reads the cache through one check, `ext::manage::signed_entry(cache, hash, name, registration)`: an entry of the name at the hash whose own hash is the signed registration.

## What changed in behaviour

- With no key open, and for a project's pins (which carry no registration), the listing, `extensions/status` and `cineris ext disable` say what an extension registered is not known, where they used to show the cache's entry.
- A project's extension approved through the trust question is evaluated at each session's start, silently: about 0.4 ms an extension (below).
- A removed project's extension is listed with "What it gated is not known" unless its pin carries a registration, which a project's pin does not yet.
- A gate held while the pins do not count is wider than before: the manifest's events (or both) in place of the cache's entry.
- A build whose engine registers differently from the one that signed the pin evaluates at each session's start and says so each time, until `cineris ext add` binds it again.

## The tests

Each fails with its rule broken (the breaks below):
- `signed::the_registration_cache_counts_only_at_the_registration_the_pin_signed` (`crates/cineris-core/tests/it/signed.rs`), in five steps: a bound pin is taken from the cache with no runtime made and nothing said; an entry forged with another tool is evaluated once, said, and the script's own tool is offered; a changed extension whose entry is forged without its hooks holds the prompt gate (and, signed, says it has changed); a pin with no registration is evaluated in each of two sessions, silently; with no verifier, the folder at the pinned hash gives the manifest's gates and at another hash both.
- `signed::what_a_removed_extension_gated_is_said_only_at_its_signed_registration`: bound, the removed extension is said to gate `tool.before`; the entry forged without its hooks, "What it gated is not known".
- `signed::a_key_signs_only_as_the_person_and_what_is_read_without_one_opens_nothing`, its disable case: with the pins bound, the open core names the gate; a closed core, or a forged entry, says it is not known.
- `ext::tests::an_extension_is_added_listed_turned_off_and_removed` (`crates/cineris-cli/src/ext/tests.rs`): `pins.toml` carries `registration = "…"` after `ext add`, and the listing shows the registered tools under the signature.
- `ext::without_engine::tests::*` and `no_engine::*` (a build without the engine): a forged entry with its hooks cleared does not narrow the gate; an unread store gives both gates with no pin, and only the manifest's with a pin at the found hash.
- `ext::manage::tests::each_extension_stands_as_a_session_would_judge_it`: unbound pins give no registration in the listing.
- The tests of the extensions' finding, hooks, review and trust were updated to bind their pins where they rely on the cache, and to expect the wider gates where they do not.

## Measured

A release build, an otherwise idle reference machine, medians of 40, two runs: a session's start with three project extensions of two tools and a hook each, carrying no registration (the finding and three evaluations, one after another), costs 1.37 and 1.42 ms; the same three found in the cache at a signed registration, 0.148 and 0.150 ms. `ext::found::pipeline::tests::perf_three_project_extensions_evaluated_or_taken_from_the_cache`, ignored; on a runner, `try` with `-f command="perf -p cineris-core"` runs it. The first turn waits for it.

## Breaks

`mutations/signed-approvals-registration.breaks`, 13 breaks, each caught by `cargo xtask mutate` on the reference machine (12 in one run of `--jobs 2`; the thirteenth after its test was made to bite; `ext-add-binds-no-registration` by hand, below):
- `ext-add-binds-no-registration`: `ext add` pins `registration: None`. Caught by `cineris-cli`'s `ext::tests::an_extension_is_added_listed_turned_off_and_removed` (no `registration` in `pins.toml`). Run by hand, the break made and the test run and failing, since `mutate`'s baseline of `cineris-cli` stops on the system test named under "What ran".
- `an-unsigned-entry-is-taken-for-an-approved-extension`: any entry of the name is taken. Caught by `signed::the_registration_cache_counts_only_at_the_registration_the_pin_signed` and `extensions_found::a_projects_extension_walks_through_its_trust`.
- `an-evaluation-with-no-registration-is-said`: "Registering…" said for a pin with none. Caught by the same two.
- `a-miss-at-a-signed-registration-is-not-said`: never said. Caught by `signed::the_registration_cache_counts_only_…` and `extensions_found::an_approved_extension_the_cache_misses_is_registered_and_the_first_turn_waits_for_it`.
- `a-held-gate-narrows-from-an-unsigned-entry`: a held gate takes any entry at the hash. Caught by `signed::the_registration_cache_counts_only_…` and `extensions_found::a_projects_extension_walks_through_its_trust`.
- `a-taken-extension-at-its-hash-holds-both-gates`: a taken project's extension holds both gates at its approved hash. Not caught at first: the test bound its pin, so the signed entry stood in for the manifest. `extensions_review::a_users_folder_that_cannot_be_opened_takes_every_name` now approves with no registration and checks the prompt is not refused; caught.
- `unverified-pins-always-take-the-manifest` (`unverified_events`, the branch for another hash): caught by `without_engine::tests::an_unread_store_holds_the_users_gates_and_no_projects`, `extensions_hooks::a_store_that_cannot_be_read_holds_the_gates_known_of_an_extension` and two of `signed`.
- `unverified-pins-never-take-the-manifest` (the branch for the pinned hash): caught by `without_engine::tests::an_unread_store_holds_…`, `signed::a_held_entry_approves_nothing_and_keeps_its_gate` and `signed::the_registration_cache_counts_only_…`.
- `a-build-without-the-engine-holds-from-an-unsigned-entry`: caught by `without_engine::tests::an_approved_extensions_gates_hold_without_the_script_engine` and `a_pinned_extension_gone_holds_its_gates_while_the_pins_do_not_count`.
- `a-listing-shows-an-unsigned-entry`: caught by `manage::tests::each_extension_stands_as_a_session_would_judge_it`.
- `disable-names-the-gates-of-an-unsigned-entry`: caught by `signed::a_key_signs_only_as_the_person_and_what_is_read_without_one_opens_nothing`.
- `a-removed-extension-is-said-to-gate-from-an-unsigned-entry`: caught by `signed::what_a_removed_extension_gated_is_said_only_at_its_signed_registration`.
- `the-questions-bytes-are-not-kept`: caught by `extensions_review::after_a_yes_what_the_question_read_is_not_read_again` and `a_folder_changed_while_the_question_is_open_is_pinned_as_listed_and_withdrawn`.

Earlier lists changed to the code as it is now, each run again and caught: `step-28/pinned-projects-judged-by-the-users-pins` (`occurrence: 2`), `step-28/pinned-entry-of-another-name-taken` (its find; `the_registration_cache_is_taken_and_pruned_as_the_pins_say` no longer catches it, since a misfit entry is no longer the signed one, and is dropped from its `caught-by`), `step-28/pinned-missing-entry-left-out`, `step-28-close/a-changed-extension-gates-by-its-manifest-as-found-without-the-engine`; and `step-28/pinned-unopened-root-takes-no-name` run again against the changed test.

## What ran

On the reference machine:
- `cargo xtask check`: fmt, rules, breaks, generated, clippy, no-scripts, no-mcp and deny pass.
- `cargo xtask test --dependents -p cineris-core`: 1133 tests, 1132 pass. The one that fails is `cineris-cli`'s system test `commands::sys_ext_add_disable_and_remove_act_only_on_what_is_shown`, which expects `cineris ext disable` with no terminal to name the gate `tool.before on shell`. With no terminal no key is open, so nothing signed can be checked, and the command now says what the extension registered is not known and that it may hold gates (point 5), and still asks for `--hash`. The test is outside this part's files and is left to the session: its expectation should become "may hold gates".
- `cargo nextest run -p cineris-core --no-default-features --features mcp,sandbox --lib` (the core's unit tests without the engine): 254 pass.
- `cargo xtask mutate --check --tests`: every break applies (5756), and every `caught-by` names a test that exists.
- No `stress` run was made, and no Windows lint: the part adds no code for one system alone.

## For the session to place

For `docs/security.md`, section 3, the bullet "Unsigned until the signed approvals step's second pull request": in place of "and **the registration cache** (`extensions/registered.json`) … binds the cache's entry to the hash in its pin":

> **The registration cache** (`extensions/registered.json`) is not signed, and counts only at the registration a signed pin carries: `cineris ext add` signs the hash of what the extension registered into its pin, and a session takes an entry only where its hash is that registration, evaluating the pinned script otherwise; a held gate narrows from it only there, and while the pins cannot be read or do not count it only adds to a gate on each gating event the manifest lists (at the pinned hash) or both gates. A project's extension approved through the trust question carries no registration and is evaluated at each session's start (link: `architecture/12-extensions.md`, "The registration bound to its pin").

For the outstanding item `docs/outstanding/approvals-signed-with-a-key-that-needs-a-person.md`, its first line: take "the registration cache" out of what "still approve unsigned", and add, in its closed part:

> The registration cache is bound to the pins: an entry counts only where its hash is the registration the pin signed (`cineris ext add` binds it), and is otherwise evaluated again or, for a held gate, never narrows it. A project's pins carry none yet, since the trust question evaluates nothing before the yes; binding them would need the question to evaluate each script in the checks' child first.

For `docs/steps/signed-approvals/answered.md`, finding 8's row: this part settles it; link `parts/registration.md`.

## After the part

- **Placed:** the cache's sentences in [security.md](../../../security.md), section 3. The open item [approvals-signed-with-a-key-that-needs-a-person](../../../outstanding/approvals-signed-with-a-key-that-needs-a-person.md) no longer lists the cache as unsigned, and says what binds it. Finding 8's row in [answered.md](../answered.md) is settled here.
- **`cineris ext disable` names no gate before the password.** It asks for no password, so nothing signed can be checked, and it says only that the extension may hold gates. The system test `commands::sys_ext_add_disable_and_remove_act_only_on_what_is_shown` expects that now. It is the same before-the-password gap as `cineris mcp`'s, and the item [cineris-mcp-asks-no-password-before-it-judges](../../../outstanding/cineris-mcp-asks-no-password-before-it-judges.md) names it too (the maintainers).
- **The core's tests without the script engine.** Since step 30's lifecycle (#151), the core's integration binary had not built without the `scripts` feature, so this part's `no_engine` tests could not run. The fixes to the nightly, merged before this pull request, mended that ([nightly-fixes.md](nightly-fixes.md)). On the branch, the nightly's `no-engine` job then passed (run 47326979283).
