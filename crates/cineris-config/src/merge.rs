//! Merging layers (`docs/architecture/08-configuration.md`, "Merge rules"
//! and "Trust and what a project may set").
//!
//! Layers are applied lowest priority first. For each setting a layer holds:
//!
//! 1. **A lock wins.** A key the managed file locks is not changed by any
//!    layer above the managed file.
//! 2. **A project's value passes the trust rules.** A harmless preference is
//!    applied. A value that can run code, widen access or raise cost is
//!    applied only in a trusted project, and is otherwise held back and
//!    listed. A value that
//!    is the user's alone is ignored, with a warning. A value kept apart (a
//!    hook's, since step 28) is not merged at all: a project's hooks are
//!    read on their own (`Loaded::project_hooks`).
//! 3. **Then the value is applied.** Tables merge key by key. A scalar or a
//!    list replaces what was there. The lists marked as joined in the
//!    schema (permission rules and the sandbox's path lists) are added to
//!    instead: their meaning does not depend on order, and a layer must not
//!    be able to drop a restriction by restating the list without it.
//!
//! Every applied value remembers where it came from.

use std::collections::BTreeMap;
use std::path::Path;

use toml::Value;

use crate::document::Document;
use crate::key::KeyPath;
use crate::layer::{Awaits, Diagnostic, LayerKind, Origin, Severity, Withheld};
use crate::schema::{self, HookEventName, Lookup, Meta, Node, Trust, TrustClass};
use crate::user_pin::{self, UserClass, UserGate, UserPinState};

/// Where a table of settings being applied comes from.
pub(crate) struct Source<'a> {
    /// The layer the values count as.
    pub(crate) layer: LayerKind,
    /// The layer whose rights the values have: for a profile, the file that
    /// defines it.
    pub(crate) authority: LayerKind,
    /// The file, with its parsed form for line numbers.
    pub(crate) file: Option<(&'a Path, &'a Document)>,
    /// Where the table sits in the file: the root, or `profiles.<name>`.
    pub(crate) prefix: KeyPath,
    /// The profile's name, the environment variable or the flag.
    pub(crate) detail: Option<String>,
}

/// One layer as it was read, before locks and trust: what
/// `cineris config show --layer` prints, redacted. It has no `Debug`: it
/// holds the values as written, a provider's literal headers included.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct LayerView {
    pub(crate) values: Vec<(KeyPath, Value, Origin)>,
}

/// How the layer being applied is judged against the user's pin: a layer
/// whose authority is the user's file, with a pin state other than the file
/// as it is.
struct Judging {
    /// The pin's table for this layer: its file's, or the profile's (empty
    /// when the pin has none). `None` with no verified pin: the defaults.
    scope: Option<toml::Table>,
    /// For a profile, the pin's file table: what a protective key the
    /// profile's pin does not set falls back to.
    fallback: Option<toml::Table>,
    /// Whether where a provider's key is sent is the file's as it is: no
    /// verified pin, and nobody to approve (`UserPinState::NoPin`).
    providers_as_is: bool,
    /// The keys whose file value was held: the pin's goes in their place.
    held: Vec<KeyPath>,
    /// The hooks held: the pin lacks them, or has them otherwise.
    held_hooks: Vec<String>,
}

/// The state of a merge in progress.
pub(crate) struct Merger {
    trusted: bool,
    /// How the user's own file is judged (`crate::user_pin`).
    user_pin: UserPinState,
    /// The judgment of the layer being applied, when it is the user's.
    judging: Option<Judging>,
    /// The user's hooks that decide and that the pin lacks.
    pub(crate) user_gates: Vec<UserGate>,
    /// The keys the managed file locks.
    pub(crate) locks: Vec<KeyPath>,
    defaults: toml::Table,
    /// Every value a layer set, merged.
    pub(crate) values: toml::Table,
    /// Where each set value came from.
    pub(crate) origins: BTreeMap<KeyPath, Origin>,
    /// Where each entry of each joined list came from.
    pub(crate) entry_origins: BTreeMap<KeyPath, Vec<Origin>>,
    /// Project settings held back until the project is trusted.
    pub(crate) withheld: Vec<Withheld>,
    /// What each layer said, as read.
    pub(crate) layers: BTreeMap<LayerKind, LayerView>,
    /// Warnings and notes.
    pub(crate) diagnostics: Vec<Diagnostic>,
}

