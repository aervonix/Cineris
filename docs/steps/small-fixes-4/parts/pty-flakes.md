# The fourth small fixes: the approvals' terminal tests under load on Windows

The open item "approvals pty tests that fail under load on Windows" (item 12 of the session): four system tests of `cineris-cli` failed now and then in `stress -p cineris-cli --count N --cores 2 --load 6 approv` on a hosted Windows runner, on `main` as on the signed approvals' third pull request, and never on Linux.

## What was found

Both kinds of failure are time, not an order of events: the squeeze makes the runner slow, and two bounds were near what the tests take on an idle runner multiplied by that.

- **The two `attach` tests** (`tui::sys_typing_through_an_approval_over_attach_does_not_answer_it`, `tui::sys_a_server_with_no_terminal_runs_without_approvals_and_attach_asks_no_password`), which failed in about 4 s, each failed one assertion, the same one: `the first frame took 603 to 658 ms, more than 600ms` (try runs 47521984528 on `main` at 6c04fe43, and 47541018771 at 5126af61, five failures in 12 repeats). The bound is `FIRST_FRAME`, a coarse check of the start on a runner that is not loaded; `attach`'s start takes the socket's connection too, and the squeeze put it 4 to 58 ms over. Nothing of what the tests are about (a key typed through a dialog, a server with no terminal) failed.
- **The trust test and the headless run's test** (`commands::sys_permissions_trust_approves_a_projects_extensions_and_mcp_servers_on_a_signed_yes`, `approvals::sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why`) ran out of their 60 s: on run 47521984528 the trust test in 10 of 12 repeats, the headless one in 2, and every repeat that passed took 44 to 60 s. Neither waited on anything in particular: the test kit's report at 48 s showed no wait in progress and the third start of the binary at a terminal under way. A run of the two with each chunk of the terminal's output timed (a commit made for it and dropped; try runs 47543195954 under the squeeze and 47543198499 without) said where the time goes: **without the squeeze the trust test took 0.64 s and each run at a terminal 0.12 to 0.19 s; under it, 58 s, and each run at a terminal 17 to 22 s.** A run of the binary with no terminal took 0.3 to 0.4 s under the squeeze (15 times slower), and one through ConPTY about 120 times slower: each piece of output came 150 to 600 ms after the one before, so every frame (each character of the password's 22 is a frame of its own), every JSON line and the shell's start each cost that. The trust test runs the binary at a terminal three times, and the headless one three times as well. The key's derivation is not it: the tests' key file is at a test's cost (`Cost::new(64, 1, 1)`), and the test kit's own derivations took 12 to 27 ms under the squeeze.
- **Seen, not followed:** under the squeeze the first character of the password showed about 2.8 s after it was sent, then one character every 100 ms (try run 47543949438); without the squeeze the whole password showed within milliseconds. Its cause was not found (the dialogs' rule and the decoder's hold while the terminal's replies are due are the candidates); it costs each run at a terminal about 3 s under the squeeze and nothing without it.

## What was changed

Tests only; no product code.

- **`attach`'s first frame is waited for without its time judged** in the two `attach` tests of an approval (`first_frame_untimed`, `drawn_before_trust` in `tests/system/tui.rs`). The bound still holds `attach`'s start where the start is what is tested: `sys_attach_runs_a_turn_on_the_server_and_its_session_outlives_it` (twice) and `sys_attach_ends_when_the_server_goes`, and the application's in the other tests of `tui.rs`. A longer bound was not taken: the reviewer's rule, and the squeeze can make any bound miss.
- **The two slow tests are two tests each, with no start of the binary repeated.**
  - The trust test keeps the runs with no terminal, the no and the yes at a terminal, and the test kit's trust held to what they wrote; its last answer, a no once everything is approved, which shows the extension and the server again as unchecked, is `commands::sys_permissions_trust_shows_what_it_approved_again_unchecked`, which starts from the test kit's trust (`Machine::trusted(false)` then `trusted(true)`, which the first test holds to the command's no and yes). The project's set-up is `with_an_extension_and_a_server`, shared.
  - The headless test keeps the piped run and the run at a terminal with the password; `Esc` and `Ctrl+C` at the password are `approvals::sys_a_headless_runs_approvals_password_answered_with_esc_or_ctrl_c`, on a machine of its own set up the same way.
  - The breaks whose catch moved name the new tests (`mutations/signed-approvals-full-review-fronts.breaks`: `the-store-named-it-is-said-approved`, `ctrl-c-at-a-runs-password-goes-on-without`, `the-prompt-does-not-tell-ctrl-c-from-esc`).
- No break list of its own: the change is of tests, and the breaks above, run again, show the new tests catch what the old ones did.

## Measured

- **Before:** 12 repeats on a Windows runner under `--cores 2 --load 6`: four tests failed 2, 10, 2 and 1 times on `main` at 6c04fe43 (try run 47521984528); two failed 1 and 4 times at 5126af61 (try run 47541018771), the other two passing but in 39 to 60 s.
- **After:** `stress -p cineris-cli --count 10 --first-seed S --cores 2 --load 6 --strict approv` with S at 0, 10 and 20 (seeds 0 to 29, 45 tests each; three runs because 30 repeats in one do not fit the job's 35 minutes), every test passed every time: try runs 47544736452, 47544739129 and 47544741644. The slowest repeat of each, of its 60 s: the trust test 44.2 s, the new trust test 22.4 s, the headless test 27.4 s, the new headless test 31.4 s, the two `attach` tests 6.7 and 17.5 s.
- **The tiers' cost on Windows,** an A/B against `main` on one runner, three rounds each (try run 47544753209): tier 3 of `cineris-cli` 23.3 s to 23.6 s (+0.3 s, 76 to 78 tests; the two new tests 0.26 and 0.15 s, the two shortened ones 0.23 and 0.08 s less), tier 1 0.9 to 1.0 s (no test of it changed), the job's wall time 26.7 to 27.1 s.

## Left open

- The trust test's slowest repeat is still 44 s of its 60 under the squeeze: two runs at a terminal of about 20 s each. A third answer added to it would bring the failures back.
- The first-frame bound fails under the squeeze in any test that judges it; the tests named above that keep it are not in the `approv` filter, and were not run squeezed.
- The 2.8 s before the password's first character shows under the squeeze, above.
