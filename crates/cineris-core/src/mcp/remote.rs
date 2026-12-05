//! Remote MCP servers: the harness's HTTP given to `cineris-mcp`, and a
//! server's headers resolved when it connects (`docs/architecture/13-mcp.md`,
//! "Remote servers"; `docs/steps/30/answered.md`, points 3.4 and 3.8).
//!
//! - **HTTP** is `cineris-llm`'s [`McpHttp`]: the URL and every address
//!   checked, the connection pinned, no redirect, no proxy, the fetch
//!   client's TLS check. This module only carries it over `cineris-mcp`'s
//!   seam ([`Connector`]).
//! - **A header's value** comes from its source as the connection is made:
//!   a user's entry may name any variable but a provider's key, one
//!   `shell.env_remove` keeps from commands, or one of the harness's own
//!   (`CINERIS_…`); a project's entry only the one variable named for the
//!   server and the header ([`cineris_config::mcp::project_header_variable`]).
//!   A variable that is not set refuses the start, naming it.
//! - **Every value resolved goes to the session's secret filter** by value,
//!   a literal's too, before anything is sent: a server that echoes one has
//!   it masked, and an error body shown is put through the filter.

use std::ffi::{OsStr, OsString};
use std::sync::{Arc, PoisonError};

use cineris_base::{Secret, SharedTimer, child_env, in_code};
use cineris_llm::mcp_http::{
    McpBody, McpEvent, McpEvents, McpHttp, McpHttpError, McpLink, McpMethod, McpReach,
};
use cineris_mcp::http::{
    Body, Connector, Event, Events, HttpError, HttpServer, Link, Method, Reach, Request, Response,
};
use cineris_mcp::{ClientError, ClientOptions, Era, HttpClient, Launch, Origin, ServerDefinition};
use cineris_tools::BoxFuture;

use crate::provider::SharedFilter;

/// What a session's remote servers are connected with.
#[derive(Clone)]
pub(crate) struct Remote {
    /// The harness's HTTP, or a test's.
    pub(crate) connector: Arc<dyn Connector>,
    /// The environment a header's value is read from.
    pub(crate) inherited: Vec<(OsString, OsString)>,
    /// The variables no header takes besides the providers' keys: those
    /// the harness took a credential from, and `shell.env_remove`'s.
    pub(crate) withheld: Vec<String>,
    /// The session's secret filter.
    pub(crate) filter: SharedFilter,
}

impl Remote {
    /// The harness's own HTTP.
    pub(crate) fn system() -> Arc<dyn Connector> {
        Arc::new(Harness(McpHttp::system()))
    }
}

/// Connects the remote server `definition`, speaking `known`'s era at once
/// when there is one.
pub(crate) async fn connect(
    definition: &ServerDefinition,
    remote: &Remote,
    known: Option<Era>,
    timer: SharedTimer,
    options: ClientOptions,
) -> Result<HttpClient, ClientError> {
    let headers = resolve(
        definition,
        &remote.inherited,
        &remote.withheld,
        cfg!(windows),
    )
    .map_err(ClientError::NotStarted)?;
    {
        let mut filter = remote
            .filter
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        // The value, and the credential after its scheme word, which a
        // server may echo alone.
        for (_, value) in &headers {
            for part in cineris_mcp::http::secret_parts(value.expose()) {
                filter.add_value(&Secret::new(part));
            }
        }
    }
    let filter = Arc::clone(&remote.filter);
    let server = HttpServer {
        connector: Arc::clone(&remote.connector),
        headers,
        redact: Arc::new(move |text: &str| {
            filter
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .redact(text)
                .into_owned()
        }),
    };
    HttpClient::connect(definition, server, timer, options, known).await
}

