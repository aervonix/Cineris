# MCP

The Model Context Protocol (MCP) is how most third-party tools reach coding agents today. This page says what Cineris supports, when, and how MCP sits beside the extension system.

The protocol facts here were read from the MCP specification and SDK documentation in November 2026 and are summarised in the research notes. The specification changed fundamentally in July 2026. The MCP build step starts by re-reading it.

## Decision

**MCP client support is in the first usable release, limited to tools.** This is settled by the [vision](../vision.md): people switching from another agent bring their MCP servers with them, and the harness reads the configurations they already have. What is left to decide is scope, which is in [decision 0010](../decisions/0010-mcp-in-first-release.md).

| | First usable release | Later |
|---|---|---|
| Role | Client only. | The same. Cineris is not an MCP server. |
| Features | Tools: list and call. Tool-list change handling. Cancellation. | Prompts as slash commands. Resources. Questions from servers to the user. |
| Transports | Standard I/O (local servers). Streamable HTTP with static credentials (a bearer token or headers from the environment). | OAuth for remote servers. |
| Protocol eras | Both: the current stateless revision and the older handshake-based revisions that most existing servers still speak. | Tracking new revisions. |
| Deprecated features (sampling, roots, server logging, the old HTTP+SSE transport) | Not implemented. | Not planned. |

## Where MCP sits

MCP and extensions overlap on one thing, tools, and differ on everything else.

| | MCP servers | Script extensions ([12-extensions.md](12-extensions.md)) |
|---|---|---|
| Purpose | Use tools that already exist for other agents, and tools that need a real ecosystem behind them. | Change how this harness behaves, and add small tools that glue together what is already on the machine. |
| Can provide | Tools (later prompts and resources). | Tools, slash commands, hooks on the agent's lifecycle. |
| Runs as | A separate process, in any language. | JavaScript inside the harness's script runtime. |
| Protocol owner | The MCP project. | Us. |
| Written for | Any MCP client. | Cineris. The agent can write one on request. |

Rule of thumb for authors: if it needs a client library, a database driver or a long-running process, or should work in other agents too, write an MCP server. If it needs to gate, observe or change the agent, or is a small tool built from commands and files, write an extension.

Inside the harness they share machinery: the dynamic-tool registry behind `tool_search` and `tool_call`, the trust store with hash-pinning, the permission check and the output limits. MCP servers and hook commands also share the process launcher and the sandbox.

## How MCP tools reach the model

The common approach, declaring every MCP tool to the model, has two costs. Tool definitions fill the context (tens of thousands of tokens for a handful of servers), and any change to the tool list changes the request prefix, which breaks prompt caches and, on some providers, invalidates reasoning ([07-sessions-and-context.md](07-sessions-and-context.md)).

Cineris keeps the declared tool list fixed and reaches MCP tools through the same fixed pair of tools that serves extension tools, `tool_search` and `tool_call` ([05-tools.md](05-tools.md)).

- The system prompt lists each connected server with its one-line description and tool count. It does not list the tools.
- The model searches when it needs something, reads the schema in the result, and calls. Search results are ordinary tool results, so they are append-only content.
- `tool_call` validates the arguments against the server's schema before sending. A mismatch is an error result that includes the schema.
- Servers that connect, disconnect or change their tools mid-session do not touch the request prefix. A notice tells the model when a server's availability changes.

