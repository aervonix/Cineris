//! A hand edit's review, `extensions/review` (`docs/steps/29/answered.md`,
//! section 5, "A hand edit is told from an approved change by the pin's
//! hash", and section 7): the way back for an extension of the user's
//! whose files changed outside a proposal, or that was never approved.
//!
//! The person asks for it (`/extensions` in the application); only a `user`
//! client may (`Core`'s handler refuses every other role). Then, in order:
//!
//! 1. **Refused, with nothing read,** where no client of the session can
//!    sign a review, where the person's approvals are locked and no front
//!    end in this process can open them, and for an extension the session
//!    does not hold of the user's: a project's (approved through the
//!    project's trust question), one that stands approved as it is, one
//!    turned off, gone or unreadable, and an unknown name.
//! 2. **The folder read once,** through handles that follow no link, its
//!    own name included (`Snapshot::read_unfollowed`, as `cineris ext add`
//!    reads), within the folder's caps.
//! 3. **The checks** in their child: parse and registration (a hand edit
//!    has no tests), as `ext add`'s evaluation.
//! 4. **The same review as a proposal's** ([`ProposeTool::ask`]), marked
//!    `changed_outside`: the files whole, the diff against the approved
//!    copy where the pins approve a version of the name, what is at the
//!    destination, what a yes changes. The locked-approvals path is a
//!    proposal's: the application opens them at the yes.
//! 5. **A signed yes** goes through the session's approval, a proposal's
//!    ([`super::Approve`]): the approved copy and the cache's entry, the pin
//!    committed, the folder put back as shown if it changed after the read
//!    (one that still holds it is left, as `ext add` leaves one it approves
//!    in place), and the session settled at once, a held extension's gates
//!    released into its hooks with no moment between. A rejection changes
//!    nothing: the extension stays held, and nothing is remembered of it.

use std::collections::BTreeMap;
use std::sync::Arc;

use cineris_base::{CancelToken, in_code, visible};
use cineris_ext::checks::Input;
use cineris_ext::folder::Snapshot;
use cineris_ext::manifest::Manifest;
use cineris_ext::source::Source;
use cineris_protocol::SessionId;
use cineris_protocol::methods::ExtensionsReviewResult;
use cineris_tools::run_blocking;

use super::{Asked, Asking, LOCKED_HERE, NOTHING_WRITTEN, ProposeTool};
use crate::ext::approving::Approved;
use crate::ext::found::{shown_path, with_paths_shown};
use crate::ext::manage::{ExtensionListed, ExtensionStanding};

