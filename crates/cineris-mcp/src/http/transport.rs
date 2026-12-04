//! The Streamable HTTP transport, both eras (`docs/steps/30/answered.md`,
//! points 1 and 3.7; the research notes' sections 2.10 and 3.7).
//!
//! Every message is a POST, answered with one JSON body or a stream of
//! events whose last is the answer. What comes on a stream that is not the
//! answer (a notification, a legacy server's request, a stray) is counted
//! against the server's [`Budget`] and handed to the session, and what the
//! session answers is POSTed back.
//!
//! - **Modern:** each POST carries `MCP-Protocol-Version`, `Mcp-Method`,
//!   and for a call `Mcp-Name` and the tool's `Mcp-Param-*`. A request is
//!   cancelled by dropping its stream. No session, no GET.
//! - **Legacy:** the session's id, once `initialize` gave one, and the
//!   revision agreed go on every request after it. A server's own messages
//!   come on a GET stream, opened again afresh a second after it drops (no
//!   resumption from the last event, and no `2025-11-25` polling, as the
//!   maintainers decided: a response that would only come after a
//!   reconnection fails its request). A 404 with a session is a session
//!   the server ended: a new one is begun with `initialize`, and the
//!   request sent again. A request is cancelled by POSTing
//!   `notifications/cancelled`. The session is deleted at the end.
//! - **A broken stream** fails its request as one that may have run
//!   ([`ClientError::MayHaveRun`]): the session sends a listing again, and
//!   never a call.

use std::collections::HashMap;
use std::future::poll_fn;
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::task::Poll;
use std::time::Duration;

use cineris_base::{Secret, SharedTimer};
use cineris_tools::{BoxFuture, Json};
use serde_json::json;
use tokio::sync::{Semaphore, watch};
use tokio::task::AbortHandle;

use super::headers::{self, ParamHeader};
use super::{Body, ERROR_BODY_CAP, HttpError, Link, Method, Redact, Request, Response};
use crate::client::{ClientError, Era};
use crate::jsonrpc::{self, Answer, Decoded, Message, RpcError};
use crate::session::LISTEN_AGAIN;
use crate::transport::{BUDGET_WINDOW, Budget, Ending, SharedInbound, Transport, lock};

/// What a POST accepts.
const ACCEPT_BOTH: &str = "application/json, text/event-stream";

/// The first revision whose requests carry `MCP-Protocol-Version`.
const VERSION_HEADER_SINCE: &str = "2025-06-18";

/// The one revision whose servers may send a batch.
const BATCH_REVISION: &str = "2025-03-26";

/// How many notifications and answers may be on their way at once; one
/// past that is dropped, as a line is to a server that is not reading.
const SENDS_AT_ONCE: usize = 8;

/// The longest session id kept.
const SESSION_ID_CAP: usize = 1024;

/// How long a notification's or an answer's POST may take.
const POST_LIMIT: Duration = Duration::from_secs(5);

/// Why an exchange gave no answer.
#[derive(Debug)]
pub(crate) enum Failure {
    /// A status that is not success: the error in its body, if it held
    /// one, and its body as it may be shown.
    Status {
        status: u16,
        error: Option<RpcError>,
        shown: String,
    },
    /// The request was not sent.
    Unreachable(String),
    /// It was sent, and its stream broke or ended before the answer.
    Broken(String),
    /// The rules refused it.
    Refused(String),
    /// The connection ended.
    Ended(ClientError),
    /// The server broke the protocol.
    Protocol(String),
}

#[derive(Debug, Default)]
struct State {
    era: Option<Era>,
    version: Option<String>,
    session: Option<String>,
    batches: bool,
}

/// One remote server's endpoint.
pub(crate) struct HttpTransport {
    me: Weak<Self>,
    link: Arc<dyn Link>,
    credentials: Vec<(String, Secret)>,
    redact: Redact,
    inbound: SharedInbound,
    timer: SharedTimer,
    state: Mutex<State>,
    /// Each tool's `Mcp-Param-*` headers, from its last listing.
    params: Mutex<HashMap<String, Vec<ParamHeader>>>,
    budget: Mutex<Budget>,
    window: Mutex<Option<AbortHandle>>,
    ending: Ending,
    /// False while `notifications/initialized` is on its way: no request
    /// goes before it.
    initialized: watch::Sender<bool>,
    renewing: tokio::sync::Mutex<()>,
    sends: Arc<Semaphore>,
    stream: Mutex<Option<AbortHandle>>,
    /// Ids of the transport's own requests (a new session's `initialize`).
    ids: AtomicU64,
}

