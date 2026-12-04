# Signed approvals, part: what its tests cost, a second pass

The maintainers held the pull request at tier 2 at most about 3 s and tier 3 at most about 6 s over `main` on one Windows runner, as the median of an A/B. [prompt-tests.md](prompt-tests.md)'s last A/B had them at +8.0 s and +12.0 s, on a slow runner. This part cuts what the step's own tests pay again, without dropping a rule tested, and measures what of tier 3 is the console change's product cost rather than a test's. No budget is loosened.

## What a test pays once

- **One person and one key a process.** `cineris-core`'s integration tests made the test person, and derived the person's key from the password (Argon2id at the test's cost), at each core a test opened, and again at each signing. They now make each once a process (`crate::person()`, `crate::person_key()`, `crate::model_key()`, each in a `OnceLock`), and every call site takes the one made.
- **`ring` optimised under `ci`.** Every read of a signed store checks each entry's Ed25519 signature, and every yes signs one. Unoptimised (the `ci` profile builds third-party crates at `opt-level = 0`), a check took 135 µs and a signature 58 µs on the reference machine; at `opt-level = 2`, 27 µs and 15 µs. `ring` is now among the packages `ci` optimises (`Cargo.toml`, beside `argon2`, `sha2` and `blake2`), and the cost is a build of one crate more at that level.

## The core's tests that tell one story

Thirty-one of the `cineris-core::it` tests this step added are nine now. Each was a process, a runtime, a world and a core at least, 19 to 404 ms on a hosted Windows runner. Every assertion is kept, in the order it was made, with its message; each step is numbered in its test, and its documentation says which test it was. A step keeps a world of its own where its state (key files, stores, the scripted model's requests) would reach the next, and a core of its own where a core keeps what it was answered. The milliseconds are the Windows runner's medians before.

| Now | Was |
|---|---|
| `signed::the_trust_question_takes_only_the_persons_signed_yes_to_its_own_reading`, four steps, a world each | 1. `a_yes_trusts_only_signed_by_the_person` (87), 2. `a_question_is_put_only_with_a_proposal_from_its_own_reading` (53), 3. `the_question_is_put_three_times_at_most_when_the_entry_moves_under_each_yes` (89), 4. `a_project_whose_signature_a_reset_took_off_is_asked_about_again` (62) |
| `signed::a_projects_pins_hold_their_gates_wherever_its_trust_does_not_count`, eight steps | 1–6. `a_projects_pinned_hook_holds_its_gate_wherever_its_trust_does_not_count` (288); with the script engine, a world each: 7. `under_trust_project_without_the_key_a_pinned_extensions_gate_holds` (58), 8. `a_project_trusted_with_another_key_or_copied_from_another_is_not_trusted` (107) |
| `signed::the_users_pins_count_only_signed_by_the_open_key` (with the script engine), nine steps, a world each | 1–4. `a_users_pinned_extension_counts_only_signed_by_the_open_key` (156), 5. `a_pin_taken_out_by_hand_lifts_no_gate` (62), 6. `an_older_pin_store_approves_nothing_and_keeps_its_gates` (59), 7. `a_pinned_users_extension_gone_holds_its_gates_without_the_key` (58), 8. `the_pin_store_deleted_whole_holds_nothing` (62), 9. `a_folder_of_the_users_that_takes_a_projects_name_releases_no_gate` (103) |
| `signed::a_held_entry_approves_nothing_and_keeps_its_gate` (with the script engine), four steps | 1. `a_held_entry_alone_approves_loads_and_adds_prompt_text_for_nothing` (102), 2. `a_trust_that_leaves_an_extension_out_keeps_the_gate_an_unsigned_entry_pinned` (83), 3. `a_held_extension_whose_folder_is_gone_is_listed_as_removed_and_never_as_approved` (43), on step 2's world and core, 4. `an_unrelated_yes_keeps_the_gate_of_a_pin_it_did_not_show` (178) |
| `signed::a_key_signs_only_as_the_person_and_what_is_read_without_one_opens_nothing`, three steps, a world each | 1. `what_carries_a_signature_is_counted_and_nothing_is_opened` (39), 2. `a_key_that_may_not_sign_is_refused_and_writes_nothing` (65; its adding and removing part with the script engine), 3. `the_gates_a_disable_lets_go_are_found_without_the_key` (32; with the script engine) |
| `signed::a_reset_is_blocked_by_nothing_another_program_leaves`, five steps, a world each | 1. `a_store_not_understood_does_not_block_a_reset` (40), 2. `a_folder_at_a_locks_name_does_not_block_a_reset` (33), 3. `a_held_lock_is_waited_for_no_longer_than_the_wait` (40), 4. `what_stands_at_the_key_files_name_is_moved_aside_at_a_reset` (53), 5. `a_reset_writes_the_standard_cost` (19) |
| `hook_trust::a_core_with_no_key_lists_what_the_store_names_and_takes_out_only_that`, two steps on one world | 1. `a_core_with_no_key_lists_what_the_store_names_and_is_removed` (40), 2. `what_a_core_with_no_key_lists_as_removed_is_taken_out_only_as_listed` (96), which takes step 1's trusted project and approved extension rather than trusting again |
| `hook_trust::a_projects_trust_that_stops_counting_mid_session_holds_its_gates`, two steps | 1. `a_projects_held_gates_hold_when_its_trust_stops_counting` (196), 2. `a_projects_extension_holds_its_gates_when_its_trust_stops_counting` (404) |
| `trusting::a_trust_pins_only_what_was_read_and_shown_and_signed`, two steps, a world each | 1. `a_trust_is_refused_when_the_rules_changed_after_they_were_shown` (86), 2. `a_store_of_an_older_version_is_asked_about_again` (114) |

`signed::a_state_directory_without_its_write_does_not_block_a_reset` (Unix) stays a test of its own, and so does `mcp_held::an_unsigned_allow_runs_nothing_and_the_tool_stays_held`.

**Where the time went, and what was shared:**

- **The trust that stops counting mid-session** (the 404 and 196 ms tests) had a world, a core and a session for each case. Its hooks' cases are one world and one session now, run in turn, the person signing again between two (a trust, then a reload). Its extension's cases are one world, one core and two sessions, nine looks where there were four worlds and eleven: the extensions' pipeline says a notice once a session (`Held::told`, by its text), and the case of an unsigned entry with the cache emptied says the same notice as the unsigned one, so it starts the second session, followed by the store deleted whole.
- **The project's pinned hook** (288 ms): three of its steps opened one session for the trust question and a second, logged, for the turn. One session in memory does both now (`open_front`, and `read_in` in place of `read_in` and `read_once`): three sessions fewer, and no log written. Each step keeps a core of its own, as a core keeps a not-now answer and two steps need to be asked.
- **Held entries:** steps 2 and 3 had the same set-up, and share a world and a core: a world, a core, a trust and a strip fewer.

**Changed in form, not in meaning** (each assertion's expected value and message are as they were):

- In the trust that stops counting mid-session, "the notice is said once" is counted from where each case began, before and after, since the cases share a session.
- Where steps share a session, the number of questions asked (`asked.len() == 1`) and the first look's assertions are made once for the shared session.

## One `permissions trust` test of both kinds

`commands::sys_permissions_trust_approves_a_projects_extensions_on_a_signed_yes` and `sys_permissions_trust_approves_a_projects_mcp_server_on_a_signed_yes` started the binary at a terminal for the same rule, one kind each. They are one test now, `sys_permissions_trust_approves_a_projects_extensions_and_mcp_servers_on_a_signed_yes`, on one project with an extension and a server: both kinds' shown text, a wrong hash of each, one run with no terminal naming both, then at the terminal a no (neither pinned), a yes (both approved) and a no that keeps both, and the file the command wrote compared with what `Machine::trusted` writes. Its breaks name it, and were caught.

## The breaks

Sixty-one breaks in nine lists named a folded test, and name its story now; a list that named two folded tests names their story once. All 61 were caught, each by its story among other tests, on the reference machine. The lists: `signed-approvals-core-wiring`, `-extensions-mid-session`, `-fixes-c`, `-full-review-core`, `-full-review-fronts`, `-review-fixes-core`, `-review-three`, `-round-two`, and step 23's `step-23-followups`.

## The console host's share of tier 3

An A/B of the pull request against itself with the console change taken out (`try` 47294262908: commands started with no console of their own, a commit made for the measurement only and never in the pull request; the console change's own tests failed in it, as they should), five rounds on a runner at 5 ms a process start, put the console host each command now starts at 4.2 s of tier 3, about 7 s scaled to a slow runner: `cineris-core` 1.5 s (the harness's own git, `without_console`), `cineris-tools` 1.0 s, `cineris-cli` 0.85 s, `cineris-sandbox` 0.5 s, `cineris-session` 0.2 s. It is the product's cost of [the console change](windows-console.md), not a test's, and the maintainers count it so: [performance-budgets.md](../../../performance-budgets.md) and the step's `ci.md` say so beside the tier times. Of tier 3's growth that is left, most is the person's password at a pseudo-terminal (ConPTY), about 0.4 s a start on a hosted Windows runner.

## Measured

Two A/Bs of the branch against `main` on hosted Windows runners, five rounds each, both at 7 ms a process start, after this part and the rebases onto step 30's commands and its close (runs 47308296225 and 47308368531; [ci.md](../ci.md) has their tables). Two A/Bs of the same code before this part differed by 5 s in tier 2's median, so the measure is the two together.

| The branch against `main`, on one runner | Before this part ([prompt-tests.md](prompt-tests.md), a slow runner) | The first A/B | The second A/B |
|---|---|---|---|
| Tier 1 | +5.1 s | +1.2 s | +0.6 s |
| Tier 2 | +8.0 s | +3.2 s | +2.2 s |
| Tier 3 | +12.0 s | +8.1 s | +7.4 s |
| Tier 3 less the console host's 4.2 s | | +3.9 s | +3.2 s |

Tier 2 is at the maintainers' line of about 3 s, and tier 3 less the console host under their 6 s.
