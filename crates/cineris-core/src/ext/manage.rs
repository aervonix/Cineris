//! Managing extensions from the command line: `cineris ext list`,
//! `inspect`, `disable`, `remove` and `add <path>` (since step 28's third
//! pull request; `docs/architecture/12-extensions.md`, "As built in step 28:
//! managing extensions"), and what `extensions/status` says of a session's.
//!
//! Each standing is the one a session would give (the table in 12, "As
//! built in step 28's second pull request"), judged from the same stores:
//! the user's pins in `pins.toml`, a project's in `trust.toml`, and what each
//! registered as the registration cache keeps it. Nothing here runs an
//! extension but `add`'s one evaluation, before the person's question, so
//! that what it registers is shown with the rest (the early review of step
//! 28's third pull request, M2).
//!
//! **`add` pins what it showed.** The folder is read once, through handles
//! that follow no link (`Snapshot::read_unfollowed`), within discovery's
//! caps, and its manifest read strictly; that snapshot is evaluated, and the
//! person is shown its manifest in words, what it registers, the text it
//! adds to the system prompt and every file; on a yes that snapshot, and
//! never a second read of the source (which may be a folder the model can
//! write), is written into `<config dir>/extensions/<name>`, pinned, and the
//! registration evaluated kept in the cache.
//!
//! These block on the file system, and run on the command line's main
//! thread, outside the core's runtime, as the rest of the core's management
//! does; `add`'s evaluation is a future, on a runtime the caller makes.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "these run on the binary's main thread, for a subcommand, and never on the core thread"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cineris_base::{ContentHash, in_code, same_location, visible};
use cineris_config::schema::Effect;
use cineris_ext::cache::{Cache, Entry, RegistrationCache};
use cineris_ext::discover::{self, Discovered, Root};
use cineris_ext::folder::Snapshot;
use cineris_ext::manifest::Manifest;
use cineris_ext::source::Source;
use cineris_policy::signed::{PersonKey, Verifier};
use cineris_policy::{Definition, PinChange, PinError, PinStore, ProjectTrust, UserPin, UserPins};
use cineris_protocol::ErrorKind;
use cineris_protocol::methods::TrustResourceKind;

use super::found::{UserNames, definition, in_words_where, prompt_shown, shown_path};
use crate::core::{Core, OpError, error};
use crate::manage::Project;

/// How an extension stands, as a session would judge it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExtensionStanding {
    /// Approved at the hash it is found at: a session loads it.
    Approved,
    /// Approved at another hash: changed since, and not loaded until it is
    /// approved again; its gating hooks hold, failing.
    Changed,
    /// Never approved: not loaded.
    NotApproved,
    /// The user turned it off (`[extensions.<name>] enabled = false`): not
    /// loaded, nothing said or asked.
    TurnedOff,
    /// The store that holds its approval cannot be read, as the text says:
    /// not loaded.
    Unjudged(String),
    /// A project's of a name the user's folder of extensions takes: not
    /// used, as the text says.
    NotUsed(String),
    /// A project's, and the project is not trusted: nothing of it is used.
    ProjectNotTrusted,
    /// Pinned, and its folder is gone: its gating hooks hold, failing,
    /// until it is turned off or removed.
    Gone,
    /// Its folder was found and could not be taken, as the text says.
    LeftOut(String),
    /// Held beside approvals that count: named by the store, approved by
    /// nothing the person's key signed, kept only for its gates (the full review
    /// of the signed approvals). Not loaded, found or not, and its gating
    /// hooks hold, failing, until it is approved again or its approval is
    /// taken away.
    Held,
}

impl ExtensionStanding {
    /// The standing in words, for a line of a listing.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            #[cfg(feature = "scripts")]
            Self::Approved => "approved: a session loads it".to_owned(),
            // Nothing is loaded without the script engine.
            #[cfg(not(feature = "scripts"))]
            Self::Approved => format!(
                "approved, and not loaded: {}",
                super::without_engine::NO_SCRIPT_ENGINE
            ),
            Self::Changed => "changed since you approved it: not loaded, and its gating \
                              hooks hold, failing, until you approve it again or turn it off"
                .to_owned(),
            Self::NotApproved => "not approved: not loaded".to_owned(),
            Self::TurnedOff => "turned off in your configuration: not loaded".to_owned(),
            Self::Unjudged(why) => format!("cannot be judged: {why}"),
            Self::NotUsed(why) => format!("not used: {why}"),
            Self::ProjectNotTrusted => {
                "the project is not trusted: nothing of it is looked at in a session".to_owned()
            }
            Self::Gone => "its folder is gone, and its pin stands: its gating hooks hold, \
                           failing, until you turn it off or remove it"
                .to_owned(),
            Self::LeftOut(why) => format!("left out: {why}"),
            // Never said to have been approved (the second review of the
            // signed approvals, finding 1).
            Self::Held => format!(
                "held, not loaded: {}. Its gating hooks hold, failing, until it is taken away",
                crate::person::HELD_UNSIGNED
            ),
        }
    }
}

/// What an extension registered, as the registration cache keeps it: the
/// names of its tools and commands, and each hook's event and tools.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registered {
    /// Its tools' names.
    pub tools: Vec<String>,
    /// Its commands' names.
    pub commands: Vec<String>,
    /// Its hooks, each its event and, for a tool event, the tools it is on.
    pub hooks: Vec<String>,
}

impl Registered {
    fn of(entry: &Entry) -> Self {
        let registration = &entry.registration;
        Self {
            tools: registration
                .tools
                .iter()
                .map(|tool| tool.name.clone())
                .collect(),
            commands: registration
                .commands
                .iter()
                .map(|command| command.name.clone())
                .collect(),
            hooks: registration
                .hooks
                .iter()
                .map(|hook| {
                    if hook.tools.is_empty() {
                        hook.event.clone()
                    } else {
                        format!("{} on {}", hook.event, hook.tools.join(", "))
                    }
                })
                .collect(),
        }
    }
}

/// One extension, as `cineris ext list` and `inspect` show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionListed {
    /// The user's own, or the project's.
    pub source: Source,
    /// Its name: its folder's.
    pub name: String,
    /// Its folder as the user is shown it (under `~`, or relative to the
    /// workspace), escaped as code: `None` when it is gone.
    pub folder: Option<String>,
    /// The hash of its folder read whole, when it was.
    pub hash: Option<ContentHash>,
    /// How it stands.
    pub standing: ExtensionStanding,
    /// Its pin, when it has one: the hash and when it was pinned.
    pub pin: Option<(ContentHash, String)>,
    /// What it registered, as the cache keeps it: at the hash found, or else
    /// at its pin's.
    pub registered: Option<Registered>,
    /// What its manifest lets it do, in words, as an approval shows it.
    pub words: Option<String>,
    /// The whole text it adds to the system prompt, quoted and escaped as
    /// an approval shows it, when its folder was read and it adds one (the
    /// full review of step 28, its finding 16).
    pub prompt: Option<String>,
}

/// Every extension `cineris ext list` shows: the user's and the current
/// workspace's project's, trusted or not, with what could not be read, and
/// the skills found and left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionsListing {
    /// The extensions, the user's first, each source's by name.
    pub extensions: Vec<ExtensionListed>,
    /// Whether the project is trusted (in the store): its extensions are
    /// looked at by its sessions only then.
    pub project_trusted: bool,
    /// What could not be read, each a sentence: a store of approvals, the
    /// registration cache, a folder of extensions.
    pub problems: Vec<String>,
    /// The skills found, each its name and its path as shown.
    pub skills: Vec<(String, String)>,
    /// The skills left out, each its path as shown and why.
    pub skills_left_out: Vec<(String, String)>,
}

/// What [`judged`] takes.
pub(crate) struct Judging<'a> {
    pub(crate) user: Option<&'a Discovered>,
    pub(crate) project: Option<&'a Discovered>,
    pub(crate) project_trusted: bool,
    pub(crate) pins: Result<&'a UserPins, String>,
    /// Every pin of the user's, signed or not, while their pins do not count
    /// (`pins` is an error): what restricts, so that one gone or left out
    /// holds its gates as it does while they count (the review of the
    /// permission path). Empty while they count, or cannot be read.
    pub(crate) pins_held: &'a [UserPin],
    pub(crate) trust: Result<&'a ProjectTrust, String>,
    pub(crate) for_the_run: &'a [Definition],
    pub(crate) disabled: &'a [String],
    pub(crate) cache: Option<&'a Cache>,
    pub(crate) confined: bool,
}

impl<'a> Judging<'a> {
    /// The hash of what `source`'s `name` registered, as its pin carries it
    /// under a signature that counts with the session's key: the user's
    /// pins that count, or a trusted project's signed entry. `None` where
    /// the pin carries none (every pin made before `ext add` bound it, and
    /// every project's extension approved through the trust question), for
    /// one approved for this session alone by a yes the store could not
    /// keep, and wherever the pins or the entry do not count.
    pub(crate) fn signed_registration(&self, source: Source, name: &str) -> Option<ContentHash> {
        match source {
            Source::User => {
                self.pins
                    .as_ref()
                    .ok()?
                    .get(&TrustResourceKind::Extension, name)?
                    .registration
            }
            Source::Project
                if self.project_trusted
                    && !self.for_the_run.iter().any(|run| {
                        run.kind == TrustResourceKind::Extension && run.name == name
                    }) =>
            {
                self.trust
                    .as_ref()
                    .ok()?
                    .registration(&TrustResourceKind::Extension, name)
            }
            Source::Project => None,
        }
    }

    /// The registration cache's entry of `source`'s `name` at the folder's
    /// `hash`, only where the entry is the registration its pin signed
    /// ([`signed_registration`](Self::signed_registration)): an entry the
    /// person's key did not sign is not known, whatever the cache holds (a
    /// forged one could drop a gate, or change the tools).
    pub(crate) fn signed_entry(
        &self,
        source: Source,
        name: &str,
        hash: ContentHash,
    ) -> Option<&'a Entry> {
        signed_entry(
            self.cache,
            &hash,
            name,
            self.signed_registration(source, name),
        )
    }
}

/// The entry `cache` keeps of `name` at the folder's `hash`, only where
/// its hash ([`Entry::hash`]) is `registration`, the one the extension's
/// pin carries under the person's signature. With no registration signed,
/// none.
pub(crate) fn signed_entry<'a>(
    cache: Option<&'a Cache>,
    hash: &ContentHash,
    name: &str,
    registration: Option<ContentHash>,
) -> Option<&'a Entry> {
    let registration = registration?;
    cache?
        .get(hash)
        .filter(|entry| entry.name == name && entry.hash() == registration)
}

