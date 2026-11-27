//! Listings and calls, in both eras: every page read, the tools kept as
//! sent, a call's text and structured result, the tool's own error, the
//! server's error, and a call cancelled while the server holds it.

use cineris_base::CancelToken;
use cineris_interop::RmcpServer;
use cineris_mcp::{Client, ClientError, Content, Era};
use serde_json::{Value as Json, json};

use super::{connected, run, show};

/// The results the server sent for `tools/list`, in order.
fn listing_results(server: &RmcpServer) -> Vec<Json> {
    let ids: Vec<Json> = server
        .client_sent("tools/list")
        .iter()
        .map(|request| request["id"].clone())
        .collect();
    server
        .from_server()
        .into_iter()
        .filter(|message| ids.contains(&message["id"]) && message.get("result").is_some())
        .map(|message| message["result"].clone())
        .collect()
}

async fn a_listing_reads_every_page_and_keeps_each_tool_as_sent(era: Era) {
    let (server, client) = connected(era).await;
    let tools = client
        .list_tools(&CancelToken::new())
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
    let exchange = server.exchange();
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(
        names,
        ["echo", "fail", "hold", "again", "quiet"],
        "{exchange}"
    );
    // Five tools at two a page: three pages, the cursors as the server gave
    // them.
    let requests = server.client_sent("tools/list");
    assert_eq!(requests.len(), 3, "{exchange}");
    assert_eq!(requests[0]["params"].get("cursor"), None, "{exchange}");
    assert_eq!(requests[1]["params"]["cursor"], "2", "{exchange}");
    assert_eq!(requests[2]["params"]["cursor"], "4", "{exchange}");
    // Each tool exactly as the server sent it.
    let sent: Vec<Json> = listing_results(&server)
        .iter()
        .flat_map(|result| result["tools"].as_array().cloned().unwrap_or_default())
        .collect();
    let raw: Vec<Json> = tools.iter().map(|tool| tool.raw.clone()).collect();
    assert_eq!(raw, sent, "{exchange}");
    let echo = &tools[0];
    assert_eq!(echo.title.as_deref(), Some("Echo"), "{exchange}");
    assert_eq!(
        echo.description.as_deref(),
        Some("Gives back the text it is given."),
        "{exchange}"
    );
    assert_eq!(
        echo.input_schema["properties"]["text"]["type"], "string",
        "{exchange}"
    );
    assert!(echo.output_schema.is_some(), "{exchange}");
    assert_eq!(
        echo.annotations
            .as_ref()
            .map(|hints| &hints["readOnlyHint"]),
        Some(&json!(true)),
        "{exchange}"
    );
    assert!(echo.unusable().is_none(), "{exchange}");
    assert_eq!(tools[4].description, None, "{exchange}");
    client.shutdown().await;
    show(&server);
}

#[test]
fn legacy_a_listing_reads_every_page_and_keeps_each_tool_as_sent() {
    run(a_listing_reads_every_page_and_keeps_each_tool_as_sent(
        Era::Legacy,
    ));
}

#[test]
fn modern_a_listing_reads_every_page_and_keeps_each_tool_as_sent() {
    run(a_listing_reads_every_page_and_keeps_each_tool_as_sent(
        Era::Modern,
    ));
}

async fn a_call_with_arguments_returns_its_text_and_its_structured_result(era: Era) {
    let (server, client) = connected(era).await;
    let given = "héllo, wörld";
    let output = client
        .call("echo", json!({"text": given}), &CancelToken::new())
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
    let exchange = server.exchange();
    assert_eq!(
        output.content,
        [Content::Text(format!("echo: {given}"))],
        "{exchange}"
    );
    assert_eq!(
        output.structured,
        Some(json!({"text": given, "length": 12})),
        "{exchange}"
    );
    assert!(!output.is_error, "{exchange}");
    // The request as the server read it: the tool's name and its
    // arguments, as given.
    let request = &server.client_sent("tools/call")[0];
    assert_eq!(request["params"]["name"], "echo", "{exchange}");
    assert_eq!(
        request["params"]["arguments"],
        json!({"text": given}),
        "{exchange}"
    );
    client.shutdown().await;
    show(&server);
}

#[test]
fn legacy_a_call_with_arguments_returns_its_text_and_its_structured_result() {
    run(a_call_with_arguments_returns_its_text_and_its_structured_result(Era::Legacy));
}

