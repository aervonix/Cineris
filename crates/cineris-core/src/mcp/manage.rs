//! What `cineris mcp list`, `inspect`, `approve`, `add`, `import` and
//! `remove` ask the core (step 30's seventh part;
//! `docs/architecture/13-mcp.md`, "Managing servers").
//!
//! **Approval is two questions, each by the hash shown**
//! (`docs/architecture/06-permissions-and-sandbox.md`, "C: approval by the
//! hash shown"):
//!
//! 1. the entry, shown as the configuration's views show it
//!    ([`McpListed::shown`]), with its hash ([`McpListed::hash`]): nothing is
//!    started before the person's yes to it;
//! 2. on that yes, [`Core::mcp_probe`] starts the server as a session of
//!    the project would, confined where its sandbox would enforce, lists
//!    its tools, and stops it: each tool is shown whole, with one hash of
//!    the entry and every tool ([`McpProbed::hash`]). The yes to that pins
//!    the server and every tool shown ([`Core::approve_mcp`]), through the
//!    stores' one write ([`super::stores`]), in the user's pins for the
//!    user's server and with the project's trust for a project's.
//!
//! **What is pinned or unpinned is signed** (the signed approvals step):
//! the second yes, and a removal that takes a pin away, are the person's
//! signed change, made with the key their password made at the yes
//! ([`Core::approve_mcp`], [`Core::remove_mcp`]). Before the password,
//! nothing of the stores is checked here, so what they name is listed as
//! not approved, and a removal lists every pin they name, signed or not.
//!
//! A project's server is started or approved only in a trusted project.
//! Nothing here shows a value of the user's: an entry is shown through the
//! configuration's redacting view, a variable by its name, and a server's
//! standard error only as the process keeps it, masked, for the person.

#![allow(
    clippy::disallowed_methods,
    reason = "managing servers reads and writes the stores and the user's file, outside a session"
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use cineris_base::{CancelToken, ContentHash, ContentHasher, in_code};
use cineris_config::import::ImportedServer;
use cineris_config::{KeyPath, Loaded};
use cineris_mcp::{
    Client, ClientOptions, Launch, Origin, Respawn, ServerDefinition, ServerPipes, ServerProcess,
    SpawnError, StdioClient, ToolCaller, admit_all, hash,
};
use cineris_policy::signed::PersonKey;
use cineris_policy::{Definition, PinStore, ProjectTrust, TrustStore};
use cineris_protocol::ErrorKind;
use cineris_protocol::methods::TrustResourceKind;
use cineris_tools::Tool;

use super::lifecycle::{Kept, PinsSource};
use super::standing::{self, ServerStanding, ToolStanding};
use super::stores::{Change, NotCommitted, Proposal, Stores};
use crate::core::{Core, OpError, error};
use crate::manage::Project;

/// Whose a server is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpWhose {
    /// The user's own configuration's.
    User,
    /// The project's `.cineris/config.toml`'s.
    ProjectConfig,
    /// The project's `.mcp.json`'s.
    ProjectMcpJson,
}

impl McpWhose {
    fn of(origin: Origin) -> Self {
        match origin {
            Origin::User => Self::User,
            Origin::ProjectConfig => Self::ProjectConfig,
            Origin::ProjectMcpJson => Self::ProjectMcpJson,
        }
    }

    /// Whether it is a project's.
    #[must_use]
    pub fn is_project(self) -> bool {
        self != Self::User
    }
}

/// One configured server, as `cineris mcp list` and the first question of
/// `approve` show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpListed {
    /// Its name.
    pub name: String,
    /// Whose it is.
    pub whose: McpWhose,
    /// Its entry and what it is given, in words, no value of the user's in
    /// them; for a refused one, why.
    pub shown: String,
    /// How it stands, in a few words: `approved`, `not approved`, …
    pub standing: &'static str,
    /// Whether it may start as it is.
    pub approved: bool,
    /// The hash of its entry, which the first question's yes names; `None`
    /// for one refused, which cannot be approved.
    pub hash: Option<ContentHash>,
}

/// One tool a server listed, shown whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolShown {
    /// Its name as the server gives it.
    pub name: String,
    /// What is pinned of it, as pretty JSON.
    pub shown: String,
    /// Whether it is pinned as it is now.
    pub approved: bool,
}

/// A server started once and stopped, and what it listed: what the second
/// question shows, and what its yes pins.
#[derive(Debug, Clone)]
pub struct McpProbed {
    /// The server's name.
    pub name: String,
    /// Whose it is.
    pub whose: McpWhose,
    /// Its tools, in its order, each shown whole.
    pub tools: Vec<McpToolShown>,
    /// The tools it listed that a session leaves out, a sentence each.
    pub left_out: Vec<String>,
    /// The end of its standard error, masked, for the person only.
    pub stderr: String,
    /// The hash of its entry and every tool shown, which the second
    /// question's yes names.
    pub hash: ContentHash,
    /// Whether the entry and every tool are pinned as they are already.
    pub approved: bool,
    pins: Vec<Definition>,
    project: Option<Project>,
    /// The variables its starter kept from it.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "read by the unit test of what the starter is given"
        )
    )]
    withheld: Vec<String>,
}

