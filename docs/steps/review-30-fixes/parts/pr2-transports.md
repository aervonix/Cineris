# The review 30 fixes step, part 2: the transports

This part fixes the review's findings 3, 4 and 7, which are about the MCP client's two transports, and rewrites the open item on parsing before counting.
The review's own numbering is used here: finding 3 is the long header argument, finding 4 the batches over HTTP, finding 7 the lines that carry nothing.

## Finding 3: one long `x-mcp-header` argument ended the connection

- **Fixed.** A call whose headers cannot be sent now fails alone, before anything is sent, and the connection and the server's other tools go on.
- **Both routes the brief offered were taken, each for what the other misses.**
  - A cap: an `Mcp-Param-*` value longer than 8 KiB as sent (`headers::PARAM_VALUE_CAP`) fails its call with an error naming the argument, the header and the limit (`HttpTransport::unsendable`).
  - A refusal that fails its own request alone: the harness's HTTP now reports headers it will not carry (more than 64, more than 64 KiB, or one HTTP sets itself) as `Unsendable`, apart from `Refused`, and the transport fails only that request with `ClientError::NotSent`.
  - The cap gives the clear message; the refusal covers the header count (a tool with about 60 annotated properties), the bytes of many medium values together, and any header that grows later.
- **Why a refusal before sending fails its request alone.** Nothing reached the server and nothing about the connection is wrong: the request itself cannot be put on the wire, and only its own arguments made it so. A refusal by the rules that is about the server (a redirect, a peer that was not checked) still ends the connection, as before. A GET whose headers cannot be sent still ends it too, since its headers are the entry's own and every later request would fail the same way.
- **Why 8 KiB.** Many HTTP servers refuse a request whose headers pass 8 or 16 KiB, so a longer argument would rarely have been taken anyway; the cap makes the call fail with a message the model can act on, rather than with the fetch rules' count of headers.
- **The new variants are internal to the workspace:** `HttpError::Unsendable` (`cineris-mcp`), `McpHttpError::Unsendable` (`cineris-llm`) and `ClientError::NotSent` (`cineris-mcp`). Nothing in `cineris-protocol` changed.
- **Test:** `cineris-core`'s `mcp::remote::tests::a_call_whose_headers_cannot_be_sent_fails_alone_and_the_connection_stands`, the real `McpHttp` against the test kit's scripted server on loopback: a 70,000-character argument fails naming `query`, `Mcp-Param-Query` and 8192, a call of 60 annotated arguments fails naming the headers, the other tool succeeds after each, and the server saw neither refused call.
- **Without the fix** it failed at the long argument with `Stopped("the request has 6 headers of 70148 bytes in all, over the limit of 64 headers and 65536 bytes (64 KiB)")`.
- **Breaks** (`mutations/review-30-fixes-transports.breaks`): `a-long-header-argument-is-sent`, `an-unsendable-request-ends-the-connection`, `headers-http-will-not-carry-are-a-refusal-by-the-rules`.

## Finding 4: a `2025-03-26` server's batches over HTTP

- **Fixed.** Both transports now count by one helper, `cineris_mcp::transport::sort`, beside `Budget`, and standard I/O calls it as HTTP does, so the two cannot drift.
- **The rule** is standard I/O's: an empty batch is one message, each member that is not a message is one, each message that answers nothing is one, the line's or event's bytes are charged once when anything in it was counted, and answers to pending requests cost nothing.
- **One change for standard I/O:** a batch is charged whole before its messages are handed on, where it was charged message by message; its answers reach their requests as it is sorted, and its other messages reach the session only once it is charged, so a notice before an answer in one batch is handled after the answer, and a batch that passes the allowance ends the server with its notices and requests unhandled (its answers already given). Over HTTP the order is kept: a body's or an event's messages are routed in order once it is charged.
- **Over HTTP**, a batch holding the answer and other messages now hands the others to the session too; before, those after the answer were dropped uncounted.
- **Tests:**
  - `cineris-mcp::it counting::both_transports_charge_each_line_alike` sends the same inputs to both transports (a notice, `[]`, `[0]`, `[0,0,0,0]`, a mixed batch, 128 KiB of `[0,0,…]`, not a message, and skipped bytes) up to exactly the allowance each charge gives, and one more, and both must end the server at the same count.
  - `cineris-mcp::it counting::a_batch_of_notices_is_charged_its_bytes_once`: one batch of 20 notices, about 1 MiB, ends neither transport.
  - `cineris-mcp transport::tests::a_line_is_charged_its_messages_and_its_bytes_once`: the helper's charges, case by case.
