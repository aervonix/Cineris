//! The user's own configuration file pinned whole
//! (`docs/architecture/08-configuration.md`, "What your own file may do").
//!
//! The user's file grants with no approval, and the model's code can write
//! it. So each key has a second class beside its project class
//! ([`UserClass`]): what the user's own file may do with it without the
//! person's yes. [`UserPin`] is the part of the file a yes signs: every key
//! that is not free, at the top level and in each profile the file defines.
//! The loader judges the file against the verified pin
//! ([`UserPinState`]), as it judges a project's file against its trust.

use std::collections::BTreeMap;
use std::fmt;

use cineris_protocol::lease::{Rule, RuleAction};
use toml::Value;

use crate::key::KeyPath;
use crate::layer::Origin;
use crate::merge;
use crate::schema::{self, HookEventName, HookSettings, Lookup, Meta, Setting, Trust};

/// What the user's own file may do with a key without the person's yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UserClass {
    /// It spends, waits or shows, and grants nothing: the file's value
    /// applies at once.
    Free,
    /// It has a narrow side: the narrower of the file's value and the
    /// approved one applies.
    Protective,
    /// Any change waits for the person's yes: the approved value applies,
    /// and with no approval, the default.
    Pinned,
}

/// The protective keys, a `*` standing for any one name, and a `*` at the
/// end for anything below.
const PROTECTIVE: [&str; 11] = [
    "permissions.rules",
    "permissions.mode",
    "verify.mode",
    "sandbox.enabled",
    "sandbox.network",
    "sandbox.sysv_ipc",
    "sandbox.protect",
    "shell.env_remove",
    "hooks.*",
    "extensions.*.enabled",
    "compat.*",
];

/// Keys of the user's alone that are free all the same: they spend, wait
/// or show, and grant nothing. `managed.locked` is read only from the
/// managed file.
const FREE: [&str; 14] = [
    "terminal.*",
    "tui.*",
    "usage.week_start",
    "usage.ranges",
    "providers.*.idle_timeout",
    "providers.*.first_event_timeout",
    "context.background",
    "stats.*",
    "index.map_wait",
    "session.durability",
    "rpc.approval_timeout",
    "rpc.stalled_client",
    "adapt.variants.*",
    "managed.locked",
];

/// Keys that are not pinned with the file because they have pins of their
/// own: the user's MCP servers (step 30).
const OWN_PINS: [&str; 1] = ["mcp.servers.*"];

/// The pinned keys that decide where a provider's key is read and sent, and
/// which model it is sent to: with no verified pin they are the file's as
/// it is, so that a run with nobody to approve can still reach its model
/// (the maintainers, 2026-12-05; `models.*` the same day). With a verified
/// pin they are pinned as any other.
const KEPT_WITHOUT_PIN: [&str; 4] = ["providers.*", "credentials.store", "http.*", "models.*"];

/// The detail of the origin of a restriction the pin puts back: the file
/// dropped it, and dropping it waits for a yes.
pub const RESTORED: &str = "approved; your file no longer has it";

/// The detail of the origin of an approved value the file changed: the
/// change waits for a yes.
pub const KEPT: &str = "approved; your file's change waits for your yes";

/// Whether `pattern` covers the key `parts`. A `*` in the pattern stands
/// for any one name, and a `*` at its end for one name or more.
fn covers(pattern: &str, parts: &[&str]) -> bool {
    let pattern: Vec<&str> = pattern.split('.').collect();
    let Some((last, head)) = pattern.split_last() else {
        return false;
    };
    let same = |head: &[&str]| {
        head.iter()
            .zip(parts)
            .all(|(want, part)| *want == "*" || want == part)
    };
    if *last == "*" {
        parts.len() > head.len() && same(head)
    } else {
        parts.len() == pattern.len() && same(&pattern)
    }
}