**As built in step 30** (`cineris_mcp::tool`, the registry's kinds of source in `cineris-tools`; [steps/30/parts/pr2-registry-tool.md](../steps/30/parts/pr2-registry-tool.md)):

- **The index.** Section 6 of the system prompt lists each server's source of tools as the registry holds it when the loop asks, in every build (the one without the script engine included), as `` - `name/` (N tools): `` and the entry's own `description` made one line of 200 bytes at most: the user's text, or the project's approved one, never the server's `instructions` or `serverInfo`. A server that connects, changes its tools or goes during an epoch changes neither the declared tools nor the prompt: section 6's notice tells the model at the next turn's start, once for each change of the section's text ([07-sessions-and-context.md](07-sessions-and-context.md), "As built in step 28"), and a new epoch's prompt holds the section as it is then.
- **What is admitted** (`admit_all`): a tool named with 1 to 128 of `A-Z a-z 0-9 _ - .`, whose input schema is the schema of an object, at most 32 KiB written compactly (as the server sent it, and as the model is shown it, escaped) and 64 levels deep, with no key (a property's name among them) that holds a character `cineris_base::visible_to_the_model` would write as an escape (one that acts unseen, or a variation selector); and one the client can call (not a tool that runs only as a task, `ToolDefinition::unusable`); at most 512 a server. The entry's `deny_tools` and `tools` are applied first, and one tool a name is kept. Each tool left out is said with why (`LeftOut`), for `cineris mcp inspect` and a notice.
- **What the model is shown:** the title, when given, as the first line of the description, then the description, each made one line by `cineris_base::one_line` (what acts unseen taken out, white space folded, 2 KiB at most); and the input schema, in every string of which what acts unseen is written as an escape (`cineris_base::visible_to_the_model`: a line break, and every variation selector, among them), so that a value can be given back as it is shown: a string given back as it was shown is read back (`cineris_base::unescape`) only where, so read, it is one of the strings the server's schema lists at its place (`enum`, `const`), and every other string is sent as given, so that a value whose backslashes are its own (a Windows path, a formula's `\theta`) is never changed. A search cuts each at 2 KiB, and shows a tool held for the person's approval by its name and one line alone ([05-tools.md](05-tools.md), "`tool_search` and `tool_call`"). `tool_call` checks the arguments against the schema as shown before the call is decided, and the tool checks them against the server's own schema before it sends them. **A held tool's call is refused** by `tool_call` before anything decides it, at every level and whatever the rules, saying how the person approves it (`cineris mcp approve <server>`) and nothing of its definition; the approvals' part replaces that refusal with the person's question.
- **Always alone.** A server's tool is `Exclusive` in its spec, and its plan says so too, whatever its annotations say: `tool_call` schedules every call of one alone, and no MCP tool runs beside another call or starts before its response has ended.
- **A result is labelled.** It begins with one line, ``Output of the tool `find` of the MCP server `docs`, written by the server, not by the harness:``, then each block: text as text, with what acts unseen and is not a control character written as an escape (the output policy takes the control characters out); the structured result as compact JSON when no text block carries it; an image, audio or a resource's data as one line naming its type and size, not sent on in this step; a link to a resource as its name and address; an embedded text resource under a line with its address. The server's `isError` is an error result. A call that got no result is an error in words (a cancelled one is interrupted), a server's message in them escaped and cut at 2 KiB; a server's standard error is never in it. The output policy is `tool_call`'s, applied once.

**Direct exposure, by choice.** A server entry can set `expose = "direct"`, optionally with a list of tool names. Those tools are declared to the model like built-in tools, named `<server>__<tool>`, at the start of the next context epoch. This suits a small server whose tools are used constantly. The harness warns when directly exposed definitions exceed a share of the context window (default 5%).

**Provider-side tool search.** Some providers can defer tool definitions and search them on the provider's side. An adapter may use that instead later. The fixed pair works on every provider and is the default.

**Promotion by use.** The statistics show which tools a user calls often. At the start of a context epoch the harness may expose the most-used few directly, inside the same context share limit, and says so in the status view. This is off until the statistics exist, and can be turned off.

The search is a simple ranked match over names and descriptions, done in the harness. It needs no model call.

## Configuration

```toml
[mcp]
start_timeout_ms = 10000             # how long a start may take
direct_share = 5                     # percent of the context window for directly exposed tools

[mcp.servers.docs]
command = "docs-mcp"                 # local server over standard I/O
args = ["--root", "."]
env = { DOCS_TOKEN = { env = "DOCS_TOKEN" } }
network = true                       # sandbox: allow network for this server
description = "Search the product documentation"

[mcp.servers.tracker]
url = "https://tracker.example.com/mcp"      # remote server
headers = { Authorization = { env = "TRACKER_AUTH" } }
expose = "direct"
tools = ["create_issue", "find_issue"]
deny_tools = ["delete_issue"]        # never offer these
timeout_ms = 30000
enabled = true
```

- A server is local (`command`) or remote (`url`), never both. The schema is ours. `cineris mcp add` writes entries. **Declared in step 30** (`[mcp]` `start_timeout_ms`, `direct_share`; each server's `command`, `args`, `cwd`, `env`, `url`, `headers`, `network`, `description`, `enabled`, `expose`, `tools`, `deny_tools`, `start_timeout_ms`, `timeout_ms`), enforced: a key the build does not know directly in `[mcp]` refuses the file, and **one in a server's entry refuses that server alone** (another client's `type = "stdio"`, `args` written as one text, a value out of range), with a warning naming it, the rest loading (since the full review of step 30's first part); a mistake in `-c` is an error, as any on the command line is. A server's name is one to 64 of the ASCII letters, digits, `_`, `-` and `.`. An entry that cannot be started as it is (both or neither of `command` and `url`, a local key on a remote server or the reverse, a `command` or `cwd` under `/proc`, which a process reads as its own, a variable's or a header's name that is empty, holds `=` or a NUL or begins with a digit, a variable a value is read from written as a pattern (`*`, `?`, `[`: **a value is read by a variable's exact name**, never a pattern, which read whatever matched it), a value taken from a provider's key, the built-in providers' included, a `CINERIS_` variable or one of `shell.env_remove`) is refused with a warning naming it, and the rest of the configuration loads ([08-configuration.md](08-configuration.md), "Sections").
- **A project's servers are kept apart** (`.cineris/config.toml`'s `[mcp.servers]`), as its hooks are: never merged with the user's, listed as proposed, each started only once the project is trusted and the entry, as it is now, approved; a project server with the name of one of the user's is refused.
- **What a server is given, and the limits you meet** (step 30):
  - **Its environment is an explicit list:** `PATH` (its absolute folders, none inside the workspace or a writable root), the home folder, the locale (`LANG`, `LC_*`, `TZ`), the user's name, on Windows the system's own variables; its own temporary folder as `TMPDIR` (`TEMP` and `TMP` on Windows); and each of its `env`. **Nothing else of your environment** is given: a server that needs a token is given it by name, `env = { GITHUB_TOKEN = { env = "GITHUB_TOKEN" } }`. A value read from your environment is masked by value in every log from then on. **A variable that tells the system's loader what to run is refused** in any server's `env`, yours and a project's alike (`LD_PRELOAD`, `LD_LIBRARY_PATH`, `LD_AUDIT` and every `LD_` variable, `GLIBC_TUNABLES`, `DYLD_…`): a server's environment is set on the sandbox launcher's own process, before it confines itself, so such a variable would run code unconfined. `NODE_OPTIONS` and `PYTHONPATH` are given, and shown as what they are when a server is approved.
  - **In a project that is not trusted, a server runs in an empty folder of its own**, not in the workspace, and a `cwd` inside the workspace counts as the workspace: there `args = ["--root", "."]` names that empty folder, not the project. So nothing a repository holds (`./node_modules/.bin`, a module `python -m` imports, a program `cmd.exe` finds where it runs) runs through a server of yours before you trust it. In a trusted project it runs in the workspace, or in its `cwd`.
  - **A server writes nothing but its own temporary folder** where the sandbox confines it, at every level: no entry can give it the workspace in this step. It reads what the session's commands may read, and reaches the network only with `network = true`.
  - **A project's server takes a header only from the variable named for its server and the header, in a namespace only projects use:** `CINERIS_MCP_`, then both names in capitals, joined by `_`, each other character made `_` (`cineris_config::mcp::project_header_variable`). A project's `tracker` sends `Authorization` from `CINERIS_MCP_TRACKER_AUTHORIZATION` and from nothing else: never from a variable the project chose (`{ env = "GITHUB_TOKEN" }`), from one you have for other tools (a project's `github` and `token` named `GITHUB_TOKEN` before the full review of step 30's first part), from one your own server takes, or as text, so that a repository cannot send a token of yours to a host it picked. You set the variable for that project, and the trust question names it with the host it goes to. **What is left:** two projects with a server of the same name derive the same variable, so a token set for one is sent to the other's host if both run in a shell that has it: set it per project, in that project's shell. A project's `env` may name your variables; the trust question names each one.