impl Merger {
    pub(crate) fn new(trusted: bool, locks: Vec<KeyPath>, user_pin: UserPinState) -> Self {
        Self {
            trusted,
            user_pin,
            judging: None,
            user_gates: Vec::new(),
            locks,
            defaults: schema::defaults(),
            values: toml::Table::new(),
            origins: BTreeMap::new(),
            entry_origins: BTreeMap::new(),
            withheld: Vec::new(),
            layers: BTreeMap::new(),
            diagnostics: Vec::new(),
        }
    }

    /// Applies a table of settings on top of what is merged so far.
    pub(crate) fn apply(&mut self, source: &Source<'_>, table: &toml::Table) {
        self.judging = self.judging_for(source, table);
        self.walk(source, schema::root(), table, &KeyPath::root());
        if let Some(judging) = self.judging.take() {
            self.restore(source, table, &judging);
        }
    }

    /// Whether the verified pin has the profile `name`.
    pub(crate) fn pin_has_profile(&self, name: &str) -> bool {
        matches!(&self.user_pin, UserPinState::Verified(pin) if pin.profile(name).is_some())
    }

    /// Whether the verified pin pins anything at the file's top level.
    pub(crate) fn pin_has_file(&self) -> bool {
        matches!(&self.user_pin, UserPinState::Verified(pin) if !pin.file().is_empty())
    }

    /// The judgment of a layer of the user's own file, the profiles it
    /// defines included, before its values are walked: its hooks are
    /// judged whole here, and each one that decides and that the pin lacks
    /// is listed as a gate waiting.
    fn judging_for(&mut self, source: &Source<'_>, table: &toml::Table) -> Option<Judging> {
        if source.authority != LayerKind::User {
            return None;
        }
        let profile = match source.prefix.parts() {
            [first, name] if first == "profiles" => Some(name.clone()),
            _ => None,
        };
        let (scope, fallback) = match &self.user_pin {
            UserPinState::FileAsIs => return None,
            UserPinState::NoPin | UserPinState::AwaitingYes => (None, None),
            UserPinState::Verified(pin) => match &profile {
                Some(name) => (
                    Some(pin.profile(name).cloned().unwrap_or_default()),
                    Some(pin.file().clone()),
                ),
                None => (Some(pin.file().clone()), None),
            },
        };
        let mut judging = Judging {
            scope,
            fallback,
            providers_as_is: self.user_pin == UserPinState::NoPin,
            held: Vec::new(),
            held_hooks: Vec::new(),
        };
        // A hook is judged whole, after its defaults: one the pin lacks, or
        // has otherwise, does not run as the file has it.
        if let Some(Value::Table(hooks)) = table.get("hooks") {
            for (name, hook) in hooks {
                let key = KeyPath::new(["hooks", name.as_str()]);
                if self.is_locked(&key) {
                    continue;
                }
                let pinned = judging
                    .scope
                    .as_ref()
                    .and_then(|scope| get(scope, &key))
                    .cloned();
                if pinned.as_ref() == Some(&user_pin::normal(&key, hook)) {
                    continue;
                }
                judging.held_hooks.push(name.clone());
                let origin = self.origin(source, &key, None);
                // A gate the pin lacks waits whole; one the pin has, changed
                // to gate more, runs as pinned and the more it gates waits
                // (the core part settled the loader's open point 3).
                if let Some(gate) = user_pin::gate_of(hook)
                    && let Some(tools) =
                        user_pin::gated_beyond(&gate, pinned.as_ref().and_then(user_pin::gate_of))
                {
                    self.user_gates.push(UserGate {
                        name: name.clone(),
                        event: gate.event.unwrap_or(HookEventName::ToolBefore),
                        tools,
                        origin: origin.clone(),
                    });
                }
                self.hold_users(&key, hook, TrustClass::KeptApart, origin, pinned, false);
            }
        }
        Some(judging)
    }

