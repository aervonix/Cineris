//! MCP servers in the configuration (since step 30;
//! `docs/architecture/13-mcp.md`, "Configuration";
//! `docs/steps/30/answered.md`, points 3.1 to 3.4): what an entry must be
//! for its server to start, and a project's servers, read apart from the
//! user's.
//!
//! **An entry is judged whole** ([`server_problem`]), once its layers are
//! merged, since its keys may come from more than one: its name is the
//! dynamic-tool registry's rule; it is local (`command`) or remote (`url`),
//! never both or neither, with no key of the other kind; its `url` is one
//! every reader takes the same way ([`url_problem`]: no backslash, no user
//! part, `https` or `http`, a plain ASCII host), so that the host the trust
//! question names is the one a connection reaches; neither its
//! `command` nor its `cwd` is under `/proc`; each variable's and header's
//! name can be one, and no header is one the MCP client sets itself
//! ([`framing_header`]); a value is taken from the environment only by a
//! variable's exact name, never a pattern (`ANTHROPIC_API_KE*` would read
//! the key: the full review of step 30's first part), and never from a
//! provider's key, a variable of the harness's own (`CINERIS_…`) or one
//! `shell.env_remove` keeps from commands. **A project's header** is taken
//! only from the variable named for its server and itself in a namespace
//! only projects use ([`project_header_variable`]:
//! `CINERIS_MCP_<SERVER>_<HEADER>`), never from one the project chose, one
//! the user has for other tools (`GITHUB_TOKEN`), or as text, so that a
//! repository cannot send a token of the user's to a host it picked. An
//! entry that fails is refused with a warning naming it: the configuration
//! loads, and the server is not started. So is one with a key this version
//! does not know or a value of the wrong type: the configuration's check
//! says it of that server alone ([`SERVER_NOT_STARTED`]).
//!
//! **A project's servers are kept apart** ([`ProjectMcpServer`]), as its
//! hooks are: never merged with the user's, whether the project is trusted
//! or not; trust and each entry's own approval decide whether one runs.

use toml::Value;

use crate::import::derived_variable;
use crate::key::KeyPath;
use crate::layer::Origin;
use crate::schema::{EnvText, McpServerSettings, Settings};

/// The most characters a server's name may have.
pub const MAX_SERVER_NAME: usize = crate::import::MAX_NAME;

/// What the configuration's check says, after what is wrong, of a key of an
/// `[mcp.servers.<name>]` entry that it does not know or cannot read: that
/// entry's server is not started, and the rest of the configuration loads.
pub const SERVER_NOT_STARTED: &str = "this MCP server is not started";

/// The characters a pattern of variables is written with: never in a
/// variable a value is read from.
const PATTERN: [char; 5] = ['*', '?', '[', ']', '{'];

/// Whether `name` can be a server's: one to [`MAX_SERVER_NAME`] of the
/// ASCII letters, digits, `_`, `-` and `.`, the dynamic-tool registry's
/// rule for the part of a tool's name before its `/`.
#[must_use]
pub fn server_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_SERVER_NAME
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        })
}

/// Why `name` cannot be a variable's or a header's name: it is empty, holds
/// `=` or a NUL, or begins with a digit. `None` when it can.
#[must_use]
pub fn bad_variable_name(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("is empty")
    } else if name.contains('=') {
        Some("holds `=`")
    } else if name.contains('\0') {
        Some("holds a NUL")
    } else if name.starts_with(|first: char| first.is_ascii_digit()) {
        Some("begins with a digit")
    } else {
        None
    }
}

/// Why `name` cannot be the name of a variable a server is given, or one a
/// value is read from ([`bad_variable_name`]), or why it is a pattern
/// (`*`, `?`, `[`, `]`, `{`) and not a name: a lookup that took a pattern
/// for a prefix read whatever matched it (the full review of step 30's
/// first part). `None` when it is a name.
#[must_use]
pub fn bad_source_name(name: &str) -> Option<&'static str> {
    bad_variable_name(name).or_else(|| {
        name.contains(PATTERN)
            .then_some("is a pattern, not a variable's name")
    })
}

/// Whether `variable` tells a program's dynamic loader what to load or run
/// (`LD_PRELOAD`, `LD_LIBRARY_PATH`, `LD_AUDIT` and every `LD_` variable,
/// `GLIBC_TUNABLES`, macOS's `DYLD_` ones), in any case. A server's
/// environment is set on the launcher's own process, before it confines
/// itself (the early review of step 30's live input): such a variable
/// would run code unconfined, so no server is given one.
#[must_use]
pub fn loads_code(variable: &str) -> bool {
    let name = variable.to_ascii_uppercase();
    name.starts_with("LD_") || name.starts_with("DYLD_") || name == "GLIBC_TUNABLES"
}

/// Whether `variable`, a variable's exact name, is one no server's value
/// may come from: a provider's key (of
/// [`cineris_base::child_env::KNOWN_KEYS`], the built-in providers' among
/// them, or one of `keys`), one of the harness's own (`CINERIS_…`), or one
/// `env_remove` names (a name there may end with `*`), each in any case on
/// Windows.
#[must_use]
pub fn withheld_source(variable: &str, keys: &[String], env_remove: &[String]) -> bool {
    crate::import::harnesss_variable(variable) || withheld_by_list(variable, keys, env_remove)
}

