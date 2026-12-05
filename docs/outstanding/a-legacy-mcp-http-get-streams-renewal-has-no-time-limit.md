A legacy remote MCP server's GET task renews its session with no time limit of its own, holding the task and the renewal lock while the server does not answer.

- Area: cineris-mcp
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **The legacy GET task's `renew` has no time limit of its own** (`crates/cineris-mcp/src/http/transport.rs`, about line 626; the review of step 30, a lower-confidence note). When a `2025-03-26` to `2025-11-25` server ends its session, the GET task begins a new one with `initialize`; a server that never answers it holds the GET task and the `renewing` lock for the connection's life. The client's own requests stay bounded, each by its own limit, so nothing of the session stalls, but the server's messages stop coming. To settle: hold `renew` to the start's limit, and on its end treat the connection as broken. | Step 32 | Before the first release |
