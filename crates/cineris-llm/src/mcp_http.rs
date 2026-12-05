//! HTTP for remote MCP servers: the fetch client's rules, kept for a
//! connection that streams (`docs/steps/30/answered.md`, point 3.8;
//! `docs/architecture/13-mcp.md`, "Remote servers").
//!
//! `cineris-mcp` says what it needs of HTTP and the core gives it this,
//! since only this crate may hold a network stack. [`McpHttp::open`]
//! checks a server's URL, resolves its name once and checks every address,
//! and gives an [`McpLink`] whose client reaches those addresses and no
//! other, for as long as the connection lasts:
//!
//! - **Schemes:** `https`, or `http` only to a loopback name or literal
//!   (`localhost`, `127.0.0.0/8`, `::1`).
//! - **Addresses:** never link-local, a cloud's metadata service,
//!   multicast, broadcast, unspecified or set aside; loopback only when the
//!   URL names it, so that a name cannot be rebound to this machine;
//!   private, shared and unique-local addresses only for the user's own
//!   entry ([`McpReach::User`]), or a project's whose URL is that literal
//!   address. One refused address refuses the server.
//! - **Lookups:** at most one in flight for a server and eight in the
//!   process, each held until the lookup ends, even one whose start was
//!   given up.
//! - **No redirect is followed:** a 3xx fails the request, naming where it
//!   pointed. **No proxy.** **TLS** as the fetch client checks it: the
//!   system's roots, and nothing fetched to check a certificate.
//! - **Sizes:** a JSON body or an event of at most 4 MiB, and the first
//!   2 KiB of any other body.
//!
//! Nothing here holds a header's value past the request it is sent with,
//! and no error names one.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use cineris_base::address::{AddressKind, classify};
use tokio::sync::Semaphore;

use crate::fetch::{
    AddressAllowance, FetchError, Host, Resolve, SystemResolver, Target, check_peer, client_for,
    header_map,
};
use crate::sse::SseParser;
use crate::transport::describe;

/// The largest JSON body or event read: 4 MiB.
pub const BODY_CAP: usize = 4 * 1024 * 1024;

/// How much of any other body is read: the 2 KiB an error body is shown
/// cut to, and room for the longest header value a request may carry
/// (64 KiB), so that a value the server echoes across the cut is still
/// whole when it is masked.
pub const OTHER_BODY_CAP: usize = 66 * 1024;

/// How many lookups may be in flight in the process.
pub const LOOKUPS_AT_ONCE: usize = 8;

/// Whose entry a server's is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpReach {
    /// The user's own: private, shared and unique-local addresses too.
    User,
    /// A project's: such an address only when the URL names it literally.
    Project,
}

/// The HTTP methods of MCP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpMethod {
    /// POST.
    Post,
    /// GET.
    Get,
    /// DELETE.
    Delete,
}

/// Why a request got no response.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum McpHttpError {
    /// The rules refused it; nothing was sent.
    #[error("{0}")]
    Refused(String),
    /// Its headers are not ones the rules let HTTP carry (too many, too
    /// long, or one HTTP sets itself); nothing was sent, and nothing is
    /// wrong with the connection.
    #[error("{0}")]
    Unsendable(String),
    /// No connection was made; nothing was sent.
    #[error("{0}")]
    Connect(String),
    /// It broke after it was sent.
    #[error("{0}")]
    Broken(String),
    /// A JSON body or an event was over [`BODY_CAP`].
    #[error("{0}")]
    TooLarge(String),
}

/// A response's body, by its content type.
pub enum McpBody {
    /// `application/json`, whole.
    Json(Vec<u8>),
    /// `text/event-stream`.
    Events(Box<McpEvents>),
    /// Anything else: its first [`OTHER_BODY_CAP`] bytes.
    Other(Vec<u8>),
}

impl std::fmt::Debug for McpBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(body) => write!(f, "Json({} bytes)", body.len()),
            Self::Events(_) => f.write_str("Events"),
            Self::Other(body) => write!(f, "Other({} bytes)", body.len()),
        }
    }
}

