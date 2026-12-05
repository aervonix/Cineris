//! What a front end works out of a self-written extension's review
//! (`extension/review`) from the request's files alone, with the core's
//! own functions (step 29's design, section 3, "What the front end works
//! out itself"): the files' hash, the registration's hash the pin must
//! carry, the manifest in the approval's words, the broad capabilities and
//! the text it adds to the system prompt.
//!
//! These are the functions the core itself, `cineris ext add` and the
//! trust question word an extension with ([`super::found`]'s
//! `in_words_where` and `prompt_shown`, [`cineris_ext::broad::flags`],
//! [`Entry::hash`]), so that one extension is described one way wherever
//! it is approved. Nothing here is taken from the request's own words: the
//! manifest is read from its files, and the registration is rebuilt from
//! what the request reports it registered, which the front end shows.

use std::collections::BTreeMap;
use std::sync::Arc;

use cineris_base::ContentHash;
use cineris_ext::cache::Entry;
use cineris_ext::folder::Snapshot;
use cineris_ext::manifest::Manifest;
use cineris_ext::registration::{CommandDef, HookDef, Registration, ToolDef};
use cineris_policy::{Approved as Pinned, Definition, PinChange, PinStore};
use cineris_protocol::methods::{
    ApprovalProposal, ExtensionReviewRequest, ReviewFile, ReviewRegistered, TrustResourceKind,
};

use super::found::{in_words_where, prompt_shown};

/// What a review is worked out to from its request's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRead {
    /// The hash of the request's files, lowercase hexadecimal: what the pin
    /// must name, and what the request's `hash` must be.
    pub hash: String,
    /// The hash of the registration cache's entry that the files' manifest,
    /// the registration the request reports and the prompt file make
    /// ([`Entry::hash`]): what the pin must carry as its registration.
    pub registration: String,
    /// The manifest's main module.
    pub main: String,
    /// The manifest in the approval's words, as an extension of the user's
    /// own, loaded in every workspace, is said to be able to act.
    pub words: String,
    /// The broad capabilities, one sentence each, every text of the
    /// extension's shown as code and escaped.
    pub flags: Vec<String>,
    /// The whole text it adds to the system prompt, quoted and escaped as
    /// its author's words: `None` when it adds none.
    pub prompt: Option<String>,
}

/// The registration `registered` reports, as the cache keeps it.
#[must_use]
pub fn registration_of(registered: &ReviewRegistered) -> Registration {
    Registration {
        tools: registered
            .tools
            .iter()
            .map(|tool| ToolDef {
                name: tool.name.clone(),
                description: tool.description.clone(),
                input: tool.input_schema.clone(),
                read_only: tool.read_only,
            })
            .collect(),
        commands: registered
            .commands
            .iter()
            .map(|command| CommandDef {
                name: command.name.clone(),
                description: command.description.clone(),
                arguments: command.arguments.clone(),
            })
            .collect(),
        hooks: registered
            .hooks
            .iter()
            .map(|hook| HookDef {
                event: hook.event.clone(),
                tools: hook.tools.clone(),
                observe: hook.observe,
                timeout_ms: hook.timeout_ms,
            })
            .collect(),
    }
}

