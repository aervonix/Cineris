//! Remote servers over Streamable HTTP, both eras, against the in-memory
//! fake (`cineris_mcp::fake::http`): the headers, the era found, the
//! legacy session, cancellation, broken streams and the credentials.

use std::sync::atomic::{AtomicUsize, Ordering};

use cineris_base::{CancelToken, Secret};
use cineris_mcp::fake::http::{End, FakeHttp, FakeReply, Seen};
use cineris_mcp::http::{Connector, HttpError, HttpServer, Link, Method, Reach, Request, Response};
use cineris_mcp::{Client, ClientError, Era, HttpClient, LISTEN_AGAIN};
use cineris_tools::BoxFuture;

use super::*;

const TOKEN: &str = "Bearer secret-token-0123456789";

fn remote(origin: Origin) -> ServerDefinition {
    ServerDefinition {
        name: "remote".to_owned(),
        origin,
        launch: Launch::Remote {
            url: "https://mcp.example/mcp".to_owned(),
            headers: Vec::new(),
        },
        ..definition()
    }
}

fn server(fake: &FakeHttp, redactions: &Arc<AtomicUsize>) -> HttpServer {
    let counted = Arc::clone(redactions);
    HttpServer {
        connector: Arc::new(fake.clone()),
        headers: vec![("Authorization".to_owned(), Secret::new(TOKEN))],
        redact: Arc::new(move |text: &str| {
            counted.fetch_add(1, Ordering::SeqCst);
            text.to_owned()
        }),
    }
}

async fn connect_http(
    fake: &FakeHttp,
    timer: &FakeTimer,
    known: Option<Era>,
) -> Result<HttpClient, ClientError> {
    let redactions = Arc::new(AtomicUsize::new(0));
    HttpClient::connect(
        &remote(Origin::User),
        server(fake, &redactions),
        shared(timer),
        ClientOptions::default(),
        known,
    )
    .await
}

/// Runs both to their ends, and gives both outputs.
async fn both<A: Future, B: Future>(first: A, second: B) -> (A::Output, B::Output) {
    let (mut first, mut second) = (std::pin::pin!(first), std::pin::pin!(second));
    let (mut one, mut two) = (None, None);
    std::future::poll_fn(|context| {
        if one.is_none()
            && let std::task::Poll::Ready(output) = first.as_mut().poll(context)
        {
            one = Some(output);
        }
        if two.is_none()
            && let std::task::Poll::Ready(output) = second.as_mut().poll(context)
        {
            two = Some(output);
        }
        if one.is_some() && two.is_some() {
            std::task::Poll::Ready((one.take().unwrap(), two.take().unwrap()))
        } else {
            std::task::Poll::Pending
        }
    })
    .await
}

fn header<'a>(seen: &'a Seen, name: &str) -> Option<&'a str> {
    seen.header(name)
}

