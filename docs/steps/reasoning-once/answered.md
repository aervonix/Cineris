# Answered in the reasoning-once step, on 2026-12-05

A small step of its own outside the numbered steps: keep each reasoning's text once in the session, so that the inline presenter comes back within its 40 MB after 200 turns with reasoning, then measure what is left. It works on the open item [two-hundred-turns-of-reasoning-pass-the-inline-budget](../../outstanding/two-hundred-turns-of-reasoning-pass-the-inline-budget.md).

## What was measured first

`perf_two_hundred_turns_in_each_presenter` (`crates/cineris-cli/tests/system/tui.rs`), the shipped build (`dist`, musl), on an otherwise idle machine (the reference machine), 2026-12-05, `main` at `06722012`. Resident memory after the 200 turns, and the peak, in MB, inline:

| Run | Resident | Peak | Over `main` without reasoning |
|---|---|---|---|
| `main`, no reasoning (`CINERIS_PERF_REASONING=0`) | 34.5 | 42.9 | |
| `main`, 16 KiB of reasoning a turn | 50.2 | 66.0 | 15.7 resident, 23.1 peak |
| the same, with the thinking text left out of the stored block (`"thinking": ""`) | 41.5 | 52.6 | 7.0, 9.7 |
| the same, with no reasoning block replayed in the requests | 43.6 | 59.8 | 9.1, 16.9 |
| both | 41.9 | 52.4 | 7.4, 9.5 |

The full screen, the same day: 51.0 resident after the turns (55.1 after scrolling, resizing and searching) and 65.9 at the peak with reasoning; 34.6 (37.0) and 43.3 without. The two middle rows are measurements only, made with a variable read by the decoder and the request writer in a build that was never committed: the first sends the provider a block without its text, the second sends none, and neither would be accepted by Anthropic. `main` has grown by 1.9 MB without reasoning since the item's measurement (32.6 then).

**The shares, by count and by reading:**

- **The session holds each reasoning twice, once in its items and once in the context.** In a session kept on disk, nothing in the core or the loop keeps the items in memory after they are written, except the context's history (`cineris-agent`, `context/history.rs`), which holds each message as a `Message`: the reasoning's text, 16,384 bytes a turn, and its stored block, `{"type":"thinking","thinking":"<the text>","signature":"…"}`, 16,600 bytes a turn. Over 200 turns that is 3.28 MB of text and 3.32 MB of stored blocks (counted from the test's own reasoning text, as the decoder stores it), 6.6 MB in all, of which the second copy is 3.3 MB.
- **Each request copies it twice more, while it is built.** `Context::assemble` gives the request a deep copy of every message (`self.history.messages().to_vec()`: another 6.6 MB at turn 200), and the Anthropic request writer copies each stored block into the request's message list before the body is written from it (`json: raw.to_owned()`), and the body is one more copy: 3.3 MB each at turn 200. That is about 13 MB of reasoning made and freed twice a turn, beside the 6.6 MB held.
- **musl's allocator keeps much of what a peak took,** so a peak shows in the resident figure: leaving the text out of the stored block took 8.7 MB off the resident memory where it took 3.3 MB off what is held, and leaving the replayed blocks out took 6.6 MB off it where it held nothing less.
- **The interface's share** is at most 1.6 MB (8 KiB a turn, held by `cineris-tui`'s counting-allocator tests), and the log writer and the event stream hold a reasoning only while it streams, as the item says.

**What the numbers say for this step.** Keeping the text once removes the second copy from the context (3.3 MB held) and from each request's copy of the messages (3.3 MB of each peak), but not the stored blocks the request writer copies, nor the body, which must carry the whole text to the provider. The first variant above is a lower bound for it (it removed the body's text as well), at 41.5 MB: so keeping the text once is not enough by itself, and the request's peak (requirement 4) will be needed. The estimate, to confirm by measurement once it is built: about 45 MB resident inline after the text is kept once, and within 40 once the request is written from the context's messages without copying them twice.

## The design, before building

### Where the single copy lives

**In the part's `text`.** The stored block keeps everything else, and where the text stood in it.