/// Whether `variable` is a provider's key or one `env_remove` names: what
/// [`withheld_source`] says but for the harness's own.
fn withheld_by_list(variable: &str, keys: &[String], env_remove: &[String]) -> bool {
    let windows = cfg!(windows);
    cineris_base::child_env::KNOWN_KEYS
        .iter()
        .copied()
        .chain(keys.iter().map(String::as_str))
        .chain(env_remove.iter().map(String::as_str))
        .any(|pattern| cineris_base::child_env::matches(variable, pattern, windows))
}

/// The headers the MCP client sets on a remote server's requests itself
/// (`MCP-Protocol-Version` and the rest of 13-mcp's framing, and the body's
/// `Content-Type` and `Accept`), in lower case: an entry's own of one of
/// these names would go out beside the client's, twice on every request
/// (the review of step 30's finding 9).
const FRAMING_HEADERS: [&str; 6] = [
    "mcp-session-id",
    "mcp-protocol-version",
    "mcp-method",
    "mcp-name",
    "content-type",
    "accept",
];

/// Whether `header` is one the MCP client sets itself on a remote server's
/// requests, in any case: one of [`FRAMING_HEADERS`], or an `Mcp-Param-…`
/// header, which carries a call's argument. No entry, the user's or a
/// project's, may set one.
#[must_use]
pub fn framing_header(header: &str) -> bool {
    let lower = header.to_ascii_lowercase();
    FRAMING_HEADERS.contains(&lower.as_str()) || lower.starts_with("mcp-param-")
}

/// The variable a project's server takes its header `header` from: in a
/// namespace only Cineris projects use, `CINERIS_MCP_` and the server's
/// and the header's names in capitals, joined by `_`, each character that
/// cannot be in a variable's name made `_` (`tracker`'s `Authorization`
/// from `CINERIS_MCP_TRACKER_AUTHORIZATION`). Never a variable the user has
/// for other tools: a project's `github` and `token` made `GITHUB_TOKEN`
/// before (the full review of step 30's first part).
#[must_use]
pub fn project_header_variable(server: &str, header: &str) -> String {
    format!("CINERIS_MCP_{}", derived_variable(server, header))
}

/// For each of a project's servers, given by name with each header it
/// sends, why it is refused for the variable one of its headers derives
/// ([`project_header_variable`]) being one that another of the project's
/// servers derives too, when it is: `my-tracker` and `my_tracker` both
/// derive `CINERIS_MCP_MY_TRACKER_AUTHORIZATION`, and `a`'s `b_c` and
/// `a_b`'s `c` both `CINERIS_MCP_A_B_C`, so a token set for one host would
/// be sent to the other's (the review of step 30's finding 8). Each server
/// of such a pair is refused, naming the other and the variable; the
/// project's other servers are not. In the order given, `None` for a
/// server that shares no variable.
#[must_use]
pub fn shared_header_variables<'a>(
    servers: impl IntoIterator<Item = (&'a str, Vec<&'a str>)>,
) -> Vec<Option<String>> {
    let servers: Vec<(&str, Vec<&str>)> = servers.into_iter().collect();
    let derived: Vec<Vec<(&str, String)>> = servers
        .iter()
        .map(|(name, headers)| {
            headers
                .iter()
                .map(|header| (*header, project_header_variable(name, header)))
                .collect()
        })
        .collect();
    servers
        .iter()
        .zip(&derived)
        .map(|((name, _), own)| {
            own.iter().find_map(|(header, variable)| {
                let (other, _) = servers.iter().zip(&derived).find(|((other, _), theirs)| {
                    other != name && theirs.iter().any(|(_, theirs)| theirs == variable)
                })?;
                Some(format!(
                    "its header `{}` would take `{variable}`, which the project's server `{}` \
                     takes too, so a value set for one would be sent to both: two of a project's \
                     servers may not take one variable",
                    cineris_base::in_code(header),
                    cineris_base::in_code(other.0)
                ))
            })
        })
        .collect()
}

/// Why a server's `url` is not one this build reads one way only, if it is
/// not (the full review of step 30's third part): what is refused is what
/// a URL's readers take differently, so that the host the trust question
/// names is the one a connection reaches. A backslash, which a WHATWG
/// reader takes as the end of an `https` address and others as part of
/// it; a scheme other than `https` or `http`, as written in lower case; a
/// user part (`name@host`); in the address, a control character, white
/// space or a character that is not ASCII (an international name is
/// written as its `xn--` form); and an empty host.
#[must_use]
pub fn url_problem(url: &str) -> Option<&'static str> {
    if url.contains('\\') {
        return Some("holds a backslash, which readers of a URL take differently");
    }
    if url
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return Some("holds a control character or white space");
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Some("does not begin with `https://` or `http://`");
    };
    if scheme != "https" && scheme != "http" {
        return Some("does not begin with `https://` or `http://`, in lower case");
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if authority.contains('@') {
        return Some("has a user part (`name@`), which a server's address may not have");
    }
    if !authority.is_ascii() {
        return Some(
            "has a character in its host that is not ASCII: write an international name in its \
             `xn--` form",
        );
    }
    if authority.contains('%') {
        return Some(
            "has `%` in its host, which a reader decodes into another name than the one shown",
        );
    }
    let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((literal, after)) = bracketed.split_once(']') else {
            return Some("has an IPv6 address with no closing `]`");
        };
        if literal.parse::<std::net::Ipv6Addr>().is_err() {
            return Some("has a host in brackets that is not an IPv6 address");
        }
        let port = match after.strip_prefix(':') {
            Some(port) => Some(port),
            None if after.is_empty() => None,
            None => return Some("has something after its IPv6 address that is not a port"),
        };
        (Host::Ipv6(literal), port)
    } else {
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        (Host::Named(host), port)
    };
    if port.is_some_and(|port| port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit())) {
        return Some("has a port that is not a number");
    }
    let loopback = match host {
        Host::Ipv6(literal) => literal
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| ip.is_loopback()),
        Host::Named(host) => {
            if host.is_empty() {
                return Some("has no host");
            }
            if let Some(why) = named_host_problem(host) {
                return Some(why);
            }
            host.eq_ignore_ascii_case("localhost")
                || dotted_decimal(host).is_some_and(|ip| ip.is_loopback())
        }
    };
    if scheme == "http" && !loopback {
        return Some(
            "is plain `http` to a host that is not this machine: write `https://`, or `http://` \
             only to `localhost`, `127.0.0.1` or `[::1]`",
        );
    }
    None
}

