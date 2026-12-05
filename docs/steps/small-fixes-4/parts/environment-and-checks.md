# The fourth small fixes: git's lazy fetch, two breaks, and two checks of the tests

## Git never fetches a missing object on its own

The harness's own git runs with `GIT_NO_LAZY_FETCH=1`, so that in a partial clone a look at the repository never fetches from the network. A command the model runs had no such setting: a `git log` or `git blame` it ran in a partial clone could fetch what was missing.

- **What was built.** Every shell command, `cineris.exec` program and hook command is given `GIT_NO_LAZY_FETCH=1`, among the fixed settings of `cineris_tools::shell::command_env` (`crates/cineris-tools/src/shell/env.rs`), beside `GIT_TERMINAL_PROMPT=0`. A fixed setting replaces what the caller had, in any spelling on Windows: a `GIT_NO_LAZY_FETCH=0` in the session's environment does not reach the command. A git before 2.45 does not know the variable and ignores it.
- **Not given it:** a configured MCP server's process (`mcp/spawn.rs` builds its own environment): it is the user's program, started as the user configured it. The open item on the files git runs ([files-git-runs-that-the-protected-list-does-not-name.md](../../../outstanding/files-git-runs-that-the-protected-list-does-not-name.md)) now names that and the older git, and stays open.
- **Tests.** The unit test of the fixed settings gives `GIT_NO_LAZY_FETCH=0`, and on Windows `git_no_lazy_fetch=0`, and finds `1` alone; the shell tool's environment test (`bash` and `sh`) prints it; `cineris-core`'s test of a command's environment, and of a `cineris.exec` program's, each give `0` and find `1`.
- **Docs.** [architecture/05-tools.md](../../../architecture/05-tools.md), "Environment"; [security.md](../../../security.md), section 11, the commands' row; `examples/release/README.md`'s caveat.
- **Break:** `small-fixes-4/git-may-fetch-a-missing-object` (the variable's name changed), caught by all five tests.

## Two breaks of step 13a that no longer bit

`step-13a/built-in-key-variable-forgotten` and `step-13a/only-anthropics-variable-removed` were flagged by the thirteenth tooling step's runs of `mutate`: the shell test their lists named passed with them made. **No hole:** since the fixes to the harness's own processes, the static list of known keys (`cineris_base::child_env::KNOWN_KEYS`, broken by `harness-process-fixes`) withholds every built-in provider's key variable from every command, and `mcp::definitions::tests::every_built_in_providers_key_is_a_known_key` keeps it a superset of the built-in table. The session's own list (`provider::key_variables`) withholds the same names, so a command's environment cannot show a gap in it.

- **What was done.** A unit test, `provider::tests::every_built_in_providers_key_variable_is_withheld`, holds the session's list to the built-in table with nothing configured. `only-anthropics-variable-removed` names it in place of the shell test; `built-in-key-variable-forgotten` names it beside the provider test that already caught it. What the environment filter does is unchanged.
- **Runs:** the two breaks, caught by 3 tests and 1 test, as their lists say.

## Linux 22.04's tier 1

The maintainers saw tier 1 warn on the runner with Landlock ABI 4. Two runs of `test` there on `main` (`try` 47540660443 and 47540662747), on runners that started a test's process in 2 ms, read tier 1 at 12.9 s and 11.1 s above that start, 65% and 55% of its 20 s budget. The schema part's final run (`try` 47542427161) drew a runner at 4 ms and read it at 21.2 s (106%), with tiers 2 and 3 slower in the same proportion, about 1.6 times. No test is the cause: the slowest unit test took 1.1 s (an `xtask` test), and `cineris-tui`'s unit tests 8.4 s against 5.2. The cause is the runner drawn, and it is written in [testing-and-ci.md](../../../testing-and-ci.md), under the final run. No test was changed, and no budget.

## Not seen again

The `harness_git` system test's flake did not recur in this work's runs, and was left as it is.