/// A response: never a redirect.
#[derive(Debug)]
pub struct McpResponse {
    /// Its status.
    pub status: u16,
    /// Its headers, names in lower case.
    pub headers: Vec<(String, String)>,
    /// Its body.
    pub body: McpBody,
}

/// The events of a response's stream. Dropping it closes the connection.
pub struct McpEvents {
    response: reqwest::Response,
    parser: SseParser,
    skipped: SkippedLines,
}

impl std::fmt::Debug for McpEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpEvents").finish_non_exhaustive()
    }
}

/// What a stream of events gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpEvent {
    /// An event's data.
    Data(String),
    /// The bytes of lines read that are no event's data: comments, blank
    /// lines that end no event, and every field but `data`. The parser
    /// passes over them; they are reported so that the client can count
    /// them against the server's allowance.
    Skipped(usize),
}

impl McpEvents {
    /// The next event, or the bytes skipped since the last; `None` at the
    /// stream's end; an error when it broke or an event was over
    /// [`BODY_CAP`].
    pub async fn next(&mut self) -> Option<Result<McpEvent, McpHttpError>> {
        loop {
            let skipped = self.skipped.take();
            if skipped > 0 {
                return Some(Ok(McpEvent::Skipped(skipped)));
            }
            if let Some(event) = self.parser.next_event() {
                return Some(
                    event
                        .map(|event| McpEvent::Data(event.data.to_owned()))
                        .map_err(|error| McpHttpError::TooLarge(format!("it sent {error}"))),
                );
            }
            match self.response.chunk().await {
                Ok(Some(bytes)) => {
                    self.parser.push(&bytes);
                    self.skipped.push(&bytes);
                }
                Ok(None) => return None,
                Err(error) => return Some(Err(McpHttpError::Broken(describe(&error)))),
            }
        }
    }
}

/// Counts the bytes of an event stream's lines that are no event's data,
/// beside the parser the providers share (which passes over them, and is
/// left as it is): every line but a `data` field, and the blank line that
/// ends an event with data. A line's end and a byte-order mark at the start
/// count with what they end or begin. It keeps no line, only its first five
/// bytes.
#[derive(Debug)]
struct SkippedLines {
    /// The first bytes of the line being read: enough to tell `data:`.
    head: [u8; 5],
    head_len: usize,
    /// How many bytes of the line being read have come.
    line: usize,
    /// Whether a `data` line came since the last blank line.
    has_data: bool,
    /// The last byte was a `\r` that ended a line, counted or not: a `\n`
    /// first in the next bytes ends it with it.
    after_cr: Option<bool>,
    /// How much of a byte-order mark has come at the stream's start; `None`
    /// once past it.
    bom: Option<usize>,
    /// Bytes counted and not yet taken.
    bytes: usize,
}

impl Default for SkippedLines {
    fn default() -> Self {
        Self {
            head: [0; 5],
            head_len: 0,
            line: 0,
            has_data: false,
            after_cr: None,
            bom: Some(0),
            bytes: 0,
        }
    }
}

impl SkippedLines {
    /// Reads `bytes`, as the parser is given them.
    fn push(&mut self, mut bytes: &[u8]) {
        const BOM: &[u8] = b"\xEF\xBB\xBF";
        while let Some(seen) = self.bom {
            let Some((&byte, rest)) = bytes.split_first() else {
                return;
            };
            if BOM.get(seen) != Some(&byte) {
                self.bom = None;
                break;
            }
            self.bytes += 1;
            bytes = rest;
            self.bom = (seen + 1 < BOM.len()).then_some(seen + 1);
        }
        if let Some(counted) = self.after_cr.take()
            && let Some(rest) = bytes.strip_prefix(b"\n")
        {
            self.bytes += usize::from(counted);
            bytes = rest;
        }
        while !bytes.is_empty() {
            let end = bytes.iter().position(|byte| matches!(byte, b'\n' | b'\r'));
            let text = &bytes[..end.unwrap_or(bytes.len())];
            let room = (self.head.len() - self.head_len).min(text.len());
            self.head[self.head_len..self.head_len + room].copy_from_slice(&text[..room]);
            self.head_len += room;
            self.line += text.len();
            let Some(end) = end else {
                return;
            };
            let mut ending = 1;
            let mut cr_last = false;
            if bytes[end] == b'\r' {
                match bytes.get(end + 1) {
                    Some(b'\n') => ending = 2,
                    Some(_) => {}
                    None => cr_last = true,
                }
            }
            let head = &self.head[..self.head_len];
            let counted = if head == b"data:" || head == b"data" {
                self.has_data = true;
                false
            } else if self.line == 0 && self.has_data {
                // The blank line that ends an event with data.
                self.has_data = false;
                false
            } else {
                if self.line == 0 {
                    self.has_data = false;
                }
                true
            };
            if counted {
                self.bytes += self.line + ending;
            }
            if cr_last {
                self.after_cr = Some(counted);
            }
            self.line = 0;
            self.head_len = 0;
            bytes = &bytes[end + ending..];
        }
    }