/// A left-out folder's name, when it is an extension's folder directly in a
/// root that was looked in, and not a note of a root's own.
fn left_out_name(discovered: &Discovered, folder: &Path) -> Option<String> {
    let parent = folder.parent()?;
    if !discovered
        .roots
        .iter()
        .any(|(_, root)| same_location(root, parent))
    {
        return None;
    }
    folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// How each extension found, left out or pinned stands, as a session would
/// judge it, in the order of a listing.
pub(crate) fn judged(judging: &Judging<'_>) -> Vec<ExtensionListed> {
    let users = UserNames::of(judging.user);
    let mut out = Vec::new();
    // What it registered, as the cache keeps it, only at the registration
    // its pin signed: otherwise not known (the signed approvals' binding of
    // the registration).
    let registered = |source: Source, hash: Option<ContentHash>, name: &str| {
        judging
            .signed_entry(source, name, hash?)
            .map(Registered::of)
    };
    for (source, discovered) in [
        (Source::User, judging.user),
        (Source::Project, judging.project),
    ] {
        let Some(discovered) = discovered else {
            continue;
        };
        let mut seen: Vec<String> = Vec::new();
        for found in discovered
            .found
            .iter()
            .filter(|found| found.source == source)
        {
            let name = found.manifest.name.clone();
            let definition = definition(found);
            let pin = match (source, &judging.pins, &judging.trust) {
                (Source::User, Ok(pins), _) => pins
                    .get(&TrustResourceKind::Extension, &name)
                    .map(|pin| (pin.hash, pin.at.as_str().to_owned())),
                // The session's approval first, whether or not the trust
                // store can be read, as the session's finding looks.
                (Source::Project, _, trust) => judging
                    .for_the_run
                    .iter()
                    .find(|run| run.kind == TrustResourceKind::Extension && run.name == name)
                    .map(|run| (run.hash, "for this session".to_owned()))
                    .or_else(|| {
                        trust
                            .as_ref()
                            .ok()?
                            .pinned_of(&TrustResourceKind::Extension)
                            .into_iter()
                            .find(|(pinned, _)| *pinned == name)
                            .map(|(_, hash)| (hash, "with the project's trust".to_owned()))
                    }),
                _ => None,
            };
            let standing = match source {
                Source::User if judging.disabled.contains(&name) => ExtensionStanding::TurnedOff,
                Source::User => match &judging.pins {
                    Err(why) => ExtensionStanding::Unjudged(why.clone()),
                    Ok(pins) => held_or(
                        pins.standing(&definition),
                        pins.unsigned_of(&TrustResourceKind::Extension, &name)
                            .is_some(),
                    ),
                },
                Source::Project if users.takes(&name) && owns(judging, &users, &name) => {
                    ExtensionStanding::NotUsed(
                        "a folder of your own extensions has its name, and the name is yours"
                            .to_owned(),
                    )
                }
                // The name is not the user's by their key: not used, and its
                // gates held, as an approved one not loaded holds them (the
                // full review of the signed approvals).
                Source::Project if users.takes(&name) => ExtensionStanding::NotUsed(
                    "a folder of your own extensions has its name, and your own extension of \
                     that name is not approved with your key: its gating hooks hold, failing, \
                     if it is approved"
                        .to_owned(),
                ),
                Source::Project if !judging.project_trusted => ExtensionStanding::ProjectNotTrusted,
                // Approved for this session by a yes the store could not
                // keep: so whether or not the store can be read now, as the
                // session's finding judges it, which loads it.
                Source::Project if judging.for_the_run.contains(&definition) => {
                    ExtensionStanding::Approved
                }
                Source::Project => match &judging.trust {
                    Err(why) => ExtensionStanding::Unjudged(why.clone()),
                    Ok(trust) => held_or(
                        trust.standing(&definition),
                        trust
                            .unsigned(&TrustResourceKind::Extension)
                            .iter()
                            .any(|(held, _)| *held == name),
                    ),
                },
            };
            let hash = found.snapshot.hash();
            out.push(ExtensionListed {
                source,
                registered: registered(source, Some(hash), &name)
                    .or_else(|| registered(source, pin.as_ref().map(|pin| pin.0), &name)),
                words: Some(in_words_where(
                    &found.manifest,
                    judging.confined,
                    source == Source::Project,
                )),
                prompt: prompt_shown(&found.manifest, &found.snapshot),
                folder: Some(found.shown.clone()),
                hash: Some(hash),
                standing,
                pin,
                name: name.clone(),
            });
            seen.push(name);
        }
        for left in discovered
            .left_out
            .iter()
            .filter(|left| left.source == source)
        {
            let Some(name) = left_out_name(discovered, &left.folder) else {
                continue;
            };
            if seen.contains(&name) {
                continue;
            }
            out.push(ExtensionListed {
                source,
                folder: Some(left.shown.clone()),
                hash: None,
                standing: ExtensionStanding::LeftOut(left.reason.clone()),
                pin: None,
                registered: None,
                words: None,
                prompt: None,
                name: name.clone(),
            });
            seen.push(name);
        }
        // Pinned and found nowhere: gone, its gates held.
        let pinned: Vec<(String, ContentHash, String)> = match (source, &judging.pins) {
            (Source::User, Ok(pins)) => pins
                .list()
                .iter()
                .filter(|pin| pin.kind == TrustResourceKind::Extension)
                .map(|pin| (pin.name.clone(), pin.hash, pin.at.as_str().to_owned()))
                .collect(),
            (Source::User, Err(_)) => judging
                .pins_held
                .iter()
                .filter(|pin| pin.kind == TrustResourceKind::Extension)
                .map(|pin| (pin.name.clone(), pin.hash, pin.at.as_str().to_owned()))
                .collect(),
            (Source::Project, _) if judging.project_trusted => match &judging.trust {
                Ok(trust) => trust
                    .pinned_of(&TrustResourceKind::Extension)
                    .into_iter()
                    .map(|(name, hash)| (name, hash, "with the project's trust".to_owned()))
                    .collect(),
                Err(_) => Vec::new(),
            },
            _ => Vec::new(),
        };
        // Held unsigned beside the user's pins that count, and found
        // nowhere: held, its gates held at the hash held (the full review of
        // the signed approvals). Never shown as a pin.
        if let (Source::User, Ok(pins)) = (source, &judging.pins) {
            for pin in pins
                .unsigned()
                .iter()
                .filter(|pin| pin.kind == TrustResourceKind::Extension)
            {
                if seen.contains(&pin.name) {
                    continue;
                }
                out.push(ExtensionListed {
                    source,
                    registered: None,
                    folder: None,
                    hash: None,
                    standing: if judging.disabled.contains(&pin.name) {
                        ExtensionStanding::TurnedOff
                    } else {
                        ExtensionStanding::Held
                    },
                    pin: None,
                    words: None,
                    prompt: None,
                    name: pin.name.clone(),
                });
                seen.push(pin.name.clone());
            }
        }
        for (name, hash, at) in pinned {
            if seen.contains(&name) {
                continue;
            }
            let standing = if source == Source::User && judging.disabled.contains(&name) {
                ExtensionStanding::TurnedOff
            } else {
                ExtensionStanding::Gone
            };
            out.push(ExtensionListed {
                source,
                registered: registered(source, Some(hash), &name),
                folder: None,
                hash: None,
                standing,
                pin: Some((hash, at)),
                words: None,
                prompt: None,
                name: name.clone(),
            });
            seen.push(name);
        }
    }
    out
}

fn of_policy(standing: cineris_policy::Standing) -> ExtensionStanding {
    match standing {
        cineris_policy::Standing::Approved => ExtensionStanding::Approved,
        cineris_policy::Standing::Changed => ExtensionStanding::Changed,
        _ => ExtensionStanding::NotApproved,
    }
}

/// `standing` as a listing says it, or held where its name is held unsigned
/// (`held`) and nothing signed approves it as it is now: a held pin never
/// approves (the full review of the signed approvals).
fn held_or(standing: cineris_policy::Standing, held: bool) -> ExtensionStanding {
    if held && standing != cineris_policy::Standing::Approved {
        ExtensionStanding::Held
    } else {
        of_policy(standing)
    }
}

/// Whether the user's own extension of `name` takes the name from a
/// project's, letting its gates go: a folder of theirs has it, and their
/// own extension of it is pinned with a signature that counts
/// ([`UserNames::owns`]).
pub(crate) fn owns(judging: &Judging<'_>, users: &UserNames, name: &str) -> bool {
    users.owns(name, judging.pins.as_ref().ok().copied())
}

/// Why `name` cannot be the folder of an extension of the user's: it must
/// be one name a session would find, the same on every system. `None` when
/// it can.
#[must_use]
pub fn folder_name_refused(name: &str) -> Option<&'static str> {
    const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];
    if cineris_ext::registration::check_name(name).is_err() {
        return Some(
            "it is not an extension's name: 1 to 64 of ASCII letters, digits, `_`, `-` and `.`",
        );
    }
    if name.starts_with('.') {
        return Some(
            "it begins with `.`, and a folder of extensions whose name begins with `.` is never \
             looked in",
        );
    }
    if name.ends_with('.') {
        return Some("it ends with `.`, which Windows takes off a folder's name");
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let numbered = base.len() == 4
        && (base.starts_with("com") || base.starts_with("lpt"))
        && base.as_bytes()[3].is_ascii_digit();
    if DEVICES.contains(&base.as_str()) || numbered {
        return Some("it is the name of a device on Windows, which no folder can have");
    }
    None
}

/// The version the person's pins approve of an extension `cineris ext
/// add` reads at another hash: what its diff is made against (step 29's
/// design, section 5, "At a terminal").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovedBefore {
    /// Its files, by path, read from its approved copy and checked by its
    /// hash: each as text, a byte that is not UTF-8 replaced.
    Kept(Vec<(String, String)>),
    /// No copy of it is kept, or the one kept does not hash to it: the
    /// new version is shown whole.
    NotKept,
}