/// The values of a remote entry's headers, from their sources.
pub(crate) fn resolve(
    definition: &ServerDefinition,
    inherited: &[(OsString, OsString)],
    withheld: &[String],
    windows: bool,
) -> Result<Vec<(String, Secret)>, String> {
    let Launch::Remote { headers, .. } = &definition.launch else {
        return Ok(Vec::new());
    };
    let project = definition.origin != Origin::User;
    let mut resolved = Vec::with_capacity(headers.len());
    for header in headers {
        let shown = in_code(&header.name);
        let value = match &header.value {
            cineris_mcp::ValueSource::Literal(value) => value.clone(),
            cineris_mcp::ValueSource::Env(source) => {
                let from = in_code(source);
                let derived =
                    cineris_config::mcp::project_header_variable(&definition.name, &header.name);
                if project && *source != derived {
                    return Err(format!(
                        "its header `{shown}` takes its value from `{from}`, and a project's \
                         server takes a header only from `{derived}`"
                    ));
                }
                let own = source
                    .get(..8)
                    .is_some_and(|start| start.eq_ignore_ascii_case("CINERIS_"));
                if child_env::is_withheld(OsStr::new(source), withheld, windows)
                    || (own && !project)
                {
                    return Err(format!(
                        "its header `{shown}` would take its value from `{from}`, a provider's \
                         key, one of the harness's own or one `shell.env_remove` keeps from \
                         commands, and no server is given one"
                    ));
                }
                let found = inherited.iter().find(|(name, _)| {
                    name.to_str().is_some_and(|name| {
                        if windows {
                            name.eq_ignore_ascii_case(source)
                        } else {
                            name == source
                        }
                    })
                });
                let Some((_, value)) = found else {
                    return Err(format!(
                        "its header `{shown}` takes its value from `{from}`, which is not set"
                    ));
                };
                let Some(text) = value.to_str() else {
                    return Err(format!(
                        "its header `{shown}` takes its value from `{from}`, which is not text"
                    ));
                };
                Secret::new(text)
            }
        };
        resolved.push((header.name.clone(), value));
    }
    Ok(resolved)
}

/// The harness's HTTP, over `cineris-mcp`'s seam.
struct Harness(McpHttp);

impl Connector for Harness {
    fn open<'a>(
        &'a self,
        server: &'a str,
        url: &'a str,
        reach: Reach,
    ) -> BoxFuture<'a, Result<Arc<dyn Link>, HttpError>> {
        Box::pin(async move {
            let reach = match reach {
                Reach::User => McpReach::User,
                Reach::Project => McpReach::Project,
            };
            let link = self.0.open(server, url, reach).await.map_err(error)?;
            Ok(Arc::new(Over(link)) as Arc<dyn Link>)
        })
    }
}

struct Over(McpLink);

impl Link for Over {
    fn send(&self, request: Request) -> BoxFuture<'_, Result<Response, HttpError>> {
        Box::pin(async move {
            let method = match request.method {
                Method::Post => McpMethod::Post,
                Method::Get => McpMethod::Get,
                Method::Delete => McpMethod::Delete,
            };
            let response = self
                .0
                .send(method, &request.headers, request.body)
                .await
                .map_err(error)?;
            Ok(Response {
                status: response.status,
                headers: response.headers,
                body: match response.body {
                    McpBody::Json(bytes) => Body::Json(bytes),
                    McpBody::Other(bytes) => Body::Other(bytes),
                    McpBody::Events(events) => Body::Events(Box::new(EventsOver(events))),
                },
            })
        })
    }
}

struct EventsOver(Box<McpEvents>);

impl Events for EventsOver {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Event, HttpError>>> {
        Box::pin(async move {
            self.0.next().await.map(|event| match event {
                Ok(McpEvent::Data(data)) => Ok(Event::Data(data)),
                Ok(McpEvent::Skipped(bytes)) => Ok(Event::Skipped(bytes)),
                Err(failed) => Err(error(failed)),
            })
        })
    }
}

fn error(error: McpHttpError) -> HttpError {
    match error {
        McpHttpError::Refused(words) => HttpError::Refused(words),
        McpHttpError::Unsendable(words) => HttpError::Unsendable(words),
        McpHttpError::Connect(words) => HttpError::Connect(words),
        McpHttpError::Broken(words) => HttpError::Broken(words),
        McpHttpError::TooLarge(words) => HttpError::TooLarge(words),
    }
}