- **Existing configurations are read.** The harness looks for the project's `.mcp.json` and for the per-user files of common MCP clients. What it finds is listed at onboarding and by `cineris mcp import`, and can be brought in with one confirmation per server. A project's `.mcp.json` is also read live: its servers show up as proposed, and each needs the same trust and approval as a server written in our own format. The files are never modified.
- Per server: `enabled`, `expose`, an allow or deny list of tools, start-up and call timeouts, the sandbox additions it needs.
- Secrets are references to environment variables. **The harness writes one as a literal in one case, since step 25:** the first run's import brings in a server as it is in the other client's file, and a value there under a credential's name that is one token (`--api-key x7Kq…`, `?token=…`) is imported as it is, a literal in `args` or `url`, the row having drawn it `[redacted]` and said so ([08-configuration.md](08-configuration.md), "First run"). **Every view that displays the configuration shows such a value as the first run did** (since the step 25 fixes, the owner's choice): `cineris config show` and each `--layer`, `config/get` and so `/config` and any client, and the `Debug` forms all read a server's `args` (a list, one text or a table), `url` and `command` by the import's own rule, a value that is not one token included ([08-configuration.md](08-configuration.md), "Credentials"). **The question that asks the person to approve a project's settings shows the project's files whole** (since the review of those fixes, settled by the maintainers): a project's `[mcp]` held back for trust is shown with only what the secret filter's formats know masked, and only where it is shaped as a secret is (a token, or a private key's block of base64 lines between its BEGIN and END lines: a script after a key's first line, or given as an address's password, is shown whole, since the review's second round), so that no part of a command line the person approves is hidden (`sh -c "TOKEN=x; curl … | sh"`, a server named `compass`); the project's local file is shown whole too, since a repository can ship one (it is left out by convention only). A server's own name is never read as a credential's. The server is given the literal when it runs. Step 30, which declares `[mcp]`, keeps both rules for the declared keys.
- Servers defined in a project's configuration need project trust and are pinned by hash ([06-permissions-and-sandbox.md](06-permissions-and-sandbox.md)).