/// What [`Core::extension_to_add`] read, to show before asking: the
/// snapshot that a yes writes, pins and registers, and nothing read again.
#[derive(Debug)]
pub struct ToAdd {
    /// Its name, the manifest's.
    pub name: String,
    /// Where it was read from, as the user is shown it.
    pub source: String,
    /// Where it is written, under `~`.
    pub destination: String,
    /// The hash of the snapshot: what is pinned.
    pub hash: ContentHash,
    /// What its manifest lets it do, in words.
    pub words: String,
    /// Every file of the snapshot, by its path, with its size.
    pub files: Vec<(String, u64)>,
    /// What is at the destination now that a yes replaces, in words naming
    /// it; `None` when nothing is, or it is the source itself.
    pub replaces: Option<String>,
    /// The source is the destination: it is approved where it is kept.
    pub in_place: bool,
    /// The destination holds this snapshot already: nothing is written.
    pub unchanged: bool,
    /// It is pinned already at this hash.
    pub pinned: bool,
    /// Its earlier pin, at another hash, which a yes replaces.
    pub pinned_before: Option<(ContentHash, String)>,
    /// For an earlier pin, the files of the version it approves, from its
    /// approved copy, which the new version is diffed against; `None`
    /// with no earlier pin.
    pub approved_before: Option<ApprovedBefore>,
    /// What else the person should know before the yes, each a sentence.
    pub notes: Vec<String>,
    /// The whole text of the file it adds to the system prompt, quoted and
    /// escaped as its author's description is, when it adds one (the early
    /// review of step 28's third pull request, M2).
    pub prompt: Option<String>,
    /// Its tools, each its name as code and its description quoted and
    /// escaped: known once it is evaluated
    /// ([`Core::evaluate_extension`]), empty before.
    pub tools: Vec<(String, String)>,
    /// Its commands, as its tools are.
    pub commands: Vec<(String, String)>,
    /// Whether it was evaluated: what it registers is known.
    pub evaluated: bool,
    // What a yes writes and pins, and what a diff shows ([`ToAdd::texts`],
    // [`ToAdd::main`]).
    snapshot: Arc<Snapshot>,
    manifest: Manifest,
    /// The registration cache's entry its checks gave, checked again in
    /// the core.
    #[cfg(feature = "scripts")]
    entry: Option<Entry>,
    /// The workspace's path, which its checks resolve paths against.
    #[cfg(feature = "scripts")]
    workspace: String,
    /// The launcher its checks' child is started through, where the
    /// sandbox enforces.
    #[cfg(feature = "scripts")]
    launcher: Option<cineris_sandbox::launch::Launcher>,
    #[cfg_attr(
        not(feature = "scripts"),
        expect(dead_code, reason = "without the script engine no extension is added")
    )]
    root: PathBuf,
    #[cfg_attr(
        not(feature = "scripts"),
        expect(dead_code, reason = "without the script engine no extension is added")
    )]
    target: PathBuf,
    /// The project the person typed the password in, whose withdrawals the
    /// yes folds ([`Core::fold_at_password`]).
    #[cfg_attr(
        not(feature = "scripts"),
        expect(dead_code, reason = "without the script engine no extension is added")
    )]
    project: Project,
}

impl ToAdd {
    /// The files read, by path, each as text (a byte that is not UTF-8
    /// replaced), for a diff against [`ToAdd::approved_before`].
    #[must_use]
    pub fn texts(&self) -> Vec<(String, String)> {
        self.snapshot
            .paths()
            .map(|path| {
                (
                    path.to_owned(),
                    String::from_utf8_lossy(self.snapshot.file(path).unwrap_or_default())
                        .into_owned(),
                )
            })
            .collect()
    }

    /// The path of its main module, the manifest's, which a diff shows
    /// first.
    #[must_use]
    pub fn main(&self) -> &str {
        &self.manifest.main
    }

    /// Takes over `earlier`'s evaluation when it was of this very snapshot
    /// (the same hash), so that a version read again, as `ext add` reads it
    /// once the approvals are open, is not evaluated twice; otherwise
    /// nothing is taken and this one is evaluated as any is.
    #[cfg(feature = "scripts")]
    pub fn evaluated_as(&mut self, earlier: ToAdd) {
        if earlier.hash == self.hash && earlier.evaluated && self.entry.is_none() {
            self.tools = earlier.tools;
            self.commands = earlier.commands;
            self.evaluated = true;
            self.entry = earlier.entry;
        }
    }
}

/// The code of [`Core::add_extension`]'s refusal of a version whose
/// approved version, which it replaces, was not shown: the approvals were
/// locked when it was read, so no diff against it was. `cineris ext add`
/// opens them with the key, reads the extension again with its diff, and
/// asks once more.
pub const APPROVED_VERSION_NOT_SHOWN: &str = "approved_version_not_shown";

/// What [`Core::add_extension`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    /// Its name.
    pub name: String,
    /// Where it is, under `~`.
    pub destination: String,
    /// Whether its folder was written (`false`: it held this already).
    pub written: bool,
    /// What it registered.
    pub registered: Registered,
    /// Why its registration was not kept in the cache, when it was not: a
    /// session then registers it again.
    pub not_cached: Option<String>,
    /// What was at its place before, set aside and not removed: where it is,
    /// under `~`, and why (the new folder is in place all the same).
    pub left_aside: Option<String>,
    /// What the person's signed change of their pins did, one line each:
    /// the proposal's summary, the pins carried as held among it (approved
    /// earlier and not signed by their key, kept for their gates). Empty
    /// when nothing changed. For the front end to say.
    pub summary: Vec<String>,
}

/// The gates an extension of the user's holds, which turning it off lets
/// go (`cineris ext disable`, the early review's M1): its hooks on a gating
/// event as the registration cache keeps them at the registration its pin
/// signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gates {
    /// Each gating hook, in words: its event, and the tools it is on.
    pub held: Vec<String>,
    /// It is pinned and what it registered is not known: it may hold some.
    pub unknown: bool,
    /// The hash of its pinned version, which `--hash` names.
    pub hash: Option<ContentHash>,
}

/// What [`Core::disable_extension`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisableOutcome {
    /// The user's file says so now, or said so already.
    Done {
        /// The file, under `~`.
        file: String,
        /// The file was written (`false`: it said so already).
        written: bool,
        /// The file was made, as it was not there.
        made: bool,
        /// When the key takes effect, as it is declared.
        effect: Effect,
        /// Whether the configuration in force here turns it off: `false`
        /// when a managed file holds it on, or while it waits.
        in_force: bool,
        /// Whether turning it off waits for the person's yes to their own
        /// file (the signed approvals' third pull request: an extension
        /// turned off where what was approved has it on stays on, its gates
        /// held, until the person approves the file).
        waits: bool,
    },
    /// It is a project's: a project's extension is kept out by its trust.
    Project,
}

/// What [`Core::extension_removal`] found to remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    /// Its name.
    pub name: String,
    /// Its pin, when it has one: the hash and when it was pinned.
    pub pin: Option<(ContentHash, String)>,
    /// Its folder, under `~`, when something is at its name, and whether
    /// that is a link (which is unlinked, never walked).
    pub folder: Option<(String, bool)>,
    /// What `--hash` names it by: its pin's hash, or, when it is not
    /// pinned, the hash of its folder as it was read (`None` when it could
    /// not be).
    pub hash: Option<ContentHash>,
    /// Only a project's has the name: it is not removed.
    pub project_only: bool,
    /// What is deleted: one name directly in the user's folder of
    /// extensions.
    target: PathBuf,
    /// The project the person typed the password in, whose withdrawals the
    /// yes folds ([`Core::fold_at_password`]).
    project: Project,
}

/// What [`Core::remove_extension`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// A pin was taken away, signed or held.
    pub unpinned: bool,
    /// The folder was deleted (a link, unlinked).
    pub deleted: bool,
    /// What the person's signed change of their pins did, one line each:
    /// the proposal's summary, the pins carried as held among it. Empty when
    /// nothing was signed. For the front end to say.
    pub summary: Vec<String>,
}

/// Removes what is at `target`, never through a link: a link is unlinked
/// itself, and a folder is removed with everything in it by the standard
/// library's `remove_dir_all`, which follows no link and, since Rust 1.58,
/// walks through handles. Says whether anything was there.
fn delete_unfollowed(target: &Path) -> std::io::Result<bool> {
    let found = match std::fs::symlink_metadata(target) {
        Ok(found) => found,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if found.file_type().is_symlink() {
        // A link to a folder is a folder's entry on Windows, a file's on
        // Linux; either way the link alone goes.
        if std::fs::remove_file(target).is_err() {
            std::fs::remove_dir(target)?;
        }
    } else if found.is_dir() {
        std::fs::remove_dir_all(target)?;
    } else {
        std::fs::remove_file(target)?;
    }
    Ok(true)
}

/// A name beside `target` in its folder, free, for a folder written or set
/// aside: it begins with `.`, so that no session looks in it.
#[cfg_attr(
    not(any(feature = "scripts", test)),
    expect(
        dead_code,
        reason = "without the script engine no extension's folder is written"
    )
)]
fn beside(target: &Path, what: &str) -> PathBuf {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let pid = std::process::id();
    for attempt in 0..64_u32 {
        let path = target.with_file_name(format!(".{name}.{pid}-{attempt}.{what}"));
        if std::fs::symlink_metadata(&path).is_err() {
            return path;
        }
    }
    target.with_file_name(format!(".{name}.{pid}.{what}"))
}

/// Makes the folder `path`, open to the user alone where the system has
/// modes, and refuses one that is there already (the early review's L4: a
/// folder made by another between the look and the make is not written
/// into).
#[cfg_attr(
    not(any(feature = "scripts", test)),
    expect(
        dead_code,
        reason = "without the script engine no extension's folder is written"
    )
)]
fn create_dir_new(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir(path)
    }
}

/// Removes what an earlier write of `target` left beside it, a process
/// stopped between making its folder and putting it in place (the early
/// review's L4): each `.<name>.<pid>-<n>.new` and `.old` that [`beside`]
/// names, never through a link. Another process's write of the same name
/// at the same moment then fails, whole, and says so.
#[cfg_attr(
    not(any(feature = "scripts", test)),
    expect(
        dead_code,
        reason = "without the script engine no extension's folder is written"
    )
)]
fn clear_leftovers(target: &Path) {
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
        return;
    };
    let prefix = format!(".{}.", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    for entry in entries.flatten() {
        let found = entry.file_name().to_string_lossy().into_owned();
        let Some(stem) = found.strip_prefix(&prefix).and_then(|rest| {
            rest.strip_suffix(".new")
                .or_else(|| rest.strip_suffix(".old"))
        }) else {
            continue;
        };
        let named = digits(stem)
            || stem
                .split_once('-')
                .is_some_and(|(pid, attempt)| digits(pid) && digits(attempt));
        if named {
            let _ = delete_unfollowed(&entry.path());
        }
    }
}