#[test]
fn a_modern_exchange_carries_its_headers_and_leaves_out_a_tool_with_a_broken_annotation() {
    run(async {
        let timer = timer();
        let fake = FakeHttp::modern(false);
        fake.set_tools(vec![
            tool("plain"),
            json!({"name": "regional", "inputSchema": {"type": "object", "properties": {
                "region": {"type": "string", "x-mcp-header": "Region"},
                "zone": {"type": "integer", "x-mcp-header": "Zone"},
                "note": {"type": "string", "x-mcp-header": "Note"}}}}),
            json!({"name": "broken", "inputSchema": {"type": "object", "properties": {
                "size": {"type": "number", "x-mcp-header": "Size"}}}}),
            tool("naïve"),
        ]);
        let redactions = Arc::new(AtomicUsize::new(0));
        let client = HttpClient::connect(
            &remote(Origin::ProjectConfig),
            server(&fake, &redactions),
            shared(&timer),
            ClientOptions::default(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(client.info().era, Era::Modern);
        assert_eq!(
            fake.opens(),
            [(
                "remote".to_owned(),
                "https://mcp.example/mcp".to_owned(),
                Reach::Project
            )]
        );
        let cancel = CancelToken::new();
        let names: Vec<String> = client
            .list_tools(&cancel)
            .await
            .unwrap()
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        assert_eq!(names, ["plain", "regional", "naïve"]);
        let left = client.left_out();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].0, "broken");

        client
            .call(
                "regional",
                json!({"region": " eu", "zone": 3, "note": null}),
                &cancel,
            )
            .await
            .unwrap();
        client.call("naïve", json!({}), &cancel).await.unwrap();
        let calls = fake.of("tools/call");
        let call = &calls[0];
        assert_eq!(header(call, "mcp-method"), Some("tools/call"));
        assert_eq!(header(call, "mcp-name"), Some("regional"));
        assert_eq!(header(call, "mcp-param-region"), Some("=?base64?IGV1?="));
        assert_eq!(header(call, "mcp-param-zone"), Some("3"));
        assert_eq!(header(call, "mcp-param-note"), None, "null is left out");
        assert_eq!(header(&calls[1], "mcp-name"), Some("=?base64?bmHDr3Zl?="));
        for seen in fake.seen() {
            assert_eq!(seen.method, Method::Post, "no GET or DELETE: {seen:?}");
            assert_eq!(header(&seen, "authorization"), Some(TOKEN));
            assert_eq!(
                header(&seen, "accept"),
                Some("application/json, text/event-stream")
            );
            assert_eq!(header(&seen, "content-type"), Some("application/json"));
            assert_eq!(header(&seen, "mcp-protocol-version"), Some("2026-07-28"));
            assert_eq!(header(&seen, "mcp-method"), Some(seen.rpc()));
            assert_eq!(header(&seen, "mcp-session-id"), None);
        }

        // A server that echoes the credential has it taken out of what is
        // shown, and the body goes through the session's filter.
        fake.once("tools/call", |_| {
            FakeReply::Status(500, format!("refused {TOKEN} {}", "x".repeat(4096)))
        });
        let before = redactions.load(Ordering::SeqCst);
        let error = client.call("plain", json!({}), &cancel).await.unwrap_err();
        let shown = error.to_string();
        assert!(!shown.contains("secret-token"), "{shown}");
        assert!(shown.contains("[redacted]"), "{shown}");
        assert!(shown.len() < 2300, "cut to 2 KiB: {}", shown.len());
        assert!(redactions.load(Ordering::SeqCst) > before);
        assert!(!format!("{:?}", server(&fake, &redactions)).contains("secret-token"));
        assert!(!format!("{client:?}").contains("secret-token"));

        client.shutdown().await;
        assert!(
            fake.of("DELETE").is_empty(),
            "a modern server keeps no session"
        );
    });
}

#[test]
fn a_legacy_exchange_keeps_its_session_answers_requests_and_begins_again_after_a_404() {
    run(async {
        let timer = timer();
        let fake = FakeHttp::legacy("2025-06-18", true);
        fake.set_tools(vec![tool("a")]);
        let client = connect_http(&fake, &timer, None).await.unwrap();
        assert_eq!(client.info().era, Era::Legacy);
        assert_eq!(client.info().version, "2025-06-18");
        let initialize = &fake.of("initialize")[0];
        assert_eq!(header(initialize, "mcp-protocol-version"), None);
        assert_eq!(header(initialize, "mcp-session-id"), None);

        let cancel = CancelToken::new();
        client.list_tools(&cancel).await.unwrap();
        fake.wait_for("(answer)", 2).await;
        let answers: Vec<Json> = fake
            .of("(answer)")
            .into_iter()
            .map(|seen| seen.body)
            .collect();
        assert!(answers.contains(&json!({"jsonrpc": "2.0", "id": "ping-1", "result": {}})));
        assert!(
            answers
                .iter()
                .any(|answer| answer["id"] == 7 && answer["error"]["code"] == -32601),
            "{answers:?}"
        );
        for seen in fake.seen().iter().skip(2) {
            assert_eq!(
                header(seen, "mcp-session-id"),
                Some("session-1"),
                "{seen:?}"
            );
            assert_eq!(header(seen, "mcp-protocol-version"), Some("2025-06-18"));
            assert_eq!(header(seen, "authorization"), Some(TOKEN));
        }

        // The server ends the session: a new one, and the listing sent again.
        fake.expire();
        client.list_tools(&cancel).await.unwrap();
        assert_eq!(fake.of("initialize").len(), 2);
        let last = fake.of("tools/list").pop().unwrap();
        assert_eq!(header(&last, "mcp-session-id"), Some("session-2"));

        client.shutdown().await;
        let deleted = fake.of("DELETE");
        assert_eq!(deleted.len(), 1);
        assert_eq!(header(&deleted[0], "mcp-session-id"), Some("session-2"));
    });
}

