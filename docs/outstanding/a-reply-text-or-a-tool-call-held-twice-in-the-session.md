A reply's text and a tool call's arguments are held twice in the session, in the part's field and again in its stored block, as a reasoning was before the reasoning-once step.

- Area: cineris-protocol
- Owner: the maintainers

| Item | Who | When |
|---|---|---|
| **What is held twice.** A `TextPart` keeps its text and its `raw` block, and the Anthropic decoder writes the whole text into that block (`"text": <text>`); a `ToolCallPart` keeps its arguments as a value and its block holds them again as `"input"`. The reasoning-once step took the reasoning's copy out ([steps/reasoning-once/answered.md](../steps/reasoning-once/answered.md)): its block is held as a frame without the text, and rebuilt byte for byte when it is sent or written. Over the 200 turns of `perf_two_hundred_turns_in_each_presenter` (`crates/cineris-cli/tests/system/tui.rs`) the reply texts' second copy is about 2.3 KB a turn, some 0.5 MB in all: small beside the reasoning's 3.3 MB, so the maintainers left it out of that step. **Recommendation.** Do the same for a text part when a session's replies are long (the same frame, which `ReasoningPart` already has, moved where both can use it). A tool call's arguments are a parsed value, not the block's text, so a frame does not fit them as it is; measure a session of large writes before deciding. | The maintainers, when a measurement shows the copy matters | No date |