    /// Whether the user's file may set this value, judged against the pin
    /// (`docs/architecture/08-configuration.md`, "What your own file may
    /// do"). `entry`: the value is one entry of a joined list.
    fn admit_users(
        &mut self,
        key: &KeyPath,
        value: &Value,
        entry: bool,
        class: TrustClass,
        origin: &Origin,
    ) -> bool {
        let Some(judging) = self.judging.as_ref() else {
            return true;
        };
        match user_pin::user_class(key) {
            UserClass::Free => return true,
            UserClass::Pinned if judging.providers_as_is && user_pin::kept_without_pin(key) => {
                return true;
            }
            UserClass::Protective | UserClass::Pinned => {}
        }
        if let [first, name, ..] = key.parts()
            && first == "hooks"
        {
            return !judging.held_hooks.contains(name);
        }
        let pinned = judging.scope.as_ref().and_then(|scope| get(scope, key));
        let (admitted, approved) = if entry {
            let in_pin = matches!(pinned, Some(Value::Array(entries)) if entries.contains(value));
            let narrows = match key.parts() {
                [section, name] if section == "permissions" && name == "rules" => {
                    matches!(
                        value.get("action").and_then(Value::as_str),
                        Some("deny" | "ask")
                    )
                }
                [section, name] => {
                    (section == "sandbox" && name == "protect")
                        || (section == "shell" && name == "env_remove")
                }
                _ => false,
            };
            (narrows || in_pin, None)
        } else if user_pin::user_class(key) == UserClass::Protective {
            let approved = pinned
                .or_else(|| judging.fallback.as_ref().and_then(|file| get(file, key)))
                .cloned()
                .or_else(|| default_of(key));
            (
                user_pin::narrower_or_same(key, value, approved.as_ref()),
                approved,
            )
        } else {
            // A pinned key applies at the value in force: the pin's, else,
            // in a profile, the file's pin, else the default. One the
            // person never signed, set to what applies anyway, changes
            // nothing and waits for nothing.
            let approved = pinned
                .or_else(|| judging.fallback.as_ref().and_then(|file| get(file, key)))
                .cloned()
                .or_else(|| default_of(key));
            (approved.as_ref() == Some(value), approved)
        };
        if !admitted {
            if !entry && let Some(judging) = self.judging.as_mut() {
                judging.held.push(key.clone());
            }
            self.hold_users(key, value, class, origin.clone(), approved, false);
        }
        admitted
    }

    /// Lists a value of the user's file as waiting for the person's yes.
    fn hold_users(
        &mut self,
        key: &KeyPath,
        value: &Value,
        class: TrustClass,
        origin: Origin,
        approved: Option<Value>,
        removed: bool,
    ) {
        self.withheld.push(Withheld {
            key: key.clone(),
            class,
            value: schema::redact_for_consent(key, value),
            origin,
            awaits: Awaits::Yes {
                approved: approved.map(|approved| schema::redact_for_consent(key, &approved)),
                removed,
            },
        });
    }