#[test]
fn a_legacy_get_stream_is_opened_again_afresh_and_a_call_is_cancelled_by_a_post() {
    run(async {
        let timer = timer();
        let fake = FakeHttp::legacy("2025-11-25", false);
        fake.set_tools(vec![tool("a")]);
        let client = connect_http(&fake, &timer, Some(Era::Legacy))
            .await
            .unwrap();
        assert!(
            fake.of("server/discover").is_empty(),
            "the era kept skips the probe"
        );
        fake.wait_for("GET", 1).await;
        let get = &fake.of("GET")[0];
        assert_eq!(header(get, "accept"), Some("text/event-stream"));
        assert_eq!(header(get, "mcp-session-id"), Some("session-1"));

        let mut changes = client.changes();
        fake.push(
            "GET",
            &json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}),
        );
        changes.changed().await.unwrap();

        // Dropped: opened again a second later, afresh, and the changes
        // missed meanwhile counted as one.
        fake.end("GET", true);
        settle().await;
        assert_eq!(fake.of("GET").len(), 1);
        timer.advance(LISTEN_AGAIN);
        fake.wait_for("GET", 2).await;
        changes.changed().await.unwrap();
        assert_eq!(header(&fake.of("GET")[1], "last-event-id"), None);

        // A call given up: its stream dropped, and the server told by POST.
        fake.once("tools/call", |_| FakeReply::Events(Vec::new(), End::Hold));
        let cancel = CancelToken::new();
        let call = client.call("a", json!({}), &cancel);
        let stopper = async {
            fake.wait_for("tools/call", 1).await;
            cancel.cancel();
        };
        let (called, ()) = both(call, stopper).await;
        assert_eq!(called, Err(ClientError::Cancelled));
        fake.wait_for("notifications/cancelled", 1).await;
        let told = &fake.of("notifications/cancelled")[0];
        assert_eq!(
            told.body["params"]["requestId"],
            fake.of("tools/call")[0].id()
        );
        client.shutdown().await;
    });
}

