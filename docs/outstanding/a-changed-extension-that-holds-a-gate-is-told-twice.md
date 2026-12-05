A user's extension changed by hand that holds a gate is told about twice as a session finds it: once as not loaded, once as holding its gate.

- Area: cineris-core
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **Two notices for one held extension.** In a build with the script engine, a user's extension whose files changed since the person approved them, and which has a `tool.before` or `prompt.submit` hook, gives two notices when the session finds it. The first is the not-loaded notice (`ext::found::pipeline`, `not_loaded`), which says its files are not the ones approved and that it is held until reviewed. The second is the gate's notice (`script_hooks`, `way_out`), which says its gate fails every call. Since step 29's fourth pull request both name the way back, `/extensions` in the application or `cineris ext add <folder>` at a terminal ([../steps/29/parts/hand-edits.md](../steps/29/parts/hand-edits.md)). A build without the engine already gives one notice that says both (`ext::found::without_engine`). Step 28 built it as two, and step 29 left it so rather than change step 28's pipeline (the maintainers' call). **To do:** when an extension holds a gate, fold its not-loaded notice into the gate's, as the build without the engine does, and test that a session tells it once. | Step 32, with its work on the notices | Before the first release |