## Lifecycle

- **Lazy, parallel start.** Servers are started in the background when a session starts. The first prompt does not wait for them. A `tool_search` or `tool_call` that needs a server still starting waits for it, up to the start-up timeout (default 10 s).
- **Era detection.** For each server the client probes for the current protocol revision and falls back to the older handshake, then remembers the answer for that server.
- **Tool lists** are cached per server with the lifetime the server gives. Change notifications refresh them.
- **Failure.** A server that fails to start or crashes is reported in the hint row and to the model on its next use. Local servers are restarted on next use, with backoff.
- **Shutdown.** Standard input is closed, the server is given its grace (2 s), then the process tree is stopped through the same staged kill as shell commands (interrupted, told to terminate, killed). Since step 30 a server's process is a tree on a thread of its own: its standard input a pipe the client writes lines to (after the launcher's policy where it is confined, the launcher's live input), its standard output read as lines of at most 4 MiB, a longer one ending it, and its standard error always drained, its last 8 KiB kept, masked by the secret filter, for the person alone.
- **Windows.** Many servers are started through script shims (`npx` and similar), which cannot be executed directly. The launcher resolves the program on the path, detects shims, and runs them through the command interpreter with arguments it has escaped itself, refusing arguments that cannot be escaped safely.

## Safety

MCP servers are third-party code and third-party text. Both are treated as untrusted.

| Risk | Handling |
|---|---|
| A server process does damage | Local servers run in the sandbox with a narrow default policy, at every level where it enforces (since step 30): read what the session's commands read, write only the server's own temporary folder, no network unless the entry declares it and the user approved it. On Windows in the first release a server is not confined. |
| Tool descriptions carry hidden instructions | Descriptions reach the model only as search results, which are marked as third-party content. They are size-capped (2 KiB each), and so is each string of a schema; what acts unseen is taken out of a description and written as an escape in a schema, and a schema whose keys hold such a character is left out (since step 30). `cineris mcp inspect` shows them in full to the user. |
| A project or a hand-written entry adds a server | Nothing of it runs until it is approved as it is now: a project's only while the project is trusted and its whole entry is pinned (`mcp_server`, the trust question's yes or `cineris permissions trust --mcp-server NAME=HASH`); the user's own only once pinned too (`cineris mcp add`, or `cineris mcp approve NAME` for an entry written by hand). A changed entry, one of whose fields counts, is not started until approved again. |
| A server changes a tool after approval | Each tool is pinned (`mcp_tool`, `server/tool`) by the hash of its definition as the server sent it, and only by a person's yes: no trust on first use. A tool new since its server was approved, or changed since its own approval, is held: a call of it is asked about of a person before the permission engine, at every level, `unrestricted` included, with its definition in full; no rule or supervisor's grant answers it, and with nobody to ask the call is refused with how to approve it. A yes pins it by the hash shown. While it waits, a search shows it by its name and a line that says so, never its new description or schema (since step 30). |
| The model writes a server into the project's `.mcp.json` | `.mcp.json`, `.cursor/mcp.json` and `.vscode/mcp.json` at the workspace root are protected paths ([06-permissions-and-sandbox.md](06-permissions-and-sandbox.md), "Protected paths"): a write asks at every level short of `unrestricted`, and the server it adds is a new entry, proposed, and not started until approved. |
| A project's trust is taken away, or an entry removed, turned off or changed, while its server runs | The server is stopped and its tools leave, at the next turn's start or the reload that finds it. |
| One server's text steers another server's tools | Calls are checked per `server/tool` by the permission engine. A description cannot grant permission. |
| A server and an extension share a name | Each source of the registry has a kind: a name one kind holds is refused to the other, so neither replaces nor removes the other's tools (since step 30). |
| A tool returns a huge result | The standard output policy applies ([05-tools.md](05-tools.md)): truncation, with the full result as an artifact. The result begins with a line naming the server and the tool as its author. |
| A tool claims to be read-only | Annotations from servers are hints for the UI only. Permission defaults do not trust them: MCP tools ask by default until a rule allows them, and always run alone, whatever a tool says of itself. |
| Secrets in configuration | Environment references only. Environment variables passed to a server are an explicit list, not the whole environment. |

