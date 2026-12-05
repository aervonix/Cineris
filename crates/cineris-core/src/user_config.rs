//! The user's own configuration file pinned whole, as the core uses it (the
//! signed approvals' third pull request;
//! `docs/architecture/06-permissions-and-sandbox.md`, "The user's own
//! grants").
//!
//! - **The pin is read again at every look,** never kept: each load the
//!   core makes of a session's configuration, the session's open, each look
//!   at its files (focus, a key, a turn's start, `/reload`), and the core's
//!   own reload, verifies `user-config.toml` with the key the person's
//!   approvals are open with ([`pin_state`]). With none, or a store that
//!   does not check, the file is judged against the defaults, unless the
//!   front end chose otherwise ([`UserFileWithoutPin`]).
//! - **The question.** When the file widens past the verified pin, a
//!   person who can sign is asked, through the trust question's request with
//!   a proposal of the unit `user_config` ([`look`]); a signed yes is
//!   committed ([`commit`]) and the configuration loaded again. Nobody is
//!   asked while the approvals are not open: nothing could be signed.
//! - **The engine checks again** the user's `allow` rules against the
//!   pin's ([`allows`]).

use std::path::Path;
use std::sync::Arc;

use cineris_config::{
    Awaits, LayerKind, LoadOptions, Loaded, StateDir, UserPin, UserPinState, Withheld,
};
use cineris_policy::signed::{Signature, Verifier};
use cineris_policy::{UserConfigError, UserConfigProposal, UserConfigStore};
use cineris_protocol::SessionId;
use cineris_protocol::lease::Rule;
use cineris_protocol::methods::{TrustRequest, TrustResource, TrustResourceKind};

use crate::core::{Inner, UserFileWithoutPin};

/// How the user's own file is judged now: against the pin the store holds,
/// read now and verified with the key the person's approvals are open with;
/// with no verified pin, as `inner`'s options say.
pub(crate) fn pin_state(inner: &Inner, state: Option<&StateDir>) -> UserPinState {
    pin_state_with(
        state,
        inner.person.verifier().as_ref(),
        &inner.options.clock,
        inner.options.user_file_without_pin,
    )
}

/// The options of a load of the core's: its environment, where its files
/// are, and the user's own file judged as [`pin_state`] reads it now.
pub(crate) fn options(inner: &Inner, env: &cineris_config::Env) -> LoadOptions {
    let dirs = inner
        .options
        .dirs
        .clone()
        .unwrap_or_else(|| cineris_config::Dirs::from_env(env));
    let pin = pin_state(inner, StateDir::from_dirs(&dirs).as_ref());
    let mut load = LoadOptions::new(env.clone(), pin);
    load.dirs = dirs;
    load
}

/// When the person's approvals open (or a new key replaces the open one):
/// the core's own configuration and its model catalog, made at its start
/// before anyone could open them, are read again with the pin the store
/// holds, as a start would read them, so that what the person approved of
/// their own file (a model entry, a provider's address) is in force. A
/// file that no longer loads leaves them as they were. Blocks.
pub(crate) fn approvals_opened(inner: &Inner) {
    let mut options = crate::core::lock(&inner.user_watched).options().clone();
    options.user_pin = pin_state(inner, StateDir::from_dirs(&options.dirs).as_ref());
    let Ok(loaded) = cineris_config::load(&options) else {
        return;
    };
    match crate::provider::catalog(&loaded, &inner.options.env) {
        Ok(catalog) => inner.providers.set_catalog(catalog),
        Err(failure) => {
            tracing::warn!(error = %failure.message, "the model catalog was left as it was");
        }
    }
    crate::core::lock(&inner.user_config).replace(Arc::new(loaded));
    crate::core::lock(&inner.user_watched).forget();
}

