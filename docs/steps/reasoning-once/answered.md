# Answered in the reasoning-once step, on 2026-12-05

A small step of its own outside the numbered steps: keep each reasoning's text once in the session, so that the inline presenter comes back within its 40 MB after 200 turns with reasoning, then measure what is left. It worked on the open item `two-hundred-turns-of-reasoning-pass-the-inline-budget`, and settles it: the item is deleted.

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

## Settled by the maintainers

- **The session log: (a), memory only.** The log stays at version 1, untouched: a reasoning part is written with its text and its whole block, and split when it is read.
- **No change to the RPC protocol**, confirmed after building: `cargo xtask schema` makes no change, the golden files are not touched, and a part's serialised form is the one `main` writes, for a block that holds its text and for one that does not (`cineris-protocol`'s `a_reasoning_part_holds_its_text_once_and_gives_its_block_back_whole` and `a_reasoning_block_without_its_text_is_held_whole`).
- **Reasoning only.** Text parts and tool calls keep their second copy, in an item of their own: [a-reply-text-or-a-tool-call-held-twice-in-the-session](../../outstanding/a-reply-text-or-a-tool-call-held-twice-in-the-session.md), with the 0.5 MB over 200 turns measured above.
- **The request's peak, requirement 4, in three parts, all built:** a part's text shared by its clones; the `anthropic-messages` writer writing each stored block straight into the body, borrowed from the request, a reasoning's from its frame and text; and each request given the context's own list of messages in place of a copy. The `openai-chat` writer is left as it was, in an item of its own: [the-openai-chat-writer-copies-each-stored-block](../../outstanding/the-openai-chat-writer-copies-each-stored-block.md).
- **The cost per request on text dense in escapes is accepted.** A replayed reasoning's text is escaped again at every request, where `main` copied the stored block. On reasoning written as prose it costs nothing measurable; on text with a quote, a backslash and a line break in every line of 70 bytes the build of a request after 200 turns is 1.18 to 1.38 ms against `main`'s 1.06 to 1.18 ms. The maintainers accepted it: the whole session's CPU is lower, the slowest builds are faster, and only that worst case is slower (below).

## What was built

