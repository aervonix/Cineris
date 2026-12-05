//! Loading configuration: find the files, read and check each layer, merge
//! them, and read the settings from the result
//! (`docs/architecture/08-configuration.md`).
//!
//! [`load`] either returns a [`Loaded`] configuration or a [`LoadFailure`]
//! that lists everything that is wrong, in every layer, so that one run
//! shows it all. There is no partly loaded configuration: a caller that
//! already has one keeps it (see [`crate::LiveConfig`]).
//!
//! Loading blocks: it reads up to four small files. It runs at start-up
//! and, for a reload, on the blocking pool.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "reads the configuration files; runs at start-up and on the blocking pool"
)]

use std::collections::BTreeMap;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

use cineris_protocol::lease::Rule;
use toml::Value;

use crate::dirs::{Dirs, ProjectFiles, ProjectLocator};
use crate::document::{self, Document};
use crate::env::Env;
use crate::key::KeyPath;
use crate::layer::{Diagnostic, LayerKind, Origin, Severity, Withheld};
use crate::mcp::ProjectMcpFile;
use crate::merge::{self, LayerView, Merger, Source};
use crate::schema::{self, Effect, EnvText, Lookup, Meta, Setting, Settings};
use crate::user_pin::{UserGate, UserPin, UserPinState};
use crate::validate::{self, Checked};
use cineris_base::admin_file::{self, Verdict};

/// A configuration file larger than this is refused. A real one is a few
/// kilobytes.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// Whether the user has trusted the project
/// (`docs/architecture/06-permissions-and-sandbox.md`, "Project trust").
/// The answer is the caller's: this crate does not keep the trust store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectTrust {
    /// Not trusted: project settings that can run code or widen access are
    /// held back.
    Untrusted,
    /// Trusted: they apply.
    Trusted,
}

/// One setting given on the command line.
///
/// Its `Debug` form shows the key and the flag, and not the value: a value
/// typed on the command line may be a provider's header, with a key in it.
#[derive(Clone, PartialEq, Eq)]
pub struct Override {
    /// The key, as written: `model.main`.
    pub key: String,
    /// The value, as written. It is read as TOML when the key takes that,
    /// and as plain text otherwise, so `-c model.main=big-model` needs no
    /// quotes.
    pub value: String,
    /// The dedicated flag this came from, such as `--model`. `None` for
    /// `-c key=value`.
    pub flag: Option<String>,
}

impl fmt::Debug for Override {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Override")
            .field("key", &self.key)
            .field("value", &cineris_base::secret::REDACTED)
            .field("flag", &self.flag)
            .finish()
    }
}

impl Override {
    /// Reads `key=value`, the argument of `-c`.
    ///
    /// # Errors
    ///
    /// When there is no `=` or nothing before it. The message does not
    /// repeat the argument: one with no `=` may be a key pasted in the
    /// wrong place.
    pub fn parse(argument: &str) -> Result<Self, String> {
        match argument.split_once('=') {
            Some((key, value)) if !key.trim().is_empty() => Ok(Self {
                key: key.trim().to_owned(),
                value: value.trim().to_owned(),
                flag: None,
            }),
            _ => Err(
                "a `-c` setting is not `key=value`: write it so, for example \
                      `model.main=some-model`"
                    .to_owned(),
            ),
        }
    }
}

/// Everything [`load`] works from. Nothing else is consulted: not the
/// process's environment, and not its working directory.
#[derive(Debug, Clone)]
pub struct LoadOptions {
    /// The environment.
    pub env: Env,
    /// Where the files are. [`LoadOptions::new`] works it out from the
    /// environment. A test points the managed file, which has a fixed place
    /// on Linux, somewhere of its own, where it is read without the check
    /// that it is an administrator's ([`Dirs::check_managed_config`]).
    pub dirs: Dirs,
    /// The workspace root, for the two project layers. `None` loads none,
    /// and a selected profile no other layer defines is then not an error:
    /// a project's file may define it, and a load with the workspace says.
    pub workspace: Option<PathBuf>,
    /// Whether the project is trusted.
    pub trust: ProjectTrust,
    /// The profile chosen with `--profile`. It wins over the `profile` key.
    pub profile: Option<String>,
    /// Settings given on the command line, applied in order.
    pub overrides: Vec<Override>,
    /// Whether an unknown key is an error: `--strict-config`, and
    /// `cineris config check`.
    pub strict: bool,
    /// How the user's own file is judged: against the verified pin, against
    /// the defaults where there is none, or as it is
    /// (`docs/architecture/08-configuration.md`, "What your own file may
    /// do"). The caller's answer, as `trust` is: this crate does not read
    /// the signed store. Every caller states it ([`LoadOptions::new`]): a
    /// session's is the store verified with the person's key, and
    /// [`UserPinState::FileAsIs`] is the product's only where the owner
    /// chose it, a headless run with no terminal.
    pub user_pin: UserPinState,
}

impl LoadOptions {
    /// Options with no workspace, no profile and no overrides, the user's
    /// own file judged as `user_pin` says.
    #[must_use]
    pub fn new(env: Env, user_pin: UserPinState) -> Self {
        Self {
            dirs: Dirs::from_env(&env),
            env,
            workspace: None,
            trust: ProjectTrust::Untrusted,
            profile: None,
            overrides: Vec::new(),
            strict: false,
            user_pin,
        }
    }

    /// The files a load reads, lowest layer first, whether or not they
    /// exist. A file that does not exist is still worth watching: creating
    /// it is a change.
    #[must_use]
    pub fn files(&self) -> Vec<(LayerKind, PathBuf)> {
        let project = self.workspace.as_deref().map(ProjectFiles::at);
        [
            (LayerKind::Managed, self.dirs.managed_config.clone()),
            (LayerKind::User, self.dirs.user_config.clone()),
            (
                LayerKind::Project,
                project.as_ref().map(|files| files.config.clone()),
            ),
            (
                LayerKind::ProjectLocal,
                project.map(|files| files.local_config),
            ),
        ]
        .into_iter()
        .filter_map(|(layer, file)| Some((layer, file?)))
        .collect()
    }

    /// The project's `.mcp.json` (since step 30), as named and where it is
    /// really read from, when there is a workspace: refused when a link
    /// leads it out of the workspace ([`Location::within`]).
    pub(crate) fn mcp_json_location(
        &self,
        locator: Option<&ProjectLocator>,
    ) -> Option<(PathBuf, Location)> {
        let file = ProjectFiles::at(self.workspace.as_deref()?).mcp_json;
        let location = match locator {
            Some(locator) => Location::within(locator, &file),
            None => Location::At(file.clone()),
        };
        Some((file, location))
    }

    /// The means to find the project's files, when there is a workspace.
    pub(crate) fn project_locator(&self) -> Option<ProjectLocator> {
        self.workspace.as_deref().map(ProjectLocator::new)
    }

    /// [`files`](Self::files), each with where it is really read from: a
    /// project's file found through `locator`, so that no link in the
    /// project leads anywhere unchecked (`docs/security.md`, section 7),
    /// and every other file where it is named.
    pub(crate) fn locations(
        &self,
        locator: Option<&ProjectLocator>,
    ) -> Vec<(LayerKind, PathBuf, Location)> {
        self.files()
            .into_iter()
            .map(|(kind, file)| {
                let location = match locator {
                    Some(locator) if kind.is_project() => Location::of(locator, &file),
                    _ => Location::At(file.clone()),
                };
                (kind, file, location)
            })
            .collect()
    }
}

/// Where a file layer is really read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Location {
    /// This path, with no unchecked link on the way.
    At(PathBuf),
    /// Nowhere: the way to a project's file is refused, and why. Nothing
    /// was opened.
    Refused(String),
}

impl Location {
    /// Where a project's file named `file` is.
    pub(crate) fn of(locator: &ProjectLocator, file: &Path) -> Self {
        match locator.locate(file) {
            Ok(Some(found)) => Self::At(found),
            // No workspace directory: opening the name finds nothing.
            Ok(None) => Self::At(file.to_path_buf()),
            Err(why) => Self::Refused(why),
        }
    }