/// [`pin_state`], from its parts.
pub(crate) fn pin_state_with(
    state: Option<&StateDir>,
    verifier: Option<&Verifier>,
    clock: &cineris_base::SharedClock,
    without: UserFileWithoutPin,
) -> UserPinState {
    let none = || match without {
        UserFileWithoutPin::Defaults => UserPinState::NoPin,
        UserFileWithoutPin::AsIs => UserPinState::FileAsIs,
    };
    let Some(state) = state else {
        return none();
    };
    match UserConfigStore::new(state.user_config_file(), Arc::clone(clock)).verified(verifier) {
        // A pin whose content is not a pin's canonical text pins nothing:
        // fail closed, as an unreadable store does.
        Ok(approved) => UserPin::from_canonical(approved.content())
            .map_or_else(|_| none(), UserPinState::Verified),
        Err(_) => none(),
    }
}

/// The `allow` rules of the user's own file the engine keeps, checking the
/// loader's judgment again: the pin's, none with no pin, and `None` (every
/// one) where the file is taken as it is.
pub(crate) fn allows(state: &UserPinState) -> Option<Vec<Rule>> {
    match state {
        UserPinState::Verified(pin) => Some(pin.allow_rules()),
        UserPinState::NoPin => Some(Vec::new()),
        UserPinState::FileAsIs => None,
    }
}

/// The question about the user's own file: what a yes signs, and what it
/// lists.
#[derive(Debug, Clone)]
pub(crate) struct Question {
    /// The user's file, as a person reads it.
    pub(crate) file: String,
    /// Each change that waits, one resource of kind `user_setting` each.
    pub(crate) resources: Vec<TrustResource>,
    /// What a yes writes, worked out against the store as it is.
    pub(crate) proposal: UserConfigProposal,
}

/// What a person who can sign is asked about the user's own file, when it
/// widens past the verified pin: `None` when nothing of it waits, when the
/// approvals are not open (nothing could be signed), or when a proposal
/// cannot be worked out (no state directory; a store that cannot be read).
/// `loaded` is a load with `options`, the pin as [`pin_state`] reads it now.
///
/// A yes signs the whole file's pinned part, every profile it defines
/// included, so the list is taken from a load of each profile it defines
/// too: a yes never signs what was not shown. A file that changed between
/// these loads asks nothing now; the next look does.
pub(crate) fn look(
    inner: &Inner,
    options: &LoadOptions,
    state: Option<&StateDir>,
    loaded: &Loaded,
) -> Option<Question> {
    if !loaded.withheld.iter().any(Withheld::is_users) {
        return None;
    }
    let verifier = inner.person.verifier()?;
    let state = state?;
    let pinned = matches!(options.user_pin, UserPinState::Verified(_));
    let home = inner.options.env.home();
    let mut resources: Vec<TrustResource> = loaded
        .withheld
        .iter()
        .filter(|withheld| withheld.is_users())
        .map(|withheld| resource(withheld, loaded.profile.as_deref(), pinned, home.as_deref()))
        .collect();
    for name in loaded
        .profiles
        .iter()
        .filter(|name| loaded.profile.as_deref() != Some(name.as_str()))
    {
        let mut other = options.clone();
        other.profile = Some(name.clone());
        let Ok(other) = cineris_config::load(&other) else {
            return None;
        };
        if other.user_pin != loaded.user_pin {
            return None;
        }
        resources.extend(
            other
                .withheld
                .iter()
                .filter(|withheld| {
                    withheld.is_users() && withheld.origin.layer == LayerKind::Profile
                })
                .map(|withheld| resource(withheld, Some(name), pinned, home.as_deref())),
        );
    }
    let store = UserConfigStore::new(state.user_config_file(), Arc::clone(&inner.options.clock));
    let proposal = store
        .propose(&loaded.user_pin.canonical(), &verifier)
        .ok()??;
    let file = loaded
        .files
        .iter()
        .find(|(layer, _, _)| *layer == LayerKind::User)
        .map_or_else(
            || "your configuration file".to_owned(),
            |(_, path, _)| shown(path, home.as_deref()),
        );
    Some(Question {
        file,
        resources,
        proposal,
    })
}

