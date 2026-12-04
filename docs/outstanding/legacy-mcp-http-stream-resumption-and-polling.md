A legacy remote MCP server's stream that drops is not resumed with `Last-Event-ID`, and `2025-11-25`'s polling is not done: a response that would only come after a reconnection fails its request.

- Area: cineris-mcp
- Owner: the maintainers

| Item | Who | When |
|---|---|---|
| **Legacy Streamable HTTP without resumption or polling.** Since step 30 a legacy server's GET stream is opened again from fresh a second after it drops, and a request whose response stream ends before its answer fails, saying so ([13-mcp.md](../architecture/13-mcp.md), "Remote servers"). The revisions `2025-03-26` to `2025-11-25` let a server number its events and a client resume a stream from the last it saw (`Last-Event-ID`), and `2025-11-25` lets a server close a request's stream at any time after a priming event and expect the client to poll for the rest. A server that relies on that answers no request of this client's whose stream it closes early. To settle: keep each stream's last event id, resume by GET with it, honour `retry`, and treat a priming event (an id with empty data) as the sign to poll; a call resumed this way is not a call sent again, so the rule of [answered.md](../steps/30/answered.md), point 3.7, still holds. | The maintainers (step 30's answer of 2026-11-27, point 1) | When a legacy server met in use depends on it, or when the legacy era's share of servers makes it worth the code |
