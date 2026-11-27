//! The probe and the connection: each era found, and a server started
//! again when it exits on what it was asked.

use cineris_base::CancelToken;
use cineris_interop::{RmcpServer, SERVER_NAME, Speaks, definition, timer};
use cineris_mcp::{Client, ClientOptions, Era, ServerPipes, StdioClient};
use serde_json::{Value as Json, json};

use super::{run, show};

/// Connects to `server` through the probe.
async fn probed(server: &RmcpServer) -> StdioClient {
    StdioClient::connect(
        &definition(),
        server.spawn(),
        server.respawn(),
        timer(),
        ClientOptions::default(),
    )
    .await
    .unwrap_or_else(|error| panic!("the client did not connect: {error}\n{}", server.exchange()))
}

/// Lists the server's tools through `client`, which must work.
async fn listed(server: &RmcpServer, client: &StdioClient) {
    let tools = client
        .list_tools(&CancelToken::new())
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
    assert_eq!(tools.len(), cineris_interop::tools().len());
}

#[test]
fn modern_a_modern_server_is_found_by_the_probe_and_never_sent_initialize() {
    run(async {
        let server = RmcpServer::new(Speaks::Modern);
        let client = probed(&server).await;
        let info = client.info();
        let exchange = server.exchange();
        assert_eq!(info.era, Era::Modern, "{exchange}");
        assert_eq!(info.version, "2026-07-28", "{exchange}");
        assert_eq!(info.name.as_deref(), Some(SERVER_NAME), "{exchange}");
        assert!(info.list_changed, "{exchange}");
        let methods = server.client_methods();
        assert_eq!(methods[0], "server/discover", "{exchange}");
        assert!(
            !methods.iter().any(|method| method == "initialize"),
            "{exchange}"
        );
        assert_eq!(server.spawns(), 1, "{exchange}");
        client.shutdown().await;
        show(&server);
    });
}

#[test]
fn modern_a_dual_era_server_is_spoken_to_in_the_modern_era() {
    run(async {
        let server = RmcpServer::new(Speaks::Both);
        let client = probed(&server).await;
        let exchange = server.exchange();
        assert_eq!(client.info().era, Era::Modern, "{exchange}");
        assert_eq!(client.info().version, "2026-07-28", "{exchange}");
        assert!(
            !server
                .client_methods()
                .iter()
                .any(|method| method == "initialize"),
            "{exchange}"
        );
        // The session works in that era: a listing.
        listed(&server, &client).await;
        client.shutdown().await;
        show(&server);
    });
}

/// Finding 1: `rmcp`'s server set to the legacy revisions answers the
/// probe with `-32022`, naming only legacy revisions, and the client ends
/// the start ("it speaks the modern era, and none of the 4 revisions it
/// named is one this client speaks") where it should send `initialize`.
#[test]
#[ignore = "finding 1 of docs/steps/30/parts/pr4b-interop.md: the client takes a -32022 that \
            names only legacy revisions as a modern server and ends the start. Run it with \
            `cargo xtask interop -- --ignored`, and take the ignore off with the fix"]
fn legacy_a_legacy_server_is_found_by_the_probe_and_initialized_on_the_same_process() {
    run(async {
        let server = RmcpServer::new(Speaks::Legacy);
        let client = probed(&server).await;
        listed(&server, &client).await;
        let exchange = server.exchange();
        assert_eq!(client.info().era, Era::Legacy, "{exchange}");
        assert_eq!(client.info().version, "2025-11-25", "{exchange}");
        assert_eq!(server.spawns(), 1, "{exchange}");
        assert_eq!(
            server.client_methods()[..4],
            [
                "server/discover",
                "initialize",
                "notifications/initialized",
                "tools/list"
            ],
            "{exchange}"
        );
        client.shutdown().await;
        show(&server);
    });
}