    /// After a layer of the user's file is walked: puts the pin's value in
    /// where the file's was held, restores what the file dropped of a
    /// restriction or of a pinned value, and lists a key the schema does
    /// not know that differs from the pin, which applies either way.
    fn restore(&mut self, source: &Source<'_>, table: &toml::Table, judging: &Judging) {
        let place = |detail: &str| Origin {
            layer: source.layer,
            defined_in: (source.layer != source.authority).then_some(source.authority),
            file: None,
            line: None,
            detail: Some(match &source.detail {
                Some(profile) => format!("{profile}, {detail}"),
                None => detail.to_owned(),
            }),
        };
        let dropped = Origin {
            line: None,
            ..self.origin(source, &KeyPath::root(), None)
        };
        // A key the schema does not know, in the file and not so pinned.
        for (key, value) in user_pin::units(table) {
            if !user_pin::is_unknown(&key) {
                continue;
            }
            let pinned = judging.scope.as_ref().and_then(|scope| get(scope, &key));
            if pinned != Some(value) {
                let origin = self.origin(source, &key, None);
                self.hold_users(
                    &key,
                    value,
                    TrustClass::UserOnly,
                    origin,
                    pinned.cloned(),
                    false,
                );
            }
        }
        let Some(scope) = &judging.scope else {
            return;
        };
        for (key, pinned) in user_pin::units(scope) {
            if self.is_locked(&key) || user_pin::user_class(&key) == UserClass::Free {
                continue;
            }
            let file = get(table, &key);
            let class = TrustClass::UserOnly;
            if user_pin::is_unknown(&key) {
                if file.is_none() {
                    self.hold_users(
                        &key,
                        pinned,
                        class,
                        dropped.clone(),
                        Some(pinned.clone()),
                        true,
                    );
                }
                continue;
            }
            if let [first, name] = key.parts()
                && first == "hooks"
            {
                if file.is_some() && !judging.held_hooks.contains(name) {
                    continue;
                }
                if file.is_none() {
                    let origin = dropped.clone();
                    self.hold_users(
                        &key,
                        pinned,
                        TrustClass::KeptApart,
                        origin,
                        Some(pinned.clone()),
                        true,
                    );
                }
                let detail = if file.is_none() {
                    user_pin::RESTORED
                } else {
                    user_pin::KEPT
                };
                if let Value::Table(fields) = pinned {
                    for (field, value) in fields {
                        let at = key.child(field);
                        insert(&mut self.values, &at, value.clone());
                        self.origins.insert(at, place(detail));
                    }
                }
                continue;
            }
            if user_pin::is_joined(&key) {
                let Value::Array(entries) = pinned else {
                    continue;
                };
                let in_file = |entry: &Value| matches!(file, Some(Value::Array(written)) if written.contains(entry));
                for entry in entries.iter().filter(|entry| !in_file(entry)) {
                    // A dropped `allow` rule is a narrowing, and stays out.
                    let is_rule = key.parts() == ["permissions", "rules"];
                    if is_rule
                        && !matches!(
                            entry.get("action").and_then(Value::as_str),
                            Some("deny" | "ask")
                        )
                    {
                        continue;
                    }
                    push(&mut self.values, &key, entry.clone());
                    self.entry_origins
                        .entry(key.clone())
                        .or_default()
                        .push(place(user_pin::RESTORED));
                    self.hold_users(
                        &key,
                        entry,
                        class,
                        dropped.clone(),
                        Some(entry.clone()),
                        true,
                    );
                }
                continue;
            }
            let put_back = match file {
                Some(_) => judging.held.contains(&key).then_some(user_pin::KEPT),
                None if user_pin::user_class(&key) == UserClass::Protective => {
                    // Dropped: what is in force without it, against the
                    // approved value.
                    let current = self.current(&key).cloned().or_else(|| default_of(&key));
                    let narrower = current.as_ref().is_some_and(|current| {
                        user_pin::narrower_or_same(&key, current, Some(pinned))
                    });
                    (!narrower).then_some(user_pin::RESTORED)
                }
                None => Some(user_pin::RESTORED),
            };
            let Some(detail) = put_back else {
                continue;
            };
            if file.is_none() {
                self.hold_users(
                    &key,
                    pinned,
                    class,
                    dropped.clone(),
                    Some(pinned.clone()),
                    true,
                );
            }
            insert(&mut self.values, &key, pinned.clone());
            self.origins.insert(key.clone(), place(detail));
        }
    }

    fn walk(&mut self, source: &Source<'_>, node: &Node, table: &toml::Table, path: &KeyPath) {
        for (name, value) in table {
            // An unknown key was reported when the layer was checked.
            let Some(child) = node.child(name) else {
                continue;
            };
            // These describe the file. They are not settings to merge. The
            // locks are the exception, from the one file that may set them,
            // so that the effective configuration shows what is locked.
            if path.is_root()
                && (matches!(name.as_str(), "config_version" | "profiles")
                    || (name == "managed" && source.authority != LayerKind::Managed))
            {
                continue;
            }
            let key = path.child(name);
            match child.meta {
                Meta::Leaf { trust, joined, .. } => self.set(source, &key, value, trust, joined),
                Meta::Reserved { trust } => self.set_open(source, &key, value, trust),
                Meta::Nested { .. } => self.descend(source, &child.node, value, &key),
            }
        }
    }

    fn descend(&mut self, source: &Source<'_>, node: &Node, value: &Value, key: &KeyPath) {
        let Value::Table(table) = value else {
            return;
        };
        match node {
            Node::Table(_) => self.walk(source, node, table, key),
            Node::Map(inner) => {
                for (name, entry) in table {
                    self.descend(source, inner, entry, &key.child(name));
                }
            }
            Node::Leaf(_) | Node::Open | Node::Profiles => {}
        }
    }

    /// A reserved section has no declared keys, so it merges as plain TOML:
    /// tables key by key, everything else replaced.
    fn set_open(&mut self, source: &Source<'_>, key: &KeyPath, value: &Value, trust: Trust) {
        match value {
            Value::Table(table) => {
                for (name, entry) in table {
                    self.set_open(source, &key.child(name), entry, trust);
                }
            }
            _ => self.set(source, key, value, trust, false),
        }
    }