    /// Where a project's file named `file` is, refused when a link leads
    /// it out of the workspace: the project's `.mcp.json` (since the review
    /// 30 fixes, as design note 3.1 of step 30 says), whose servers are
    /// proposed as the project's. A link to a file inside the workspace is
    /// followed: that file is the project's too.
    pub(crate) fn within(locator: &ProjectLocator, file: &Path) -> Self {
        match locator.locate_within(file) {
            Ok(Some(found)) => Self::At(found),
            Ok(None) => Self::At(file.to_path_buf()),
            Err(why) => Self::Refused(why),
        }
    }
}

/// A project's `.mcp.json` as it was read (since step 30): its servers, or
/// why it is not read. Its `Debug` form names the file alone: an entry's
/// `env` may hold a literal.
#[derive(Clone, PartialEq)]
pub(crate) struct McpJsonRead {
    pub(crate) file: PathBuf,
    pub(crate) servers: Result<Vec<(String, toml::Table, Option<String>)>, String>,
}

impl fmt::Debug for McpJsonRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpJsonRead")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

/// Reads the project's `.mcp.json` named `file`, at `location`: `None` when
/// there is none. A file that cannot be reached safely, read or understood
/// is read as why, and none of its servers is started; the rest of the
/// configuration loads.
fn read_mcp_json(file: PathBuf, location: &Location) -> Option<McpJsonRead> {
    let servers = match location {
        Location::Refused(why) => Err(format!("it is not opened: {why}")),
        Location::At(path) => match std::fs::File::open(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => Err(format!("it could not be read: {error}")),
            Ok(opened) => {
                let mut bytes = Vec::new();
                match opened.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes) {
                    Err(error) => Err(format!("it could not be read: {error}")),
                    Ok(_) if bytes.len() as u64 > MAX_FILE_BYTES => {
                        Err(format!("it is larger than {} KiB", MAX_FILE_BYTES / 1024))
                    }
                    Ok(_) => String::from_utf8(bytes)
                        .map_err(|_| "it is not UTF-8 text".to_owned())
                        .and_then(|text| crate::mcp_json::servers_of(&text)),
                }
            }
        },
    };
    Some(McpJsonRead { file, servers })
}

/// Why configuration could not be loaded: every error found, with the
/// warnings found on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFailure {
    /// Everything that was noticed. At least one is an error.
    pub diagnostics: Vec<Diagnostic>,
}

impl LoadFailure {
    /// The errors alone.
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
    }

    /// Every diagnostic, a line each, as `cineris config check` prints them.
    #[must_use]
    pub fn render(&self, env: &Env) -> String {
        self.diagnostics
            .iter()
            .map(|diagnostic| diagnostic.render(env))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl fmt::Display for LoadFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.errors().count();
        match self.errors().next() {
            Some(first) if count == 1 => {
                write!(f, "the configuration has an error: {}", first.message)
            }
            Some(first) => write!(
                f,
                "the configuration has {count} errors, the first: {}",
                first.message
            ),
            None => f.write_str("the configuration could not be loaded"),
        }
    }
}

impl std::error::Error for LoadFailure {}

impl cineris_base::Classified for LoadFailure {
    fn kind(&self) -> cineris_base::ErrorKind {
        cineris_base::ErrorKind::Config
    }
}

/// A permission rule and where it was written. Managed rules cannot be
/// weakened by user rules, nor user rules by project rules, and the layer
/// is what tells them apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedRule {
    /// The rule.
    pub rule: Rule,
    /// Where it was written.
    pub origin: Origin,
}

/// A change between two loaded configurations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The key whose effective value changed.
    pub key: KeyPath,
    /// When the change takes effect.
    pub effect: Effect,
}

/// One of a project's hooks, read apart from the user's (since step 28): a
/// `[hooks.<name>]` table of the project's own files, the shared one's keys
/// under the local one's. It is never merged with a hook of the user's, and
/// it runs only once the project is trusted and the entry, as it is now, is
/// approved.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectHook {
    /// Its name.
    pub name: String,
    /// The entry.
    pub settings: schema::HookSettings,
    /// Where its table is: the file that defines it first, and the line.
    pub origin: Origin,
}

/// A loaded configuration: the settings, where each came from, and what was
/// noticed while loading.
///
/// **Its untyped views never show a literal that may be a secret.**
/// [`value`](Self::value), [`effective`](Self::effective),
/// [`show`](Self::show), [`show_layer`](Self::show_layer) and `Debug` show a
/// provider's literal header as `[redacted]`. The typed `settings` hold it
/// as a `Secret`, which is the way to it.
#[derive(Clone, PartialEq)]
pub struct Loaded {
    /// The settings in effect, defaults included.
    pub settings: Settings,
    /// Warnings and notes. There are no errors: with an error there is no
    /// `Loaded`.
    pub diagnostics: Vec<Diagnostic>,
    /// Project settings held back until the user trusts the project.
    pub withheld: Vec<Withheld>,
    /// The profile that was applied.
    pub profile: Option<String>,
    /// The profiles the project's own files define, by name, in order:
    /// what trusting a project pins the rules of, whichever is selected
    /// (since step 23).
    pub project_profiles: Vec<String>,
    /// The profiles every other layer defines (the user's file, the managed
    /// one), by name, in order: what may be chosen for a session whatever
    /// the project's trust (since step 24).
    pub profiles: Vec<String>,
    /// Each profile's table as each layer defines it, lowest layer first:
    /// what [`profile_tables`](Self::profile_tables) gives. Never shown: a
    /// provider's header may be in one.
    profile_tables: Vec<(String, LayerKind, toml::Table)>,
    /// The directories the environment gives.
    pub dirs: Dirs,
    /// The files that were looked for, lowest layer first, and whether each
    /// was there.
    pub files: Vec<(LayerKind, PathBuf, bool)>,
    /// The project's hooks, by name, read apart from the user's, which are
    /// in `settings.hooks` (since step 28). Whether the project is trusted
    /// does not change them: trust and each entry's approval decide whether
    /// one runs. One whose name the managed file locks is left out.
    pub project_hooks: Vec<ProjectHook>,
    /// The names of the project's hooks left out because the managed file
    /// locks them (`hooks`, or `hooks.<name>`): the administrator's word,
    /// so that an approved one left out so is not taken for one the
    /// project's file took out (since the review of step 28's fixes).
    pub project_hooks_locked: Vec<String>,
    /// The project's MCP servers, by name, read apart from the user's,
    /// which are in `settings.mcp.servers` (since step 30), as its hooks
    /// are. Whether the project is trusted does not change them: trust and
    /// each entry's approval decide whether one runs. One whose name the
    /// managed file locks is left out.
    pub project_mcp_servers: Vec<crate::mcp::ProjectMcpServer>,
    /// The project's `.mcp.json` as it was read with the layers, for a
    /// merge again without reading it (since step 30).
    pub(crate) mcp_json: Option<std::sync::Arc<McpJsonRead>>,
    /// The user's file's pinned part as it stands now: what a yes would
    /// sign (`crate::user_pin`). Empty when there is no user's file.
    pub user_pin: UserPin,
    /// The user's hooks that decide (`tool.before` or `prompt.submit`, not
    /// `observe`) and that the pin lacks: not in `settings.hooks`, and what
    /// each gates waits for the person (since the signed approvals step).
    /// Empty when the file is taken as it is.
    pub user_gates_waiting: Vec<UserGate>,
    values: toml::Table,
    origins: BTreeMap<KeyPath, Origin>,
    entry_origins: BTreeMap<KeyPath, Vec<Origin>>,
    layers: BTreeMap<LayerKind, LayerView>,
    locks: Vec<KeyPath>,
}

impl fmt::Debug for Loaded {
    /// The settings and what was noticed, and the merged values with every
    /// literal that may be a secret redacted. The layers as read are left
    /// out, so that a field added later is not printed by accident.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loaded")
            .field("settings", &self.settings)
            .field("diagnostics", &self.diagnostics)
            .field("withheld", &self.withheld)
            .field("profile", &self.profile)
            .field("dirs", &self.dirs)
            .field("files", &self.files)
            .field("project_hooks", &self.project_hooks)
            .field("project_hooks_locked", &self.project_hooks_locked)
            .field("project_mcp_servers", &self.project_mcp_servers)
            .field("user_pin", &self.user_pin)
            .field("user_gates_waiting", &self.user_gates_waiting)
            .field(
                "values",
                &schema::redact(&KeyPath::root(), &Value::Table(self.values.clone())),
            )
            .field("locks", &self.locks)
            .finish_non_exhaustive()
    }
}

