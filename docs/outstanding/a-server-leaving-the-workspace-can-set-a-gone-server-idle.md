A server that leaves the workspace is set idle and started again apart whatever its phase was, a gone one too.

- Area: cineris-core
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **A server leaving the workspace can set a gone server idle.** `Server::leave` (`crates/cineris-core/src/mcp/lifecycle.rs`) sets a server that leaves the workspace (`Leaving::LeavesTheWorkspace`) to `Idle` and starts it again in a folder of its own, whatever its phase was, so a server already gone (the session's close set it so, or it left for another reason) would be started again. Nothing is known to reach it: the close and a look do not run together, and a look passes on no gone server. Found by the pre-push review of the review 30 fixes' first part ([parts/pr1-process.md](../steps/review-30-fixes/parts/pr1-process.md)). To settle: `leave` keeps a gone server gone, with a test that drives a look after the close or after an earlier leaving through the core's rig. | Step 32 (the hardening pass), as the MCP client's other corners | Before the first release |