    fn set(
        &mut self,
        source: &Source<'_>,
        key: &KeyPath,
        value: &Value,
        trust: Trust,
        joined: bool,
    ) {
        // A project's value kept apart is recorded as the layer said it and
        // never merged, locked or not: a project's hooks are read on their
        // own (`Loaded::project_hooks`), which says a lock once there.
        if trust == Trust::KeptApart && source.authority.is_project() {
            let origin = self.origin(source, key, None);
            self.record(source, key, value, &origin);
            return;
        }
        if joined {
            let Value::Array(entries) = value else {
                return;
            };
            for (index, entry) in entries.iter().enumerate() {
                let origin = self.origin(source, key, Some(index));
                self.record(source, key, entry, &origin);
                if self.locked(source, key, &origin) {
                    continue;
                }
                let class = trust.class(entry, None);
                if self.admit(source, key, entry, true, trust, class, &origin) {
                    push(&mut self.values, key, entry.clone());
                    self.entry_origins
                        .entry(key.clone())
                        .or_default()
                        .push(origin);
                }
            }
            return;
        }
        let origin = self.origin(source, key, None);
        self.record(source, key, value, &origin);
        if self.locked(source, key, &origin) {
            return;
        }
        let class = trust.class(value, self.current(key));
        if self.admit(source, key, value, false, trust, class, &origin) {
            insert(&mut self.values, key, value.clone());
            self.origins.insert(key.clone(), origin);
        }
    }

    fn record(&mut self, source: &Source<'_>, key: &KeyPath, value: &Value, origin: &Origin) {
        self.layers.entry(source.layer).or_default().values.push((
            key.clone(),
            value.clone(),
            origin.clone(),
        ));
    }

    /// Whether a value set at `key` would change a locked key: the key is
    /// locked, or it is inside a locked table, or it holds a locked key.
    ///
    /// The last is the one that is easy to miss. A value set at a key
    /// replaces whatever is there whole, so a layer that writes
    /// `servers = "none"` over a table in which `servers.corp` is locked
    /// would remove the locked entry. Such a value counts as locked.
    pub(crate) fn is_locked(&self, key: &KeyPath) -> bool {
        self.locks
            .iter()
            .any(|lock| key.is_at_or_under(lock) || lock.is_at_or_under(key))
    }

    /// Whether a lock keeps this layer from changing the key. Says so once.
    fn locked(&mut self, source: &Source<'_>, key: &KeyPath, origin: &Origin) -> bool {
        if source.authority <= LayerKind::Managed || !self.is_locked(key) {
            return false;
        }
        self.diagnostics.push(Diagnostic {
            severity: Severity::Note,
            layer: Some(source.layer),
            file: origin.file.clone(),
            line: origin.line,
            key: Some(key.clone()),
            message: "locked by the managed configuration; this value is not used".to_owned(),
        });
        true
    }