/// One file layer, read and parsed.
#[derive(Clone)]
pub(crate) struct FileLayer {
    pub(crate) kind: LayerKind,
    file: PathBuf,
    document: Document,
    /// What checking the file noticed: warnings, never errors, since a
    /// file with an error is not a layer. Kept so that a merge of the
    /// layers again, without reading them, says the same.
    pub(crate) notes: Vec<Diagnostic>,
}

impl fmt::Debug for FileLayer {
    /// The layer and its file. Not what the file says: a provider's header
    /// in it may hold a key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileLayer")
            .field("kind", &self.kind)
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

/// Loads configuration.
///
/// # Errors
///
/// A [`LoadFailure`] when any layer has an error: a file that cannot be
/// read or parsed, a value of the wrong type or out of range, an unknown
/// key in an enforced table, a newer `config_version`, a profile that does
/// not exist (when there is a workspace), or a command-line setting that is
/// not one.
pub fn load(options: &LoadOptions) -> Result<Loaded, LoadFailure> {
    load_layers(options).map(|(loaded, _)| loaded)
}

/// [`load`], with the file layers the result was made from, so that a live
/// configuration can merge them again without reading the files.
pub(crate) fn load_layers(options: &LoadOptions) -> Result<(Loaded, Vec<FileLayer>), LoadFailure> {
    let mut diagnostics = Vec::new();
    let mut files = Vec::new();
    let mut layers = Vec::new();

    let locator = options.project_locator();
    for (kind, file, location) in options.locations(locator.as_ref()) {
        let before = diagnostics.len();
        let administrators_only =
            kind == LayerKind::Managed && options.dirs.managed_config_is_checked();
        let document = read_layer(
            kind,
            &file,
            &location,
            options.strict,
            administrators_only,
            &mut diagnostics,
        );
        files.push((kind, file.clone(), document.is_some()));
        if let Some(Some(document)) = document {
            layers.push(FileLayer {
                kind,
                file,
                document,
                notes: diagnostics[before..].to_vec(),
            });
        }
    }
    let mcp_json = options
        .mcp_json_location(locator.as_ref())
        .and_then(|(file, location)| read_mcp_json(file, &location))
        .map(std::sync::Arc::new);
    let loaded = merge_layers(options, &layers, files, diagnostics, mcp_json)?;
    Ok((loaded, layers))
}

/// Merges file layers that were read already, then the profile, the
/// environment and the command line. `diagnostics` holds what reading the
/// files found: with an error among them the merge still runs, so that one
/// load reports everything, and then fails.
pub(crate) fn merge_layers(
    options: &LoadOptions,
    layers: &[FileLayer],
    files: Vec<(LayerKind, PathBuf, bool)>,
    mut diagnostics: Vec<Diagnostic>,
    mcp_json: Option<std::sync::Arc<McpJsonRead>>,
) -> Result<Loaded, LoadFailure> {
    let failed = |diagnostics: &[Diagnostic]| {
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
    };

    let locks = read_locks(layers, &mut diagnostics);
    let mut merger = Merger::new(
        options.trust == ProjectTrust::Trusted,
        locks,
        options.user_pin.clone(),
    );
    // With a verified pin and no user's file, the file is judged as empty:
    // what the pin holds stays in force, as it does for a file that
    // dropped it.
    let no_file = Document::default();
    let user_file = options.dirs.user_config.clone().unwrap_or_default();
    let missing_user =
        merger.pin_has_file() && !layers.iter().any(|layer| layer.kind == LayerKind::User);
    let mut user_done = !missing_user;
    for layer in layers {
        if !user_done && layer.kind > LayerKind::User {
            user_done = true;
            merger.apply(&user_source(&user_file, &no_file), &no_file.table);
        }
        merger.apply(
            &Source {
                layer: layer.kind,
                authority: layer.kind,
                file: Some((&layer.file, &layer.document)),
                prefix: KeyPath::root(),
                detail: None,
            },
            &layer.document.table,
        );
    }
    if !user_done {
        merger.apply(&user_source(&user_file, &no_file), &no_file.table);
    }

    let profile = apply_profile(options, layers, &mut merger, &mut diagnostics);
    let user_pin = layers
        .iter()
        .find(|layer| layer.kind == LayerKind::User)
        .map(|layer| UserPin::of(&layer.document.table))
        .unwrap_or_default();
    let mut project_profiles: Vec<String> = layers
        .iter()
        .filter(|layer| matches!(layer.kind, LayerKind::Project | LayerKind::ProjectLocal))
        .filter_map(|layer| layer.document.table.get("profiles")?.as_table())
        .flat_map(|profiles| profiles.keys().cloned())
        .collect();
    project_profiles.sort_unstable();
    project_profiles.dedup();
    let mut profiles: Vec<String> = layers
        .iter()
        .filter(|layer| !matches!(layer.kind, LayerKind::Project | LayerKind::ProjectLocal))
        .filter_map(|layer| layer.document.table.get("profiles")?.as_table())
        .flat_map(|profiles| profiles.keys().cloned())
        .collect();
    profiles.sort_unstable();
    profiles.dedup();
    // Every profile's table as each layer defines it, for a judge of what
    // one would set (a custom command's, since step 28).
    let profile_tables: Vec<(String, LayerKind, toml::Table)> = layers
        .iter()
        .filter_map(|layer| {
            Some((
                layer.kind,
                layer.document.table.get("profiles")?.as_table()?,
            ))
        })
        .flat_map(|(kind, profiles)| {
            profiles.iter().filter_map(move |(name, table)| {
                Some((name.clone(), kind, table.as_table()?.clone()))
            })
        })
        .collect();
    apply_environment(options, &mut merger, &mut diagnostics);
    for given in &options.overrides {
        apply_override(given, &mut merger, &mut diagnostics);
    }
    let (project_hooks, project_hooks_locked) = project_hooks(layers, &merger, &mut diagnostics);

    diagnostics.append(&mut merger.diagnostics);
    if failed(&diagnostics) {
        return Err(LoadFailure { diagnostics });
    }
    let mut settings = match Settings::read(&Value::Table(merger.values.clone())) {
        Ok(settings) => settings,
        Err(message) => {
            // Every layer was checked against the same schema, so this is
            // a fault in the checking, not in the user's file. It is still
            // reported, and nothing half-read is returned.
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                layer: None,
                file: None,
                line: None,
                key: None,
                message: format!("the merged configuration could not be read: {message}"),
            });
            return Err(LoadFailure { diagnostics });
        }
    };
    let project_mcp_servers = mcp_servers(
        layers,
        &merger,
        &mut settings,
        profile.as_deref(),
        mcp_json.as_deref(),
        &mut diagnostics,
    );
    Ok(Loaded {
        settings,
        diagnostics,
        withheld: merger.withheld,
        profile,
        project_profiles,
        profiles,
        profile_tables,
        dirs: options.dirs.clone(),
        files,
        project_hooks,
        project_hooks_locked,
        project_mcp_servers,
        mcp_json,
        user_pin,
        user_gates_waiting: merger.user_gates,
        values: merger.values,
        origins: merger.origins,
        entry_origins: merger.entry_origins,
        layers: merger.layers,
        locks: merger.locks,
    })
}

/// The source of the user's file where there is none, judged against the
/// pin as an empty file.
fn user_source<'a>(file: &'a Path, document: &'a Document) -> Source<'a> {
    Source {
        layer: LayerKind::User,
        authority: LayerKind::User,
        file: Some((file, document)),
        prefix: KeyPath::root(),
        detail: None,
    }
}

