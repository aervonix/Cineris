//! What a server's lines and events cost against its allowance, the same
//! over standard I/O and HTTP (the review of step 30, findings 4 and 7): a
//! `2025-03-26` server's batches, what is not a message, and the bytes of
//! lines that carry nothing (empty lines between messages, an event
//! stream's comments and blank lines). Each input is sent to both
//! transports until it is one too many, and both must end the server at
//! the same count.

use std::sync::atomic::{AtomicUsize, Ordering};

use cineris_base::Secret;
use cineris_mcp::fake::http::FakeHttp;
use cineris_mcp::http::HttpServer;
use cineris_mcp::{Client, ClientError, HttpClient, skipped_line};

use super::*;

/// The allowance of a minute.
const MESSAGES: usize = 1000;
const BYTES: usize = 16 * 1024 * 1024;

/// One thing a server sends.
#[derive(Debug, Clone)]
enum Input {
    /// A line, or an event's data.
    Line(String),
    /// Bytes of lines that carry nothing.
    Skipped(usize),
}

/// The two transports.
#[derive(Debug, Clone, Copy)]
enum Over {
    Stdio,
    Http,
}

/// A `2025-03-26` server, which may batch, over `over`, connected.
enum Connected {
    Stdio(FakeServer, StdioClient),
    Http(FakeHttp, HttpClient),
}

impl Connected {
    async fn new(over: Over, timer: &FakeTimer) -> Self {
        match over {
            Over::Stdio => {
                let server = FakeServer::legacy("2025-03-26");
                let client = connect(&server, timer).await;
                Self::Stdio(server, client)
            }
            Over::Http => {
                let fake = FakeHttp::legacy("2025-03-26", false);
                let redactions = Arc::new(AtomicUsize::new(0));
                let counted = Arc::clone(&redactions);
                let server = HttpServer {
                    connector: Arc::new(fake.clone()),
                    headers: vec![(
                        "Authorization".to_owned(),
                        Secret::new("Bearer x-0123456789abcdef"),
                    )],
                    redact: Arc::new(move |text: &str| {
                        counted.fetch_add(1, Ordering::SeqCst);
                        text.to_owned()
                    }),
                };
                let definition = ServerDefinition {
                    name: "remote".to_owned(),
                    launch: Launch::Remote {
                        url: "https://mcp.example/mcp".to_owned(),
                        headers: Vec::new(),
                    },
                    ..definition()
                };
                let client = HttpClient::connect(
                    &definition,
                    server,
                    shared(timer),
                    ClientOptions::default(),
                    None,
                )
                .await
                .expect("the client connected");
                // Its own messages come on the GET stream.
                fake.wait_for("GET", 1).await;
                Self::Http(fake, client)
            }
        }
    }

    /// Sends `input` `count` times.
    async fn send(&self, input: &Input, count: usize) {
        for _ in 0..count {
            match (self, input) {
                (Self::Stdio(server, _), Input::Line(line)) => {
                    server.send_line(line.as_bytes()).await;
                }
                (Self::Stdio(server, _), Input::Skipped(bytes)) => {
                    server.send_line(&skipped_line(*bytes)).await;
                }
                (Self::Http(fake, _), Input::Line(line)) => fake.push_data("GET", line),
                (Self::Http(fake, _), Input::Skipped(bytes)) => fake.push_skipped("GET", *bytes),
            }
        }
    }

    /// Why the connection ended, once everything sent has been read; `None`
    /// while it stands.
    async fn ended(&self) -> Option<ClientError> {
        let mut closed = match self {
            Self::Stdio(_, client) => client.closed(),
            Self::Http(_, client) => client.closed(),
        };
        for _ in 0..10_000 {
            let mut context = std::task::Context::from_waker(std::task::Waker::noop());
            if let std::task::Poll::Ready(why) = closed.as_mut().poll(&mut context) {
                return Some(why);
            }
            tokio::task::yield_now().await;
        }
        None
    }
}

