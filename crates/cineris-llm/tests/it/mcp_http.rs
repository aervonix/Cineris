//! HTTP for remote MCP servers (`cineris_llm::mcp_http`), against a
//! resolver that answers what each test says and the scripted server on
//! the loopback interface: the addresses refused by kind, the cap on
//! lookups, and a response read by its type, with its caps, and a redirect
//! refused.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::str::FromStr as _;
use std::sync::{Arc, Mutex};

use cineris_llm::mcp_http::{McpBody, McpEvent, McpHttp, McpHttpError, McpMethod, McpReach};
use cineris_llm::{BoxFuture, Resolve};
use cineris_testkit::{ServerReply, SseServer};
use tokio::sync::{Semaphore, watch};

fn run<F: Future>(body: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(body)
}

/// A resolver that answers each name from a table, or waits for its gate
/// first, and counts what is in flight.
#[derive(Debug)]
struct Names {
    table: HashMap<String, Vec<IpAddr>>,
    gate: watch::Sender<bool>,
    flight: Mutex<Flight>,
}

#[derive(Debug, Default)]
struct Flight {
    now: usize,
    most: usize,
    by_name: HashMap<String, usize>,
    most_of_one: usize,
}

impl Names {
    fn new(table: &[(&str, &[&str])], open: bool) -> Arc<Self> {
        Arc::new(Self {
            table: table
                .iter()
                .map(|(name, addresses)| {
                    let addresses = addresses
                        .iter()
                        .map(|address| IpAddr::from_str(address).unwrap())
                        .collect();
                    ((*name).to_owned(), addresses)
                })
                .collect(),
            gate: watch::channel(open).0,
            flight: Mutex::new(Flight::default()),
        })
    }

    fn now(&self) -> usize {
        self.flight.lock().unwrap().now
    }
}

impl Resolve for Names {
    fn resolve<'a>(&'a self, host: &'a str) -> BoxFuture<'a, io::Result<Vec<IpAddr>>> {
        Box::pin(async move {
            {
                let mut flight = self.flight.lock().unwrap();
                flight.now += 1;
                flight.most = flight.most.max(flight.now);
                let of_one = flight.by_name.entry(host.to_owned()).or_default();
                *of_one += 1;
                let of_one = *of_one;
                flight.most_of_one = flight.most_of_one.max(of_one);
            }
            let mut gate = self.gate.subscribe();
            let _ = gate.wait_for(|open| *open).await;
            let mut flight = self.flight.lock().unwrap();
            flight.now -= 1;
            *flight.by_name.get_mut(host).unwrap() -= 1;
            Ok(self.table.get(host).cloned().unwrap_or_default())
        })
    }
}

fn http(names: &Arc<Names>, lookups: usize) -> McpHttp {
    McpHttp::new(
        Arc::clone(names) as Arc<dyn Resolve>,
        Arc::new(Semaphore::new(lookups)),
    )
}

#[test]
fn a_servers_address_is_refused_by_its_kind_and_loopback_only_by_its_name() {
    run(async {
        let names = Names::new(
            &[
                ("meta.example", &["169.254.169.254"]),
                ("link.example", &["fe80::1"]),
                ("group.example", &["224.0.0.1"]),
                ("zero.example", &["0.0.0.0"]),
                ("rebound.example", &["127.0.0.1"]),
                ("lan.example", &["10.0.0.5"]),
                ("mixed.example", &["93.184.216.34", "169.254.169.254"]),
                ("good.example", &["93.184.216.34"]),
                ("localhost", &["127.0.0.1"]),
            ],
            true,
        );
        let http = http(&names, 8);
        let refused = [
            ("https://meta.example/mcp", McpReach::User, "metadata"),
            ("https://link.example/mcp", McpReach::User, "link"),
            ("https://group.example/mcp", McpReach::User, "group"),
            ("https://zero.example/mcp", McpReach::User, "unspecified"),
            (
                "https://rebound.example/mcp",
                McpReach::User,
                "unless the URL names this machine",
            ),
            (
                "https://lan.example/mcp",
                McpReach::Project,
                "a project's entry",
            ),
            ("http://lan.example/mcp", McpReach::User, "plain `http`"),
            ("http://10.0.0.5/mcp", McpReach::User, "plain `http`"),
            ("https://mixed.example/mcp", McpReach::User, "metadata"),
            (
                "https://user:pass@good.example/mcp",
                McpReach::User,
                "user name",
            ),
            ("ftp://good.example/mcp", McpReach::User, "scheme"),
        ];
        for (url, reach, words) in refused {
            match http.open("server", url, reach).await {
                Err(McpHttpError::Refused(said)) => assert!(said.contains(words), "{url}: {said}"),
                other => panic!("{url}: {other:?}"),
            }
        }
        let allowed = [
            ("https://lan.example/mcp", McpReach::User),
            ("https://10.0.0.5/mcp", McpReach::Project),
            ("https://[fd00::1]/mcp", McpReach::Project),
            ("https://good.example/mcp", McpReach::Project),
            ("http://localhost:9/mcp", McpReach::Project),
            ("http://127.0.0.1:9/mcp", McpReach::Project),
        ];
        for (url, reach) in allowed {
            assert!(http.open("server", url, reach).await.is_ok(), "{url}");
        }
        // `localhost` that resolves off this machine: plain `http` reaches
        // only loopback, whatever the reach allows.
        let elsewhere = self::http(&Names::new(&[("localhost", &["10.0.0.1"])], true), 8);
        match elsewhere
            .open("server", "http://localhost:9/mcp", McpReach::User)
            .await
        {
            Err(McpHttpError::Refused(said)) => assert!(said.contains("plain `http`"), "{said}"),
            other => panic!("{other:?}"),
        }
    });
}

