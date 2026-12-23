# The dependency advisories: the JSON reader

`serde_json` 1.0.154 and `serde` 1.0.229 had three advisories and a yanked release against them. This part moves to 1.0.157 and 1.0.230, in the workspace's lockfile, `fuzz/`'s and `interop/`'s, and nothing else in the three moves. `corpus/Cargo.lock` holds the old versions still: it is test input that nothing builds.

| Advisory | What | Whether it could be reached |
|---|---|---|
| RUSTSEC-2026-0650 | Text nested past the 128 levels a reader counts overflows the stack, which ends the process | Yes, from every source below |
| RUSTSEC-2026-0649 | A `RawValue` read from a `Map` skips validation | No. `RawValue` is used in `cineris-llm` alone, and each one there is read from text |
| RUSTSEC-2026-0659 | Undefined behaviour in reading a map with `bool` keys from text | No. No map in the workspace has `bool` keys |

Neither of the last two has a guard of its own: the manifests ask for 1.0.157 or later, and the nightly's advisory check reads the lockfiles.

## How the overflow worked

With `serde_json`'s `raw_value` feature, an object whose first key is `$serde_json::private::RawValue` is read as the JSON text its value holds, by a reader of its own with 128 levels of its own. Up to 1.0.156 that text could hold another such object, and so on. `cineris-llm` turns the feature on, and Cargo unifies features, so every JSON value the shipped binary read was read this way, not only a provider's.

The text can be small. Each layer escapes the one inside it, and `\u005c` for a backslash keeps that growth to the square of the number of layers. The brackets need not be closed, since the inner text was read before anything after it was looked at. Measured with a probe of `serde_json` 1.0.154 alone, built at `opt-level = "s"` as the shipped binary is, each layer in 126 arrays:

| Stack | Where it is ours | The smallest text found that overflows it |
|---|---|---|
| 1 MiB | The main thread on Windows | 7,603 bytes |
| 2 MiB | The core's thread, the blocking pool's threads and the attached terminal's | 24,025 bytes |
| 3 MiB | An extension's runtime | 47,865 bytes |
| 8 MiB | The main thread on Linux, at the usual limit | 297,331 bytes |

Upstream's report has 127 KB for a worker thread.

## What was exposed

A test of this part ends the process on 1.0.154 through each source. "Bound" is the most text the source could give the reader. Which stack a source is read on was found by reading the code.

| Source | Who controls the text | Bound | Read on a stack of | Before trust or approval |
|---|---|---|---|---|
| A tool call's arguments, read by the loop, and again by the terminal interface | The model, and so whoever wrote what the model reads | The model's output limit | 2 MiB in the loop; the main thread's in the interface | Yes: they are read before anything is decided about the call |
| A provider's block of a kind this build does not know: its type, and the look for secrets in it | The provider | 32 MiB an event | 2 MiB | Not a question of trust |
| A provider's usage in a stream | The provider | 32 MiB an event | 2 MiB | Not a question of trust |
| The body of a provider's failed response, and the answer of its usage endpoint; a local server's answer about its loaded model | The provider, or the local server | 64 KiB of a failure's; 256 KiB of a usage answer's | 2 MiB | Not a question of trust |
| An MCP server's messages, and the text beside a structured result | The server | 4 MiB: a line on standard input and output, a body or an event over HTTP | 2 MiB; the main thread's in `cineris mcp` commands that ask a server | No: a server runs once it is approved |
| A client's line to the RPC server | The client | 32 MiB a line | 2 MiB | Not a question of trust |
| A server's line to an attached terminal | The server | 64 MiB a line | 2 MiB | Not a question of trust |
| A script's result, a host call's arguments and a tool's schema | An extension's script | 1 MiB a result; 64 KiB to 8 MiB for a host call, by its kind | 3 MiB | The script of an approved extension runs in the harness's own process. In the checks' child, which runs code nobody approved, the overflow ended the child |
| The checks' child's report | Code nobody approved, through the schema of a tool it registers (16 KiB) | 256 KiB | 2 MiB for a model's proposal; the main thread's for `cineris ext add` | **Yes.** 16 KiB of schema is not enough for 2 MiB, and is for the 1 MiB of a main thread on Windows: there a folder given to `ext add` could end the command before the person was asked |
| A project's `.mcp.json` | Whoever wrote the project | 1 MiB | 2 MiB, or the main thread's in commands that load the configuration there | **Yes:** read whenever the configuration is loaded in the project's folder, a session's start among them, **with `compat.mcp` off too**, which only leaves its servers out |
| A project's `package.json` | Whoever wrote the project | 512 KiB | 2 MiB | **Yes:** read when the first run looks for commands |
| Another program's list of MCP servers, at the first run's import | Whoever wrote that file, the user as a rule | 16 MiB | 2 MiB | The user picks the file |
| A record in the session log | Whoever wrote what the log holds | 64 MiB a line | 2 MiB | The user opens the session |

The files of the harness's own state (the statistics, the registration cache, the prompts' history, an extension's stored state) are read with the same reader. What an outside text could put into them was not tried for each.

## The tests