/// Writes `snapshot` as the folder `target`, whole or not at all: into a
/// folder of its own beside it, made new, then put in its place, what was
/// there set aside first and removed after, never through a link. What an
/// earlier write left beside it is removed first. Once the new folder is
/// in place it is written, whatever happens after: what was set aside and
/// could not be removed is given back, with why, and is not an error.
#[cfg_attr(
    not(any(feature = "scripts", test)),
    expect(
        dead_code,
        reason = "without the script engine no extension's folder is written"
    )
)]
pub(crate) fn write_folder(
    target: &Path,
    snapshot: &Snapshot,
) -> std::io::Result<Option<(PathBuf, std::io::Error)>> {
    clear_leftovers(target);
    let new = beside(target, "new");
    let written = (|| {
        create_dir_new(&new)?;
        for path in snapshot.paths() {
            let at = path
                .split('/')
                .fold(new.clone(), |folder, name| folder.join(name));
            if let Some(folder) = at.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&at)?;
            std::io::Write::write_all(&mut file, snapshot.file(path).unwrap_or_default())?;
            file.sync_all()?;
        }
        Ok(())
    })();
    if let Err(error) = written {
        let _ = delete_unfollowed(&new);
        return Err(error);
    }
    let aside = beside(target, "old");
    let set_aside = match std::fs::rename(target, &aside) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            let _ = delete_unfollowed(&new);
            return Err(error);
        }
    };
    if let Err(error) = std::fs::rename(&new, target) {
        if set_aside {
            let _ = std::fs::rename(&aside, target);
        }
        let _ = delete_unfollowed(&new);
        return Err(error);
    }
    if set_aside && let Err(error) = delete_unfollowed(&aside) {
        return Ok(Some((aside, error)));
    }
    Ok(None)
}

impl Core {
    fn config_dir(&self) -> Option<PathBuf> {
        let options = &self.inner.options;
        options
            .dirs
            .clone()
            .unwrap_or_else(|| cineris_config::Dirs::from_env(&options.env))
            .config
    }

    pub(crate) fn user_config_file(&self) -> Option<PathBuf> {
        let options = &self.inner.options;
        options
            .dirs
            .clone()
            .unwrap_or_else(|| cineris_config::Dirs::from_env(&options.env))
            .user_config
    }

    pub(crate) fn shown(&self, path: &Path) -> String {
        let home = self.inner.options.env.home();
        in_code(&shown_path(path, home.as_deref())).into_owned()
    }

    /// The configuration a session in `project` would have, as
    /// [`Core::configuration`] gives it; where the trust store cannot be read
    /// (which that refuses), the project's layers read untrusted, as a
    /// session would take them then: a listing still says what it can, and
    /// says the store could not be read.
    fn configuration_here(&self, project: &Project) -> Result<cineris_config::Loaded, OpError> {
        match self.configuration(project, false) {
            Err(failure) if failure.kind == ErrorKind::Internal => {
                self.load(project, cineris_config::ProjectTrust::Untrusted)
            }
            other => other,
        }
    }

    fn pin_store(&self) -> Result<PinStore, OpError> {
        Ok(PinStore::new(
            self.state()?.pins_file(),
            Arc::clone(&self.inner.options.clock),
        ))
    }

    /// Every extension of the user's and of the project of `project`,
    /// trusted or not, each as a session would judge it, with the skills
    /// found and left out (`cineris ext list`).
    ///
    /// # Errors
    ///
    /// When the workspace cannot be resolved, or its configuration loaded.
    pub fn extensions(&self, project: &Project) -> Result<ExtensionsListing, OpError> {
        let options = &self.inner.options;
        let resolver = self.resolver(&project.root)?;
        let loaded = self.configuration_here(project)?;
        let state = self.state_dir();
        let mut listing = ExtensionsListing::default();
        let home = options.env.home();
        let file_shown = |path: &Path| in_code(&shown_path(path, home.as_deref())).into_owned();
        let verifier = self.verifier();
        let (pins_read, pins_held) = match &state {
            Some(state) => pins_judged(state, &options.clock, verifier.as_ref(), home.as_deref()),
            None => (Ok(UserPins::default()), Vec::new()),
        };
        let trust_read = match &state {
            Some(state) => {
                cineris_policy::TrustStore::new(state.trust_file(), Arc::clone(&options.clock))
                    .project(&project.key, verifier.as_ref())
                    .map_err(|_| {
                        format!(
                            "the trust store `{}` could not be read",
                            file_shown(&state.trust_file())
                        )
                    })
            }
            None => Ok(ProjectTrust::untrusted()),
        };
        for problem in [pins_read.as_ref().err(), trust_read.as_ref().err()]
            .into_iter()
            .flatten()
        {
            listing.problems.push(problem.clone());
        }
        listing.project_trusted = trust_read.as_ref().is_ok_and(ProjectTrust::is_trusted);
        let user = self
            .config_dir()
            .map(|config| discover::discover(&[Root::user(&config)], &resolver));
        let (project_found, _) = super::found::in_project(&resolver, &options.clock);
        // What was left out of a root itself, not of an extension's folder.
        for discovered in user.iter().chain([&project_found]) {
            for left in &discovered.left_out {
                if left_out_name(discovered, &left.folder).is_none()
                    && !listing.problems.contains(&left.reason)
                {
                    listing.problems.push(left.reason.clone());
                }
            }
        }
        let cache = state.as_ref().map(|state| {
            RegistrationCache::new(state.registration_cache_file())
                .with_clock(Arc::clone(&options.clock))
                .load()
        });
        if let (Some(state), Some(cache)) = (&state, &cache)
            && let Some(why) = &cache.set_aside
        {
            listing.problems.push(super::found::with_paths_shown(
                why,
                &[&state.registration_cache_file()],
                home.as_deref(),
            ));
        }
        let disabled: Vec<String> = loaded
            .settings
            .extensions
            .iter()
            .filter(|(_, entry)| !entry.enabled)
            .map(|(name, _)| name.clone())
            .collect();
        let confined = crate::assemble::programs_confined(
            &self.inner,
            &loaded,
            resolver.root(),
            state.as_ref(),
        );
        listing.extensions = judged(&Judging {
            user: user.as_ref(),
            project: Some(&project_found),
            project_trusted: listing.project_trusted,
            pins: pins_read.as_ref().map_err(Clone::clone),
            pins_held: &pins_held,
            trust: trust_read.as_ref().map_err(Clone::clone),
            for_the_run: &[],
            disabled: &disabled,
            cache: cache.as_ref().map(|loaded| &loaded.cache),
            confined,
        });
        let skills = cineris_ext::skills::find(
            &resolver,
            &cineris_ext::skills::Root::standard(loaded.settings.compat.skills),
        );
        listing.skills = skills
            .skills
            .iter()
            .map(|skill| (visible(&skill.name).into_owned(), skill.path.clone()))
            .collect();
        listing.skills_left_out = skills
            .left_out
            .iter()
            .map(|left| {
                (
                    left.path.clone(),
                    visible(&left.reason.to_string()).into_owned(),
                )
            })
            .collect();
        Ok(listing)
    }

    /// The files of the approved version `hash`, from its approved copy,
    /// checked by its hash: [`ApprovedBefore::NotKept`] where there is none,
    /// it does not hash to `hash`, or there is no state directory. Blocks.
    #[cfg(feature = "scripts")]
    fn approved_files(&self, hash: &ContentHash) -> ApprovedBefore {
        self.state_dir()
            .and_then(|state| super::approving::copies::read(&state, hash).ok())
            .map_or(ApprovedBefore::NotKept, |copy| {
                ApprovedBefore::Kept(
                    copy.files()
                        .map(|(path, content)| {
                            (
                                path.to_owned(),
                                String::from_utf8_lossy(content).into_owned(),
                            )
                        })
                        .collect(),
                )
            })
    }

    /// Without the script engine no copy is read: `ext add` refuses before
    /// anything is shown.
    #[cfg(not(feature = "scripts"))]
    fn approved_files(&self, _hash: &ContentHash) -> ApprovedBefore {
        ApprovedBefore::NotKept
    }