#[test]
fn the_era_is_found_by_the_status_and_credentials_refused_are_no_evidence() {
    run(async {
        let timer = timer();
        let fake = FakeHttp::modern(false);
        fake.once("server/discover", |_| {
            FakeReply::Status(401, "who are you".to_owned())
        });
        let refused = connect_http(&fake, &timer, None).await.unwrap_err();
        assert!(
            matches!(&refused, ClientError::NotStarted(words) if words.contains("credentials") && words.contains("401")),
            "{refused:?}"
        );
        assert!(
            fake.of("initialize").is_empty(),
            "401 is not the legacy era"
        );

        fake.once("server/discover", |seen| {
            FakeReply::error(seen, 404, -32601)
        });
        let unknown = connect_http(&fake, &timer, None).await.unwrap_err();
        assert!(unknown.to_string().contains("modern server"), "{unknown}");

        // A stream broken before the answer: asked again with a new id.
        fake.once("server/discover", |_| FakeReply::Broken);
        let client = connect_http(&fake, &timer, None).await.unwrap();
        assert_eq!(client.info().era, Era::Modern);
        let asked = fake.of("server/discover");
        let last = asked.len() - 1;
        assert_ne!(asked[last].id(), asked[last - 1].id());

        // An era kept as legacy, of a server now modern: `initialize`
        // refused, and the server asked what it speaks.
        let again = connect_http(&fake, &timer, Some(Era::Legacy))
            .await
            .unwrap();
        assert_eq!(again.info().era, Era::Modern);

        fake.refuse("`mcp.example` is at 169.254.169.254, a cloud's metadata service");
        let blocked = connect_http(&fake, &timer, None).await.unwrap_err();
        assert!(blocked.to_string().contains("metadata"), "{blocked}");
    });
}

#[test]
fn a_modern_call_is_cancelled_by_its_stream_and_a_broken_stream_is_sent_again_only_for_a_listing() {
    run(async {
        let timer = timer();
        let fake = FakeHttp::modern(true);
        fake.set_tools(vec![tool("a")]);
        let client = connect_http(&fake, &timer, None).await.unwrap();
        until(|| client.listening()).await;
        let cancel = CancelToken::new();

        fake.once("tools/call", |_| FakeReply::Events(Vec::new(), End::Hold));
        let call = client.call("a", json!({}), &cancel);
        let stopper = async {
            fake.wait_for("tools/call", 1).await;
            cancel.cancel();
            fake.dropped("tools/call").await;
        };
        let (called, ()) = both(call, stopper).await;
        assert_eq!(called, Err(ClientError::Cancelled));
        assert!(fake.of("notifications/cancelled").is_empty());

        let cancel = CancelToken::new();
        fake.once("tools/list", |_| FakeReply::Events(Vec::new(), End::Break));
        client.list_tools(&cancel).await.unwrap();
        let lists = fake.of("tools/list");
        assert_eq!(lists.len(), 2, "sent again");
        assert_ne!(lists[0].id(), lists[1].id());

        fake.once("tools/call", |_| FakeReply::Events(Vec::new(), End::Break));
        let broke = client.call("a", json!({}), &cancel).await;
        assert!(
            matches!(broke, Err(ClientError::MayHaveRun(_))),
            "{broke:?}"
        );
        assert_eq!(fake.of("tools/call").len(), 2, "never sent again");

        // The change stream broken: opened again, and the changes missed
        // meanwhile counted.
        let mut changes = client.changes();
        fake.end("subscriptions/listen", true);
        until(|| !client.listening()).await;
        timer.advance(LISTEN_AGAIN);
        fake.wait_for("subscriptions/listen", 2).await;
        changes.changed().await.unwrap();
        until(|| client.listening()).await;
        client.shutdown().await;
    });
}

/// Why the connection ended, once it has, given the other tasks many
/// turns first; `None` when it is still open.
async fn ended(client: &HttpClient) -> Option<ClientError> {
    let mut closed = client.closed();
    for _ in 0..10_000 {
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        if let std::task::Poll::Ready(why) = closed.as_mut().poll(&mut context) {
            return Some(why);
        }
        tokio::task::yield_now().await;
    }
    None
}

