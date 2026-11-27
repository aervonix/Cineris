//! Cineris's MCP client against `rmcp`'s server (`cineris_interop`), in
//! both eras: each case once against a server set to the legacy
//! revisions and once against one set to the modern revision, unless the
//! case is of one era alone.
//!
//! Every test runs on a runtime of one thread whose clock is paused: a
//! wait takes no real time, and the clock moves only when every task is
//! waiting. A test that waits for what never comes therefore fails at once,
//! when the paused clock reaches its guard, with the exchange that led
//! there.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    reason = "an integration test's helpers fail the test by panicking, and show the exchange \
              when asked to"
)]

mod calls;
mod changes;
mod eras;
mod lifecycle;

use std::time::Duration;

use cineris_interop::{RmcpServer, Speaks, definition, timer};
use cineris_mcp::{Client, ClientOptions, Era, StdioClient};

/// How long a test may take on the paused clock: far past every limit of
/// the client's, so that a limit that passes is what a test sees, and only
/// a wait for what never comes reaches it.
const GUARD: Duration = Duration::from_secs(3600);

/// Runs a test on a runtime of one thread, as the core runs, with tokio's
/// clock paused.
fn run<F: Future<Output = ()>>(test: F) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        tokio::time::timeout(GUARD, test)
            .await
            .expect("the test waited for something that never came");
    });
}

/// The server set to `era`'s revisions alone.
fn server_of(era: Era) -> RmcpServer {
    RmcpServer::new(match era {
        Era::Legacy => Speaks::Legacy,
        Era::Modern => Speaks::Modern,
    })
}

/// A server of `era` and our client connected to it. The modern server is
/// found by the probe. The legacy one is connected as a server known to be
/// legacy, as the lifecycle connects a server whose era an earlier start
/// found: the probe does not find `rmcp`'s legacy server (finding 1 of
/// `docs/steps/30/parts/pr4b-interop.md`, and
/// `eras::legacy_a_legacy_server_is_found_by_the_probe_and_initialized_on_the_same_process`).
async fn connected(era: Era) -> (RmcpServer, StdioClient) {
    let server = server_of(era);
    let started = match era {
        Era::Modern => {
            StdioClient::connect(
                &definition(),
                server.spawn(),
                server.respawn(),
                timer(),
                ClientOptions::default(),
            )
            .await
        }
        Era::Legacy => {
            StdioClient::connect_known(
                Era::Legacy,
                &definition(),
                server.spawn(),
                server.respawn(),
                timer(),
                ClientOptions::default(),
            )
            .await
        }
    };
    let client = started.unwrap_or_else(|error| {
        panic!("the client did not connect: {error}\n{}", server.exchange())
    });
    assert_eq!(client.info().era, era, "{}", server.exchange());
    (server, client)
}

/// Shows the exchange when `CINERIS_INTEROP_SHOW` is set, for a person
/// reading what `rmcp` sends.
fn show(server: &RmcpServer) {
    if std::env::var_os("CINERIS_INTEROP_SHOW").is_some() {
        println!("{}", server.exchange());
    }
}

/// Gives the other tasks turns until `ready` holds, a bounded number of
/// times: for what the client knows and says no other way. A loop of turns
/// keeps the paused clock from moving, so it is bounded itself.
async fn until(server: &RmcpServer, what: &str, ready: impl Fn() -> bool) {
    for _ in 0..10_000 {
        if ready() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("{what} never happened\n{}", server.exchange());
}
