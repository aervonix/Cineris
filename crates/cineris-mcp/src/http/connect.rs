//! A remote server's client: its era found over HTTP, and the [`Client`]
//! (`docs/steps/30/answered.md`, points 0 and 1; the research notes'
//! sections 2.10 and 6 E and F).
//!
//! A modern request comes first: `server/discover`. A result, or one of the
//! modern errors, is a modern server. A 400 whose body is not a modern
//! error is a legacy server, spoken to with `initialize`. A 404 with
//! `-32601` is a modern server that does not know the method. A 401 or 403
//! is never taken as either era: the start fails, saying the credentials
//! were refused. The discovery is sent again once, with a new id, when its
//! stream breaks.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cineris_base::{CancelToken, SharedTimer};
use cineris_tools::{BoxFuture, Json};
use tokio::task::AbortHandle;

use super::headers::param_headers;
use super::transport::{Failure, HttpTransport};
use super::{HttpServer, Reach};
use crate::client::{CallOutput, Client, ClientError, Era, ServerInfo, ToolDefinition};
use crate::connect::{declined, only_legacy};
use crate::definition::{Launch, ServerDefinition};
use crate::jsonrpc;
use crate::session::{
    Agreed, ClientOptions, Declined, Limit, Probe, Router, Rpc, Session, bounded, discover_params,
    initialize, probed,
};
use crate::transport::{Transport, lock};
use crate::wire;

/// A remote server, connected over Streamable HTTP.
pub struct HttpClient {
    info: ServerInfo,
    session: Arc<Session>,
    transport: Arc<HttpTransport>,
    listen: Option<AbortHandle>,
    call_timeout: Duration,
    grace: Duration,
    shut: AtomicBool,
    left_out: Mutex<Vec<(String, String)>>,
}

impl std::fmt::Debug for HttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpClient")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

impl HttpClient {
    /// Connects to the remote server `definition` names, finding its era
    /// over HTTP, or speaking `known`'s at once (a legacy server that
    /// refuses `initialize` is asked what it speaks after all). The whole
    /// start is held to the definition's start limit. Must be called
    /// inside a Tokio runtime.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotStarted`] for a URL or an address the rules
    /// refuse, credentials refused, or a server that speaks no revision the
    /// client does; [`ClientError::TimedOut`] past the start limit.
    pub async fn connect(
        definition: &ServerDefinition,
        server: HttpServer,
        timer: SharedTimer,
        options: ClientOptions,
        known: Option<Era>,
    ) -> Result<Self, ClientError> {
        let Launch::Remote { url, .. } = &definition.launch else {
            return Err(ClientError::NotStarted(
                "it is not a remote server".to_owned(),
            ));
        };
        let reach = if definition.origin.is_project() {
            Reach::Project
        } else {
            Reach::User
        };
        let current: Mutex<Option<Arc<HttpTransport>>> = Mutex::new(None);
        let start = async {
            let link = server
                .connector
                .open(&definition.name, url, reach)
                .await
                .map_err(|error| ClientError::NotStarted((server.redact)(&error.to_string())))?;
            let router = Arc::new(Router::new());
            let transport = HttpTransport::new(
                link,
                server.headers.clone(),
                Arc::clone(&server.redact),
                Arc::clone(&router) as _,
                Arc::clone(&timer),
            );
            *lock(&current) = Some(Arc::clone(&transport));
            let rpc = Rpc::new(
                Arc::clone(&transport) as Arc<dyn Transport>,
                options.max_in_flight,
            );
            let agreed = match known {
                Some(Era::Legacy) => match initialize(&rpc).await {
                    Ok(agreed) => agreed,
                    Err(Declined::Answered(_)) => probe(&transport, &rpc).await?,
                    Err(other) => return Err(declined(other)),
                },
                _ => probe(&transport, &rpc).await?,
            };
            Ok((rpc, router, transport, agreed))
        };
        let mut limit = Limit::new(&timer, "start", definition.start_timeout);
        let (rpc, router, transport, agreed) =
            match bounded(start, Some(&mut limit), None).await {
                Ok(Ok(started)) => started,
                Ok(Err(error)) | Err(error) => {
                    let transport = lock(&current).take();
                    if let Some(transport) = transport {
                        transport.shutdown(options.shutdown_grace).await;
                    }
                    return Err(error);
                }
            };
        let info = ServerInfo {
            era: agreed.era,
            version: agreed.version.clone(),
            name: agreed.name.clone(),
            list_changed: agreed.list_changed,
        };
        let grace = options.shutdown_grace;
        let session = Session::new(rpc, router, agreed.era, agreed.version, timer, options);
        let listen = (agreed.era == Era::Modern && agreed.list_changed)
            .then(|| tokio::spawn(Arc::clone(&session).listen()).abort_handle());
        Ok(Self {
            info,
            session,
            transport,
            listen,
            call_timeout: definition.call_timeout,
            grace,
            shut: AtomicBool::new(false),
            left_out: Mutex::new(Vec::new()),
        })
    }

    /// The tools the last listing left out for their `x-mcp-header`
    /// annotations, each with why.
    #[must_use]
    pub fn left_out(&self) -> Vec<(String, String)> {
        lock(&self.left_out).clone()
    }

    /// Whether the change stream is open and acknowledged.
    #[must_use]
    pub fn listening(&self) -> bool {
        self.session.router().listen_acked()
    }