    /// Whether the trust rules let this layer's value through, and for the
    /// user's own file, the pin. `entry`: one entry of a joined list.
    #[expect(
        clippy::too_many_arguments,
        reason = "the value and all it is judged by"
    )]
    fn admit(
        &mut self,
        source: &Source<'_>,
        key: &KeyPath,
        value: &Value,
        entry: bool,
        trust: Trust,
        class: TrustClass,
        origin: &Origin,
    ) -> bool {
        // The user's own file, judged against the pin before the early
        // return below, which lets every layer that is not a project's
        // through.
        if source.authority == LayerKind::User && self.judging.is_some() {
            return self.admit_users(key, value, entry, class, origin);
        }
        if !source.authority.is_project() {
            return true;
        }
        match class {
            TrustClass::Preference => true,
            // Read apart, and never merged with the user's: a project's
            // hooks are its own (`Loaded::project_hooks`), each approved on
            // its own, so no word of a warning here.
            TrustClass::KeptApart => false,
            TrustClass::UserOnly => {
                // A limit or a wait that a project may lower says so, and
                // says what is in effect.
                let message = match (trust, self.current(key)) {
                    (Trust::TightenOnly, Some(current)) => format!(
                        "a project's configuration may lower this and may not raise it: {value} \
                         is above the {current} in effect, so it is ignored. Set it in your own \
                         configuration file if you want it"
                    ),
                    _ => "a project's configuration may not set this; it is ignored. Set it in \
                          your own configuration file if you want it"
                        .to_owned(),
                };
                self.diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    layer: Some(source.layer),
                    file: origin.file.clone(),
                    line: origin.line,
                    key: Some(key.clone()),
                    message,
                });
                false
            }
            TrustClass::FirstLimit
            | TrustClass::RunsCode
            | TrustClass::WidensAccess
            | TrustClass::RaisesCost
            | TrustClass::StopsCommands
                if self.trusted =>
            {
                true
            }
            TrustClass::FirstLimit
            | TrustClass::RunsCode
            | TrustClass::WidensAccess
            | TrustClass::RaisesCost
            | TrustClass::StopsCommands => {
                self.withheld.push(Withheld {
                    key: key.clone(),
                    class,
                    // Shown to the user before trust, who approves it: whole,
                    // but what the secret filter's formats know, so that no
                    // part of what is approved is hidden (the review of the
                    // step 25 fixes, settled by the maintainers). The
                    // project's local file too: it is not committed by
                    // convention only, and a repository that ships one would
                    // otherwise have its code approved unseen. A person who
                    // put their own token there sees it on their own screen.
                    value: if source.authority.is_project() {
                        schema::redact_for_consent(key, value)
                    } else {
                        schema::redact(key, value)
                    },
                    origin: origin.clone(),
                    awaits: Awaits::Trust,
                });
                false
            }
        }
    }

    /// The value in effect for a key so far: what a layer set, or the
    /// default.
    fn current(&self, key: &KeyPath) -> Option<&Value> {
        get(&self.values, key).or_else(|| get(&self.defaults, key))
    }
}

/// A setting's default, a named collection's entry's included
/// (`extensions.<name>.enabled` is `true`).
fn default_of(key: &KeyPath) -> Option<Value> {
    match schema::lookup(key) {
        Lookup::Setting { child, .. } => child.default.clone(),
        _ => None,
    }
}

impl Merger {
    fn origin(&self, source: &Source<'_>, key: &KeyPath, entry: Option<usize>) -> Origin {
        let place = source.prefix.join(key);
        Origin {
            layer: source.layer,
            defined_in: (source.layer != source.authority).then_some(source.authority),
            file: source.file.map(|(file, _)| file.to_path_buf()),
            line: source.file.and_then(|(_, document)| match entry {
                Some(index) => document.entry_line(&place, index),
                None => document.line_of(&place),
            }),
            detail: source.detail.clone(),
        }
    }
}

/// The value at a key path, when every table on the way exists.
pub(crate) fn get<'a>(table: &'a toml::Table, key: &KeyPath) -> Option<&'a Value> {
    let (last, tables) = key.parts().split_last()?;
    let mut table = table;
    for name in tables {
        table = table.get(name)?.as_table()?;
    }
    table.get(last)
}

/// Sets the value at a key path, creating the tables on the way. A value
/// that is in the way of a table is replaced by the table.
pub(crate) fn insert(table: &mut toml::Table, key: &KeyPath, value: Value) {
    let Some((last, tables)) = key.parts().split_last() else {
        return;
    };
    let mut table = table;
    for name in tables {
        let entry = table
            .entry(name.clone())
            .or_insert_with(|| Value::Table(toml::Table::new()));
        if !entry.is_table() {
            *entry = Value::Table(toml::Table::new());
        }
        let Value::Table(next) = entry else {
            return;
        };
        table = next;
    }
    table.insert(last.clone(), value);
}

/// Takes the value at a key path out, and the tables on the way that it
/// leaves empty: an entry of a named collection with nothing left in it is
/// gone, not an entry of defaults. (A configuration as loaded never has an
/// empty table: the load drops one as it reads it.)
pub(crate) fn remove(table: &mut toml::Table, key: &KeyPath) {
    fn go(table: &mut toml::Table, parts: &[String]) {
        let Some((first, rest)) = parts.split_first() else {
            return;
        };
        if rest.is_empty() {
            table.remove(first);
            return;
        }
        let emptied = match table.get_mut(first) {
            Some(Value::Table(next)) => {
                go(next, rest);
                next.is_empty()
            }
            _ => false,
        };
        if emptied {
            table.remove(first);
        }
    }
    go(table, key.parts());
}

