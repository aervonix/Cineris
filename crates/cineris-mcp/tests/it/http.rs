//! Remote servers over Streamable HTTP, both eras, against the in-memory
//! fake (`cineris_mcp::fake::http`): the headers, the era found, the
//! legacy session, cancellation, broken streams and the credentials.

use std::sync::atomic::{AtomicUsize, Ordering};

use cineris_base::{CancelToken, Secret};
use cineris_mcp::fake::http::{End, FakeHttp, FakeReply, Seen};
use cineris_mcp::http::{HttpServer, Method, Reach};
use cineris_mcp::{Client, ClientError, Era, HttpClient, LISTEN_AGAIN};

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