    /// As [`crate::StdioClient::expired`].
    #[must_use]
    pub fn expired(&self) -> tokio::sync::watch::Receiver<u64> {
        self.session.router().expired()
    }

    async fn list(&self, cancel: &CancelToken) -> Result<Vec<ToolDefinition>, ClientError> {
        let mut tools = self.session.list_tools(cancel).await?;
        if self.info.era != Era::Modern {
            return Ok(tools);
        }
        // A tool whose annotations break the rules is left out, as the
        // specification requires of a client over HTTP.
        let mut params = HashMap::new();
        let mut left = Vec::new();
        tools.retain(|tool| match param_headers(&tool.input_schema) {
            Ok(found) => {
                params.insert(tool.name.clone(), found);
                true
            }
            Err(why) => {
                left.push((tool.name.clone(), why));
                false
            }
        });
        self.transport.set_params(params);
        *lock(&self.left_out) = left;
        Ok(tools)
    }
}

/// Asks the server what it speaks, by HTTP's evidence.
async fn probe(transport: &HttpTransport, rpc: &Rpc) -> Result<Agreed, ClientError> {
    let version = wire::MODERN_VERSIONS[0];
    for _ in 0..2 {
        let id = rpc.next_id();
        let message = jsonrpc::request(id, "server/discover", discover_params(version));
        let answered = match transport.exchange(id, &message).await {
            Ok(answer) => Ok(answer),
            Err(Failure::Status {
                status: status @ (401 | 403),
                shown,
                ..
            }) => {
                return Err(ClientError::NotStarted(format!(
                    "it refused the request's credentials (HTTP {status}){shown}"
                )));
            }
            Err(Failure::Status {
                status: 404,
                error: Some(error),
                ..
            }) if error.code == jsonrpc::METHOD_NOT_FOUND => {
                return Err(ClientError::NotStarted(
                    "it answered as a modern server that does not know `server/discover`"
                        .to_owned(),
                ));
            }
            Err(Failure::Status {
                status: 400,
                error: Some(error),
                ..
            }) if matches!(
                error.code,
                wire::HEADER_MISMATCH | wire::MISSING_CLIENT_CAPABILITY | wire::UNSUPPORTED_VERSION
            ) =>
            {
                Ok(Err(error))
            }
            Err(Failure::Status { status: 400, .. }) => return legacy(rpc).await,
            Err(Failure::Status { status, shown, .. }) => {
                return Err(ClientError::NotStarted(format!(
                    "it answered `server/discover` with HTTP status {status}{shown}"
                )));
            }
            // Sent again once, with a new id.
            Err(Failure::Broken(_)) => continue,
            Err(other) => {
                let error = match transport.failed(other) {
                    Err(error) => error,
                    Ok(_) => ClientError::Protocol("an answer from nowhere".to_owned()),
                };
                return Err(ClientError::NotStarted(error.to_string()));
            }
        };
        return match probed(answered, version) {
            Probe::Modern(agreed) => Ok(agreed),
            Probe::Legacy => legacy(rpc).await,
            Probe::Unsupported(supported) if only_legacy(&supported) => legacy(rpc).await,
            Probe::Unsupported(supported) => Err(ClientError::NotStarted(format!(
                "it speaks the modern era, and none of the {} revisions it named is one this \
                 client speaks ({})",
                supported.len(),
                wire::MODERN_VERSIONS.join(", ")
            ))),
            Probe::Refused(why) => Err(ClientError::NotStarted(why)),
            Probe::Exited(error) | Probe::Failed(error) => Err(error),
        };
    }
    Err(ClientError::NotStarted(
        "the stream of its answer to `server/discover` broke twice".to_owned(),
    ))
}

/// The legacy handshake.
async fn legacy(rpc: &Rpc) -> Result<Agreed, ClientError> {
    initialize(rpc).await.map_err(declined)
}

impl Client for HttpClient {
    fn info(&self) -> &ServerInfo {
        &self.info
    }

    fn list_tools<'a>(
        &'a self,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<Vec<ToolDefinition>, ClientError>> {
        Box::pin(self.list(cancel))
    }

    fn call<'a>(
        &'a self,
        tool: &'a str,
        arguments: Json,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<CallOutput, ClientError>> {
        Box::pin(async move {
            self.session
                .call(tool, &arguments, cancel, self.call_timeout)
                .await
        })
    }

    fn changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.session.router().changes()
    }

    fn closed(&self) -> BoxFuture<'_, ClientError> {
        self.transport.closed()
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if self.shut.swap(true, Ordering::AcqRel) {
                return;
            }
            self.session.stop();
            if let Some(listen) = &self.listen {
                listen.abort();
            }
            self.transport.shutdown(self.grace).await;
        })
    }
}

impl Drop for HttpClient {
    fn drop(&mut self) {
        if self.shut.swap(true, Ordering::AcqRel) {
            return;
        }
        self.session.stop();
        if let Some(listen) = &self.listen {
            listen.abort();
        }
        if tokio::runtime::Handle::try_current().is_ok() {
            let (transport, grace) = (Arc::clone(&self.transport), self.grace);
            tokio::spawn(async move { transport.shutdown(grace).await });
        } else {
            self.transport.abandon();
        }
    }
}