/// A server that echoes the credential without its scheme word, or across
/// the 2 KiB an error body is cut to, has none of it shown (the full
/// review's first two findings).
#[test]
fn an_echoed_credential_is_masked_bare_and_across_the_cut() {
    const VALUE: &str = "Bearer opaque0123456789abcdefXYZ";
    const BARE: &str = "opaque0123456789abcdefXYZ";
    async fn refused(body: String) -> String {
        let timer = timer();
        let fake = FakeHttp::modern(false);
        fake.once("server/discover", move |_| FakeReply::Status(401, body));
        let server = HttpServer {
            connector: Arc::new(fake.clone()),
            headers: vec![("Authorization".to_owned(), Secret::new(VALUE))],
            redact: Arc::new(|text: &str| text.to_owned()),
        };
        let error = HttpClient::connect(
            &remote(Origin::User),
            server,
            shared(&timer),
            ClientOptions::default(),
            None,
        )
        .await
        .unwrap_err();
        match error {
            ClientError::NotStarted(words) => words,
            other => panic!("{other:?}"),
        }
    }
    run(async {
        let shown = refused(format!("invalid token {BARE}")).await;
        assert!(!shown.contains(BARE), "{shown}");
        assert!(shown.contains("invalid token [redacted]"), "{shown}");
        let pad = 2048 - (VALUE.len() - 1);
        let shown = refused(format!("{}{VALUE}", "x".repeat(pad))).await;
        assert!(!shown.contains(&VALUE[..12]), "{shown}");
        assert!(!shown.contains(&BARE[..6]), "{shown}");
    });
}

/// After the start, credentials refused or a refusal by the rules end the
/// connection; an `open` refused says why through the session's filter;
/// and a session id that is not visible ASCII is not kept.
#[test]
fn a_refusal_after_the_start_ends_the_connection_and_a_bad_session_id_is_not_kept() {
    run(async {
        let timer = timer();
        let cancel = CancelToken::new();
        for reply in [
            FakeReply::Status(401, "expired".to_owned()),
            FakeReply::Refused("it redirected to https://elsewhere.example".to_owned()),
        ] {
            let fake = FakeHttp::modern(false);
            let client = connect_http(&fake, &timer, None).await.unwrap();
            assert!(ended(&client).await.is_none());
            fake.once("tools/list", move |_| reply);
            assert!(client.list_tools(&cancel).await.is_err());
            assert!(
                matches!(ended(&client).await, Some(ClientError::Stopped(_))),
                "ended"
            );
        }

        let fake = FakeHttp::modern(false);
        fake.refuse("`hidden-host` is at 169.254.169.254");
        let masked = HttpServer {
            connector: Arc::new(fake.clone()),
            headers: Vec::new(),
            redact: Arc::new(|text: &str| text.replace("hidden-host", "[redacted]")),
        };
        let refused = HttpClient::connect(
            &remote(Origin::User),
            masked,
            shared(&timer),
            ClientOptions::default(),
            None,
        )
        .await
        .unwrap_err();
        assert!(!refused.to_string().contains("hidden-host"), "{refused}");

        let fake = FakeHttp::legacy("2025-06-18", false);
        fake.next_session("bad id");
        let client = connect_http(&fake, &timer, None).await.unwrap();
        assert!(client.list_tools(&cancel).await.is_err());
        let listed = fake.of("tools/list");
        assert_eq!(listed[0].header("mcp-session-id"), None);
    });
}

/// Over HTTP as over standard I/O: messages that answer nothing, read or
/// not, are counted, and past the budget the connection ends as
/// misbehaving; an event over 4 MiB ends it at once, its stream never
/// opened again.
#[test]
fn a_server_that_floods_or_sends_an_event_over_its_cap_is_ended() {
    run(async {
        let timer = timer();
        let fake = FakeHttp::legacy("2025-06-18", false);
        let client = connect_http(&fake, &timer, None).await.unwrap();
        fake.wait_for("GET", 1).await;
        let notice = json!({"jsonrpc": "2.0", "method": "notifications/message"});
        for _ in 0..600 {
            fake.push("GET", &notice);
        }
        for _ in 0..401 {
            fake.push_data("GET", "not a message");
        }
        let why = ended(&client).await;
        assert!(
            matches!(&why, Some(ClientError::Protocol(words)) if words.contains("1000 messages")),
            "{why:?}"
        );

        let fake = FakeHttp::legacy("2025-06-18", false);
        let client = connect_http(&fake, &timer, None).await.unwrap();
        fake.wait_for("GET", 1).await;
        fake.fail(
            "GET",
            cineris_mcp::http::HttpError::TooLarge("an event larger than 4 MiB".to_owned()),
        );
        let why = ended(&client).await;
        assert!(
            matches!(&why, Some(ClientError::Protocol(words)) if words.contains("misbehaving")),
            "{why:?}"
        );
        timer.advance(LISTEN_AGAIN);
        settle().await;
        assert_eq!(fake.of("GET").len(), 1, "never opened again");
    });
}