/// The project's hooks, read apart from every other layer (since step 28):
/// each `[hooks.<name>]` of the project's shared file, then of its local
/// one, a key of the local one's over the shared one's, in name order.
/// Each layer was checked already, so each entry reads; one that does not
/// is an error, as a merged configuration that does not read is. A hook
/// whose name the managed file locks, or every hook where it locks
/// `hooks`, is left out, with a note: a lock holds against a project's
/// hook as against any value of a layer above the managed file. Also the
/// names left out so, once each.
fn project_hooks(
    layers: &[FileLayer],
    merger: &Merger,
    diagnostics: &mut Vec<Diagnostic>,
) -> (Vec<ProjectHook>, Vec<String>) {
    let mut entries: BTreeMap<String, (toml::Table, Origin)> = BTreeMap::new();
    let mut locked: Vec<String> = Vec::new();
    for layer in layers.iter().filter(|layer| layer.kind.is_project()) {
        let Some(Value::Table(hooks)) = layer.document.table.get("hooks") else {
            continue;
        };
        for (name, entry) in hooks {
            let Value::Table(entry) = entry else {
                continue;
            };
            let key = KeyPath::new(["hooks", name.as_str()]);
            let origin = Origin {
                layer: layer.kind,
                defined_in: None,
                file: Some(layer.file.clone()),
                line: layer.document.line_of(&key),
                detail: None,
            };
            if merger.is_locked(&key) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Note,
                    layer: Some(layer.kind),
                    file: origin.file.clone(),
                    line: origin.line,
                    key: Some(key),
                    message: "locked by the managed configuration; this hook is not used"
                        .to_owned(),
                });
                if !locked.contains(name) {
                    locked.push(name.clone());
                }
                continue;
            }
            let (merged, _) = entries
                .entry(name.clone())
                .or_insert_with(|| (toml::Table::new(), origin));
            for (field, value) in entry {
                merged.insert(field.clone(), value.clone());
            }
        }
    }
    let mut hooks = Vec::with_capacity(entries.len());
    for (name, (entry, origin)) in entries {
        match schema::HookSettings::read(&Value::Table(entry)) {
            Ok(settings) => hooks.push(ProjectHook {
                name,
                settings,
                origin,
            }),
            Err(message) => diagnostics.push(Diagnostic {
                severity: Severity::Error,
                layer: Some(origin.layer),
                file: origin.file.clone(),
                line: origin.line,
                key: Some(KeyPath::new(["hooks", name.as_str()])),
                message: format!("the project's hook could not be read: {message}"),
            }),
        }
    }
    (hooks, locked)
}

/// The MCP servers of the configuration (since step 30, `crate::mcp`):
/// each of the user's, merged, with a warning naming one that is not
/// started as it is ([`refuse_unread`] and `crate::mcp::server_problem`);
/// and the project's, read apart from every other layer, as its hooks are
/// ([`project_hooks`]), each judged as a project's. A project's server
/// whose name the managed file locks, or every one where it locks `mcp`
/// or `mcp.servers`, is left out, with a note.
fn mcp_servers(
    layers: &[FileLayer],
    merger: &Merger,
    settings: &mut Settings,
    profile: Option<&str>,
    mcp_json: Option<&McpJsonRead>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<crate::mcp::ProjectMcpServer> {
    refuse_unread(settings, diagnostics, profile);
    let keys = crate::mcp::provider_keys(settings);
    let env_remove = &settings.shell.env_remove;
    let refused = |why: &str| format!("{}: {why}", crate::mcp::SERVER_NOT_STARTED);
    for (name, entry) in &settings.mcp.servers.entries {
        let Some(why) = crate::mcp::server_problem(name, entry, false, &keys, env_remove) else {
            continue;
        };
        let key = KeyPath::new(["mcp", "servers", name.as_str()]);
        let origin = merger
            .origins
            .iter()
            .find(|(set, _)| set.is_at_or_under(&key))
            .map(|(_, origin)| origin.clone());
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            layer: origin.as_ref().map(|origin| origin.layer),
            file: origin.as_ref().and_then(|origin| origin.file.clone()),
            line: origin.as_ref().and_then(|origin| origin.line),
            key: Some(key),
            message: refused(&why),
        });
    }
    // What the user's own servers take from the environment: a project's
    // header never takes one of them (the full review of step 30's first
    // part). Belt and braces: a project's header takes only a
    // `CINERIS_MCP_` variable, and a user's server that takes one is refused
    // already, as a variable of the harness's own (`withheld_source`), so
    // this guards no server that can start. It is kept so that the
    // namespace's rule is not the only guard, should it ever be loosened.
    let taken: Vec<(String, String)> = settings
        .mcp
        .servers
        .entries
        .iter()
        .flat_map(|(name, entry)| {
            crate::mcp::sources(entry)
                .into_iter()
                .map(move |variable| (variable, name.clone()))
        })
        .collect();

    let mut entries: BTreeMap<String, (toml::Table, Origin, ProjectMcpFile)> = BTreeMap::new();
    for layer in layers.iter().filter(|layer| layer.kind.is_project()) {
        let Some(Value::Table(servers)) = layer
            .document
            .table
            .get("mcp")
            .and_then(|mcp| mcp.get("servers"))
        else {
            continue;
        };
        for (name, entry) in servers {
            let key = KeyPath::new(["mcp", "servers", name.as_str()]);
            let origin = Origin {
                layer: layer.kind,
                defined_in: None,
                file: Some(layer.file.clone()),
                line: layer.document.line_of(&key),
                detail: None,
            };
            if merger.is_locked(&key) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Note,
                    layer: Some(layer.kind),
                    file: origin.file.clone(),
                    line: origin.line,
                    key: Some(key),
                    message: "locked by the managed configuration; this MCP server is not used"
                        .to_owned(),
                });
                continue;
            }
            let (merged, _, _) = entries
                .entry(name.clone())
                .or_insert_with(|| (toml::Table::new(), origin, ProjectMcpFile::Config));
            // An entry that is not a table is a problem of its own, which
            // the check said already.
            if let Value::Table(entry) = entry {
                for (field, value) in entry {
                    merged.insert(field.clone(), value.clone());
                }
            }
        }
    }
    // The project's `.mcp.json`, while `compat.mcp` is on: each server
    // whose name `.cineris/config.toml` does not have, which wins, the
    // other named in a note.
    let mut json_problems: BTreeMap<String, String> = BTreeMap::new();
    if let Some(read) = mcp_json.filter(|_| settings.compat.mcp) {
        let origin = Origin {
            layer: LayerKind::Project,
            defined_in: None,
            file: Some(read.file.clone()),
            line: None,
            detail: None,
        };
        let note = |severity: Severity, message: String| Diagnostic {
            severity,
            layer: Some(LayerKind::Project),
            file: Some(read.file.clone()),
            line: None,
            key: None,
            message,
        };
        match &read.servers {
            Err(why) => diagnostics.push(note(
                Severity::Warning,
                format!("is not read, and none of its MCP servers is started: {why}"),
            )),
            Ok(servers) => {
                for (name, table, problem) in servers {
                    let key = KeyPath::new(["mcp", "servers", name.as_str()]);
                    if entries.contains_key(name) {
                        diagnostics.push(note(
                            Severity::Note,
                            format!(
                                "its MCP server `{}` is not used: `.cineris/config.toml` has a \
                                 server of that name, which is",
                                cineris_base::in_code(name)
                            ),
                        ));
                        continue;
                    }
                    if merger.is_locked(&key) {
                        continue;
                    }
                    if let Some(problem) = problem {
                        json_problems.insert(name.clone(), problem.clone());
                    }
                    entries.insert(
                        name.clone(),
                        (table.clone(), origin.clone(), ProjectMcpFile::McpJson),
                    );
                }
            }
        }
    }
    // What the check could not read of a project's entries.
    let unread = |name: &str| {
        diagnostics.iter().find_map(|diagnostic| {
            let key = diagnostic.key.as_ref()?;
            let project = diagnostic.layer.is_some_and(LayerKind::is_project);
            (project
                && key.parts().first().is_some_and(|first| first == "mcp")
                && crate::mcp::server_of(key) == Some(name)
                && diagnostic.message.ends_with(crate::mcp::SERVER_NOT_STARTED))
            .then(|| diagnostic.message.clone())
        })
    };
    let mut servers = Vec::with_capacity(entries.len());
    let mut said = Vec::new();
    for (name, (entry, origin, file)) in entries {
        let read = schema::McpServerSettings::read(&Value::Table(entry.clone()));
        let unread = unread(&name).or_else(|| json_problems.get(&name).cloned());
        let (settings, problem) = match (unread, read) {
            (Some(why), read) => (read.unwrap_or_default(), Some(why)),
            (None, Err(why)) => (schema::McpServerSettings::default(), Some(why)),
            (None, Ok(settings)) => {
                let problem =
                    crate::mcp::server_problem(&name, &settings, true, &keys, env_remove).or_else(
                        || {
                            settings.headers.0.iter().find_map(|(header, value)| {
                                let EnvText::Env(variable) = value else {
                                    return None;
                                };
                                let upper = variable.to_ascii_uppercase();
                                taken.iter().find(|(own, _)| *own == upper).map(|(_, server)| {
                                format!(
                                    "its header `{}` would take `{}`, which your own server \
                                     `{}` takes",
                                    cineris_base::in_code(header),
                                    cineris_base::in_code(variable),
                                    cineris_base::in_code(server)
                                )
                            })
                            })
                        },
                    );
                if let Some(why) = &problem {
                    said.push(Diagnostic {
                        severity: Severity::Warning,
                        layer: Some(origin.layer),
                        file: origin.file.clone(),
                        line: origin.line,
                        key: Some(KeyPath::new(["mcp", "servers", name.as_str()])),
                        message: refused(why),
                    });
                }
                (settings, problem)
            }
        };
        servers.push(crate::mcp::ProjectMcpServer::new(
            name, settings, origin, problem, entry, file,
        ));
    }
    // Two of the project's servers, from either file, whose headers derive
    // one variable: each is refused, as a header written as text is (the
    // review of step 30's finding 8).
    let shared = crate::mcp::shared_header_variables(servers.iter().map(|server| {
        (
            server.name.as_str(),
            server
                .settings
                .headers
                .0
                .keys()
                .map(String::as_str)
                .collect(),
        )
    }));
    for (server, why) in servers.iter_mut().zip(shared) {
        let Some(why) = why.filter(|_| server.problem.is_none()) else {
            continue;
        };
        said.push(Diagnostic {
            severity: Severity::Warning,
            layer: Some(server.origin.layer),
            file: server.origin.file.clone(),
            line: server.origin.line,
            key: Some(KeyPath::new(["mcp", "servers", server.name.as_str()])),
            message: refused(&why),
        });
        server.problem = Some(why);
    }
    diagnostics.append(&mut said);
    servers
}