/// The question as a front end is put it: the trust question's request,
/// `workspace` the user's file, each change a resource of kind
/// `user_setting`, and a proposal of the unit `user_config` to sign. It is
/// answered yes, signed, or not now (`trusted` false).
pub(crate) fn request(session: &SessionId, question: &Question) -> TrustRequest {
    TrustRequest {
        session_id: session.clone(),
        workspace: question.file.clone(),
        resources: question.resources.clone(),
        trusted: false,
        proposal: Some(question.proposal.view()),
        summary: vec![
            format!(
                "Approves your configuration file as it is now, every profile it defines \
                 included (revision {}).",
                question.proposal.revision()
            ),
            "Each change takes effect when its setting does: at once, or at your next session."
                .to_owned(),
        ],
    }
}

/// How a yes to the question ended.
#[derive(Debug)]
pub(crate) enum Committed {
    /// Written: the configuration is loaded again with it.
    Applied,
    /// The store changed since the question was put: nothing was written,
    /// and the question is put again.
    Moved,
    /// Nothing was written, for this reason.
    Refused(String),
}

/// Commits a yes to `question`, signed with `signature`, with the key the
/// person's approvals are open with. Blocks.
pub(crate) fn commit(
    inner: &Inner,
    state: Option<&StateDir>,
    question: &Question,
    signature: Option<&Signature>,
) -> Committed {
    let (Some(state), Some(signature), Some(verifier)) =
        (state, signature, inner.person.verifier())
    else {
        return Committed::Refused(
            "your yes was not signed by your key, so nothing of your configuration was approved"
                .to_owned(),
        );
    };
    let store = UserConfigStore::new(state.user_config_file(), Arc::clone(&inner.options.clock));
    match store.commit(&question.proposal, signature, &verifier) {
        Ok(_) => Committed::Applied,
        Err(UserConfigError::Moved { .. }) => Committed::Moved,
        Err(failure) => Committed::Refused(failure.to_string()),
    }
}

/// One change of the user's file that waits, as the question lists it.
fn resource(
    withheld: &Withheld,
    profile: Option<&str>,
    pinned: bool,
    home: Option<&Path>,
) -> TrustResource {
    let in_profile = withheld.origin.layer == LayerKind::Profile;
    let name = match profile.filter(|_| in_profile) {
        Some(profile) => format!("profiles.{profile}.{}", withheld.key),
        None => withheld.key.to_string(),
    };
    TrustResource {
        kind: TrustResourceKind::UserSetting,
        detail: waits(withheld, &name, pinned, home),
        name,
        changed: pinned
            && matches!(
                withheld.awaits,
                Awaits::Yes {
                    approved: Some(_),
                    ..
                }
            ),
        hash: None,
    }
}

/// What one change of the user's own file that waits is said as: its key
/// and value, what is in force meanwhile, and where the file sets it. Said
/// of a removal, what stays. Never that it waits for trust: it waits for
/// the person's yes (`pinned`: there is a verified pin, so what is in force
/// meanwhile is what they approved; otherwise it is the default).
pub(crate) fn waits(withheld: &Withheld, name: &str, pinned: bool, home: Option<&Path>) -> String {
    let Awaits::Yes { approved, removed } = &withheld.awaits else {
        return format!("{name} = {} (it waits for trust)", withheld.value);
    };
    let place = match (&withheld.origin.file, withheld.origin.line) {
        (Some(file), Some(line)) => format!(", {}:{line}", shown(file, home)),
        (Some(file), None) => format!(", {}", shown(file, home)),
        (None, _) => String::new(),
    };
    if *removed {
        return format!(
            "{name} = {} was removed from your file: what you approved still applies until you \
             approve its removal{place}",
            withheld.value
        );
    }
    let meanwhile = match (approved, pinned) {
        (Some(approved), true) => format!("approved: {approved}"),
        (Some(default), false) => format!("default: {default}"),
        (None, true) => "not approved before".to_owned(),
        (None, false) => "nothing approved yet".to_owned(),
    };
    format!(
        "{name} = {} ({meanwhile}; it waits for your yes){place}",
        withheld.value
    )
}

/// `path` as a person reads it: under the home folder as `~/…`.
fn shown(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| cineris_base::strip_location_prefix(path, home)) {
        Some(rest) => format!("~/{}", rest.to_string_lossy().replace('\\', "/")),
        None => path.display().to_string(),
    }
}
