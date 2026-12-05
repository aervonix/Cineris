# After reasoning-once: a reasoning's text held once, and the messages shared with each request

## The final checks' A/B

<!-- written by cargo xtask ci-times, section "The final checks' A/B": it replaces this up to the end mark -->
### Windows, both trees on one runner

`try` with `-f against=main` (run 47562803848), the median of 5 runs each, on one runner at 6.0 ms a process start:

| Tier | The PR | Main | Change | Budget |
|---|---|---|---|---|
| 1, unit | 24.1 s (4,109 tests) | 23.7 s (4,100) | +0.3 s | 25 s |
| 2, integration | 50.0 s (2,148 tests) | 49.6 s (2,144) | +0.4 s | 40 s |
| 3, system | 93.2 s (320 tests) | 93.0 s (320) | +0.2 s | 90 s |

Round by round, each pair measured on one runner: base / head, in seconds above the start of a test's process (6.0 ms, both sides). The change is the median of the rounds' differences (head − base); each side's median is of its rounds.

| Tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| 1, unit | 26.4 / 21.6 | 21.5 / 23.9 | 23.4 / 27.2 | 25.2 / 25.4 | 24.4 / 24.2 | +0.2 s | 24.2 s | 24.4 s |
| 2, integration | 51.5 / 48.8 | 48.2 / 49.9 | 48.3 / 52.3 | 51.8 / 50.2 | 51.1 / 50.6 | −0.5 s | 50.2 s | 51.1 s |
| 3, system | 196.5 / 92.8 | 92.4 / 91.2 | 93.8 / 93.7 | 92.5 / 96.5 | 94.8 / 95.5 | −0.1 s | 93.7 s | 93.8 s |

Crates the diff touches (`0672201...361e51d`, 49 file(s) changed):

| Crate, tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| cineris-tools, 1, unit | 0.9 / 0.4 | 0.4 / 0.5 | 0.5 / 0.9 | 0.7 / 0.7 | 0.7 / 0.6 | −0.1 s | 0.6 s | 0.7 s |
| cineris-tools, 2, integration | 2.8 / 2.3 | 2.5 / 2.7 | 2.6 / 2.9 | 2.8 / 2.7 | 2.7 / 2.6 | −0.1 s | 2.7 s | 2.7 s |
| cineris-tools, 3, system | 40.0 / 17.7 | 17.7 / 17.4 | 18.2 / 17.8 | 17.7 / 19.1 | 18.7 / 18.3 | −0.3 s | 17.8 s | 18.2 s |
| cineris-core, 1, unit | 1.6 / 1.6 | 1.3 / 1.3 | 1.2 / 1.7 | 1.6 / 1.3 | 1.4 / 1.5 | +0.0 s | 1.5 s | 1.4 s |
| cineris-core, 2, integration | 26.3 / 25.6 | 25.1 / 25.6 | 25.0 / 26.7 | 26.1 / 25.6 | 26.0 / 25.8 | −0.1 s | 25.6 s | 26.0 s |
| cineris-core, 3, system | 55.5 / 23.9 | 24.0 / 23.8 | 24.2 / 24.6 | 24.1 / 24.7 | 24.4 / 24.6 | +0.2 s | 24.6 s | 24.2 s |
| cineris-agent, 1, unit | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.3 / 0.2 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-agent, 2, integration | 2.9 / 2.7 | 2.6 / 2.7 | 2.4 / 2.9 | 3.2 / 2.9 | 2.8 / 3.1 | +0.2 s | 2.9 s | 2.8 s |
| cineris-protocol, 1, unit | 0.1 / 0.2 | 0.0 / 0.2 | 0.1 / 0.2 | 0.1 / 0.2 | 0.1 / 0.2 | +0.1 s | 0.2 s | 0.1 s |
| cineris-llm, 1, unit | 0.6 / 0.4 | 0.5 / 0.6 | 0.4 / 0.6 | 0.7 / 0.5 | 0.6 / 0.6 | +0.0 s | 0.6 s | 0.6 s |
| cineris-llm, 2, integration | 3.8 / 3.5 | 3.4 / 3.8 | 3.5 / 3.9 | 4.0 / 3.7 | 3.8 / 3.7 | −0.1 s | 3.7 s | 3.8 s |
| cineris-llm, 3, system | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-tui, 1, unit | 9.7 / 7.8 | 8.0 / 8.5 | 8.8 / 9.2 | 9.2 / 9.2 | 8.5 / 8.5 | +0.1 s | 8.5 s | 8.8 s |
| cineris-tui, 2, integration | 3.5 / 3.1 | 3.2 / 3.1 | 3.2 / 3.2 | 3.1 / 3.2 | 3.2 / 3.1 | +0.0 s | 3.1 s | 3.2 s |
| cineris-tui, 3, system | 1.2 / 1.2 | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.8 | 0.9 / 1.0 | +0.0 s | 0.8 s | 0.8 s |
| cineris-session, 1, unit | 0.2 / 0.1 | 0.1 / 0.2 | 0.1 / 0.2 | 0.2 / 0.1 | 0.2 / 0.1 | +0.0 s | 0.1 s | 0.2 s |
| cineris-session, 2, integration | 2.5 / 2.5 | 2.4 / 2.5 | 2.5 / 2.5 | 2.5 / 2.5 | 2.7 / 2.5 | +0.0 s | 2.5 s | 2.5 s |
| cineris-session, 3, system | 3.4 / 3.6 | 3.5 / 3.4 | 3.5 / 3.6 | 3.5 / 3.7 | 3.7 / 3.6 | +0.0 s | 3.6 s | 3.5 s |
| cineris-testkit, 1, unit | 0.6 / 0.2 | 0.2 / 0.4 | 0.3 / 0.5 | 0.3 / 0.3 | 0.4 / 0.2 | +0.0 s | 0.3 s | 0.3 s |
| cineris-testkit, 3, system | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.4 | 0.4 / 0.5 | 0.4 / 0.4 | +0.0 s | 0.4 s | 0.4 s |