/// `request` worked out from its files, with `confined` saying whether
/// programs an extension runs are confined here (as `ext add` asks it of
/// the sandbox).
///
/// # Errors
///
/// Why it cannot be read, as a sentence: its files are not a proposal (a
/// path given twice, too many, too large), its manifest does not read, or
/// it names another extension than the request does.
pub fn read(request: &ExtensionReviewRequest, confined: bool) -> Result<ReviewRead, String> {
    // A proposal's files are held to a proposal's rules; a hand edit's
    // (`changed_outside`) are a folder's, read whole within the folder's
    // caps (step 29's design, section 1), whatever its names and text: every
    // character that acts unseen is shown as its escape all the same.
    let snapshot = if request.changed_outside {
        folder_of(&request.files)?
    } else {
        snapshot_of(&request.files)?
    };
    // The version a change is diffed against is the one it names: its
    // files hash to the approved hash, or the diff would show a change from
    // something the person never approved. It was approved as a folder,
    // within the folder's caps, by a proposal or by `cineris ext add`.
    if let Some(approved) = &request.approved
        && let Some(before) = &approved.files
    {
        let hash = folder_of(before)
            .map_err(|why| format!("the version it is diffed against does not read: {why}"))?
            .hash()
            .to_hex();
        if hash != approved.hash {
            return Err(format!(
                "the version it is diffed against hashes to {}, not to the approved version it \
                 names ({}), so the diff would not be from what you approved",
                short(&hash),
                short(&approved.hash)
            ));
        }
    }
    let manifest = Manifest::of(&snapshot).map_err(|error| error.to_string())?;
    if manifest.name != request.name {
        return Err(format!(
            "its manifest names the extension `{}`, and the review `{}`",
            cineris_base::in_code(&manifest.name),
            cineris_base::in_code(&request.name)
        ));
    }
    let registration = registration_of(&request.registered);
    let flags = cineris_ext::broad::flags(&manifest, &registration)
        .into_iter()
        .map(|flag| flag.words)
        .collect();
    let prompt_text = manifest
        .prompt
        .as_deref()
        .and_then(|file| snapshot.file(file))
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
    let entry = Entry::new(&manifest, registration, prompt_text);
    Ok(ReviewRead {
        hash: snapshot.hash().to_hex(),
        registration: entry.hash().to_hex(),
        main: manifest.main.clone(),
        // A user's extension is loaded in every workspace (`ext add`'s M3).
        words: in_words_where(&manifest, confined, false),
        flags,
        prompt: prompt_shown(&manifest, &snapshot),
    })
}

/// `files` as the folder they would make: a path given twice is refused.
fn snapshot_of(files: &[ReviewFile]) -> Result<Snapshot, String> {
    let mut by_path = BTreeMap::new();
    for file in files {
        if by_path
            .insert(file.path.clone(), file.text.clone())
            .is_some()
        {
            return Err(format!(
                "the file `{}` is given twice",
                cineris_base::in_code(&file.path)
            ));
        }
    }
    cineris_ext::proposal::snapshot(&by_path).map_err(|error| error.to_string())
}

/// `files` as a folder read whole makes them, within the folder's caps
/// (`cineris_ext::folder`): a path given twice is refused, and so are more
/// files, or more bytes, than a folder is read with.
fn folder_of(files: &[ReviewFile]) -> Result<Snapshot, String> {
    use cineris_ext::folder::{MAX_FILE_BYTES, MAX_FILES, MAX_TOTAL_BYTES};
    if files.len() > MAX_FILES {
        return Err(format!(
            "it holds {} files, more than an extension's folder may ({MAX_FILES})",
            files.len()
        ));
    }
    let mut by_path = BTreeMap::new();
    let mut total: u64 = 0;
    for file in files {
        let bytes = file.text.as_bytes().to_vec();
        let size = bytes.len() as u64;
        if size > MAX_FILE_BYTES {
            return Err(format!(
                "the file `{}` is larger than an extension's file may be",
                cineris_base::in_code(&file.path)
            ));
        }
        total = total.saturating_add(size);
        if by_path.insert(file.path.clone(), bytes).is_some() {
            return Err(format!(
                "the file `{}` is given twice",
                cineris_base::in_code(&file.path)
            ));
        }
    }
    if total > MAX_TOTAL_BYTES {
        return Err("its files are larger in all than an extension's folder may be".to_owned());
    }
    Ok(Snapshot::from_files(by_path))
}

/// Whether `old`, as the pins stand, is `pin` of a proposal: its kind, name
/// and hash.
fn same_pin(old: &cineris_policy::UserPin, pin: &cineris_protocol::methods::ProposedPin) -> bool {
    old.kind.as_str() == pin.kind.as_str() && old.name == pin.name && old.hash.to_hex() == pin.hash
}