impl std::fmt::Debug for HttpTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpTransport")
            .field("ended", &self.ending.ended())
            .finish_non_exhaustive()
    }
}

impl HttpTransport {
    /// A transport over `link`, sending `credentials` with every request.
    pub(crate) fn new(
        link: Arc<dyn Link>,
        credentials: Vec<(String, Secret)>,
        redact: Redact,
        inbound: SharedInbound,
        timer: SharedTimer,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            link,
            credentials,
            redact,
            inbound,
            timer,
            state: Mutex::new(State::default()),
            params: Mutex::new(HashMap::new()),
            budget: Mutex::new(Budget::default()),
            window: Mutex::new(None),
            ending: Ending::default(),
            initialized: watch::channel(true).0,
            renewing: tokio::sync::Mutex::new(()),
            sends: Arc::new(Semaphore::new(SENDS_AT_ONCE)),
            stream: Mutex::new(None),
            ids: AtomicU64::new(1 << 48),
        })
    }

    /// Each tool's `Mcp-Param-*` headers, from a listing.
    pub(crate) fn set_params(&self, params: HashMap<String, Vec<ParamHeader>>) {
        *lock(&self.params) = params;
    }

    /// A text the server sent, as it may be shown: cut, and without any
    /// credential.
    pub(crate) fn shown(&self, text: &str) -> String {
        // Masked whole first, then cut: a value across the cut would no
        // longer match.
        let mut parts: Vec<String> = self
            .credentials
            .iter()
            .flat_map(|(_, value)| super::secret_parts(value.expose()))
            .collect();
        parts.sort_by_key(|part| std::cmp::Reverse(part.len()));
        let mut text = text.to_owned();
        for part in &parts {
            text = text.replace(part.as_str(), "[redacted]");
        }
        let text = (self.redact)(&text);
        let mut cut = cineris_base::text::truncate_bytes(&text, ERROR_BODY_CAP).to_owned();
        if cut.len() < text.len() {
            // A value's start left at the end of the cut is taken off.
            let tail = parts
                .iter()
                .filter_map(|part| {
                    (1..part.len())
                        .rev()
                        .filter(|end| part.is_char_boundary(*end))
                        .find(|end| cut.ends_with(&part[..*end]))
                })
                .max()
                .unwrap_or(0);
            cut.truncate(cut.len() - tail);
        }
        cut
    }

    /// Ends the connection with `why`: every request waiting fails.
    fn end(&self, why: ClientError) {
        self.ending.end(why);
        if let Some(stream) = lock(&self.stream).take() {
            stream.abort();
        }
        if let Some(window) = lock(&self.window).take() {
            window.abort();
        }
    }

    /// Ends it without a word to the server: for a client dropped.
    pub(crate) fn abandon(&self) {
        self.end(ClientError::Stopped("the client was dropped".to_owned()));
    }

    /// The headers of a request carrying `message`, or of a GET or DELETE.
    fn headers(&self, message: Option<&Json>, accept: &str) -> Vec<(String, String)> {
        let mut headers: Vec<(String, String)> = self
            .credentials
            .iter()
            .map(|(name, value)| (name.clone(), value.expose().to_owned()))
            .collect();
        headers.push(("Accept".to_owned(), accept.to_owned()));
        let method = message.and_then(|message| message.get("method")?.as_str());
        if let Some(message) = message {
            headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
            let modern = message
                .pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion")
                .and_then(Json::as_str);
            if let Some(version) = modern {
                headers.push(("MCP-Protocol-Version".to_owned(), version.to_owned()));
                if let Some(method) = method {
                    headers.push(("Mcp-Method".to_owned(), method.to_owned()));
                }
                if method == Some("tools/call") {
                    self.call_headers(message, &mut headers);
                }
                return headers;
            }
        }
        let state = lock(&self.state);
        if state.era == Some(Era::Legacy)
            && method != Some("initialize")
            && let Some(version) = &state.version
            && version.as_str() >= VERSION_HEADER_SINCE
        {
            headers.push(("MCP-Protocol-Version".to_owned(), version.clone()));
        }
        if let Some(session) = &state.session {
            headers.push(("Mcp-Session-Id".to_owned(), session.clone()));
        }
        headers
    }

    /// `Mcp-Name` and the tool's `Mcp-Param-*` headers.
    fn call_headers(&self, message: &Json, headers: &mut Vec<(String, String)>) {
        let Some(name) = message.pointer("/params/name").and_then(Json::as_str) else {
            return;
        };
        headers.push(("Mcp-Name".to_owned(), headers::encode(name)));
        let arguments = message.pointer("/params/arguments").unwrap_or(&Json::Null);
        if let Some(params) = lock(&self.params).get(name) {
            for param in params {
                if let Some(value) = headers::value_at(arguments, &param.path) {
                    headers.push((format!("Mcp-Param-{}", param.name), value));
                }
            }
        }
    }

    fn session(&self) -> Option<String> {
        lock(&self.state).session.clone()
    }

    fn era(&self) -> Option<Era> {
        lock(&self.state).era
    }

    /// Keeps the session id a legacy server gave, the first time.
    fn note_session(&self, response: &Response) {
        let Some(id) = response.header("mcp-session-id") else {
            return;
        };
        let visible = !id.is_empty()
            && id.len() <= SESSION_ID_CAP
            && id.bytes().all(|byte| (0x21..=0x7e).contains(&byte));
        let mut state = lock(&self.state);
        if visible && state.session.is_none() && state.era != Some(Era::Modern) {
            state.session = Some(id.to_owned());
        }
    }

    /// Sends `message`, request `id`, and reads its answer. A legacy
    /// session the server ended is begun again once, and the message sent
    /// again on it.
    pub(crate) async fn exchange(&self, id: u64, message: &Json) -> Result<Answer, Failure> {
        let mut initialized = self.initialized.subscribe();
        let _ = initialized.wait_for(|done| *done).await;
        let body = message.to_string().into_bytes();
        for attempt in 0..2 {
            let session = self.session();
            let request = Request {
                method: Method::Post,
                headers: self.headers(Some(message), ACCEPT_BOTH),
                body: body.clone(),
            };
            if attempt == 0
                && message.get("method").and_then(Json::as_str) == Some("subscriptions/listen")
            {
                // Each change stream opened is counted, so that a server
                // that ends it at once cannot be listened to for nothing.
                self.spend(0)?;
            }
            let response = self
                .link
                .send(request)
                .await
                .map_err(|error| self.lost(error))?;
            self.note_session(&response);
            let status = response.status;
            if (200..300).contains(&status) {
                let answer = self.answer(id, response.body).await?;
                if message.get("method").and_then(Json::as_str) == Some("initialize")
                    && let Ok(result) = &answer
                {
                    // The revision goes on everything after `initialize`,
                    // `notifications/initialized` included.
                    let mut state = lock(&self.state);
                    state.era = Some(Era::Legacy);
                    state.version = result
                        .get("protocolVersion")
                        .and_then(Json::as_str)
                        .map(str::to_owned);
                }
                return Ok(answer);
            }
            let failure = self.status(status, response.body);
            let unknown_method = matches!(
                &failure,
                Failure::Status { error: Some(error), .. } if error.code == jsonrpc::METHOD_NOT_FOUND
            );
            if status == 404
                && attempt == 0
                && session.is_some()
                && self.era() == Some(Era::Legacy)
                && !unknown_method
            {
                self.renew(session).await?;
                continue;
            }
            return Err(failure);
        }
        Err(Failure::Protocol(
            "it ended the new session it had just begun".to_owned(),
        ))
    }

    /// What a request that got no response is.
    fn lost(&self, error: HttpError) -> Failure {
        match error {
            HttpError::Refused(words) => Failure::Refused(self.shown(&words)),
            HttpError::Connect(words) => Failure::Unreachable(self.shown(&words)),
            HttpError::Broken(words) => Failure::Broken(self.shown(&words)),
            HttpError::TooLarge(words) => self.too_large(&words),
        }
    }

    /// A body or an event over its cap: the connection ends as
    /// misbehaving.
    fn too_large(&self, words: &str) -> Failure {
        let why = ClientError::Protocol(format!(
            "{}, and was stopped as misbehaving",
            self.shown(words)
        ));
        self.end(why.clone());
        Failure::Ended(why)
    }

    /// A response that is not success, read.
    fn status(&self, status: u16, body: Body) -> Failure {
        let bytes = match body {
            Body::Json(bytes) | Body::Other(bytes) => bytes,
            Body::Events(_) => Vec::new(),
        };
        let error = match jsonrpc::decode(&bytes) {
            Decoded::One(Message::Response {
                answer: Err(error), ..
            })
            | Decoded::One(Message::Unaddressed(error)) => Some(RpcError {
                message: self.shown(&error.message),
                ..error
            }),
            _ => None,
        };
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim();
        let shown = if text.is_empty() {
            String::new()
        } else {
            format!(": {}", self.shown(text))
        };
        Failure::Status {
            status,
            error,
            shown,
        }
    }

    /// Reads the answer to request `id` from a successful response.
    async fn answer(&self, id: u64, body: Body) -> Result<Answer, Failure> {
        match body {
            Body::Json(bytes) => {
                for message in self.decode(&bytes)? {
                    if let Some(answer) = self.take(id, message, bytes.len())? {
                        return Ok(answer);
                    }
                }
                Err(Failure::Protocol(
                    "its response held no answer to the request".to_owned(),
                ))
            }
            Body::Events(mut events) => loop {
                match events.next().await {
                    Some(Ok(data)) => {
                        if data.trim().is_empty() {
                            // An empty event (a priming one) is counted.
                            self.spend(data.len())?;
                            continue;
                        }
                        let bytes = data.len();
                        for message in self.decode(data.as_bytes())? {
                            if let Some(answer) = self.take(id, message, bytes)? {
                                return Ok(answer);
                            }
                        }
                    }
                    Some(Err(HttpError::TooLarge(words))) => return Err(self.too_large(&words)),
                    Some(Err(error)) => {
                        return Err(Failure::Broken(format!(
                            "the stream of its answer broke: {}",
                            self.shown(&error.to_string())
                        )));
                    }
                    None => {
                        return Err(Failure::Broken(
                            "it ended the stream of its answer before the answer (this client \
                             does not resume a stream)"
                                .to_owned(),
                        ));
                    }
                }
            },
            Body::Other(_) => Err(Failure::Protocol(
                "it accepted the request without answering it".to_owned(),
            )),
        }
    }

    /// The messages a body or an event holds. What is not one is counted,
    /// and left.
    fn decode(&self, bytes: &[u8]) -> Result<Vec<Message>, Failure> {
        match jsonrpc::decode(bytes) {
            Decoded::One(message) => Ok(vec![message]),
            Decoded::Batch(messages) if lock(&self.state).batches => {
                Ok(messages.into_iter().flatten().collect())
            }
            Decoded::Batch(_) | Decoded::Malformed => {
                self.spend(bytes.len())?;
                Ok(Vec::new())
            }
        }
    }

    /// The answer to request `id`, when `message` is it; otherwise the
    /// message counted and handed to the session.
    fn take(&self, id: u64, message: Message, bytes: usize) -> Result<Option<Answer>, Failure> {
        if let Message::Response {
            id: answered,
            answer,
        } = &message
            && answered.ours() == Some(id)
        {
            return Ok(Some(answer.clone()));
        }
        self.route(message, bytes)?;
        Ok(None)
    }

    /// Counts a message that is not an answer, and hands it to the session.
    fn route(&self, message: Message, bytes: usize) -> Result<(), Failure> {
        self.spend(bytes)?;
        if let Some(reply) = self.inbound.handle(message) {
            self.send(reply);
        }
        Ok(())
    }

    /// Counts one message of `bytes` against the server's budget: one too
    /// many ends the connection as misbehaving.
    fn spend(&self, bytes: usize) -> Result<(), Failure> {
        let mut budget = lock(&self.budget);
        let opening = !budget.is_open();
        if let Err(words) = budget.spend(bytes) {
            drop(budget);
            let why = ClientError::Protocol(words);
            self.end(why.clone());
            return Err(Failure::Ended(why));
        }
        drop(budget);
        if opening && let Some(me) = self.me.upgrade() {
            let sleep = self.timer.sleep(BUDGET_WINDOW);
            let reset = tokio::spawn(async move {
                sleep.await;
                lock(&me.budget).reset();
            });
            if let Some(previous) = lock(&self.window).replace(reset.abort_handle()) {
                previous.abort();
            }
        }
        Ok(())
    }

    /// Begins a new legacy session in place of `old`, which the server
    /// ended, unless another request has begun one since.
    async fn renew(&self, old: Option<String>) -> Result<(), Failure> {
        let _renewing = self.renewing.lock().await;
        {
            let mut state = lock(&self.state);
            if state.session != old {
                return Ok(());
            }
            state.session = None;
        }
        let failed = |words: String| {
            let why = ClientError::Stopped(format!(
                "it ended its session, and a new one could not be begun: {words}"
            ));
            self.end(why.clone());
            Failure::Ended(why)
        };
        let id = self.ids.fetch_add(1, Ordering::Relaxed);
        let message = jsonrpc::request(id, "initialize", crate::session::initialize_params());
        let request = Request {
            method: Method::Post,
            headers: self.headers(Some(&message), ACCEPT_BOTH),
            body: message.to_string().into_bytes(),
        };
        let response = self
            .link
            .send(request)
            .await
            .map_err(|error| failed(error.to_string()))?;
        self.note_session(&response);
        if !(200..300).contains(&response.status) {
            return Err(failed(format!("HTTP {}", response.status)));
        }
        let result = match self.answer(id, response.body).await {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => return Err(failed(error.message)),
            Err(Failure::Ended(why)) => return Err(Failure::Ended(why)),
            Err(_) => return Err(failed("no answer to `initialize`".to_owned())),
        };
        let agreed = lock(&self.state).version.clone();
        if result.get("protocolVersion").and_then(Json::as_str) != agreed.as_deref() {
            return Err(failed("it agreed another revision".to_owned()));
        }
        self.post(&jsonrpc::notification("notifications/initialized", None))
            .await;
        Ok(())
    }

    /// POSTs a notification or an answer, and waits for the server to take
    /// it; what it says back is not read.
    async fn post(&self, message: &Json) {
        let request = Request {
            method: Method::Post,
            headers: self.headers(Some(message), ACCEPT_BOTH),
            body: message.to_string().into_bytes(),
        };
        let mut taken = pin!(self.link.send(request));
        let mut limit = self.timer.sleep(POST_LIMIT);
        poll_fn(|context| {
            if taken.as_mut().poll(context).is_ready() {
                return Poll::Ready(());
            }
            limit.as_mut().poll(context)
        })
        .await;
    }

    /// A legacy server's GET stream, kept open for as long as the
    /// connection lasts, and opened again afresh a second after it drops.
    /// A server that answers the GET with 405, or anything but a stream,
    /// has none.
    async fn listen(self: Arc<Self>) {
        let mut again = false;
        loop {
            if again {
                let sleep = self.timer.sleep(LISTEN_AGAIN);
                let mut ended = pin!(self.ending.wait());
                let mut sleep = pin!(sleep);
                let woke = poll_fn(|context| {
                    if ended.as_mut().poll(context).is_ready() {
                        return Poll::Ready(false);
                    }
                    sleep.as_mut().poll(context).map(|()| true)
                })
                .await;
                if !woke {
                    return;
                }
            }
            let session = self.session();
            let request = Request {
                method: Method::Get,
                headers: self.headers(None, "text/event-stream"),
                body: Vec::new(),
            };
            let response = match self.link.send(request).await {
                Ok(response) => response,
                Err(HttpError::Refused(words)) => {
                    self.end(ClientError::Stopped(self.shown(&words)));
                    return;
                }
                Err(_) => {
                    again = true;
                    continue;
                }
            };
            if response.status == 404 && session.is_some() {
                if self.renew(session).await.is_err() {
                    return;
                }
                again = true;
                continue;
            }
            let Body::Events(mut events) = response.body else {
                return;
            };
            if response.status != 200 {
                return;
            }
            if again {
                // Each reopening is counted: a server that drops its
                // stream at once is not listed again for nothing.
                if self.spend(0).is_err() {
                    return;
                }
                // Changes made while no stream was open were missed.
                let missed = Message::Notification {
                    method: "notifications/tools/list_changed".to_owned(),
                    params: None,
                };
                self.inbound.handle(missed);
            }
            loop {
                let data = match events.next().await {
                    Some(Ok(data)) => data,
                    Some(Err(HttpError::TooLarge(words))) => {
                        self.too_large(&words);
                        return;
                    }
                    Some(Err(_)) | None => break,
                };
                if data.trim().is_empty() {
                    if self.spend(data.len()).is_err() {
                        return;
                    }
                    continue;
                }
                let Ok(messages) = self.decode(data.as_bytes()) else {
                    return;
                };
                for message in messages {
                    if self.route(message, data.len()).is_err() {
                        return;
                    }
                }
            }
            again = true;
        }
    }

    /// What a failed exchange is to the session. A refusal by the rules,
    /// and a refusal of the credentials, end the connection.
    pub(crate) fn failed(&self, failure: Failure) -> Result<Answer, ClientError> {
        match failure {
            Failure::Status {
                status: status @ (401 | 403),
                shown,
                ..
            } => {
                let why = ClientError::Stopped(format!(
                    "it refused the request's credentials (HTTP {status}){shown}"
                ));
                self.end(why.clone());
                Err(why)
            }
            Failure::Status {
                error: Some(error), ..
            } => Ok(Err(error)),
            Failure::Status { status, shown, .. } => Err(ClientError::Protocol(format!(
                "it answered with HTTP status {status}{shown}"
            ))),
            Failure::Unreachable(words) => Err(ClientError::Stopped(words)),
            Failure::Broken(words) => Err(ClientError::MayHaveRun(words)),
            Failure::Refused(words) => {
                let why = ClientError::Stopped(words);
                self.end(why.clone());
                Err(why)
            }
            Failure::Ended(why) => Err(why),
            Failure::Protocol(words) => Err(ClientError::Protocol(words)),
        }
    }
}

