A local MCP server is given no write root but a temporary folder of its own, so a server whose work is to change files (a file-system or a refactoring server) cannot do it where the sandbox confines it.

- Area: cineris-core
- Owner: the maintainers (a later step)

| Item | Who | When |
|---|---|---|
| **Why it was left out of step 30.** A command the shell tool runs is short-lived: the protected paths (06-permissions-and-sandbox, "Protected paths") are looked at before and after it, and a level lowered during a session applies to the next command. A server lives for the session, so neither holds: nothing looks at what it wrote after each of its calls, Landlock cannot take `.git/hooks` out of a workspace it may write, and a level lowered to `read-only` leaves a running server writing. The review of step 30's design found it, and the maintainers settled no `write` in this step ([steps/30/answered.md](../steps/30/answered.md), point 5). Where nothing confines a server (Windows in the first release, the sandbox off), it writes what the user's rights let it, as it always could. **What would close it:** a `write = true` key (never at `read-only`) whose server is confined with the workspace as a write root; the protected paths looked at after each of its calls and at each turn's start, a change to one reported and the server stopped; and the server stopped, or started again without the root, when a change of level narrows what it may do. | The maintainers, a later step | When a file-system server is wanted where the sandbox confines it |
