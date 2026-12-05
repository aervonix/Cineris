//! Fake remote servers of both eras, for tests: an in-memory
//! [`Connector`] and [`Link`] that answer the client's HTTP requests as a
//! server of the era would, with no socket. A test changes the answer to
//! the next request of a method ([`FakeHttp::once`]), keeps a stream open
//! and sends on it ([`End::Hold`], [`FakeHttp::push`]), ends or breaks it,
//! and reads back every request with its headers ([`FakeHttp::seen`]).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cineris_tools::{BoxFuture, Json};
use serde_json::json;
use tokio::sync::{mpsc, watch};

use crate::http::{
    Body, Connector, Event, Events, HttpError, Link, Method, Reach, Request, Response,
};
use crate::transport::lock;

/// How a stream of events ends once its queued events are sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The server ends it.
    Close,
    /// It breaks.
    Break,
    /// It stays open: the test sends on it, and ends or breaks it.
    Hold,
}

/// One answer of the fake.
#[derive(Debug, Clone)]
pub enum FakeReply {
    /// A JSON body with this status.
    Json(u16, Json),
    /// A stream of these messages, then its end.
    Events(Vec<Json>, End),
    /// A body of another type, with this status.
    Status(u16, String),
    /// No connection.
    Unreachable,
    /// Sent, and broken before a response.
    Broken,
    /// Refused by the rules (a redirect).
    Refused(String),
}

impl FakeReply {
    /// A 200 answering `seen` with `result`.
    #[must_use]
    pub fn answer(seen: &Seen, result: Json) -> Self {
        Self::Json(
            200,
            json!({"jsonrpc": "2.0", "id": seen.id(), "result": result}),
        )
    }

    /// A response of `status` whose body is a JSON-RPC error answering
    /// `seen`.
    #[must_use]
    pub fn error(seen: &Seen, status: u16, code: i64) -> Self {
        Self::Json(
            status,
            json!({"jsonrpc": "2.0", "id": seen.id(), "error": {"code": code, "message": "no"}}),
        )
    }
}

/// A request the fake received.
#[derive(Debug, Clone)]
pub struct Seen {
    /// Its HTTP method.
    pub method: Method,
    /// Its headers.
    pub headers: Vec<(String, String)>,
    /// Its body, read as JSON (null when it had none).
    pub body: Json,
}

impl Seen {
    /// A header's value, by name in any case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The JSON-RPC method it carried: `GET` and `DELETE` for those.
    #[must_use]
    pub fn rpc(&self) -> &str {
        match self.method {
            Method::Get => "GET",
            Method::Delete => "DELETE",
            Method::Post => self
                .body
                .get("method")
                .and_then(Json::as_str)
                .unwrap_or("(answer)"),
        }
    }

    /// The JSON-RPC id it carried.
    #[must_use]
    pub fn id(&self) -> Json {
        self.body.get("id").cloned().unwrap_or(Json::Null)
    }
}

type Once = Box<dyn FnOnce(&Seen) -> FakeReply + Send>;
type Sender = mpsc::UnboundedSender<Result<Event, HttpError>>;

struct Inner {
    /// The legacy revision it speaks, or `None` for a modern server.
    legacy: Option<String>,
    tools: Mutex<Vec<Json>>,
    list_changed: bool,
    seen: Mutex<Vec<Seen>>,
    count: watch::Sender<usize>,
    once: Mutex<Vec<(String, Once)>>,
    streams: Mutex<Vec<(String, Sender)>>,
    sessions: AtomicUsize,
    live: Mutex<Option<String>>,
    no_get: bool,
    requests_on_list: bool,
    opens: Mutex<Vec<(String, String, Reach)>>,
    refuse: Mutex<Option<String>>,
    next_session: Mutex<Option<String>>,
}

/// A fake remote server. Clones are one server.
#[derive(Clone)]
pub struct FakeHttp {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for FakeHttp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeHttp")
            .field("legacy", &self.inner.legacy)
            .finish_non_exhaustive()
    }
}

impl FakeHttp {
    fn new(legacy: Option<&str>, list_changed: bool, no_get: bool, requests: bool) -> Self {
        Self {
            inner: Arc::new(Inner {
                legacy: legacy.map(str::to_owned),
                tools: Mutex::new(Vec::new()),
                list_changed,
                seen: Mutex::new(Vec::new()),
                count: watch::channel(0).0,
                once: Mutex::new(Vec::new()),
                streams: Mutex::new(Vec::new()),
                sessions: AtomicUsize::new(0),
                live: Mutex::new(None),
                no_get,
                requests_on_list: requests,
                opens: Mutex::new(Vec::new()),
                refuse: Mutex::new(None),
                next_session: Mutex::new(None),
            }),
        }
    }

