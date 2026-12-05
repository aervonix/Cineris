A session's record of the held MCP tools a person said yes to keeps a tool approved for the rest of the session, whatever the stores say later.

- Area: cineris-core
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **`HeldTools::approved` outlives a pin** (`crates/cineris-core/src/mcp/held.rs`, the session's record of its yeses; the review of step 30, a lower-confidence note). A tool approved at a hash stays approved at that hash for the rest of the session, against the stores read afresh at each look, so an approval taken away mid-session while its server keeps running is not seen until the next session. Nothing reaches it today: no command takes away a single tool's pin, and `cineris mcp remove` removes the server too, which stops it. To settle before such a command exists: judge each tool against the stores at each look, the session's record only standing for a yes the stores cannot hold yet, with a test that unpins one tool of a running server. | Step 32 | Before a command takes one tool's pin away |
