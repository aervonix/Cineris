//! The MCP client. Registers server tools with the dynamic-tool registry and reads other clients'
//! server definitions (`docs/architecture/13-mcp.md`).
//!
//! This crate knows MCP and does no input or output of its own: the harness
//! gives it a way to start a local server's process ([`Spawner`]) and, for
//! remote servers, a way to make HTTP requests. Everything the rest of the
//! harness does with a server goes through [`Client`], whichever
//! implementation of the protocol is behind it.
//!
//! | Module | What it holds |
//! |---|---|
//! | [`definition`] | [`ServerDefinition`]: a server as the configuration gives it, with where it came from. |
//! | [`client`] | [`Client`]: one connected server, its tools, its calls and its changes. |
//! | [`process`] | [`Spawner`]: how the harness starts a local server, and the pipes it gives back. |
//! | [`StdioClient`] | Our own client of the protocol, both eras, over a local server's standard input and output. |
//! | [`http`] | [`HttpClient`]: a remote server, both eras, over Streamable HTTP, through the harness's checked HTTP ([`http::Connector`]). |
//! | [`tool`] | [`McpTool`]: one server tool as the registry holds it; [`admit_all`], which says which of a server's tools are registered; [`register`]. |
//! | [`hash`] | What a server's and a tool's pins are of. |
//! | `fake` (feature `test-kit`) | Fake servers of both eras, scripted, for tests, local (`fake::FakeServer`) and remote (`fake::http::FakeHttp`); and `fake::client::FakeClient`, a [`Client`] the test scripts. |
//!
//! Inside, the client is in layers: `jsonrpc` reads and writes the
//! messages; a `transport` carries them (`stdio`, or Streamable HTTP in
//! [`http`]) and matches answers to requests; a `session` speaks the protocol
//! over any transport; `connect` finds a local server's era and makes the
//! [`StdioClient`]; `wire` reads the tools part of the protocol's types.

pub mod client;
mod connect;
pub mod definition;
#[cfg(feature = "test-kit")]
pub mod fake;
pub mod hash;
pub mod http;
mod jsonrpc;
pub mod process;
mod session;
mod stdio;
pub mod tool;
mod transport;
mod wire;

pub use cineris_tools::Hold;
pub use client::{CallOutput, Client, ClientError, Content, Era, ServerInfo, ToolDefinition};
pub use connect::{Respawn, StdioClient, respawn_with};
pub use definition::{EnvEntry, Expose, Launch, Origin, ServerDefinition, ValueSource};
pub use http::{HttpClient, HttpServer};
pub use process::{
    LineError, SKIPPED, ServerPipes, ServerProcess, SpawnError, Spawner, skipped_line,
};
pub use session::{
    ClientOptions, LISTEN_AGAIN, MAX_LISTING_BYTES, MAX_PAGES, MAX_ROUNDS, MAX_TOOLS,
};
pub use tool::{
    Admitted, LeftOut, McpTool, ToolCaller, WhyLeftOut, admit, admit_all, is_tool_name, register,
    unregister,
};