impl UserClass {
    /// The class of a key, from its name and its project class: `None` for
    /// one the rules cannot place, which a test refuses. `trust` is `None`
    /// for a reserved section and a key the schema does not know.
    #[must_use]
    pub fn derive(parts: &[&str], trust: Option<Trust>) -> Option<Self> {
        if PROTECTIVE.iter().any(|pattern| covers(pattern, parts)) {
            return Some(Self::Protective);
        }
        if FREE
            .iter()
            .chain(&OWN_PINS)
            .any(|pattern| covers(pattern, parts))
        {
            return Some(Self::Free);
        }
        match trust {
            None => Some(Self::Pinned),
            Some(Trust::Preference | Trust::RaisesCost | Trust::TightenOnly | Trust::BySpeed) => {
                Some(Self::Free)
            }
            Some(
                Trust::UserOnly | Trust::WidensAccess | Trust::RunsCode | Trust::StopsCommands,
            ) => Some(Self::Pinned),
            // A key whose meaning depends on its value, or that is kept
            // apart, is placed by name, above, or not at all.
            Some(
                Trust::KeptApart
                | Trust::ByRuleAction
                | Trust::ByLevel
                | Trust::ByNetwork
                | Trust::ByAllowing
                | Trust::ByVerifyMode,
            ) => None,
        }
    }

    /// [`derive`](Self::derive), a key it cannot place pinned.
    #[must_use]
    pub fn of(parts: &[&str], trust: Option<Trust>) -> Self {
        Self::derive(parts, trust).unwrap_or(Self::Pinned)
    }

    /// The class as the reference names it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Protective => "protective",
            Self::Pinned => "pinned",
        }
    }
}

/// The class of a key as the user's file sets it. A key in a profile,
/// `profiles.<name>.<key>`, is the key it sets.
#[must_use]
pub fn user_class(key: &KeyPath) -> UserClass {
    let key = setting_key(key);
    let trust = match schema::lookup(&key) {
        Lookup::Setting { child, .. } | Lookup::InsideSetting { child } => match child.meta {
            Meta::Leaf { trust, .. } => Some(trust),
            Meta::Nested { .. } | Meta::Reserved { .. } => None,
        },
        Lookup::Table { .. } | Lookup::Reserved { .. } | Lookup::Unknown { .. } => None,
    };
    let parts: Vec<&str> = key.parts().iter().map(String::as_str).collect();
    UserClass::of(&parts, trust)
}

/// Whether a pinned key is the file's as it is when there is no verified
/// pin and nobody to approve ([`UserPinState::NoPin`]): where a provider's key is read and sent (`providers.*` but its two
/// waits, `credentials.store`, the reserved `[http]`), and the models'
/// own entries (`models.*`).
#[must_use]
pub fn kept_without_pin(key: &KeyPath) -> bool {
    let key = setting_key(key);
    let parts: Vec<&str> = key.parts().iter().map(String::as_str).collect();
    user_class(&key) == UserClass::Pinned
        && KEPT_WITHOUT_PIN
            .iter()
            .any(|pattern| covers(pattern, &parts))
}

/// The key a path sets: `profiles.<name>.<key>` is `<key>`.
fn setting_key(key: &KeyPath) -> KeyPath {
    match key.parts() {
        [first, _, ..] if first == "profiles" => key.without_first(2),
        _ => key.clone(),
    }
}

