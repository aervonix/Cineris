A remote MCP server cannot be reached through a proxy: the client uses none, since a proxy would resolve the server's name after the address checks and out of their sight.

- Area: cineris-mcp
- Owner: a later step

| Item | Who | When |
|---|---|---|
| **No proxy for remote MCP servers.** Since step 30 a remote server's URL is resolved by the harness, every address checked (no link-local, metadata, multicast or unspecified address; loopback only by name; private addresses only for the user's own entry or a project's literal one) and the connection pinned to them ([13-mcp.md](../architecture/13-mcp.md), "Remote servers"). A proxy, from the environment or the system's settings, would look the name up itself, so the client reads neither, as the fetch client does not. A user behind a proxy that is the only way out cannot reach a remote server. To settle: a proxy the user configures, with the checks kept (the name resolved and checked by the harness, and the proxy asked to `CONNECT` to the checked address, never to the name), and a test that the proxy is never asked for a refused address ([steps/30/answered.md](../steps/30/answered.md), point 3.8). | A later step, as the maintainers decided on 2026-11-27 | When a user needs a remote server behind a proxy |