/// What `cineris mcp remove` takes away, before the person's yes.
#[derive(Debug, Clone)]
pub struct McpRemoval {
    /// The server's name.
    pub name: String,
    /// What the yes does, a sentence each.
    pub summary: Vec<String>,
    /// The hash of what the summary lists, which the yes names.
    pub hash: ContentHash,
    /// Whether the yes takes a pin away, and so is the person's signed
    /// change, made with their password (the signed approvals step); a
    /// removal of an entry nothing pins is not.
    pub signed: bool,
    changes: Vec<Change>,
    file: Option<PathBuf>,
}

/// One server found in another client's file of the user's own.
#[derive(Debug, Clone)]
pub struct McpImportable {
    /// The server as it was read, its values masked.
    pub server: ImportedServer,
    /// The file, as a person reads it (`~/.cursor/mcp.json`).
    pub from: String,
    /// Whether the user's configuration has a server of its name already:
    /// then it is not imported.
    pub present: bool,
    /// For one of Claude Code's per-project servers, the project's folder,
    /// as a person reads it: it is offered only there.
    pub folder: Option<String>,
    /// The file a server of its name is offered from already, when an
    /// earlier file has one: then it is not imported.
    pub offered: Option<String>,
}

/// What `cineris mcp import` found, before the person's yes.
#[derive(Debug, Clone)]
pub struct McpImport {
    /// Each server found, in the order of the files.
    pub found: Vec<McpImportable>,
    /// The files that could not be read, with why.
    pub unread: Vec<String>,
    /// The files that hold other folders' servers, each with how many:
    /// those are not offered here (`~/.claude.json`'s per-project entries).
    pub elsewhere: Vec<(String, usize)>,
    /// The hash of the servers the yes adds, as shown.
    pub hash: ContentHash,
}

impl McpImport {
    /// The servers a yes adds: neither refused nor present already.
    pub fn added(&self) -> impl Iterator<Item = &McpImportable> {
        self.found
            .iter()
            .filter(|one| one.server.refused.is_none() && !one.present && one.offered.is_none())
    }
}

/// A server's entry as `cineris mcp add` takes it: no value of the user's,
/// each header's and variable's value read from a variable of theirs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpEntry {
    /// Its program and its arguments, for a local server.
    pub command: Vec<String>,
    /// Its address, for a remote one.
    pub url: Option<String>,
    /// Each header, by the variable its value is read from.
    pub headers: Vec<(String, String)>,
    /// Each variable it is given, by the variable of the user's it is read
    /// from.
    pub env: Vec<(String, String)>,
    /// Whether its program may reach the network.
    pub network: bool,
}

impl McpEntry {
    /// The entry as the configuration writes it.
    fn table(&self) -> toml::Table {
        use toml::Value;
        let from = |pairs: &[(String, String)]| {
            let mut table = toml::Table::new();
            for (name, variable) in pairs {
                let mut source = toml::Table::new();
                source.insert("env".to_owned(), Value::String(variable.clone()));
                table.insert(name.clone(), Value::Table(source));
            }
            table
        };
        let mut table = toml::Table::new();
        if let Some((program, args)) = self.command.split_first() {
            table.insert("command".to_owned(), Value::String(program.clone()));
            if !args.is_empty() {
                table.insert(
                    "args".to_owned(),
                    Value::Array(args.iter().cloned().map(Value::String).collect()),
                );
            }
        }
        if let Some(url) = &self.url {
            table.insert("url".to_owned(), Value::String(url.clone()));
        }
        if !self.headers.is_empty() {
            table.insert("headers".to_owned(), Value::Table(from(&self.headers)));
        }
        if !self.env.is_empty() {
            table.insert("env".to_owned(), Value::Table(from(&self.env)));
        }
        if self.network {
            table.insert("network".to_owned(), Value::Boolean(true));
        }
        table
    }
}

/// How long a server stopped after its probe is given to exit.
const GRACE: Duration = Duration::from_secs(2);

fn failed(code: &'static str, message: impl Into<String>) -> OpError {
    error(ErrorKind::Usage, code, message.into())
}

/// How a server stands in a core whose approvals are not open, when the
/// stores name it at the hash it has now: their word, which nothing here
/// checks before the person's password, and never said to be approved
/// (the signed approvals step; the maintainers' choice for `cineris mcp`).
pub const NAMED_NOT_CHECKED: &str =
    "named, not checked here: it counts in a session opened with your password";

/// How a project's server stands in a core whose approvals are not open,
/// when the store has an entry for the project that does not name it at
/// its hash now: the project's trust is not checked here, and a signed one
/// reads as none (the signed approvals step).
pub const PROJECT_NOT_CHECKED: &str =
    "the project's trust is not checked here: it counts in a session opened with your password";