    /// The bytes counted since the last take.
    fn take(&mut self) -> usize {
        std::mem::take(&mut self.bytes)
    }
}

/// HTTP for a session's remote servers.
#[derive(Debug)]
pub struct McpHttp {
    resolver: Arc<dyn Resolve>,
    lookups: Arc<Semaphore>,
    servers: Mutex<HashMap<String, Arc<Semaphore>>>,
}

impl McpHttp {
    /// The system's resolver, under the process's cap on lookups.
    #[must_use]
    pub fn system() -> Self {
        static LOOKUPS: OnceLock<Arc<Semaphore>> = OnceLock::new();
        let lookups = LOOKUPS.get_or_init(|| Arc::new(Semaphore::new(LOOKUPS_AT_ONCE)));
        Self::new(Arc::new(SystemResolver), Arc::clone(lookups))
    }

    /// `resolver`, under `lookups`: a test's seam.
    #[must_use]
    pub fn new(resolver: Arc<dyn Resolve>, lookups: Arc<Semaphore>) -> Self {
        Self {
            resolver,
            lookups,
            servers: Mutex::new(HashMap::new()),
        }
    }

    /// Checks `url` for the server named `server`, whose entry is
    /// `reach`'s, resolves it and checks every address, and gives a link
    /// pinned to them.
    ///
    /// # Errors
    ///
    /// [`McpHttpError::Refused`] for what the rules refuse;
    /// [`McpHttpError::Connect`] when the name cannot be resolved.
    pub async fn open(
        &self,
        server: &str,
        url: &str,
        reach: McpReach,
    ) -> Result<McpLink, McpHttpError> {
        let refused = |error: crate::fetch::Refusal| McpHttpError::Refused(error.to_string());
        // Read once with no allowance, for the host's form; loopback is
        // allowed only when the URL names it.
        let named = loopback_named(url);
        let allowance = if named {
            AddressAllowance::none().with_localhost()
        } else {
            AddressAllowance::none()
        };
        let target = Target::parse(url, &allowance).map_err(refused)?;
        let literal = matches!(target.host, Host::Address(_));
        let found = match &target.host {
            Host::Address(address) => vec![*address],
            Host::Name(name) => self.lookup(server, name).await?,
        };
        let mut checked: Vec<SocketAddr> = Vec::with_capacity(found.len());
        for address in found {
            if let Some(kind) = refused_kind(address, named, literal, reach) {
                return Err(McpHttpError::Refused(format!(
                    "`{}` is at {address}, {}, which a server's URL may not reach{}",
                    target.host_text(),
                    kind.describe(),
                    hint(kind, reach)
                )));
            }
            if !target.https && !address.to_canonical().is_loopback() {
                return Err(McpHttpError::Refused(format!(
                    "plain `http` goes only to this machine, and `{}` is at {address}: use `https`",
                    target.host_text()
                )));
            }
            let socket = SocketAddr::new(address, target.port);
            if !checked.contains(&socket) {
                checked.push(socket);
            }
        }
        let client = client_for(&target, &checked)
            .await
            .map_err(|error| match error {
                FetchError::Refused(refusal) => McpHttpError::Refused(refusal.to_string()),
                other => McpHttpError::Connect(other.to_string()),
            })?;
        Ok(McpLink {
            client,
            url: target.url,
            checked,
        })
    }