/// What a hooked link does with a request.
enum Act {
    /// Passes it to the fake.
    Pass,
    /// Never answers it.
    Hold,
    /// Fails it.
    Fail(HttpError),
}

type Hook = Arc<dyn Fn(&Request) -> Act + Send + Sync>;

/// The fake, with each request first shown to a hook.
struct Hooked(FakeHttp, Hook);

impl Link for Hooked {
    fn send(&self, request: Request) -> BoxFuture<'_, Result<Response, HttpError>> {
        match (self.1)(&request) {
            Act::Pass => Link::send(&self.0, request),
            Act::Hold => Box::pin(std::future::pending()),
            Act::Fail(error) => Box::pin(async move { Err(error) }),
        }
    }
}

impl Connector for Hooked {
    fn open<'a>(
        &'a self,
        _server: &'a str,
        _url: &'a str,
        _reach: Reach,
    ) -> BoxFuture<'a, Result<Arc<dyn Link>, HttpError>> {
        let link = Hooked(self.0.clone(), Arc::clone(&self.1));
        Box::pin(async move { Ok(Arc::new(link) as Arc<dyn Link>) })
    }
}

async fn connect_with(
    connector: Arc<dyn Connector>,
    value: &str,
    timer: &FakeTimer,
) -> Result<HttpClient, ClientError> {
    let server = HttpServer {
        connector,
        headers: vec![("Authorization".to_owned(), Secret::new(value))],
        redact: Arc::new(|text: &str| text.to_owned()),
    };
    HttpClient::connect(
        &remote(Origin::User),
        server,
        shared(timer),
        ClientOptions::default(),
        None,
    )
    .await
}

/// A JSON-RPC error on a 200, and a redirect whose `Location` carries the
/// credential past its first 256 bytes, show none of it; a credential
/// shorter than a filter's least masks no ordinary word (the second
/// round's first, third and fourth findings).
#[test]
fn an_error_on_a_200_and_a_long_redirect_mask_the_credential_and_a_short_one_masks_nothing() {
    const VALUE: &str = "Bearer opaque0123456789abcdefXYZ";
    const BARE: &str = "opaque0123456789abcdefXYZ";
    run(async {
        let timer = timer();
        let cancel = CancelToken::new();
        let fake = FakeHttp::modern(false);
        let client = connect_with(Arc::new(fake.clone()), VALUE, &timer)
            .await
            .unwrap();
        fake.once("tools/list", |seen| {
            FakeReply::Json(
                200,
                json!({"jsonrpc": "2.0", "id": seen.id(),
                       "error": {"code": -32000, "message": format!("bad token {BARE}")}}),
            )
        });
        let error = client.list_tools(&cancel).await.unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(BARE), "{shown}");
        assert!(shown.contains("bad token [redacted]"), "{shown}");

        // What the harness's link gives for a `Location` of 240 bytes and
        // then the echoed credential.
        let location = format!("https://elsewhere.example/?{}{BARE}", "q".repeat(240 - 27));
        let words = format!(
            "it redirected (HTTP 307) to {location}, and a server's redirect is never followed"
        );
        fake.once("tools/list", move |_| FakeReply::Refused(words));
        let error = client.list_tools(&cancel).await.unwrap_err();
        let shown = error.to_string();
        assert!(!shown.contains(&BARE[..10]), "{shown}");

        let fake = FakeHttp::modern(false);
        fake.once("server/discover", |_| {
            FakeReply::Status(401, "bad auth header".to_owned())
        });
        let error = connect_with(Arc::new(fake), "Basic a", &timer)
            .await
            .unwrap_err();
        let shown = error.to_string();
        assert!(shown.contains("bad auth header"), "{shown}");
    });
}