    /// A modern server, which says it tells of changes when `list_changed`.
    #[must_use]
    pub fn modern(list_changed: bool) -> Self {
        Self::new(None, list_changed, true, false)
    }

    /// A legacy server of `version` with a GET stream; `requests` puts a
    /// `ping` and a request the client does not offer on the stream of
    /// each listing, before its answer.
    #[must_use]
    pub fn legacy(version: &str, requests: bool) -> Self {
        Self::new(Some(version), true, false, requests)
    }

    /// A legacy server that answers GET with 405.
    #[must_use]
    pub fn legacy_without_stream(version: &str) -> Self {
        Self::new(Some(version), false, true, false)
    }

    /// Sets its tools.
    pub fn set_tools(&self, tools: Vec<Json>) {
        *lock(&self.inner.tools) = tools;
    }

    /// Refuses every connection with `words`, as the rules would.
    pub fn refuse(&self, words: &str) {
        *lock(&self.inner.refuse) = Some(words.to_owned());
    }

    /// Answers the next request of `rpc` (a JSON-RPC method, or `GET`) with
    /// what `reply` makes of it.
    pub fn once(&self, rpc: &str, reply: impl FnOnce(&Seen) -> FakeReply + Send + 'static) {
        lock(&self.inner.once).push((rpc.to_owned(), Box::new(reply)));
    }

    /// Ends the legacy session: the next request on it gets 404.
    pub fn expire(&self) {
        lock(&self.inner.live).take();
    }

    /// Every request received, in order.
    #[must_use]
    pub fn seen(&self) -> Vec<Seen> {
        lock(&self.inner.seen).clone()
    }

    /// The requests of `rpc` received, in order.
    #[must_use]
    pub fn of(&self, rpc: &str) -> Vec<Seen> {
        self.seen()
            .into_iter()
            .filter(|seen| seen.rpc() == rpc)
            .collect()
    }

    /// Each connection opened: the server's name, the URL and the reach.
    #[must_use]
    pub fn opens(&self) -> Vec<(String, String, Reach)> {
        lock(&self.inner.opens).clone()
    }

    /// Completes when `ready` holds, asked after each request.
    pub async fn wait_until(&self, ready: impl Fn(&Self) -> bool) {
        let mut count = self.inner.count.subscribe();
        while !ready(self) {
            if count.changed().await.is_err() {
                return;
            }
        }
    }

    /// Completes once `count` requests of `rpc` have come.
    pub async fn wait_for(&self, rpc: &str, count: usize) {
        self.wait_until(|server| server.of(rpc).len() >= count)
            .await;
    }

    /// Sends `message` on the last stream of `rpc` held open.
    pub fn push(&self, rpc: &str, message: &Json) {
        if let Some((_, sender)) = lock(&self.inner.streams)
            .iter()
            .rev()
            .find(|(of, _)| of == rpc)
        {
            let _sent = sender.send(Ok(Event::Data(message.to_string())));
        }
    }

    /// Sends `error` on the last stream of `rpc` held open.
    pub fn fail(&self, rpc: &str, error: HttpError) {
        if let Some((_, sender)) = lock(&self.inner.streams)
            .iter()
            .rev()
            .find(|(of, _)| of == rpc)
        {
            let _sent = sender.send(Err(error));
        }
    }

    /// Sends `data` as it is, an event's data, on the last stream of `rpc`
    /// held open.
    pub fn push_data(&self, rpc: &str, data: &str) {
        if let Some((_, sender)) = lock(&self.inner.streams)
            .iter()
            .rev()
            .find(|(of, _)| of == rpc)
        {
            let _sent = sender.send(Ok(Event::Data(data.to_owned())));
        }
    }

    /// Sends `bytes` of lines that carry no event (comments, blank lines)
    /// on the last stream of `rpc` held open, as the harness's HTTP reports
    /// them.
    pub fn push_skipped(&self, rpc: &str, bytes: usize) {
        if let Some((_, sender)) = lock(&self.inner.streams)
            .iter()
            .rev()
            .find(|(of, _)| of == rpc)
        {
            let _sent = sender.send(Ok(Event::Skipped(bytes)));
        }
    }