    /// Looks `host` up for `server`, under both caps, each held until the
    /// lookup itself ends.
    async fn lookup(&self, server: &str, host: &str) -> Result<Vec<IpAddr>, McpHttpError> {
        let own = Arc::clone(
            self.servers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(server.to_owned())
                .or_insert_with(|| Arc::new(Semaphore::new(1))),
        );
        let closed = |_| McpHttpError::Connect("the lookup was not made".to_owned());
        let own = own.acquire_owned().await.map_err(closed)?;
        let all = Arc::clone(&self.lookups)
            .acquire_owned()
            .await
            .map_err(closed)?;
        let resolver = Arc::clone(&self.resolver);
        let name = host.to_owned();
        let found = tokio::spawn(async move {
            let _held = (own, all);
            resolver.resolve(&name).await
        })
        .await
        .map_err(|error| McpHttpError::Connect(format!("the lookup failed: {error}")))?;
        match found {
            Ok(found) if !found.is_empty() => Ok(found),
            Ok(_) => Err(McpHttpError::Connect(format!("`{host}` has no address"))),
            Err(error) => Err(McpHttpError::Connect(format!(
                "`{host}` could not be resolved: {error}"
            ))),
        }
    }
}

/// Whether the URL's host is `localhost` or a loopback literal.
fn loopback_named(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let bare = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host);
    host.eq_ignore_ascii_case("localhost")
        || bare
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// The kind of `address`, when a server's URL may not reach it.
fn refused_kind(
    address: IpAddr,
    named: bool,
    literal: bool,
    reach: McpReach,
) -> Option<AddressKind> {
    let kind = classify(address)?;
    let allowed = match kind {
        AddressKind::Loopback => named,
        AddressKind::Private | AddressKind::Shared | AddressKind::UniqueLocal => {
            reach == McpReach::User || literal
        }
        _ => false,
    };
    (!allowed).then_some(kind)
}

/// What a refusal adds for the one kind that could be allowed.
fn hint(kind: AddressKind, reach: McpReach) -> &'static str {
    match (kind, reach) {
        (AddressKind::Loopback, _) => " unless the URL names this machine",
        (
            AddressKind::Private | AddressKind::Shared | AddressKind::UniqueLocal,
            McpReach::Project,
        ) => " from a project's entry unless the URL names that address itself",
        _ => "",
    }
}

/// One server's endpoint, its addresses checked and pinned.
#[derive(Debug, Clone)]
pub struct McpLink {
    client: reqwest::Client,
    url: reqwest::Url,
    checked: Vec<SocketAddr>,
}

impl McpLink {
    /// Sends one request, and gives its response once its status and
    /// headers have come, with its body read as its type says.
    ///
    /// # Errors
    ///
    /// [`McpHttpError::Refused`] for a redirect or an unchecked peer;
    /// [`McpHttpError::Unsendable`] for headers HTTP will not carry;
    /// [`McpHttpError::Connect`] when nothing was sent;
    /// [`McpHttpError::Broken`] otherwise.
    pub async fn send(
        &self,
        method: McpMethod,
        headers: &[(String, String)],
        body: Vec<u8>,
    ) -> Result<McpResponse, McpHttpError> {
        let headers =
            header_map(headers).map_err(|error| McpHttpError::Unsendable(error.to_string()))?;
        let method = match method {
            McpMethod::Post => reqwest::Method::POST,
            McpMethod::Get => reqwest::Method::GET,
            McpMethod::Delete => reqwest::Method::DELETE,
        };
        let mut request = self
            .client
            .request(method, self.url.clone())
            .headers(headers);
        if !body.is_empty() {
            request = request.body(body);
        }
        let mut response = request.send().await.map_err(|error| {
            if error.is_connect() {
                McpHttpError::Connect(describe(&error))
            } else {
                McpHttpError::Broken(describe(&error))
            }
        })?;
        check_peer(response.remote_addr(), &self.checked)
            .map_err(|error| McpHttpError::Refused(error.to_string()))?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned())
                .unwrap_or_else(|| "nowhere it said".to_owned());
            return Err(McpHttpError::Refused(format!(
                "it redirected (HTTP {status}) to {}, and a server's redirect is never followed",
                cineris_base::text::truncate_bytes(&location, OTHER_BODY_CAP)
            )));
        }
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.as_str().to_owned(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect();
        let kind = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(|value| value.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let body = match kind.as_str() {
            "application/json" => McpBody::Json(read(&mut response, BODY_CAP, true).await?),
            "text/event-stream" => McpBody::Events(Box::new(McpEvents {
                response,
                parser: SseParser::with_max_event_len(BODY_CAP),
                skipped: SkippedLines::default(),
            })),
            _ => McpBody::Other(read(&mut response, OTHER_BODY_CAP, false).await?),
        };
        Ok(McpResponse {
            status,
            headers,
            body,
        })
    }
}