/// The words of a standing.
fn standing_words(standing: ServerStanding) -> &'static str {
    match standing {
        ServerStanding::Approved => "approved",
        ServerStanding::TurnedOff => "turned off",
        ServerStanding::Changed => "changed since it was approved",
        ServerStanding::NeedsApproval => "not approved",
        ServerStanding::Untrusted => "the project is not trusted",
        ServerStanding::Unjudged => "its approval could not be read",
    }
}

/// The project's configuration twice over: as listed, and as a session
/// of the project would run with it.
pub(crate) struct McpLoads {
    /// Loaded trusted, so that an untrusted project's servers are listed
    /// from its files as they are; nothing of it starts a server or judges
    /// one's confinement.
    pub(crate) listed: Loaded,
    /// Loaded with the project's own trust, when it is not trusted: what
    /// starts a server and judges its confinement, so that a project's
    /// held-back settings (its `sandbox.write`) never reach the user's
    /// server (the full review of part 7, M1). `None` when the project is
    /// trusted: [`listed`](Self::listed) is that load.
    held: Option<Loaded>,
    /// Whether the project is trusted.
    pub(crate) trusted: bool,
}

impl McpLoads {
    /// The configuration a session of the project would run with.
    pub(crate) fn run(&self) -> &Loaded {
        self.held.as_ref().unwrap_or(&self.listed)
    }

    /// The servers: a project's as its files have them (an untrusted
    /// project's are listed, and none of them starts), and the user's as a
    /// session of the project would have them, by [`run`](Self::run), so
    /// that an untrusted project's held-back settings (its
    /// `shell.env_remove`) neither refuse nor change one (the second round
    /// of the review of part 7).
    fn definitions(&self) -> super::Definitions {
        let mut all = super::definitions(&self.listed);
        if self.held.is_some() {
            let run = super::definitions(self.run());
            all.servers.retain(|server| server.origin.is_project());
            all.refused.retain(|refused| refused.origin.is_project());
            all.servers.extend(
                run.servers
                    .into_iter()
                    .filter(|one| !one.origin.is_project()),
            );
            all.refused.extend(
                run.refused
                    .into_iter()
                    .filter(|one| !one.origin.is_project()),
            );
        }
        all
    }
}

impl Core {
    /// The project's configuration, as listed and as run
    /// ([`McpLoads`]), and whether the project is trusted.
    pub(crate) fn mcp_loaded(&self, project: &Project) -> Result<McpLoads, OpError> {
        let trusted =
            self.inner.options.trust_project || self.project_trust(project)?.rules_trusted();
        let listed = self.load(project, cineris_config::ProjectTrust::Trusted)?;
        let held = if trusted {
            None
        } else {
            Some(self.load(project, cineris_config::ProjectTrust::Untrusted)?)
        };
        Ok(McpLoads {
            listed,
            held,
            trusted,
        })
    }

    /// The store's entry for the project, read with no key, when the
    /// core's approvals are not open and there is one that is not a
    /// refusal: what `cineris mcp` cannot check before the password.
    fn mcp_unchecked_trust(&self, project: &Project) -> Option<ProjectTrust> {
        if self.verifier().is_some() {
            return None;
        }
        self.trust_store()
            .ok()?
            .project(&project.key, None)
            .ok()
            .filter(|trust| trust.has_entry() && !trust.is_refused())
    }

    fn mcp_pins(&self, project: &Project, trusted: bool) -> super::lifecycle::PinsNow {
        PinsSource {
            state: self.state_dir(),
            clock: Arc::clone(&self.inner.options.clock),
            project: project.key.clone(),
            trusted: std::sync::atomic::AtomicBool::new(trusted),
            for_the_run: Vec::new(),
            person: Arc::clone(&self.inner.person),
        }
        .read()
    }

    fn mcp_stores(&self, project: &Project) -> Result<Stores, OpError> {
        let state = self.state()?;
        let clock = &self.inner.options.clock;
        Ok(Stores::new(
            Some(PinStore::new(state.pins_file(), Arc::clone(clock))),
            Some((
                TrustStore::new(state.trust_file(), Arc::clone(clock)),
                project.key.clone(),
            )),
            Arc::clone(&self.inner.person),
        ))
    }

    /// The stores, with the core's approvals opened with `key` once it may
    /// sign (`Core::signing_key_refusal`): proposed against what it
    /// approves, and what is committed counts in this core from then on.
    /// `not_done` begins what a refusal says.
    pub(super) fn mcp_signing_stores(
        &self,
        project: &Project,
        key: &PersonKey,
        not_done: &str,
    ) -> Result<Stores, OpError> {
        let refused = |refusal: &dyn std::fmt::Display| {
            error(
                ErrorKind::Usage,
                "key_refused",
                format!("{not_done}: {refusal}."),
            )
        };
        if let Some(refusal) = self.signing_key_refusal(key) {
            return Err(refused(&refusal));
        }
        self.open_approvals(key)
            .map_err(|refusal| refused(&refusal))?;
        self.mcp_stores(project)
    }