`cineris_testkit::nested_json` makes the texts, and checks as it does that the build has `raw_value` on, so that no test passes because the feature is missing. Each test goes through our own entry point, one reader a test, ends in the error or the result any malformed input ends in, and goes on with the session, the connection or the server after it where there is one.

| Crate | Test |
|---|---|
| `cineris-agent` | `streaming::arguments_nested_past_the_readers_limit_get_an_error_result_and_the_round_goes_on`, `assistant::tests::a_provider_block_nested_past_the_readers_limit_is_kept_with_no_type` |
| `cineris-cli` | `attach::tests::a_line_nested_past_the_readers_limit_is_passed_over` |
| `cineris-config` | `imports::a_file_of_servers_nested_past_the_readers_limit_is_not_read`, `mcp::an_mcp_json_nested_past_the_readers_limit_is_not_read` |
| `cineris-core` | `redact::tests::a_block_in_too_many_layers_of_escapes_is_taken_to_hold_a_secret` (since the session log's part) |
| `cineris-ext` | `engine::a_result_nested_past_the_readers_limit_is_the_calls_error`, `engine::a_host_calls_arguments_nested_past_the_readers_limit_are_refused`, `engine::a_schema_nested_past_the_readers_limit_refuses_the_extension`, `checks::a_report_nested_past_the_readers_limit_is_refused` |
| `cineris-knowledge` | `detect::tests::a_package_json_nested_past_the_readers_limit_offers_nothing` |
| `cineris-llm` | `anthropic::decode::` and `openai_chat::decode::a_usage_nested_past_the_readers_limit_is_an_error`, `openai_chat::classify::a_body_nested_past_the_readers_limit_is_read_by_its_status`, `openai_chat::endpoints::a_usage_answer_nested_past_the_readers_limit_is_an_error`, `openai_chat::endpoints::a_context_answer_nested_past_the_readers_limit_is_an_error` |
| `cineris-mcp` | `calls::a_line_nested_past_the_readers_limit_is_passed_over`, `tool::a_text_nested_past_the_readers_limit_is_given_beside_the_structured_result` |
| `cineris-rpc` | `wire::a_line_nested_past_the_readers_limit_is_answered_and_reading_goes_on` |
| `cineris-session` | `durability::a_record_nested_past_the_readers_limit_reads_as_it_is_written` (an error before the session log's part) |
| `cineris-tui` | `app::items::tests::arguments_nested_past_the_readers_limit_name_no_target` |

**That they bite.** The same tests on the same tree with the old lockfile and manifests: all 21 end their process with "has overflowed its stack", on the reference machine. An earlier form of 16 of them did so on hosted runners as well, on Linux and on Windows, where the exit code is `0xc00000fd`. With the new versions all pass. A version cannot be taken back by a break, so this part has no break list.

Two mistakes were found only by that run. The loop's test first failed the same way on both versions, since the scripted model cut the arguments at its output limit; it now turns that cut off. And a text that overflowed the stack in the runners' build did not in a local one, whose levels take less of it, so four tests passed there on the old version; the texts now have layers enough for either.

## What 1.0.157 still does

An object whose only key is the special one is still replaced by the parse of its text, one layer deep. Looked at for two readers of one text that could disagree:

- **A tool call as decided and as run:** the loop reads the text once, and the value it read is what is decided and run.
- **A pinned MCP tool:** the hash, what the question shows and what is used are all taken from one value. Two different texts can give one value, and then they are used as that value.

Since 1.0.157 a `RawValue` read from text is also refused when the special key is an object's first at any depth in it. A provider's event that holds one fails the response.

## Measured

Against `main` at `2171a96`, on hosted runners.

**Size,** the shipped build: Linux musl 20,434,424 bytes (+8,192), Windows 25,147,904 (−15,360).

**Speed,** `perf-ab` in the release profile, the median of five rounds:

| | Linux, `main` | Linux, this part | Windows, `main` | Windows, this part |
|---|---|---|---|---|
| Decoding a long answer and a large tool call (5.7 MB) | 25.24 ms | 28.68 ms (+13.7%) | 37.63 ms | 41.10 ms (+9.2%, within the spread) |
| Decoding a large tool call of real code (2.2 MB) | 9.67 ms, 226 MB/s | 10.97 ms, 199 MB/s (+13.3%) | 13.84 ms, 158 MB/s | 15.26 ms, 143 MB/s (+10.3%) |
| Opening a session of 10,000 entries | 15.54 ms | 15.63 ms, within the spread | 21.06 ms | 21.31 ms, within the spread |
| A request's round trip, in memory | 252 µs | 261 µs, within the spread | 344 µs | 332 µs, within the spread |

Decoding is slower because 1.0.157 checks a `RawValue`'s text a second time as it is read, and both provider decoders are built on `RawValue`. That is upstream's fix for RUSTSEC-2026-0649. The maintainers accept it: the budget is 80 MB/s of the stream on a runner. Avoiding the second check is an open item for step 33 ([a-providers-stream-is-validated-twice.md](../../../outstanding/a-providers-stream-is-validated-twice.md)).