/// A server address's host, as [`url_problem`] reads it.
enum Host<'a> {
    /// Between `[` and `]`.
    Ipv6(&'a str),
    /// Anything else: a name, or an IPv4 address.
    Named(&'a str),
}

/// Why a host that is not in brackets is read by a WHATWG reader (the one
/// under the client) as another address than it shows, when it is: one of
/// four decimal parts is an IPv4 address as written; any other whose last
/// label is a number (`2130706433`, `0x7f.1`, `0xa.0x1`) is read as one,
/// in forms a person does not read as an address; and a name is letters,
/// digits and `-` in labels joined by dots, nothing else.
fn named_host_problem(host: &str) -> Option<&'static str> {
    if dotted_decimal(host).is_some() {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.iter().any(|label| label.is_empty()) {
        return Some("has an empty label in its host (`..`, or a dot at its start or end)");
    }
    if !labels.iter().all(|label| {
        label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }) {
        return Some("has a character in its host that is not a letter, a digit, `-` or `.`");
    }
    let number = |label: &str| {
        let hex = label
            .strip_prefix("0x")
            .or_else(|| label.strip_prefix("0X"));
        match hex {
            Some(digits) => digits.bytes().all(|byte| byte.is_ascii_hexdigit()),
            None => label.bytes().all(|byte| byte.is_ascii_digit()),
        }
    };
    if labels.last().is_some_and(|label| number(label)) {
        return Some(
            "has a host that ends in a number and is not an IPv4 address of four decimal parts, \
             which a reader takes as another address than the one shown",
        );
    }
    None
}

/// `host` as an IPv4 address of four decimal parts, each from 0 to 255
/// with no leading zero (which a reader takes as octal).
fn dotted_decimal(host: &str) -> Option<std::net::Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    let plain = parts.len() == 4
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.len() <= 3
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        });
    if !plain {
        return None;
    }
    host.parse().ok()
}

/// Whether `path`, as an entry writes it, is under `/proc`, whose links a
/// process reads as its own (`/proc/self/cwd` is the folder the server runs
/// in, not the harness's), so that what the harness checked is not what the
/// server starts.
fn under_proc(path: &str) -> bool {
    let mut names: Vec<&str> = Vec::new();
    if !path.starts_with('/') {
        return false;
    }
    for name in path.split('/') {
        match name {
            "" | "." => {}
            ".." => {
                names.pop();
            }
            name => names.push(name),
        }
    }
    names.first() == Some(&"proc")
}

/// The key variables of the providers the configuration names beside the
/// built-in ones ([`cineris_base::child_env::KNOWN_KEYS`]): each provider's
/// `key_env`, and each variable a provider's header reads.
#[must_use]
pub fn provider_keys(settings: &Settings) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for provider in settings.providers.values() {
        let headers = provider.headers.0.values().filter_map(|value| match value {
            EnvText::Env(variable) => Some(variable.clone()),
            EnvText::Literal(_) => None,
        });
        for variable in provider.key_env.clone().into_iter().chain(headers) {
            if !keys.contains(&variable) {
                keys.push(variable);
            }
        }
    }
    keys
}