impl ProposeTool {
    /// Puts the review of the user's extension `name` to the person, as it
    /// is now in its folder, in the session `session`, whose extensions
    /// stand as `listed` judges them now, and acts on their answer. Waits
    /// for the answer. `settle` says when a yes settles the session: at once
    /// only while no turn runs, since this review belongs to no turn and an
    /// extension's tool may be running under one.
    ///
    /// # Errors
    ///
    /// Why no review was put, as a sentence for the person: nothing was
    /// read, written or run then but the checks.
    pub(crate) async fn review_hand_edit(
        &self,
        session: &SessionId,
        name: &str,
        listed: &[ExtensionListed],
        settle: crate::ext::approving::Settle,
    ) -> Result<ExtensionsReviewResult, String> {
        // 1. What refuses it before anything is read.
        if self.parts.policy.reviewers().is_empty() {
            return Err(
                "No front end of this session can review and sign an extension, so the \
                        review cannot be put to you here."
                    .to_owned(),
            );
        }
        let Some(core) = self.parts.core.upgrade() else {
            return Err("The harness is ending.".to_owned());
        };
        let locked = core.person.verifier().is_none();
        if locked && !self.parts.unlocks {
            return Err(format!(
                "{LOCKED_HERE} Your approvals open with your password: as a session opens, or at \
                 any approval you are asked for."
            ));
        }
        let (Some(pins_file), Some(users)) = (self.parts.pins.clone(), self.parts.users.clone())
        else {
            return Err(
                "This session has no state directory or no configuration directory, so no \
                 approval of an extension of yours can be kept."
                    .to_owned(),
            );
        };
        held(listed, name, locked)?;
        // One review at a time in the session: a proposal's may be open.
        let Ok(_one) = self.one.try_lock() else {
            return Err(
                "Another review of an extension is open in this session: answer it first."
                    .to_owned(),
            );
        };
        // 2. The folder, read once.
        let target = users.join(name);
        let home = self.parts.home.clone();
        let read = {
            let name = name.to_owned();
            run_blocking(&CancelToken::new(), move |_| {
                read_folder(&target, &name, home.as_deref())
            })
            .await
        };
        let (snapshot, manifest, files) = match read {
            Ok(read) => read?,
            Err(_) => return Err("Its folder's read did not finish.".to_owned()),
        };
        // 3. The checks, in their child: parse and registration.
        let launcher = {
            let sandbox = Arc::clone(&self.parts.sandbox);
            run_blocking(&CancelToken::new(), move |_| sandbox.bare_launcher())
                .await
                .map_err(|_| "Its checks could not be started.".to_owned())?
        };
        let checks = crate::ext::checks::Checks::new(&core, launcher);
        let person = Arc::clone(&core.person);
        drop(core);
        let input = Input::folder(
            name.to_owned(),
            snapshot.clone(),
            self.parts.resolver.root().to_string(),
        );
        let passed = checks
            .run(&input, &manifest, &snapshot)
            .await
            .map_err(|refused| {
                format!(
                    "Your extension `{}` did not pass its checks as it is now, so it was not put \
                     to you: {} {NOTHING_WRITTEN}",
                    in_code(name),
                    refused.words()
                )
            })?;
        // 4 and 5: the same review as a proposal's, and its answer.
        let cancel = CancelToken::new();
        let asked = self
            .ask(Asking {
                name,
                files: &files,
                snapshot: &snapshot,
                passed: &passed,
                session: session.clone(),
                turn: None,
                changed_outside: true,
                settle,
                cancel: &cancel,
                person: &person,
                pins_file: &pins_file,
            })
            .await;
        Ok(answered(name, asked))
    }
}

/// Whether the session holds `name` of the user's, as `listed` judges it:
/// changed since it was approved, never approved, or held beside approvals
/// that count; or, while the approvals are locked (`locked`), not judged,
/// since nothing the person approved can be counted until the yes opens
/// them.
///
/// # Errors
///
/// Why not, as a sentence: a project's extension, one that stands approved
/// as it is, one turned off, gone, unreadable or not judged, or an unknown
/// name.
pub(crate) fn held(listed: &[ExtensionListed], name: &str, locked: bool) -> Result<(), String> {
    let code = in_code(name);
    let Some(mine) = listed
        .iter()
        .find(|one| one.source == Source::User && one.name == name)
    else {
        if listed
            .iter()
            .any(|one| one.source == Source::Project && one.name == name)
        {
            return Err(format!(
                "`{code}` is this project's extension: it is changed in the project's files and \
                 approved through the project's trust question (when a session opens, or with \
                 `cineris permissions trust`), not reviewed here."
            ));
        }
        return Err(format!(
            "This session has no extension of yours named `{code}`."
        ));
    };
    match &mine.standing {
        ExtensionStanding::Changed | ExtensionStanding::NotApproved | ExtensionStanding::Held => {
            Ok(())
        }
        ExtensionStanding::Unjudged(_) if locked => Ok(()),
        ExtensionStanding::Approved => Err(format!(
            "Your extension `{code}` stands approved as it is: its files are the ones you \
             approved, so there is nothing to review."
        )),
        ExtensionStanding::TurnedOff => Err(format!(
            "Your extension `{code}` is turned off in your configuration, so it is not loaded \
             whatever its files: turn it on first, then review it."
        )),
        ExtensionStanding::Gone => Err(format!(
            "Your extension `{code}` is gone from its folder, so there is nothing to review."
        )),
        other => Err(format!(
            "Your extension `{code}` cannot be reviewed now: {}.",
            other.words()
        )),
    }
}