#[test]
fn lookups_are_one_at_a_time_a_server_and_eight_in_the_process() {
    run(async {
        let names = Names::new(&[], false);
        let http = Arc::new(http(&names, 8));
        let mut opens = Vec::new();
        // `s0` twice, first: its second lookup comes while the process has
        // places left, so only the server's own cap holds it back.
        for index in 0..12 {
            let server = format!("s{}", index.max(1) - 1);
            let http = Arc::clone(&http);
            opens.push(tokio::spawn(async move {
                let url = format!("https://{server}.example/mcp");
                http.open(&server, &url, McpReach::User).await.map(drop)
            }));
        }
        while names.now() < 8 {
            tokio::task::yield_now().await;
        }
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
        // Given up while it waits: its lookup still holds its place.
        for open in &opens {
            open.abort();
        }
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
        assert_eq!(names.now(), 8);
        let late = {
            let http = Arc::clone(&http);
            tokio::spawn(async move {
                http.open("late", "https://late.example/mcp", McpReach::User)
                    .await
                    .map(drop)
            })
        };
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
        assert_eq!(names.now(), 8, "the ninth waits");
        names.gate.send_replace(true);
        let _ = late.await.unwrap();
        let flight = names.flight.lock().unwrap();
        assert_eq!(flight.most, 8);
        assert_eq!(flight.most_of_one, 1, "one at a time a server");
    });
}

#[test]
fn a_response_is_read_by_its_type_with_its_caps_and_a_redirect_is_refused() {
    run(async {
        let server = SseServer::start();
        let big = "x".repeat(4 * 1024 * 1024 + 1);
        server.push(
            ServerReply::status(200)
                .header("content-type", "application/json; charset=utf-8")
                .send(r#"{"a":1}"#),
        );
        server.push(
            ServerReply::sse().send("data: one\n\n: keep-alive\n\ndata: two\ndata: lines\n\n"),
        );
        server.push(
            ServerReply::status(500)
                .header("content-type", "text/plain")
                .send("e".repeat(70_000)),
        );
        // Kept whole past 256 bytes, for the transport to mask before it
        // cuts.
        let location = format!("https://elsewhere.example/?{}end", "q".repeat(300));
        server.push(ServerReply::status(307).header("location", &location));
        server.push(ServerReply::sse().send(format!("data: {big}\n\n")));
        server.push(
            ServerReply::status(200)
                .header("content-type", "application/json")
                .send(format!("\"{big}\"")),
        );
        let names = Names::new(&[], true);
        let link = http(&names, 8)
            .open("server", &server.url("/mcp"), McpReach::Project)
            .await
            .unwrap();
        let headers = [("Authorization".to_owned(), "Bearer t".to_owned())];
        let send = |body: &str| link.send(McpMethod::Post, &headers, body.as_bytes().to_vec());

        let McpBody::Json(json) = send("{}").await.unwrap().body else {
            panic!("JSON")
        };
        assert_eq!(json, br#"{"a":1}"#);
        let McpBody::Events(mut events) = send("{}").await.unwrap().body else {
            panic!("events")
        };
        let (mut data, mut skipped) = (Vec::new(), 0);
        while let Some(event) = events.next().await {
            match event.unwrap() {
                McpEvent::Data(text) => data.push(text),
                McpEvent::Skipped(bytes) => skipped += bytes,
            }
        }
        assert_eq!(data, ["one", "two\nlines"]);
        // The comment and the blank line after it, which ends no event.
        assert_eq!(skipped, ": keep-alive\n\n".len());
        let response = send("{}").await.unwrap();
        assert_eq!(response.status, 500);
        let McpBody::Other(text) = response.body else {
            panic!("other")
        };
        assert_eq!(text.len(), 66 * 1024);
        let redirect = send("{}").await.unwrap_err();
        assert!(
            matches!(&redirect, McpHttpError::Refused(words) if words.contains(&location)),
            "{redirect:?}"
        );
        let McpBody::Events(mut events) = send("{}").await.unwrap().body else {
            panic!("events")
        };
        assert!(matches!(
            events.next().await,
            Some(Err(McpHttpError::TooLarge(_)))
        ));
        assert!(matches!(send("{}").await, Err(McpHttpError::TooLarge(_))));

        let received = server.requests();
        assert_eq!(received.len(), 6);
        assert_eq!(received[0].method, "POST");
        assert_eq!(received[0].path, "/mcp");
        assert_eq!(received[0].header("authorization"), Some("Bearer t"));
        assert_eq!(received[0].body, b"{}");
    });
}