    /// Reads the folder at `path` once, through handles that follow no link,
    /// as an extension of the user's own to add (`cineris ext add`): what is
    /// shown before the question, and the snapshot a yes takes. Nothing is
    /// written and nothing runs.
    ///
    /// # Errors
    ///
    /// Of kind `usage` when the folder cannot be read as an extension, its
    /// name cannot be one of the user's (the names' rules), or the pin store
    /// cannot be read.
    pub fn extension_to_add(&self, project: &Project, path: &Path) -> Result<ToAdd, OpError> {
        let usage = |message: String| error(ErrorKind::Usage, "extension_refused", message);
        let config = self.config_dir().ok_or_else(|| {
            usage(
                "No configuration directory could be worked out: the home directory is not known."
                    .to_owned(),
            )
        })?;
        let source_shown = self.shown(path);
        let (read, _) = Snapshot::read_unfollowed(path);
        let snapshot = read.map_err(|failure| {
            let why = match &failure {
                cineris_ext::folder::FolderError::Link(at) if at.is_empty() => {
                    "it is a link, and is not followed: name the folder it leads to".to_owned()
                }
                other => visible(&other.to_string()).into_owned(),
            };
            usage(format!(
                "`{source_shown}` cannot be added as an extension: {why}"
            ))
        })?;
        let manifest = Manifest::of(&snapshot).map_err(|failure| {
            usage(format!(
                "`{source_shown}` cannot be added as an extension: {}",
                visible(&failure.to_string())
            ))
        })?;
        let name = manifest.name.clone();
        let code = in_code(&name).into_owned();
        if let Some(why) = folder_name_refused(&name) {
            return Err(usage(format!(
                "The extension `{code}` cannot be added: {why}."
            )));
        }
        let resolver = self.resolver(&project.root)?;
        let root = config.join(discover::USER_FOLDER);
        let names = discover::names(&[Root::user(&config)], &resolver);
        if names.cut.contains(&Source::User) {
            return Err(usage(format!(
                "The extension `{code}` cannot be added: your folder of extensions `{}` could \
                 not be listed whole, so any name may be taken there.",
                self.shown(&root)
            )));
        }
        if let Some((_, other)) = names.names.iter().find(|(source, other)| {
            *source == Source::User && *other != name && other.eq_ignore_ascii_case(&name)
        }) {
            return Err(usage(format!(
                "The extension `{code}` cannot be added: your folder of extensions holds \
                 `{}`, whose name differs from it only in case. Names that differ only in case \
                 are one name on Windows, where they would share what an extension keeps, so \
                 neither would be used: rename or remove that folder first.",
                in_code(other)
            )));
        }
        let target = root.join(&name);
        let in_place = matches!(
            (std::fs::canonicalize(path), std::fs::canonicalize(&target)),
            (Ok(from), Ok(to)) if same_location(&from, &to)
        );
        let destination = self.shown(&target);
        let (replaces, unchanged) = match std::fs::symlink_metadata(&target) {
            Err(_) => (None, false),
            Ok(found) if found.file_type().is_symlink() => (
                Some(format!(
                    "`{destination}`, which is a link (it is unlinked, not followed)"
                )),
                false,
            ),
            Ok(found) if found.is_dir() => match Snapshot::read_unfollowed(&target).0 {
                Ok(there) if there.hash() == snapshot.hash() => (None, true),
                _ if in_place => (None, false),
                Ok(there) => (
                    Some(format!(
                        "`{destination}`, which holds something else (its hash is {})",
                        there.hash()
                    )),
                    false,
                ),
                Err(why) => (
                    Some(format!(
                        "`{destination}`, which cannot be read as an extension ({})",
                        visible(&why.to_string())
                    )),
                    false,
                ),
            },
            Ok(_) => (
                Some(format!("`{destination}`, which is a file, not a folder")),
                false,
            ),
        };
        let pins = self.pin_store()?.pins(self.verifier().as_ref()).map_err(|failure| {
            usage(format!(
                "The extension `{code}` cannot be added: {}. Repair or remove the file, then add \
                 it again.",
                super::found::with_paths_shown(
                    &failure.to_string(),
                    &[&self
                        .state()
                        .map(|state| state.pins_file())
                        .unwrap_or_default()],
                    self.inner.options.env.home().as_deref()
                )
            ))
        })?;
        let pin = pins.get(&TrustResourceKind::Extension, &name);
        let pinned = pin.is_some_and(|pin| pin.hash == snapshot.hash());
        let pinned_before = pin
            .filter(|pin| pin.hash != snapshot.hash())
            .map(|pin| (pin.hash, pin.at.as_str().to_owned()));
        // The version the earlier pin approves, from its approved copy,
        // checked by its hash; never the folder as it is now.
        let approved_before = pinned_before
            .as_ref()
            .map(|(hash, _)| self.approved_files(hash));
        let mut notes = Vec::new();
        let projects = discover::names(&[Root::project(&resolver.root().to_fs_path())], &resolver);
        if let Some((_, theirs)) = projects.names.iter().find(|(source, theirs)| {
            *source == Source::Project && theirs.eq_ignore_ascii_case(&name)
        }) {
            notes.push(format!(
                "This project has an extension of its own named `{}`: once yours is added, the \
                 project's is not used, since the name is yours.",
                in_code(theirs)
            ));
        }
        let loaded = self.configuration_here(project)?;
        if loaded
            .settings
            .extensions
            .get(&name)
            .is_some_and(|entry| !entry.enabled)
        {
            notes.push(format!(
                "Your configuration turns it off (`[extensions.{}] enabled = false`): it is not \
                 loaded until you take that out.",
                toml_key(&name)
            ));
        }
        let confined = crate::assemble::programs_confined(
            &self.inner,
            &loaded,
            resolver.root(),
            self.state_dir().as_ref(),
        );
        let prompt = prompt_shown(&manifest, &snapshot);
        Ok(ToAdd {
            // A user's extension is loaded in every workspace: where its
            // programs are confined is said, not only here (M3).
            words: in_words_where(&manifest, confined, false),
            prompt,
            tools: Vec::new(),
            commands: Vec::new(),
            evaluated: false,
            #[cfg(feature = "scripts")]
            entry: None,
            #[cfg(feature = "scripts")]
            workspace: resolver.root().to_string(),
            // Found as a session finds Landlock, with the configuration's
            // `sandbox.enabled`: the folder may be one the model wrote.
            #[cfg(feature = "scripts")]
            launcher: self
                .inner
                .sandbox
                .bare_launcher(loaded.settings.sandbox.enabled),
            files: snapshot
                .paths()
                .map(|path| {
                    (
                        in_code(path).into_owned(),
                        snapshot.file(path).map_or(0, |bytes| bytes.len() as u64),
                    )
                })
                .collect(),
            hash: snapshot.hash(),
            source: source_shown,
            destination,
            replaces,
            in_place,
            unchanged,
            pinned,
            pinned_before,
            approved_before,
            notes,
            snapshot: Arc::new(snapshot),
            manifest,
            root,
            target,
            name,
            project: project.clone(),
        })
    }

    /// Evaluates `to_add`'s snapshot once, before the question (the early
    /// review of step 28's third pull request, M2): what it registers is
    /// shown with the rest, its tools' and commands' descriptions among it,
    /// and a yes keeps what was evaluated. Nothing is written or pinned.
    ///
    /// The folder may be one the model wrote, so its script is evaluated in
    /// the checks' child, as a proposal's is (step 29's design, section 2:
    /// parse and registration, no tests), never in this process, and what
    /// the child reports is checked again here against the snapshot shown
    /// ([`super::checks::Checks`]).
    ///
    /// # Errors
    ///
    /// When its script cannot be evaluated, or the checks' report cannot be
    /// trusted, or the checks did not run to their end.
    #[cfg(feature = "scripts")]
    pub async fn evaluate_extension(&self, to_add: &mut ToAdd) -> Result<(), OpError> {
        let code = in_code(&to_add.name).into_owned();
        // A process that left a thread of this hash running refuses to
        // start it again until it is approved anew: this is that approval,
        // asked for.
        cineris_ext::engine::forget_abandoned(&to_add.hash);
        let checks = super::checks::Checks::new(&self.inner, to_add.launcher.clone());
        let input = cineris_ext::checks::Input::folder(
            to_add.name.clone(),
            Snapshot::clone(&to_add.snapshot),
            to_add.workspace.clone(),
        );
        let passed = checks
            .run(&input, &to_add.manifest, &to_add.snapshot)
            .await
            .map_err(|refused| {
                // The script's own fault is the person's to fix, as when it
                // was evaluated in this process. A report that lied, or checks
                // that did not run, are the harness's: as a registration
                // unequal to what was shown always was.
                let (kind, code_of, what) = match refused {
                    super::checks::Refused::Failed(_) => (
                        ErrorKind::Usage,
                        "extension_not_registered",
                        "its script could not be evaluated",
                    ),
                    super::checks::Refused::Untrusted(_) => (
                        ErrorKind::Internal,
                        "extension_not_added",
                        "what its evaluation reported could not be trusted",
                    ),
                    super::checks::Refused::NotRun(_) => (
                        ErrorKind::Internal,
                        "extension_not_checked",
                        "its script's evaluation did not run to its end",
                    ),
                };
                // The words are made visible and cut already.
                error(
                    kind,
                    code_of,
                    format!(
                        "The extension `{code}` was not added: {what}, so nothing was written \
                         or pinned: {}",
                        refused.words()
                    ),
                )
            })?;
        let registration = &passed.entry.registration;
        to_add.tools = registration
            .tools
            .iter()
            .map(|tool| {
                (
                    in_code(&tool.name).into_owned(),
                    super::found::quoted_shown(&tool.description),
                )
            })
            .collect();
        to_add.commands = registration
            .commands
            .iter()
            .map(|command| {
                (
                    in_code(&command.name).into_owned(),
                    super::found::quoted_shown(&command.description),
                )
            })
            .collect();
        to_add.evaluated = true;
        to_add.entry = Some(passed.entry);
        Ok(())
    }