    /// Commits `proposal`, signed with `key`; `not_done` begins what a
    /// failure says.
    pub(super) fn mcp_commit_signed(
        stores: &Stores,
        proposal: &Proposal,
        key: &PersonKey,
        not_done: &str,
    ) -> Result<(), OpError> {
        stores
            .commit(proposal, proposal.signed_with(key).as_ref())
            .map_err(|failure| match failure {
                NotCommitted::Moved => error(
                    ErrorKind::Usage,
                    "store_moved",
                    format!(
                        "{not_done}: the approvals changed while you were asked; run it again \
                         to see them as they are now"
                    ),
                ),
                NotCommitted::Unsigned => error(
                    ErrorKind::Internal,
                    "not_signed",
                    format!("{not_done}: the change was not signed with your key"),
                ),
                NotCommitted::Failed(why) => error(
                    ErrorKind::Internal,
                    "store_failed",
                    format!("{not_done}: {why}"),
                ),
            })
    }

    /// Every server the project's sessions would be offered, the user's and
    /// the project's, each as it stands, by name. Blocks.
    ///
    /// # Errors
    ///
    /// When the configuration cannot be loaded or the trust store read.
    pub fn mcp_servers(&self, project: &Project) -> Result<Vec<McpListed>, OpError> {
        let loads = self.mcp_loaded(project)?;
        let (loaded, trusted) = (&loads.listed, loads.trusted);
        let found = loads.definitions();
        let now = self.mcp_pins(project, trusted);
        let pins = now.pins();
        let root = self.resolver(&project.root)?.root().clone();
        let confined = crate::assemble::programs_confined(
            &self.inner,
            loads.run(),
            &root,
            self.state_dir().as_ref(),
        );
        let proposed = super::trust::proposed(loaded);
        // Before the password nothing of the stores is checked here: what
        // they name at the server's hash now, signed or not, is said to be
        // named and not checked, and never approved (the signed approvals
        // step).
        let unchecked = self.verifier().is_none();
        let held = self.mcp_unchecked_trust(project);
        let named_here = |server: &ServerDefinition| {
            let definition = standing::server_definition(server);
            let kind = TrustResourceKind::McpServer;
            if server.origin.is_project() {
                held.as_ref().or(pins.project).is_some_and(|trust| {
                    trust
                        .named(&kind)
                        .iter()
                        .any(|(name, hash)| *name == definition.name && *hash == definition.hash)
                })
            } else {
                pins.user.is_some_and(|user| {
                    user.named().iter().any(|pin| {
                        pin.kind == kind
                            && pin.name == definition.name
                            && pin.hash == definition.hash
                    })
                })
            }
        };
        let mut listed: Vec<McpListed> = found
            .servers
            .iter()
            .map(|server| {
                let standing = standing::server_standing(server, &pins);
                let words = if unchecked
                    && standing != ServerStanding::Approved
                    && standing != ServerStanding::TurnedOff
                    && named_here(server)
                {
                    NAMED_NOT_CHECKED
                } else if standing == ServerStanding::Untrusted && held.is_some() {
                    PROJECT_NOT_CHECKED
                } else {
                    standing_words(standing)
                };
                let entry = proposed
                    .iter()
                    .find(|one| one.definition.name == server.name && server.origin.is_project())
                    .map(|one| one.entry.clone())
                    .or_else(|| {
                        loads
                            .run()
                            .value(&KeyPath::new(["mcp", "servers", &server.name]))
                    })
                    .unwrap_or(toml::Value::Table(toml::Table::new()));
                let shown = super::trust::detail(
                    &super::trust::Proposed {
                        definition: server.clone(),
                        entry,
                    },
                    standing == ServerStanding::Changed,
                    confined,
                );
                McpListed {
                    name: server.name.clone(),
                    whose: McpWhose::of(server.origin),
                    shown,
                    standing: words,
                    approved: standing.may_start(),
                    hash: Some(standing::server_definition(server).hash),
                }
            })
            .collect();
        listed.extend(found.refused.iter().map(|refused| McpListed {
            name: refused.name.clone(),
            whose: McpWhose::of(refused.origin),
            shown: refused.notice(),
            standing: "refused",
            approved: false,
            hash: None,
        }));
        listed.sort_by(|first, second| first.name.cmp(&second.name));
        Ok(listed)
    }

    /// The server `name` started once, as a session of `project` would
    /// start it, its tools listed, and stopped: on the person's yes to its
    /// entry, whose hash `entry` is (the first question). A project's only
    /// in a trusted project. Blocks while it starts.
    ///
    /// # Errors
    ///
    /// When there is no such server, its entry is not at `entry` any more,
    /// it is a project's and the project is not trusted, or it could not be
    /// started or its tools listed.
    pub async fn mcp_probe(
        &self,
        project: &Project,
        name: &str,
        entry: &ContentHash,
    ) -> Result<McpProbed, OpError> {
        self.probe(project, name, entry, false).await
    }

