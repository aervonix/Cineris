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

**Breaks:** [mutations/step-30-pr8-close.breaks](../../../../mutations/step-30-pr8-close.breaks), 20 of them with the two rounds of the review's: 19 caught by the tests their list names and one surviving as its list expects, the whole list run at the rebased branch on the reference machine. The running-alone test first let its break survive: the second call waited for its own question while the first ran, which hid the scheduling; its server's tools are now allowed by a rule, so only the scheduling holds the second call back, and the break is caught (by nine of the core's other tests too).

## The open items

- **`an-extensions-tool-running-alone-has-no-end-to-end-test`: settled, deleted.** The test above runs an exclusive outside tool beside another call in the loop. An extension's tool goes through the same `tool_call` and is `Exclusive` by its spec, which `ext::tools`' unit test holds; its plan's `Exclusive` is a second hold of the same rule, which no test can see while the spec holds it, as the item said. Its break (`an-exclusive-call-runs-beside-another`) breaks the scheduling both kinds rely on.
- **`an-extensions-progress-is-shown-only-when-its-tool-call-ends`: left, to step 32 (hardening pass).** The client sends no `progressToken`, so a server sends no progress for a call, and one sent anyway is counted and dropped. Streaming needs a tool's output handed to what makes the lines, in the extension's host and in the MCP call alike: one change for both, recommended together, not cheap here.
- **`system-lookups-wait-in-turn-behind-names-that-never-answer`: left, to step 32 (hardening pass).** Part 6's cap (one lookup a server, eight for MCP, each held until its lookup ends) settles MCP's side. An extension's fetches still have no share of their own, and a fetch's error does not say it waited for a place: `fetch`'s, which this step did not change.
- **`the-binary-near-its-size-budget`: stays open for step 34,** with this step's numbers.
- **`a-local-mcp-server-cannot-write-the-workspace`** (the maintainers, a later step) and **`an-mcp-message-is-parsed-whole-before-it-is-counted`** (step 32, hardening pass): their owners checked, left as they are.

## The size

**Measured at the close's head**, on `main` with part 7 (#154) merged: the shipped binary by `cargo xtask size` on hosted runners (`try --final` 47298415353 for Linux musl, `try` 47298445001 for Windows), and the two plain builds on the reference machine (Linux musl, the `dist` profile):

| Build | Linux musl | Windows |
|---|---:|---:|
| The shipped binary, `cargo xtask size` | 19,041,528 bytes (19.04 MB, 18.16 MiB); 1,929,992 left under 20 MiB (1.93 MB, 1.84 MiB) | 23,249,920 bytes (23.25 MB, 22.17 MiB); 2,964,480 left under 25 MiB (2.96 MB, 2.83 MiB) |
| With `mcp` (default features), a plain `cargo build --profile dist` | 19,029,248 (19.03 MB, 18.15 MiB) | no runner command (below) |
| Without it (`--no-default-features --features scripts`), the same build | 18,181,248 (18.18 MB, 17.34 MiB) | no runner command (below) |
| **What `mcp` costs** | **+848,000 (0.85 MB, 0.81 MiB)** | about +1.19 MB (1.13 MiB), an estimate (Linux's at 1.4 times, the ratio of new code; the maintainers' ruling) |

The two plain builds keep the build machine's folders in their paths, as `size` does not; their difference is the feature's, the same method on both sides. Behind the feature is the client, the lifecycle, the remote servers' HTTP and the management; outside it, the configuration's `[mcp]`, the launcher's live input, the registry's sources and direct exposure, the pins and the question, section 6, and the commands' refusal in a build without it. **A first measure was replaced.** An earlier measure of this part on the reference machine, 18,644,224 bytes with `mcp` costing 819,328, was taken at a head that did not yet hold parts 6 and 7, and the close's first outlook, on which the owner decided, was taken from it: it left about 0.4 MB more room than there is. The figures here, at the close's head on `main`, replace it, and "The outlook" below is taken again from them.

**On the runners** (once the branch is pushed): `gh workflow run try --ref <branch> -f command="size --check --against-main"` gives Linux musl's size against `main`, and the same with `-f os=windows` Windows'. **The build without `mcp` on Windows has no runner command:** `size` builds the default features only, and `try` runs `xtask` commands. The maintainers settled an estimate from Linux's ratio, above, and opened `a-size-build-without-a-feature` (settled by the fourteenth tooling step, [its record](../../../steps/tooling-14/parts/pr3-size-outlook.md)) for a `--features` option.

**Step 30's own, by pull request** (each against `main` just before it, from its own pull request's size check on hosted runners; the close's against #154's, from its `try` runs, as `main`'s record then still predated #154):

| Pull request | Linux musl | Windows |
|---|---:|---:|
| #141, the client | +0 | +0 |
| #142, the process and `[mcp]` | +81,920 | +91,136 |
| #143, the registry and the tool | +16,384 | +22,016 |
| #146, hashing and approval | +143,360 | +165,888 |
| #151, the lifecycle | +438,400 | +599,552 |
| #152, remote servers | +151,552 | +233,984 |
| #154, configuring and managing | +184,320 | +262,144 |
| The close (this part) | +24,576 | +23,552 |
| **In all** | **+1,040,512 (1.04 MB, 0.99 MiB)** | **+1,398,272 (1.40 MB, 1.33 MiB)** |
| The design note's price, our own client | +0.75 to +1.35 MB (0.72 to 1.29 MiB) | +1.0 to +1.85 MB (0.95 to 1.76 MiB) |

**The outlook to step 34, both ways** (in MB, with MiB beside them (1 MB is 1,000,000 bytes, 1 MiB 1,048,576; the budgets are 20 MiB, 20.97 MB, on Linux and 25 MiB, 26.21 MB, on Windows); what is to come is estimated on both systems, and Windows' more loosely). Left now under the budgets, measured on the runners at the close's head: 1.93 MB (1.84 MiB) on Linux and 2.96 MB (2.83 MiB) on Windows. The first outlook, on which the owner decided, took 2.33 MB on Linux from the first measure above and about 3.4 MB on Windows from an estimate: about 0.4 MB too much room on each. Still to come: the signed approvals about +0.3 MB on Linux (+0.4 on Windows); step 29 +0.6 to +0.9 MB (+0.85 to +1.25); steps 32 to 34 with the fixes between, as decision 0039's revisit took them again, +0.1 to +1.4 MB (0 to +2.0). In all +1.0 to +2.6 MB (0.95 to 2.48 MiB) on Linux and +1.25 to +3.65 MB (1.19 to 3.48 MiB) on Windows. The split differs from the design note's (point 1: steps 29 and 32 to 34 together +0.5 to +2.4 MB on Linux and +0.6 to +3.4 on Windows): step 29's own estimate, +0.6 to +0.9 MB, is newer than the revisit's ratio taken again (+0.4 to +1.0 and +0.56 to +1.4), and takes its place, so the two together are now +0.7 to +2.3 MB and +0.85 to +3.25.

| | Left under the budget at step 34: low end; middle; high end | With "z" for the whole profile (1.14 MB, 1.09 MiB, on Linux; 1.72 MB, 1.64 MiB, on Windows): the high end |
|---|---|---|
| Linux musl | +0.93; +0.13; −0.67 MB (+0.89; +0.12; −0.64 MiB) | +0.47 MB (0.45 MiB) |
| Windows | +1.71; +0.51; −0.69 MB (+1.64; +0.49; −0.65 MiB) | +1.04 MB (0.99 MiB) |

Without "z", the middle of the range is within both budgets, Linux's by only 0.13 MB, and the high end over both by about 0.7 MB (0.64 to 0.65 MiB); with it, the high end is within both, and `panic = "abort"` stays unspent. The first outlook had the same shape with more room (the high end over by about a quarter of a MB). **The owner's decision (2026-12-04):** spend nothing yet; measure again after step 29 and the signed approvals merge, the two largest of what is left, and spend "z" then only if the high end still crosses a budget. `panic = "abort"` stays unspent either way ([decision 0039](../../../decisions/0039-the-binary-s-budgets-are-20-mib-on-linux-and-25-on-windows.md), "Revisited at step 30's close"). The owner decided on the first outlook; the corrected one is put to the owner with this pull request.

## The size check's units

`cargo xtask size` printed mebibytes labelled "MB" and kibibytes labelled "KB" ("19016952 bytes (18.14 MB; budget 20 MB)", where 18.14 is MiB and the budget is 20 MiB), and the step's reports mixed the two units from it. The maintainers settled it at the close: the commit "Label the size check's mebibytes MiB and its kibibytes KiB, budgets included" makes every label of `size` and the `pr-size` job's summary say MiB and KiB (the line, the table's column, the room, the budget, the over-budget failure, the growth against `main` and the crates that grew), and its tests match the new words. `corpus` keeps "MB": it divides by 1,000,000.

## On the runners

At the close's head on `main` at 173a8874 (#154 merged):

- **`try --final`** (47298415353): Windows' tiers on one 6 ms runner, both trees in turn, the median of five rounds: tier 1 +1.1 s, tier 2 +2.2 s, tier 3 +0.5 s; Linux 22.04 green; Linux musl 19,041,528 bytes. Of tier 2's +2.2 s, the close's own is about +0.2 s: `cineris-core` alone against `main` on one runner moved +0.22 s (`try` 47303130121), its two new tests 0.07 s of it; the rest is in crates the close does not touch (`cineris-llm` +0.26 s, `cineris-ext` +0.15 s, `cineris-policy` +0.11 s), and the paired rounds ran from 0.0 to +5.0 s.
- **Windows' size** (`try` 47298445001): 23,249,920 bytes.
- **Breaks:** all 20 of `mutations/step-30-pr8-close.breaks` did what the list expects on both systems (47298448979): 19 caught, and `a-direct-call-does-not-stop-with-the-turn` survives, as listed.
- **Stress**, 300 runs on both systems, every test passing every time: `cineris-agent` (47298452954), `cineris-rpc`'s MCP tests, the conformance scenarios included (47298462630), and `cineris-tools`' registry tests (47298466949).

## Left open

- **A held tool's question for a tool exposed directly** is asked with the call's own arguments (the policy's `held_arguments` reads `tool_call`'s `arguments` only for `tool_call`); no test asks it, since a direct tool held during its epoch whose definition the session's table has is the lifecycle's relisting, which the core tests reach only through a running server.
- **A server that connects after an epoch began** is declared only at the next: a session's first epoch usually begins before its servers are ready, so a direct server's tools are reached through the pair until a compaction or a resume. Promotion at the next turn's start would change the prefix, which invariant 3 forbids.

## Put to the maintainers, and settled

The maintainers settled all five on 2026-12-04, as recommended:

- **The running-alone item is settled through MCP's tools.** An extension's tool reaches the same scheduling through the same `tool_call`, and its own `Exclusive` is held by `ext::tools`' unit test.
- **The conformance scenario with a server stays a `sys_` test in `cineris-rpc`,** since a test of tier 2 may not start a process; to be watched at `try --final`.
- **`Core::mcp_pin_entry` stays,** behind `cineris-core`'s `test-hooks` feature (the full review's L3, below).
- **Windows' size without `mcp` is estimated** from Linux's ratio, and `a-size-build-without-a-feature` (settled by the fourteenth tooling step, [its record](../../../steps/tooling-14/parts/pr3-size-outlook.md)) is opened for a `--features` option of `size`.
- **Tools exposed directly are declared from the next epoch,** as [13-mcp.md](../../../architecture/13-mcp.md) says; a refused name is told as each epoch begins.

## The full review

Of this part at `8ed1ee64`, by reading: two highs, four lows, and two breaks no test caught.

| Finding | Fix | Test | Break |
|---|---|---|---|
| **H1.** A tool whose name holds a `.` (which a server's names and the registry take) was declared as `docs__files.read`, which the providers' request builders refuse for the whole request (`cineris_llm::request::is_valid_tool_name`): every request of the epoch failed | A declared name must be 1 to 64 of `A`-`Z`, `a`-`z`, `0`-`9`, `_` and `-` (`cineris_tools::registry::is_declarable`, the rule written once in `cineris-tools`, which cannot depend on `cineris-llm`, with a comment naming the providers' copy); a source whose name has another character is refused once, a tool's name each time, with the notice | `registry::direct::tests::exposed_declares_the_approved_tools_of_exposed_sources_and_refuses_the_names_it_cannot` (a `files` source's `read.all`; every declared name checked) | `a-name-no-provider-takes-is-declared` |
| **H2.** A source ending in `_` was routed wrongly (`my_` with `find` is `my___find`, split at the first `__` into `my` and `_find`), and `a` with `_b` and `a_` with `b` both declared `a___b` | A source whose name ends in `_` is refused, as one holding `__` is. Then the declared name reads back one way only: the source's name has no `__` and no `_` at its end, so the first `__` begins where it ends, and no two tools declare one name. The route is that reading, checked both ways (`full_name`: a name is routed only when the source and tool it reads as would declare it as it is). A map kept with the epoch's names was the reviewer's proposal; it would have to be built again from a resumed epoch's log, which keeps the names only, and the reading is that map | The same test: `a_` refused, `a___b` declared once and routed to `a/_b` | `a-source-ending-in-an-underscore-is-declared`, `a-name-no-source-declares-is-routed` |
| **L1.** Windows' outlook rounded unevenly (+1.3, +2.1) | The exact figures (+1.25, +2.15, +0.95), and a word that Windows' rest on an estimate | | |
| **L2.** The close's split of steps 29 and 32 to 34 differed from the design note's without saying why | Said: step 29's own estimate is newer and takes the place of the ratio taken again | | |
| **L3.** `Core::mcp_pin_entry` was in every build | Behind a new `test-hooks` feature of `cineris-core`, turned on only by `cineris-rpc`'s and `cineris-cli`'s dev-dependencies, which `cargo xtask rules` holds to dev-dependencies. It cannot pass `cineris-base`'s `test-hooks` on (the rules refuse it), so the shipped check's marks do not see it; the binary never calls the method, so it is not linked either way, and the shipped check still passes | | |
| **L4.** A panic left a scenario's server in the user's configuration; `Step::Ready` spun on `yield_now` | `McpServer::written` returns a guard (`PutBack`) that puts the file back when dropped, both runners. No event says a server is ready, so the step still asks `mcp/status`, parked between asks, 1 ms doubling to 20 ms | The conformance tests | |
| **Break 1.** The share's warning stopped counting the schemas, and no test saw it (the test's share is 0, so any count warns) | The count is `exposed_bytes`, beside the warning's words | `cineris-agent context::extensions::tests::the_exposed_tools_bytes_are_their_names_descriptions_and_schemas` | `the-share-leaves-out-the-schemas` |
| **Break 2.** A direct call without `StopsWithTurn` | Listed to survive, with why: `StopsWithTurn` alone refuses only a call already started beside the command that stops the turn, and a direct tool runs alone; a later call is decided again as the stop, and the round ends at the stopping call | | `a-direct-call-does-not-stop-with-the-turn`, `expect: survives` |

## The second round

Of the full review's fixes, at `b846f2e4`: no high, one medium, one low.

- **M1, a flood of notices.** A server exposed directly whose tools all have names no provider takes (MCP admits a `.`, and up to 512 tools) gave one `info` notice a tool at every epoch's start. A source's refused tools are now one line, naming how many, the first three and how many more ("512 tools of `ns` cannot be declared directly: …: `t.000`, `t.001`, `t.002`, … (+509)"); one refused tool keeps its own line, and a source refused by its name one line, as before. Test: the registry test's 512 names; break `each-refused-tool-is-its-own-notice`.
- **L, a doc comment split in two.** `exposed_bytes` had been put inside `exposed_share_text`'s comment; each has its own again.