    /// Approves `to_add` as it was shown, on the person's yes: evaluated
    /// once, before the question ([`evaluate_extension`](Self::evaluate_extension),
    /// here when it was not), written into the user's folder of extensions
    /// in place of what was there, pinned in `pins.toml`, and its
    /// registration kept in the cache. Nothing is read again from where it
    /// came from. What its place holds is looked at again now: a folder that
    /// holds it as shown is left, anything else is put back as shown (the
    /// early review's L3).
    ///
    /// The pin is the person's signed change of their pins (the signed
    /// approvals step): proposed against the pins as they stand with `key`,
    /// signed with `key`, which their password made at the yes, and
    /// committed; and the core's approvals are opened with `key`, so that
    /// what it pinned counts in the core from then on.
    ///
    /// # Errors
    ///
    /// When `key` may not sign (`Core::signing_key_refusal`: no key is set
    /// up, it does not open the key file, or the approvals are open with
    /// another; nothing is evaluated, written or pinned then), the version
    /// it replaces was not shown ([`Core::approved_version_shown`]; nor
    /// then), its evaluation fails (nothing is written or pinned then), its folder
    /// cannot be written, or the pin cannot be kept (the pins changed while
    /// the person was asked among the reasons: add it again).
    #[cfg(feature = "scripts")]
    pub async fn add_extension(
        &self,
        mut to_add: ToAdd,
        key: &PersonKey,
    ) -> Result<Added, OpError> {
        let failed = |message: String| error(ErrorKind::Internal, "extension_not_added", message);
        let code = in_code(&to_add.name).into_owned();
        // A key that may not sign is refused before anything is evaluated,
        // written or pinned (the review of the permission path).
        if let Some(refusal) = self.signing_key_refusal(key) {
            return Err(error(
                ErrorKind::Usage,
                "key_refused",
                format!(
                    "The extension `{code}` was not added, and nothing was written: {refusal}."
                ),
            ));
        }
        self.approved_version_shown(&to_add, key)?;
        if to_add.entry.is_none() {
            self.evaluate_extension(&mut to_add).await?;
        }
        let Some(entry) = to_add.entry.take() else {
            return Err(failed(format!(
                "The extension `{code}` was not added: it was not evaluated."
            )));
        };
        let holds_it = Snapshot::read_unfollowed(&to_add.target)
            .0
            .is_ok_and(|there| there.hash() == to_add.hash);
        let written = !holds_it;
        let mut left_aside = None;
        if written {
            cineris_base::private::create_dir_all(&to_add.root).map_err(|failure| {
                failed(format!(
                    "The extension `{code}` was not added: `{}` could not be made: {failure}",
                    self.shown(&to_add.root)
                ))
            })?;
            let aside = write_folder(&to_add.target, &to_add.snapshot).map_err(|failure| {
                failed(format!(
                    "The extension `{code}` was not added: `{}` could not be written: {failure}",
                    to_add.destination
                ))
            })?;
            left_aside = aside.map(|(path, why)| {
                format!(
                    "what was there before was set aside at `{}` and could not be removed: {why}",
                    self.shown(&path)
                )
            });
        }
        // What it registered is bound to the pin, under the person's
        // signature: a session takes the registration cache's entry only
        // while its hash is this one, and evaluates the script otherwise.
        let pin = PinChange::Pin(cineris_policy::Approved {
            definition: Definition {
                kind: TrustResourceKind::Extension,
                name: to_add.name.clone(),
                hash: to_add.hash,
            },
            registration: Some(entry.hash()),
        });
        let (_, summary) = signed_pins(&self.pin_store()?, &[pin], key).map_err(|failure| {
            failed(format!(
                "The extension `{code}` was written to `{}` and not pinned, so it is not loaded: \
                 {failure}",
                to_add.destination
            ))
        })?;
        self.open_approvals(key)
            .map_err(|refusal| failed(refusal.to_string()))?;
        // The fold at the person's password, said with what was signed.
        let mut summary = summary;
        summary.extend(self.fold_at_password(key, &to_add.project, None));
        // The approved copy of what was pinned (step 29's design, section
        // 5): the base of a later change's diff. Not kept, a later change
        // is shown whole, so it fails nothing.
        if let Ok(state) = self.state()
            && let Err(why) = super::approving::copies::write(
                &state,
                &to_add.snapshot,
                &*self.inner.options.clock,
            )
        {
            tracing::warn!(%why, "an approved extension's copy was not kept");
        }
        // Built in the core from the manifest and snapshot shown and the
        // registration the checks reported, checked again
        // (`Report::checked`): a registration other than the script's
        // fails closed at a session's load.
        let registered = Registered::of(&entry);
        let not_cached = self.state().ok().and_then(|state| {
            RegistrationCache::new(state.registration_cache_file())
                .with_clock(Arc::clone(&self.inner.options.clock))
                .put(&to_add.hash, entry)
                .err()
                .map(|failure| failure.to_string())
        });
        Ok(Added {
            name: to_add.name,
            destination: to_add.destination,
            written,
            registered,
            not_cached,
            left_aside,
            summary,
        })
    }

    /// Whether the version of `to_add`'s name that the person's pins
    /// approve, read with `key` (never the approvals the core has open, if
    /// any), is the one it was read with: its earlier pin, or none. One
    /// read while the approvals were locked found no pin that counts, so a
    /// change of an approved version was shown with no diff; the password
    /// is the yes, so it is refused before anything is evaluated, written
    /// or pinned, with [`APPROVED_VERSION_NOT_SHOWN`], for the change to be
    /// shown against that version and asked again (step 29's design,
    /// section 5, and the third pull request's full review: a locked change
    /// is not signed without its diff). A pin at the snapshot's own hash
    /// replaces nothing.
    ///
    /// # Errors
    ///
    /// [`APPROVED_VERSION_NOT_SHOWN`] as above; and when the pins cannot be
    /// read.
    #[cfg(feature = "scripts")]
    pub fn approved_version_shown(&self, to_add: &ToAdd, key: &PersonKey) -> Result<(), OpError> {
        let code = in_code(&to_add.name).into_owned();
        let verifier = key.verifier();
        let pins = self.pin_store()?.pins(Some(&verifier)).map_err(|failure| {
            error(
                ErrorKind::Internal,
                "extension_not_added",
                format!(
                    "The extension `{code}` was not added, and nothing was written or pinned: \
                     the pins could not be read: {failure}"
                ),
            )
        })?;
        let approved = pins
            .get(&TrustResourceKind::Extension, &to_add.name)
            .map(|pin| pin.hash)
            .filter(|hash| *hash != to_add.hash);
        let seen = to_add.pinned_before.as_ref().map(|(hash, _)| *hash);
        match approved {
            Some(hash) if Some(hash) != seen => Err(error(
                ErrorKind::Usage,
                APPROVED_VERSION_NOT_SHOWN,
                format!(
                    "The extension `{code}` was not added, and nothing was written or pinned: \
                     it replaces the version you approved at {hash}, which was not shown, so \
                     its changes against that version were not shown either."
                ),
            )),
            _ => Ok(()),
        }
    }

    /// The gates the user's extension `name` holds, which turning it off
    /// lets go (`cineris ext disable` asks first where there are any, the
    /// early review's M1): its hooks on a gating event, as the registration
    /// cache keeps them at its pin. One not pinned holds none.
    ///
    /// The pin is looked for among every pin the store holds, signed or
    /// not, as a session holds its gates whatever the pin's signature: a
    /// subcommand's core never has the person's approvals open, and a pin
    /// that does not count there still gates every session (the front-end
    /// part's finding on the review of the permission path). A store that
    /// cannot be read says nothing of what is pinned: what the extension
    /// holds is then not known. The cache's entry is taken only where its
    /// hash is the registration the pin carries under a signature that
    /// counts with the key the approvals are open with; otherwise, as in a
    /// subcommand's core, what it holds is not known.
    ///
    /// # Errors
    ///
    /// None today: with no state directory nothing is pinned.
    pub fn extension_gates(&self, _project: &Project, name: &str) -> Result<Gates, OpError> {
        let none = Gates {
            held: Vec::new(),
            unknown: false,
            hash: None,
        };
        let Some(state) = self.state_dir() else {
            return Ok(none);
        };
        let Ok(pins) =
            PinStore::new(state.pins_file(), Arc::clone(&self.inner.options.clock)).pins(None)
        else {
            return Ok(Gates {
                unknown: true,
                ..none
            });
        };
        let Some(hash) = pins
            .held()
            .iter()
            .find(|pin| pin.kind == TrustResourceKind::Extension && pin.name == name)
            .map(|pin| pin.hash)
        else {
            return Ok(none);
        };
        // What it registered at the hash pinned, as the cache keeps it, only
        // at the registration that pin carries under a signature that counts
        // with the key the approvals are open with: otherwise what it holds
        // is not known (a forged entry would let gates go unasked).
        let signed = self
            .verifier()
            .and_then(|verifier| {
                PinStore::new(state.pins_file(), Arc::clone(&self.inner.options.clock))
                    .pins(Some(&verifier))
                    .ok()
            })
            .filter(UserPins::counts)
            .and_then(|pins| {
                pins.get(&TrustResourceKind::Extension, name)
                    .filter(|pin| pin.hash == hash)
                    .and_then(|pin| pin.registration)
            });
        let loaded = RegistrationCache::new(state.registration_cache_file())
            .with_clock(Arc::clone(&self.inner.options.clock))
            .load();
        let registered = signed_entry(Some(&loaded.cache), &hash, name, signed).map(Registered::of);
        let held: Vec<String> = registered
            .iter()
            .flat_map(|registered| registered.hooks.iter())
            .filter(|hook| {
                hook.split(' ')
                    .next()
                    .and_then(cineris_ext::event::Event::parse)
                    .is_some_and(cineris_ext::event::Event::gates)
            })
            .map(|hook| format!("`{}`", in_code(hook)))
            .collect();
        Ok(Gates {
            held,
            unknown: registered.is_none(),
            hash: Some(hash),
        })
    }

    /// Writes `[extensions.<name>] enabled = false` into the user's own
    /// configuration (`cineris ext disable`), for an extension of the user's
    /// own, found or pinned; for a project's, says it is one.
    ///
    /// # Errors
    ///
    /// Of kind `usage` when no extension of that name is the user's or the
    /// project's, or the file cannot take the change.
    pub fn disable_extension(
        &self,
        project: &Project,
        name: &str,
    ) -> Result<DisableOutcome, OpError> {
        let usage = |message: String| error(ErrorKind::Usage, "extension_refused", message);
        let code = in_code(name).into_owned();
        let resolver = self.resolver(&project.root)?;
        let mine = self.config_dir().is_some_and(|config| {
            discover::names(&[Root::user(&config)], &resolver)
                .names
                .iter()
                .any(|(source, found)| *source == Source::User && found == name)
        }) || self
            .pin_store()
            .ok()
            .and_then(|store| store.pins(None).ok())
            .is_some_and(|pins| {
                pins.held()
                    .iter()
                    .any(|pin| pin.kind == TrustResourceKind::Extension && pin.name == name)
            });
        if !mine {
            let theirs =
                discover::names(&[Root::project(&resolver.root().to_fs_path())], &resolver)
                    .names
                    .iter()
                    .any(|(source, found)| *source == Source::Project && found == name);
            if theirs {
                return Ok(DisableOutcome::Project);
            }
            return Err(usage(format!(
                "No extension of yours is named `{code}`: none is in your folder of extensions, \
                 and none is pinned."
            )));
        }
        let file = self.user_config_file().ok_or_else(|| {
            usage(
                "Your configuration file could not be worked out: the home directory is not known."
                    .to_owned(),
            )
        })?;
        let shown = self.shown(&file);
        let done = cineris_config::write::disable_extension(&file, name).map_err(|failure| {
            usage(format!(
                "`{shown}` was not changed: {}",
                visible(&failure.to_string())
            ))
        })?;
        let effect = cineris_config::schema::keys()
            .into_iter()
            .find(|key| key.path == "extensions.*.enabled")
            .and_then(|key| key.effect)
            .unwrap_or(Effect::NextSession);
        let here = self.configuration_here(project);
        let in_force = here.as_ref().is_ok_and(|loaded| {
            loaded
                .settings
                .extensions
                .get(name)
                .is_some_and(|entry| !entry.enabled)
        });
        let enabled = cineris_config::KeyPath::new(["extensions", name, "enabled"]);
        let waits = here.as_ref().is_ok_and(|loaded| {
            loaded
                .withheld
                .iter()
                .any(|withheld| withheld.is_users() && withheld.key == enabled)
        });
        let (written, made) = match done {
            cineris_config::write::Disabled::Written { made } => (true, made),
            cineris_config::write::Disabled::Already => (false, false),
        };
        Ok(DisableOutcome::Done {
            file: shown,
            written,
            made,
            effect,
            in_force,
            waits,
        })
    }