/// Takes out of the user's servers each that a key of its entry refuses: a
/// key the configuration's check did not know or could not read, which it
/// said as a warning naming the server (`crate::mcp::SERVER_NOT_STARTED`),
/// in a layer of the user's at its top level, or in the profile applied.
/// What `Settings` read of the merged values cannot tell: a key it does not
/// know is not in them at all.
pub(crate) fn refuse_unread(
    settings: &mut Settings,
    diagnostics: &[Diagnostic],
    profile: Option<&str>,
) {
    for diagnostic in diagnostics {
        let (Some(key), Some(layer)) = (&diagnostic.key, diagnostic.layer) else {
            continue;
        };
        if layer.is_project() || !diagnostic.message.ends_with(crate::mcp::SERVER_NOT_STARTED) {
            continue;
        }
        let parts = key.parts();
        let applied = match parts {
            [first, name, ..] if first == "profiles" => profile == Some(name.as_str()),
            _ => true,
        };
        let Some(server) = crate::mcp::server_of(key).filter(|_| applied) else {
            continue;
        };
        let servers = &mut settings.mcp.servers;
        servers.entries.remove(server);
        servers
            .refused
            .entry(server.to_owned())
            .or_insert_with(|| diagnostic.message.clone());
    }
}

/// Reads, parses and checks one file, named `file` and read from
/// `location`. `None`: the file is not there. `Some(None)`: it is there and
/// is not a layer: it has an error, or, with `administrators_only`, the
/// user could change it (`cineris_base::admin_file`); either was reported.
fn read_layer(
    kind: LayerKind,
    file: &Path,
    location: &Location,
    strict: bool,
    administrators_only: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Option<Document>> {
    // The managed file outranks the user's, so one the user could change
    // is not used: the load says so and goes on without it. Stopping would
    // let the model's code stop every later run by writing one.
    if administrators_only && let Location::At(path) = location {
        let refused = |severity, message| Diagnostic {
            severity,
            layer: Some(kind),
            file: Some(file.to_path_buf()),
            line: None,
            key: None,
            message,
        };
        match admin_file::check(path) {
            Verdict::Missing => return None,
            Verdict::Administrators => {}
            Verdict::NotAdministrators(why) => {
                diagnostics.push(refused(
                    Severity::Warning,
                    format!(
                        "is not used: {why}. A managed file must be one only an administrator \
                         can change"
                    ),
                ));
                return Some(None);
            }
            Verdict::Unreadable(error) => {
                diagnostics.push(refused(
                    Severity::Error,
                    format!("could not be read: {error}"),
                ));
                return Some(None);
            }
        }
    }
    let mut report = |line: Option<u32>, message: String| {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            layer: Some(kind),
            file: Some(file.to_path_buf()),
            line,
            key: None,
            message,
        });
    };
    let opened = match location {
        Location::At(path) => path,
        // A file that cannot be reached safely is an error, not a layer to
        // skip: what it would say is not known.
        Location::Refused(why) => {
            report(None, format!("is not opened: {why}"));
            return Some(None);
        }
    };
    let mut bytes = Vec::new();
    match std::fs::File::open(opened) {
        Ok(opened) => {
            // One more byte than the limit, to tell "at the limit" from
            // "over it" without reading a huge file.
            if let Err(error) = opened.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes) {
                report(None, format!("could not be read: {error}"));
                return Some(None);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        // A file that is there and cannot be read is an error, not a layer
        // to skip: skipping a managed file would drop its locks.
        Err(error) => {
            report(None, format!("could not be read: {error}"));
            return Some(None);
        }
    }
    if bytes.len() as u64 > MAX_FILE_BYTES {
        report(
            None,
            format!(
                "is larger than {} KiB, which no configuration file is",
                MAX_FILE_BYTES / 1024
            ),
        );
        return Some(None);
    }
    let Ok(text) = String::from_utf8(bytes) else {
        report(None, "is not UTF-8 text".to_owned());
        return Some(None);
    };
    let document = match document::parse(&text) {
        Ok(document) => document,
        Err(failure) => {
            report(
                failure.line,
                format!("is not valid TOML: {}", failure.message),
            );
            return Some(None);
        }
    };
    let usable = validate::validate(
        &Checked {
            layer: kind,
            file: Some(file),
            document: &document,
            strict,
        },
        diagnostics,
    );
    Some(usable.then_some(document))
}

/// The keys the managed file locks.
fn read_locks(layers: &[FileLayer], diagnostics: &mut Vec<Diagnostic>) -> Vec<KeyPath> {
    let Some(managed) = layers.iter().find(|layer| layer.kind == LayerKind::Managed) else {
        return Vec::new();
    };
    let list = KeyPath::new(["managed", "locked"]);
    let Some(Value::Array(entries)) = merge::get(&managed.document.table, &list) else {
        return Vec::new();
    };
    let mut locks = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let mut warn = |message: String| {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                layer: Some(LayerKind::Managed),
                file: Some(managed.file.clone()),
                line: managed.document.entry_line(&list, index),
                key: Some(list.clone()),
                message,
            });
        };
        let Some(text) = entry.as_str() else {
            continue;
        };
        match KeyPath::parse(text) {
            Ok(key) => {
                if matches!(schema::lookup(&key), Lookup::Unknown { .. }) {
                    warn(format!(
                        "`{text}` names no key this version knows; the lock is kept"
                    ));
                }
                // An unknown key is still locked: a newer version may know
                // it, and a lock that is dropped is a restriction lost.
                locks.push(key);
            }
            Err(error) => warn(format!("{error}; this lock is ignored")),
        }
    }
    locks
}