/// Where the user's file stands against the person's approval: what the
/// loader judges its user's file by (`LoadOptions::user_pin`).
#[derive(Debug, Clone, PartialEq)]
pub enum UserPinState {
    /// No verified pin, and nobody to approve in this run: approvals are not
    /// set up, or not open (no terminal to ask the password at, Esc at it,
    /// `serve --stdio`). The pin counts as the defaults: the file's
    /// narrowings apply, every widening waits, and every pinned key has its
    /// default, but for where a provider's key is sent
    /// ([`kept_without_pin`]).
    NoPin,
    /// No verified pin, and someone could approve in this run: the
    /// person's approvals are open, and the store is missing, unsigned,
    /// another key's or unreadable. The pin counts as the defaults for every
    /// key, where a provider's key is sent included: those wait, are listed
    /// in the question, and a yes applies them. [`kept_without_pin`] is for
    /// [`NoPin`](Self::NoPin) alone, a run with nobody to approve.
    AwaitingYes,
    /// The pin the store holds, its signature verified.
    Verified(UserPin),
    /// The file as it is, unjudged: as before the pin. Nothing of the
    /// product passes it but a headless run with no terminal, where the
    /// owner chose it; a test of the file's own meaning may.
    FileAsIs,
}

/// One of the user's hooks that decides (`tool.before` or `prompt.submit`,
/// not `observe`) and that the pin lacks: its code does not run, and what
/// it gates waits for the person instead. Each of its tools asks, each
/// call (every tool, where `tools` is empty); each prompt asks whether to
/// be sent without it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserGate {
    /// The hook's name.
    pub name: String,
    /// Its event: `tool.before` or `prompt.submit`.
    pub event: HookEventName,
    /// The tools it gates; empty for every tool.
    pub tools: Vec<String>,
    /// Where the file defines it.
    pub origin: Origin,
}

/// Whether a hook's table is a gate: it runs, on `tool.before` or
/// `prompt.submit`, and its answer is read.
pub(crate) fn gate_of(hook: &Value) -> Option<HookSettings> {
    let hook = HookSettings::read(hook).ok()?;
    let decides = matches!(
        hook.event,
        Some(HookEventName::ToolBefore | HookEventName::PromptSubmit)
    );
    (hook.enabled && !hook.observe && decides).then_some(hook)
}

/// What the gate `file` gates beyond what the pin's gate of its name gates
/// (`pinned`, `None` where the pin has no gate of it): the tools it adds,
/// an empty list for every tool, or `None` when it gates nothing more. One
/// the pin lacks, or has on another event, gates all it names; a
/// `tool.before` gate whose list names more tools gates those more; one
/// whose list is empty where the pin's is not gates every tool. The lists
/// are compared entry by entry, as written: an entry the pin's list does
/// not have is more, whatever it matches.
#[must_use]
pub fn gated_beyond(file: &HookSettings, pinned: Option<HookSettings>) -> Option<Vec<String>> {
    let Some(pinned) = pinned.filter(|pinned| pinned.event == file.event) else {
        return Some(file.tools.clone());
    };
    if file.event == Some(HookEventName::PromptSubmit) || pinned.tools.is_empty() {
        return None;
    }
    if file.tools.is_empty() {
        return Some(Vec::new());
    }
    let more: Vec<String> = file
        .tools
        .iter()
        .filter(|tool| !pinned.tools.contains(tool))
        .cloned()
        .collect();
    (!more.is_empty()).then_some(more)
}

/// The pinned part of the user's file: every key whose [`UserClass`] is not
/// free, at the top level and in each `[profiles.<name>]` table the file
/// defines. What a yes signs, what the loader judges against, and what the
/// question compares: one function for all three.
///
/// Its `Debug` form redacts what may be a secret: a provider's literal
/// header is pinned.
#[derive(Clone, Default, PartialEq)]
pub struct UserPin {
    file: toml::Table,
    profiles: BTreeMap<String, toml::Table>,
}