#[cfg(test)]
mod tests {
    use cineris_mcp::{EnvEntry, Expose, ValueSource};

    use super::*;

    fn server(origin: Origin, headers: Vec<(&str, ValueSource)>) -> ServerDefinition {
        ServerDefinition {
            name: "tracker".to_owned(),
            origin,
            launch: Launch::Remote {
                url: "https://tracker.example/mcp".to_owned(),
                headers: headers
                    .into_iter()
                    .map(|(name, value)| EnvEntry {
                        name: name.to_owned(),
                        value,
                    })
                    .collect(),
            },
            description: None,
            enabled: true,
            expose: Expose::Search,
            tools: None,
            deny_tools: Vec::new(),
            start_timeout: std::time::Duration::from_secs(10),
            call_timeout: std::time::Duration::from_secs(60),
        }
    }

    /// A JSON reply of the scripted server.
    fn json_reply(body: &serde_json::Value) -> cineris_testkit::ServerReply {
        cineris_testkit::ServerReply::status(200)
            .header("content-type", "application/json")
            .send(body.to_string())
    }

    /// One call whose arguments the harness's HTTP will not carry as
    /// headers fails alone, before it is sent, and the server's other
    /// tools go on (the review of step 30, finding 3): an argument longer
    /// than a header may carry, named with the limit, and a tool whose
    /// annotated arguments come to more headers than a request may hold.
    #[test]
    fn a_call_whose_headers_cannot_be_sent_fails_alone_and_the_connection_stands() {
        use cineris_mcp::{Client, ClientError};
        use cineris_testkit::{FakeClock, FakeTimer, SseServer};
        use serde_json::json;

        let local = SseServer::start();
        let wide: serde_json::Map<String, serde_json::Value> = (0..60)
            .map(|index| {
                (
                    format!("p{index}"),
                    json!({"type": "string", "x-mcp-header": format!("P{index}")}),
                )
            })
            .collect();
        local.push(json_reply(&json!({"jsonrpc": "2.0", "id": 1, "result": {
            "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {"listChanged": false}}}})));
        local.push(json_reply(&json!({"jsonrpc": "2.0", "id": 2, "result": {
        "resultType": "complete",
        "tools": [
            {"name": "search", "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string", "x-mcp-header": "Query"}}}},
            {"name": "wide", "inputSchema": {"type": "object", "properties": wide}},
            {"name": "other", "inputSchema": {"type": "object"}}
        ]}})));
        // Each call takes an id, sent or not.
        for id in [4, 6] {
            local.push(json_reply(&json!({"jsonrpc": "2.0", "id": id, "result": {
                "resultType": "complete", "content": [{"type": "text", "text": "done"}]}})));
        }
        let mut definition = server(Origin::User, Vec::new());
        if let Launch::Remote { url, .. } = &mut definition.launch {
            *url = local.url("/mcp");
        }
        let remote = Remote {
            connector: Remote::system(),
            inherited: Vec::new(),
            withheld: Vec::new(),
            filter: Arc::new(std::sync::RwLock::new(cineris_base::SecretFilter::new())),
        };
        let timer: SharedTimer = Arc::new(FakeTimer::manual(&FakeClock::default()));
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let client = connect(&definition, &remote, None, timer, ClientOptions::default())
                    .await
                    .unwrap();
                let cancel = cineris_base::CancelToken::new();
                assert_eq!(client.list_tools(&cancel).await.unwrap().len(), 3);

                // 70,000 characters: an ordinary long argument.
                let query = "q".repeat(70_000);
                let long = client
                    .call("search", json!({"query": query}), &cancel)
                    .await;
                let Err(ClientError::NotSent(words)) = &long else {
                    panic!("the long argument's call: {long:?}");
                };
                assert!(
                    words.contains("`query`") && words.contains("Mcp-Param-Query"),
                    "{words}"
                );
                assert!(
                    words.contains("70000 bytes") && words.contains("8192"),
                    "{words}"
                );
                let other = client.call("other", json!({}), &cancel).await;
                assert!(other.is_ok(), "after the long argument: {other:?}");

                // Sixty annotated arguments, and the request's own headers:
                // more than a request may hold.
                let arguments: serde_json::Map<String, serde_json::Value> = (0..60)
                    .map(|index| (format!("p{index}"), json!("v")))
                    .collect();
                let many = client.call("wide", json!(arguments), &cancel).await;
                assert!(
                    matches!(&many, Err(ClientError::NotSent(words)) if words.contains("headers")),
                    "the many headers' call: {many:?}"
                );
                let other = client.call("other", json!({}), &cancel).await;
                assert!(other.is_ok(), "after the many headers: {other:?}");
                client.shutdown().await;
            });
        // The two calls that could not be sent never reached the server.
        let methods: Vec<Option<String>> = local
            .requests()
            .iter()
            .map(|request| request.header("mcp-name").map(str::to_owned))
            .collect();
        assert_eq!(
            methods,
            [
                None,
                None,
                Some("other".to_owned()),
                Some("other".to_owned())
            ]
        );
    }

