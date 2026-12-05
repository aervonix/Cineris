# The fourth small fixes: the built-in tools' schemas as JSON text

The built-in tools built their argument schemas with `serde_json::json!`, which writes code of its own for every key and value of each schema: from about 2.5 to 10 KiB of the shipped binary per tool. Each now reads a JSON literal with the reader the binary has already, as step 29's `propose` tool does on its own branch.

## What was built

- **Ten tools read their schema from text:** `remember`, `search`, `edit`, `plan`, `list`, `write`, `read`, `outline`, `tool_search` and `tool_call`. Each has a `const` of JSON text beside it, read by `cineris_tools::contract::schema_from_text` when the tool is made. Nothing about any tool's behaviour changed.
- **What the model is sent did not change by a byte.** A tool's definition is in every request, inside the prefix a provider caches. Before the change, each schema was captured from `main`'s `json!` code as `serde_json` writes it, into `crates/cineris-tools/fixtures/schemas/<tool>.json`. Two tests hold the text to the captures:
  - each tool's own unit test (`<module>::tests::the_schema_is_the_one_captured`; `registry::tests::the_search_schema_is_the_one_captured` and `the_call_schema_is_the_one_captured`) checks the value read against the capture, and its `serde_json` bytes against the capture's bytes;
  - `cineris-agent`'s `schemas::each_request_body_carries_the_schemas_json_built_byte_for_byte` declares each real tool through the Anthropic builder and the OpenAI-style builder (DeepSeek's), with the schema sent whole, and finds `"input_schema":<capture>` and `"parameters":<capture>` in the bodies. The builders write a schema with a writer of their own, in the order the value holds its keys. That test was run at the commit that added it, before the tools changed, and passed there: the captures are `main`'s bytes.
- **Key order.** `serde_json`'s `preserve_order` feature is not on anywhere in the workspace, so an object's keys are held, and written, sorted. A byte comparison would still catch a change of order if the feature were ever turned on.
- **Limits named only in the schema.** `search`'s most lines of context (5) and most matches (2000), `list`'s most entries (5000), `edit`'s most edits (100) and largest `count` (10,000), `outline`'s depth (8) and `tool_search`'s most tools (25) were constants used by the schema and nothing else: the check of a call's arguments against the schema is what keeps to them. They are now written in the text alone, and the text's comment says so. `plan`'s limits are used elsewhere too and stay constants.
- **Breaks:** one for each tool, a word of its text changed (`mutations/small-fixes-4-schemas.breaks`). All ten were caught by the tool's test.

## Measured

`cargo xtask size --target x86_64-unknown-linux-musl --breakdown`, `dist` profile, on the reference machine, before and after the change:

| | Before | After | Change |
|---|---|---|---|
| The binary | 19,852,608 | 19,799,360 | −53,248 (−52.0 KiB) |
| `cineris_tools` by its symbols | 639,417 | 587,002 | −52,415 |

The constructors, from the symbols of the unstripped build:

| Symbol | Before | After |
|---|---|---|
| `RememberTool::new` | 10,133 | 153 |
| `SearchTool::new` | 8,437 | 87 |
| `EditTool::new` | 7,067 | 149 |
| `PlanTool::new` | 6,974 | 129 |
| `ListTool::new` | 4,980 | 79 |
| `WriteTool::new` | 2,964 | 149 |
| `ToolCall::new` | 2,673 | 162 |
| `Toolbox::read_only` (`read`, `outline` and `tool_search` made inline) | 11,772 | 1,578 |
| `schema_from_text` | | 99 |

Windows was not measured here.

## Left as it is

- **`shell`'s schema** (in `shell::described`, 6,169 bytes with the description's `format!`) is not a constant: the working directory's default, the time limit's maximum and its description come from the configuration. It could be read from text with those three filled in afterwards; that is not done here.
- **No other constant schema of that size was found** in the shipped crates. The other `json!` in `cineris-tools` builds payloads of results, or is in tests; `cineris-tui`'s `app/tools.rs` uses `json!` in its tests only. The JSON Schemas of `cineris-config` are built from the declared keys, those of `cineris-protocol` only with its `schema` feature, and extensions' and MCP servers' tools bring their own.