impl fmt::Debug for UserPin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown =
            |table: &toml::Table| schema::redact(&KeyPath::root(), &Value::Table(table.clone()));
        f.debug_struct("UserPin")
            .field("file", &shown(&self.file))
            .field(
                "profiles",
                &self
                    .profiles
                    .iter()
                    .map(|(name, table)| (name, shown(table)))
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl UserPin {
    /// The pinned part of a parsed user's file. A protective list is a set,
    /// sorted; a hook's table has its defaults filled in, so that an
    /// omitted `enabled` is `true`; a profile with nothing pinned is left
    /// out.
    #[must_use]
    pub fn of(file: &toml::Table) -> Self {
        let mut profiles = BTreeMap::new();
        if let Some(Value::Table(defined)) = file.get("profiles") {
            for (name, table) in defined {
                let Value::Table(table) = table else {
                    continue;
                };
                let pinned = pinned_part(table);
                if !pinned.is_empty() {
                    profiles.insert(name.clone(), pinned);
                }
            }
        }
        Self {
            file: pinned_part(file),
            profiles,
        }
    }

    /// The pinned keys of the file's top level, as nested tables.
    #[must_use]
    pub fn file(&self) -> &toml::Table {
        &self.file
    }

    /// The pinned keys of the profile `name`, when the file defines one
    /// with any.
    #[must_use]
    pub fn profile(&self, name: &str) -> Option<&toml::Table> {
        self.profiles.get(name)
    }

    /// The profiles with pinned keys, by name.
    pub fn profile_names(&self) -> impl Iterator<Item = &str> {
        self.profiles.keys().map(String::as_str)
    }

    /// The `allow` rules the pin approves, at the file's top level and in
    /// each profile, each once: what the permission engine keeps of the
    /// user's own `allow` rules when it checks them again
    /// (`docs/architecture/06-permissions-and-sandbox.md`, "The user's own
    /// grants"). A rule is its three fields together. An entry that does not
    /// read as a rule approves nothing.
    #[must_use]
    pub fn allow_rules(&self) -> Vec<Rule> {
        let mut rules: Vec<Rule> = Vec::new();
        for table in std::iter::once(&self.file).chain(self.profiles.values()) {
            let Some(Value::Array(entries)) = table
                .get("permissions")
                .and_then(|permissions| permissions.get("rules"))
            else {
                continue;
            };
            for entry in entries {
                if let Ok(rule) = entry.clone().try_into::<Rule>()
                    && rule.action == RuleAction::Allow
                    && !rules.contains(&rule)
                {
                    rules.push(rule);
                }
            }
        }
        rules
    }

    /// Whether nothing is pinned.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.file.is_empty() && self.profiles.is_empty()
    }

    /// The canonical text the store signs: compact JSON, every object's
    /// keys sorted at every depth, every joined list sorted; the file's
    /// part under `file`, then each profile by name under `profiles`. A
    /// date and time is `{"$__toml_private_datetime": "<text>"}`.
    #[must_use]
    pub fn canonical(&self) -> String {
        let mut profiles = serde_json::Map::new();
        for (name, table) in &self.profiles {
            profiles.insert(name.clone(), to_json(&Value::Table(table.clone())));
        }
        let mut root = serde_json::Map::new();
        root.insert("file".to_owned(), to_json(&Value::Table(self.file.clone())));
        root.insert("profiles".to_owned(), serde_json::Value::Object(profiles));
        let mut text = String::new();
        write_canonical(&serde_json::Value::Object(root), &mut text);
        text
    }

    /// Reads [`canonical`](Self::canonical)'s text back.
    ///
    /// # Errors
    ///
    /// When the text is not a pin's canonical form, saying why.
    pub fn from_canonical(text: &str) -> Result<Self, String> {
        let json: serde_json::Value =
            serde_json::from_str(text).map_err(|error| format!("not JSON: {error}"))?;
        let serde_json::Value::Object(root) = json else {
            return Err("not an object".to_owned());
        };
        if root.len() != 2 {
            return Err("an object of `file` and `profiles` only was expected".to_owned());
        }
        let table = |value: Option<&serde_json::Value>, what: &str| match value.map(from_json) {
            Some(Ok(Value::Table(table))) => Ok(table),
            Some(Err(error)) => Err(format!("`{what}`: {error}")),
            _ => Err(format!("`{what}` is not an object")),
        };
        let file = table(root.get("file"), "file")?;
        let mut profiles = BTreeMap::new();
        for (name, value) in table(root.get("profiles"), "profiles")? {
            let Value::Table(profile) = value else {
                return Err(format!("the profile `{name}` is not an object"));
            };
            profiles.insert(name, profile);
        }
        let pin = Self { file, profiles };
        // Only the canonical text of a pin reads: anything else would be
        // two texts for one pin.
        if pin.canonical() != text {
            return Err("not in canonical form".to_owned());
        }
        Ok(pin)
    }
}