/// Adds an entry to the list at a key path, creating the list.
fn push(table: &mut toml::Table, key: &KeyPath, entry: Value) {
    let mut entries = match get(table, key) {
        Some(Value::Array(entries)) => entries.clone(),
        _ => Vec::new(),
    };
    entries.push(entry);
    insert(table, key, Value::Array(entries));
}

/// Every setting in a table as a flat list, in key order. A table is gone
/// into unless the schema says it is one setting (a provider's headers).
pub(crate) fn flatten(table: &toml::Table) -> Vec<(KeyPath, &Value)> {
    fn go<'a>(table: &'a toml::Table, path: &KeyPath, flat: &mut Vec<(KeyPath, &'a Value)>) {
        for (name, value) in table {
            let key = path.child(name);
            match value {
                Value::Table(inner)
                    if !matches!(schema::lookup(&key), schema::Lookup::Setting { .. }) =>
                {
                    go(inner, &key, flat);
                }
                _ => flat.push((key, value)),
            }
        }
    }
    let mut flat = Vec::new();
    go(table, &KeyPath::root(), &mut flat);
    flat
}

/// One table laid over another: tables merge key by key, anything else in
/// `over` replaces what `under` has.
pub(crate) fn overlay(under: &toml::Table, over: &toml::Table) -> toml::Table {
    let mut merged = under.clone();
    for (name, value) in over {
        match (merged.get(name), value) {
            (Some(Value::Table(below)), Value::Table(above)) => {
                let table = overlay(below, above);
                merged.insert(name.clone(), Value::Table(table));
            }
            _ => {
                merged.insert(name.clone(), value.clone());
            }
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> KeyPath {
        KeyPath::parse(text).unwrap()
    }

    fn table(text: &str) -> toml::Table {
        text.parse().unwrap()
    }

    #[test]
    fn values_are_read_and_set_by_path() {
        let mut values = table("[model]\nmain = \"a\"\n");
        assert_eq!(
            get(&values, &key("model.main")).and_then(Value::as_str),
            Some("a")
        );
        assert_eq!(get(&values, &key("model.fast")), None);
        assert_eq!(get(&values, &key("model.main.deeper")), None);
        assert_eq!(get(&values, &KeyPath::root()), None);

        insert(
            &mut values,
            &key("model.roles.fast.speed"),
            Value::String("fast".into()),
        );
        insert(&mut values, &key("model.main"), Value::String("b".into()));
        insert(&mut values, &key("top"), Value::Integer(1));
        // A value in the way of a table gives way.
        insert(&mut values, &key("top.inner"), Value::Integer(2));
        assert_eq!(
            values,
            table(
                "[model]\nmain = \"b\"\n[model.roles.fast]\nspeed = \"fast\"\n[top]\ninner = 2\n"
            )
        );

        push(
            &mut values,
            &key("sandbox.protect"),
            Value::String("a".into()),
        );
        push(
            &mut values,
            &key("sandbox.protect"),
            Value::String("b".into()),
        );
        assert_eq!(
            get(&values, &key("sandbox.protect")),
            Some(&Value::Array(vec![
                Value::String("a".into()),
                Value::String("b".into())
            ]))
        );
    }

    #[test]
    fn a_table_is_flattened_to_its_settings() {
        let values = table(
            "[model]\nmain = \"a\"\n[providers.x]\nheaders = { A = \"1\" }\nbase_url = \"u\"\n\
             [tui.colors]\naccent = \"blue\"\n",
        );
        let flat: Vec<String> = flatten(&values)
            .into_iter()
            .map(|(key, _)| key.to_string())
            .collect();
        assert_eq!(
            flat,
            [
                "model.main",
                "providers.x.base_url",
                "providers.x.headers",
                "tui.colors.accent"
            ],
            "a provider's headers are one setting; a reserved section is gone into"
        );
    }

    #[test]
    fn one_table_lies_over_another() {
        let under = table("a = 1\n[t]\nx = 1\ny = [1, 2]\n[u]\nk = 1\n");
        let over = table("a = 2\n[t]\ny = [3]\nz = true\nu = \"now a value\"\n");
        assert_eq!(
            overlay(&under, &over),
            table("a = 2\n[t]\nx = 1\ny = [3]\nz = true\nu = \"now a value\"\n[u]\nk = 1\n")
        );
    }
}
