Some of what an MCP server writes itself reaches the model or a client without the session's secret filter.

- Area: cineris-mcp
- Owner: the maintainers

| Item | Who | When |
|---|---|---|
| **An MCP server's own text is not masked everywhere it goes.** Since step 30's fifth part, what a call returns is masked before the model has it: its text, links, resources, media types, structured result and error ([steps/30/parts/pr5-lifecycle.md](../steps/30/parts/pr5-lifecycle.md)). Three places are left: (1) a value echoed JSON-escaped in a text block (`=` written `=`, `/` written `\/`) does not match the filter's text; (2) a tool's description, title and schema strings reach the model through `tool_search` unmasked; (3) a held tool's definition, shown in the approval request, reaches an RPC client unmasked, where [steps/30/answered.md](../steps/30/answered.md), point 3.4, would put it through the filter, with the hash still taken of the raw definition. None is a blocker: 3.4 says a server that holds a credential can put it in its own words, and these are its own words. To settle: mask the decoded forms in a text block, mask what `tool_search` shows of a server's tools, and mask the shown definition, keeping its hash of the raw one. | The maintainers | Before the first release |
