A session id a remote MCP server gives on its 400 to `server/discover` is kept, and sent with `initialize`, which should carry none.

- Area: cineris-mcp
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **A session id given on the 400 to `server/discover` is kept** (`cineris-mcp`'s HTTP transport, `note_session`, which runs while the era is not known yet; the review of step 30, a lower-confidence note). A legacy server that answers the modern probe with a 400 and an `Mcp-Session-Id` has that id sent with `initialize`, which the specification sends with no session. A server that refuses such an `initialize` fails its start. To settle: keep a session id only once the era is known to be legacy, from `initialize`'s own response, with a test of the fake HTTP server giving an id on its 400. | Step 32 | Before the first release |