/// What a hand edit's review reads: the snapshot of the folder at
/// `target`, read once through handles that follow no link, its own name
/// included; its manifest, which must name `name`; and its files as text.
/// Blocks.
///
/// # Errors
///
/// Why it cannot be reviewed, as a sentence.
fn read_folder(
    target: &std::path::Path,
    name: &str,
    home: Option<&std::path::Path>,
) -> Result<(Snapshot, Manifest, BTreeMap<String, String>), String> {
    let code = in_code(name);
    let shown = shown_path(target, home);
    let refused = |why: &str| {
        format!("Your extension `{code}` (`{shown}`) cannot be reviewed: {why}. {NOTHING_WRITTEN}")
    };
    let snapshot = Snapshot::read_unfollowed(target).0.map_err(|failure| {
        refused(&visible(&with_paths_shown(
            &failure.to_string(),
            &[target],
            home,
        )))
    })?;
    let manifest = Manifest::of(&snapshot).map_err(|failure| {
        refused(&format!(
            "its manifest cannot be read: {}",
            visible(&failure.to_string())
        ))
    })?;
    if manifest.name != name {
        return Err(refused(&format!(
            "its manifest names the extension `{}`",
            in_code(&manifest.name)
        )));
    }
    let mut files = BTreeMap::new();
    for path in snapshot.paths() {
        let bytes = snapshot.file(path).unwrap_or_default();
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Err(refused(&format!(
                "its file `{}` is not text (UTF-8), which a review cannot show whole",
                in_code(path)
            )));
        };
        files.insert(path.to_owned(), text.to_owned());
    }
    Ok((snapshot, manifest, files))
}

/// What the person is told of the review's end.
fn answered(name: &str, asked: Asked) -> ExtensionsReviewResult {
    let code = in_code(name);
    match asked {
        Asked::Approved(approved) => ExtensionsReviewResult {
            approved: true,
            said: approved_said(&code, &approved),
            ..ExtensionsReviewResult::default()
        },
        Asked::Rejected(note) => {
            let note = note.filter(|note| !note.trim().is_empty());
            ExtensionsReviewResult {
                rejected: true,
                said: format!(
                    "You rejected `{code}`{}. {NOTHING_WRITTEN} It stays held until you approve \
                     it.",
                    if note.is_some() { ", with a note" } else { "" }
                ),
                note,
                ..ExtensionsReviewResult::default()
            }
        }
        Asked::Interrupted => ExtensionsReviewResult {
            said: format!("The review of `{code}` ended before it was answered. {NOTHING_WRITTEN}"),
            ..ExtensionsReviewResult::default()
        },
        Asked::Not { why, .. } => ExtensionsReviewResult {
            said: why,
            ..ExtensionsReviewResult::default()
        },
    }
}

/// What an approval did, for the person.
fn approved_said(code: &str, approved: &Approved) -> String {
    let mut said = vec![if approved.written {
        format!(
            "You approved `{code}` as you were shown it. It is pinned, and its folder {} holds \
             what you were shown.",
            approved.destination
        )
    } else {
        format!(
            "You approved `{code}`, and it is pinned, but its folder {} could not be put back as \
             you were shown it.",
            approved.destination
        )
    }];
    match &approved.loaded {
        // Approved while a turn ran: nothing is reloaded under it.
        Err(_) if approved.at_next_turn => said.push(
            "A turn was running, so it is loaded at the start of the session's next turn, and \
             stays held until then, its gates failing."
                .to_owned(),
        ),
        Ok(loaded) => {
            said.push("It is loaded in this session.".to_owned());
            if !loaded.tools.is_empty() {
                said.push(format!(
                    "Its tools: {}.",
                    loaded
                        .tools
                        .iter()
                        .map(|tool| format!("`{}`", in_code(tool)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if loaded.prompt {
                said.push("Its text joins the system prompt from the next epoch.".to_owned());
            }
        }
        Err(why) => said.push(format!("It was not loaded in this session: {why}")),
    }
    if let Some(aside) = &approved.left_aside {
        said.push(format!("{aside}."));
    }
    said.join(" ")
}