#[test]
fn legacy_a_server_known_to_be_legacy_is_initialized_without_the_probe() {
    run(async {
        let server = RmcpServer::new(Speaks::Legacy);
        let client = StdioClient::connect_known(
            Era::Legacy,
            &definition(),
            server.spawn(),
            server.respawn(),
            timer(),
            ClientOptions::default(),
        )
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
        // A listing, answered: what the client wrote before it is written.
        listed(&server, &client).await;
        let info = client.info();
        let exchange = server.exchange();
        assert_eq!(info.era, Era::Legacy, "{exchange}");
        assert_eq!(info.version, "2025-11-25", "{exchange}");
        assert_eq!(info.name.as_deref(), Some(SERVER_NAME), "{exchange}");
        assert!(info.list_changed, "{exchange}");
        assert_eq!(
            server.client_methods()[..3],
            ["initialize", "notifications/initialized", "tools/list"],
            "{exchange}"
        );
        assert!(
            !server
                .client_methods()
                .iter()
                .any(|method| method == "server/discover"),
            "{exchange}"
        );
        client.shutdown().await;
        show(&server);
    });
}

/// Writes `message` on the pipes and reads the line that answers it.
async fn ask(pipes: &mut ServerPipes, message: Json) -> Json {
    pipes
        .input
        .send(message.to_string().into_bytes())
        .await
        .expect("the server reads its input");
    let line = pipes
        .output
        .recv()
        .await
        .expect("the server answers")
        .expect("a line within the cap");
    serde_json::from_slice(&line).expect("a message")
}

/// What the probe meets in `rmcp`'s legacy server, read on the pipes
/// without our client: it answers a request before `initialize` (the
/// probe, with the modern `_meta`) with `-32022` naming its revisions, and
/// it does not exit: `initialize` on the same process is answered. So the
/// client's start again of a server that exits on the probe is never
/// reached with `rmcp` 3.12.0; `legacy_a_modern_server_..._started_again`
/// reaches it another way.
#[test]
fn legacy_rmcp_answers_the_probe_before_initialize_and_does_not_exit() {
    run(async {
        let server = RmcpServer::new(Speaks::Legacy);
        let mut pipes = server.spawn();
        let probe = ask(
            &mut pipes,
            json!({
            "jsonrpc": "2.0", "id": 1, "method": "server/discover",
            "params": {"_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": {"name": "probe", "version": "0"},
            }},
            }),
        )
        .await;
        assert_eq!(probe["error"]["code"], -32022, "{probe}");
        assert_eq!(
            probe["error"]["data"]["supported"],
            json!(["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"]),
            "{probe}"
        );
        let initialized = ask(
            &mut pipes,
            json!({
            "jsonrpc": "2.0", "id": 2, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "probe", "version": "0"},
            },
            }),
        )
        .await;
        assert_eq!(
            initialized["result"]["protocolVersion"], "2025-11-25",
            "{initialized}"
        );
        assert_eq!(server.spawns(), 1);
        assert!(server.exits().is_empty(), "{:?}", server.exits());
        show(&server);
    });
}

/// A server whose era changed since it was last started (the lifecycle
/// keeps the era found): `rmcp`'s modern server refuses `initialize`, with
/// the revisions it speaks, and exits; the client probes, finds the
/// process gone, starts it again and finds it modern.
#[test]
fn modern_a_modern_server_known_as_legacy_refuses_initialize_and_exits_and_is_started_again() {
    run(async {
        let server = RmcpServer::new(Speaks::Modern);
        let client = StdioClient::connect_known(
            Era::Legacy,
            &definition(),
            server.spawn(),
            server.respawn(),
            timer(),
            ClientOptions::default(),
        )
        .await
        .unwrap_or_else(|error| panic!("{error}\n{}", server.exchange()));
        let exchange = server.exchange();
        assert_eq!(client.info().era, Era::Modern, "{exchange}");
        assert_eq!(server.spawns(), 2, "{exchange}");
        // The first process refused the handshake with the revisions it
        // speaks, and ended.
        let refusal = server
            .from_server()
            .into_iter()
            .find(|message| message["id"] == server.client_sent("initialize")[0]["id"])
            .unwrap_or_else(|| panic!("initialize was answered\n{exchange}"));
        assert_eq!(refusal["error"]["code"], -32022, "{exchange}");
        assert_eq!(
            refusal["error"]["data"]["supported"],
            json!(["2026-07-28"]),
            "{exchange}"
        );
        assert!(
            server.exits()[0].contains("ended before a session began"),
            "{:?}\n{exchange}",
            server.exits()
        );
        // The second was only probed.
        assert_eq!(server.client_sent("initialize").len(), 1, "{exchange}");
        client.shutdown().await;
        show(&server);
    });
}