- `ReasoningPart` keeps its two fields in its serialised form, `text` and `raw`, and in memory holds the stored block as a **frame**: the block's JSON with each place that held the text, written as JSON writes a string's contents, taken out, and the offsets of those places. The block is rebuilt by putting the text, written the same way, back at each offset. A block that holds the text nowhere (a `redacted_thinking` block, a block whose text was masked, an empty text) is held whole, as now.
- **The provider gets back exactly what it gave.** The split is made only when the text's written form is found in the block, and the rebuilt block is the frame with those same bytes put back: it is the block's own bytes by construction, the field order and the escapes included, whatever the provider or the log wrote. Nothing is parsed or written again. The written form is the one the decoders use (`cineris-llm`'s `json::string`), which moves to `cineris-protocol` so that the split and the decoders share one function; a block written another way is simply not split.
- **The fields become private,** with `ReasoningPart::new(text, raw)`, `text()`, `raw()` (the whole block, rebuilt: a `Cow`), `write_raw(&mut String)` (the block written straight into a request body), `without_raw()` and `into_text()`. Nothing outside can then read a frame for a block, or change the text and leave the frame pointing at a different one. The redaction check on stored blocks (`cineris-core`'s `redact.rs`, `has_secret_in_raw`) reads the rebuilt block, so a secret in the text is still found in the block that would be written to disk.
- **`openai-chat` does keep the text twice, and three times on OpenRouter.** Its decoder stores `{"reasoning_content": "<the text>"}` (or the server's member, `reasoning`), and OpenRouter sends `reasoning_details` beside it, whose `reasoning.text` piece holds the same text again. The frame takes out every place the text stands, so it is held once there too. Its request writer reads the stored block's members to lay them into the message; it reads the rebuilt block, so the message it sends is the same bytes.
- **Text parts and tool calls** hold the same kind of second copy (`{"type":"text","text":"…"}`: 2.3 KB a turn here, 0.5 MB over 200 turns). They are left as they are in this step; the frame is a type of its own, so `TextPart` can take it later if a budget needs it.

### The session log: (a), memory only

| | (a) Memory only | (b) A log without the second copy |
|---|---|---|
| The log line | As today: `raw` holds the whole block, text included. It is rebuilt when the line is written, and split again when it is read. | `raw` without the text, a new `FORMAT_VERSION` (2). A v1 line is still read, and split as in (a). |
| Memory saved, 200 turns | 3.3 MB held, and 3.3 MB of each request's peak | The same: both hold the text once in memory |
| Disk saved, 200 turns | None: the log keeps 3.36 MB of stored blocks beside 3.31 MB of text | 3.3 MB, about half of what the reasoning takes in the log |
| An older build | Reads it as today | Opens the session read-only (its first line names a newer version), reads each assistant message written in v2 as an unknown entry and drops it from the conversation; one that resumed it anyway would replay no reasoning or blocks without their text, which Anthropic refuses. The person loses the session in that build. |

**Recommended: (a).** The budget is of memory, and (b) saves nothing more there. The disk saving of (b) is 16.6 KB a turn, against a format change that an older build cannot read. Under (a) the split on reading costs a search of each block for its text when a session is resumed; the 200-turn session's 200 blocks are 3.3 MB to search, to confirm by measurement (tens of milliseconds, expected).

### The RPC protocol: no change a client sees

`ReasoningPart` is written and read with the same two fields, the same names and the same values as before: `raw` is always the whole block. The schema and the TypeScript declarations are generated from it unchanged (`cargo xtask schema` makes no change: checked in the build), and the golden files are not touched. A client that sends a part with a whole block gets it split in memory and given back whole.

### Exports, `session/read`, the transcript viewer and compaction

- **`session/read` and every event** write the whole block, as above.
- **Exports** drop every stored block already (`redact::for_export`, the neutral projection); they show `text`, which is unchanged.
- **The transcript viewer** shows the reasoning from `text`, and the interface moves the text out of the item it is given; a frame is never shown.
- **Compaction** sends the history to the model through the same request writers, so its request carries the rebuilt blocks; the turns kept after a summary are projected, and a projected reasoning part is left out.
- **What the step looks for, and lists:** every place that clones a `ReasoningPart` or its `raw`, every decoder that copies text into a stored block, and every reader of `raw`: in the request writers of both protocols, `redact.rs`, the context's projection and the core's partial items. The list goes in this record when the change is built.

### What is reversible

(a) changes no file format and no protocol: it can be taken back by reverting the change. Requirement 4, if it is needed, changes no format either.