    /// Names the next legacy session `id`.
    pub fn next_session(&self, id: &str) {
        *lock(&self.inner.next_session) = Some(id.to_owned());
    }

    /// Ends the last stream of `rpc` held open, or breaks it.
    pub fn end(&self, rpc: &str, broken: bool) {
        let mut streams = lock(&self.inner.streams);
        if let Some(index) = streams.iter().rposition(|(of, _)| of == rpc) {
            let (_, sender) = streams.remove(index);
            if broken {
                let _sent = sender.send(Err(HttpError::Broken("the stream broke".to_owned())));
            }
        }
    }

    /// Completes when the client has dropped the last stream of `rpc` held
    /// open: how a modern client cancels.
    pub async fn dropped(&self, rpc: &str) {
        let sender = lock(&self.inner.streams)
            .iter()
            .rev()
            .find(|(of, _)| of == rpc)
            .map(|(_, sender)| sender.clone());
        if let Some(sender) = sender {
            sender.closed().await;
        }
    }

    fn reply(&self, seen: &Seen) -> (FakeReply, Vec<(String, String)>) {
        let rpc = seen.rpc().to_owned();
        let scripted = {
            let mut once = lock(&self.inner.once);
            once.iter()
                .position(|(of, _)| *of == rpc)
                .map(|index| once.remove(index).1)
        };
        if let Some(reply) = scripted {
            return (reply(seen), Vec::new());
        }
        match &self.inner.legacy {
            None => (self.modern_reply(seen, &rpc), Vec::new()),
            Some(version) => self.legacy_reply(seen, &rpc, version),
        }
    }

    fn modern_reply(&self, seen: &Seen, rpc: &str) -> FakeReply {
        let meta = seen
            .body
            .pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion")
            .and_then(Json::as_str);
        if seen.method != Method::Post {
            return FakeReply::Status(405, String::new());
        }
        if meta.is_none() || seen.header("mcp-protocol-version") != meta {
            return FakeReply::error(seen, 400, -32020);
        }
        if seen.header("mcp-method") != Some(rpc) {
            return FakeReply::error(seen, 400, -32020);
        }
        match rpc {
            "server/discover" => FakeReply::answer(
                seen,
                json!({"supportedVersions": ["2026-07-28"],
                       "capabilities": {"tools": {"listChanged": self.inner.list_changed}},
                       "_meta": {"io.modelcontextprotocol/serverInfo": {"name": "fake-http"}}}),
            ),
            "tools/list" => FakeReply::Events(
                vec![json!({"jsonrpc": "2.0", "id": seen.id(), "result": {
                    "tools": lock(&self.inner.tools).clone(), "resultType": "complete"}})],
                End::Close,
            ),
            "tools/call" => self.called(seen),
            "subscriptions/listen" => FakeReply::Events(
                vec![
                    json!({"jsonrpc": "2.0", "method": "notifications/subscriptions/acknowledged",
                    "params": {"_meta": {"io.modelcontextprotocol/subscriptionId": seen.id()},
                               "notifications": {"toolsListChanged": true}}}),
                ],
                End::Hold,
            ),
            _ => FakeReply::error(seen, 404, -32601),
        }
    }

    fn legacy_reply(
        &self,
        seen: &Seen,
        rpc: &str,
        version: &str,
    ) -> (FakeReply, Vec<(String, String)>) {
        if rpc == "initialize" {
            let number = self.inner.sessions.fetch_add(1, Ordering::SeqCst) + 1;
            let session = lock(&self.inner.next_session)
                .take()
                .unwrap_or_else(|| format!("session-{number}"));
            *lock(&self.inner.live) = Some(session.clone());
            let reply = FakeReply::answer(
                seen,
                json!({"protocolVersion": version,
                       "capabilities": {"tools": {"listChanged": self.inner.list_changed}},
                       "serverInfo": {"name": "fake-http"}}),
            );
            return (reply, vec![("mcp-session-id".to_owned(), session)]);
        }
        if rpc == "server/discover" {
            return (
                FakeReply::Status(400, "Bad Request: no valid session".to_owned()),
                Vec::new(),
            );
        }
        let live = lock(&self.inner.live).clone();
        match seen.header("mcp-session-id") {
            Some(session) if live.as_deref() == Some(session) => {}
            Some(_) => {
                return (
                    FakeReply::Status(404, "no such session".to_owned()),
                    Vec::new(),
                );
            }
            None => return (FakeReply::Status(400, "no session".to_owned()), Vec::new()),
        }
        let reply = match rpc {
            "GET" if self.inner.no_get => FakeReply::Status(405, String::new()),
            "GET" => FakeReply::Events(Vec::new(), End::Hold),
            "DELETE" => FakeReply::Status(200, String::new()),
            "tools/list" => {
                let mut messages = Vec::new();
                if self.inner.requests_on_list {
                    messages.push(json!({"jsonrpc": "2.0", "id": "ping-1", "method": "ping"}));
                    messages.push(json!({"jsonrpc": "2.0", "id": 7, "method": "roots/list"}));
                }
                messages.push(json!({"jsonrpc": "2.0", "id": seen.id(),
                    "result": {"tools": lock(&self.inner.tools).clone()}}));
                FakeReply::Events(messages, End::Close)
            }
            "tools/call" => self.called(seen),
            _ if seen.body.get("id").is_none() || seen.body.get("method").is_none() => {
                FakeReply::Status(202, String::new())
            }
            _ => FakeReply::error(seen, 200, -32601),
        };
        (reply, Vec::new())
    }