/// The units of a table of the user's file as the merge judges them, with
/// their values: a setting (a joined list whole), each value of a reserved
/// section, a hook's table whole, and a key the schema does not know. The
/// profiles are left out: each is a table of its own.
pub(crate) fn units(table: &toml::Table) -> Vec<(KeyPath, &Value)> {
    fn go<'a>(
        table: &'a toml::Table,
        path: &KeyPath,
        open: bool,
        out: &mut Vec<(KeyPath, &'a Value)>,
    ) {
        for (name, value) in table {
            if path.is_root() && name == "profiles" {
                continue;
            }
            let key = path.child(name);
            let is_hook = key.len() == 2 && key.first() == Some("hooks");
            let descend = match (open, is_hook) {
                (_, true) => None,
                (true, false) => Some(true),
                (false, false) => match schema::lookup(&key) {
                    Lookup::Table { .. } => Some(false),
                    Lookup::Reserved { .. } => Some(true),
                    _ => None,
                },
            };
            match (descend, value) {
                (Some(open), Value::Table(inner)) => go(inner, &key, open, out),
                _ => out.push((key, value)),
            }
        }
    }
    let mut out = Vec::new();
    go(table, &KeyPath::root(), false, &mut out);
    out
}

/// Whether a key is a list that every layer adds to.
pub(crate) fn is_joined(key: &KeyPath) -> bool {
    matches!(
        schema::lookup(key),
        Lookup::Setting {
            child: schema::Child {
                meta: Meta::Leaf { joined: true, .. },
                ..
            },
            ..
        }
    )
}

/// Whether a key is one the schema does not know.
pub(crate) fn is_unknown(key: &KeyPath) -> bool {
    matches!(schema::lookup(key), Lookup::Unknown { .. })
}

/// A unit's value as it is pinned: a hook's table with its defaults, a
/// joined list as a sorted set.
pub(crate) fn normal(key: &KeyPath, value: &Value) -> Value {
    if key.len() == 2 && key.first() == Some("hooks") {
        return HookSettings::read(value)
            .ok()
            .and_then(|hook| hook.write())
            .unwrap_or_else(|| value.clone());
    }
    match value {
        Value::Array(entries) if is_joined(key) => Value::Array(as_set(entries)),
        _ => value.clone(),
    }
}