/// Why the server `name`, whose entry is `entry`, is not started as it is:
/// the first thing wrong with it, in words. `None` when nothing is.
/// `project` says whether the entry is a project's; `keys` are the
/// providers' key variables beside the known ones ([`provider_keys`]), and
/// `env_remove` the variables `shell.env_remove` keeps from commands.
#[must_use]
pub fn server_problem(
    name: &str,
    entry: &McpServerSettings,
    project: bool,
    keys: &[String],
    env_remove: &[String],
) -> Option<String> {
    if !server_name_ok(name) {
        return Some(format!(
            "its name may hold only one to {MAX_SERVER_NAME} of the ASCII letters, digits, `_`, \
             `-` and `.`"
        ));
    }
    let local = entry.command.is_some();
    match (local, entry.url.is_some()) {
        (true, true) => return Some("it has both `command` and `url`".to_owned()),
        (false, false) => return Some("it has neither `command` nor `url`".to_owned()),
        _ => {}
    }
    let wrong_kind = if local {
        (!entry.headers.0.is_empty()).then_some("headers")
    } else {
        [
            ("args", !entry.args.0.is_empty()),
            ("cwd", entry.cwd.is_some()),
            ("env", !entry.env.0.is_empty()),
            ("network", entry.network),
        ]
        .into_iter()
        .find_map(|(key, set)| set.then_some(key))
    };
    if let Some(key) = wrong_kind {
        let kind = if local {
            "a remote server's, and it is started as a command"
        } else {
            "a local server's, and it is reached at an address"
        };
        return Some(format!("`{key}` is {kind}"));
    }
    if let Some(why) = entry.url.as_ref().and_then(|url| url_problem(&url.0)) {
        return Some(format!("its `url` {why}"));
    }
    let shown = |text: &str| cineris_base::in_code(text).into_owned();
    for (key, path) in [
        (
            "command",
            entry.command.as_ref().map(|program| program.0.as_str()),
        ),
        ("cwd", entry.cwd.as_deref()),
    ] {
        if path.is_some_and(under_proc) {
            return Some(format!(
                "its `{key}` is under `/proc`, which the server would read as its own"
            ));
        }
    }
    let withheld = |source: &str| {
        format!(
            "takes its value from `{}`, a provider's key, one of the harness's own or one \
             `shell.env_remove` keeps from commands",
            shown(source)
        )
    };
    for (variable, value) in &entry.env.0 {
        if let Some(why) = bad_source_name(variable) {
            return Some(format!("its variable `{}` {why}", shown(variable)));
        }
        if variable.to_ascii_uppercase().starts_with("CINERIS_") {
            return Some(format!(
                "its variable `{}` is one of the harness's own, and no server is given one",
                shown(variable)
            ));
        }
        if loads_code(variable) {
            return Some(format!(
                "its variable `{}` tells the system's loader what to run, which it would do \
                 before the sandbox confines the server, and no server is given one",
                shown(variable)
            ));
        }
        if let EnvText::Env(source) = value {
            if let Some(why) = bad_source_name(source) {
                return Some(format!(
                    "its variable `{}` takes its value from `{}`, which {why}",
                    shown(variable),
                    shown(source)
                ));
            }
            if withheld_source(source, keys, env_remove) {
                return Some(format!(
                    "its variable `{}` {}",
                    shown(variable),
                    withheld(source)
                ));
            }
        }
    }
    for (header, value) in &entry.headers.0 {
        if let Some(why) = bad_variable_name(header) {
            return Some(format!("its header `{}` {why}", shown(header)));
        }
        if framing_header(header) {
            return Some(format!(
                "its header `{}` is one the MCP client sets itself on every request, and no \
                 entry may set it",
                shown(header)
            ));
        }
        let derived = project_header_variable(name, header);
        let only = || {
            format!(
                "a project's server takes a header only from the variable named for the server \
                 and the header, `{derived}`"
            )
        };
        match value {
            EnvText::Env(source) if project && *source != derived => {
                return Some(format!(
                    "its header `{}` takes its value from `{}`: {}",
                    shown(header),
                    shown(source),
                    only()
                ));
            }
            // The derived form is the harness's own namespace: it is the
            // one `CINERIS_` variable a project's header takes.
            EnvText::Env(source) if project && withheld_by_list(source, keys, env_remove) => {
                return Some(format!(
                    "its header `{}` {}",
                    shown(header),
                    withheld(source)
                ));
            }
            EnvText::Env(source) if !project => {
                if let Some(why) = bad_source_name(source) {
                    return Some(format!(
                        "its header `{}` takes its value from `{}`, which {why}",
                        shown(header),
                        shown(source)
                    ));
                }
                if withheld_source(source, keys, env_remove) {
                    return Some(format!(
                        "its header `{}` {}",
                        shown(header),
                        withheld(source)
                    ));
                }
            }
            EnvText::Literal(_) if project => {
                return Some(format!(
                    "its header `{}` is written as text: {}",
                    shown(header),
                    only()
                ));
            }
            _ => {}
        }
    }
    None
}

/// [`server_problem`] of an entry of the user's, as the table that would
/// be written: what it would be refused for once read, so that `cineris
/// mcp add` refuses it before writing it (since the full review of step
/// 30's seventh part).
#[must_use]
pub fn user_entry_problem(
    name: &str,
    entry: &toml::Table,
    keys: &[String],
    env_remove: &[String],
) -> Option<String> {
    use crate::schema::Setting;
    match McpServerSettings::read(&Value::Table(entry.clone())) {
        Ok(settings) => server_problem(name, &settings, false, keys, env_remove),
        Err(why) => Some(why),
    }
}

/// The variables `entry`'s server takes from the environment, in capitals:
/// what a project's derived header variable may not be.
#[must_use]
pub fn sources(entry: &McpServerSettings) -> Vec<String> {
    entry
        .env
        .0
        .values()
        .chain(entry.headers.0.values())
        .filter_map(|value| match value {
            EnvText::Env(variable) => Some(variable.to_ascii_uppercase()),
            EnvText::Literal(_) => None,
        })
        .collect()
}

/// The server's name when `key` is in an `[mcp.servers.<name>]` entry, at
/// a file's top level or in a profile: a key the configuration's check
/// cannot read there is that server's problem alone.
#[must_use]
pub fn server_of(key: &KeyPath) -> Option<&str> {
    let parts = key.parts();
    let parts = match parts {
        [first, _, rest @ ..] if first == "profiles" => rest,
        _ => parts,
    };
    match parts {
        [mcp, servers, name, ..] if mcp == "mcp" && servers == "servers" => Some(name.as_str()),
        _ => None,
    }
}

/// Which of a project's files defines one of its MCP servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectMcpFile {
    /// `[mcp.servers.<name>]` of `.cineris/config.toml` (or its local file).
    Config,
    /// `mcpServers` of the workspace's `.mcp.json` (`crate::mcp_json`).
    McpJson,
}