    /// An answer's stream that sends nothing but comments is charged their
    /// bytes, through the harness's HTTP, and past the minute's 16 MiB the
    /// server is ended as misbehaving (the review of step 30, finding 7).
    #[test]
    fn a_stream_of_comments_is_charged_and_ends_the_server_past_the_allowance() {
        use cineris_mcp::{Client, ClientError};
        use cineris_testkit::{FakeClock, FakeTimer, ServerReply, SseServer};
        use serde_json::json;

        let local = SseServer::start();
        local.push(json_reply(&json!({"jsonrpc": "2.0", "id": 1, "result": {
            "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {"listChanged": false}}}})));
        local.push(json_reply(&json!({"jsonrpc": "2.0", "id": 2, "result": {
            "resultType": "complete",
            "tools": [{"name": "slow", "inputSchema": {"type": "object"}}]}})));
        // 17 lines of 1 MiB of comment, then the answer.
        let comment = format!(":{}\n", "x".repeat(1024 * 1024 - 2));
        let answer =
            r#"data: {"jsonrpc":"2.0","id":3,"result":{"resultType":"complete","content":[]}}"#;
        local.push(ServerReply::sse().send(format!("{}{answer}\n\n", comment.repeat(17))));
        let mut definition = server(Origin::User, Vec::new());
        if let Launch::Remote { url, .. } = &mut definition.launch {
            *url = local.url("/mcp");
        }
        let remote = Remote {
            connector: Remote::system(),
            inherited: Vec::new(),
            withheld: Vec::new(),
            filter: Arc::new(std::sync::RwLock::new(cineris_base::SecretFilter::new())),
        };
        let timer: SharedTimer = Arc::new(FakeTimer::manual(&FakeClock::default()));
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let client = connect(&definition, &remote, None, timer, ClientOptions::default())
                    .await
                    .unwrap();
                let cancel = cineris_base::CancelToken::new();
                client.list_tools(&cancel).await.unwrap();
                let called = client.call("slow", json!({}), &cancel).await;
                assert!(
                    matches!(&called, Err(ClientError::Protocol(words)) if words.contains("16 MiB")),
                    "{called:?}"
                );
                assert!(matches!(client.closed().await, ClientError::Protocol(_)));
            });
    }

    fn env(name: &str) -> ValueSource {
        ValueSource::Env(name.to_owned())
    }

    /// The harness's own HTTP, end to end against a server on the loopback
    /// interface: the exchange, the headers, and the literal value given to
    /// the filter.
    #[test]
    fn the_harnesss_http_carries_a_modern_exchange_and_its_credential_is_masked() {
        use cineris_testkit::{FakeClock, FakeTimer, ServerReply, SseServer};

        let local = SseServer::start();
        local.push(
            ServerReply::status(200)
                .header("content-type", "application/json")
                .send(
                    r#"{"jsonrpc":"2.0","id":1,"result":{"supportedVersions":["2026-07-28"],"capabilities":{}}}"#,
                ),
        );
        local.push(ServerReply::sse().send(
            "data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[{\"name\":\"a\",\"inputSchema\":{\"type\":\"object\"}}]}}\n\n",
        ));
        let mut definition = server(
            Origin::User,
            vec![(
                "Authorization",
                ValueSource::Literal(Secret::new("Bearer literal-token-0123456789")),
            )],
        );
        if let Launch::Remote { url, .. } = &mut definition.launch {
            *url = local.url("/mcp");
        }
        let remote = Remote {
            connector: Remote::system(),
            inherited: Vec::new(),
            withheld: Vec::new(),
            filter: Arc::new(std::sync::RwLock::new(cineris_base::SecretFilter::new())),
        };
        let timer: SharedTimer = Arc::new(FakeTimer::manual(&FakeClock::default()));
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let client = connect(&definition, &remote, None, timer, ClientOptions::default())
                    .await
                    .unwrap();
                let tools =
                    cineris_mcp::Client::list_tools(&client, &cineris_base::CancelToken::new())
                        .await
                        .unwrap();
                assert_eq!(tools[0].name, "a");
                cineris_mcp::Client::shutdown(&client).await;
            });
        let requests = local.requests();
        let methods: Vec<Option<&str>> = requests
            .iter()
            .map(|request| request.header("mcp-method"))
            .collect();
        assert_eq!(methods, [Some("server/discover"), Some("tools/list")]);
        for request in &requests {
            assert_eq!(
                request.header("authorization"),
                Some("Bearer literal-token-0123456789")
            );
            assert_eq!(request.header("mcp-protocol-version"), Some("2026-07-28"));
        }
        let shown = remote
            .filter
            .read()
            .unwrap()
            .redact("it said Bearer literal-token-0123456789, then literal-token-0123456789")
            .into_owned();
        assert_eq!(shown, "it said [redacted], then [redacted]");
    }

    #[test]
    fn a_header_is_taken_from_its_source_and_a_projects_only_from_its_derived_variable() {
        let inherited: Vec<(OsString, OsString)> = [
            ("TRACKER_AUTH", "Bearer user-token"),
            ("CINERIS_MCP_TRACKER_AUTHORIZATION", "Bearer project-token"),
            ("ANTHROPIC_API_KEY", "sk-ant-key"),
            ("KEPT", "kept"),
        ]
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
        let withheld = vec!["KEPT".to_owned()];
        let values = |definition: &ServerDefinition| {
            resolve(definition, &inherited, &withheld, false).map(|headers| {
                headers
                    .into_iter()
                    .map(|(name, value)| format!("{name}={}", value.expose()))
                    .collect::<Vec<_>>()
            })
        };

        let user = server(
            Origin::User,
            vec![
                ("Authorization", env("TRACKER_AUTH")),
                ("X-Mode", ValueSource::Literal(Secret::new("fast"))),
            ],
        );
        assert_eq!(
            values(&user).unwrap(),
            ["Authorization=Bearer user-token", "X-Mode=fast"]
        );
        for source in [
            "ANTHROPIC_API_KEY",
            "KEPT",
            "CINERIS_MCP_TRACKER_AUTHORIZATION",
        ] {
            let refused = server(Origin::User, vec![("Authorization", env(source))]);
            assert!(values(&refused).is_err(), "{source}");
        }
        let unset = server(Origin::User, vec![("Authorization", env("NOT_SET"))]);
        assert!(values(&unset).unwrap_err().contains("not set"));

        let project = server(
            Origin::ProjectMcpJson,
            vec![("Authorization", env("CINERIS_MCP_TRACKER_AUTHORIZATION"))],
        );
        assert_eq!(
            values(&project).unwrap(),
            ["Authorization=Bearer project-token"]
        );
        let chosen = server(
            Origin::ProjectConfig,
            vec![("Authorization", env("TRACKER_AUTH"))],
        );
        assert!(
            values(&chosen)
                .unwrap_err()
                .contains("CINERIS_MCP_TRACKER_AUTHORIZATION")
        );
    }
}