impl Transport for HttpTransport {
    fn request(&self, id: u64, message: Json) -> BoxFuture<'_, Result<Answer, ClientError>> {
        Box::pin(async move {
            if let Some(ended) = self.ending.ended() {
                return Err(ended);
            }
            let mut exchange = pin!(self.exchange(id, &message));
            let mut ended = pin!(self.ending.wait());
            poll_fn(|context| {
                if let Poll::Ready(outcome) = exchange.as_mut().poll(context) {
                    return Poll::Ready(outcome.or_else(|failure| self.failed(failure)));
                }
                ended.as_mut().poll(context).map(|why| {
                    Err(match why {
                        // Sent, and the connection ended before its answer.
                        ClientError::Stopped(words) => ClientError::MayHaveRun(words),
                        other => other,
                    })
                })
            })
            .await
        })
    }

    fn send(&self, message: Json) {
        let Some(me) = self.me.upgrade() else {
            return;
        };
        if self.ending.ended().is_some() {
            return;
        }
        let Ok(permit) = Arc::clone(&self.sends).try_acquire_owned() else {
            return;
        };
        let first =
            message.get("method").and_then(Json::as_str) == Some("notifications/initialized");
        if first {
            self.initialized.send_replace(false);
        }
        tokio::spawn(async move {
            let _permit = permit;
            // Given up when the connection ends, so that a server that never
            // answers keeps nothing of the client's alive.
            let mut post = pin!(me.post(&message));
            let mut ended = pin!(me.ending.wait());
            poll_fn(|context| {
                if post.as_mut().poll(context).is_ready() {
                    return Poll::Ready(());
                }
                ended.as_mut().poll(context).map(drop)
            })
            .await;
            if first {
                me.initialized.send_replace(true);
            }
        });
    }

    fn cancel(&self, id: u64, reason: &str) {
        // A modern request is cancelled by dropping its stream, which the
        // session has done.
        if self.era() == Some(Era::Legacy) {
            self.send(jsonrpc::notification(
                "notifications/cancelled",
                Some(json!({"requestId": id, "reason": reason})),
            ));
        }
    }

    fn agreed(&self, era: Era, version: &str) {
        {
            let mut state = lock(&self.state);
            state.era = Some(era);
            state.version = Some(version.to_owned());
            state.batches = era == Era::Legacy && version == BATCH_REVISION;
            if era == Era::Modern {
                state.session = None;
            }
        }
        if era == Era::Legacy
            && let Some(me) = self.me.upgrade()
        {
            let stream = tokio::spawn(me.listen()).abort_handle();
            if let Some(previous) = lock(&self.stream).replace(stream) {
                previous.abort();
            }
        }
    }

    fn alive(&self) -> bool {
        self.ending.ended().is_none()
    }

    fn closed(&self) -> BoxFuture<'_, ClientError> {
        Box::pin(self.ending.wait())
    }

    fn shutdown(&self, grace: Duration) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let open = self.ending.ended().is_none();
            self.end(ClientError::Stopped("the client shut it down".to_owned()));
            if !open || self.session().is_none() {
                return;
            }
            // The session deleted, within the grace; a 405 is a server
            // that keeps none.
            let request = Request {
                method: Method::Delete,
                headers: self.headers(None, ACCEPT_BOTH),
                body: Vec::new(),
            };
            let mut delete = pin!(self.link.send(request));
            let mut limit = self.timer.sleep(grace);
            poll_fn(|context| {
                if delete.as_mut().poll(context).is_ready() {
                    return Poll::Ready(());
                }
                limit.as_mut().poll(context)
            })
            .await;
        })
    }
}
