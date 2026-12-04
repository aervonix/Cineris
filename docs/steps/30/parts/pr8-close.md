# Step 30, direct exposure and the close

The eighth and last of step 30's pull requests ([answered.md](../answered.md), points 5a, 6 and 7's eighth row; [13-mcp.md](../../../architecture/13-mcp.md), "How MCP tools reach the model"): an MCP server's tools declared directly, the conformance scenario of a held tool's question over RPC, the open items the step owns, the binary's size with and without `mcp`, and the step's report ([answered.md](../answered.md), "The step's report, at its close").

## What was built

- **Direct exposure** (`cineris-tools`, `registry::direct`; `cineris-mcp`, `register`; `cineris-agent`, `toolset`, `context`, `turn::epochs`; `cineris-core`, `exposed`): a source is registered as exposed or not (`ToolRegistry::set_source_exposed`; `cineris_mcp::register` passes `expose = "direct"`). `ToolRegistry::exposed` gives what an epoch that begins now declares: each approved tool of an exposed source as `source__tool`, its description cut at 2 KiB and its schema as a search shows it, asking by default and running alone; a held tool left out; a source whose name holds `__`, or a name over 64 characters, refused with a line for the person (`direct_name`). The loop asks its `ToolSet` for them (`ToolSet::exposed`, `exposed_share`, `exposed_tool`, each with a default, so `Toolbox` is unchanged) as an epoch begins (its start, a resume that does not go on, a compaction), declares them after the session's own tools, and tells the user of each refusal, and of definitions past `mcp.direct_share` of the window, in an `info` notice. The epoch's declared names are kept beside the context (`Context::declared`), set as each epoch begins or is read from the log, and the rounds find a tool exposed directly by them alone (`EpochTools`): a name the epoch did not declare is an unknown tool. A resume goes on while the session's own tools are as they were (`Context::same_base`), whatever is exposed now. A call of `server__tool` is planned and run as `tool_call`'s of `server/tool` (`exposed_tool`), so the same `ext` effect, rules, hold, question and output policy apply; a tool removed since is refused as gone. The core wraps each in `StopsWithTurn`, as every tool of the toolbox.
- **Section 6's notice once a turn, and only on a change:** the loop already did so (part 2, `turn::epochs::extension_changes` against `given_index`), and `mcp_sources::a_servers_tools_change_the_index_by_notice_and_never_the_prefix` holds it; nothing changed for it.
- **An outside tool running alone, end to end** (`cineris-core::it mcp_sources::an_outside_tools_call_runs_alone_beside_another_call_of_its_response`): of one response's two calls of a server's tools, the second does not reach the server while the first is held there, and does once it ends.
- **The conformance scenario of a held tool's question over RPC** (`cineris_testkit::conformance`): `Scenario::mcp`, an `McpServer` (its name and tools) whose table `McpServer::config` writes with this test binary in the test kit's server role; each carrier's runner appends it to the user's configuration for that scenario alone and pins the entry and none of its tools through `Core::mcp_pin_entry` (a test's seam, `#[doc(hidden)]`, beside `mcp_relisted`), and puts the file back after. The scenario, "a held MCP tool asked about over RPC": a session, a prompt whose model calls `tool_call` of `echo/echo`, the approval request answered `allow_once` (its detail asserted to be `tool_definition`), the turn's end, a read. `the_held_tool_scenario_says_what_it_does` checks one transcript for what agreement alone would not show: the detail is `tool_definition`, `new`, `echo/echo`, with the server's description; the result is the server's answer. **The carriers:** the binary (`cineris-cli`'s `serve::sys_serve_stdio_conforms_to_the_core_in_process`, in process and through `serve --stdio`) runs it with the rest; in `cineris-rpc` a scenario that starts a process may not run in the integration tier's test, so `every_scenario_is_the_same_in_process_and_over_the_wire` leaves out the scenarios with a server, and `sys_every_mcp_scenario_is_the_same_in_process_and_over_the_wire` runs them on both carriers, compared the same way. `cineris-rpc`'s test binary gains the entry test of the role (`child_entry`).
- **The open items** (below), and **the size** with and without `mcp` (below).

## The interfaces added

- `cineris_tools::registry::{Exposed, SEPARATOR, MAX_DIRECT_NAME, direct_name, exposed_tool}`, `ToolRegistry::{set_source_exposed, exposed}`; `cineris_tools::Exposed`.
- `cineris_agent::ToolSet::{exposed, exposed_share, exposed_tool}`, each with a default.
- `cineris_core::Core::mcp_pin_entry` (hidden: a test's seam).
- `cineris_testkit::conformance::{McpServer, the_held_tool_scenario_says_what_it_does}`, `Scenario::mcp`.

**Changed signatures:** none. `Scenario` gains a public field, so a literal of it elsewhere needs `mcp` (there is none outside the kit). `cineris_mcp::register` now registers through `set_source_exposed`; `Given`'s registration too.

## The tests, by rule

| Rule | Test |
|---|---|
| Only approved tools of an exposed source are declared, cut as a search shows them, asking and alone; `__` in a source's name and a name past 64 characters refused and said; the pair still reaches them; a declared name finds its tool | `cineris-tools registry::direct::tests::exposed_declares_the_approved_tools_of_exposed_sources_and_refuses_the_names_it_cannot` |
| Invariant 3: the declared tools change only as an epoch begins; the list is fixed for the epoch (a tool held during it refused held, one removed refused as gone, one new not found); the next epoch declares them as they are; the refusal of `__` and the share told as each epoch begins | `cineris-core::it mcp_sources::a_direct_servers_tools_are_declared_at_an_epochs_start_and_fixed_for_it` |
| A resumed epoch's exposed tools are its own: it goes on while the session's own tools are as they were, and its rounds find the names it declared | `cineris-agent context::tests::an_epochs_exposed_tools_are_its_own_across_a_resume` |
| An outside tool's call runs alone beside another call of its response | `cineris-core::it mcp_sources::an_outside_tools_call_runs_alone_beside_another_call_of_its_response` |
| A held tool's question over RPC, the same through every carrier | `cineris-rpc::it conformance::sys_every_mcp_scenario_is_the_same_in_process_and_over_the_wire`, `cineris-cli::system serve::sys_serve_stdio_conforms_to_the_core_in_process` |

**Breaks:** [mutations/step-30-pr8-close.breaks](../../../../mutations/step-30-pr8-close.breaks), 14 of them, every one caught by the tests its list names, on the reference machine. The running-alone test first let its break survive: the second call waited for its own question while the first ran, which hid the scheduling; its server's tools are now allowed by a rule, so only the scheduling holds the second call back, and the break is caught (by nine of the core's other tests too).

## The open items

- **`an-extensions-tool-running-alone-has-no-end-to-end-test`: settled, deleted.** The test above runs an exclusive outside tool beside another call in the loop. An extension's tool goes through the same `tool_call` and is `Exclusive` by its spec, which `ext::tools`' unit test holds; its plan's `Exclusive` is a second hold of the same rule, which no test can see while the spec holds it, as the item said. Its break (`an-exclusive-call-runs-beside-another`) breaks the scheduling both kinds rely on.
- **`an-extensions-progress-is-shown-only-when-its-tool-call-ends`: left, to step 32 (hardening pass).** The client sends no `progressToken`, so a server sends no progress for a call, and one sent anyway is counted and dropped. Streaming needs a tool's output handed to what makes the lines, in the extension's host and in the MCP call alike: one change for both, recommended together, not cheap here.
- **`system-lookups-wait-in-turn-behind-names-that-never-answer`: left, to step 32 (hardening pass).** Part 6's cap (one lookup a server, eight for MCP, each held until its lookup ends) settles MCP's side. An extension's fetches still have no share of their own, and a fetch's error does not say it waited for a place: `fetch`'s, which this step did not change.
- **`the-binary-near-its-size-budget`: stays open for step 34,** with this step's numbers.
- **`a-local-mcp-server-cannot-write-the-workspace`** (the maintainers, a later step) and **`an-mcp-message-is-parsed-whole-before-it-is-counted`** (step 32, hardening pass): their owners checked, left as they are.

## The size

**Measured locally** (the reference machine, Linux musl, the `dist` profile, at this part's head, which holds parts 6 to 8 on top of the lifecycle):

| Build | Linux musl | Windows |
|---|---:|---:|
| The shipped binary, `cargo xtask size --target x86_64-unknown-linux-musl` | 18,644,224 bytes (17.78 MiB), 2,327,296 left under 20 MiB | RUNNER: the pull request's `pr-size-windows` |
| With `mcp` (default features), a plain `cargo build --profile dist` | 18,652,416 | RUNNER |
| Without it (`--no-default-features --features scripts`), the same build | 17,833,088 | RUNNER |
| **What `mcp` costs** | **+819,328** | RUNNER |

The two plain builds keep the build machine's folders in their paths, as `size` does not; their difference is the feature's, the same method on both sides. Behind the feature is the client, the lifecycle, the remote servers' HTTP and the management; outside it, the configuration's `[mcp]`, the launcher's live input, the registry's sources and direct exposure, the pins and the question, section 6, and the commands' refusal in a build without it. `main`'s last record is 18,648,312 bytes (run 47278482816, at `fac4212`, the lifecycle merged); this branch was cut before some of `main`'s later commits, so its difference from that record (−4,088) is not the part's own: the part's own is its pull request's size check.

**On the runners** (once the branch is pushed): `gh workflow run try --ref <branch> -f command="size --check --against-main"` gives Linux musl's size against `main`, and the same with `-f os=windows` Windows'. **The build without `mcp` on Windows has no runner command:** `size` builds the default features only, and `try` runs `xtask` commands. Measuring it needs a Windows machine (the same two plain builds, `--target x86_64-pc-windows-msvc`), or a `--features` option for `size`, which is `xtask`'s and outside this step (a question below).

**Step 30's own, by pull request** (each against `main` just before it, from its size check):

| Pull request | Linux musl | Windows |
|---|---:|---:|
| #141, the client | RUNNER | RUNNER |
| #142, the process and `[mcp]` | RUNNER | RUNNER |
| #143, the registry and the tool | not recorded | not recorded |
| #146, hashing and approval | +143,360 | RUNNER |
| The lifecycle | +438,400 | RUNNER |
| Remote servers (part 6) | RUNNER | RUNNER |
| Configuring and managing (part 7) | RUNNER | RUNNER |
| Direct exposure and the close (this part) | RUNNER | RUNNER |
| **In all** | RUNNER | RUNNER |
| The design note's price, our own client | +0.75 to +1.35 MB | +1.0 to +1.85 MB |

**The outlook to step 34, both ways** (decimal MB; a draft for the maintainers and the owner: whether to spend a reserve is the owner's call, and nothing is decided here). Left now: 2.33 MB on Linux, measured; on Windows about 3.4 MB, an estimate (`main`'s 21,306,880 bytes at the note, plus the Linux growth since at 1.4 times) until the runner's number replaces it. Still to come: the signed approvals about +0.3 MB on Linux (+0.4 on Windows); step 29 +0.6 to +0.9 MB (+0.85 to +1.25); steps 32 to 34 with the fixes between, as decision 0039's revisit took them again, +0.1 to +1.4 MB (0 to +2.0). In all +1.0 to +2.6 MB on Linux and +1.3 to +3.65 on Windows.

| | Left at step 34: low end; middle; high end | With "z" for the whole profile (1.14 MB on Linux, 1.72 on Windows): the high end |
|---|---|---|
| Linux musl | +1.33; +0.53; −0.27 MB | +0.87 MB |
| Windows (estimated) | +2.1; +0.9; −0.25 MB | +1.47 MB |

Without "z", the middle of the range is within both budgets and the high end over both by about a quarter of a MB; with it, the high end is within both, and `panic = "abort"` stays unspent. **Recommendation:** spend nothing now; look again when step 29 and the signed approvals have merged, the two largest of what is left, and spend "z" only if the measured sizes then put the high end over a budget.

## Left open

- **A held tool's question for a tool exposed directly** is asked with the call's own arguments (the policy's `held_arguments` reads `tool_call`'s `arguments` only for `tool_call`); no test asks it, since a direct tool held during its epoch whose definition the session's table has is the lifecycle's relisting, which the core tests reach only through a running server.
- **A server that connects after an epoch began** is declared only at the next: a session's first epoch usually begins before its servers are ready, so a direct server's tools are reached through the pair until a compaction or a resume. Promotion at the next turn's start would change the prefix, which invariant 3 forbids.

## Put to the maintainers

- **The running-alone item settled through MCP's tools alone.** The new test runs an outside tool from an MCP server; an extension's tool reaches the same scheduling through the same `tool_call`, and its own `Exclusive` is held by `ext::tools`' unit test. Recommendation: settled, as done; an extension's version of the test needs the script engine's runtime in the core's tests, which costs more than it shows.
- **The conformance scenario with a server is a `sys_` test in `cineris-rpc`,** since a test of tier 2 may not start a process. Recommendation: keep it so; it takes about 0.25 s on the reference machine, in tier 3.
- **`Core::mcp_pin_entry`** is a public method hidden from the docs, a test's seam beside `mcp_relisted`, so that each carrier's runner pins the entry as a person's yes would. Recommendation: keep it; the other way, the binary's `cineris mcp approve` with its hash, would make the in-process carriers start a process for each run.
- **A `--features` option for `cargo xtask size`,** so that a runner measures the build without `mcp` on Windows. It is `xtask`'s, outside this step. Recommendation: a small tooling change, or the maintainers' measurement on a Windows machine.
- **The refusal of a name that cannot be declared** is told in an `info` notice as each epoch begins, not once a session. Recommendation: keep it; a server is renamed by the person, and the notice says so each time the name is not taken, which is rare.