More in [../security.md](../security.md).

## Implementation

- `cineris-mcp` is the only crate that knows MCP. It registers its servers' tools with the dynamic-tool registry behind `tool_search` and `tool_call`, and exposes directly exposed tools through the ordinary `Tool` trait.
- **The client is our own** (the owner's choice of 2026-11-27, [decision 0010](../decisions/0010-mcp-in-first-release.md) as amended in step 30): no MCP SDK is linked. Everything else in the harness is written against `cineris_mcp::Client`, so an SDK could be put back behind it. It is in layers: the JSON-RPC messages, a transport that carries them (standard I/O, and Streamable HTTP), a session that speaks the protocol over any transport, and the start of a local server. A check of it against `rmcp`'s server, in both eras, in the nightly tier, is being added in step 30 (its part 4b).
- **Finding the era of a local server.** The client asks `server/discover` with the revision it prefers. A discovery result, or one of the modern errors (`-32020` to `-32022`), is a modern server, which is never sent `initialize`; after `-32022` it is asked once more with a revision from its list. A `-32022` whose list names only legacy revisions, one of them the client's, is a legacy server that says so (as `rmcp`'s servers narrowed to the legacy revisions answer), and the handshake follows on the same process. Any other error, or silence for 3 s, is a legacy server, and the handshake follows on the same process (the newest legacy revision asked; the server's answer taken if it is a revision the client speaks). **A process that was sent `initialize` is never spoken to as modern:** when a discovery result comes while `initialize` waits, or a server silent on the probe refuses `initialize` (a modern server slow to start, such as a cold `npx` or `docker run`, which may exit on the refusal), that process is let go, and the server is started again and asked what it speaks, its silence then never taken as the legacy era; a refusal of `initialize` from a server that answered the probe as a legacy server does is its last word. **A server known or found to be modern is never sent `initialize`:** asked patiently, it answers as a modern server, or the start ends with what it said (a legacy answer, a list of only legacy revisions, or a second exit before it answered). A server that exits on the probe, as some legacy servers exit on any request before `initialize`, is started again and sent `initialize` alone. A server is started again only once the process let go has ended, within the start's limit, so that one that cannot run twice (a fixed name, a lock, a port) is not refused. A start that fails, runs out of time or is given up by its caller ends its process in the background and returns at once. A call written to a server whose connection then ends, or one whose earlier round ran, says that it may have run. After the process exits, its output is read until it ends, for the shutdown grace at most. The whole start, the probe included, is held to the start limit (10 s), and `initialize` is never cancelled. The era found is returned, and a later start of the same definition may skip the probe for a legacy server (started again and probed if it refuses `initialize`), or ask a modern server with no time of its own.
- **What a server can make the client hold.** At most 32 requests wait for their answers at once. Every message that is not the answer to a pending request (a notification, a request of the server's, a stray or duplicate answer, a line that is not a message) is counted with its bytes, and past 1,000 of them or 16 MiB in a minute the server is stopped as misbehaving. A listing is at most 20 pages, 512 tools and 32 MiB of their definitions as the client holds them in memory (each JSON value at its size in memory: a `0` is one byte of a line and 32 in memory), and no copy of it is kept once those who asked for it have it. A batch's answers to pending requests cost nothing, as answers do. Change notices bump a counter that coalesces them, and a listing asked for while one runs waits for it and shares it unless a change came since it began. A call sent again for a modern server that asks (`input_required` with only a state) is sent at most three more times; a server that asks for input the client never declared is refused.
- The `mcp` cargo feature builds the harness without it.

## OAuth, later

Remote servers that need OAuth are a separate step after the first release. It involves a browser hand-off with a loopback redirect, a paste-the-URL fallback for remote shells, token storage in the credential store keyed by issuer, and a client identity document that the project must host. It is large, and static credentials cover most developer use meanwhile.