/// What a yes to the approval of `name` changes besides that approval,
/// from the pins as they stand (`before`, with the open key) and the
/// proposal's next file (`next_pins`, `next_held`): each entry the held
/// list gains (in the store's words from `summary`, where it has them),
/// each held entry it loses other than `name`'s own, and each pin of the
/// signed set that goes, `name`'s own aside. Nothing for a held entry kept
/// as it is.
fn changes_of(
    before: &cineris_policy::UserPins,
    next_pins: &[cineris_protocol::methods::ProposedPin],
    next_held: &[cineris_protocol::methods::ProposedPin],
    name: &str,
    summary: &[String],
) -> Vec<String> {
    let ours = |kind: &TrustResourceKind, of: &str| {
        kind.as_str() == TrustResourceKind::Extension.as_str() && of == name
    };
    let code = |text: &str| cineris_base::in_code(text).into_owned();
    let mut changes = Vec::new();
    for pin in next_held {
        if before.held_list().iter().any(|old| same_pin(old, pin)) {
            continue;
        }
        let start = format!(
            "the {} `{}`, kept as held",
            pin.kind.as_str(),
            code(&pin.name)
        );
        changes.push(
            summary
                .iter()
                .find(|line| line.starts_with(&start))
                .cloned()
                .unwrap_or(start),
        );
    }
    for old in before.held_list() {
        if !ours(&old.kind, &old.name) && !next_held.iter().any(|pin| same_pin(old, pin)) {
            changes.push(format!(
                "let go of the held {} `{}`",
                old.kind.as_str(),
                code(&old.name)
            ));
        }
    }
    for old in before.named() {
        let kept = next_pins
            .iter()
            .chain(next_held)
            .any(|pin| same_pin(old, pin));
        if !ours(&old.kind, &old.name) && !kept {
            changes.push(format!(
                "take away the approval of the {} `{}`",
                old.kind.as_str(),
                code(&old.name)
            ));
        }
    }
    changes
}

/// The first twelve digits of a hash, as the pins' summaries show one.
fn short(hash: &str) -> String {
    cineris_base::visible(hash.get(..12).unwrap_or(hash)).into_owned()
}

/// What the person's pins say of a review now, worked out with their open
/// key ([`crate::core::Core::pins_now`]): the version they approve of its
/// name, and what the store proposes for a yes, with what that changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinsNow {
    /// The hash the pins approve of the extension's name now, lowercase
    /// hexadecimal: `None` when they approve none.
    pub approved: Option<String>,
    /// What the store proposes now for this one approval, as a front end
    /// is given a proposal to sign.
    pub proposal: ApprovalProposal,
    /// The approval itself, in the store's words.
    pub approval: String,
    /// What else a yes changes, worked out from the pins as they stand with
    /// the open key against the proposal's next file, one line each: each
    /// entry put in the held list (a pin of a set that does not count with
    /// the key, moved there), in the store's words, each held entry taken
    /// out of it other than this extension's own, and each pin of the
    /// signed set dropped. A held entry kept as it is is no change.
    pub changes: Vec<String>,
    /// How many entries of the held list stay in it as they are.
    pub held_kept: usize,
}

impl PinsNow {
    /// What the approval changes besides the approval itself: what a yes
    /// would also sign.
    #[must_use]
    pub fn also(&self) -> &[String] {
        &self.changes
    }

    /// What a review shows of it: the approval, what else changes, and a
    /// plain line of how many held entries stay as they are.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![self.approval.clone()];
        lines.extend(self.changes.iter().cloned());
        match self.held_kept {
            0 => {}
            1 => lines.push("1 other entry stays held, as it is".to_owned()),
            kept => lines.push(format!("{kept} other entries stay held, as they are")),
        }
        lines
    }
}

impl crate::core::Core {
    /// What the person's pins say now of the approval of `request` as
    /// `read` works it out: what they approve of its name, and what the
    /// store proposes for this one pin, worked out afresh with the open key
    /// and never taken from the request. `None` while the approvals are
    /// locked, when none of it can be known. In this process only; blocks.
    ///
    /// # Errors
    ///
    /// Why not, as a sentence: there is no state directory, the pins could
    /// not be read, or approving it would change nothing.
    pub fn pins_now(
        &self,
        request: &ExtensionReviewRequest,
        read: &ReviewRead,
    ) -> Result<Option<PinsNow>, String> {
        let Some(verifier) = self.verifier() else {
            return Ok(None);
        };
        let state = self
            .state_dir()
            .ok_or_else(|| "no state directory is known, so your pins cannot be read".to_owned())?;
        let (Some(hash), Some(registration)) = (
            ContentHash::from_hex(&read.hash),
            ContentHash::from_hex(&read.registration),
        ) else {
            return Err("its hash does not read".to_owned());
        };
        let store = PinStore::new(state.pins_file(), Arc::clone(&self.inner.options.clock));
        let unread =
            |error: cineris_policy::PinError| format!("your pins could not be read: {error}");
        let before = store.pins(Some(&verifier)).map_err(unread)?;
        let approved = before
            .get(&TrustResourceKind::Extension, &request.name)
            .map(|pin| pin.hash.to_hex());
        let change = [PinChange::Pin(Pinned {
            definition: Definition {
                kind: TrustResourceKind::Extension,
                name: request.name.clone(),
                hash,
            },
            registration: Some(registration),
        })];
        let proposed = store
            .propose(&change, &verifier)
            .map_err(unread)?
            .ok_or_else(|| "approving it would change nothing of your pins".to_owned())?;
        let proposal = proposed.view();
        let ApprovalProposal::UserPins {
            pins: next_pins,
            held: next_held,
            ..
        } = &proposal
        else {
            return Err("the store proposed something other than your own pins".to_owned());
        };
        let summary = proposed.summary();
        let changes = changes_of(&before, next_pins, next_held, &request.name, summary);
        let held_kept = before
            .held_list()
            .iter()
            .filter(|old| next_held.iter().any(|pin| same_pin(old, pin)))
            .count();
        let approval = summary.first().cloned().unwrap_or_default();
        Ok(Some(PinsNow {
            approved,
            approval,
            changes,
            held_kept,
            proposal,
        }))
    }

