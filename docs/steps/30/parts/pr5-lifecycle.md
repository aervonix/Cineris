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

The breaks are in [mutations/step-30-pr5-lifecycle.breaks](../../../../mutations/step-30-pr5-lifecycle.breaks), one a rule.

## Left open, and decided here

- **A search before a server's first listing finds nothing of it,** and a `tool_call` of its tools is unknown until then: 13-mcp's "a `tool_search` that needs a server still starting waits for it" is met only for a server started again (its tools stay registered). Making a search wait would hold the model's turn on a server it may not need; recommendation: keep it so, as 13-mcp now says.
- **`in_workspace` is the spawner's trust at the start,** not whether the entry's `cwd` resolved inside the workspace: a user's server with a folder of its own outside it is started again when trust is lowered, which costs a restart and keeps nothing it should not.
- **A held tool's question over RPC** has no conformance scenario (only `mcp/status` has one): an MCP tool can be called over RPC only with a server the carrier's binary can start, and the conformance carriers include the real binary, which would need a server program of the test kit's. Recommendation: the seventh part, with `cineris mcp add`, adds a scenario with a server the test binary serves.
- **The lazy listing** of a stale server waits for the next turn's start; a server whose listing's lifetime ends mid-turn keeps its tools as they were for the rest of that turn.
- **The look runs twice at a turn's start that reloads** (once at the reload's end, once after): the second finds nothing, and reads the stores only while a server runs.
- **Untested here:** the harness's own spawner under these rules (the `sys_` tests of part 1 cover it alone), and `ServerSpawner::untrust` through a real session; a remote server's notice; `capabilities.mcp`. Nothing here is written for one system; untested on Windows by this part's own runs.

## Measured

A first look, on the reference machine while other builds ran on it (not an otherwise idle machine): `cargo xtask startup --profile release --runs 20 --budget desktop`, this part against its base (the step's branch with parts 1 to 4). Medians, 95th percentile in brackets.

| Row | Base | This part |
|---|---:|---:|
| `cineris --version` | 0.75 (0.83) ms | 0.78 (0.91) ms |
| headless `cineris -p`, to its request | 6.31 (7.79) ms | 6.31 (6.82) ms |
| headless `cin -p`, to its request | 6.37 (6.63) ms | 6.20 (6.84) ms |
| with `--no-session` | 5.12 (5.34) ms | 5.06 (5.34) ms |
| with an MCP server configured (new row; judged, not approved, never started) | | 6.08 (6.66) ms |

Nothing before the first request waits for a server: a configured server costs no measurable time, and an approved one starts in the background once the session is open (the first integration test holds a server at its handshake while a turn runs and ends). The application's first frame does not open a session's servers either; it was not measured again here. The maintainers' runners measure both trees.