    /// [`mcp_probe`](Self::mcp_probe) of a server approved as it is, and of
    /// no other: what `cineris mcp inspect` starts, with no question (the
    /// full review of part 7, M2: the rule was the command line's alone).
    ///
    /// # Errors
    ///
    /// As [`mcp_probe`](Self::mcp_probe)'s, and when the server is not
    /// approved as it is: then nothing is started.
    pub async fn mcp_inspect(
        &self,
        project: &Project,
        name: &str,
        entry: &ContentHash,
    ) -> Result<McpProbed, OpError> {
        self.probe(project, name, entry, true).await
    }

    async fn probe(
        &self,
        project: &Project,
        name: &str,
        entry: &ContentHash,
        approved_only: bool,
    ) -> Result<McpProbed, OpError> {
        let loads = self.mcp_loaded(project)?;
        let trusted = loads.trusted;
        let server = loads
            .definitions()
            .servers
            .into_iter()
            .find(|server| server.name == name)
            .ok_or_else(|| {
                failed(
                    "no_such_server",
                    format!(
                        "no MCP server that can start is named `{}`: `cineris mcp list` lists them",
                        in_code(name)
                    ),
                )
            })?;
        if standing::server_definition(&server).hash != *entry {
            return Err(failed(
                "server_changed",
                format!(
                    "the entry of `{}` changed since it was shown: nothing was started",
                    in_code(name)
                ),
            ));
        }
        if server.origin.is_project() && !trusted {
            // Before the password, the store's entry for the project is not
            // checked here: its servers are approved with its trust (the
            // signed approvals step).
            return Err(failed(
                "project_not_trusted",
                if self.mcp_unchecked_trust(project).is_some() {
                    "this project's trust is not checked here, and none of its servers is \
                     started before it is: `cineris permissions trust` approves its MCP servers \
                     with the project's trust, at your password"
                } else {
                    "this project is not trusted, and none of its servers is started: `cineris \
                     permissions trust` trusts it"
                },
            ));
        }
        if approved_only
            && standing::server_standing(&server, &self.mcp_pins(project, trusted).pins())
                != ServerStanding::Approved
        {
            return Err(failed(
                "server_not_approved",
                format!(
                    "`{}` is not approved, and is not started until it is: `cineris mcp approve \
                     {}`",
                    in_code(name),
                    in_code(name)
                ),
            ));
        }
        // The server is the user's as `run()` has it, or a project's in a
        // trusted project, where the two loads are one: it is started by
        // `run()` alone, so nothing held back reaches it.
        if !server.enabled {
            return Err(failed(
                "server_turned_off",
                format!(
                    "`{}` is turned off in its entry: nothing was started",
                    in_code(name)
                ),
            ));
        }
        let listed = self
            .mcp_list_tools(loads.run(), project, &server, trusted)
            .await?;
        let now = self.mcp_pins(project, trusted);
        let caller: Arc<dyn ToolCaller> = Arc::new(Unreached);
        let admitted = admit_all(&server, &listed.tools, &caller);
        let kept: Vec<_> = listed
            .tools
            .iter()
            .filter(|tool| {
                admitted
                    .tools
                    .iter()
                    .any(|admitted| admitted.spec().name == tool.name)
            })
            .cloned()
            .collect();
        let judged = standing::tools(&server, &kept, &now.pins());
        let entry_definition = standing::server_definition(&server);
        let mut hasher = ContentHasher::new();
        let mut pins = vec![entry_definition.clone()];
        for one in std::iter::once(&entry_definition).chain(judged.iter().map(|j| &j.definition)) {
            hasher.update(one.name.as_bytes());
            hasher.update(&[0]);
            hasher.update(one.hash.to_string().as_bytes());
            hasher.update(&[0]);
        }
        let tools: Vec<McpToolShown> = kept
            .iter()
            .zip(&judged)
            .map(|(tool, judged)| McpToolShown {
                name: tool.name.clone(),
                shown: serde_json::to_string_pretty(&judged.shown).unwrap_or_default(),
                approved: judged.standing == ToolStanding::Approved,
            })
            .collect();
        pins.extend(judged.iter().map(|judged| judged.definition.clone()));
        let approved = standing::server_standing(&server, &now.pins()) == ServerStanding::Approved
            && tools.iter().all(|tool| tool.approved);
        Ok(McpProbed {
            name: server.name.clone(),
            whose: McpWhose::of(server.origin),
            tools,
            left_out: admitted
                .left_out
                .iter()
                .map(|left| left.to_string())
                .collect(),
            stderr: listed.stderr,
            hash: hasher.finish(),
            approved,
            pins,
            project: server.origin.is_project().then(|| project.clone()),
            withheld: listed.withheld,
        })
    }