    /// Whether the configuration in force here reads the user's own skill
    /// folders without asking (`permissions.read_skill_folders`), loaded as
    /// [`Core::disable_extension`] loads it after its write, and where that
    /// value comes from, as `cineris config show --origin` says it (`managed:
    /// /etc/cineris/config.toml:4`, `profile wide (user: ~/…:9)`). For
    /// `cineris setup skill-folders` and the first run, which write the
    /// user's file and then say when a managed file or the profile selected
    /// holds the value otherwise (the full review of step 28, its finding
    /// 15: reads turned off were said to be off where a managed lock or the
    /// profile kept them on).
    ///
    /// # Errors
    ///
    /// When the configuration cannot be loaded.
    pub fn skill_folders_in_force(&self, project: &Project) -> Result<(bool, String), OpError> {
        // With the approvals not open, the user's file is judged against
        // what its store holds read with no key: what a session opened with
        // them applies.
        let loaded = self.configuration_shown(project)?;
        let from = loaded
            .origin(&cineris_config::KeyPath::new([
                "permissions",
                "read_skill_folders",
            ]))
            .render(&self.inner.options.env);
        Ok((loaded.settings.permissions.read_skill_folders, from))
    }

    /// What removing the user's extension `name` would take away
    /// (`cineris ext remove`): its pin and its folder. Nothing is changed.
    ///
    /// # Errors
    ///
    /// Of kind `usage` when `name` cannot be an extension's, nothing of the
    /// name is the user's or the project's, or the pin store cannot be read.
    pub fn extension_removal(&self, project: &Project, name: &str) -> Result<Removal, OpError> {
        let usage = |message: String| error(ErrorKind::Usage, "extension_refused", message);
        let code = in_code(name).into_owned();
        if let Some(why) = folder_name_refused(name) {
            return Err(usage(format!("`{code}` cannot be removed: {why}.")));
        }
        let config = self.config_dir().ok_or_else(|| {
            usage(
                "No configuration directory could be worked out: the home directory is not known."
                    .to_owned(),
            )
        })?;
        let root = config.join(discover::USER_FOLDER);
        // Every pin, signed or not: a removal takes away what holds a gate,
        // whoever wrote it, and is the person's signed change.
        let pins = self.pin_store()?.pins(None).map_err(|failure| {
            usage(format!(
                "`{code}` was not removed: {}. Repair or remove the file first.",
                visible(&failure.to_string())
            ))
        })?;
        let held = |name: &str| {
            pins.held()
                .iter()
                .find(|pin| pin.kind == TrustResourceKind::Extension && pin.name == name)
        };
        // The name as the folder holds it, or as it is pinned: names that
        // differ only in case are one name on Windows, where a removal of
        // `Tracker` deleted `tracker` and left its pin (the early review's
        // L6). Its pin and its folder go by that one name.
        let held_name = std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .fold(None, |found: Option<String>, entry| {
                // The exact name before any other case of it.
                let better = entry == name || (found.is_none() && entry.eq_ignore_ascii_case(name));
                if better { Some(entry) } else { found }
            })
            .or_else(|| {
                pins.held()
                    .iter()
                    .filter(|pin| pin.kind == TrustResourceKind::Extension)
                    .map(|pin| pin.name.clone())
                    .find(|pinned| pinned.eq_ignore_ascii_case(name))
            });
        let name = held_name.as_deref().unwrap_or(name);
        let target = root.join(name);
        let pin = held(name).map(|pin| (pin.hash, pin.at.as_str().to_owned()));
        let folder = std::fs::symlink_metadata(&target)
            .ok()
            .map(|found| (self.shown(&target), found.file_type().is_symlink()));
        let project_only = pin.is_none() && folder.is_none() && {
            let resolver = self.resolver(&project.root)?;
            discover::names(&[Root::project(&resolver.root().to_fs_path())], &resolver)
                .names
                .iter()
                .any(|(source, found)| *source == Source::Project && found == name)
        };
        if pin.is_none() && folder.is_none() && !project_only {
            return Err(usage(format!(
                "No extension of yours is named `{code}`: none is in your folder of extensions, \
                 and none is pinned."
            )));
        }
        let hash = pin.as_ref().map(|(hash, _)| *hash).or_else(|| {
            folder
                .as_ref()
                .filter(|(_, link)| !link)
                .and_then(|_| Snapshot::read_unfollowed(&target).0.ok())
                .map(|snapshot| snapshot.hash())
        });
        Ok(Removal {
            name: name.to_owned(),
            pin,
            folder,
            hash,
            project_only,
            target,
            project: project.clone(),
        })
    }

    /// Removes the user's extension `removal` names: its pin taken away,
    /// and its folder deleted when `delete` (the person's yes naming it),
    /// never through a link. What is deleted is one name directly in the
    /// user's folder of extensions: [`Core::extension_removal`] builds it
    /// from a name that is one ([`folder_name_refused`]), as the folder's
    /// listing or its pin holds it, which is the guard (the full review of
    /// step 28, its finding 18: a check of the folder above it, resolved,
    /// compared the folder with itself, and was taken out). The folders
    /// above it are resolved by name when it is deleted
    /// (`docs/outstanding/a-folder-is-deleted-by-its-path-after-its-check.md`).
    ///
    /// Taking a pin away is the person's signed change of their pins (the
    /// signed approvals step; a pin can hold a gate, and a gate dropped
    /// quietly is a widening): `key`, which their password made at the yes,
    /// signs it, and the core's approvals are opened with it. With nothing
    /// pinned of the name, signed or not, there is nothing to sign, and
    /// `key` may be `None`.
    ///
    /// # Errors
    ///
    /// When it is a project's, it is pinned and no key is given, the key
    /// given may not sign (`Core::signing_key_refusal`; nothing is unpinned
    /// or deleted then), the pin store cannot be written (nothing is deleted
    /// then), or the folder cannot be deleted.
    pub fn remove_extension(
        &self,
        removal: &Removal,
        delete: bool,
        key: Option<&PersonKey>,
    ) -> Result<Removed, OpError> {
        let code = in_code(&removal.name).into_owned();
        if removal.project_only {
            return Err(error(
                ErrorKind::Usage,
                "extension_refused",
                format!(
                    "`{code}` is this project's extension, which is not removed here: `cineris \
                     permissions trust` approves the project's extensions, and `cineris \
                     permissions untrust` takes its trust away."
                ),
            ));
        }
        let failed = |message: String| error(ErrorKind::Internal, "extension_not_removed", message);
        // A key given that may not sign is refused before anything is
        // unpinned or deleted (the review of the permission path).
        if let Some(refusal) = key.and_then(|key| self.signing_key_refusal(key)) {
            return Err(error(
                ErrorKind::Usage,
                "key_refused",
                format!("`{code}` was not removed, and nothing was deleted: {refusal}."),
            ));
        }
        let (unpinned, summary) = if removal.pin.is_some() {
            let Some(key) = key else {
                return Err(error(
                    ErrorKind::Usage,
                    "extension_refused",
                    format!(
                        "`{code}` was not removed, and nothing was deleted: taking its pin away \
                         is signed with your key, and none was given."
                    ),
                ));
            };
            let unpin = PinChange::Unpin {
                kind: TrustResourceKind::Extension,
                name: removal.name.clone(),
            };
            let (pins, summary) =
                signed_pins(&self.pin_store()?, &[unpin], key).map_err(|failure| {
                    failed(format!(
                        "`{code}` was not removed, and nothing was deleted: its pin could not be \
                         taken away: {failure}"
                    ))
                })?;
            self.open_approvals(key)
                .map_err(|refusal| failed(refusal.to_string()))?;
            // The fold at the person's password, said with what was signed.
            let mut summary = summary;
            summary.extend(self.fold_at_password(key, &removal.project, None));
            // Neither signed nor held any more: its gates are let go.
            let gone = pins
                .held()
                .iter()
                .all(|pin| !(pin.kind == TrustResourceKind::Extension && pin.name == removal.name));
            (gone, summary)
        } else {
            (false, Vec::new())
        };
        let mut deleted = false;
        if delete && std::fs::symlink_metadata(&removal.target).is_ok() {
            deleted = delete_unfollowed(&removal.target).map_err(|failure| {
                failed(format!(
                    "`{code}` was unpinned, and its folder `{}` could not be deleted: {failure}",
                    self.shown(&removal.target)
                ))
            })?;
        }
        Ok(Removed {
            unpinned,
            deleted,
            summary,
        })
    }
}

/// Each extension of a session (`view`), or with none the user's own, as
/// [`status`] judges them now, from the same stores a session reads, with
/// what could not be read. Blocks.
pub(crate) fn listed_now(
    core: &Core,
    view: Option<&super::found::SessionView>,
) -> (Vec<ExtensionListed>, Vec<String>) {
    let options = &core.inner.options;
    let home = options.env.home();
    let (resolver, config, state, project, for_the_run, disabled) = match view {
        Some(view) => (
            Some(Arc::clone(&view.resolver)),
            view.config_dir.clone(),
            view.state.clone(),
            view.project.clone(),
            view.for_the_run.clone(),
            view.disabled.clone(),
        ),
        None => none_of(core),
    };
    let Some(resolver) = resolver else {
        return (Vec::new(), Vec::new());
    };
    let verifier = core.verifier();
    judge(
        &JudgedFrom {
            resolver: &resolver,
            config: config.as_deref(),
            state: state.as_ref(),
            project: project.as_ref(),
            verifier: verifier.as_ref(),
            for_the_run: &for_the_run,
            disabled: &disabled,
            clock: &options.clock,
            home: home.as_deref(),
        },
        judged,
    )
}

