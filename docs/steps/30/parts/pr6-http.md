# Step 30, remote servers over Streamable HTTP

The sixth of step 30's pull requests ([answered.md](../answered.md), points 0, 3.4, 3.7 and 3.8, and the table's answers on legacy HTTP, on a `tools/call` not sent again and on the URL rules; [13-mcp.md](../../../architecture/13-mcp.md), "Remote servers"): remote MCP servers of both eras with static credentials, in place of the fifth part's notice that skipped them. `.mcp.json` read live and `cineris mcp add --url` are the seventh part's.

## What was built

- **HTTP under the rules** (`cineris-llm`, `mcp_http`, the one crate that links an HTTP client): `McpHttp::open` reads a server's URL with the fetch client's reader, resolves its name once through the checked resolver's seam (`Resolve`), checks every address by kind and pins the connection to them in an `McpLink`, whose every response's peer is checked again. `https`, or `http` only to a loopback name or literal; loopback only when the URL names it; never link-local, a metadata service, multicast, broadcast, unspecified or set aside; private, shared and unique-local only for the user's entry or a project's whose URL is that address. At most one lookup in flight a server and eight in the process, each permit held by the lookup's own task until it ends, so a start given up does not free its place early. No redirect (a 3xx is an error naming the `Location`), no proxy, the fetch client's TLS check (the system's roots, nothing fetched). A JSON body or an event at most 4 MiB (`SseParser` with that cap), 2 KiB of any other body.
- **The seam** (`cineris-mcp`, `http`): `Connector`, `Link`, `Request`, `Response`, `Body`, `Events`, `HttpError`, `Reach`, `HttpServer`, `Redact`. The core fills it over `cineris-llm` (`cineris-core`, `mcp::remote`, `Harness`).
- **The transport** (`cineris-mcp`, `http::transport`), behind the client's `Transport`, reusing `Rpc`, `Session`, `Router`, `initialize` and `probed` as they were:
  - modern: `Content-Type`, `Accept: application/json, text/event-stream`, `MCP-Protocol-Version` from the request's own `_meta`, `Mcp-Method`, and for a call `Mcp-Name` and `Mcp-Param-*` from the tool's `x-mcp-header`, with the `=?base64?…?=` sentinel (`http::headers`); a tool whose annotation breaks the rules (not a token, twice in any case, on a property not of type string, integer or boolean, or not reached through `properties` alone) is left out of the listing, and the lifecycle tells the person why; responses as JSON or events (comments and empty events skipped); a request cancelled by dropping its stream; the change stream a POST whose stream stays open;
  - legacy: `initialize` by POST, the session's id kept from its answer and sent with everything after, `MCP-Protocol-Version` after `initialize` from `2025-06-18` on (`notifications/initialized` included); a server's requests on a stream answered by POST (`ping`, `{}`; anything else `-32601`); the GET stream opened after the handshake, 405 meaning none, opened again afresh a second after it drops, with the changes missed meanwhile counted as one; a 404 on a session begins a new one with `initialize` and sends the request again, once; cancellation by POSTing `notifications/cancelled`; DELETE at the end within the grace, any answer taken;
  - every message that is not the answer counted against the same `Budget` as standard I/O's; a 401 or 403 mid-session, or a refusal by the rules, ends the connection, so the lifecycle starts it again after its wait with its headers read afresh;
  - an error body shown cut to 2 KiB, the entry's header values replaced, and through the session's filter.
- **The start** (`HttpClient::connect`): `server/discover` first; a result or a 400 with `-32020` to `-32022` is modern; a 400 with anything else is legacy; a 404 with `-32601` is a modern server that does not know the method; a 401 or 403 fails the start saying the credentials were refused, and is no evidence of either era; a broken stream sends the discovery again once with a new id. An era kept as legacy is sent `initialize` at once, and probed when it refuses it.
- **A broken stream** (`session`): a listing whose stream broke on a connection still open is sent again once with a new id, the change stream opened again a second later, and a `tools/call` returns `MayHaveRun` and is never sent again (`Transport::alive`, new, tells a lost exchange from a closed connection; standard I/O's is never alive after a loss, so nothing changes there).
- **Credentials** (`cineris-core`, `mcp::remote::resolve`): each header's value read from its source as the connection is made; a user's from any variable but a provider's key, one `shell.env_remove` keeps or a `CINERIS_` one; a project's only from `CINERIS_MCP_<SERVER>_<HEADER>`; an unset variable refuses the start, naming it. Every value, a literal's too, is given to the session's secret filter before anything is sent. No type of the seam or the client prints a value in `Debug`.
- **Wiring:** the lifecycle connects a remote server through `mcp::remote::connect` (its own function, `Server::connect_remote`), keeps its era as a local one's, and holds either kind as `Arc<dyn Live>`; the plan no longer skips remote servers. `Given::http` is a test's connector in place of the harness's HTTP. A URL or an address the rules refuse is a server that fails to start, with the reason.
- **Items opened:** [a proxy that keeps the address checks](../../../outstanding/a-proxy-for-remote-mcp-servers-that-keeps-the-address-checks.md) and [legacy resumption and polling](../../../outstanding/legacy-mcp-http-stream-resumption-and-polling.md).

## The interfaces added

No existing signature changed. `Transport` (crate-internal) gained `fn alive(&self) -> bool`.

```rust
// cineris-mcp
pub mod http {
    pub const BODY_CAP: usize;          // 4 MiB
    pub const ERROR_BODY_CAP: usize;    // 2 KiB
    pub enum Method { Post, Get, Delete }
    pub struct Request { pub method: Method, pub headers: Vec<(String, String)>, pub body: Vec<u8> }
    pub enum Body { Json(Vec<u8>), Events(Box<dyn Events>), Other(Vec<u8>) }
    pub trait Events: Send { fn next(&mut self) -> BoxFuture<'_, Option<Result<String, HttpError>>>; }
    pub struct Response { pub status: u16, pub headers: Vec<(String, String)>, pub body: Body }
    pub enum HttpError { Refused(String), Connect(String), Broken(String) }
    pub enum Reach { User, Project }
    pub trait Link: Send + Sync { fn send(&self, request: Request) -> BoxFuture<'_, Result<Response, HttpError>>; }
    pub trait Connector: Send + Sync {
        fn open<'a>(&'a self, server: &'a str, url: &'a str, reach: Reach)
            -> BoxFuture<'a, Result<Arc<dyn Link>, HttpError>>;
    }
    pub type Redact = Arc<dyn Fn(&str) -> String + Send + Sync>;
    pub struct HttpServer { pub connector: Arc<dyn Connector>, pub headers: Vec<(String, Secret)>, pub redact: Redact }
    pub struct HttpClient;   // implements Client and Drop
}
impl HttpClient {
    pub async fn connect(definition: &ServerDefinition, server: HttpServer, timer: SharedTimer,
                         options: ClientOptions, known: Option<Era>) -> Result<Self, ClientError>;
    pub fn left_out(&self) -> Vec<(String, String)>;   // tools left out for their annotations, with why
    pub fn listening(&self) -> bool;
    pub fn expired(&self) -> tokio::sync::watch::Receiver<u64>;
}
// behind test-kit: cineris_mcp::fake::http::{FakeHttp, FakeReply, End, Seen}

// cineris-llm (feature http)
pub mod mcp_http {
    pub const BODY_CAP: usize; pub const OTHER_BODY_CAP: usize; pub const LOOKUPS_AT_ONCE: usize;  // 4 MiB, 2 KiB, 8
    pub enum McpReach { User, Project }
    pub enum McpMethod { Post, Get, Delete }
    pub enum McpHttpError { Refused(String), Connect(String), Broken(String) }
    pub enum McpBody { Json(Vec<u8>), Events(Box<McpEvents>), Other(Vec<u8>) }
    pub struct McpResponse { pub status: u16, pub headers: Vec<(String, String)>, pub body: McpBody }
    pub struct McpEvents;  impl McpEvents { pub async fn next(&mut self) -> Option<Result<String, McpHttpError>>; }
    pub struct McpHttp;
    impl McpHttp {
        pub fn system() -> Self;
        pub fn new(resolver: Arc<dyn Resolve>, lookups: Arc<tokio::sync::Semaphore>) -> Self;
        pub async fn open(&self, server: &str, url: &str, reach: McpReach) -> Result<McpLink, McpHttpError>;
    }
    pub struct McpLink;
    impl McpLink { pub async fn send(&self, method: McpMethod, headers: &[(String, String)], body: Vec<u8>)
                       -> Result<McpResponse, McpHttpError>; }
}

// cineris-core
pub struct mcp::Given { …, pub http: Option<Arc<dyn cineris_mcp::http::Connector>> }   // added field
// crate-internal: mcp::remote::{Remote, connect, resolve}; mcp::lifecycle::Live (expired, left_out),
// lifecycle::Parts::remote; Server::connect_remote
```

`cineris-llm`'s `tokio` takes the `sync` feature (the lookups' semaphore); no dependency is added.

**For part 7:** a server added with `cineris mcp add --url` needs nothing more here. A project's `.mcp.json` entry's header must be written as `{ env = "CINERIS_MCP_<SERVER>_<HEADER>" }` (the configuration already refuses anything else), and its origin `ProjectMcpJson`, which is `Reach::Project`.

## The tests, by rule

| Rule | Test |
|---|---|
| Modern headers: `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name`, `Mcp-Param-*`, `Accept`, `Content-Type`, the credential on every request, no session, no GET or DELETE | `cineris-mcp::it http::a_modern_exchange_carries_its_headers_and_leaves_out_a_tool_with_a_broken_annotation` |
| The sentinel | the same (`Mcp-Param-Region` and `Mcp-Name` of a name not in ASCII); `cineris-mcp http::headers::tests::a_value_is_sent_plain_or_in_the_sentinels_form` |
| `x-mcp-header` rejection | the first; `http::headers::tests::annotations_are_read_and_a_broken_one_leaves_the_tool_out` (each rule) |
| Legacy exchange: session id, revision after `initialize`, a server's `ping` and other request answered by POST | `cineris-mcp::it http::a_legacy_exchange_keeps_its_session_answers_requests_and_begins_again_after_a_404` |
| A 404 on a session begins a new one and sends the request again | the same |
| DELETE at the end with the session | the same |
| The GET stream opened again afresh, no `Last-Event-ID`, the changes missed counted | `cineris-mcp::it http::a_legacy_get_stream_is_opened_again_afresh_and_a_call_is_cancelled_by_a_post` |
| Legacy cancellation by POST | the same |
| Era detection: 401 no evidence, 404 with `-32601` modern, a broken discovery sent again with a new id, an era kept as legacy of a server now modern, a refused URL | `cineris-mcp::it http::the_era_is_found_by_the_status_and_credentials_refused_are_no_evidence`; 400 as legacy in the legacy tests |
| Modern cancellation by dropping the stream, no notification | `cineris-mcp::it http::a_modern_call_is_cancelled_by_its_stream_and_a_broken_stream_is_sent_again_only_for_a_listing` |
| A broken stream: a listing sent again with a new id, a call `MayHaveRun` and never sent again, the change stream opened again | the same |
| An error body cut, without the credential, through the filter; no value in `Debug` | the first |
| Addresses refused by kind through the resolver seam; loopback only by name; private for a user, or a project's literal; `http` only to loopback; a user part; a scheme | `cineris-llm::it mcp_http::a_servers_address_is_refused_by_its_kind_and_loopback_only_by_its_name` |
| The lookup cap: one a server, eight in all, a lookup given up keeping its place | `cineris-llm::it mcp_http::lookups_are_one_at_a_time_a_server_and_eight_in_the_process` |
| Redirects refused naming where; a body read by its type; 4 MiB a JSON body or event; 2 KiB of another; the request's headers sent | `cineris-llm::it mcp_http::a_response_is_read_by_its_type_with_its_caps_and_a_redirect_is_refused` |
| A header from its source; a project's only from its derived variable; withheld and unset sources refused | `cineris-core mcp::remote::tests::a_header_is_taken_from_its_source_and_a_projects_only_from_its_derived_variable` |
| The harness's HTTP end to end on the loopback interface; a literal's value masked by the filter | `cineris-core mcp::remote::tests::the_harnesss_http_carries_a_modern_exchange_and_its_credential_is_masked` |
| The lifecycle starts a remote server; a refused address fails its start with why; an echoed credential masked in the log | `cineris-core::it mcp_lifecycle::a_remote_server_starts_over_http_and_a_credential_it_echoes_is_masked` |

**Time:** the new tests (with the full review's four more and the second round's four) take about 0.18 s together in a debug build on the reference machine (`cineris-mcp`'s five integration tests 0.005 to 0.010 s each, the two unit tests under 0.05 s; `cineris-llm`'s three 0.003 to 0.023 s; `cineris-core`'s three 0.008 to 0.066 s). All but the two that open a socket are in memory with the fake timer. Windows' tier 2 should take well under the +1 s the step allows; nothing needs folding.

The breaks are in [mutations/step-30-pr6-http.breaks](../../../../mutations/step-30-pr6-http.breaks), one a rule (49: eleven of them from the full review, six from the second round, one from the last round). Part 5's breaks are unchanged by this part.

On hosted runners of both systems (`try` 47264396333, `mutate step-30-pr6-http --jobs 2`, after the last round), 48 of the 49 did what the list expects. One, `lookups-of-one-server-at-once`, was caught by no test on either: the test opened its two lookups of one server as its eleventh and twelfth, when the first eight already held every place in the process, so the second waited on the process's cap and never on its server's. The test now asks for the same server first and second; the break is caught, and `a-lookup-given-up-frees-its-place`, by the same test, still is. Under `stress`, 300 runs on both systems, every test passed every time: `cineris-core`'s `mcp_lifecycle` tests, the remote ones among them (47264399413), `cineris-mcp`'s (47264403005), and `cineris-llm`'s `mcp_http` tests after that fix (47269171970).

**Size and tiers** (`try --final` 47279540460, against `main` at fac4212, after part 5): the Linux binary (`musl`, `dist`) is 18,799,864 bytes, +151,552 against `main`'s 18,648,312, within its 20 MB budget. Windows' tiers on one 6 ms runner, both trees in turn: tier 1 +0.0 s, tier 2 −0.6 s, tier 3 −0.4 s.

## Left open, and decided here

- **A `HeaderMismatch` (`-32020`) on a call is not answered by listing again and retrying,** which the specification says a client should do; the call returns the server's error, and the next listing picks up a changed annotation. Recommendation: leave it until a server is met that changes its annotations under a client.
- **A legacy session ended (404) during a call** begins a new session and sends the call again: the server said the session did not exist, so the call never ran on it.
- **The Origin header is not sent**: the specification puts its check on the server; a native client need not send one.
- **The literal header value is given to the secret filter**, unlike a local server's literal `env` value (part 1): a header is where a token goes, and the brief asks that every resolved value be masked.
- **A 401 or 403 after the start ends the connection** (the lifecycle starts it again after its wait, reading the headers afresh), rather than failing only that request.
- **A legacy server that keeps closing its GET stream** is opened again once a second for as long as it does; each reopening counts one change.
- **Untested on Windows by this part's own runs:** nothing here is written for one system; the socket tests use `127.0.0.1` by literal, and the runners run them on both.

## The full review

A reviewer read the part against the design and the specification: 3 medium and 3 low findings, and 7 breaks no test caught. The address rules, the pinning and the lookup cap were found sound, and the six decisions above were accepted, the notification's POST given a time limit. Each is fixed here:

| Finding | What changed | Test |
|---|---|---|
| **Medium:** a credential echoed without its scheme word (`Bearer x` echoed as `x`) was shown | `http::secret_parts` gives the value and the text after its first word; both are masked in what a server's text shows, and both go to the session's filter | `cineris-mcp::it http::an_echoed_credential_is_masked_bare_and_across_the_cut` (the reviewer's, turned round); `cineris-core mcp::remote::tests::the_harnesss_http_carries_a_modern_exchange_and_its_credential_is_masked` |
| **Medium:** a credential across the 2 KiB cut was shown but for its last byte | The harness reads 66 KiB of another body (2 KiB and the longest header block), and `shown` masks first, then cuts (the second round took out a trim of a value's start left at the end of the cut) | the first above |
| **Medium:** an event over 4 MiB broke the stream, which was opened again, so a server could send about 240 MiB a minute | Its own error (`HttpError::TooLarge`, `McpHttpError::TooLarge`), which ends the connection as misbehaving; each reopening of a stream and each empty event is counted against the budget | `cineris-mcp::it http::a_server_that_floods_or_sends_an_event_over_its_cap_is_ended`, which also floods the GET stream past 1,000 messages, read and not |
| **Low:** a notification's or an answer's POST had no time limit | 5 s on the session's timer (`POST_LIMIT`), its slot freed then | none of its own (the review asked for none) |
| **Low:** a JSON-RPC error in a non-2xx body skipped `shown` | Its message is put through `shown` | none of its own |
| **Low:** each reopening of the GET stream forced a listing for nothing | Counted, as above | the flood test |
| **Breaks no test caught:** plain `http` after the lookup, the peer check, a 401 or a refusal after the start ending the connection, `spend` over HTTP, the redaction of `open`'s error, the session id's check | A test for each: `localhost` resolving to `10.0.0.1` in the address test; `cineris-llm mcp_http::tests::a_response_from_a_peer_that_was_not_checked_is_refused`; `cineris-mcp::it http::a_refusal_after_the_start_ends_the_connection_and_a_bad_session_id_is_not_kept`; the flood test | and a break for each |

## The second round

A second reviewer read the fixes above: 3 medium and 3 low findings, each a gap in them. All six are fixed here, and the reviewer's four tests are folded in, with their assertions turned round:

| Finding | What changed | Test |
|---|---|---|
| **Medium:** a JSON-RPC error answered on a 200 skipped `shown`, so an echoed credential reached the model and `mcp/status` | `HttpTransport::take` puts an error's message through `shown`. Everywhere else a server's text leaves the transport was checked: an error in a non-2xx body, a broken stream, a refusal, a renewal that failed (its link error is now through `shown` too). A tool's result, an error result included, and a request's words for the user (`input_required`) are the server's content and are given as they came; the session's filter, which knows every part of each value, masks them in the log and in an export | `cineris-mcp::it http::an_error_on_a_200_and_a_long_redirect_mask_the_credential_and_a_short_one_masks_nothing` |
| **Medium:** a GET answered with a body over its cap was taken for a dropped connection and sent again every second, never counted | `listen` ends the connection as misbehaving on `TooLarge`; every attempt to open the stream again is counted before it is sent, not only one that opened | `cineris-mcp::it http::a_get_answered_over_its_cap_ends_the_connection`, `each_reopening_of_the_stream_is_counted` |
| **Medium:** the harness cut a redirect's `Location` to 256 bytes before the transport masked it, so a credential across byte 256 was shown in part | It is cut only at the other bodies' cap (66 KiB), and `shown` masks, then cuts. Nothing else is cut in the harness's link before `shown` sees it: another body is read to 66 KiB, past the 2 KiB `shown` keeps and the longest header block | the first above; `cineris-llm::it mcp_http::a_response_is_read_by_its_type_with_its_caps_and_a_redirect_is_refused` keeps a `Location` of 330 bytes whole |
| **Low:** a short credential after its scheme word (`Basic a`) masked ordinary words | `secret_parts` leaves out a credential part shorter than the filter's least (`MIN_VALUE_LEN`, 8 bytes), as the session's filter does; the whole value is always kept | the first above |
| **Low:** the trim of a value's start left at the end of the cut had no test | Taken out: with masking before the cut, a whole value is masked wherever it lies, and the start of one is left at the end only when the server echoed a fragment, which no cut can tell from text | the first round's echo test still holds without it |
| **Low:** the 5 s POST limit had no test or break, nor the counting of reopenings | A test of each | `cineris-mcp::it http::an_answer_the_server_never_takes_frees_its_place_after_its_limit` (eight answers held, a ninth dropped, one sent after 5 s); the reopening test above. The count of each `subscriptions/listen` POST and of each empty event over HTTP still has no test of its own |

A renewal's link error put through `shown` has no test or break. A credential a server echoes in a tool's result is masked by the lifecycle's own masking of what a call returns (part 5), since every part of each header's value is in the session's filter; the rebase below adds a check of it.

## The rebase onto part 5's settled lifecycle

The part was rebased onto part 5 after both rounds of its review. What changed here:

- **A kept era** is forgotten for a remote server by part 5's own rule (`forgets`): on a failure that names the other era, on a kept legacy era running out of time, or on a kept modern one running out of time twice in a row; anything else says nothing of the era. `Server::connect_remote` counts its timeouts in the server's counter as `connect` does, and, having forgotten it, leaves the probe to the next start. The helper `Server::keep_era` this part had added is gone; both starts note the era as part 5's `connect` does. Over HTTP the client already handles the commonest wrong era itself: kept legacy, a server that answers `initialize` with a JSON-RPC error is probed at once in the same start. `cineris-core::it mcp_lifecycle::a_remote_server_starts_over_http_and_a_credential_it_echoes_is_masked` now keeps `legacy` for the modern fake and checks that `modern` is kept after. The lifecycle's own forgetting for a remote server is reached only by its timeouts, so it has no break of its own here; part 5's breaks of `forgets` hold for both.
- **A start's check:** before its link is opened, a remote start takes the server's `registering` lock and checks that the start is still its own and still allowed (`still(attempt)`, `may_start`), as a local start does before it spawns. The lock is not held across the connection, which awaits; the last round below cuts a start short that stops meanwhile.

## The last round

A last review of the rebased wiring found three low findings, fixed here:

| Finding | What changed | Test |
|---|---|---|
| A server that left while its remote start was connecting still opened its link, sent `initialize` with the headers, and sent `tools/list` before the listing's own check refused it | Each remote start races its connection and its listing on a token of its own (`Server::stop`, a child of the session's), which `leave` cancels under the server's lock | `cineris-core::it mcp_lifecycle::a_remote_server_that_leaves_while_it_connects_sends_no_listing` (the server's approval taken away at a turn's start while its `server/discover` is held; no `tools/list` is sent once it is let go); break `a-remote-start-outlives-its-leaving` |
| The probe at once after a kept era was forgotten did not check the start again | The branch is gone: the HTTP client probes both eras itself, so its failure never names the other era, and only running out of time forgets a remote server's era, which leaves the probe to the next start | none needed |
| The session's end did not wait for a remote client being ended in a task of its own (a start cut short, a server that left or stopped) | Every remote client a start connected is held weakly in the session, and every client ended in a task of its own is ended through `Shared::close`; the session's end ends each still held and waits for every one, within the bound it already waits for processes | none of its own |

A start cut short while `HttpClient::connect` is still running drops its future: a legacy session the server had just begun is not sent its DELETE, and the server ends it on its own time. Left as it is: the connection had not been handed to the session yet, and a server keeps no more than a session it never used.
- **The filter:** the remote servers' `Remote::filter` is the session's filter that part 5's `Parts::filter` holds, so its masking of notices, failures, left-out texts and what a call returns covers every part of a header's value. The tools an HTTP client leaves out are joined to the left-out texts before part 5's masking, through the same path. The test above now also checks that the call's result the model is given holds no part of the credential.
- **A restart** of a remote server goes through `start(…, again)`, which judges `server_standing` again for every launch, local or remote.
- **Shutdown:** an HTTP client has no process, so part 5's wait for kept processes has none of its; its DELETE is bounded by the grace in `HttpTransport::shutdown`, awaited with the other clients.
- **Respawn and the spawner:** nothing of this part used them.