/// Entries sorted by their canonical text, each once.
fn as_set(entries: &[Value]) -> Vec<Value> {
    let mut keyed: Vec<(String, Value)> = entries
        .iter()
        .map(|entry| {
            let mut text = String::new();
            write_canonical(&to_json(entry), &mut text);
            (text, entry.clone())
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    keyed.dedup_by(|a, b| a.0 == b.0);
    keyed.into_iter().map(|(_, entry)| entry).collect()
}

fn pinned_part(table: &toml::Table) -> toml::Table {
    let mut pinned = toml::Table::new();
    for (key, value) in units(table) {
        if user_class(&key) != UserClass::Free {
            merge::insert(&mut pinned, &key, normal(&key, value));
        }
    }
    pinned
}

/// The key a date and time is written under in the canonical text: the
/// TOML crate's own name for it, which no configuration key has.
const DATETIME: &str = "$__toml_private_datetime";

fn to_json(value: &Value) -> serde_json::Value {
    match value {
        Value::String(text) => serde_json::Value::String(text.clone()),
        Value::Integer(number) => serde_json::Value::from(*number),
        Value::Float(number) => serde_json::Number::from_f64(*number).map_or_else(
            || serde_json::Value::String(number.to_string()),
            serde_json::Value::Number,
        ),
        Value::Boolean(flag) => serde_json::Value::Bool(*flag),
        Value::Datetime(when) => {
            let mut object = serde_json::Map::new();
            object.insert(
                DATETIME.to_owned(),
                serde_json::Value::String(when.to_string()),
            );
            serde_json::Value::Object(object)
        }
        Value::Array(items) => serde_json::Value::Array(items.iter().map(to_json).collect()),
        Value::Table(table) => serde_json::Value::Object(
            table
                .iter()
                .map(|(name, entry)| (name.clone(), to_json(entry)))
                .collect(),
        ),
    }
}

fn from_json(value: &serde_json::Value) -> Result<Value, String> {
    Ok(match value {
        serde_json::Value::Null => return Err("a null, which TOML has not".to_owned()),
        serde_json::Value::Bool(flag) => Value::Boolean(*flag),
        serde_json::Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(whole), _) if !number.is_f64() => Value::Integer(whole),
            (_, Some(float)) => Value::Float(float),
            _ => return Err(format!("the number {number} is out of range")),
        },
        serde_json::Value::String(text) => Value::String(text.clone()),
        serde_json::Value::Array(items) => {
            Value::Array(items.iter().map(from_json).collect::<Result<_, _>>()?)
        }
        serde_json::Value::Object(object) => {
            if let (1, Some(serde_json::Value::String(when))) = (object.len(), object.get(DATETIME))
            {
                return when
                    .parse()
                    .map(Value::Datetime)
                    .map_err(|error| format!("a date and time that does not read: {error}"));
            }
            let mut table = toml::Table::new();
            for (name, entry) in object {
                table.insert(name.clone(), from_json(entry)?);
            }
            Value::Table(table)
        }
    })
}

/// `value` as compact JSON with every object's keys sorted, at every
/// depth, whatever order the JSON map keeps.
fn write_canonical(value: &serde_json::Value, text: &mut String) {
    match value {
        serde_json::Value::Object(fields) => {
            let mut names: Vec<&String> = fields.keys().collect();
            names.sort();
            text.push('{');
            for (index, name) in names.into_iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                text.push_str(&serde_json::Value::String(name.clone()).to_string());
                text.push(':');
                write_canonical(&fields[name.as_str()], text);
            }
            text.push('}');
        }
        serde_json::Value::Array(items) => {
            text.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                write_canonical(item, text);
            }
            text.push(']');
        }
        other => text.push_str(&other.to_string()),
    }
}