- **`ReasoningPart`** (`cineris-protocol`, `message.rs`) has private fields: `new(text, raw)`, `text()`, `raw()` (the whole block, rebuilt, as a `Cow`), `raw_json()`, `write_raw`, `write_raw_object` (the block as a request sends it: without the white space around it, and only when it is one JSON object, checked once when the part is made), `raw_object_len`, `has_raw`, `without_raw`, and, for the tests that count what a session holds, `held_bytes` and `shares_text_with`. The text is an `Arc<str>`, shared by the part's clones. The block is held as a frame: the block with each place its text stood, written by the shared escaper, taken out, and the offsets of those places; a text under 64 bytes, or one the block does not hold, leaves the block whole. `Serialize` writes `text` and the whole block as before; `Deserialize` reads them and goes through `new`; `Debug` prints what it printed.
- **The shared escaper**, `write_json_string_contents`, moved from `cineris-llm`'s `json::string` into `cineris-protocol`, where the frame and both decoders use it. It looks at eight bytes at a time for a byte that needs an escape, and writes the same bytes as before.
- **The `anthropic-messages` body** (`request.rs`) borrows every stored block from the request (text, tool call, provider block, reasoning) where it copied each one, and writes a reasoning's block from the part with `write_raw_object`, with no copy of it on the way. The bytes of every body are what they were (`conversation.rs`'s `each_request_is_the_one_the_real_api_was_sent`, against the recorded requests).
- **`ModelRequest::messages`** is an `Arc<Vec<Message>>`, and so are the context's history and `Assembled::messages`. A request is given the history's own list; the history changes it in place (`Arc::make_mut`), which copies it only while a request still holds it. The loop drops a request (the client's stream holds it) when its response ends, before the response is added to the history, so no turn copies it. The image loader copies a request's list only when the list has an image to load.
- **The secret check before a message is written to disk** (`cineris-core`, `redact.rs`, `has_secret_in_raw`) reads the rebuilt block, so a secret in a reasoning's text is still a secret in its block.

**Every reader of a stored reasoning block, by search,** outside tests: the two request writers (`anthropic/request.rs`, `write_raw_object`; `openai_chat/request.rs`, `raw`), the secret check (`redact.rs`, `raw` and `has_raw`), and the part's own `Serialize` (the session log, events, `session/read`). The transcript viewer, the interface's items, exports, the context's byte counts and the decoders read `text()` or build a part with `new`. Nothing outside `cineris-protocol` can reach a frame.

## Measured after

The same test, the same machine, otherwise idle, 2026-12-05, beside `main` at `06722012` measured the same day; resident after the 200 turns and the peak, in MB, and the binary's CPU over the turns:

| | Inline | Full screen | CPU, inline |
|---|---|---|---|
| `main`, 16 KiB of reasoning a turn | 50.3, 65.0 | 50.8 (55.0 after scrolling), 65.7 | 10.8 s |
| The text held once (`67ce7682`) | 43.4, 58.9 | 44.0 (48.1), 60.4 | 11.5 s |
| With the text shared and the body written from the parts (`1032659b`) | 39.7 to 39.8, 51.2 to 52.6 | 39.8 to 40.1 (44.1 to 44.3), 50.9 to 51.7 | 9.8 to 9.9 s |
| With the messages shared (the step) | 38.2, 46.6 to 46.9 | 38.5 (43.3), 45.6 to 47.1 | 9.3 to 9.4 s |
| The step, no reasoning | 32.8, 37.7 | 33.2 (36.2), 37.3 | 7.3 s |

The inline presenter is within its 40 MB, by 1.8 MB, held after the turns as the budget is held; its peak is still over 40, as `main`'s was without reasoning, and 18 MB lower than `main`'s with it. Of the 5.4 MB the reasoning still holds over the run without it, 3.3 MB is the text itself, once, and at most 1.6 MB the interface's. The tree with no reasoning is lower than `main`'s too (32.8 against 34.5), since a request no longer copies the conversation.

**Building a request** (`cineris-llm`'s `anthropic/measure.rs`, a release build, medians of 15, three or four runs of each tree):

| History | The step | `main` |
|---|---|---|
| 3,000 messages of tool rounds, 962 KB | 0.84 to 0.97 ms | 1.09 to 1.19 ms |
| 200 turns of 16 KiB of reasoning written as prose, 3.5 MB | 0.49 to 0.52 ms (slowest 0.98 to 1.67) | 0.49 to 0.51 ms (1.58 to 1.65) |
| 200 turns of reasoning dense in escapes, 3.6 MB | 1.18 to 1.38 ms (slowest 1.36 to 1.98) | 1.06 to 1.18 ms (1.76 to 2.36) |

An escaper that handled every byte of a word it had flagged, in place of finding the next one, was tried and took 2.12 ms on the dense text; it was not kept.

## Compatibility, and the tests that hold it

- **The provider is sent the block it sent, byte for byte:** `cineris-llm`'s `anthropic::request::a_replayed_thinking_block_is_the_block_the_provider_sent` (a streamed thinking block with every kind of escape, from memory and from the log's form) and `anthropic::conversation::each_request_is_the_one_the_real_api_was_sent`; for `openai-chat`, `openai_chat::request::reasoning_that_came_twice_is_held_once_and_sent_back_as_it_came` (OpenRouter's `reasoning` and `reasoning_details`, both holding the text). `cineris-protocol`'s `a_reasoning_block_is_rebuilt_exactly_whatever_it_holds` rebuilds 2,000 random blocks made of the text, pieces of it, the text twice over and noise, and `the_shared_escaper_writes_the_bytes_every_body_has_been_written_in` holds the escaper to the bytes requests have always been written in.
- **A version 1 log with reasoning is read, resumed and replayed:** `cineris-session`'s `store::a_reasoning_is_logged_whole_and_resumed_held_once` (the line has `v` 1, the text and the whole block; read back, the part holds its text once and gives the block back), and the Anthropic test above, which sends the logged form.
- **A secret in a reasoning's text sends the message to disk as its neutral projection:** `cineris-core`'s `redact::tests::a_secret_in_the_text_a_reasoning_block_holds_counts`.
- **A request shares the context's messages and keeps what it was given:** `cineris-agent`'s `context::tests::a_request_shares_the_context_messages_and_keeps_what_it_was_given`.
- **A turn adds to the context's messages without copying them,** a response that failed after it showed text included: `cineris-agent`'s `context::a_turn_adds_to_the_context_messages_without_copying_them`, with a client that holds each request for as long as its response's stream, as the real one does. The image loader copies a request's messages only to load an image into them: `cineris-llm`'s `image::tests::the_messages_are_copied_only_to_load_an_image_into_them`.

## The breaks

`mutations/reasoning-once.breaks`, 18 breaks, each run with `cargo xtask mutate`: **all 18 caught** by the tests the list names, and by others besides. They break the frame (a block rebuilt without its text, a block always held whole, a text cut once where the block holds it twice, a hole one byte out, a part read from the log held whole), the log's form (a part written with its frame in place of its block), the escaper (a backslash, a quote and a control character missed in a word of eight bytes), the block as a request sends it (with the white space before or after it, or when it is not one object), both request writers (no reasoning replayed), the secret check (a reasoning's block not looked at), and the shared messages (a request given a copy, a failed response added to a copy, the image loader copying every time).

## The review

An independent review read the frame and the secret check as soon as they were built, and the whole change before it was pushed. Neither found a defect in what is sent, written or checked. Both ran property checks of their own, which passed: rebuilt blocks against the blocks, and the escaper and the frame against `main`'s escaper and `main`'s handling of a stored block, 20,000 cases each. What they raised, and what came of it:

| Raised | Done |
|---|---|
| A change to the escaper that still wrote valid JSON (a line feed as `\u000a`) would have passed every test, and changed every request's bytes | `the_shared_escaper_writes_the_bytes_every_body_has_been_written_in` holds its exact bytes, each byte at each place in a word of eight; the first review's randomised check of rebuilt blocks is `a_reasoning_block_is_rebuilt_exactly_whatever_it_holds` |
| A response that failed after it showed text was added to the history while its stream, and the request in it, was alive: a copy of the whole list, once for each such failure | The stream is dropped first (`turn.rs`, `respond`); `a_turn_adds_to_the_context_messages_without_copying_them` and its break |
| No test held that a turn does not copy the list, since the test rigs' scripted provider keeps every request | The same test, with a client that keeps each request only while its stream lives |
| The image loader's early return had no test and no break | `the_messages_are_copied_only_to_load_an_image_into_them` and its break |
| No break for the block's leading white space, the escaper's control characters or its quotes | Three breaks, caught |
| A neutral reasoning part copied its text, and then its block, which a clone copies only to drop it | It shares the text and copies nothing (`ReasoningPart::text_only`, used by `redact.rs`'s `neutral_part`) |
| The budget page's step 25 timings read as the step's, and "within budget" could be read as covering the peak | The timings are dated and named; the page says the budget is held by what is held after the turns, and that the inline peak, 46.6 to 46.9 MB, is still over 40 |

## Left open

- [a-reply-text-or-a-tool-call-held-twice-in-the-session](../../outstanding/a-reply-text-or-a-tool-call-held-twice-in-the-session.md): a reply's text and a tool call's arguments are still held twice, 0.5 MB over the 200 turns.
- [the-openai-chat-writer-copies-each-stored-block](../../outstanding/the-openai-chat-writer-copies-each-stored-block.md): the `openai-chat` writer rebuilds each reasoning's block as a string of its own before it lays it into the message.
- The cost of writing a replayed reasoning's escapes again at every request, on text dense in them, is accepted (above), not open.
