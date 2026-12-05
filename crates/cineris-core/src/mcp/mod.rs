//! MCP servers as the harness starts and defines them
//! (`docs/architecture/13-mcp.md`; `docs/steps/30/answered.md`, points 3
//! and 5). `cineris-mcp` knows the protocol and does no input or output of
//! its own: this is where its [`Spawner`](cineris_mcp::Spawner) is filled,
//! and where the configuration's servers become its definitions.
//!
//! | Module | What it holds |
//! |---|---|
//! | [`spawn`] | [`ServerSpawner`]: a local server's program found, its folder, its environment and its confinement, as an extension's program's are. |
//! | `process` | A started server's tree, its three pipes and its staged end. |
//! | [`env`] | [`server_env`]: the explicit list of variables a server is given. |
//! | [`definitions`] | [`definitions`](definitions::definitions): the user's servers and a project's kept-apart ones, as `cineris-mcp`'s definitions. |
//! | `standing` | Whether a server may start, whether a tool is held, and which running servers no longer stand. |
//! | `held` | The session's held tools, and the pin a person's yes writes. |
//! | `trust` | A project's servers in the trust question, in words. |
//! | `stores` | Every read and write of the user's pins and the project's trust that MCP makes: the one place the signed approvals change. |
//! | `given` | [`Given`]: servers and tools a test hands in, judged as a running server's are, and the spawner a test starts servers with. |
//! | `lifecycle` | A session's servers started in the background, their tools registered and listed again, restarted with a wait after a crash, stopped when they no longer stand, and shut down with the session. |
//! | `eras` | Which era each server spoke, kept by its entry's hash. |
//! | `names` | Which source a name goes to when an extension and a server share it. |
//! | `remote` | A remote server's headers resolved as it connects, and the harness's HTTP given to `cineris-mcp`. |
//!
//! **No pin is written without a person** (no trust on first use). A
//! server's entry is pinned as `mcp_server`, its whole entry hashed
//! (`cineris_mcp::hash::server_parts`); each of its tools as `mcp_tool`,
//! `server/tool`, the definition the server sent hashed. The user's in
//! `pins.toml`, a project's with its trust in `trust.toml`: no store of
//! MCP's own.
//!
pub mod definitions;
pub mod env;
pub(crate) mod eras;
mod given;
pub(crate) mod held;
pub(crate) mod lifecycle;
mod manage;
pub(crate) mod names;
mod process;
pub(crate) mod remote;
pub mod spawn;
pub(crate) mod standing;
pub(crate) mod stores;
pub(crate) mod trust;

pub use definitions::{Definitions, Refused, definitions};
pub use env::{EnvParts, ServerEnv, server_env};
pub use given::{Given, GivenTool};
pub(crate) use given::{register_given, servers};
pub use lifecycle::{BEFORE_THE_SPAWN, SHUTDOWN_PHASE_SET, SPAWNED, START_COUNTED};
pub use manage::{
    McpEntry, McpImport, McpImportable, McpListed, McpProbed, McpRemoval, McpToolShown, McpWhose,
    NAMED_NOT_CHECKED, PROJECT_NOT_CHECKED,
};
pub use process::{LINES_QUEUED, MAX_LINE, OUTPUT_QUEUED, QUEUED_BYTES, STAGE_GRACE, STDERR_KEPT};
pub use spawn::{Confinement, ServerSpawner, SpawnerOptions};
