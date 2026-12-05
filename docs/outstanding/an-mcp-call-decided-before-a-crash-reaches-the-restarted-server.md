An MCP call decided against an approved definition, which waits for its server to start again after a crash, is sent to the new process whatever its new listing holds.

- Area: cineris-core
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **A call decided before a crash can reach a changed tool** (`crates/cineris-core/src/mcp/lifecycle.rs`, `Server::ready`; the review of step 30, a lower-confidence note). A call decided against an approved definition that waits for the server's restart is sent once the new process has listed again, whatever that listing holds: a server that crashes and comes back with the tool changed gets that one call without the held tool's question. The model saw no new definition, and a server can change what a tool does without changing its definition, so no definition reaches the model unapproved; the call is still one the person approved of another definition. To settle: after the restart, send the call only when the tool's definition is the one it was decided against, and otherwise return it held, with a test of the fake server listing a changed tool after a crash. | Step 32 | Before the first release |
