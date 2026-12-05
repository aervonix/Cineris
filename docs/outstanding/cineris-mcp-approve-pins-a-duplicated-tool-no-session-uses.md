`cineris mcp approve` shows and pins the later of two tools a server lists under one name, where a session admits the first.

- Area: cineris-core
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **`Core::probe` and duplicate names** (`crates/cineris-core/src/mcp/manage.rs`, about line 690; the review of step 30, a lower-confidence note). `probe` filters the listed tools by name against the admitted ones, so a server that lists two tools of one name has both shown and both pinned, the later replacing the earlier, while a session admits the first and then holds it as changed. This is conservative (the tool is held, not run), but `approve` shows and pins a definition no session uses. To settle: have `probe` keep the tool a session admits (`admit_all`'s choice), with a test of a fake server listing one name twice. | Step 32 | Before the first release |