/// Applies the selected profile from every file layer that defines it.
/// A profile no layer defines is an error, except in a load with no
/// workspace, which cannot see a project's profiles.
///
/// `--profile` chooses the profile over the `profile` key, unless the
/// managed file locks that key: a lock holds against the command line too,
/// so the managed file's choice stays, or no profile when it made none.
fn apply_profile(
    options: &LoadOptions,
    layers: &[FileLayer],
    merger: &mut Merger,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<String> {
    let profile_key = KeyPath::new(["profile"]);
    let flag = match &options.profile {
        Some(name) if merger.is_locked(&profile_key) => {
            diagnostics.push(Diagnostic {
                severity: Severity::Note,
                layer: Some(LayerKind::CommandLine),
                file: None,
                line: None,
                key: Some(profile_key.clone()),
                message: format!(
                    "locked by the managed configuration; `--profile {name}` is not used"
                ),
            });
            None
        }
        other => other.clone(),
    };
    let (name, from_flag) = match flag {
        Some(name) => (name, true),
        None => (
            merge::get(&merger.values, &profile_key)?
                .as_str()?
                .to_owned(),
            false,
        ),
    };
    if from_flag {
        merge::insert(
            &mut merger.values,
            &profile_key,
            Value::String(name.clone()),
        );
        merger.origins.insert(
            profile_key.clone(),
            Origin {
                layer: LayerKind::CommandLine,
                detail: Some("--profile".to_owned()),
                ..Origin::default_value()
            },
        );
    }
    let place = KeyPath::new(["profiles", name.as_str()]);
    let mut defined = false;
    // A profile the verified pin has and the user's file no longer
    // defines is judged as empty, so that what the pin holds of it stays
    // in force; it is still defined.
    let no_file = Document::default();
    let user_file = options.dirs.user_config.clone().unwrap_or_default();
    let user_defines = layers.iter().any(|layer| {
        layer.kind == LayerKind::User && merge::get(&layer.document.table, &place).is_some()
    });
    let mut pinned_only = merger.pin_has_profile(&name) && !user_defines;
    for layer in layers {
        if pinned_only && layer.kind > LayerKind::User {
            pinned_only = false;
            defined = true;
            merger.apply(
                &Source {
                    prefix: place.clone(),
                    layer: LayerKind::Profile,
                    detail: Some(name.clone()),
                    ..user_source(&user_file, &no_file)
                },
                &no_file.table,
            );
        }
        let Some(Value::Table(table)) = merge::get(&layer.document.table, &place) else {
            continue;
        };
        defined = true;
        merger.apply(
            &Source {
                layer: LayerKind::Profile,
                authority: layer.kind,
                file: Some((&layer.file, &layer.document)),
                prefix: place.clone(),
                detail: Some(name.clone()),
            },
            table,
        );
    }
    if pinned_only {
        defined = true;
        merger.apply(
            &Source {
                prefix: place.clone(),
                layer: LayerKind::Profile,
                detail: Some(name.clone()),
                ..user_source(&user_file, &no_file)
            },
            &no_file.table,
        );
    }
    // With no workspace the project's files are not read, and one of them
    // may define the profile: a session's load, which reads them, says
    // whether it exists (the review of step 23: a profile only the project
    // defines could never be selected).
    if !defined && options.workspace.is_some() {
        let mut known: Vec<&str> = layers
            .iter()
            .filter_map(|layer| layer.document.table.get("profiles")?.as_table())
            .flat_map(|profiles| profiles.keys().map(String::as_str))
            .collect();
        known.sort_unstable();
        known.dedup();
        let origin = merger.origins.get(&profile_key);
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            layer: origin.map(|origin| origin.layer),
            file: origin.and_then(|origin| origin.file.clone()),
            line: origin.and_then(|origin| origin.line),
            key: Some(profile_key),
            message: if known.is_empty() {
                format!("there is no profile named `{name}`: no profile is defined")
            } else {
                format!(
                    "there is no profile named `{name}`. The profiles are: {}",
                    known.join(", ")
                )
            },
        });
    }
    Some(name)
}

/// The environment layer: a short, fixed list of variables.
fn apply_environment(
    options: &LoadOptions,
    merger: &mut Merger,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut set = |variable: &str, key: &[&str], value: String| {
        let mut table = toml::Table::new();
        merge::insert(
            &mut table,
            &KeyPath::new(key.iter().copied()),
            Value::String(value),
        );
        merger.apply(
            &Source {
                layer: LayerKind::Environment,
                authority: LayerKind::Environment,
                file: None,
                prefix: KeyPath::root(),
                detail: Some(variable.to_owned()),
            },
            &table,
        );
    };
    if let Some(level) = options.env.get("CINERIS_LOG") {
        set("CINERIS_LOG", &["log", "level"], level.to_owned());
    }
    match (
        options.env.get("CINERIS_DATA_DIR"),
        options.env.absolute_path("CINERIS_DATA_DIR"),
    ) {
        (Some(_), Some(path)) => set(
            "CINERIS_DATA_DIR",
            &["session", "data_dir"],
            path.to_string_lossy().into_owned(),
        ),
        (Some(value), None) => diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            layer: Some(LayerKind::Environment),
            file: None,
            line: None,
            key: None,
            message: format!(
                "CINERIS_DATA_DIR is `{value}`, which is not an absolute path; it is ignored"
            ),
        }),
        (None, _) => {}
    }
}

/// Applies one command-line setting. A mistake here is always an error: a
/// flag the user typed and that did nothing would be worse than a refusal.
fn apply_override(given: &Override, merger: &mut Merger, diagnostics: &mut Vec<Diagnostic>) {
    let detail = given
        .flag
        .clone()
        .unwrap_or_else(|| format!("-c {}", given.key));
    let mut fail = |key: Option<KeyPath>, message: String| {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            layer: Some(LayerKind::CommandLine),
            file: None,
            line: None,
            key,
            message,
        });
    };
    let key = match KeyPath::parse(&given.key) {
        Ok(key) => key,
        Err(error) => return fail(None, error.to_string()),
    };
    if matches!(
        key.first(),
        Some("config_version" | "profile" | "profiles" | "managed")
    ) {
        return fail(
            Some(key),
            "this key describes a file and cannot be set on the command line. To choose a \
             profile, use `--profile`"
                .to_owned(),
        );
    }
    match schema::lookup(&key) {
        Lookup::Setting { .. } | Lookup::Reserved { .. } => {}
        Lookup::InsideSetting { child } => {
            return fail(
                Some(key),
                format!("`{}` is one setting and is set whole", child.name),
            );
        }
        Lookup::Table { .. } => {
            return fail(
                Some(key),
                "this is a table of settings; set one of its keys".to_owned(),
            );
        }
        Lookup::Unknown { siblings, .. } => {
            let suggestion = key
                .last()
                .and_then(|name| validate::nearest(name, &siblings))
                .map(|known| format!(" Did you mean `{known}`?"))
                .unwrap_or_default();
            return fail(Some(key), format!("unknown key.{suggestion}"));
        }
    }

    // The value as TOML when it reads as TOML and the key takes that, and
    // as plain text otherwise.
    let as_toml = format!("value = {}", given.value)
        .parse::<toml::Table>()
        .ok()
        .and_then(|mut table| table.remove("value"));
    let candidates = as_toml
        .into_iter()
        .chain([Value::String(given.value.clone())]);
    let mut first_errors: Option<Vec<Diagnostic>> = None;
    for candidate in candidates {
        let mut document = Document::default();
        merge::insert(&mut document.table, &key, candidate);
        let mut found = Vec::new();
        let usable = validate::validate(
            &Checked {
                layer: LayerKind::CommandLine,
                file: None,
                document: &document,
                strict: true,
            },
            &mut found,
        );
        if usable {
            merger.apply(
                &Source {
                    layer: LayerKind::CommandLine,
                    authority: LayerKind::CommandLine,
                    file: None,
                    prefix: KeyPath::root(),
                    detail: Some(detail),
                },
                &document.table,
            );
            return;
        }
        first_errors.get_or_insert(found);
    }
    diagnostics.extend(first_errors.unwrap_or_default());
}