    /// Starts `server`, lists its tools and stops it.
    async fn mcp_list_tools(
        &self,
        loaded: &Loaded,
        project: &Project,
        server: &ServerDefinition,
        trusted: bool,
    ) -> Result<Listed, OpError> {
        let state = self.state()?;
        let root = self.resolver(&project.root)?.root().clone();
        let (spawner, remote) =
            crate::assemble::mcp_starter(&self.inner, loaded, &root, &state, trusted);
        let timer = Arc::clone(&self.inner.options.timer);
        let cancel = CancelToken::new();
        let not_started = |why: String| {
            failed(
                "server_not_started",
                format!("`{}` {why}", in_code(&server.name)),
            )
        };
        let (client, process): (Box<dyn Client>, Option<Arc<dyn ServerProcess>>) = match &server
            .launch
        {
            Launch::Remote { .. } => {
                let client =
                    super::remote::connect(server, &remote, None, timer, ClientOptions::default())
                        .await
                        .map_err(|failure| {
                            not_started(format!("could not be reached: {failure}"))
                        })?;
                (Box::new(client), None)
            }
            Launch::Local { .. } => {
                let pipes = spawner
                    .spawn(server)
                    .map_err(|failure| not_started(format!("could not be started: {failure}")))?;
                let process: Arc<dyn ServerProcess> = Arc::from(pipes.process);
                let pipes = ServerPipes {
                    input: pipes.input,
                    output: pipes.output,
                    process: Box::new(Kept(Arc::clone(&process))),
                };
                let respawn: Respawn = Arc::new(|| {
                    Box::pin(async {
                        Err(SpawnError::Failed(
                            "it is started once, to list its tools".to_owned(),
                        ))
                    })
                });
                let client =
                    StdioClient::connect(server, pipes, respawn, timer, ClientOptions::default())
                        .await;
                match client {
                    Ok(client) => (Box::new(client), Some(process)),
                    Err(failure) => {
                        process.shutdown(GRACE).await;
                        return Err(not_started(format!(
                            "did not start: {failure}{}",
                            tail_said(&process.stderr_tail())
                        )));
                    }
                }
            }
        };
        let tools = client.list_tools(&cancel).await;
        client.shutdown().await;
        let stderr = match &process {
            Some(process) => {
                process.shutdown(GRACE).await;
                process.stderr_tail()
            }
            None => String::new(),
        };
        let tools = tools.map_err(|failure| {
            not_started(format!(
                "started, and its tools could not be listed: {failure}{}",
                tail_said(&stderr)
            ))
        })?;
        Ok(Listed {
            tools,
            stderr,
            withheld: remote.withheld.clone(),
        })
    }

    /// Pins the server `probed` and every tool it showed, on the person's
    /// yes to them (the second question): in the user's pins for the
    /// user's server, with the project's trust for a project's. The yes is
    /// the person's signed change (the signed approvals step): proposed
    /// against the stores as they stand with `key`, which their password
    /// made at the yes, signed with it and committed; and the core's
    /// approvals are opened with `key`. What was written, a sentence each.
    /// Blocks.
    ///
    /// # Errors
    ///
    /// When `key` may not sign (`Core::signing_key_refusal`: nothing is
    /// written), there is no state directory, or a store could not be
    /// written (the stores changed while the person was asked among the
    /// reasons: ask again).
    pub fn approve_mcp(
        &self,
        project: &Project,
        probed: &McpProbed,
        key: &PersonKey,
    ) -> Result<Vec<String>, OpError> {
        let not_done = format!(
            "`{}` was not approved, and nothing was pinned",
            in_code(&probed.name)
        );
        let stores = self.mcp_signing_stores(project, key, &not_done)?;
        let change = match &probed.project {
            Some(_) => Change::PinProjects(probed.pins.clone()),
            None => Change::PinUsers(probed.pins.clone()),
        };
        let proposal = stores.propose(change);
        Self::mcp_commit_signed(&stores, &proposal, key, &not_done)?;
        let mut summary = proposal.summary.clone();
        // The fold at the person's password, said with what was signed.
        summary.extend(self.fold_at_password(key, project, None));
        Ok(summary)
    }