    /// For a test: pins the user's extension `name` at `hash` with
    /// `registration` (both lowercase hexadecimal), signed with `key`, as a
    /// yes to its approval would, writing no folder. Gives the summary the
    /// store worked out for it.
    ///
    /// # Errors
    ///
    /// When a hash does not read, there is no state directory, or the pins
    /// cannot be read or written, or would not change.
    #[cfg(feature = "test-hooks")]
    pub fn pin_extension_for_tests(
        &self,
        key: &cineris_policy::signed::PersonKey,
        name: &str,
        hash: &str,
        registration: &str,
    ) -> Result<Vec<String>, String> {
        let state = self.state_dir().ok_or("no state directory")?;
        let store = PinStore::new(state.pins_file(), Arc::clone(&self.inner.options.clock));
        let (Some(hash), Some(registration)) = (
            ContentHash::from_hex(hash),
            ContentHash::from_hex(registration),
        ) else {
            return Err("a hash does not read".to_owned());
        };
        let change = [PinChange::Pin(Pinned {
            definition: Definition {
                kind: TrustResourceKind::Extension,
                name: name.to_owned(),
                hash,
            },
            registration: Some(registration),
        })];
        let verifier = key.verifier();
        let proposal = store
            .propose(&change, &verifier)
            .map_err(|error| error.to_string())?
            .ok_or("nothing changes")?;
        let signature = key.sign(proposal.statement());
        store
            .commit(&proposal, &signature, &verifier)
            .map_err(|error| error.to_string())?;
        Ok(proposal.summary().to_vec())
    }

    /// [`read`], with whether programs are confined worked out as `cineris
    /// ext add` works it out, for the workspace of the session the review
    /// is of; as not confined when that session is not open here, which
    /// says more of what the programs could do, never less. Blocks: it may
    /// look at the sandbox.
    ///
    /// # Errors
    ///
    /// As [`read`].
    pub fn review_read(&self, request: &ExtensionReviewRequest) -> Result<ReviewRead, String> {
        let live = self.live(&request.session_id).ok();
        let confined = live.is_some_and(|live| {
            let loaded = live.loaded();
            let workspace = live.handle.state().workspace;
            cineris_base::PathResolver::new(
                std::path::Path::new(&workspace),
                crate::assemble::path_options(&self.inner),
            )
            .is_ok_and(|resolver| {
                crate::assemble::programs_confined(
                    &self.inner,
                    &loaded,
                    resolver.root(),
                    self.state_dir().as_ref(),
                )
            })
        });
        read(request, confined)
    }
}

/// An author's text (a tool's or a command's description) as a review shows
/// it, as every approval does: trimmed, quoted so that it cannot close its
/// quote, and escaped, between double quotes.
#[must_use]
pub fn authors_words(text: &str) -> String {
    super::found::quoted_shown(text)
}

/// What a hook on `event` lets an extension see, in the harness's words:
/// worked out here from the event's name, never taken from a request.
#[must_use]
pub fn hook_sees(event: &str) -> &'static str {
    cineris_ext::event::Event::parse(event)
        .map_or("an event this build does not know", |event| event.sees())
}