Files in no crate's folder: `docs/outstanding/README.md`, `docs/outstanding/a-reply-text-or-a-tool-call-held-twice-in-the-session.md`, `docs/outstanding/the-openai-chat-writer-copies-each-stored-block.md`, `docs/performance-budgets.md`, ….

The other crates:

| Crate, tier | Round 1 | Round 2 | Round 3 | Round 4 | Round 5 | Change | The PR | Main |
|---|---|---|---|---|---|---|---|---|
| xtask, 1, unit | 6.0 / 5.0 | 5.3 / 5.6 | 5.9 / 6.5 | 5.1 / 6.5 | 5.8 / 5.5 | +0.3 s | 5.6 s | 5.8 s |
| xtask, 3, system | 9.8 / 8.5 | 8.5 / 8.6 | 8.7 / 8.7 | 8.5 / 9.0 | 8.8 / 8.8 | +0.0 s | 8.7 s | 8.7 s |
| cineris-base, 1, unit | 1.0 / 0.8 | 0.8 / 1.0 | 0.7 / 1.1 | 1.1 / 0.8 | 0.9 / 1.1 | +0.2 s | 1.0 s | 0.9 s |
| cineris-base, 2, integration | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.3 | 0.3 / 0.2 | 0.2 / 0.3 | +0.1 s | 0.2 s | 0.2 s |
| cineris-base, 3, system | 2.0 / 1.0 | 1.0 / 1.1 | 1.1 / 1.4 | 1.0 / 1.1 | 1.1 / 1.0 | +0.1 s | 1.1 s | 1.1 s |
| cineris-rpc, 2, integration | 1.6 / 1.7 | 1.6 / 1.6 | 1.7 / 1.7 | 1.7 / 1.8 | 1.8 / 1.6 | +0.1 s | 1.7 s | 1.7 s |
| cineris-rpc, 3, system | 23.9 / 1.0 | 0.9 / 0.9 | 1.0 / 0.9 | 1.1 / 0.9 | 0.9 / 0.9 | −0.1 s | 0.9 s | 1.0 s |
| cineris-cli, 1, unit | 1.5 / 1.4 | 1.3 / 1.4 | 1.3 / 1.5 | 1.5 / 1.4 | 1.4 / 1.5 | +0.1 s | 1.4 s | 1.4 s |
| cineris-cli, 3, system | 53.0 / 29.8 | 29.9 / 29.5 | 30.2 / 30.1 | 29.9 / 30.7 | 30.0 / 30.6 | −0.1 s | 30.1 s | 30.0 s |
| cineris-sandbox, 1, unit | 0.2 / 0.1 | 0.1 / 0.1 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.1 | +0.0 s | 0.1 s | 0.2 s |
| cineris-sandbox, 3, system | 3.0 / 3.1 | 3.1 / 3.0 | 3.1 / 3.0 | 3.0 / 3.3 | 3.2 / 3.3 | +0.1 s | 3.1 s | 3.1 s |
| cineris-config, 1, unit | 0.3 / 0.2 | 0.2 / 0.3 | 0.2 / 0.3 | 0.3 / 0.2 | 0.2 / 0.3 | +0.1 s | 0.3 s | 0.2 s |
| cineris-config, 2, integration | 1.2 / 1.2 | 1.3 / 1.2 | 1.1 / 1.3 | 1.3 / 1.2 | 1.3 / 1.4 | +0.0 s | 1.2 s | 1.3 s |
| cineris-config, 3, system | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.3 / 0.3 | +0.0 s | 0.2 s | 0.2 s |
| cineris-policy, 1, unit | 1.2 / 1.2 | 1.1 / 1.3 | 1.2 / 1.3 | 1.3 / 1.2 | 1.3 / 1.3 | +0.0 s | 1.3 s | 1.2 s |
| cineris-policy, 2, integration | 1.6 / 1.5 | 1.5 / 1.6 | 1.6 / 1.7 | 1.6 / 1.6 | 1.6 / 1.5 | +0.0 s | 1.6 s | 1.6 s |
| cineris-policy, 3, system | 3.4 / 1.6 | 1.7 / 1.6 | 1.7 / 1.7 | 1.6 / 1.8 | 1.7 / 1.9 | −0.1 s | 1.7 s | 1.7 s |
| cineris-term, 1, unit | 0.5 / 0.3 | 0.3 / 0.4 | 0.4 / 0.5 | 0.4 / 0.4 | 0.5 / 0.3 | −0.1 s | 0.4 s | 0.4 s |
| cineris-term, 2, integration | 0.8 / 0.7 | 0.7 / 0.7 | 0.8 / 0.7 | 0.8 / 0.7 | 0.8 / 0.7 | +0.0 s | 0.7 s | 0.8 s |
| cineris-term, 3, system | 0.5 / 0.5 | 0.5 / 0.4 | 0.5 / 0.5 | 0.5 / 0.5 | 0.4 / 0.5 | +0.0 s | 0.5 s | 0.5 s |
| cineris-ext, 1, unit | 0.9 / 0.7 | 0.8 / 0.7 | 1.0 / 1.0 | 1.0 / 1.1 | 0.9 / 1.1 | +0.0 s | 1.0 s | 0.9 s |
| cineris-ext, 2, integration | 1.3 / 1.2 | 1.1 / 1.1 | 1.1 / 1.3 | 1.3 / 1.2 | 1.3 / 1.2 | −0.1 s | 1.2 s | 1.3 s |
| cineris-ext, 3, system | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.1 s |
| cineris-mcp, 1, unit | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.1 | 0.0 / 0.0 | +0.0 s | 0.0 s | 0.0 s |
| cineris-mcp, 2, integration | 0.6 / 0.5 | 0.5 / 0.7 | 0.6 / 0.7 | 0.7 / 0.6 | 0.6 / 0.6 | +0.0 s | 0.6 s | 0.6 s |
| cineris-index, 1, unit | 0.8 / 0.8 | 0.8 / 0.8 | 0.8 / 0.9 | 0.9 / 0.8 | 0.8 / 0.9 | +0.0 s | 0.8 s | 0.8 s |
| cineris-index, 2, integration | 1.0 / 0.9 | 0.9 / 1.0 | 0.9 / 1.1 | 1.0 / 1.0 | 1.0 / 1.0 | +0.0 s | 1.0 s | 1.0 s |
| cineris-knowledge, 1, unit | 0.0 / 0.0 | 0.0 / 0.1 | 0.0 / 0.1 | 0.1 / 0.1 | 0.1 / 0.1 | +0.0 s | 0.1 s | 0.0 s |
| cineris-knowledge, 2, integration | 1.1 / 1.0 | 1.0 / 1.2 | 1.0 / 1.2 | 1.1 / 1.1 | 1.2 / 1.2 | +0.0 s | 1.2 s | 1.1 s |
| cineris-stats, 1, unit | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |
| cineris-stats, 2, integration | 0.3 / 0.2 | 0.2 / 0.2 | 0.2 / 0.3 | 0.2 / 0.2 | 0.2 / 0.2 | +0.0 s | 0.2 s | 0.2 s |

