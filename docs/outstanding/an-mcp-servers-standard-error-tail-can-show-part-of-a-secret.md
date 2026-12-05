The last 8 KiB of a local MCP server's standard error is masked as a window, so a secret cut at the window's start shows its end unmasked.

- Area: cineris-mcp
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **The standard error's tail can show part of a secret** (`crates/cineris-mcp/src/process.rs`, `stderr_tail`; the review of step 30, a lower-confidence note). A local server's standard error is drained always and its last 8 KiB kept, masked by the session's secret filter. A secret that the window's start cuts in two no longer matches the filter, so its end is shown unmasked. Only the person sees the tail (`cineris mcp inspect` and `approve`), never the model or a client. To settle: mask before the window is cut (keep a margin of the longest secret's length before it, and drop that margin after masking), or drop the first line of the window, with a test whose secret straddles the 8 KiB mark. | Step 32 | Before the first release |