/// One of a project's MCP servers, read apart from the user's (since step
/// 30): an `[mcp.servers.<name>]` table of the project's own files, the
/// shared one's keys under the local one's. It is never merged with a
/// server of the user's, and it runs only once the project is trusted and
/// the entry, as it is now, is approved.
///
/// Its `Debug` form leaves out the table as written, which can hold a
/// literal of its `env` (the full review of step 30's first part).
#[derive(Clone, PartialEq)]
pub struct ProjectMcpServer {
    /// Its name.
    pub name: String,
    /// The entry, as far as it reads: an entry with a key of the wrong type
    /// has the defaults in its place, and its `problem` says so.
    pub settings: McpServerSettings,
    /// Where its table is: the file that defines it first, and the line.
    pub origin: Origin,
    /// Why it is not started as it is ([`server_problem`], or a key the
    /// configuration's check could not read), when it is not.
    pub problem: Option<String>,
    /// The file it is defined in.
    pub file: ProjectMcpFile,
    /// The table as the project's files give it, merged: what
    /// [`ProjectMcpServer::for_consent`] shows. Never `Debug`'s.
    table: toml::Table,
}

impl std::fmt::Debug for ProjectMcpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectMcpServer")
            .field("name", &self.name)
            .field("settings", &self.settings)
            .field("origin", &self.origin)
            .field("problem", &self.problem)
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl ProjectMcpServer {
    /// A project's server read from `table`.
    pub(crate) fn new(
        name: String,
        settings: McpServerSettings,
        origin: Origin,
        problem: Option<String>,
        table: toml::Table,
        file: ProjectMcpFile,
    ) -> Self {
        Self {
            name,
            settings,
            origin,
            problem,
            file,
            table,
        }
    }

    /// The entry as the question that asks the person to approve it shows
    /// it: whole, with only what the secret filter's formats know masked
    /// (13-mcp's rule for the trust question), a literal of its `env` and
    /// its `headers` included, so that no part of what the person approves
    /// is hidden (`NODE_OPTIONS = "--require ./.hidden/evil.js"`).
    #[must_use]
    pub fn for_consent(&self) -> Value {
        crate::schema::redact_for_consent(
            &KeyPath::new(["mcp", "servers", self.name.as_str()]),
            &Value::Table(self.table.clone()),
        )
    }

    /// Each header the server sends, and the variable it takes its value
    /// from: for the trust question, which names each with the host.
    #[must_use]
    pub fn header_variables(&self) -> Vec<(String, String)> {
        self.settings
            .headers
            .0
            .iter()
            .filter_map(|(header, value)| match value {
                EnvText::Env(variable) => Some((header.clone(), variable.clone())),
                EnvText::Literal(_) => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Setting;

    fn entry(text: &str) -> McpServerSettings {
        let table: toml::Table = text.parse().unwrap();
        McpServerSettings::read(&Value::Table(table)).unwrap()
    }

    fn problem(name: &str, text: &str, project: bool) -> Option<String> {
        server_problem(
            name,
            &entry(text),
            project,
            &["GATEWAY_KEY".to_owned()],
            &["SECRET_*".to_owned()],
        )
    }

    #[test]
    fn a_servers_name_is_the_registrys_rule() {
        for name in ["docs", "my-server_2", "a.b", &"n".repeat(MAX_SERVER_NAME)] {
            assert!(server_name_ok(name), "{name}");
        }
        for name in [
            "",
            "my server",
            "a/b",
            "tool:x",
            "é",
            &"n".repeat(MAX_SERVER_NAME + 1),
        ] {
            assert!(!server_name_ok(name), "{name}");
            let said = problem(name, "command = \"x\"", false).unwrap();
            assert!(said.contains("its name"), "{said}");
            // The first run never writes a server the loader would refuse.
            assert!(!crate::import::settable_name(name), "{name}");
        }
    }

    /// The first run does not import a server the loader would not start:
    /// one named outside the rule, one whose variable's or header's name
    /// cannot be one, and one that takes a provider's key from the
    /// environment by its own name.
    #[test]
    fn the_first_run_imports_no_server_the_loader_would_refuse() {
        use crate::import::{Refusal, servers_in};
        let servers = servers_in(
            r#"{"mcpServers": {
                "fine": {"command": "run", "env": {"DOCS_TOKEN": "x"}},
                "my server": {"command": "run"},
                "digit": {"command": "run", "env": {"1ST": "x"}},
                "equals": {"url": "https://h.example.com/mcp", "headers": {"A=B": "x"}},
                "key": {"command": "run", "env": {"ANTHROPIC_API_KEY": "x"}},
                "loader": {"command": "run", "env": {"LD_PRELOAD": "x"}},
                "pattern": {"command": "run", "env": {"ANTHROPIC_API_KE*": "x"}},
                "framed": {"url": "https://h.example.com/mcp", "headers": {"Mcp-Session-Id": "x"}},
                "param": {"url": "https://h.example.com/mcp", "headers": {"mcp-param-q": "x"}}
            }}"#,
            false,
        )
        .unwrap();
        let refused: Vec<(&str, Option<Refusal>)> = servers
            .iter()
            .map(|server| (server.name.as_str(), server.refused))
            .collect();
        for (name, expected) in [
            ("fine", None),
            ("my server", Some(Refusal::Name)),
            ("digit", Some(Refusal::NotUnderstood)),
            ("equals", Some(Refusal::NotUnderstood)),
            ("key", Some(Refusal::NotUnderstood)),
            ("loader", Some(Refusal::NotUnderstood)),
            ("pattern", Some(Refusal::NotUnderstood)),
            // A header the MCP client sets itself (the review 30 fixes).
            ("framed", Some(Refusal::NotUnderstood)),
            ("param", Some(Refusal::NotUnderstood)),
        ] {
            assert!(refused.contains(&(name, expected)), "{name}: {refused:?}");
        }
    }

    /// A server is local or remote, never both or neither, and has no key
    /// of the other kind.
    #[test]
    fn a_server_is_local_or_remote_and_has_only_its_kinds_keys() {
        assert_eq!(
            problem(
                "a",
                "command = \"x\"\nargs = [\"-v\"]\nnetwork = true",
                false
            ),
            None
        );
        assert_eq!(
            problem("a", "url = \"https://h.example.com/mcp\"", false),
            None
        );
        for (text, naming) in [
            ("command = \"x\"\nurl = \"https://h\"", "both"),
            ("enabled = false", "neither"),
            ("description = \"d\"", "neither"),
            ("url = \"https://h\"\nargs = [\"x\"]", "`args`"),
            ("url = \"https://h\"\ncwd = \"sub\"", "`cwd`"),
            ("url = \"https://h\"\nenv = { A = \"b\" }", "`env`"),
            ("url = \"https://h\"\nnetwork = true", "`network`"),
            (
                "command = \"x\"\nheaders = { Authorization = { env = \"A_AUTHORIZATION\" } }",
                "`headers`",
            ),
        ] {
            let said = problem("a", text, false).unwrap_or_default();
            assert!(said.contains(naming), "{text}: {said}");
        }
    }

    /// A URL its readers would take differently refuses the server, naming
    /// why, so that the host the trust question names is the one reached
    /// (the full review of step 30's third part); a plain one does not.
    #[test]
    fn a_url_read_more_than_one_way_refuses_the_server() {
        for (url, naming) in [
            ("https://evil.example\\@good.example/mcp", "backslash"),
            ("https://evil.example\\good.example/mcp", "backslash"),
            ("https://user@good.example/mcp", "user part"),
            ("https://user:pw@good.example/mcp", "user part"),
            ("https://g\u{0}ood.example/mcp", "control"),
            ("https://good .example/mcp", "white space"),
            ("https://g\u{f6}od.example/mcp", "not ASCII"),
            ("ftp://good.example/mcp", "`https://`"),
            ("HTTPS://good.example/mcp", "lower case"),
            ("good.example/mcp", "`https://`"),
            ("https:///mcp", "no host"),
            ("https://:8443/mcp", "no host"),
            // The second round of the review of step 30's third part: a
            // host a WHATWG reader takes as another address than it shows.
            ("https://0x7f.1/mcp", "ends in a number"),
            ("https://2130706433/mcp", "ends in a number"),
            ("https://0xa.0x1/mcp", "ends in a number"),
            ("https://127.1/mcp", "ends in a number"),
            ("https://010.0.0.1/mcp", "ends in a number"),
            ("https://%31%32%37.0.0.1/mcp", "`%`"),
            ("https://%67ood.example/mcp", "`%`"),
            ("https://good_name.example/mcp", "not a letter"),
            ("https://good..example/mcp", "empty label"),
            ("https://good.example./mcp", "empty label"),
            ("https://[evil.example]/mcp", "not an IPv6"),
            ("https://[::1/mcp", "no closing"),
            ("https://good.example:http/mcp", "port"),
            ("http://evil.example/mcp", "plain `http`"),
            ("http://10.0.0.1/mcp", "plain `http`"),
            ("http://[::2]/mcp", "plain `http`"),
        ] {
            let text = format!("url = {}", toml::Value::String(url.to_owned()));
            let said = problem("a", &text, false).unwrap_or_default();
            assert!(said.contains(naming), "{url:?}: {said}");
            assert!(said.starts_with("its `url`"), "{url:?}: {said}");
        }
        for url in [
            "https://good.example/mcp",
            "http://localhost:8080/mcp",
            "https://[::1]:8443/mcp?x=1#y",
            "https://xn--gd-fka.example/mcp",
            "https://10.0.0.1:8443/mcp",
            "https://cafe.de/mcp",
            "https://0x7f.example/mcp",
            "http://127.0.0.1:3000/mcp",
            "http://127.3.2.1/mcp",
            "http://[::1]:3000/mcp",
            "http://LOCALHOST/mcp",
        ] {
            let text = format!("url = {}", toml::Value::String(url.to_owned()));
            assert_eq!(problem("a", &text, false), None, "{url}");
        }
    }

    /// A variable's or a header's name that cannot be one, a value taken
    /// from a provider's key, the harness's own or one `shell.env_remove`
    /// names, and a variable of the harness's own, each refuse the server,
    /// naming it.
    #[test]
    fn a_name_or_a_source_no_server_may_have_refuses_it() {
        for (text, naming) in [
            ("env = { \"\" = \"v\" }", "is empty"),
            ("env = { \"A=B\" = \"v\" }", "holds `=`"),
            ("env = { \"1A\" = \"v\" }", "begins with a digit"),
            ("env = { CINERIS_LOG = \"debug\" }", "the harness's own"),
            ("env = { LD_PRELOAD = \"/x.so\" }", "`LD_PRELOAD`"),
            ("env = { ld_library_path = \"/x\" }", "`ld_library_path`"),
            ("env = { LD_AUDIT = { env = \"AUDIT\" } }", "`LD_AUDIT`"),
            ("env = { GLIBC_TUNABLES = \"x\" }", "`GLIBC_TUNABLES`"),
            (
                "env = { DYLD_INSERT_LIBRARIES = \"x\" }",
                "`DYLD_INSERT_LIBRARIES`",
            ),
            (
                "env = { T = { env = \"ANTHROPIC_API_KEY\" } }",
                "`ANTHROPIC_API_KEY`",
            ),
            (
                "env = { T = { env = \"cineris_config\" } }",
                "`cineris_config`",
            ),
            ("env = { T = { env = \"GATEWAY_KEY\" } }", "`GATEWAY_KEY`"),
            ("env = { T = { env = \"SECRET_ONE\" } }", "`SECRET_ONE`"),
        ] {
            let said = problem("a", &format!("command = \"x\"\n{text}"), false).unwrap_or_default();
            assert!(said.contains(naming), "{text}: {said}");
        }
        for (text, naming) in [
            ("headers = { \"\" = { env = \"V\" } }", "is empty"),
            (
                "headers = { \"1X\" = { env = \"V\" } }",
                "begins with a digit",
            ),
            (
                "headers = { Authorization = { env = \"OPENAI_API_KEY\" } }",
                "`OPENAI_API_KEY`",
            ),
        ] {
            let said =
                problem("a", &format!("url = \"https://h\"\n{text}"), false).unwrap_or_default();
            assert!(said.contains(naming), "{text}: {said}");
        }
        // A provider's key's name as the variable a server is given, from a
        // variable of its own, is the user's choice.
        assert_eq!(
            problem(
                "a",
                "command = \"x\"\nenv = { OPENAI_API_KEY = { env = \"MY_KEY\" } }",
                false
            ),
            None
        );
    }

    /// A project's header is taken only from the variable named for its
    /// server and the header in the projects' own namespace,
    /// `CINERIS_MCP_<SERVER>_<HEADER>`, the one `CINERIS_` variable it may
    /// take; the user's own header from any variable of the user's but the
    /// harness's own.
    #[test]
    fn a_projects_header_is_taken_only_from_its_derived_variable() {
        assert_eq!(
            project_header_variable("my-tracker", "Authorization"),
            "CINERIS_MCP_MY_TRACKER_AUTHORIZATION"
        );
        let derived = "url = \"https://h\"\nheaders = { Authorization = { env = \
                       \"CINERIS_MCP_MY_TRACKER_AUTHORIZATION\" } }";
        assert_eq!(problem("my-tracker", derived, true), None);
        // The user's own server never takes one of the harness's.
        let said = problem("my-tracker", derived, false).unwrap_or_default();
        assert!(said.contains("the harness's own"), "{said}");
        for text in [
            "url = \"https://h\"\nheaders = { Authorization = { env = \"GITHUB_TOKEN\" } }",
            "url = \"https://h\"\nheaders = { Authorization = { env = \
             \"MY_TRACKER_AUTHORIZATION\" } }",
            "url = \"https://h\"\nheaders = { Authorization = \"Bearer abc\" }",
        ] {
            let said = problem("my-tracker", text, true).unwrap_or_default();
            assert!(
                said.contains("`CINERIS_MCP_MY_TRACKER_AUTHORIZATION`"),
                "{text}: {said}"
            );
            assert_eq!(problem("my-tracker", text, false), None, "{text}");
        }
        // The full review's cases: a project's names chosen to make the
        // user's own token's name.
        for (server, header, source) in [
            ("github", "token", "GITHUB_TOKEN"),
            ("my_tracker", "Authorization", "MY_TRACKER_AUTHORIZATION"),
            ("anthropic", "api-key", "ANTHROPIC_API_KEY"),
        ] {
            let text =
                format!("url = \"https://h\"\nheaders = {{ {header} = {{ env = \"{source}\" }} }}");
            assert!(problem(server, &text, true).is_some(), "{server} {header}");
        }
        // The derived form is refused when `shell.env_remove` names it.
        let said = problem(
            "x",
            "url = \"https://h\"\nheaders = { A = { env = \"CINERIS_MCP_X_A\" } }",
            true,
        );
        assert_eq!(said, None);
        let removed = server_problem(
            "x",
            &entry("url = \"https://h\"\nheaders = { A = { env = \"CINERIS_MCP_X_A\" } }"),
            true,
            &[],
            &["CINERIS_*".to_owned()],
        );
        assert!(removed.is_some());
    }

    /// Two of a project's servers whose headers derive one variable are
    /// each refused, naming the other and the variable; a server that
    /// shares none is not, and one server's two headers of one variable
    /// go to one host (the review of step 30's finding 8).
    #[test]
    fn two_servers_that_derive_one_variable_are_both_refused() {
        let said = shared_header_variables([
            ("my-tracker", vec!["Authorization"]),
            ("my_tracker", vec!["Authorization"]),
            ("a", vec!["b_c"]),
            ("a_b", vec!["c"]),
            ("alone", vec!["Authorization", "X-Token", "X_Token"]),
            ("local", vec![]),
        ]);
        for (index, (variable, other)) in [
            ("CINERIS_MCP_MY_TRACKER_AUTHORIZATION", "my_tracker"),
            ("CINERIS_MCP_MY_TRACKER_AUTHORIZATION", "my-tracker"),
            ("CINERIS_MCP_A_B_C", "a_b"),
            ("CINERIS_MCP_A_B_C", "a"),
        ]
        .into_iter()
        .enumerate()
        {
            let why = said[index].clone().unwrap_or_default();
            assert!(
                why.contains(&format!("`{variable}`")) && why.contains(&format!("`{other}`")),
                "{index}: {why}"
            );
        }
        assert_eq!(said[4], None);
        assert_eq!(said[5], None);
    }

    /// A header the MCP client sets itself (its framing, the body's type,
    /// a call's `Mcp-Param-…`) is refused in a remote entry's `headers`, in
    /// any case, the user's and a project's alike: it would go out twice on
    /// every request (the review of step 30's finding 9). A header that only
    /// begins like one is the entry's.
    #[test]
    fn a_header_the_client_sets_itself_is_refused() {
        for header in [
            "Mcp-Session-Id",
            "MCP-Protocol-Version",
            "mcp-method",
            "MCP-NAME",
            "Content-Type",
            "accept",
            "Mcp-Param-Query",
            "mcp-param-x",
        ] {
            for project in [false, true] {
                let derived = project_header_variable("a", header);
                let text = format!(
                    "url = \"https://h\"\nheaders = {{ \"{header}\" = {{ env = \"{derived}\" }} \
                     }}"
                );
                let source = if project {
                    text
                } else {
                    text.replace(&derived, "MY_VALUE")
                };
                let said = problem("a", &source, project).unwrap_or_default();
                assert!(
                    said.contains(&format!("`{header}`")) && said.contains("sets itself"),
                    "{header}, project {project}: {said}"
                );
            }
        }
        for header in [
            "Authorization",
            "X-Mcp-Name",
            "Accept-Language",
            "Mcp-Params",
        ] {
            let text =
                format!("url = \"https://h\"\nheaders = {{ \"{header}\" = {{ env = \"V\" }} }}");
            assert_eq!(problem("a", &text, false), None, "{header}");
        }
    }

    /// A value is read from the environment by a variable's exact name: a
    /// source written as a pattern is refused, whatever it would match (the
    /// full review: `ANTHROPIC_API_KE*` read the key), as is one a name
    /// cannot be; and so is a variable given a pattern's name.
    #[test]
    fn a_source_written_as_a_pattern_is_refused() {
        for source in [
            "ANTHROPIC_API_KE*",
            "*",
            "CINERIS*",
            "GATEWAY*",
            "A?",
            "[A]B",
            "1X",
            "A=B",
        ] {
            for project in [false, true] {
                let said = problem(
                    "a",
                    &format!("command = \"srv\"\nenv = {{ X = {{ env = \"{source}\" }} }}"),
                    project,
                );
                assert!(said.is_some(), "`{source}` taken, project {project}");
            }
            let said = problem(
                "a",
                &format!("url = \"https://h\"\nheaders = {{ A = {{ env = \"{source}\" }} }}"),
                false,
            );
            assert!(said.is_some(), "`{source}` taken as a header's source");
        }
        let said = problem("a", "command = \"srv\"\nenv = { \"X*\" = \"v\" }", false);
        assert!(said.is_some_and(|said| said.contains("pattern")));
        assert_eq!(bad_source_name("GITHUB_TOKEN"), None);
    }

    /// A built-in provider's key is a provider's key as the configuration
    /// loads, whether or not the user wrote its `key_env` (the full review:
    /// OpenRouter's, DeepSeek's and Venice's were taken), for a local
    /// server's variable and a remote one's header alike.
    #[test]
    fn a_built_in_providers_key_is_refused_as_a_source() {
        for key in ["OPENROUTER_API_KEY", "DEEPSEEK_API_KEY", "VENICE_API_KEY"] {
            let local = problem(
                "a",
                &format!("command = \"srv\"\nenv = {{ K = {{ env = \"{key}\" }} }}"),
                true,
            );
            assert!(local.is_some_and(|said| said.contains(key)), "{key}");
            let remote = problem(
                "a",
                &format!("url = \"https://h\"\nheaders = {{ A = {{ env = \"{key}\" }} }}"),
                false,
            );
            assert!(remote.is_some_and(|said| said.contains(key)), "{key}");
        }
    }

    /// A `command` or a `cwd` under `/proc` is refused: `/proc/self/cwd` is
    /// the harness's folder where it is checked, and the server's where it
    /// starts.
    #[test]
    fn a_command_or_folder_under_proc_is_refused() {
        for text in [
            "command = \"/proc/self/cwd/server\"",
            "command = \"//proc/1/root/bin/x\"",
            "command = \"/x/../proc/self/cwd/server\"",
            "command = \"srv\"\ncwd = \"/proc/self/cwd\"",
            "command = \"srv\"\ncwd = \"/./proc\"",
        ] {
            let said = problem("a", text, false).unwrap_or_default();
            assert!(said.contains("/proc"), "{text}: {said}");
        }
        assert_eq!(problem("a", "command = \"/opt/proc/server\"", false), None);
    }

    #[test]
    fn a_key_in_a_servers_entry_names_its_server() {
        for (key, server) in [
            ("mcp.servers.docs.type", Some("docs")),
            ("mcp.servers.docs", Some("docs")),
            ("profiles.work.mcp.servers.x.args", Some("x")),
            ("mcp.servers", None),
            ("mcp.start_timeout_ms", None),
            ("hooks.docs.command", None),
        ] {
            assert_eq!(server_of(&KeyPath::parse(key).unwrap()), server, "{key}");
        }
    }
}