3 row(s) under 0.05 s in every round on both sides are left out.

<!-- end of what cargo xtask ci-times wrote, section "The final checks' A/B" -->

## On the pull request

<!-- written by cargo xtask ci-times: it replaces this up to the end mark -->
Pull request 180, on `main` at `5672a7e`. "Main" is main's own run at `5672a7e` (run 47551478329).
The PR's run is 47562847774, at `361e51d`.

| Job | Main, `5672a7e` | The PR at `361e51d` |
|---|---|---|
| `lint-linux` | 113 s | 89 s |
| `test-linux` | 217 s | 137 s |
| `lint-windows` | 107 s | 152 s |
| `build-windows` | 272 s | 260 s |
| `test-windows-tiers` | 144 s | 121 s |
| `test-windows-system` | 107 s | 111 s |
| `pr-size-linux` (blocks nothing) | — | 303 s |
| `ts-client` (blocks nothing) | 0 s | 86 s |
| `pr-size-windows` (blocks nothing) | — | 412 s |

| Time above process start, against the budget | Linux, main (4 ms) | Linux, `361e51d` (3 ms) | Windows, main (6 ms; tier 3 7 ms) | Windows, `361e51d` (4 ms; tier 3 7 ms) |
|---|---|---|---|---|
| Tier 1, unit (20 s on Linux, 25 s on Windows) | 24.7 s | 12.8 s | 19.4 s | 17.0 s |
| Tier 2, integration (40 s) | 38.2 s | 25.2 s | 44.2 s | 34.5 s |
| Tier 3, system (60 s on Linux, 90 s on Windows) | 61.3 s | 46.6 s | 127.7 s | 124.5 s |

