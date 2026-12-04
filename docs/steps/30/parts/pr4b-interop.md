# Step 30, its parts: the client against `rmcp`'s server

The interoperability check the owner allowed on 2026-11-27 ([answered.md](../answered.md), the table and point 1): our own client of MCP ([pr4-client.md](pr4-client.md)) run against a server we did not write, `rmcp`'s, in both eras of the protocol, every night. It found one defect of the client, reported below and fixed in the client's pull request.

## What was built

- **`interop/`, a package outside the workspace** (`cineris-interop`), modelled on `fuzz/`: its own `[workspace]`, its own `Cargo.lock` (begun from the workspace's, so that the crates both use are at the same versions), the workspace's toolchain, and its own `.gitignore` for its `target/`. It depends on `cineris-mcp` and `cineris-base` by path, on `rmcp = "=3.12.0"` with `default-features = false` and the `server` feature alone (its handler trait and its transport over any reader and writer; no macros, no client, no HTTP), on `tokio` (with `test-util`, for the paused clock) and on `serde_json`. No crate of the workspace depends on it, and the root workspace's members (`crates/*`, `xtask`) do not include it, so no blocking job builds it.
- **The server** (`interop/src/lib.rs`): `RmcpServer`, an `rmcp` server written against its `ServerHandler` trait from its documentation, with five tools (`echo`, with a title, an output schema and annotations; `fail`, the tool's own error; `hold`, which answers only when cancelled; `again`, which asks for the call again once with a state; `quiet`, with no description), listed two to a page; its change streams kept by `accepted_subscription_filter` and `listen`; and its era set through `rmcp`'s own setting, `ServerHandler::supported_protocol_versions`: `Speaks::Legacy` (`2024-11-05` to `2025-11-25`), `Speaks::Modern` (`2026-07-28` alone) or `Speaks::Both` (every revision `rmcp` knows, its default). Both eras could be set; nothing was left out.
- **The pipes**: each `spawn()` runs an `rmcp` service on the test's runtime over a pair of `tokio::io::duplex` pipes, adapted to our `ServerPipes`: a task writes the client's lines with their line ends, another reads the service's lines without them, capped at 4 MiB as the harness's pipes are. Its `ServerProcess` exits when the service ends; its `shutdown(grace)` closes the service's input, waits out the grace on the clock, and then ends the tasks as the staged kill would (recorded as "ended by the staged kill"). `respawn()` gives the client's start a closure that starts another. Every line that crosses the pipes is kept, and `exchange()` prints them, so that a failing case shows the exchange; `CINERIS_INTEROP_SHOW=1` prints it for every case.
- **The tests** (`interop/tests/it/`, one binary): each on a runtime of one thread with tokio's clock paused, so that no test waits for real time, guarded by an hour of the paused clock so that a wait for what never comes fails at once. The client's `SharedTimer` is tokio's timer, on the same paused clock.
- **`cargo xtask interop [-- TEST ARGS]`** (`xtask/src/outside.rs`): `cargo test --locked --manifest-path interop/Cargo.toml`, what follows `--` passed to the tests; its line is in `xtask`'s usage text.
- **The nightly job `mcp-interop`** (`.github/workflows/nightly.yml`), beside `fuzz`, on Linux: the toolchain, then `cargo xtask interop`; added to what the `report` job `needs`.
- **The audit**: `cargo xtask advisories` reads `interop/`'s lockfile beside the workspace's and `fuzz/`'s (#139 made it a list, `nonblocking::ADVISORIES`, and its test fails for a lockfile neither checked nor named as unbuilt): `cargo deny --manifest-path interop/Cargo.toml --config deny.toml check advisories`, each run even when one before it failed. `deny.toml` needed no change.
- **The rules**: `cargo xtask rules` reads the Rust sources of `interop/` as it reads `fuzz/`'s.
- **Docs:** [dependencies.md](../../../dependencies.md) (a row for `rmcp` under "Tools", beside `libfuzzer-sys`, since the dependency table is checked against the workspace's manifests), [testing-and-ci.md](../../../testing-and-ci.md) ("Not blocking": the nightly's row, a section of its own; "Dependency hygiene"; the commands' table), [01-workspace.md](../../../architecture/01-workspace.md) (the packages outside the workspace), `CONTRIBUTING.md` (the command and the layout) and `AGENTS.md` (one row).

## The interfaces added

Nothing in `cineris-mcp` changed. The package's own interface, for whoever adds a case:

```rust
pub enum Speaks { Legacy, Modern, Both }
pub struct RmcpServer;                         // Clone: one server
impl RmcpServer {
    pub fn new(speaks: Speaks) -> Self;
    pub fn spawn(&self) -> ServerPipes;        // a "process", on the current runtime
    pub fn respawn(&self) -> Respawn;
    pub fn spawns(&self) -> usize;
    pub fn exits(&self) -> Vec<String>;        // how each process ended
    pub fn events(&self) -> Events;            // held, released, streams, streams_cancelled, streams_ended
    pub async fn wait_until(&self, ready: impl Fn(&Events) -> bool);
    pub fn messages(&self) -> Vec<(bool, Json)>;   // (from the client?, message)
    pub fn from_client(&self) -> Vec<Json>;
    pub fn from_server(&self) -> Vec<Json>;
    pub fn client_methods(&self) -> Vec<String>;
    pub fn client_sent(&self, method: &str) -> Vec<Json>;
    pub fn exchange(&self) -> String;
    pub fn set_tools(&self, tools: Vec<rmcp::model::Tool>);
    pub async fn notify_tools_changed(&self) -> Result<(), String>;  // legacy: the session; modern: the change stream
    pub fn end_streams(&self);                 // the server ends its change streams
}
pub struct TokioTimer;                         // impl cineris_base::Timer
pub fn timer() -> SharedTimer;
pub fn definition() -> ServerDefinition;       // a local server, 10 s start, 60 s call
pub fn tools() -> Vec<rmcp::model::Tool>;
pub const SERVER_NAME: &str;                   // "rmcp-interop"
pub const PAGE: usize;                         // 2
pub const LINE_CAP: usize;                     // 4 MiB
```

In `xtask`: `outside::interop(&[String])`, `outside::INTEROP_MANIFEST` and `interop/`'s entry in `nonblocking::ADVISORIES` (the manifests whose lockfiles the advisory check reads).

## The cases, in both eras

The legacy server is `Speaks::Legacy` and the modern one `Speaks::Modern`. The modern server is connected through the probe; the legacy one both through the probe (since the client's fix of finding 1) and as a server known to be legacy (`connect_known(Era::Legacy, …)`).

| Case | Legacy | Modern |
|---|---|---|
| The probe and the connection find the era | `eras::legacy_a_server_known_to_be_legacy_is_initialized_without_the_probe`; `eras::legacy_a_legacy_server_is_found_by_the_probe_and_initialized_on_the_same_process` (finding 1, fixed) | `eras::modern_a_modern_server_is_found_by_the_probe_and_never_sent_initialize`, `eras::modern_a_dual_era_server_is_spoken_to_in_the_modern_era` |
| A listing of three pages, each tool kept as sent | `calls::legacy_a_listing_reads_every_page_and_keeps_each_tool_as_sent` | `calls::modern_a_listing_reads_every_page_and_keeps_each_tool_as_sent` |
| A call with arguments: its text and its structured result | `calls::legacy_a_call_with_arguments_returns_its_text_and_its_structured_result` | `calls::modern_…` (the same name) |
| The tool's own error (`isError`), and the server's error for a tool it does not have (`-32602`) | `calls::legacy_a_tools_own_error_is_a_result_and_the_servers_error_is_an_error` | `calls::modern_…` |
| A call cancelled while the server holds it: `Cancelled` at once, `notifications/cancelled` naming it, the server's handler told, no answer ever, the connection going on | `calls::legacy_a_call_cancelled_while_the_server_holds_it_ends_there_and_the_server_stops` | `calls::modern_…` |
| A tool list the server changes, seen through `changes()`, and listed again | `changes::legacy_a_tool_list_the_server_changes_is_seen_through_changes` | `changes::modern_…`, the notice naming the change stream |
| A change stream the server ends: opened again a second later, `changes()` bumped | | `changes::modern_a_change_stream_the_server_ends_is_opened_again_and_the_changes_bumped` |
| A call the server asks for again (`input_required` with a state): sent again with a new id and the state | (`rmcp` refuses to send it in the legacy era) | `calls::modern_a_call_the_server_asks_for_again_is_sent_again_with_its_state` |
| Shutdown: the change stream cancelled first (modern), the input closed, the server exiting on its own within the grace, never the staged kill; a second shutdown doing nothing | `lifecycle::legacy_shutdown_closes_the_input_and_the_server_exits_on_its_own` | `lifecycle::modern_…` |
| A server started again after it exits | see below | `eras::modern_a_modern_server_known_as_legacy_refuses_initialize_and_exits_and_is_started_again` |
| What the probe meets in `rmcp`'s legacy server, on the pipes without our client | `eras::legacy_rmcp_answers_the_probe_before_initialize_and_does_not_exit` | |

All 20 pass on the reference machine (19, and 1 ignored, before the client's fix of finding 1). This part has no break list: it is a check of the client, whose own rules are broken in [pr4-client.md](pr4-client.md)'s list. A case fails when the client differs: finding 1 was found that way, its case ignored until the client's fix, and run again with it since.

**The start again of a server that exits on the probe** is not reached with `rmcp` 3.12.0: its servers do not exit on a request before `initialize` (the TypeScript SDK's documentation, cited in [answered.md](../answered.md), point 0, says they do; that is older `rmcp`). It answers the probe and stays (`eras::legacy_rmcp_answers_the_probe_before_initialize_and_does_not_exit`). The path is shown another way: `rmcp`'s modern server refuses `initialize` with `-32022` and its revisions, and ends; the client, which knew the server as legacy, probes, finds the process gone, starts it again through `Respawn`, and finds it modern.

## Finding 1: a server whose `-32022` names only legacy revisions is refused

`rmcp`'s server set to the legacy revisions (`supported_protocol_versions` narrowed to `ProtocolVersion::known_up_to(&V_2025_11_25)`, which `rmcp` documents for a server that implements only those) answers the probe with `-32022` listing the four legacy revisions, and stays; `initialize` on the same process is then answered. The client takes every `-32022` as a modern server, finds no modern revision of its own in the list, and ends the start:

```
the server did not start: it speaks the modern era, and none of the 4 revisions it named is one this client speaks (2026-07-28)
  1 -> {"id":1,"jsonrpc":"2.0","method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/clientCapabilities":{},"io.modelcontextprotocol/clientInfo":{"name":"cineris","version":"0.0.0"},"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}
  1 <- {"jsonrpc":"2.0","id":1,"error":{"code":-32022,"message":"Unsupported protocol version","data":{"requested":"2026-07-28","supported":["2024-11-05","2025-03-26","2025-06-18","2025-11-25"]}}}
```

Every server built on `rmcp` 3.x that has not taken up `2026-07-28` and says so is affected. The client follows the letter of the standard I/O page ("a recognized modern JSON-RPC error such as `UnsupportedProtocolVersionError`: the server is modern … Use one of the versions in its advertised `supported` list. Do **not** fall back to `initialize`"), which did not foresee a list of legacy revisions alone: the only way to use one of them is `initialize`, and the versioning page asks the client to "select a mutually supported version from the `supported` list".

**Fixed in the client's pull request** (#141), as proposed here, the maintainers agreeing (it changed the rule of [answered.md](../answered.md), point 1, and [13-mcp.md](../../../architecture/13-mcp.md), "Finding the era of a local server"): in `connect.rs`, `Start::agree`, a `Probe::Unsupported(supported)` whose list names **no revision of the modern era** (every entry dated before `2026-07-28`) and **one of the client's legacy revisions** is taken as a legacy server, and `initialize` follows on the same process, as after any other error:

```rust
Probe::Unsupported(supported) if only_legacy(&supported) => {} // on to `initialize`, as Probe::Legacy
Probe::Unsupported(supported) => return self.retry(link, &supported).await,

/// Whether a `-32022` names only revisions with the handshake, one of them the client's.
fn only_legacy(supported: &[String]) -> bool {
    supported.iter().all(|version| version.as_str() < wire::MODERN_VERSIONS[wire::MODERN_VERSIONS.len() - 1])
        && supported.iter().any(|version| wire::LEGACY_VERSIONS.contains(&version.as_str()))
}
```

A list that names any modern revision, even one the client does not speak, stays refused, so `probe::a_modern_server_that_speaks_no_revision_of_the_clients_is_never_sent_initialize` (which names `2027-03-30` and `2025-11-25`) is unchanged. The fix came with a probe test against a fake legacy server whose discovery answers `-32022` with legacy revisions and a break that drops the condition; this part takes the ignore off `eras::legacy_a_legacy_server_is_found_by_the_probe_and_initialized_on_the_same_process`. The broader reading (fall back whenever no modern revision is shared but a legacy one is) goes against the standard I/O page's "do not fall back" for a server that does speak a modern revision, and is not recommended.

## What `rmcp`'s server did that the specification allows and our fakes never did

- **`-32022` to the probe with only legacy revisions** (finding 1).
- **A modern-only server refuses `initialize` with `-32022` naming its revisions** (the versioning page's SHOULD) **and then exits**: its session never began. The fake modern server answers `initialize` with `-32602` and stays.
- **It does not exit on a request before `initialize`,** and answers one whose `_meta` lacks the modern keys with `-32602`. It ends its session on a notification or an answer before `initialize` (read in its `service/server.rs`, not run here): the client must never cancel the probe, and does not (`discover` asks with `cancels: false`).
- **It answers out of the order it read.** The change stream's acknowledgement came before or after the answer to a listing or call sent beside it, from run to run; the fakes write in the order they read.
- **The change stream ends with a result that carries only `resultType` and `_meta`** (`serverInfo`, `subscriptionId`), when its handler returns; the client takes any result as the end.
- **Every modern listing page and the discovery result carry `ttlMs: 0` and `cacheScope: "private"`, and every modern result `resultType: "complete"`;** a legacy result has none of them, and `rmcp` strips them for a legacy session.
- **A call's result carries `isError: false`,** and a structured result beside its text.
- **A modern server begins its session with the first request after the discovery, whatever it is** (a listing, a call or the change stream, in whichever order the client's tasks wrote them).
- **A tool it does not have is `-32602`,** as `rmcp` documents.

## Measured

- **The package's crates:** 107 in its lockfile; 20 new to the repository: `rmcp` and `futures` (with `futures-executor`, `futures-io`, `futures-macro`), `jiff` (with `jiff-core`, `jiff-static`), `pastey`, `portable-atomic` (and `-util`), `getrandom` 0.4, `r-efi`, `tinyvec`, `tokio-macros`, `tracing-attributes`, `unicode-general-category`, `unicode-normalization`, `uuid` and `const-oid`.
- **Its first build and test run:** 18.6 s for the build on the reference machine (28 threads, its disk busy with other builds at the time); the 20 tests in 0.02 s, on the paused clock. The nightly job's minutes on a hosted runner are measured by its first run.

## Left open

- **Finding 1** is fixed in the client's part, and `fuzz/`'s lockfile is audited since #139: `advisories` reads the workspace's, `fuzz/`'s and `interop/`'s.
- **The nightly job has not run on a runner yet;** it runs with the next nightly after the merge, or by hand (`gh workflow run nightly.yml --ref <branch>`).
- **Untested on Windows:** the job is Linux only, as `fuzz` is. Nothing in the check is the system's: the pipes are in memory and the clock is paused. `try` cannot run it yet (`interop` is not among its commands).
