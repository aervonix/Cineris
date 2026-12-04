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

use cineris_ext::cache::Entry;
use cineris_ext::manifest::Manifest;
use cineris_ext::registration::{CommandDef, HookDef, Registration, ToolDef};
use cineris_protocol::methods::{ExtensionReviewRequest, ReviewRegistered};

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
    let mut files = BTreeMap::new();
    for file in &request.files {
        if files.insert(file.path.clone(), file.text.clone()).is_some() {
            return Err(format!(
                "the file `{}` is given twice",
                cineris_base::in_code(&file.path)
            ));
        }
    }
    let snapshot = cineris_ext::proposal::snapshot(&files).map_err(|error| error.to_string())?;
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

impl crate::core::Core {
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
