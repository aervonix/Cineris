//! Configuration and credentials (`docs/architecture/08-configuration.md`).
//!
//! | Module | What it gives |
//! |---|---|
//! | [`schema`] | Every key of a configuration file, declared once: [`Settings`], its defaults, the trust rules, and the generated JSON Schema and reference page. |
//! | [`load`] | [`load`](load::load): find the layers, check and merge them, and return the [`Loaded`] configuration with the origin of every value. |
//! | [`reload`] | [`LiveConfig`]: notice changed files and reload, keeping the old configuration when the new one has an error. |
//! | [`credentials`] | The credential stores (an owner-only file, Windows Credential Manager) and the lookup order: flag, environment variable, store. |
//! | [`state`] | [`StateDir`]: where the state files live. |
//! | [`discover`] | What other tools left on the machine that could be imported. Reported, never read. |
//! | [`mcp`] | What an MCP server's entry must be to start, and a project's servers read apart from the user's (since step 30). |
//! | [`mcp_json`] | A project's `.mcp.json` read as its servers, and what `${NAME}` means there and in the first run's import (since step 30). |
//! | [`env`], [`dirs`] | The environment and the directories, passed in, never read from the process behind the caller's back. |
//!
//! # What this crate does not do
//!
//! - **It prints no secret.** No key of the configuration file is meant
//!   for one, but a provider's literal header can hold a gateway's key, so
//!   it is a [`cineris_base::Secret`] from the moment it is read and every
//!   view of the configuration shows it redacted. A credential is a
//!   `Secret` too, and the environment's `Debug` form names its variables
//!   without their values.
//! - **It does not decide trust.** Whether a project is trusted is an input
//!   ([`ProjectTrust`]). The trust store and its hashes belong to
//!   `cineris-policy`.
//! - **It does not know the model catalog.** A model name or a reasoning
//!   level is checked for shape here and against the catalog by the crate
//!   that has one.
//! - **It is not the `AuthMethod` layer.** That trait is in `cineris-llm`,
//!   which this crate may not depend on. This crate finds the key and says
//!   where it came from; the core hands it to the provider layer.
//!
//! # Blocking
//!
//! Loading, reloading and the credential stores read and write files, and
//! block. They run at start-up and on the blocking pool.

pub mod credentials;
pub mod dirs;
pub mod discover;
pub mod duration;
pub mod env;
pub mod import;
pub mod key;
pub mod layer;
pub mod load;
pub mod mcp;
pub mod mcp_json;
pub mod reload;
pub mod schema;
pub mod state;
pub mod user_pin;
pub mod write;

mod document;
mod managed;
mod merge;
mod validate;

pub use credentials::{
    Credential, CredentialError, CredentialSource, CredentialStatus, CredentialStore, FileStore,
    StoreKind, open_store, resolve,
};
pub use dirs::{Dirs, ProjectFiles, WorkspaceRoot, find_workspace_root, workspace_root};
pub use env::{Env, Platform};
pub use key::KeyPath;
pub use layer::{Awaits, Diagnostic, LayerKind, Origin, Severity, Withheld};
pub use load::{
    Change, LoadFailure, LoadOptions, Loaded, Override, PlacedRule, ProjectHook, ProjectTrust, load,
};
pub use reload::{LiveConfig, Reload};
pub use schema::{Effect, Settings, Trust, TrustClass};
pub use state::StateDir;
pub use user_pin::{UserClass, UserGate, UserPin, UserPinState};
