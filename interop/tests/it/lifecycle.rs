//! Shutdown, in both eras: the client ends the change stream (modern),
//! closes the server's input, and the server exits on its own within the
//! grace, never reaching the staged kill.

use cineris_mcp::{Client, ClientError, Era};

use super::{connected, run, show, until};

async fn shutdown_closes_the_input_and_the_server_exits_on_its_own(era: Era) {
    let (server, client) = connected(era).await;
    if era == Era::Modern {
        server.wait_until(|events| events.streams == 1).await;
        until(&server, "the change stream acknowledged", || {
            client.listening()
        })
        .await;
    }
    client.shutdown().await;
    let exchange = server.exchange();
    // `rmcp` saw its input end, and ended its service: not the staged kill.
    let exits = server.exits();
    assert_eq!(exits.len(), 1, "{exits:?}\n{exchange}");
    assert!(exits[0].contains("Closed"), "{exits:?}\n{exchange}");
    assert!(
        matches!(client.closed().await, ClientError::Stopped(_)),
        "{exchange}"
    );
    if era == Era::Modern {
        // The change stream was cancelled first, by its id, and the server
        // saw it end.
        assert_eq!(server.events().streams_cancelled, 1, "{exchange}");
        let listen = &server.client_sent("subscriptions/listen")[0];
        let last = server.from_client().pop().unwrap_or_default();
        assert_eq!(last["method"], "notifications/cancelled", "{exchange}");
        assert_eq!(last["params"]["requestId"], listen["id"], "{exchange}");
    }
    // Shutting down again does nothing more.
    client.shutdown().await;
    assert_eq!(server.exits().len(), 1, "{exchange}");
    show(&server);
}

#[test]
fn legacy_shutdown_closes_the_input_and_the_server_exits_on_its_own() {
    run(shutdown_closes_the_input_and_the_server_exits_on_its_own(
        Era::Legacy,
    ));
}

#[test]
fn modern_shutdown_closes_the_input_and_the_server_exits_on_its_own() {
    run(shutdown_closes_the_input_and_the_server_exits_on_its_own(
        Era::Modern,
    ));
}
