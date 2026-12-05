Four of `cineris-cli`'s system tests of the approvals at a terminal fail now and then on a hosted Windows runner under load, on `main` as on the signed approvals' third pull request, and one of them ran out of its 60 s in 10 of 12 repeats.

- Area: cineris-cli
- Owner: the next small-fix session, the maintainers
- Flaky: `cineris-cli::system commands::sys_permissions_trust_approves_a_projects_extensions_and_mcp_servers_on_a_signed_yes`
- Flaky: `cineris-cli::system approvals::sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why`
- Flaky: `cineris-cli::system tui::sys_a_server_with_no_terminal_runs_without_approvals_and_attach_asks_no_password`
- Flaky: `cineris-cli::system tui::sys_typing_through_an_approval_over_attach_does_not_answer_it`

| Item | Who | When |
|---|---|---|
| **What was seen** (2026-12-05). `stress -p cineris-cli --count N --cores 2 --load 6 approv` on a hosted Windows runner, through `try`, failed the same four tests on `main` (6c04fe43, 12 repeats) and on the signed approvals' third pull request (6493e9ba, 21 repeats before the job's 35 minutes ran out). The trust test ran out of its 60 s each time it failed; the other three failed in about 4 s, or ran out of time once. Linux passed every repeat. The tests were left as they are. **Times each failed:** `commands::sys_permissions_trust_approves_a_projects_extensions_and_mcp_servers_on_a_signed_yes`, 10 of 12 on `main` and 3 of 21 on the pull request; `approvals::sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why`, 2 and 1; `tui::sys_a_server_with_no_terminal_runs_without_approvals_and_attach_asks_no_password`, 2 and 5; `tui::sys_typing_through_an_approval_over_attach_does_not_answer_it`, 1 and 4. **Where to look first.** The trust test's timeouts, nine in ten on `main` with two cores, look like the key's derivation (Argon2id at the approvals' cost) or a wait at the pseudo-console starved of time rather than a race: its output under `--cores 2` says which. The attach tests fail in seconds, which points at an order of events: run one again with `CINERIS_TEST_SEED` and its failure's output (`try-result RUN --output TEST`); `stress` prints no test's output. **Done when** `stress -p cineris-cli --count 30 --cores 2 --load 6 approv` passes on a Windows runner, and these lines go. | The next small-fix session | Before the first release |