    /// A call's answer: the tool's name and its arguments, as text.
    fn called(&self, seen: &Seen) -> FakeReply {
        let name = seen
            .body
            .pointer("/params/name")
            .cloned()
            .unwrap_or_default();
        let arguments = seen
            .body
            .pointer("/params/arguments")
            .cloned()
            .unwrap_or_default();
        FakeReply::answer(
            seen,
            json!({"content": [{"type": "text", "text": format!("{name} {arguments}")}],
                   "resultType": "complete"}),
        )
    }

    fn respond(
        &self,
        rpc: String,
        reply: FakeReply,
        headers: Vec<(String, String)>,
    ) -> Result<Response, HttpError> {
        let (status, body) = match reply {
            FakeReply::Unreachable => {
                return Err(HttpError::Connect("it could not be reached".to_owned()));
            }
            FakeReply::Broken => return Err(HttpError::Broken("the connection broke".to_owned())),
            FakeReply::Refused(words) => return Err(HttpError::Refused(words)),
            FakeReply::Json(status, body) => (status, Body::Json(body.to_string().into_bytes())),
            FakeReply::Status(status, text) => (status, Body::Other(text.into_bytes())),
            FakeReply::Events(messages, end) => {
                let (sender, receiver) = mpsc::unbounded_channel();
                if end == End::Hold {
                    lock(&self.inner.streams).push((rpc, sender));
                }
                let events = FakeEvents {
                    queue: messages.iter().map(Json::to_string).collect(),
                    receiver,
                    end,
                };
                (200, Body::Events(Box::new(events)))
            }
        };
        Ok(Response {
            status,
            headers,
            body,
        })
    }
}

struct FakeEvents {
    queue: VecDeque<String>,
    receiver: mpsc::UnboundedReceiver<Result<Event, HttpError>>,
    end: End,
}

impl Events for FakeEvents {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Event, HttpError>>> {
        Box::pin(async move {
            if let Some(data) = self.queue.pop_front() {
                return Some(Ok(Event::Data(data)));
            }
            match self.end {
                End::Close => None,
                End::Break => Some(Err(HttpError::Broken("the stream broke".to_owned()))),
                End::Hold => self.receiver.recv().await,
            }
        })
    }
}

impl Link for FakeHttp {
    fn send(&self, request: Request) -> BoxFuture<'_, Result<Response, HttpError>> {
        Box::pin(async move {
            let seen = Seen {
                method: request.method,
                headers: request.headers,
                body: serde_json::from_slice(&request.body).unwrap_or(Json::Null),
            };
            lock(&self.inner.seen).push(seen.clone());
            let (reply, headers) = self.reply(&seen);
            let response = self.respond(seen.rpc().to_owned(), reply, headers);
            self.inner.count.send_modify(|count| *count += 1);
            response
        })
    }
}

impl Connector for FakeHttp {
    fn open<'a>(
        &'a self,
        server: &'a str,
        url: &'a str,
        reach: Reach,
    ) -> BoxFuture<'a, Result<Arc<dyn Link>, HttpError>> {
        Box::pin(async move {
            lock(&self.inner.opens).push((server.to_owned(), url.to_owned(), reach));
            if let Some(words) = lock(&self.inner.refuse).clone() {
                return Err(HttpError::Refused(words));
            }
            Ok(Arc::new(self.clone()) as Arc<dyn Link>)
        })
    }
}
