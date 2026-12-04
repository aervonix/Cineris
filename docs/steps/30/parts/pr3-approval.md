# Step 30, hashing and approval: pins of servers and tools, the held tool's question, the trust question's servers, and the guards

The third pull request of step 30 ([answered.md](../answered.md), "The design, before building", points 2, 3.1, 3.6, 4 and 5): what a server's and a tool's pins are of, how each stands against them, the question a held tool puts to a person, a project's servers in the trust question and `cineris permissions trust`, which running servers no longer stand, the guards A, B and C for the `cineris mcp` subcommands, and the project's MCP files as protected paths. It starts no server: the lifecycle, the configuration and the commands are other parts, and this one gives them the judgements and the seams they call.

## What was built

- **The hashes** (`cineris-mcp`'s `hash`). A server's pin is of its whole entry, in a fixed order, each field named before its value and each list counted, a literal by its hash (`server_parts`); a tool's of its definition as the server sent it, its known fields only, compact with every object's keys sorted (`tool_canonical`, `tool_shown`). `cineris-mcp` cannot see `cineris-policy` (01-workspace), so it gives the parts and the core makes the `Definition`.
- **`Hold`** is the registry's part's (`cineris_tools::Hold { New, Changed }`, re-exported as `cineris_mcp::Hold`): this part judges which tools are held, and registers each with its hold (`ToolRegistry::set_source_with_holds`, `SourceKind::Mcp`), so that a search shows a held tool by its name alone. Its question sits in the policy, before `tool_call`'s run and the tool's own check of the arguments.
- **The protocol** (`cineris-protocol`): `TrustResourceKind::McpTool` (`mcp_tool`), and the approval detail `ApprovalDetail::ToolDefinition(Box<ToolDefinitionDetail>)` (`tool_definition`) with the open enum `ToolHold` (`new`, `changed`). Boxed, so that `ApprovalRequest` keeps its size (`cineris-tui`'s `Asks` is held to it by `clippy::large_enum_variant`). The generated schema and declarations are written again.
- **Standing** (`cineris-core`'s `mcp::standing`, behind `mcp`): a server's standing (approved, turned off, changed, needs approval, untrusted, unjudged); each tool's (approved, or held new or changed); and which running servers no longer stand, with why (trust lowered, removed, turned off, changed, unapproved).
- **One adapter for the stores** (`crates/cineris-core/src/mcp/stores.rs`): every read and write MCP makes of `pins.toml` and `trust.toml`, so that the signed approvals, built alongside, change MCP in that one file. Reads: `user_pins(&PinStore)`, `project_trust(&TrustStore, &ProjectKey)`. **Writes are two calls, propose then commit:** `Stores::propose(Change) -> Proposal` (`Change::PinUsers(defs)`, `PinProjects(defs)`, `UnpinUsers(kind, name)`, `UnpinProjects(defs)`, the last through step 28's fixes' `TrustStore::drop_pins`, each only while at the hash given; the proposal holds what it writes, `writes() -> Vec<PinWrite>`, and a `summary` in words), made when the question is put and carried by it; and `Stores::commit(&Proposal) -> Result<(), NotCommitted>` (`Moved`, `Failed(why)`), on the person's yes and nothing else. **The planned switch, in that file alone:** `propose` calls `PinStore::propose(PinChange::Pin(def) | PinChange::Unpin(kind, name))` and `TrustStore::propose(key, TrustChange::Approve { defs, git } | DropPins { … })` and keeps their `Proposal { statement, summary, … }`; `commit` calls `commit(&Proposal, &Signature, &Verifier)`, whose `Moved` becomes `NotCommitted::Moved` (the held tool's call is then refused and asked about again, as a tool changed meanwhile is); the reads pass the session's verifier (`PinStore::pins(Option<&Verifier>)`, `TrustStore::project(key, Option<&Verifier>)`), so that only what verifies is approved, and with none (Esc, headless) nothing of a project's MCP is and its servers do not start. The held tool's question carries the proposal (`ToolDefinitionDetail::pins`, and its `summary` in `reasons`); with signing it carries the store's proposal in structured form, an addition, and the answer one signature, an addition to `ApprovalResponse`, which `HeldTools::approve` passes to `commit`. Today the yes is a plain `allow_once` and the adapter writes as the stores allow now. The trust question's yes and `permissions trust` pin MCP servers through the shared trust paths (`assemble::kept_answer`, `Core::trust_project_with`), which the signed step changes for every kind at once.
- **The held tools** (`mcp::held`): the session's table of held tools, and the pin a yes writes, by the hash shown, only while the tool is still held as it was shown; the user's in `pins.toml` (`PinStore::pin`), a project's with its trust (`TrustStore::approve`). No store and no file of MCP's own.
- **The held tool's question** (`policy`, the policy layer, not the engine's rules): a call whose `ext` effect names a held tool is put to a person before the engine at every level, `unrestricted` included, as one question with the `tool_definition` detail, offering `allow_once` and `deny` alone, to `user` clients alone (`Clients::ask_people`); the engine is asked first only for a refusal of its own, which stands unasked; a yes pins and runs the call once, the engine's question about it, if any, answered with it; with nobody to ask, the call is refused with `cineris mcp approve NAME` and kept as a denial.
- **The trust question's servers** (`assemble::look`, `kept_answer`, `trusted_unkept`; `mcp::trust`): a project's servers from its `[mcp.servers]` (`Loaded::project_mcp_servers`, joined with the configuration's part's `definitions`: one it refuses is not proposed), turned on and not approved as they are now, each entry shown whole on one line by that part's consent rule (`ProjectMcpServer::for_consent`), with what each is given in words: each variable of the user's by name, and for a remote one the host and each header's `CINERIS_MCP_<SERVER>_<HEADER>` variable sent there; a yes pins each by the hash of the entry shown; keep leaves them for the core's run; a yes the store cannot keep approves them for the session (`ForTheRun::servers`).
- **`cineris permissions trust --mcp-server NAME=HASH`** (`cineris-cli`'s `args`, `commands`; `Core::project_mcp_servers`, `Core::trust_project_with` taking `Approving`), the entry's hash, beside `--extension` and `--hook`, by the same rules: a yes at a terminal, or with no terminal each named with the hash shown; a name not shown or another hash refuses the trust whole.
- **Guard A** (`cineris_policy::approving`): the fallback knows the topic `mcp`, its `add`, `import`, `approve` and `remove` approving, and `--mcp-server`, `--url`, `--header` and `--env` taking values; the table gains the refused lines.
- **Guard B** (`cineris_sandbox::session`): `mcp` in `NO_SESSION`.
- **Guard C** (`cineris-cli`'s new `by_hash`): `Answer`, `approved`, `asked` and `not_done` moved out of `ext.rs`, behaviour unchanged, its test with them.
- **The protected paths** (the owner's yes of 2026-11-27): `.mcp.json`, `.cursor/mcp.json` and `.vscode/mcp.json` at the workspace root, in `cineris_policy::lease::PROTECTED_IN_WORKSPACE`, so the engine, the sandbox's grant and look, and an extension's `fs.write` all hold them.
- **Docs:** [06](../../../architecture/06-permissions-and-sandbox.md) (the levels, "A held tool of an MCP server", "As built in step 30: MCP servers, pinned", the user's pins, protected paths, guards A, B and C), [13-mcp.md](../../../architecture/13-mcp.md) ("Safety"), [11-rpc-protocol.md](../../../architecture/11-rpc-protocol.md) (the new detail and kind), [security.md](../../../security.md) section 3.

### Folded in from the independent review of the design (the maintainers, 2026-11-27)

1. **The held tool's question** is the core's, in its policy layer, before the engine: no new `Effect`, nothing in a tool's `run`, no change to the engine's rules; two answers only, approve this definition and run this call once, or no. 06's levels say a held tool is asked at every level, `unrestricted` included.
2. **Search** shows a held tool by name only: the registry's part's; this part relies on it and registers held tools beside approved ones.
3. **Two-step approval by command** (`cineris mcp add|import|approve`): the commands' part's; below, under "What the commands' part must add". `permissions trust --mcp-server NAME=HASH` binds the entry's hash.
4. **The trust question names what a project's server takes:** each variable of the user's its `env` takes ("your `$GITHUB_TOKEN` as `GH`"), and for a remote one the host and each variable of the user's its headers send there ("It sends your `$TRACKER_AUTH` to `tracker.example.com` as the header `Authorization`"). The configuration's part restricts a project's headers to derived variable names.
5. **The socket** (Review 28's finding 3): another harness's raw client could answer the trust question, and so approve a project's servers, or a held tool's question, where nothing confines commands. Step 28's fixes' part B closes it (`cineris_rpc::ListenOptions::peer_check`, which `serve` fills with `cineris_sandbox::session::under_a_session_of`; on `main` since f844b31c, not on this part's base): this part relies on it and adds nothing to the socket. Both questions are put to `user` clients, which that check now holds to the person's own.
6. **No working-folder judgement here:** the configuration's part starts a server in the workspace only in a trusted project.

## Interfaces added

In `cineris-mcp`:

```rust
pub mod hash {
    pub const TOOL_FIELDS: [&str; 6];
    pub fn server_parts(server: &ServerDefinition) -> Vec<String>;
    pub fn tool_canonical(tool: &ToolDefinition) -> String;
    pub fn tool_shown(tool: &ToolDefinition) -> Json;
    pub fn tool_pin_name(server: &str, tool: &str) -> String; // "server/tool"
}
pub mod tool {
    pub enum Hold { New, Changed }
}
```

In `cineris-protocol`: `TrustResourceKind::McpTool`; `ApprovalDetail::ToolDefinition(Box<ToolDefinitionDetail>)`; `pub struct ToolDefinitionDetail { pub tool: String, pub definition: Value, pub hash: String, pub held: ToolHold, pub arguments: Value, pub pins: Vec<PinWrite> }`; `pub struct PinWrite { pub kind: TrustResourceKind, pub name: String, pub hash: String, pub project: Option<ProjectKey> }`; `open_enum ToolHold { New => "new", Changed => "changed" }`.

In `cineris-core` (public):

```rust
pub mod mcp {                        // behind the feature `mcp`; the module the configuration's part made, `mcp/mod.rs`
    pub struct Given { pub servers: Vec<ServerDefinition>, pub tools: Vec<GivenTool> }
    pub struct GivenTool { pub server: String, pub definition: ToolDefinition, pub tool: Arc<dyn Tool> }
}
CoreOptions::mcp: mcp::Given         // a test's seam; empty by default
Core::mcp_relisted(&self, session: &SessionId, server: &ServerDefinition, tools: &[ToolDefinition]) -> Result<(), OpError> // #[doc(hidden)], a test's
Core::project_mcp_servers(&self, project: &Project) -> Result<Vec<ProjectMcpServer>, OpError>
Core::trust_project_with(&self, project: &Project, approving: &Approving) -> Result<Trusted, OpError> // was (…, &[ProjectExtension], &[ProjectHookCommand])
pub struct Approving { pub extensions: Vec<ProjectExtension>, pub hooks: Vec<ProjectHookCommand>, pub servers: Vec<ProjectMcpServer> }
pub struct ProjectMcpServer { pub name: String, pub detail: String, pub changed: bool, /* definition */ } // .hash()
Trusted::servers: Vec<String>
```

In `cineris-core` (the crate's own, for the lifecycle's and the configuration's parts):

```rust
// mcp
pub(crate) fn servers(loaded: &Loaded, given: &Given) -> Vec<ServerDefinition>; // definitions(loaded).servers, then those handed in
pub(crate) fn register_given(given, servers, registry, held, pins) -> Vec<String>;
// mcp::standing
pub(crate) fn server_definition(server: &ServerDefinition) -> Definition;           // mcp_server
pub(crate) fn tool_definition(server: &str, tool: &ToolDefinition) -> Definition;   // mcp_tool
pub(crate) struct Pins<'a> { user: Option<&'a UserPins>, trusted: bool, project: Option<&'a ProjectTrust>, for_the_run: &'a [Definition] }
pub(crate) enum ServerStanding { Approved, TurnedOff, Changed, NeedsApproval, Untrusted, Unjudged } // .may_start()
pub(crate) fn server_standing(server: &ServerDefinition, pins: &Pins<'_>) -> ServerStanding;
pub(crate) enum ToolStanding { Approved, Held(Hold) }
pub(crate) fn tool_standing(server: &ServerDefinition, definition: &Definition, pins: &Pins<'_>) -> ToolStanding;
pub(crate) struct JudgedTool { definition: Definition, shown: Json, standing: ToolStanding }
pub(crate) fn tools(server: &ServerDefinition, tools: &[ToolDefinition], pins: &Pins<'_>) -> Vec<JudgedTool>;
pub(crate) struct Running { name: String, origin: Origin, started: Definition, in_workspace: bool } // Running::of(&ServerDefinition, in_workspace: bool)
pub(crate) enum Leaving { TrustLowered, Removed, TurnedOff, Changed, Unapproved, LeavesTheWorkspace } // .told(name)
pub(crate) fn no_longer_standing(running: &[Running], now: &[ServerDefinition], pins: &Pins<'_>) -> Vec<(String, Leaving)>;
// mcp::held
pub(crate) struct HeldTools;  // new(&Arc<ToolRegistry>, Stores) (held weakly), judged(server, origin, &[JudgedTool]), unregistered(server), held(name), held_call(name, plan_hold: Option<Hold>) -> Option<HeldCall>, propose(&HeldTool) -> Proposal, approve(&HeldTool, &Proposal) -> Approval
pub(crate) enum HeldCall { Asked(HeldTool), Refused { reason: String } }
// cineris-tools (part 2's crate): Plan::hold: Option<Hold>; Hold::refusal(full_name) -> String; ToolRegistry::lift_hold(full_name) -> bool
pub(crate) enum Approval { Pinned, Already, ChangedMeanwhile, NotKept(String) }
// mcp::stores (crates/cineris-core/src/mcp/stores.rs: the adapter the signed approvals change)
pub(crate) fn user_pins(store: &PinStore) -> Option<UserPins>;
pub(crate) fn project_trust(store: &TrustStore, key: &ProjectKey) -> Option<ProjectTrust>;
pub(crate) struct Stores { user: Option<PinStore>, project: Option<(TrustStore, ProjectKey)> }
pub(crate) enum Change { PinUsers(Vec<Definition>), PinProjects(Vec<Definition>), UnpinUsers(TrustResourceKind, String), UnpinProjects(Vec<Definition>) }
pub(crate) struct Proposal { /* change, project */ summary: Vec<String> }  // writes() -> Vec<PinWrite>
pub(crate) enum NotCommitted { Moved, Failed(String) }
impl Stores { fn propose(&self, change: Change) -> Proposal; fn commit(&self, proposal: &Proposal) -> Result<(), NotCommitted> }
// mcp::trust
pub(crate) struct Proposed { definition: ServerDefinition, entry: toml::Value }
pub(crate) fn proposed(loaded: &Loaded) -> Vec<Proposed>;
pub(crate) fn asked(proposed: &[Proposed], stored: &ProjectTrust, confined: bool) -> Asked; // { resources, pins }
pub(crate) fn detail(proposed: &Proposed, changed: bool, confined: bool) -> String;
// policy
EnginePolicy::held_tools(&self) -> &Arc<HeldTools>   // the session's table
PolicyParts::held: Arc<HeldTools>                    // made in assemble, with the state directory's stores
```

`TrustQuestion::servers` and `ForTheRun::servers` (`Vec<Definition>`) are new fields.

## What the other parts must add

**The configuration's part** (`pr1-process-config`): done; `crate::mcp::servers` takes its `definitions`, and the trust question its `Loaded::project_mcp_servers`. The project's `.mcp.json`, read live, is the commands' part's: once it is, `trust::proposed` takes its servers too (with `Origin::ProjectMcpJson`), shown by the same consent rule.

**The lifecycle's part** (`pr5-lifecycle`):

- Start only a server whose `server_standing(…).may_start()`; keep `Running::of(server, in_workspace)` of each started, `in_workspace` whether it was started in the workspace (a user's server is, only in a trusted project).
- On each listing of a server's tools, `held_tools().judged(&name, origin, &standing::tools(server, &listed, &pins))` beside registering every tool (held ones too, shown by name only in search). A server that stops keeps what is held of it while its tools stay registered; when its source leaves the registry, `held_tools().unregistered(&name)`.
- At each turn's start, and in `reload::apply` where it finds `lowered` (`crates/cineris-core/src/reload.rs`, `let lowered = …`), call `no_longer_standing(&running, &servers_now, &pins_now)`, stop each named, take its source out of the registry, and tell the model `Leaving::told(name)` before the next request. Read `pins.toml` and `trust.toml` afresh for `pins_now`.
- Replace `CoreOptions::mcp`'s `tools` and `Core::mcp_relisted` with its own way in, or keep them as tests' seams.
- The terminal UI's trust dialog labels an `mcp_server` resource `mcp` (it did before this part), and its line under the answers says keep leaves *extensions* off until the next start: the core keeps a project's hooks and MCP servers listed the same way (not now, for the run), so that line should say so of them too.
- **Draw the `tool_definition` detail in `cineris-tui` before any server is registered** (the full review of this part): today the dialog's `_` arm says "This build cannot show what the call would do." for it, so a yes there would pin a definition the person never saw. A held tool is reachable only once the lifecycle registers servers, so the dialog must show the definition whole by then; and add a conformance scenario (`cineris_testkit::conformance`) for the request once an MCP tool can be called over RPC.

**The commands' part** (`pr7-config-commands`):

- `cineris mcp add|list|inspect|import|approve|remove` in `args::SUBCOMMANDS` and `help`, each classified in `nested::standing` (`add`, `import`, `approve`, `remove` approve; `list` and `inspect` safe), and the fallback-only lines of `approving::tests::the_fallback_reads_the_mcp_actions_that_approve_and_those_that_read` moved into `cineris_policy::approving::CASES`: the safe `cineris mcp list` and `cineris mcp inspect NAME`, and the refused lines with `mcp`'s own flags (`cineris mcp approve docs --hash ab12`, `cineris mcp add t --url … --header …`), which the CLI's grammar today reads as a run with flags it does not know, which runs nothing, and so does not refuse (they are tested by the fallback alone today, `approving::tests::the_fallback_reads_the_mcp_actions_that_approve_and_those_that_read`, since the CLI's grammar reads any `cineris mcp` line as the application's prompt and refuses it).
- **Guard B, exactly as `project`'s writes have it on `main` since step 28's fixes' part B:** at the top of the `mcp` command, before the core starts or anything is read, a `match` on the command with `crate::not_under_a_session(name, "mcp add")?` for `add`, and so for `import`, `approve`, `remove` and `inspect` (which starts a server), `list` alone doing nothing; a break each, as `ext`'s and `project`'s. **What this part assumed of B:** `not_under_a_session(name, what)` as it is (`main.rs`), and `NO_SESSION` a list of first words (this part adds `mcp`, one line, beside `ext`; `main` moved the list within `session.rs` without changing it); B's walk of the line of parents, its comparison of the stores with every harness on the line and its refusal of a store variable given twice are `main`'s, and nothing here depends on how they are made.
- Approval through `crate::by_hash::{asked, not_done, Answer}`, `--hash H`, **two steps** (the review of the design): first the entry shown and a yes bound to the entry's hash, **nothing started before it**; then the server started confined, its tools shown, and a second yes bound to the tools' hash (one hash for what was shown), which pins the server and every tool shown (`Stores::propose(Change::PinUsers(vec![server_definition(…), tool_definition(…)…]))`, `PinProjects` for a project's, then `commit` on the yes). `import` takes only other clients' files from the user's home, never a project's.
- `remove` unpins the server and its tools (`Stores::propose(Change::UnpinUsers(..))`, then `commit` on the yes: every store call of the commands goes through the adapter too); a project's server or tool pin goes by `Change::UnpinProjects(defs)`, at the hashes given (`TrustStore::drop_pins`, step 28's fixes, on `main` since).

## Tests, by rule

| Rule | Tests |
|---|---|
| No two different entries share a pin (a word moved between the program and its arguments, an empty list against an absent one, a header against an env entry, each field) | `cineris-mcp hash::tests::no_two_different_entries_have_the_same_parts` |
| A literal is pinned by its hash, never in clear | `hash::tests::a_literal_is_hashed_and_never_in_the_parts` |
| A tool's pin is of its known fields, sorted; what acts unseen is a change | `hash::tests::a_tools_canonical_form_is_its_known_fields_sorted`, `a_change_the_model_would_not_see_is_a_change` |
| The user's server needs its pin (no trust on first use); a project's needs trust and its pin; a turned-off one never starts | `cineris-core mcp::standing::tests::the_users_server_starts_only_when_pinned_as_it_is`, `a_projects_server_starts_only_trusted_and_pinned_as_it_is`; `cineris-core::it mcp_held::the_users_server_with_no_pin_is_not_started` |
| A tool is held unless pinned as it is, in the right store | `mcp::standing::tests::a_tool_is_held_unless_pinned_as_it_is` |
| Leaving with trust, and on removal, turning off, change or unpinning (Review 28's findings 4 and 5) | `mcp::standing::tests::a_running_server_leaves_with_its_trust_or_its_approval` |
| A yes pins by the hash shown, only while held as shown; a project's with its trust; through the one adapter | `mcp::held::tests::a_yes_pins_by_the_hash_shown_and_only_while_it_is_what_is_held`, `a_projects_tool_is_pinned_with_its_trust`; `mcp::stores::tests::a_proposal_writes_what_it_names_once_committed` |
| The held tool's question: its detail in full, two choices, pinned only after the yes, the next call the engine's | `cineris-core::it mcp_held::a_held_tool_is_asked_of_a_person_and_pinned_by_the_hash_shown` |
| No rule (`allow ext docs/*`) and no level (`unrestricted`) answers it; a no pins nothing | `mcp_held::no_rule_and_no_level_answers_a_held_tool` |
| A rule's refusal stands unasked | `mcp_held::a_rule_that_refuses_a_held_tool_refuses_it_unasked` |
| Headless refuses, with `cineris mcp approve NAME` | `mcp_held::with_nobody_to_ask_a_held_tool_is_refused_with_how_to_approve_it` |
| A tool changed between the question and the answer is not pinned, and its call not run | `mcp_held::a_tool_changed_while_it_is_asked_about_is_not_pinned` |
| A project's server in the trust question, whole, pinned by the yes | `mcp_held::a_projects_server_is_in_the_trust_question_and_pinned_by_its_yes`; `mcp::trust::tests::a_projects_server_is_shown_whole_with_what_it_is_given`, `a_remote_server_says_what_it_sends_and_where`, `only_a_projects_servers_not_approved_as_they_are_are_asked_about` |
| `--mcp-server NAME=HASH` is parsed, and named only as shown | `cineris-cli::bin/cineris args::tests::ext_reads_its_subcommands_and_says_what_each_takes`, `commands::tests::a_projects_extensions_are_named_by_the_hashes_shown` |
| Guard A: `mcp add|import|approve|remove` refused, behind runners and in a shell's line; `list` and `inspect` safe in the fallback | `approving::CASES` (read three ways), `cineris-policy approving::tests::the_fallback_reads_the_mcp_actions_that_approve_and_those_that_read` |
| Guard B: `mcp` runs no session | `cineris-sandbox session::tests::a_process_of_cineris_runs_sessions_unless_it_is_a_subcommand_that_runs_none` |
| Guard C: unchanged behaviour | `cineris-cli::bin/cineris by_hash::tests::a_yes_is_the_persons_at_a_terminal_and_the_shown_hash_without_one` (moved), and `ext`'s system tests |
| `mcp_tool` is a pin kind of its own | `cineris-policy::it pins::an_mcp_tool_is_pinned_under_its_own_kind` (and the unknown-kind test now uses `mcp_prompt`) |
| The project's MCP files are protected paths, at every level the table says | `cineris-policy::it bypasses::a_sensitive_path_is_never_written_unasked`, `at_read_only_a_sensitive_path_is_refused`, `at_unrestricted_a_sensitive_path_is_left_to_the_holder_and_rules_still_hold`; `cineris-core ext::protected::tests::every_protected_path_and_what_is_below_it_is_refused_and_nothing_beside_it` |

**The breaks:** `mutations/step-30-pr3-approval.breaks`, 58 of them (2 for the engine's own refusals; 6 from the second round; 14 from the full review, one, of `enabled` in the pin, taken out with it; two from the rebase onto part 2's fix, `a-held-tools-plan-carries-no-hold` and `a-yes-not-kept-runs-the-call`). Part 2's `a-held-tool-is-called` was moved to `tool_call`'s run. Nine breaks of earlier steps were moved to the code as it is now (`step-12-redecide`'s `an-answer-kept-without-its-accesses` and `an-answer-kept-by-the-turn-alone`, `step-13a`'s `denial-not-recorded`, `step-13a`'s `denial-told-as-allow` given its occurrence, `step-28`'s `pinned-trusted-project-not-asked-about-its-extensions`, `pinned-keep-asks-again-in-the-core`, `a-trusted-project-is-not-asked-about-a-new-hook`, `pinned-unkept-yes-says-the-rules-alone` and `the-loops-own-stop-leaves-its-hooks-going`), and two of `step-28`'s to `by_hash.rs` (`hash-given-not-compared`, `hash-does-not-approve-without-a-terminal`).

## The full review

No pin is written without a person, and every pin is by the hash shown. What it found, and what was done:

- **Medium: an untrusted clone's `[mcp] start_timeout_ms` changed the user's server pins and stopped the user's servers.** The pin held the resolved time limits, from a merged setting a project may lower without trust. **Both time limits are left out of a server's pin** (a limit grants nothing), and so is `enabled` (below). Every other part of the hash is the entry's own (`command`, `args`, `cwd`, `env`, `network`, `url`, `headers`, `expose`, `tools`, `deny_tools`, `description`, its origin and name); none comes from a merged setting. answered.md 3.1, 06 and 13-mcp say so. Tests: `hash::tests::its_time_limits_and_its_switch_are_not_pinned`, `mcp_held::an_untrusted_projects_file_changes_neither_the_users_server_pin_nor_its_standing`; break `a-servers-pin-holds-its-time-limit`.
- **Medium: the held check read only the session's table, so a stopped server's held tool ran unasked.** The held table now has the session's registry (made before it in assembly, and held weakly: the registry holds extensions' tools, which hold the policy, which holds the table, and a strong hold kept a closed session's log open, which the dependents' `ext_state` tests showed), and a call is judged by `HeldTools::held_call`: asked when the table holds the definition; **refused, needing approval (`cineris mcp approve <server>`), when the registry holds the tool and the table has nothing of it to show**. `stopped` is now `unregistered`, called only when the source leaves the registry: a server that stops keeps what is held of it while its tools stay registered. A yes lifts the tool's hold in the registry as well as in the table (`ToolRegistry::lift_hold`, added to `cineris-tools` for it, tested in its `registry` tests), so that its next call is the engine's ordinary question; break `a-yes-leaves-the-registrys-hold`. Rebased onto part 2's own fix, which made `tool_call`'s plan refuse a held entry, that refusal is replaced by this check: the plan carries the hold (`Plan::hold`, new in `cineris-tools`), `held_call(name, plan.hold)` asks when the table has the definition and refuses (`HeldCall::Refused { reason }`, in `Hold::refusal`'s words, which part 2's `ToolError::NeedsApproval` says too) when the plan or the registry holds it and the table has nothing to show; `tool_call`'s run refuses a tool the registry still holds, as a backstop for any path that runs a plan unasked; and a yes the store cannot keep now runs nothing (below). Tests: the held-while-registered test runs at `supervised`, where the engine would ask its own question if the policy did not refuse first (at `unrestricted` the run's refusal would hide a policy that let it through); part 2's registry test checks the plan's hold, the run's refusal, and a run after `lift_hold`. Breaks: `a-held-tools-plan-carries-no-hold`; part 2's `a-held-tool-is-called` moved to the run's refusal. Test: `mcp_held::a_held_tool_stays_held_while_it_is_registered` (at `unrestricted`, after `mcp_relisted(&[])`, the second call is refused, never run); break `a-held-tool-the-registry-holds-runs`.
- **Low-medium: the trust question named a host the connection would not reach** (`https://evil.example\@good.example/mcp`). A server's `url` its readers would take differently is refused at load (`cineris_config::mcp::url_problem`, in the server checks): a backslash, a user part, a scheme other than `https` or `http` in lower case, a control character, white space or a character that is not ASCII, or no host; `host_of` then reads a canonical authority. Tests: `cineris-config mcp::tests::a_url_read_more_than_one_way_refuses_the_server` (each form), `mcp_held::a_projects_server_at_an_ambiguous_address_is_never_proposed`; breaks `a-url-with-a-backslash-is-taken`, `a-url-with-a-user-part-is-taken`.
- **Low: a user's server kept the workspace after trust was lowered.** `Running` records whether it was started in the workspace, and `no_longer_standing` names it (`Leaving::LeavesTheWorkspace`, to be started again in a folder of its own) when trust is lowered. Test: `standing::tests::a_running_server_leaves_with_its_trust_or_its_approval`; break `a-workspace-server-keeps-the-workspace`.
- **Low: what a yes pinned was kept by name alone.** It is kept by the store it went to and the name. Test: `held::tests::what_a_yes_pinned_is_kept_by_its_store`; break `an-approval-is-kept-without-its-store`.
- **Low: docs that disagreed with the code.** `enabled` is out of the pin (a server turned off is not started whatever is pinned, and on again is what was approved), and the break of it is gone. 06 and 13-mcp say that the judgement of servers that no longer stand is built here and wired by the lifecycle (step 30's fifth part).
- **Breaks no test caught, each now caught:** `permissions trust`'s filter of servers with no terminal (`sys_permissions_trust_approves_a_projects_mcp_server_only_with_the_flag_where_none_can_ask`); `trust_project_with`'s pin of servers (`mcp_held::permissions_trust_pins_the_servers_it_approves`); the held table's approved hash on a new listing and in the `Already` arm (`held::tests::a_yes_pins_by_the_hash_shown_and_only_while_it_is_what_is_held`); `--url`, `--header` and `--mcp-server` in the fallback's list of flags with values (`approving::tests::the_fallback_reads_the_mcp_actions_that_approve_and_those_that_read`).
- **Carried forward to the lifecycle's part:** the terminal UI must draw `tool_definition` before any server is registered (above).

## The second round

The first round's findings were all closed. What the second found, and what was done:

- **Medium: a second call of one held tool in a response was refused as not approved, in the person's name.** The yes to the first call pinned the tool and lifted the registry's hold, but the second call, decided again, carried its plan's stale `hold`, which `held_call` read before the registry's. **`held_call` now reads the registry's hold as it is now** whenever the registry is there, and the plan's only once it is gone. So the second call is the engine's ordinary question, and `tool_call`'s run still refuses whatever the registry holds. **The harness's own refusals are in its own words:**
  - The loop's `Verdict` has a new variant, `Refused { reason }`, which it gives as "This call was not allowed to run. Reason: …", as for a decided denial, never as "The user did not allow this call. They wrote: …".
  - It is used for a held tool with no definition to show, a yes the store cannot keep, a tool changed while the person was asked, and a held question nobody answered in time.
  - The extension host's verdicts take it as a denial.
  - **The engine's own refusals too** (the maintainers, after the second round): a question nobody answered in time (`Nobody answered the approval request in time.`) and a call refused because nobody can be asked (`This call needs approval, and nobody can be asked: …`) were put to the model as the person's; both are now `Verdict::Refused`, in the harness's words. Only the wording changes: each is still a denial, kept as one where it was, and `fail_on_denial` still stops the turn. A refusal the engine finds when a call is decided again after an earlier answer of the round is left as it was: that answer may be the person's own rule.
    Tests: `cineris-core::it approvals::an_approval_nobody_answers_in_time_is_a_denial` and `approvals::with_nobody_to_ask_the_call_is_refused_recorded_and_the_run_goes_on` check the words, and so does `mcp_held::with_nobody_to_ask_a_held_tool_is_refused_with_how_to_approve_it`. Breaks: `the-engines-unanswered-question-is-put-as-the-persons`, `a-refusal-with-nobody-to-ask-is-put-as-the-persons`.
  - Tests: `mcp_held::a_second_call_of_a_tool_just_approved_is_the_engines_question`, folded in from the reviewer's scratch test, which now expects both calls to run after the yes and the engine's question; `held::tests::the_registrys_hold_now_decides_never_the_plans`; and the wording checked in `a_yes_the_store_cannot_keep_runs_nothing_and_is_asked_again` and `a_tool_changed_while_it_is_asked_about_is_not_pinned` (a held tool with nothing to show is refused before any question, by `decide`, whose denial was already the harness's: `a_held_tool_stays_held_while_it_is_registered` checks its words; in `ask` it is refused only if the table lost the definition between the two).
  - Breaks: `a-plans-stale-hold-refuses-a-tool-approved-since`, `the-harnesss-refusal-is-put-as-the-persons`.
- **Low: `url_problem` took hosts a WHATWG reader turns into another address, and plain `http` to any host.** A host is now one of three forms:
  - an IPv4 address of four decimal parts with no leading zero;
  - an IPv6 address in brackets;
  - a name of letters, digits and `-` in labels joined by dots.

  What is refused, and when `http` is allowed:
  - `%` is refused, so `%67ood.example` and `%31%32%37.0.0.1` are not percent-decoded into another host.
  - A host whose last label is a number and that is not four decimal parts is refused, as WHATWG reads it as an IPv4 address: `2130706433`, `0x7f.1`, `0xa.0x1`, `127.1`, `010.0.0.1`.
  - A port must be a number.
  - Plain `http` is taken only to `localhost`, `127.0.0.0/8` or `[::1]`.

  So a private address is only ever the literal the trust question shows. The test was folded in from the reviewer's scratch test, each form now refused: `cineris-config mcp::tests::a_url_read_more_than_one_way_refuses_the_server`, which also keeps `cafe.de`, `0x7f.example`, `https://10.0.0.1:8443` and loopback `http`. Breaks: `a-host-ending-in-a-number-is-taken`, `a-percent-in-a-host-is-taken`, `plain-http-to-any-host-is-taken`.
- **Low: a tool approved in the session, listed again against an older reading of the stores, was registered held and refused.** `HeldTools::judged` now says how it took each tool, and `register_given` registers from that, so a tool approved since the stores were read is not held in the registry either. Test: `given::tests::a_tool_approved_in_the_session_is_not_held_again_by_an_older_reading`. Break: `a-tool-approved-in-the-session-is-registered-held`.
- **Dropping a pin, for signed approvals' rebase:** every pin this part drops goes through the adapter, at one call site each.
  - A project's pins are dropped by `TrustStore::drop_pins` in `Stores::commit`'s `UnpinProjects` arm, its one call in this part.
  - The user's pins are dropped by `PinStore::unpin` in its `UnpinUsers` arm.
  - When `drop_pins` gives way to one signed change at the listed hash, that arm is the change; `Approving` does not depend on it.
  - The `drop_pins` calls in `Core::trust_project_dropping` and in the trust question's kept answer are step 28's fixes C's, for removed extensions and hooks.

## Left open, and decided differently

- **One question, not two.** The brief had the held question's yes go on "to the ordinary permission decision (which asks by default)"; the review of the design made it "approve this definition and run this call once". So the yes answers the engine's question too, its reasons shown in the same request, and a call the engine allows outright still asks the held question. A rule's refusal stands without the question (asking a person to approve a tool whose call is refused anyway would be a question with no use).
- **No `write` in this step** (the review of the design, point 5): a server's pin leaves out `Launch::Local::write`, which the shared interface still has, and the trust question says a confined server writes only a temporary folder of its own. The configuration's part keeps the field, always `false`; the hash and the question read it nowhere (`..`).
- **A yes the store cannot keep** runs nothing, and the tool stays held: its next call is asked again. (Until the rebase onto part 2's fix it ran the call once. `tool_call`'s run now refuses a tool the registry holds, and a hold lifted with no pin behind it would let a later call run unasked once the session's table had nothing of the tool to show; a store with no state directory has no servers to approve either.) Test: `mcp_held::a_yes_the_store_cannot_keep_runs_nothing_and_is_asked_again`; break `a-yes-not-kept-runs-the-call`.
- **A supervisor** is never put a held tool's question (`ask_people`); no test of its own shows it, as no grant can be given on the wire today; the replaced arguments' tests hold the same seam.
- **The method to drop one project pin** is settled: step 28's fixes C put `TrustStore::drop_pins` on `main`, and the adapter's `Change::UnpinProjects(defs)` commits through it, each pin only while at the hash given (`stores::tests`). Nothing here calls it yet; the commands' part's `remove` of a project's server or tool does. Rebased onto them, `permissions trust` takes the removed items' approvals away as before, now with the `Approving` form (`Core::trust_project_dropping(project, &Approving, removed)`), and the trust question lists the removed items and the servers together.
- **Tier 2's cost:** the part's integration tests that start a world or a session are `cineris-core::it mcp_held`'s 12. Those that shared a set-up were folded where each still proves its rule: no rule and no level is one session, an allow rule at `unrestricted`; the untrusted project's file is one test, its pin compared and one session beside it, whose rule's denial only a server that stood reaches; the held-while-registered test runs at `supervised` alone. That is three sessions and a test fewer. On the reference machine the 12 take 0.18 to 0.20 s summed, run alone (three runs), and 0.33 s in the dependents' run; they were 0.52 s in that run before the folds.
- **Untested on Windows:** nothing here is Windows-only; every test runs on both systems in CI.
