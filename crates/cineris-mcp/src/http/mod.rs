//! Remote servers over Streamable HTTP (`docs/architecture/13-mcp.md`,
//! "Remote servers"; `docs/steps/30/answered.md`, points 3.4, 3.7 and 3.8).
//!
//! This crate does no input or output of its own: it says what it needs of
//! HTTP ([`Connector`], [`Link`]) and the harness gives it, over the one
//! crate that may hold a network stack. That side resolves the URL's name
//! through the checked resolver, refuses the addresses the rules refuse,
//! pins the connection to the checked ones, follows no redirect, uses no
//! proxy, and caps what it reads: 4 MiB a JSON body or an event, 2 KiB of
//! any other body.
//!
//! On this side: both eras' exchanges over it ([`HttpClient`]), the
//! headers each request carries ([`headers`]), and what the harness's
//! credentials may and may not reach: a header's value is sent with every
//! request and shown nowhere, no `Debug` of these types prints one, and an
//! error body from the server is cut to 2 KiB and put through the
//! session's filter before it is shown.

mod connect;
pub(crate) mod headers;
mod transport;

use std::sync::Arc;

use cineris_base::Secret;
use cineris_tools::BoxFuture;

pub use connect::HttpClient;

/// The largest JSON body or event the harness's side reads: 4 MiB.
pub const BODY_CAP: usize = 4 * 1024 * 1024;

/// How much of any other body is read, and shown: 2 KiB.
pub const ERROR_BODY_CAP: usize = 2 * 1024;

/// The HTTP methods a client of MCP sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Every message.
    Post,
    /// A legacy server's stream of its own messages.
    Get,
    /// The end of a legacy server's session.
    Delete,
}

/// One request to the server's endpoint.
pub struct Request {
    /// Its method.
    pub method: Method,
    /// Its headers, the credentials among them.
    pub headers: Vec<(String, String)>,
    /// Its body: one JSON-RPC message, or nothing.
    pub body: Vec<u8>,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The names only: a value may be a credential.
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("headers", &names)
            .field("body", &self.body.len())
            .finish()
    }
}

/// The body of a response, as its content type says to read it.
pub enum Body {
    /// `application/json`, whole: at most [`BODY_CAP`].
    Json(Vec<u8>),
    /// `text/event-stream`, an event at a time.
    Events(Box<dyn Events>),
    /// Anything else, or nothing: its start, at least [`ERROR_BODY_CAP`]
    /// bytes and the longest header value besides, so that a value the
    /// server echoes across the shown part's end is still whole to mask.
    Other(Vec<u8>),
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(body) => write!(f, "Json({} bytes)", body.len()),
            Self::Events(_) => f.write_str("Events"),
            Self::Other(body) => write!(f, "Other({} bytes)", body.len()),
        }
    }
}

/// The events of a response's stream. Dropping it closes the connection,
/// which is how a modern client cancels.
pub trait Events: Send {
    /// The next event (an empty one included), or the bytes of lines that
    /// carried none; `None` when the server ended the stream; an error when
    /// it broke, or an event was over [`BODY_CAP`].
    fn next(&mut self) -> BoxFuture<'_, Option<Result<Event, HttpError>>>;
}

/// What a stream of events gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// An event's data.
    Data(String),
    /// The bytes of lines read that belong to no event's data: comments,
    /// blank lines that end no event, and fields other than `data`. They
    /// are counted against the server's allowance as their bytes.
    Skipped(usize),
}

/// A response: its status, its headers and its body.
#[derive(Debug)]
pub struct Response {
    /// Its status. Never a redirect: the harness's side fails on one.
    pub status: u16,
    /// Its headers, names in lower case.
    pub headers: Vec<(String, String)>,
    /// Its body.
    pub body: Body,
}

impl Response {
    /// The value of a header, by name in any case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Why a request got no response.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HttpError {
    /// The rules refused it: the URL, an address, a redirect (naming where
    /// it pointed). The server is not reached at all.
    #[error("{0}")]
    Refused(String),
    /// The request could not be put on the wire as it is: a header HTTP
    /// will not carry, or more headers or header bytes than the rules allow
    /// (a long argument a tool sends as a header). Nothing was sent, and
    /// the connection stands: only this request fails.
    #[error("{0}")]
    Unsendable(String),
    /// No connection was made: the request was not sent.
    #[error("{0}")]
    Connect(String),
    /// It broke after it was sent: the server may have acted on it.
    #[error("{0}")]
    Broken(String),
    /// A JSON body or an event was over [`BODY_CAP`]: the server is
    /// misbehaving, and the connection ends.
    #[error("{0}")]
    TooLarge(String),
}

/// The texts of a header's value that are masked wherever a server's text
/// is shown: the value, and the credential after a scheme word (`Bearer`,
/// `Basic`, any first word and a space), which a server may echo alone,
/// when it is at least [`cineris_base::redact::MIN_VALUE_LEN`] bytes.
#[must_use]
pub fn secret_parts(value: &str) -> Vec<String> {
    let value = value.trim();
    let mut parts = vec![value.to_owned()];
    if let Some((_, credential)) = value.split_once(' ') {
        let credential = credential.trim();
        // A short credential is left, as the session's filter leaves it: it
        // would mask ordinary words in every text the server sent.
        if credential.len() >= cineris_base::redact::MIN_VALUE_LEN {
            parts.push(credential.to_owned());
        }
    }
    parts.retain(|part| !part.is_empty());
    parts
}

/// Whose entry a server's is, which decides the private addresses it may
/// reach (`docs/steps/30/answered.md`, point 3.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The user's own: private, shared and unique-local addresses too.
    User,
    /// A project's: such an address only when the URL names it literally.
    Project,
}

/// One server's endpoint, its address checked and pinned: every request of
/// a connection goes to it.
pub trait Link: Send + Sync {
    /// Sends `request`, and gives its response once its status and headers
    /// have come. Dropping the future, or the response's events, closes the
    /// connection.
    fn send(&self, request: Request) -> BoxFuture<'_, Result<Response, HttpError>>;
}

/// What makes a [`Link`]: the harness's HTTP, under its rules.
pub trait Connector: Send + Sync {
    /// Checks `url` and resolves it for the server named `server` (at most
    /// one lookup at a time a server), whose entry is `reach`'s.
    fn open<'a>(
        &'a self,
        server: &'a str,
        url: &'a str,
        reach: Reach,
    ) -> BoxFuture<'a, Result<Arc<dyn Link>, HttpError>>;
}

/// Puts a text a server sent (an error body) through the session's secret
/// filter before it is shown.
pub type Redact = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// What a remote server is connected with, besides its definition.
#[derive(Clone)]
pub struct HttpServer {
    /// The harness's HTTP.
    pub connector: Arc<dyn Connector>,
    /// The entry's headers, their values resolved from their sources as the
    /// connection is made.
    pub headers: Vec<(String, Secret)>,
    /// The session's secret filter.
    pub redact: Redact,
}

impl std::fmt::Debug for HttpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("HttpServer")
            .field("headers", &names)
            .finish_non_exhaustive()
    }
}