/// Whether the file's value of a protective key is at or below the
/// approved one: its narrow side, or the same. `approved` is the pin's
/// value, or the default; with neither, only the narrow side passes.
pub(crate) fn narrower_or_same(key: &KeyPath, file: &Value, approved: Option<&Value>) -> bool {
    if approved == Some(file) {
        return true;
    }
    let key = setting_key(key);
    let parts: Vec<&str> = key.parts().iter().map(String::as_str).collect();
    match parts.as_slice() {
        ["permissions", "mode"] => {
            let rank = |value: &Value| {
                value.as_str().and_then(|name| {
                    cineris_protocol::Level::KNOWN
                        .iter()
                        .position(|known| *known == name)
                })
            };
            matches!((rank(file), approved.and_then(rank)), (Some(file), Some(approved)) if file <= approved)
        }
        ["verify", "mode"] => {
            let rank = |value: &Value| value.as_str().and_then(schema::VerifyMode::rank_of);
            match (rank(file), approved.and_then(rank)) {
                (Some(file), Some(approved)) => file <= approved,
                (Some(file), None) => file == 0,
                _ => false,
            }
        }
        ["sandbox", "enabled"] => file.as_bool() == Some(true),
        ["sandbox", "network"] => file.as_str() == Some("off"),
        ["sandbox", "sysv_ipc"] => file.as_bool() == Some(false),
        // Reading other tools' files less is narrower.
        ["compat", _] => file.as_bool() == Some(false),
        // An extension's switch has no narrow side: turning one off lets
        // its gates go, and turning one on runs its code.
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> KeyPath {
        KeyPath::parse(text).unwrap()
    }

    #[test]
    fn a_pattern_covers_its_keys() {
        assert!(covers("hooks.*", &["hooks", "fmt", "event"]));
        assert!(covers("hooks.*", &["hooks", "fmt"]));
        assert!(!covers("hooks.*", &["hooks"]));
        assert!(covers(
            "providers.*.idle_timeout",
            &["providers", "x", "idle_timeout"]
        ));
        assert!(!covers(
            "providers.*.idle_timeout",
            &["providers", "x", "base_url"]
        ));
        assert!(covers("permissions.mode", &["permissions", "mode"]));
        assert!(!covers("permissions.mode", &["permissions", "mode", "x"]));
    }

    #[test]
    fn a_key_in_a_profile_is_the_key_it_sets() {
        assert_eq!(
            user_class(&key("profiles.p.shell.program")),
            UserClass::Pinned
        );
        assert_eq!(user_class(&key("profiles.p.model.main")), UserClass::Free);
        assert_eq!(
            user_class(&key("profiles.p.permissions.mode")),
            UserClass::Protective
        );
        assert_eq!(user_class(&key("hooks.fmt")), UserClass::Protective);
        assert_eq!(user_class(&key("http.proxy")), UserClass::Pinned);
        assert_eq!(user_class(&key("model.mian")), UserClass::Pinned);
        assert!(kept_without_pin(&key("providers.x.base_url")));
        assert!(kept_without_pin(&key("providers.x.capabilities.tools")));
        assert!(!kept_without_pin(&key("providers.x.idle_timeout")));
        assert!(kept_without_pin(&key("http.proxy")));
        assert!(kept_without_pin(&key("profiles.p.credentials.store")));
        assert!(!kept_without_pin(&key("shell.program")));
        assert!(kept_without_pin(&key("models.my-model.context_window")));
    }

    #[test]
    fn the_narrow_side_of_each_protective_key() {
        let s = |text: &str| Value::String(text.to_owned());
        let mode = key("permissions.mode");
        assert!(narrower_or_same(
            &mode,
            &s("read-only"),
            Some(&s("supervised"))
        ));
        assert!(!narrower_or_same(
            &mode,
            &s("autonomous"),
            Some(&s("supervised"))
        ));
        let verify = key("verify.mode");
        assert!(narrower_or_same(&verify, &s("ask"), Some(&s("auto"))));
        assert!(!narrower_or_same(&verify, &s("auto"), Some(&s("ask"))));
        assert!(narrower_or_same(&verify, &s("off"), None));
        let enabled = key("extensions.x.enabled");
        assert!(!narrower_or_same(
            &enabled,
            &Value::Boolean(false),
            Some(&Value::Boolean(true))
        ));
        assert!(!narrower_or_same(
            &enabled,
            &Value::Boolean(true),
            Some(&Value::Boolean(false))
        ));
        assert!(narrower_or_same(
            &enabled,
            &Value::Boolean(true),
            Some(&Value::Boolean(true))
        ));
    }

    #[test]
    fn json_reads_back_as_the_toml_it_was() {
        let table: toml::Table =
            "a = 1\nb = 1.5\nc = \"x\"\nd = [true, 2]\nwhen = 1979-05-27T07:32:00Z\n[e]\nf = {}\n"
                .parse()
                .unwrap();
        let value = Value::Table(table);
        assert_eq!(from_json(&to_json(&value)).unwrap(), value);
        assert!(from_json(&serde_json::Value::Null).is_err());
    }
}