    /// What removing the server `name` would take away: for the user's,
    /// its entry in the user's file and its pins and its tools'; for a
    /// project's, the project's approval of it and of its tools (its entry
    /// is the project's, and stays). Blocks.
    ///
    /// # Errors
    ///
    /// When there is nothing of that name to take away, or a store or the
    /// configuration cannot be read.
    pub fn mcp_removal(&self, project: &Project, name: &str) -> Result<McpRemoval, OpError> {
        let stores = self.mcp_stores(project)?;
        let loads = self.mcp_loaded(project)?;
        let trusted = loads.trusted;
        let found = loads.definitions();
        let whose = found
            .servers
            .iter()
            .find(|server| server.name == name)
            .map(|server| server.origin)
            .or_else(|| {
                found
                    .refused
                    .iter()
                    .find(|refused| refused.name == name)
                    .map(|refused| refused.origin)
            });
        let tool_prefix = hash::tool_pin_name(name, "");
        let ours = |kind: &TrustResourceKind, pinned: &str| match kind {
            TrustResourceKind::McpServer => pinned == name,
            TrustResourceKind::McpTool => pinned.starts_with(&tool_prefix),
            _ => false,
        };
        let mut changes = Vec::new();
        let mut file = None;
        // Read before the password, so with no key: every pin the stores
        // name, signed or not, the held list's included, which the signed
        // removal takes away (the signed approvals step).
        if whose.is_some_and(Origin::is_project) {
            let now = self.mcp_pins(project, trusted);
            let pinned: Vec<Definition> = now
                .pins()
                .project
                .map(|trust| {
                    [TrustResourceKind::McpServer, TrustResourceKind::McpTool]
                        .into_iter()
                        .flat_map(|kind| {
                            trust
                                .held(&kind)
                                .into_iter()
                                .filter(|(pinned, _)| ours(&kind, pinned))
                                .map(|(pinned, hash)| Definition {
                                    kind: kind.clone(),
                                    name: pinned,
                                    hash,
                                })
                                .collect::<Vec<_>>()
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !pinned.is_empty() {
                changes.push(Change::UnpinProjects(pinned));
            }
        } else {
            let user = stores.user_pins_unchecked();
            for pin in user.iter().flat_map(|user| user.held()) {
                if ours(&pin.kind, &pin.name) {
                    changes.push(Change::UnpinUsers(pin.kind.clone(), pin.name.clone()));
                }
            }
            if whose == Some(Origin::User) {
                file = self.user_config_file();
            }
        }
        let mut summary: Vec<String> = changes
            .iter()
            .flat_map(|change| stores.propose(change.clone()).summary)
            .collect();
        if let Some(file) = &file {
            summary.push(format!("Take its entry out of `{}`.", self.shown(file)));
        }
        if summary.is_empty() {
            return Err(failed(
                "nothing_to_remove",
                format!(
                    "no MCP server named `{}` is in your configuration or approved: `cineris mcp \
                     list` lists them",
                    in_code(name)
                ),
            ));
        }
        let mut hasher = ContentHasher::new();
        for line in &summary {
            hasher.update(line.as_bytes());
            hasher.update(&[0]);
        }
        Ok(McpRemoval {
            name: name.to_owned(),
            summary,
            hash: hasher.finish(),
            signed: !changes.is_empty(),
            changes,
            file,
        })
    }

    /// Takes away what `removal` listed, on the person's yes to it: the
    /// pins first, then the entry. Taking a pin away is the person's signed
    /// change (the signed approvals step): proposed again with `key`, which
    /// their password made at the yes, signed with it and committed, and
    /// the core's approvals opened with it. A removal that takes no pin
    /// away needs no key. Gives the lines of the fold at the person's
    /// password ([`Core::fold_at_password`]), when a key was given. Blocks.
    ///
    /// # Errors
    ///
    /// When the removal takes a pin away and `key` is `None` or may not
    /// sign (nothing is changed), or a store or the user's file could not
    /// be written.
    pub fn remove_mcp(
        &self,
        project: &Project,
        removal: &McpRemoval,
        key: Option<&PersonKey>,
    ) -> Result<Vec<String>, OpError> {
        let not_done = format!(
            "`{}` was not removed, and nothing was changed",
            in_code(&removal.name)
        );
        let mut folded = Vec::new();
        if removal.signed {
            let Some(key) = key else {
                return Err(error(
                    ErrorKind::Usage,
                    "key_needed",
                    format!(
                        "{not_done}: what approved it is signed, and only your password takes \
                         it away"
                    ),
                ));
            };
            let stores = self.mcp_signing_stores(project, key, &not_done)?;
            for change in &removal.changes {
                let proposal = stores.propose(change.clone());
                Self::mcp_commit_signed(&stores, &proposal, key, &not_done)?;
            }
            // The fold at the person's password.
            folded = self.fold_at_password(key, project, None);
        }
        if let Some(file) = &removal.file {
            cineris_config::write::remove_server(file, &removal.name)
                .map_err(|failure| error(ErrorKind::Config, "not_written", failure.to_string()))?;
        }
        Ok(folded)
    }

    /// Writes the server `name`'s `entry` into the user's own file: not
    /// approved, and started by no session until it is. Blocks.
    ///
    /// # Errors
    ///
    /// When the entry would be refused once read (nothing is written:
    /// the full review of part 7, L4), or the user's file is not known,
    /// has a server of that name, or cannot be written as only this change.
    pub fn add_mcp(
        &self,
        project: &Project,
        name: &str,
        entry: &McpEntry,
    ) -> Result<String, OpError> {
        let table = entry.table();
        let loads = self.mcp_loaded(project)?;
        let settings = &loads.run().settings;
        let problem = cineris_config::mcp::user_entry_problem(
            name,
            &table,
            &crate::provider::key_variables(settings),
            &settings.shell.env_remove,
        );
        if let Some(why) = problem {
            return Err(failed(
                "server_refused",
                format!(
                    "`{}` was not added, and nothing was written: {why}",
                    in_code(name)
                ),
            ));
        }
        self.add_mcp_table(name, &table)
    }

    fn add_mcp_table(&self, name: &str, entry: &toml::Table) -> Result<String, OpError> {
        let file = self.user_config_file().ok_or_else(|| {
            error(
                ErrorKind::Config,
                "no_user_config",
                "the user's configuration file could not be worked out",
            )
        })?;
        cineris_config::write::add_server(&file, name, entry)
            .map_err(|failure| error(ErrorKind::Config, "not_written", failure.to_string()))?;
        Ok(self.shown(&file))
    }

    /// The servers in other clients' files of the user's own (never a
    /// project's): what `cineris mcp import` shows before its yes; only
    /// those `names` names, when it names any. Blocks.
    ///
    /// # Errors
    ///
    /// When the user's configuration cannot be loaded, or a name given is
    /// of no server found.
    pub fn mcp_import(&self, project: &Project, names: &[String]) -> Result<McpImport, OpError> {
        // The configuration a session of the project runs with: an
        // untrusted project's settings hide no file or name of the user's.
        let loads = self.mcp_loaded(project)?;
        let loaded = loads.run();
        let env = &self.inner.options.env;
        let present = |name: &str| {
            loaded
                .value(&KeyPath::new(["mcp", "servers", name]))
                .is_some()
        };
        let mut found = Vec::new();
        let mut unread = Vec::new();
        let mut elsewhere = Vec::new();
        let mut compat = loaded.settings.compat.clone();
        compat.mcp = true;
        for file in cineris_config::discover::discover(env, None, &compat) {
            if file.kind != cineris_config::discover::FoundKind::McpServers
                || file.scope != cineris_config::discover::Scope::User
            {
                continue;
            }
            let from = self.shown(&file.path);
            // Claude Code's per-project servers of this project's folder
            // alone (the full review of part 7, L3).
            match cineris_config::import::read_servers_for(&file.path, Some(&project.root)) {
                Ok(read) => {
                    if read.elsewhere > 0 {
                        elsewhere.push((from.clone(), read.elsewhere));
                    }
                    for server in read.servers {
                        // A name met in an earlier file is that file's: one
                        // entry a name, so the yes is never half done.
                        let offered = found
                            .iter()
                            .find(|one: &&McpImportable| {
                                one.server.name == server.name && one.offered.is_none()
                            })
                            .map(|one| one.from.clone());
                        found.push(McpImportable {
                            present: present(&server.name),
                            folder: server.folder.as_ref().map(|_| project.shown.clone()),
                            server,
                            from: from.clone(),
                            offered,
                        });
                    }
                }
                Err(failure) => unread.push(format!("`{from}`: {failure}")),
            }
        }
        if !names.is_empty() {
            if let Some(missing) = names
                .iter()
                .find(|name| !found.iter().any(|one| one.server.name == **name))
            {
                return Err(failed(
                    "no_such_server",
                    format!(
                        "no other client's file of yours has a server named `{}`: `cineris mcp \
                         import` lists them",
                        in_code(missing)
                    ),
                ));
            }
            found.retain(|one| names.contains(&one.server.name));
        }
        let mut import = McpImport {
            found,
            unread,
            elsewhere,
            hash: ContentHash::of(b""),
        };
        // Of what is written, whole: the entry the yes writes, its
        // variables' and headers' names and every argument included (the
        // full review of part 7, L1: a hash of what was shown alone left a
        // masked argument out of it).
        let mut hasher = ContentHasher::new();
        for one in import.added() {
            hasher.update(one.server.name.as_bytes());
            hasher.update(&[0]);
            let entry = cineris_config::write::imported_entry(&one.server);
            hasher.update(toml::Value::Table(entry).to_string().as_bytes());
            hasher.update(&[0]);
        }
        import.hash = hasher.finish();
        Ok(import)
    }

    /// Writes each server `import` adds into the user's own file, on the
    /// person's yes to them, none approved: the names written. Blocks.
    ///
    /// # Errors
    ///
    /// When the user's file could not be written; those before were.
    pub fn import_mcp(&self, import: &McpImport) -> Result<Vec<String>, OpError> {
        let mut written = Vec::new();
        for one in import.added() {
            let entry = cineris_config::write::imported_entry(&one.server);
            self.add_mcp_table(&one.server.name, &entry)?;
            written.push(one.server.name.clone());
        }
        Ok(written)
    }
}

/// A server's tools as listed, and its standard error's end.
struct Listed {
    tools: Vec<cineris_mcp::ToolDefinition>,
    stderr: String,
    /// The variables the starter keeps from the server: what it was given
    /// to start it with, for the unit test.
    withheld: Vec<String>,
}

/// What a server said on its standard error, after a failure, for the
/// person.
fn tail_said(tail: &str) -> String {
    let tail = tail.trim();
    if tail.is_empty() {
        String::new()
    } else {
        format!("\nThe end of what it wrote to its standard error:\n{tail}")
    }
}

/// The caller the tools of a probe are admitted with: none is ever called.
struct Unreached;

impl ToolCaller for Unreached {
    fn call<'a>(
        &'a self,
        _tool: &'a str,
        _arguments: cineris_tools::Json,
        _cancel: &'a CancelToken,
    ) -> cineris_tools::BoxFuture<'a, Result<cineris_mcp::CallOutput, cineris_mcp::ClientError>>
    {
        Box::pin(async {
            Err(cineris_mcp::ClientError::Stopped(
                "the server was started only to list its tools".to_owned(),
            ))
        })
    }
}

#[cfg(test)]
mod tests;
