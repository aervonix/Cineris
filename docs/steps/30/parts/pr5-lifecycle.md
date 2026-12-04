# Step 30, the lifecycle: a session's servers started, kept and stopped

The fifth of step 30's pull requests ([answered.md](../answered.md), points 2, 3.1, 3.7 and 5, and the table's answers; [13-mcp.md](../../../architecture/13-mcp.md), "Lifecycle"): what wires the parts before it into a session. A session now starts the servers that stand approved, registers their tools, keeps them current, starts a crashed one again, stops one that no longer stands, and ends them all with it. Remote servers are the sixth part's; the project's `.mcp.json` and `cineris mcp …` the seventh's.

## What was built

- **Which servers start** (`cineris-core`, `mcp::lifecycle::plan`, called as a session is put together, `assemble::mcp_servers`): the configuration's servers (`mcp::definitions`) and those a test hands in, each judged by `standing::server_standing` with the stores read then. One approved as it is and local starts; a remote one is said not to be connected to by this build yet; one turned off, not approved, changed since its approval, of a project not trusted, or whose store cannot be read is said so (but one turned off) and is in `mcp/status` with why, the command that approves it named. Nothing is started while the session is put together.
- **Names, from the configuration** (`mcp::names::decide`, the design review's M3): the extensions' names are read as the session opens (`cineris_ext::discover::names` on the user's folder, and the project's while it is trusted, and the extensions a caller hands in), an extension turned off taking none. The user's sources go before a project's across both kinds; between an extension and a server of one owner, the extension, with a notice. A user's server whose name only a project's extension has keeps it: when the extension registered first, its source leaves the registry for the server's (`takes_over`), so the outcome is the same in either order.
- **The background start** (`Servers::start`, called once the session is in the core's table): each server in a task of its own. The process from the spawner on the blocking pool (part 1's `ServerSpawner`, with `SessionSandbox::mcp_confinement`, the session's write roots, withheld variables, secret filter, guard and timer, its folders under the state directory's `mcp/servers/`), then `StdioClient::connect`, or `connect_known` with the era kept. Nothing of the session's open or of a turn waits for a server: a server still starting is `starting` in `mcp/status`.
- **The era kept** (`mcp::eras`): `mcp/eras.json` in the state directory, by the hash of the server's entry, private to the user, at most 256 entries, a cache and never an approval; written when a start finds an era other than the one kept.
- **Tools registered** (`Server::list`): listed, admitted (`admit_all`), each judged against its pin (`standing::tools`), the held ones put in the session's table (`HeldTools::judged`) and registered held (`McpTool::held`), the whole source replaced (`register`), the source's description the entry's own. What was left out is told once a change and kept for `mcp/status`. A server's tools are in the registry once it has listed them.
- **Changes** (`watch`): after each listing a server waits a second (`LISTING_PACE`) before it looks at its changes, so a burst is one listing and there is at most one a second. The client now counts the bumps of `changes()` that were a listing's lifetime ending (`StdioClient::expired`): when `changes()` moved by no more than that, the tools are marked stale and listed again at the next turn's start, never by the lifetime alone.
- **A crash** (`watch`, `Server::failed`): the connection's end is told to the person with why (never the server's standard error) and the wait; the server's tools stay registered; `mcp/status` says `failed`. A call of one of its tools before its wait is over is told when it may be tried; one after starts it again and waits for it up to its start's limit (`Server::ready`, `ToolCaller` for `Server`). The wait is 1, 2, 4 … 60 s since the last failure, on the session's timer, reset by a call that is answered. A server that never started (no tools registered) is tried again at a turn's start once its wait is over. Calls in flight get the client's `MayHaveRun` or `Stopped`.
- **Leaving** (`Servers::look`, called by `reload::look_at_servers` at each turn's start, whatever changed, and at the end of each reload of the session): with the configuration and trust in force, and `pins.toml` and `trust.toml` read afresh, `standing::no_longer_standing` names the running servers that no longer stand; each is stopped, its source out of the registry and its held tools forgotten, before the turn's request, and the person told (`Leaving::told`); the model is told by section 6's notice. When trust is lowered the session's spawner starts no server in the workspace any more (`ServerSpawner::untrust`), and a user's server that had it is started again at once in a folder of its own. This is the pattern step 28's fixes use for a project's hooks: beside `withdraw_untrusted`, a reload whose judgement finds the project no longer trusted looks at the servers at once (`withdraw_untrusted_servers`), before the load; a store it cannot read says nothing, and the look after the reload's commit judges again.
- **Shutdown** (`Servers::shutdown`, in `Core::end` after the loop ends): every task stopped, every client shut down together (input closed, its 2 s grace, then the staged kill), so that a session's close waits no longer than one server's grace and kill.
- **`mcp/status`** takes `session_id` (an addition): each server's `ComponentStatus` (`starting`, `ready` with its tools and what it left out, `failed` with why, `disabled`, `needs_approval`); without it, the user's own servers as their entries and approvals stand. `initialize`'s `capabilities.mcp` is `true` in a build with `mcp`.
- **Conformance:** the scenario "a project's MCP server in mcp/status" (`cineris_testkit::conformance`) asks `mcp/status` with and without a session, of an untrusted project's server, in process, over the wire and through the binary, as step 28 did for `extensions/status`; the generated schema and declarations carry `McpStatusParams`.
- **The terminal UI** (`cineris-tui`): the approval dialog draws a held tool's `tool_definition` detail whole: new or changed, the definition as the server sent it, the hash a yes pins it by, and the call's arguments. Its yes ("Approve this definition and run the call") is a lasting answer: offered only once every row was seen, in the dialog or in the viewer (`Ctrl+O`), and the cut line says so. The trust question's line under its answers says a keep leaves a project's hooks and servers off for this run, as its extensions.
- **Measured:** `cargo xtask startup` has a row with an MCP server configured (below).

## Changes to the earlier parts' code

- `cineris-mcp`: `StdioClient::expired()` and the router's count of lifetime bumps (`Router::lapse`); no signature of the shared interface changed. Part 4's break `a-listings-lifetime-ends-unseen` follows the code to `router.lapse();`.
- Part 1: `ServerSpawner::untrust()` and `trusted()` (its trust was fixed at construction); part 1's break `server-runs-in-the-workspace-untrusted` follows. `SessionSandbox::mcp_confinement()`. `StateDir::mcp_dir()`.
- Part 3: `Given::spawner` (a test's spawner; with tools handed in, nothing is started); `Leaving::LeavesTheWorkspace`'s words say the server is started again at once (it is, here); the `dead_code` allowances are gone.
- `core::together` is `pub(crate)`.

## Interfaces added

```rust
// cineris-mcp
impl StdioClient { pub fn expired(&self) -> tokio::sync::watch::Receiver<u64>; }

// cineris-protocol
pub struct McpStatusParams { pub session_id: Option<SessionId> }   // Op::McpStatus(McpStatusParams)

// cineris-config
impl StateDir { pub fn mcp_dir(&self) -> PathBuf; }   // mcp/eras.json, mcp/servers/

// cineris-core
impl mcp::ServerSpawner { pub fn untrust(&self); pub fn trusted(&self) -> bool; }
pub struct mcp::Given { pub servers, pub tools, pub spawner: Option<Arc<dyn cineris_mcp::Spawner>> }
// crate-internal
mcp::lifecycle::{Servers, Parts, PinsSource, PinsNow, Planned, plan, configured, status, backoff, MOST_WAIT, LISTING_PACE}
impl Servers { fn new(Parts, Planned) -> Self; fn start(&self); fn status(&self) -> Vec<ComponentStatus>;
               async fn look(&self, now: Vec<ServerDefinition>, trusted: bool); async fn shutdown(&self); }
impl cineris_mcp::ToolCaller for mcp::lifecycle::Server   // waits for a start, up to its limit
mcp::names::{ExtensionNames, Named, Decided, decide}; mcp::eras::Eras
reload::look_at_servers(&Live)
```

## Tests, by rule

| Rule | Test |
|---|---|
| Servers start in the background; the first turn does not wait; `starting`, then `ready` with its tools; one turned off and one not approved never start, and are said so | `cineris-core::it mcp_lifecycle::servers_start_in_the_background_keep_their_era_and_end_with_the_session` |
| A tool not pinned is registered held | the same |
| The era is kept and the next start skips the probe | the same |
| Every server ends with its session, given its grace | the same |
| `mcp/status` | the same, and the next three |
| A crash keeps the tools; a call before the wait is told; after it, the call starts the server and waits, up to the start's limit; the wait doubles | `mcp_lifecycle::a_crash_is_started_again_at_the_next_call_after_its_wait`; `cineris-core mcp::lifecycle::tests::the_wait_doubles_to_a_minute` |
| A burst of notices is one listing, its new tool reaching the registry; a lifetime's end lists nothing until a turn's start; the request's prefix holds throughout | `mcp_lifecycle::list_changes_reach_the_registry_coalesced_and_the_prefix_holds` |
| An entry changed stops its server and takes its tools out before the next request; trust taken away starts the user's server again apart; an approval taken away is seen at a turn's start | `mcp_lifecycle::a_server_that_no_longer_stands_is_stopped_before_the_next_request` |
| Names by whose they are, never by order | `cineris-core mcp::names::tests::a_name_goes_by_whose_it_is_and_never_by_order` |
| The era cache, bounded | `cineris-core mcp::eras::tests::eras_are_kept_by_entry_and_bounded` |
| The dialog draws a held tool's definition whole; its yes waits until all of it was seen | `cineris-tui view::dialog::tests::a_held_tools_definition_is_drawn_whole_with_its_hash`, `app::dialog::tests::a_held_tools_yes_waits_for_its_definition_seen_whole` |
| The keep wording | `cineris-tui view::dialog::tests::a_keep_of_servers_and_hooks_is_for_this_run` |

The integration tests use the client's fake servers of both eras behind a spawner that hands out in-memory pipes (each name's queue of fakes, so that a restart can meet another), the core's rig and its manual timer: no process, no real wait. Their time on the reference machine, a debug build, after the rebase onto part 3's last round: 30, 31, 40 and 42 ms, about 0.14 s in all.

The breaks are in [mutations/step-30-pr5-lifecycle.breaks](../../../../mutations/step-30-pr5-lifecycle.breaks), one a rule. All 40 did what the list expects on hosted runners of both systems after the second round (`try` 47264393185, `mutate step-30-pr5-lifecycle --jobs 2`, at 933d749, the same code as this part's head). `cineris-core`'s `mcp_lifecycle` tests passed every one of 300 runs under `stress` on both systems (47264399413, with the next part's remote tests among them), and so did `cineris-mcp`'s tests (47264403005).

## Left open, and decided here

- **A search before a server's first listing finds nothing of it,** and a `tool_call` of its tools is unknown until then: 13-mcp's "a `tool_search` that needs a server still starting waits for it" is met only for a server started again (its tools stay registered). Making a search wait would hold the model's turn on a server it may not need; recommendation: keep it so, as 13-mcp now says.
- **`in_workspace` is the spawner's trust at the start,** not whether the entry's `cwd` resolved inside the workspace: a user's server with a folder of its own outside it is started again when trust is lowered, which costs a restart and keeps nothing it should not.
- **A held tool's question over RPC** has no conformance scenario (only `mcp/status` has one): an MCP tool can be called over RPC only with a server the carrier's binary can start, and the conformance carriers include the real binary, which would need a server program of the test kit's. Recommendation: the seventh part, with `cineris mcp add`, adds a scenario with a server the test binary serves.
- **The lazy listing** of a stale server waits for the next turn's start; a server whose listing's lifetime ends mid-turn keeps its tools as they were for the rest of that turn.
- **The look runs twice at a turn's start that reloads** (once at the reload's end, once after): the second finds nothing, and reads the stores only while a server runs.
- **Untested here:** the harness's own spawner under these rules (the `sys_` tests of part 1 cover it alone; a session tells it through `Spawner::untrust`, which the tests' spawner answers as it does); a remote server's notice; `capabilities.mcp`. Nothing here is written for one system; untested on Windows by this part's own runs.

## The full review

The review of the whole part found one high, two medium and four low problems, and seven breaks no test caught. Each is fixed here, with a test and a break where it has a rule.

- **High: a wrong era kept a legacy server down for good.** The cache was written only when a start succeeded, so a `modern` kept for a server that speaks the legacy protocol failed every start of it, in every session. Now a start with a kept era that fails forgets that era, writes the file, and probes at once within the start's limit; one that ran out of time leaves the probe to the next start. The kept era can only ever cost a probe. The reviewer's test is the first test's third session; break `a-wrong-era-is-kept-for-good`.
- **Medium: a restart did not judge the approval again.** A call's start of a server that crashed went ahead on the approval the session last looked at. Now every start after the first reads the stores and judges the server's standing. A server that no longer stands leaves in place of starting: stopped, its tools out, the call told why. Second test (an approval taken away while its turn waits on the model); break `a-restart-skips-the-approval`.
- **Medium: a server's own words reached `mcp/status` and notices unmasked.** A `ClientError`'s text holds what the server said, its JSON-RPC message or why it exited. The lifecycle's `Parts` now carries the session's `SharedFilter`, and:
  - `failed` masks the reason before it keeps or tells it;
  - every notice the lifecycle gives is masked as it is told (`tell_unlisted` and a listing's errors included);
  - what a listing left out is masked as it is kept.

  `ready`'s "not started" error is built from the masked reason. Second test (a crash whose words carry a bearer token); break `a-servers-words-are-kept-unmasked`.
- **A call's result reached the model unmasked** (found in part 6's work). The session's filter masked a value a server echoed only in the log and exports, where `docs/steps/30/answered.md`, point 3.4, says a value resolved never reaches the model. The lifecycle's caller now masks everything the server returned before `McpTool` has it: each text block (an error result's included), a link, a resource's text, every string and key of the structured result, and the text of a call's error. The values reach the filter where they are resolved, a stdio server's `env` in the harness's spawner; an HTTP server's headers, with part 6, reach the same caller. Second test (an answer echoing what looks like a credential: the model's request holds it masked); break `a-calls-result-reaches-the-model-unmasked`. The tests' spawner resolves no `env`, so the test's value is masked by its shape; the spawner's adding of a value to the filter is part 1's.
- **Low: a registration could race a leaving.** A server-wide lock is now held from the check that a start is still the server's own to the end of its registration, and around a leaving's unregistration. No lock is held across an await.
- **Low: the session's end could return before some processes ended.** These are a start cut mid-connect, a leaving's or a crash's shutdown, and a cancelled listing's start. Every process the session starts is now kept, through a wrapper of its `ServerProcess`, until it has ended. `Servers::shutdown`, after shutting the ready clients down together, waits for every one, within its grace plus the staged kill's two stages and the kill's own wait.
- **Low: `Eras::read` read a file of any size.** A file past 64 KiB is now an empty cache. Unit test; break `an-eras-file-of-any-size-is-read`.
- **Low: the client's restart of a server ran the spawner on a runtime thread.** `cineris_mcp::Respawn` is now a closure that returns a future, and the lifecycle's runs the spawner on the blocking pool, as the first start does. `cineris_mcp::respawn_with` wraps a start that does not block, such as a fake's. This changes part 4's interface: the fake and the client's tests use `respawn_with`.
- **`Spawner` gains `untrust` and `in_workspace`,** both with defaults that do nothing, so the lifecycle tells whichever spawner it has. `Parts::own_spawner` is gone, and the harness's spawner answers with its own trust. A test can now see where each start was asked to run. Fourth test; break `the-spawner-keeps-the-workspace`.
- **Breaks no test caught, now caught:**
  - the look at a reload that lowers trust, before its load: the fourth test holds the reload as it has judged trust and sees the user's server already started apart; break `trust-lowered-at-a-reload-waits-for-its-load`;
  - the pace of listings: a notice just after a listing lists nothing until its second is over; third test, break `listings-are-not-paced`;
  - the user's server taking its name over from the project's extension: fourth test, with the extension's source in the registry; break `the-users-server-does-not-take-its-name-over`;
  - an answered call starting the count again: the next crash waits a second; second test, break `an-answered-call-keeps-the-count`.
- **"Before the next request" is now judged on the request.** The fourth test reads the index the model has at each request, from the last index notice or else the prompt's section 6. The project's server is listed at the first request and gone from the next, after its entry changed.
- **Invariant 3 is now held across servers coming and going.** The declared tools and the prompt are compared byte for byte, with each request going on from the one before:
  - in the third test, across a server connecting mid-session and one crashing;
  - in the fourth, across a server leaving and one started again apart.

The four integration tests' time on the reference machine, a debug build, after these, within the run of the core's tests and its dependents': 37, 42, 46 and 59 ms, about 0.18 s in all (0.14 s before). They stay four, and use no process.

## The second round

The second round of the review found no high and no medium problem, and seven lows. These are fixed here:

- **The era was forgotten on any failure.** Now it is forgotten only on a failure that names the other era: a server known to be modern that answered `server/discover` as a legacy one, or a `-32022` that names only legacy revisions. On running out of time, a kept legacy era is forgotten at once and a kept modern one at the second time in a row, so a slow cold start (`npx`, `docker`) keeps its era. A crash or a refusal forgets nothing, so a known-modern server is never sent `initialize` because it exited twice.
  - First test (third session); breaks `a-wrong-era-is-kept-for-good` and `a-wrong-era-is-forgotten-but-not-probed`.
  - Second test (the next start probes after a kept legacy era ran out of time); break `a-kept-legacy-era-outlives-a-timeout`.
  - A kept modern era kept after one time out and forgotten at the second has no test: it would need two starts of a known-modern server that run out of time, a turn's time in tier 2.
- **The probe after a wrong era waited for nothing.** It now waits for the process let go to end, within the start's limit, as the client's own restart does, for a server that holds a lock or a port. No test: the fakes end at once.
- **A process could start between the approval's check and its spawn.** The spawn now runs under the server's lock on the blocking pool, after checking that the start is still the server's own and still allowed where it runs (a project's server needs the project trusted; one recorded in the workspace needs the spawner to still give it). The client's own restart goes through the same check.
- **Two phase changes were outside the server's lock.** `failed`'s check and its `Down`, and a start's check and its `Ready`, are now made under it, so neither overwrites a leaving's `Gone` or `Idle`.
- **Masking:** a JSON object's keys are no longer masked (a key is a name, and masking one could make two the same); the media types of images, audio and resources are. The second test now also has a call refused with a credential in its error, and a link and a resource in its answer. Breaks `a-calls-error-reaches-the-model-unmasked`, `a-structured-results-strings-are-unmasked`, `a-links-name-is-unmasked` and `a-resources-text-is-unmasked`.
- **`Eras::read`** reads at most 64 KiB and one byte, and a file that has more is an empty cache. Break `an-eras-file-of-any-size-is-read`, now on the bound itself.
- **Left without a break:** `Shared::tell`'s masking (every notice that carries a server's words is masked before it is told, so only a listing's error after a relisting would show it, and no fake fails a listing) and `shutdown`'s wait for the processes other tasks are ending (a fake process ends as soon as it is told to). Each would need a test of its own.
- **Left open:** JSON-escaped echoes, what `tool_search` shows of a server's tools, and a held tool's shown definition, in [an MCP server's own text is not masked everywhere](../../../outstanding/an-mcp-servers-own-text-is-not-masked-everywhere.md).

## Measured

A first look, on the reference machine while other builds ran on it (not an otherwise idle machine): `cargo xtask startup --profile release --runs 20 --budget desktop`, this part against its base (the step's branch with parts 1 to 4). Medians, 95th percentile in brackets.

| Row | Base | This part |
|---|---:|---:|
| `cineris --version` | 0.75 (0.83) ms | 0.78 (0.91) ms |
| headless `cineris -p`, to its request | 6.31 (7.79) ms | 6.31 (6.82) ms |
| headless `cin -p`, to its request | 6.37 (6.63) ms | 6.20 (6.84) ms |
| with `--no-session` | 5.12 (5.34) ms | 5.06 (5.34) ms |
| with an MCP server configured (new row; judged, not approved, never started) | | 6.08 (6.66) ms |

Nothing before the first request waits for a server: a configured server costs no measurable time, and an approved one starts in the background once the session is open (the first integration test holds a server at its handshake while a turn runs and ends). The application's first frame does not open a session's servers either; it was not measured again here. On hosted runners, at this part's head (`try` with `command=startup`, `dist` build; medians, 95th percentile in brackets, against the budgets of [performance-budgets.md](../../../performance-budgets.md)):

| Row | Linux (budget) | Windows (budget) |
|---|---:|---:|
| `cineris --version` | 0.78 (0.87) ms (15) | 5.39 (6.10) ms (50) |
| headless `cineris -p`, to its request | 8.06 (9.00) ms (40) | 17.96 (19.24) ms (100) |
| with `--no-session` | 6.08 (6.28) ms | 13.49 (14.21) ms |
| with an MCP server configured | 8.28 (8.77) ms | 16.89 (17.85) ms |

The row with a server configured is within the run's own spread of the plain headless row on both systems (+0.2 ms on Linux, −1.1 ms on Windows). `main`'s own run of the same command came on slower runners (its `--version` 1.33 ms on Linux and 8.16 ms on Windows), so the two runs are not compared row by row.

The real binary's first frame (`perf_start_to_first_frame_under_both_names`, `release`, 30 runs a side, three rounds each of `main` and this part on one Linux runner, `perf -p cineris-cli` with `against=main`): every round's median between 2.58 and 3.00 ms under both names, the two sides' ranges overlapping, against a budget of 20 ms. Windows' first frame is not measured this way (ConPTY, [binary-size.md](../../../measurements/binary-size.md)).

**Size and tiers** (`try --final` 47272093828, against `main` at 90b21d3): the Linux binary (`musl`, `dist`) is 18,648,312 bytes, +438,400 against `main`'s 18,209,912 and within its 20 MB budget. It is the first of the step's parts whose code a session reaches: the client and the spawner were linked in only as far as the earlier parts called them, and the lifecycle now starts servers. The design note priced the step's own client at +0.15 to +0.35 MB and the rest at +0.6 to +1.0 MB on Linux; the close of the step adds the parts up. Windows' tiers on one 7 ms runner, both trees in turn: tier 1 +0.1 s, tier 2 +0.0 s, tier 3 −0.7 s.