#[test]
fn modern_a_call_with_arguments_returns_its_text_and_its_structured_result() {
    run(a_call_with_arguments_returns_its_text_and_its_structured_result(Era::Modern));
}

async fn a_tools_own_error_is_a_result_and_the_servers_error_is_an_error(era: Era) {
    let (server, client) = connected(era).await;
    let failed = client
        .call("fail", json!({}), &CancelToken::new())
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
    let exchange = server.exchange();
    assert!(failed.is_error, "{exchange}");
    assert_eq!(
        failed.content,
        [Content::Text(
            "the tool failed, as it was asked to".to_owned()
        )],
        "{exchange}"
    );
    // A tool the server does not have: an error of the protocol, not a
    // result.
    let missing = client.call("nowhere", json!({}), &CancelToken::new()).await;
    let exchange = server.exchange();
    match missing {
        Err(ClientError::Server { code, message }) => {
            assert_eq!(code, -32602, "{exchange}");
            assert!(message.contains("nowhere"), "{message}\n{exchange}");
        }
        other => panic!("not the server's error: {other:?}\n{exchange}"),
    }
    client.shutdown().await;
    show(&server);
}

#[test]
fn legacy_a_tools_own_error_is_a_result_and_the_servers_error_is_an_error() {
    run(a_tools_own_error_is_a_result_and_the_servers_error_is_an_error(Era::Legacy));
}

#[test]
fn modern_a_tools_own_error_is_a_result_and_the_servers_error_is_an_error() {
    run(a_tools_own_error_is_a_result_and_the_servers_error_is_an_error(Era::Modern));
}

async fn a_call_cancelled_while_the_server_holds_it_ends_there_and_the_server_stops(era: Era) {
    let (server, client) = connected(era).await;
    let cancel = CancelToken::new();
    let call = client.call("hold", json!({}), &cancel);
    let canceller = async {
        server.wait_until(|events| events.held == 1).await;
        cancel.cancel();
    };
    let (result, ()) = tokio::join!(call, canceller);
    assert_eq!(result, Err(ClientError::Cancelled), "{}", server.exchange());
    // The server was told, and stopped the call's work.
    server.wait_until(|events| events.released == 1).await;
    let exchange = server.exchange();
    let held = server.client_sent("tools/call")[0]["id"].clone();
    let cancelled = server.client_sent("notifications/cancelled");
    assert_eq!(cancelled.len(), 1, "{exchange}");
    assert_eq!(cancelled[0]["params"]["requestId"], held, "{exchange}");
    // The connection goes on: another call is answered, and the held one
    // never is.
    let output = client
        .call("echo", json!({"text": "after"}), &CancelToken::new())
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
    assert_eq!(output.content, [Content::Text("echo: after".to_owned())]);
    let exchange = server.exchange();
    assert!(
        !server
            .from_server()
            .iter()
            .any(|message| message.get("id") == Some(&held)),
        "the server answered the cancelled call\n{exchange}"
    );
    client.shutdown().await;
    show(&server);
}

#[test]
fn legacy_a_call_cancelled_while_the_server_holds_it_ends_there_and_the_server_stops() {
    run(a_call_cancelled_while_the_server_holds_it_ends_there_and_the_server_stops(Era::Legacy));
}

#[test]
fn modern_a_call_cancelled_while_the_server_holds_it_ends_there_and_the_server_stops() {
    run(a_call_cancelled_while_the_server_holds_it_ends_there_and_the_server_stops(Era::Modern));
}

/// Modern alone: `input_required` is a result of the modern era, which
/// `rmcp` refuses to send in the legacy one.
#[test]
fn modern_a_call_the_server_asks_for_again_is_sent_again_with_its_state() {
    run(async {
        let (server, client) = connected(Era::Modern).await;
        let output = client
            .call("again", json!({}), &CancelToken::new())
            .await
            .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
        let exchange = server.exchange();
        assert_eq!(
            output.content,
            [Content::Text("state: round-1".to_owned())],
            "{exchange}"
        );
        let calls = server.client_sent("tools/call");
        assert_eq!(calls.len(), 2, "{exchange}");
        assert_ne!(calls[0]["id"], calls[1]["id"], "{exchange}");
        assert_eq!(calls[0]["params"].get("requestState"), None, "{exchange}");
        assert_eq!(calls[1]["params"]["requestState"], "round-1", "{exchange}");
        client.shutdown().await;
        show(&server);
    });
}