/// What `extensions/status` says of each extension: of a session, as its
/// finding loaded it and with the gates it holds; with none, of the user's
/// own, as a session with no project would find them (since step 28's third
/// pull request). Blocks.
pub(crate) fn status(
    core: &Core,
    view: Option<&super::found::SessionView>,
    gates: &[(String, String, String, String)],
) -> cineris_protocol::methods::ExtensionsStatusResult {
    use cineris_protocol::methods::{ComponentStatus, ExtensionsStatusResult, HeldGate};
    let (listed, problems) = listed_now(core, view);
    let extensions = listed
        .into_iter()
        .map(|one| {
            #[cfg(feature = "scripts")]
            let (loaded, unloaded) = match view {
                Some(view) => (
                    Some(view.loaded.iter().any(|(source, name, hash)| {
                        *source == one.source && *name == one.name && Some(*hash) == one.hash
                    })),
                    view.unloaded
                        .iter()
                        .find(|(source, name, _)| *source == one.source && *name == one.name)
                        .map(|(_, _, why)| why.clone()),
                ),
                None => (None, None),
            };
            // Without the script engine nothing is loaded, and what stands
            // approved says why.
            #[cfg(not(feature = "scripts"))]
            let (loaded, unloaded) = (None, super::without_engine::not_loaded(&one.standing));
            let (state, error) = component_state(&one.standing, loaded, unloaded);
            let held: Vec<HeldGate> = gates
                .iter()
                .filter(|(extension, ..)| *extension == one.name)
                .map(|(_, hook, event, why)| HeldGate {
                    hook: hook.clone(),
                    event: event.clone(),
                    why: why.clone(),
                })
                .collect();
            let registered = one.registered.clone().unwrap_or_default();
            ComponentStatus {
                name: visible(&one.name).into_owned(),
                state,
                tools: u32::try_from(registered.tools.len()).unwrap_or(u32::MAX),
                error,
                source: Some(match one.source {
                    Source::User => cineris_protocol::methods::ExtensionSource::User,
                    Source::Project => cineris_protocol::methods::ExtensionSource::Project,
                }),
                standing: Some(wire_standing(&one.standing)),
                folder: one.folder.clone(),
                hash: one.hash.map(|hash| hash.to_string()),
                commands: registered.commands,
                hooks: registered.hooks,
                gates: held,
            }
        })
        .collect();
    ExtensionsStatusResult {
        extensions,
        problems,
    }
}

/// Where a session's extensions are judged from, as `extensions/status`
/// and a build without the script engine judge them: the session's
/// resolver, the configuration directory the user's are in, the state
/// directory of the stores and the cache, the project's key while it is
/// trusted, a yes the trust store could not keep, and the names turned off.
pub(crate) struct JudgedFrom<'a> {
    pub(crate) resolver: &'a cineris_base::PathResolver,
    pub(crate) config: Option<&'a Path>,
    pub(crate) state: Option<&'a cineris_config::StateDir>,
    pub(crate) project: Option<&'a cineris_protocol::ProjectKey>,
    /// The key the stores' signatures are checked with: the person's, when
    /// they opened their approvals.
    pub(crate) verifier: Option<&'a Verifier>,
    pub(crate) for_the_run: &'a [Definition],
    pub(crate) disabled: &'a [String],
    pub(crate) clock: &'a cineris_base::SharedClock,
    pub(crate) home: Option<&'a Path>,
}

/// What `with` makes of the extensions `from` names, judged as a session
/// would judge them, the stores of approvals, the folders and the
/// registration cache read first; and what could not be read, each a
/// sentence. Blocks.
pub(crate) fn judge<R>(
    from: &JudgedFrom<'_>,
    with: impl FnOnce(&Judging<'_>) -> R,
) -> (R, Vec<String>) {
    let clock = from.clock;
    let home = from.home;
    let mut problems = Vec::new();
    let (pins, pins_held) = match from.state {
        Some(state) => pins_judged(state, clock, from.verifier, home),
        None => (Ok(UserPins::default()), Vec::new()),
    };
    let trust = match (from.state, from.project) {
        (Some(state), Some(key)) => {
            cineris_policy::TrustStore::new(state.trust_file(), Arc::clone(clock))
                .project(key, from.verifier)
                .map_err(|_| {
                    format!(
                        "the trust store `{}` could not be read",
                        in_code(&shown_path(&state.trust_file(), home))
                    )
                })
        }
        _ => Ok(ProjectTrust::untrusted()),
    };
    for problem in [pins.as_ref().err(), trust.as_ref().err()]
        .into_iter()
        .flatten()
    {
        problems.push(problem.clone());
    }
    let user = from
        .config
        .map(|config| discover::discover(&[Root::user(config)], from.resolver));
    let project_found = from
        .project
        .map(|_| super::found::in_project(from.resolver, clock).0);
    let cache = from.state.map(|state| {
        RegistrationCache::new(state.registration_cache_file())
            .with_clock(Arc::clone(clock))
            .load()
    });
    let made = with(&Judging {
        user: user.as_ref(),
        project: project_found.as_ref(),
        project_trusted: from.project.is_some(),
        pins: pins.as_ref().map_err(Clone::clone),
        pins_held: &pins_held,
        trust: trust.as_ref().map_err(Clone::clone),
        for_the_run: from.for_the_run,
        disabled: from.disabled,
        cache: cache.as_ref().map(|loaded| &loaded.cache),
        confined: false,
    });
    (made, problems)
}

/// The user's pins as a listing and a session judge them: those that count
/// with `verifier`, or why none does, in words that follow a colon. A store
/// that cannot be read, and pins that do not count (no key, unsigned, or not
/// the person's), leave each of the user's extensions unjudged: not loaded,
/// and holding the gates its cached registration or manifest names (the
/// signed approvals step). With pins that do not count, every pin the store
/// holds, signed or not, is given too ([`Judging::pins_held`]): one gone or
/// left out holds its gates by it.
pub(crate) fn pins_judged(
    state: &cineris_config::StateDir,
    clock: &cineris_base::SharedClock,
    verifier: Option<&Verifier>,
    home: Option<&Path>,
) -> (Result<UserPins, String>, Vec<UserPin>) {
    let file = state.pins_file();
    match PinStore::new(&file, Arc::clone(clock)).pins(verifier) {
        Ok(pins) if pins.counts() => (Ok(pins), Vec::new()),
        Ok(pins) => (
            Err(format!(
                "your approvals of your own extensions (`{}`) do not count in this session: {}",
                in_code(&shown_path(&file, home)),
                crate::person::uncounted(pins.checked())
            )),
            pins.held().to_vec(),
        ),
        Err(failure) => (
            Err(super::found::with_paths_shown(
                &failure.to_string(),
                &[&file],
                home,
            )),
            Vec::new(),
        ),
    }
}

/// Makes `changes` to the user's pins in `store` as the person's yes does:
/// proposed against the pins as they stand with `key`, signed with it, and
/// committed. Gives the pins after, and the proposal's summary for the
/// front end to say (the pins it carries as held among it). With nothing to
/// change, the pins as they are, and no summary.
fn signed_pins(
    store: &PinStore,
    changes: &[PinChange],
    key: &PersonKey,
) -> Result<(UserPins, Vec<String>), PinError> {
    let verifier = key.verifier();
    match store.propose(changes, &verifier)? {
        Some(proposal) => Ok((
            store.commit(&proposal, &key.sign(proposal.statement()), &verifier)?,
            proposal.summary().to_vec(),
        )),
        None => Ok((store.pins(Some(&verifier))?, Vec::new())),
    }
}

/// The state an extension is in, from its standing and, in a session,
/// whether the session loaded it (`loaded`) and why its gate refuses where
/// it stands approved and could not be loaded (`unloaded`).
pub(crate) fn component_state(
    standing: &ExtensionStanding,
    loaded: Option<bool>,
    unloaded: Option<String>,
) -> (cineris_protocol::methods::ComponentState, Option<String>) {
    use cineris_protocol::methods::ComponentState;
    match (standing, loaded, unloaded) {
        (_, _, Some(why)) => (ComponentState::Failed, Some(why)),
        (ExtensionStanding::Approved, Some(true) | None, _) => (ComponentState::Ready, None),
        // Approved as found, and not loaded yet: at the next turn.
        (ExtensionStanding::Approved, Some(false), _) => (
            ComponentState::Starting,
            Some("approved as it is found now, and loaded at the session's next turn".to_owned()),
        ),
        (
            ExtensionStanding::Changed | ExtensionStanding::NotApproved | ExtensionStanding::Held,
            ..,
        ) => (ComponentState::NeedsApproval, Some(standing.words())),
        (
            ExtensionStanding::TurnedOff
            | ExtensionStanding::NotUsed(_)
            | ExtensionStanding::ProjectNotTrusted,
            ..,
        ) => (ComponentState::Disabled, Some(standing.words())),
        _ => (ComponentState::Failed, Some(standing.words())),
    }
}

/// What a status with no session looks in.
type Lookin = (
    Option<Arc<cineris_base::PathResolver>>,
    Option<PathBuf>,
    Option<cineris_config::StateDir>,
    Option<cineris_protocol::ProjectKey>,
    Vec<Definition>,
    Vec<String>,
);

/// What a status with no session looks in: the user's own folder, the
/// core's own configuration, no project.
fn none_of(core: &Core) -> Lookin {
    let resolver = core
        .config_dir()
        .and_then(|config| core.resolver(&config).ok())
        .map(Arc::new);
    let disabled = core
        .inner
        .user()
        .settings
        .extensions
        .iter()
        .filter(|(_, entry)| !entry.enabled)
        .map(|(name, _)| name.clone())
        .collect();
    (
        resolver,
        core.config_dir(),
        core.state_dir(),
        None,
        Vec::new(),
        disabled,
    )
}

fn wire_standing(standing: &ExtensionStanding) -> cineris_protocol::methods::ExtensionStanding {
    use cineris_protocol::methods::ExtensionStanding as Wire;
    match standing {
        ExtensionStanding::Approved => Wire::Approved,
        ExtensionStanding::Changed => Wire::Changed,
        ExtensionStanding::NotApproved => Wire::NotApproved,
        ExtensionStanding::TurnedOff => Wire::TurnedOff,
        ExtensionStanding::Unjudged(_) => Wire::Unjudged,
        ExtensionStanding::NotUsed(_) => Wire::NotUsed,
        ExtensionStanding::ProjectNotTrusted => Wire::ProjectNotTrusted,
        ExtensionStanding::Gone => Wire::Gone,
        ExtensionStanding::LeftOut(_) => Wire::LeftOut,
        // The protocol has no word of its own for it: it is said as what it
        // is, not approved, never as one approved at another hash (the
        // second review of the signed approvals, finding 1); the status's
        // text says that its gating hooks hold.
        ExtensionStanding::Held => Wire::NotApproved,
    }
}

/// `name` as a key of a TOML table's header: bare when it can be, quoted
/// otherwise (`acme.lint` is one key, `"acme.lint"`).
pub(crate) fn toml_key(name: &str) -> String {
    let bare = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

#[cfg(test)]
mod tests;
