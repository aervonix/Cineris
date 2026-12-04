# Signed approvals, part: the password prompts' tests, in the binary's own process and in the nightly

The A/B of the branch against `main` on one Windows runner (`try` 47257401629, a runner whose test processes start in 6 ms, three rounds against `main` at 43afde1c) put the system tier at 83.0 s against 73.4 s: +9.7 s, where the line agreed for this work was +3 s. Read test by test ([test-cost.md](test-cost.md) has the earlier part's reading):

| What | Tier 3 on the runner |
|---|---|
| The console host each command now starts with on Windows ([windows-console.md](windows-console.md)): `cineris-tools`, `cineris-session`, the sandbox's tree test, the binary's tests of a running command | about 2.8 s |
| The new system tests of the password prompts, each a start of the binary through ConPTY | about 4.2 s |
| The binary's other tests that now sign (a project trusted with `permissions trust` on the next start, the examples, and others) | about 1.7 s |
| `cineris-core`'s trust tests | about 1.3 s |

The maintainers settled three things (rule 11):

1. **The prompts' logic is tested in the binary's own process,** on every system: this part's change to `crates/cineris-cli`.
2. **The prompts' system tests whose logic is tested so run on Windows in the nightly,** and stay blocking on Linux: the pattern of the git tools' tests ([testing-and-ci.md](../../../testing-and-ci.md), "A system test that starts more than about 20 processes"). The condition: each one moved has a blocking twin in the binary's process, so that a change to what a prompt does on Windows still fails a pull request, and only ConPTY's end-to-end leg waits for the nightly.
3. **The console host's cost is the console change's,** a measured cost of each command on Windows ([performance-budgets.md](../../../performance-budgets.md), "Starting a shell command").

The tier-2 cost (+3.3 s on the same runner, over the +1 s line) is accepted for the first pull request, since `main` freed 6.2 s by running Windows' tiers 1 and 2 one at a time.

## The change

Every prompt for the approvals' password reads it through `Prompt` (`crates/cineris-cli/src/approvals.rs`): the terminal taken for it (`PasswordTerminal`), or in a test a script of what was typed. And each asks whether it may ask through a `MayAsk` it is given: `approvals::may_ask` in the product, which asks the process hardening whether a debugger is attached (and on Windows whether the process could close itself), or a test's answer. The product's paths are the same:
- `key_at_terminal` is `key_with` over the terminal it took;
- `open_at_start` is `unlock_at_start` over the terminal, which it then puts back;
- `approvals setup` and `reset` are `before_asking`, then `chosen` over the terminal;
- the application's `CoreApprovals` keeps its `may_ask`.

A test's home and core are `crate::test_home` (a home of the test's own, and a core in the process that reads nothing of the machine's), which `ext`'s tests now share.

The application's debugger test, `sys_the_application_asks_no_password_while_a_debugger_is_attached`, keeps one start of its four: a debugger attached before the session opens keeps the dialog from opening. Its other three (`unlock`, `sign` and `set_up` refusing a password read while one was attached) are tested in the process.

## The system tests run on Windows by the nightly, and their twins

Each is ignored on Windows with a reason that ends "the nightly runs it on Windows", and named in `PROMPT_TESTS_ON_WINDOWS` (`xtask/src/nonblocking.rs`). The nightly runs them by name with `cargo xtask prompt-tests-on-windows`, which fails unless each one ran and passed. On Linux each stays blocking.

| Moved (`cineris-cli::system approvals::…`) | Its blocking twin, on every system |
|---|---|
| `sys_approvals_setup_chooses_a_password_twice_unechoed` | `cineris-cli` `approvals::tests::a_set_up_asks_to_choose_and_a_second_is_refused_before_anything_is_asked`; the chosen password's rules on `cineris-tui`'s fake terminal (`secret::password::tests::a_chosen_password_has_at_least_twelve_characters`, `…::a_chosen_password_typed_differently_the_second_time_is_asked_again`, `…::at_a_terminal_a_password_is_chosen_by_typing_it_twice`) |
| `sys_approvals_reset_and_status` | `approvals::tests::a_reset_warns_first_and_status_counts_what_it_took_the_signature_off`, with `…::the_status_says_what_carries_a_signature_and_that_nothing_is_checked` and `…::a_reset_says_each_store_it_left_as_it_was` |
| `sys_ext_add_is_signed_with_the_password_at_a_terminal` | `approvals::tests::a_subcommands_yes_asks_again_for_a_wrong_password_and_signs_with_the_right_one`; `ext::tests::a_signed_change_is_asked_only_at_a_terminal_and_no_hash_replaces_it` and `ext::tests::a_yes_is_the_persons_at_a_terminal_and_the_shown_hash_without_one` |
| `sys_no_password_is_asked_at_a_subcommand_or_a_run_while_a_debugger_is_attached` | `approvals::tests::no_prompt_asks_while_a_debugger_is_attached`, with `…::a_set_up_asks_to_choose_…` (the debugger is said before the missing terminal) and `…::no_password_is_asked_while_a_debugger_is_attached` |
| `sys_the_application_asks_for_the_password_when_a_session_has_approvals_to_use` | `interactive::tests::approvals::a_session_with_a_signed_projects_trust_asks_and_the_persons_password_opens_it`; the dialog on `cineris-tui`'s fake terminal (`app::state::approvals::tests::a_session_with_approvals_to_use_opens_after_the_password`, `…::esc_opens_the_session_without_the_approvals`) |
| `sys_a_sessions_command_may_read_the_status_and_not_reset_the_password` (a headless run whose command starts PowerShell and the binary in it) | Guard A over the binary's own commands: `cineris-cli` `nested::tests::each_command_is_refused_by_the_engine_exactly_when_its_standing_says` and `…::the_engines_table_reads_the_same_with_this_grammar`, `cineris-policy` `approving::tests::the_fallback_refuses_exactly_the_tables_refused_lines` |

What only the moved tests check, and so what a Windows pull request no longer checks until the nightly:
- that ConPTY carries the prompt and echoes nothing typed;
- that a set-up writes the key at the standard cost (the code that chooses it has no per-system path);
- that a headless run's shell finds the binary.

The headless run's own system test, `sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why`, stays blocking on both systems. Its logic is also tested in the process now (`approvals::tests::a_headless_runs_password_opens_the_approvals_or_goes_on_without_them`).

## The breaks

The breaks that changed the prompts' refusals now name their twins. A break the system test alone caught on Linux is now also caught on Windows:

| Break | List | Code | Caught by |
|---|---|---|---|
| `key-at-terminal-asks-while-traced` | `full-review-fronts` | `key_with` | the unit test, and the system test |
| `open-at-start-asks-while-traced` | `full-review-fronts` | `unlock_at_start` | the unit test, and the system test |
| `setup-asks-while-traced` | `full-review-fronts` | `before_asking` | the unit test, and the system test |
| `the-program-says-no-debugger-before-the-dialog` | `full-review-fronts` | | the unit test, and the system test's one start |
| `unlock-asks-while-traced`, `set-up-asks-while-traced`, `sign-asks-while-traced` | `full-review-fronts` | | `interactive::tests::approvals::no_call_made_with_a_password_goes_on_while_a_debugger_is_attached` alone: the system test no longer starts the application for them |
| `ctrl-c-at-a-runs-password-goes-on-without` | `full-review-fronts` | | `a_headless_runs_password_…`, and the system test |
| `a-headless-run-at-a-terminal-does-not-open-the-approvals` | `front-ends` | | `a_headless_runs_password_…`, and the system test |

## Measured

The A/B of the branch against `main` on one Windows runner after this part (`try --final`, run 47283964672, the median of 5 rounds, a runner at 7 ms a process start):

| Tier | The branch | `main` | Change |
|---|---|---|---|
| 1, unit | 28.9 s (3,898 tests) | 23.8 s (3,769) | +5.1 s |
| 2, integration | 63.1 s (2,096 tests) | 55.1 s (2,062) | +8.0 s |
| 3, system | 113.5 s (309 tests) | 101.5 s (293) | +12.0 s |

The runner was slow: `main` itself was over the budgets of tiers 2 and 3 on it, where the earlier A/B's runner had `main`'s tier 2 at 40.3 s. The change by round in tier 2 was +2.0, +1.5, +5.1, +11.6 and +9.1 s, so its median is the runner's spread as much as the branch's. What moved most is `cineris-core`'s integration tests (+5.4 s, its new signed tests) and `cineris-cli`'s system tests (+4.1 s, the prompts' tests on Linux, where they still block). The pull request's own checks are the measure held to the budgets.

On the reference machine, the seven tests added here take 5 to 16 ms each.