/// Reads a body to `cap`: past it, an error when `whole`, or the part read.
async fn read(
    response: &mut reqwest::Response,
    cap: usize,
    whole: bool,
) -> Result<Vec<u8>, McpHttpError> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| McpHttpError::Broken(describe(&error)))?
    {
        let room = cap.saturating_sub(body.len());
        if chunk.len() > room {
            if whole {
                return Err(McpHttpError::TooLarge(format!(
                    "it sent a response larger than {} MiB",
                    cap / 1024 / 1024
                )));
            }
            body.extend_from_slice(&chunk[..room]);
            break;
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use cineris_testkit::{ServerReply, SseServer};

    use super::*;

    /// The bytes of every line that is no event's data are counted, a
    /// comment, a blank line that ends no event, a field but `data`, and a
    /// byte-order mark, however the stream is cut (the review of step 30,
    /// finding 7); an event's own lines, and the blank line ending it, are
    /// not.
    #[test]
    fn the_lines_that_are_no_events_data_are_counted_however_the_stream_is_cut() {
        let stream: &[u8] = b"\xEF\xBB\xBF: ping\n\ndata: {\"a\":1}\nid: 7\n\n:x\r\n\r\n\
            event: e\n\ndata\r\n\r\n:y\r";
        let expected = 3
            + ": ping\n\n".len()
            + "id: 7\n".len()
            + ":x\r\n\r\n".len()
            + "event: e\n\n".len()
            + ":y\r".len();
        let whole = |pieces: &[&[u8]]| {
            let mut lines = SkippedLines::default();
            let mut counted = 0;
            for piece in pieces {
                lines.push(piece);
                counted += lines.take();
            }
            counted
        };
        assert_eq!(whole(&[stream]), expected);
        for cut in 0..=stream.len() {
            let (first, second) = stream.split_at(cut);
            assert_eq!(whole(&[first, second]), expected, "cut at {cut}");
        }
        let bytes: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(whole(&bytes), expected, "a byte at a time");
        // A stream of comments, a `\r\n` split across reads.
        assert_eq!(whole(&[b":x\r", b"\n:x\r", b"\n"]), 8);
    }

    /// The second guard: a response whose connection's peer is not one of
    /// the checked addresses is refused, even when the client reached it.
    #[test]
    fn a_response_from_a_peer_that_was_not_checked_is_refused() {
        let server = SseServer::start();
        server.push(
            ServerReply::status(200)
                .header("content-type", "application/json")
                .send("{}"),
        );
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let http = McpHttp::new(Arc::new(SystemResolver), Arc::new(Semaphore::new(1)));
                let mut link = http
                    .open("server", &server.url("/mcp"), McpReach::User)
                    .await
                    .unwrap();
                // Another port of the same address: not the peer.
                for checked in &mut link.checked {
                    checked.set_port(checked.port().wrapping_add(1));
                }
                let refused = link.send(McpMethod::Post, &[], b"{}".to_vec()).await;
                assert!(
                    matches!(&refused, Err(McpHttpError::Refused(words)) if words.contains("not an address that was checked")),
                    "{refused:?}"
                );
            });
    }
}