impl Loaded {
    /// The tables that define the profile `name`, each with its layer,
    /// lowest first, as the files give them: what selecting it would set,
    /// before the trust rules (since step 28, for a custom command's
    /// profile, which is judged key by key).
    #[must_use]
    pub fn profile_tables(&self, name: &str) -> Vec<(LayerKind, &toml::Table)> {
        self.profile_tables
            .iter()
            .filter(|(defined, _, _)| defined == name)
            .map(|(_, kind, table)| (*kind, table))
            .collect()
    }

    /// Where the effective value of a key came from. A key that no layer
    /// set comes from the defaults.
    #[must_use]
    pub fn origin(&self, key: &KeyPath) -> Origin {
        self.origins
            .get(key)
            .cloned()
            .unwrap_or_else(Origin::default_value)
    }

    /// Whether the managed configuration locks a key, so that no layer
    /// above it can change the key's value.
    #[must_use]
    pub fn is_locked(&self, key: &KeyPath) -> bool {
        self.locks.iter().any(|lock| key.is_at_or_under(lock))
    }

    /// The effective value of a key, the default included. A literal that
    /// may be a secret is `[redacted]`: the typed settings hold it.
    #[must_use]
    pub fn value(&self, key: &KeyPath) -> Option<Value> {
        match merge::get(&self.values, key) {
            Some(value) => Some(schema::redact(key, value)),
            None => merge::get(&schema::defaults(), key).map(|value| schema::redact(key, value)),
        }
    }

    /// The content of a section as the layers left it, for a reserved
    /// section whose keys are not declared yet.
    #[must_use]
    pub fn section(&self, name: &str) -> Option<&toml::Table> {
        self.values.get(name)?.as_table()
    }

    /// The permission rules in effect, each with the layer that wrote it.
    #[must_use]
    pub fn rules(&self) -> Vec<PlacedRule> {
        let origins = self
            .entry_origins
            .get(&KeyPath::new(["permissions", "rules"]));
        self.settings
            .permissions
            .rules
            .iter()
            .enumerate()
            .map(|(index, rule)| PlacedRule {
                rule: rule.clone(),
                origin: origins
                    .and_then(|origins| origins.get(index))
                    .cloned()
                    .unwrap_or_else(Origin::default_value),
            })
            .collect()
    }

    /// The data directory: `session.data_dir` when it is set, with a
    /// leading `~` expanded, and otherwise the platform's usual place.
    #[must_use]
    pub fn data_dir(&self) -> Option<PathBuf> {
        match self.settings.session.data_dir.as_deref() {
            Some(text) => expand_home(text, self.dirs.home.as_deref()),
            None => self.dirs.data.clone(),
        }
    }

    /// Every effective setting as a flat list in key order: the defaults,
    /// with what the layers set laid over them. A literal that may be a
    /// secret is `[redacted]`.
    #[must_use]
    pub fn effective(&self) -> Vec<(KeyPath, Value)> {
        self.effective_unredacted()
            .into_iter()
            .map(|(key, value)| {
                let shown = schema::redact(&key, &value);
                (key, shown)
            })
            .collect()
    }

    /// [`effective`](Self::effective) as it is, for comparing two
    /// configurations: a changed header is a change.
    fn effective_unredacted(&self) -> Vec<(KeyPath, Value)> {
        let all = merge::overlay(&schema::defaults(), &self.values);
        merge::flatten(&all)
            .into_iter()
            .map(|(key, value)| (key, value.clone()))
            .collect()
    }

    /// The effective configuration as `cineris config show` prints it: a
    /// setting a line, in key order. With `origins`, each line ends with
    /// where the value came from, and says so when the key is locked.
    #[must_use]
    pub fn show(&self, env: &Env, origins: bool) -> String {
        let lines = self
            .effective()
            .into_iter()
            .map(|(key, value)| {
                let entries = self.entry_origins.get(&key).map(Vec::as_slice);
                (key.clone(), value, self.origin(&key), entries)
            })
            .collect::<Vec<_>>();
        render(
            lines.iter().map(|(key, value, origin, entries)| Line {
                key,
                value,
                origin,
                entries: *entries,
                locked: self.is_locked(key),
            }),
            env,
            origins,
        )
    }

    /// One layer as it was read, before locks and the trust rules: what
    /// `cineris config show --layer <name>` prints. Empty when the layer set
    /// nothing.
    #[must_use]
    pub fn show_layer(&self, layer: LayerKind, env: &Env) -> String {
        if layer == LayerKind::Default {
            let defaults = schema::defaults();
            let origin = Origin::default_value();
            return render(
                merge::flatten(&defaults).iter().map(|(key, value)| Line {
                    key,
                    value,
                    origin: &origin,
                    entries: None,
                    locked: false,
                }),
                env,
                false,
            );
        }
        let Some(view) = self.layers.get(&layer) else {
            return String::new();
        };
        // The entries of a joined list are recorded one by one; a list is
        // shown once, with all of them.
        let mut lines: Vec<(KeyPath, Value, Origin, Vec<Origin>)> = Vec::new();
        for (key, value, origin) in &view.values {
            let value = &schema::redact(key, value);
            let joined = matches!(
                schema::lookup(key),
                Lookup::Setting { child, .. }
                    if matches!(child.meta, Meta::Leaf { joined: true, .. })
            );
            match lines.iter_mut().find(|(known, ..)| known == key) {
                Some((_, Value::Array(entries), _, origins)) if joined => {
                    entries.push(value.clone());
                    origins.push(origin.clone());
                }
                Some(line) => {
                    line.1 = value.clone();
                    line.2 = origin.clone();
                }
                None if joined => lines.push((
                    key.clone(),
                    Value::Array(vec![value.clone()]),
                    origin.clone(),
                    vec![origin.clone()],
                )),
                None => lines.push((key.clone(), value.clone(), origin.clone(), Vec::new())),
            }
        }
        lines.sort_by(|a, b| a.0.cmp(&b.0));
        render(
            lines.iter().map(|(key, value, origin, entries)| Line {
                key,
                value,
                origin,
                entries: (!entries.is_empty()).then_some(entries.as_slice()),
                locked: false,
            }),
            env,
            true,
        )
    }