- **Without the fix** (HTTP's old charging put back), the parity test failed at `Http, 1000 of 1 messages and 2 bytes: not ended one past the allowance` (`[]` cost nothing), and the batch of notices ended the HTTP server.
- **Breaks:** the step-30 breaks of the counting rule were moved onto the shared helper (`mutations/step-30-pr4-client.breaks`: `messages-that-answer-nothing-are-not-counted`, `what-is-not-a-message-is-not-counted`, `a-batch-is-read-from-no-server`, `the-allowance-of-messages-is-doubled`, `the-allowance-of-bytes-is-gone`, `an-empty-batch-is-not-counted`, `batched-answers-are-charged`, `a-batch-line-s-bytes-are-not-counted`; `mutations/step-30-pr6-http.breaks`: `messages-on-an-http-stream-cost-nothing`, `what-is-not-a-message-costs-nothing-over-http`), so each breaks the code both transports call, or the one transport its rule names (`a-batch-is-read-from-no-server` standard I/O's, the two of `step-30-pr6-http.breaks` HTTP's).

## Finding 7: lines that carry nothing were never counted

- **Fixed.** What carries nothing to read is charged its bytes alone, as no message.
  - **Over HTTP**, `cineris-llm`'s `McpEvents` counts, beside the parser the providers share and without changing it, the bytes of every line that is no event's data: comments, blank lines that end no event, fields other than `data`, and a byte-order mark. It reports them as `McpEvent::Skipped`, before the events read with them, and the transport charges them on the GET stream, the change stream and a request's own stream. The blank line that ends an event with data is the event's.
  - **Over standard I/O**, the reader of a local server's output (`cineris_core::mcp::process`, `take_lines`) passes on the bytes of the empty lines the shared decoder skipped, as a line of newline bytes alone (`cineris_mcp::skipped_line`), which no line of output can be; the transport charges them. A `\r` before a line's end is counted with them, one byte a line.
- **Bytes alone, not a message each:** nothing of a skipped line is parsed, so it costs the client no more than its bytes, and charging its bytes keeps a server that sends only them inside the same 16 MiB a minute. Counting each as a message would end an honest server that writes a blank line after each message, or sends a keep-alive comment often, at 1,000 a minute.
- **An honest server's keep-alive**, `: keep-alive` every 15 seconds, is 56 bytes a minute against 16 MiB.
- **Tests:**
  - `cineris-mcp::it counting::an_endless_stream_of_lines_that_carry_nothing_ends_the_server`: 17 MiB of skipped lines ends the server on both transports, and 40 keep-alives do not.
  - `cineris-core`'s `mcp::remote::tests::a_stream_of_comments_is_charged_and_ends_the_server_past_the_allowance`: a call's answer stream of 17 lines of 1 MiB of comment, through the real `McpHttp`, ends the server as misbehaving.
  - `cineris-llm`'s `mcp_http::tests::the_lines_that_are_no_events_data_are_counted_however_the_stream_is_cut`: the count, with the stream cut at every place and a byte at a time.
  - `cineris-core`'s `mcp::process::tests::the_empty_lines_skipped_are_passed_on_as_their_bytes`.
- **Without the fix,** the comment stream's call returned its answer (`Ok(CallOutput { … })`) instead of ending the server, and the endless-lines test failed on standard I/O with skipped bytes uncharged.
- **Breaks:** `skipped-bytes-on-the-get-stream-cost-nothing`, `skipped-bytes-on-an-answers-stream-cost-nothing`, `mcp-events-reports-nothing-skipped`, `a-comment-is-taken-for-data`, `the-blank-line-ending-an-event-is-counted`, `a-split-line-end-is-counted-twice`, `skipped-lines-cost-nothing-over-standard-io`, `the-reader-passes-on-no-skipped-bytes`, `skipped-bytes-open-no-window`.

## The parsing item: answers are not counted

- **Not built.** Answers to pending requests are still not counted, on either transport; [the item](../../../outstanding/an-mcp-message-is-parsed-whole-before-it-is-counted.md) is rewritten to what is true and stays step 32's.
- **What was found against the allowance's numbers.** An honest server's answers are far larger than what answers nothing: a listing may be 20 pages of up to 4 MiB each, and a call's result up to 4 MiB with 32 calls in flight, 128 MiB in a minute at the extreme.
  - At full weight against 16 MiB a minute, a large honest listing or a few large results would end the server.
  - An allowance of answers large enough for them (128 MiB a minute or more) would let the review's dense 4 MiB page a second through at half its rate, and a lower weight only moves which server is wrongly ended.
  - The bounded read of each message's envelope the item describes closes it without a number to tune.
- **The item now says** what was wrong in it: over HTTP up to 32 calls' bodies, the GET stream and the change stream are parsed at once, not one line a server, and the allowance stops what answers nothing but never an answer.

## Twins

- **The fetch rules' header refusal** reaches only MCP's HTTP as a request that cannot be sent; the providers' fetch path is unchanged.
- **The shared newline decoder** (`cineris_base::FrameDecoder`) skips empty lines for the RPC server too (`cineris-rpc`'s connection). Its peers are the harness's own front ends, and its flood rule is about replies left unread, so nothing there is counted by bytes; no change.
- **The shared event parser** (`cineris_llm::sse::SseParser`) skips comments for the providers' streams too; a provider's stream is bounded by its request's own limits, and was left as it is.

## Untested on Windows

- Nothing here differs by platform: the transports, the event-stream count and the line reader are portable, and every test above runs on both in CI. The core's tests use loopback through the harness's HTTP, as step 30's own remote test does.
