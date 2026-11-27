//! A tool list the server changes, seen through `changes()`, in both eras:
//! a legacy server's notice on its session, a modern server's on the change
//! stream the client keeps open; and a change stream the server ends.

use cineris_base::CancelToken;
use cineris_interop::{RmcpServer, tools};
use cineris_mcp::{Client, Era, StdioClient};
use rmcp::model::Tool;
use serde_json::json;

use super::{connected, run, show, until};

/// Waits for the change stream to be open and acknowledged, on the
/// server's side and then the client's (modern only).
async fn listening(server: &RmcpServer, client: &StdioClient) {
    server.wait_until(|events| events.streams >= 1).await;
    until(server, "the client's change stream acknowledged", || {
        client.listening()
    })
    .await;
}

async fn a_tool_list_the_server_changes_is_seen_through_changes(era: Era) {
    let (server, client) = connected(era).await;
    if era == Era::Modern {
        listening(&server, &client).await;
    }
    let before = client
        .list_tools(&CancelToken::new())
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
    let mut changes = client.changes();
    let seen = *changes.borrow_and_update();
    // The server gains a tool and says so.
    let mut now = tools();
    let schema = json!({"type": "object"})
        .as_object()
        .cloned()
        .expect("an object");
    now.push(Tool::new("added", "A tool the server gained.", schema));
    server.set_tools(now);
    server
        .notify_tools_changed()
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
    changes
        .changed()
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
    assert!(*changes.borrow_and_update() > seen, "{}", server.exchange());
    let after = client
        .list_tools(&CancelToken::new())
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
    let exchange = server.exchange();
    assert_eq!(after.len(), before.len() + 1, "{exchange}");
    assert_eq!(
        after.last().map(|tool| tool.name.as_str()),
        Some("added"),
        "{exchange}"
    );
    // The notice the client heard, as `rmcp` sent it.
    let notice = server
        .from_server()
        .into_iter()
        .find(|message| message["method"] == "notifications/tools/list_changed")
        .unwrap_or_else(|| panic!("no notice\n{exchange}"));
    if era == Era::Modern {
        let listen = &server.client_sent("subscriptions/listen")[0];
        assert_eq!(
            notice["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"], listen["id"],
            "{exchange}"
        );
    }
    client.shutdown().await;
    show(&server);
}

#[test]
fn legacy_a_tool_list_the_server_changes_is_seen_through_changes() {
    run(a_tool_list_the_server_changes_is_seen_through_changes(
        Era::Legacy,
    ));
}

#[test]
fn modern_a_tool_list_the_server_changes_is_seen_through_changes() {
    run(a_tool_list_the_server_changes_is_seen_through_changes(
        Era::Modern,
    ));
}

/// Modern alone: the change stream is the modern era's. `rmcp` ends one
/// with its final result when the server's `listen` returns; the client
/// opens another a second later, and bumps `changes()` for what it may
/// have missed between the two.
#[test]
fn modern_a_change_stream_the_server_ends_is_opened_again_and_the_changes_bumped() {
    run(async {
        let (server, client) = connected(Era::Modern).await;
        listening(&server, &client).await;
        let mut changes = client.changes();
        let seen = *changes.borrow_and_update();
        server.end_streams();
        changes
            .changed()
            .await
            .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
        assert!(*changes.borrow_and_update() > seen, "{}", server.exchange());
        server.wait_until(|events| events.streams == 2).await;
        let exchange = server.exchange();
        assert_eq!(server.events().streams_ended, 1, "{exchange}");
        let listens = server.client_sent("subscriptions/listen");
        assert_eq!(listens.len(), 2, "{exchange}");
        assert_ne!(listens[0]["id"], listens[1]["id"], "{exchange}");
        // The first ended with a result of `rmcp`'s.
        assert!(
            server
                .from_server()
                .iter()
                .any(|message| message["id"] == listens[0]["id"]
                    && message.get("result").is_some()),
            "{exchange}"
        );
        until(&server, "the second change stream acknowledged", || {
            client.listening()
        })
        .await;
        client.shutdown().await;
        show(&server);
    });
}