    /// This configuration with the values of `keys` taken from `newer`,
    /// and every other key as it is here: the configuration a running
    /// session has in force after a reload that applies some of what
    /// changed and keeps the rest waiting (`docs/steps/24/answered.md`,
    /// "The design, before building", point 1).
    ///
    /// Each key is a setting as [`changes_since`](Self::changes_since)
    /// names it: its value, where it came from, and whether it was held
    /// back for trust are all taken from `newer`, or dropped when `newer`
    /// does not set it (the default then applies). What describes the files
    /// (the diagnostics, the profile, the files, the layers as read, the
    /// locks) is `newer`'s; the directories stay as they are here, since
    /// they move only at a restart.
    ///
    /// # Errors
    ///
    /// When the mix does not read as settings: a key that cannot stand
    /// without one that was not taken. Nothing is half taken.
    pub fn taking(&self, newer: &Self, keys: &[KeyPath]) -> Result<Self, LoadFailure> {
        let taken = |key: &KeyPath| keys.iter().any(|taken| key.is_at_or_under(taken));
        let mut values = self.values.clone();
        let mut origins = self.origins.clone();
        let mut entry_origins = self.entry_origins.clone();
        for key in keys {
            match merge::get(&newer.values, key) {
                Some(value) => merge::insert(&mut values, key, value.clone()),
                None => merge::remove(&mut values, key),
            }
            origins.retain(|at, _| !at.is_at_or_under(key));
            entry_origins.retain(|at, _| !at.is_at_or_under(key));
        }
        origins.extend(
            newer
                .origins
                .iter()
                .filter(|(at, _)| taken(at))
                .map(|(at, origin)| (at.clone(), origin.clone())),
        );
        entry_origins.extend(
            newer
                .entry_origins
                .iter()
                .filter(|(at, _)| taken(at))
                .map(|(at, origins)| (at.clone(), origins.clone())),
        );
        let mut settings =
            Settings::read(&Value::Table(values.clone())).map_err(|message| LoadFailure {
                diagnostics: vec![Diagnostic {
                    severity: Severity::Error,
                    layer: None,
                    file: None,
                    line: None,
                    key: None,
                    message: format!(
                        "the settings that changed could not be applied without others that \
                         wait: {message}"
                    ),
                }],
            })?;
        refuse_unread(&mut settings, &newer.diagnostics, newer.profile.as_deref());
        // A server's keys not taken are the ones in force, which this load
        // judged: a server it refused for one of them stays refused (the
        // second review of step 30's first part: a reload of a file that
        // mended a misspelt `tools` made the server startable with every
        // tool). An MCP server's keys take effect in the next session.
        let kept: Vec<Diagnostic> = self
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.key.as_ref().is_some_and(|key| !taken(key)))
            .cloned()
            .collect();
        refuse_unread(&mut settings, &kept, self.profile.as_deref());
        let withheld = self
            .withheld
            .iter()
            .filter(|withheld| !taken(&withheld.key))
            .chain(
                newer
                    .withheld
                    .iter()
                    .filter(|withheld| taken(&withheld.key)),
            )
            .cloned()
            .collect();
        Ok(Self {
            settings,
            diagnostics: newer.diagnostics.clone(),
            withheld,
            profile: newer.profile.clone(),
            project_profiles: newer.project_profiles.clone(),
            profiles: newer.profiles.clone(),
            profile_tables: newer.profile_tables.clone(),
            dirs: self.dirs.clone(),
            files: newer.files.clone(),
            // A hook is read when a session opens: a reload leaves the
            // session's as they were.
            project_hooks: self.project_hooks.clone(),
            project_hooks_locked: self.project_hooks_locked.clone(),
            // A project's servers are read live (13-mcp): the newer ones.
            project_mcp_servers: newer.project_mcp_servers.clone(),
            // The file as it stands is the newer one; the gates are hooks,
            // read when a session opens, as the project's are.
            user_pin: newer.user_pin.clone(),
            user_gates_waiting: self.user_gates_waiting.clone(),
            mcp_json: newer.mcp_json.clone(),
            values,
            origins,
            entry_origins,
            layers: newer.layers.clone(),
            locks: newer.locks.clone(),
        })
    }

    /// What differs between an earlier configuration and this one, with
    /// when each change takes effect.
    #[must_use]
    pub fn changes_since(&self, earlier: &Self) -> Vec<Change> {
        let before: BTreeMap<KeyPath, Value> = earlier.effective_unredacted().into_iter().collect();
        let after: BTreeMap<KeyPath, Value> = self.effective_unredacted().into_iter().collect();
        let mut changed: Vec<KeyPath> = before
            .iter()
            .filter(|(key, value)| after.get(*key) != Some(*value))
            .map(|(key, _)| key.clone())
            .chain(
                after
                    .keys()
                    .filter(|key| !before.contains_key(*key))
                    .cloned(),
            )
            .collect();
        changed.sort();
        changed
            .into_iter()
            .map(|key| {
                let effect = match schema::lookup(&key) {
                    Lookup::Setting { child, .. } => match child.meta {
                        Meta::Leaf { effect, .. } => effect,
                        _ => Effect::NextEpoch,
                    },
                    // A section that is not declared yet: the cautious
                    // answer, until its step says otherwise.
                    _ => Effect::NextEpoch,
                };
                Change { key, effect }
            })
            .collect()
    }
}

/// Expands a leading `~` to the home directory. Either separator may follow
/// it. `None` when there is a `~` and no home directory to put for it.
#[must_use]
pub fn expand_home(text: &str, home: Option<&Path>) -> Option<PathBuf> {
    match text.strip_prefix('~') {
        Some("") => home.map(Path::to_path_buf),
        Some(rest) if rest.starts_with('/') || rest.starts_with('\\') => {
            let rest = rest.trim_start_matches(['/', '\\']);
            home.map(|home| home.join(rest))
        }
        // `~name` is another user's home in a shell. It is not expanded.
        _ => Some(PathBuf::from(text)),
    }
}

/// One setting to print.
struct Line<'a> {
    key: &'a KeyPath,
    value: &'a Value,
    origin: &'a Origin,
    /// For a joined list, where each entry came from.
    entries: Option<&'a [Origin]>,
    /// Whether the managed configuration locks the key.
    locked: bool,
}

/// Renders settings as lines of `key = value`, with the origin after a `#`
/// when asked for. The `#` signs line up, up to a point: one long value
/// does not push every origin off the screen.
fn render<'a>(lines: impl Iterator<Item = Line<'a>>, env: &Env, origins: bool) -> String {
    const WIDEST: usize = 48;
    let mut rows: Vec<(String, Option<String>)> = Vec::new();
    for Line {
        key,
        value,
        origin,
        entries,
        locked,
    } in lines
    {
        let locked = if locked { ", locked" } else { "" };
        match (value, entries) {
            // A joined list, an entry a line, each with its own origin.
            (Value::Array(items), Some(entry_origins)) if !items.is_empty() => {
                rows.push((format!("{key} = ["), None));
                for (index, item) in items.iter().enumerate() {
                    rows.push((
                        format!("    {item},"),
                        entry_origins
                            .get(index)
                            .map(|origin| format!("{}{locked}", origin.render(env))),
                    ));
                }
                rows.push(("]".to_owned(), None));
            }
            _ => rows.push((
                format!("{key} = {value}"),
                Some(format!("{}{locked}", origin.render(env))),
            )),
        }
    }
    let width = rows
        .iter()
        .filter(|(_, origin)| origin.is_some())
        .map(|(text, _)| text.chars().count())
        .filter(|width| *width <= WIDEST)
        .max()
        .unwrap_or(0);
    let mut text = String::new();
    for (line, origin) in rows {
        text.push_str(&line);
        if let (true, Some(origin)) = (origins, origin) {
            let pad = width.saturating_sub(line.chars().count());
            text.push_str(&" ".repeat(pad + 2));
            text.push_str("# ");
            text.push_str(&origin);
        }
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_setting_is_key_equals_value() {
        let given = Override::parse("model.main = big-model").unwrap();
        assert_eq!(
            (given.key.as_str(), given.value.as_str()),
            ("model.main", "big-model")
        );
        assert_eq!(given.flag, None);
        // Only the first `=` splits: the value may have one.
        let given = Override::parse("providers.x.base_url=http://h/?a=b").unwrap();
        assert_eq!(given.value, "http://h/?a=b");
        assert_eq!(Override::parse("model.main=").unwrap().value, "");
        for wrong in ["model.main", "=value", "  =  "] {
            assert!(
                Override::parse(wrong).unwrap_err().contains("key=value"),
                "{wrong}"
            );
        }
        // A key pasted where a setting goes is not repeated.
        for pasted in ["sk-test-pasted-0001", "=sk-test-pasted-0001"] {
            let error = Override::parse(pasted).unwrap_err();
            assert!(!error.contains("sk-test-pasted"), "{error}");
        }
    }

    #[test]
    fn a_tilde_is_the_home_directory() {
        let home = Path::new("/users/someone");
        let expand = |text| expand_home(text, Some(home));
        assert_eq!(expand("~"), Some(home.to_path_buf()));
        assert_eq!(expand("~/data"), Some(home.join("data")));
        assert_eq!(expand("~\\data\\deep"), Some(home.join("data\\deep")));
        assert_eq!(expand("/abs/path"), Some(PathBuf::from("/abs/path")));
        assert_eq!(expand("relative"), Some(PathBuf::from("relative")));
        assert_eq!(expand("~other/x"), Some(PathBuf::from("~other/x")));
        assert_eq!(expand_home("~/data", None), None);
        assert_eq!(expand_home("/abs", None), Some(PathBuf::from("/abs")));
    }

    #[test]
    fn a_failure_says_how_many_errors_there_are() {
        let error = |message: &str| Diagnostic {
            severity: Severity::Error,
            layer: None,
            file: None,
            line: None,
            key: None,
            message: message.to_owned(),
        };
        let one = LoadFailure {
            diagnostics: vec![error("first")],
        };
        assert_eq!(one.to_string(), "the configuration has an error: first");
        let two = LoadFailure {
            diagnostics: vec![error("first"), error("second")],
        };
        assert_eq!(
            two.to_string(),
            "the configuration has 2 errors, the first: first"
        );
        assert_eq!(two.errors().count(), 2);
        use cineris_base::Classified;
        assert_eq!(two.kind(), cineris_base::ErrorKind::Config);
    }
}
