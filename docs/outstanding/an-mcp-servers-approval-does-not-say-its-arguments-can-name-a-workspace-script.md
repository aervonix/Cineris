Neither the trust question nor `cineris mcp approve` tells the person that a server's arguments can name a script in the workspace that the model can write, as design note 3.1 of step 30 says the approval does.

- Area: cineris-core
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **The arguments residual is never told** (the review of step 30, a lower-confidence note). Design note 3.1 ([steps/30/answered.md](../steps/30/answered.md)) leaves a residual, as for hook commands: a server's arguments can name a script in the workspace (`node server.js`), which the model can write; where the sandbox enforces, the server is confined, and on Windows in the first release it is not. It says "the approval says so, as the hook question does". Neither the trust question (`crates/cineris-core/src/mcp/trust.rs`, `detail`) nor `approve`'s first question says it, and the hook question does not either. To settle: say it in the trust question and `approve`'s first question when an argument is a relative path or names a path inside the workspace, and in the hook question likewise, or amend the note. | Step 32 | Before the first release |