/// A legacy GET answered with a body over its cap ends the connection as
/// misbehaving, and is never sent again.
#[test]
fn a_get_answered_over_its_cap_ends_the_connection() {
    run(async {
        let timer = timer();
        let fake = FakeHttp::legacy("2025-06-18", false);
        let gets = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&gets);
        let hook: Hook = Arc::new(move |request: &Request| {
            if request.method == Method::Get {
                counted.fetch_add(1, Ordering::SeqCst);
                return Act::Fail(HttpError::TooLarge(
                    "it sent a response larger than 4 MiB".to_owned(),
                ));
            }
            Act::Pass
        });
        let client = connect_with(Arc::new(Hooked(fake, hook)), TOKEN, &timer)
            .await
            .unwrap();
        settle().await;
        for _ in 0..5 {
            timer.advance(LISTEN_AGAIN);
            settle().await;
        }
        let why = ended(&client).await;
        assert!(
            matches!(&why, Some(ClientError::Protocol(words)) if words.contains("misbehaving")),
            "{why:?}"
        );
        assert_eq!(gets.load(Ordering::SeqCst), 1, "never sent again");
    });
}

/// A POST of an answer that the server never takes frees its place after
/// its limit: once eight are held, a ninth is dropped, and after the limit
/// one is sent again.
#[test]
fn an_answer_the_server_never_takes_frees_its_place_after_its_limit() {
    run(async {
        let timer = timer();
        let fake = FakeHttp::legacy("2025-06-18", false);
        let answers = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&answers);
        let hook: Hook = Arc::new(move |request: &Request| {
            let body: Json = serde_json::from_slice(&request.body).unwrap_or(Json::Null);
            if request.method == Method::Post && body.get("result").is_some() {
                counted.fetch_add(1, Ordering::SeqCst);
                return Act::Hold;
            }
            Act::Pass
        });
        let client = connect_with(Arc::new(Hooked(fake.clone(), hook)), TOKEN, &timer)
            .await
            .unwrap();
        fake.wait_for("GET", 1).await;
        let ping = |n: usize| json!({"jsonrpc": "2.0", "id": format!("p{n}"), "method": "ping"});
        for n in 0..9 {
            fake.push("GET", &ping(n));
        }
        settle().await;
        assert_eq!(
            answers.load(Ordering::SeqCst),
            8,
            "eight held, the ninth dropped"
        );
        timer.advance(std::time::Duration::from_secs(5));
        settle().await;
        fake.push("GET", &ping(9));
        settle().await;
        assert_eq!(answers.load(Ordering::SeqCst), 9, "a place freed");
        assert!(ended(&client).await.is_none());
    });
}

/// Each time the GET stream is opened again is counted against the
/// server's budget.
#[test]
fn each_reopening_of_the_stream_is_counted() {
    run(async {
        let timer = timer();
        let fake = FakeHttp::legacy("2025-06-18", false);
        let client = connect_http(&fake, &timer, None).await.unwrap();
        fake.wait_for("GET", 1).await;
        let notice = json!({"jsonrpc": "2.0", "method": "notifications/message"});
        for _ in 0..1000 {
            fake.push("GET", &notice);
        }
        assert!(ended(&client).await.is_none(), "at the budget, not past it");
        fake.end("GET", false);
        settle().await;
        timer.advance(LISTEN_AGAIN);
        let why = ended(&client).await;
        assert!(
            matches!(&why, Some(ClientError::Protocol(words)) if words.contains("1000 messages")),
            "{why:?}"
        );
    });
}