/// Whether the server is ended as misbehaving after `count` of `input`.
fn ended_after(over: Over, input: &Input, count: usize) -> Option<ClientError> {
    run(async {
        let timer = timer();
        let connected = Connected::new(over, &timer).await;
        connected.send(input, count).await;
        connected.ended().await
    })
}

/// How many of a thing charged `messages` and `bytes` the allowance takes.
fn allowed(messages: usize, bytes: usize) -> usize {
    let by_messages = MESSAGES.checked_div(messages).unwrap_or(usize::MAX);
    let by_bytes = BYTES.checked_div(bytes).unwrap_or(usize::MAX);
    by_messages.min(by_bytes)
}

/// Both transports take exactly as many of each input as its charge
/// allows, and end the server at one more: an empty batch and each member
/// that is not a message are one message, a batch's bytes are charged
/// once, and skipped lines are their bytes alone.
#[test]
fn both_transports_charge_each_line_alike() {
    let notice = r#"{"jsonrpc":"2.0","method":"notifications/message","params":{}}"#;
    let quarter = format!("[{}0]", "0,".repeat(64 * 1024 - 1));
    let cases = [
        // (what, messages, bytes)
        (Input::Line(notice.to_owned()), 1, notice.len()),
        (Input::Line("[]".to_owned()), 1, 2),
        (Input::Line("[0]".to_owned()), 1, 3),
        (Input::Line("not a message".to_owned()), 1, 13),
        (Input::Line("[0,0,0,0]".to_owned()), 4, 9),
        (
            Input::Line(format!("[{notice},0,{notice}]")),
            3,
            2 * notice.len() + 5,
        ),
        // 128 KiB of `[0,0,…]`: 65,536 members that are not messages, each
        // a message; the first event is already too many.
        (Input::Line(quarter.clone()), 64 * 1024, quarter.len()),
        // 64 KiB of comments, blank lines or empty lines: bytes alone.
        (Input::Skipped(64 * 1024), 0, 64 * 1024),
    ];
    for (input, messages, bytes) in cases {
        let count = allowed(messages, bytes);
        for over in [Over::Stdio, Over::Http] {
            let what = format!("{over:?}, {count} of {messages} messages and {bytes} bytes");
            if count > 0 {
                let why = ended_after(over, &input, count);
                assert!(why.is_none(), "{what}: ended at the allowance: {why:?}");
            }
            let why = ended_after(over, &input, count + 1);
            assert!(
                matches!(&why, Some(ClientError::Protocol(words)) if words.contains("misbehaving")),
                "{what}: not ended one past the allowance: {why:?}"
            );
        }
    }
}

/// The review's overcharge: one batch of 20 notices, 1 MiB in all, is
/// charged its bytes once, not 20 MiB, and does not end an honest server.
#[test]
fn a_batch_of_notices_is_charged_its_bytes_once() {
    let pad = "x".repeat(52 * 1024);
    let notice = json!({"jsonrpc": "2.0", "method": "notifications/message",
                        "params": {"pad": pad}});
    let batch = Json::Array(vec![notice; 20]).to_string();
    assert!(batch.len() > 1024 * 1024 && batch.len() < 1100 * 1024);
    for over in [Over::Stdio, Over::Http] {
        let why = ended_after(over, &Input::Line(batch.clone()), 1);
        assert!(why.is_none(), "{over:?}: {why:?}");
    }
}

/// An endless stream of comments on the GET stream, or of empty lines on
/// standard I/O, ends the server as a flood; an honest server's keep-alive
/// now and then does not.
#[test]
fn an_endless_stream_of_lines_that_carry_nothing_ends_the_server() {
    for over in [Over::Stdio, Over::Http] {
        // `: keep-alive\n\n` every 15 s: four a minute, and a margin.
        let why = ended_after(over, &Input::Skipped(": keep-alive\n\n".len()), 40);
        assert!(why.is_none(), "{over:?}: {why:?}");
        // 17 MiB of `:x` lines.
        let why = ended_after(over, &Input::Skipped(1024 * 1024), 17);
        assert!(
            matches!(&why, Some(ClientError::Protocol(words)) if words.contains("16 MiB")),
            "{over:?}: {why:?}"
        );
    }
}