<!-- end of what cargo xtask ci-times wrote -->

## Sizes

<!-- written by cargo xtask ci-times, section "Sizes": it replaces this up to the end mark -->
| PR | OS | Size | Change against main | Budget |
|---|---|---|---|---|
| #180 (run 47562847774) | Linux | 19,836,216 bytes (18.92 MiB) | +12,288 bytes (+12.0 KiB) (main's run 47554373662) | 20 MiB |
| #180 (run 47562847774) | Windows | 24,257,536 bytes (23.13 MiB) | +11,776 bytes (+11.5 KiB) (main's run 47554373662) | 25 MiB |

<!-- end of what cargo xtask ci-times wrote, section "Sizes" -->

## The other runs on the runners

- **Stress**, `try` run 47562461655 at `ecf67b3` (`-f command="test -p cineris-agent" -f count=300`): 454 tests on Linux and 452 on Windows, 300 times each under seeds 0 to 299; every test passed every time.
- **`cineris-protocol` and every crate whose tests can see it, on Windows**, `try` run 47562450736 at `ecf67b3`: nothing failed. The commit after it changed only how the secret check projects a reasoning part, and the records; the pull request's CI and the final checks ran on that last head, `361e51d`.
- **The final checks**, `try --final` run 47562803848 at `361e51d`: the tests on Linux 22.04 passed and the size check passed (above). In the Windows A/B one test failed on `main`'s side only, in its first round, on a runner whose tier 3 took 196.5 s against 92 to 96 s in the other rounds: `cineris-core`'s `shell::sys_undo_puts_back_what_a_command_changed_where_git_still_has_it`, the known flake of [a-git-look-too-slow-on-a-loaded-windows-runner](../../outstanding/a-git-look-too-slow-on-a-loaded-windows-runner.md). The comparison of the other tests is above: within a second of `main` in every tier.
