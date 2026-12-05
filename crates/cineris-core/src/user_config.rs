//! The user's own configuration file pinned whole, as the core uses it (the
//! signed approvals' third pull request;
//! `docs/architecture/06-permissions-and-sandbox.md`, "The user's own
//! grants").
//!
//! - **The pin is read again at every look,** never kept: each load the
//!   core makes of a session's configuration, the session's open, each look
//!   at its files (focus, a key, a turn's start, `/reload`), and the core's
//!   own reload, verifies `user-config.toml` with the key the person's
//!   approvals are open with ([`pin_state`]). With approvals open and a
//!   store that does not check (missing, unsigned, another key's,
//!   unreadable), the file is judged against the defaults whole, where a
//!   provider's key is sent included. With them not open, nobody could
//!   approve: the defaults but for the providers, unless the front end
//!   chose otherwise ([`UserFileWithoutPin`]).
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
///
/// With no verified pin, who could approve decides: where the person's
/// approvals are open (`verifier`), someone could, and the file is judged
/// against the defaults whole, where a provider's key is sent included
/// ([`UserPinState::AwaitingYes`]): a store deleted, unsigned, re-keyed or
/// corrupted by the model's code never lets the file's destination through.
/// Where they are not open (no key set up, no terminal, Esc at the
/// password, `serve --stdio`), nobody could, and `without` says.
pub(crate) fn pin_state_with(
    state: Option<&StateDir>,
    verifier: Option<&Verifier>,
    clock: &cineris_base::SharedClock,
    without: UserFileWithoutPin,
) -> UserPinState {
    let none = || match (verifier, without) {
        (Some(_), _) => UserPinState::AwaitingYes,
        (None, UserFileWithoutPin::Defaults) => UserPinState::NoPin,
        (None, UserFileWithoutPin::AsIs) => UserPinState::FileAsIs,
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
        UserPinState::NoPin | UserPinState::AwaitingYes => Some(Vec::new()),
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
    /// Each change, by what a person compares: its name, its value, and
    /// whether it was removed ([`Core::approve_user_config`]).
    ///
    /// [`Core::approve_user_config`]: crate::core::Core::approve_user_config
    pub(crate) entries: Vec<Entry>,
    /// No approval of the file verifies: the pin is the defaults whole
    /// ([`UserPinState::AwaitingYes`]), so the question cannot tell a first
    /// approval from a lost one.
    pub(crate) unverified: bool,
}

/// One change that waits, as compared between what was shown and what a
/// yes signs: its name, its value, and whether the file removed it. The
/// line it is on is left out, so that a writer of the file that moves the
/// lines below (`cineris ext disable`) is compared on what it changed.
pub(crate) type Entry = (String, String, bool);

/// What a person who can sign is asked about the user's own file, when it
/// widens past the verified pin: `None` when nothing of it waits, when the
/// approvals are not open (nothing could be signed), or when there is no
/// state directory. `loaded` is a load with `options`, the pin as
/// [`pin_state`] reads it now.
///
/// A yes signs the whole file's pinned part, every profile it defines
/// included, so the list is taken from a load of each profile it defines
/// too: a yes never signs what was not shown. A file that changed between
/// these loads asks nothing now; the next look does.
///
/// # Errors
///
/// When the store cannot be opened or read, so that no yes could be kept
/// ([`said`] says it to a person). A store that reads and is not the
/// person's is no error: a yes overwrites it.
pub(crate) fn look(
    inner: &Inner,
    options: &LoadOptions,
    state: Option<&StateDir>,
    loaded: &Loaded,
) -> Result<Option<Question>, UserConfigError> {
    let (Some(verifier), Some(state)) = (inner.person.verifier(), state) else {
        return Ok(None);
    };
    // A yes signs the file's whole pinned part, so it is asked only over a
    // load that listed every pinned value not in force: one judged against
    // the verified pin, or against the defaults whole. A load that took
    // where a provider's key is sent as written (nobody could approve when
    // it was made) would sign a destination it never showed.
    if !matches!(
        options.user_pin,
        UserPinState::Verified(_) | UserPinState::AwaitingYes
    ) {
        return Ok(None);
    }
    let Some((resources, entries)) = listing(inner, options, loaded) else {
        return Ok(None);
    };
    let store = UserConfigStore::new(state.user_config_file(), Arc::clone(&inner.options.clock));
    let Some(proposal) = store.propose(&loaded.user_pin.canonical(), &verifier)? else {
        return Ok(None);
    };
    Ok(Some(Question {
        file: file_of(inner, loaded),
        resources,
        proposal,
        entries,
        unverified: matches!(options.user_pin, UserPinState::AwaitingYes),
    }))
}

/// Why no yes to the user's file could be kept now, as a person reads it:
/// the person's approvals are open and the store cannot be opened or read.
/// `None` otherwise.
pub(crate) fn store_unreadable(inner: &Inner, state: Option<&StateDir>) -> Option<String> {
    inner.person.verifier()?;
    match UserConfigStore::new(state?.user_config_file(), Arc::clone(&inner.options.clock))
        .unchecked()
    {
        Err(failure @ UserConfigError::Read { .. }) => Some(said(&failure)),
        _ => None,
    }
}

/// A store error of [`look`] as a person reads it: the file, why, and what
/// to do.
pub(crate) fn said(error: &UserConfigError) -> String {
    format!(
        "{error}. Nothing of your configuration file can be approved until it can: move that \
         file aside or give it back its permissions, then approve again (`cineris config \
         approve`)."
    )
}

/// The user's file, as a person reads it.
fn file_of(inner: &Inner, loaded: &Loaded) -> String {
    let home = inner.options.env.home();
    loaded
        .files
        .iter()
        .find(|(layer, _, _)| *layer == LayerKind::User)
        .map_or_else(
            || "your configuration file".to_owned(),
            |(_, path, _)| shown(path, home.as_deref()),
        )
}

/// What of the user's own file waits, as [`look`] lists it, each change
/// with what is compared of it; `None` when nothing waits, or when the
/// file changed between the loads of its profiles.
pub(crate) fn listing(
    inner: &Inner,
    options: &LoadOptions,
    loaded: &Loaded,
) -> Option<(Vec<TrustResource>, Vec<Entry>)> {
    if !loaded.withheld.iter().any(Withheld::is_users) {
        return None;
    }
    let pinned = matches!(options.user_pin, UserPinState::Verified(_));
    let home = inner.options.env.home();
    let mut entries: Vec<Entry> = Vec::new();
    let mut resources: Vec<TrustResource> = Vec::new();
    for withheld in loaded
        .withheld
        .iter()
        .filter(|withheld| withheld.is_users())
    {
        let (resource, entry) =
            resource(withheld, loaded.profile.as_deref(), pinned, home.as_deref());
        resources.push(resource);
        entries.push(entry);
    }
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
        for withheld in other
            .withheld
            .iter()
            .filter(|withheld| withheld.is_users() && withheld.origin.layer == LayerKind::Profile)
        {
            let (resource, entry) = resource(withheld, Some(name), pinned, home.as_deref());
            resources.push(resource);
            entries.push(entry);
        }
    }
    Some((resources, entries))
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
        unverified: question.unverified,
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

/// One change of the user's file that waits, as the question lists it,
/// and as it is compared.
fn resource(
    withheld: &Withheld,
    profile: Option<&str>,
    pinned: bool,
    home: Option<&Path>,
) -> (TrustResource, Entry) {
    let in_profile = withheld.origin.layer == LayerKind::Profile;
    let name = match profile.filter(|_| in_profile) {
        Some(profile) => format!("profiles.{profile}.{}", withheld.key),
        None => withheld.key.to_string(),
    };
    let removed = matches!(withheld.awaits, Awaits::Yes { removed: true, .. });
    let entry = (name.clone(), withheld.value.to_string(), removed);
    let resource = TrustResource {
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
    };
    (resource, entry)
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

/// The store's content read with no key, taken as if its signature
/// checked, when it carries one: the pin a listing shows the file against
/// before the person's password. With none, as the load with the key would
/// judge it: where
/// approvals are set up, the defaults whole ([`UserPinState::AwaitingYes`]),
/// since the password opens them; otherwise with nobody to approve
/// ([`UserPinState::NoPin`]). It approves nothing: a yes is worked out
/// again with the key
/// ([`Core::approve_user_config`](crate::core::Core::approve_user_config)).
pub(crate) fn unchecked_pin(inner: &Inner, state: Option<&StateDir>) -> UserPinState {
    let Some(state) = state else {
        return UserPinState::NoPin;
    };
    let set_up = matches!(
        cineris_policy::signed::KeyFile::read(&state.root().join(cineris_policy::signed::KEY_FILE)),
        Ok(Some(_))
    );
    let none = if set_up {
        UserPinState::AwaitingYes
    } else {
        UserPinState::NoPin
    };
    match UserConfigStore::new(state.user_config_file(), Arc::clone(&inner.options.clock))
        .unchecked()
    {
        // Only content that carries a signature can be the person's: an
        // unsigned one, which the key will not take, is listed against the
        // defaults, as the key will list it.
        Ok(Some(unchecked)) if unchecked.signed => {
            UserPin::from_canonical(&unchecked.content).map_or(none, UserPinState::Verified)
        }
        _ => none,
    }
}

/// What of the user's own configuration file waits for the person's yes,
/// as a front end outside a session lists it before the password (`cineris
/// config approve`, `cineris ext disable`): each change, as the question
/// lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserConfigWaiting {
    /// The user's file, as a person reads it (`~/...`).
    pub file: String,
    /// Each change that waits: of kind `user_setting`, its key in `name`,
    /// and in `detail` its value, what is in force meanwhile and where the
    /// file sets it.
    pub resources: Vec<TrustResource>,
    /// Whether no approval of the file was kept before: the first, which a
    /// person is asked once after the upgrade that pins the file.
    pub first: bool,
    /// Whether no approval of the file verifies where a key is set up (the
    /// store missing, unsigned or unreadable; [`UserPinState::AwaitingYes`]):
    /// a front end cannot tell a first approval from a lost one, and says
    /// so in place of [`first`](Self::first)'s words.
    pub unverified: bool,
    /// What is compared at the yes.
    entries: Vec<Entry>,
}

/// How a yes to the user's own file ended
/// ([`Core::approve_user_config`](crate::core::Core::approve_user_config)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserConfigApproved {
    /// Signed and kept, as this revision of the file's approval.
    Approved {
        /// The revision written.
        revision: u64,
    },
    /// Nothing of the file waits now: nothing was signed.
    Nothing,
    /// What waits, listed with the key, is not what was shown (the file or
    /// its approval changed since, or the listing before the password took
    /// an approval this key does not verify): nothing was signed, and here
    /// it is as it is now, for the person to be asked about once more.
    Differs(Box<UserConfigWaiting>),
    /// What waits kept changing while it was worked out: nothing was
    /// signed.
    Changed,
}

impl crate::core::Core {
    /// What of the user's own configuration file waits for the person's
    /// yes, for a session opening in `workspace`: read with no key when the
    /// approvals are not open (the store's approval taken as if its
    /// signature checked), what a front end shows before the password.
    /// `None` when nothing waits. Approves nothing. Blocks.
    ///
    /// # Errors
    ///
    /// When the workspace cannot be one, or the configuration does not
    /// load.
    pub fn user_config_waiting(
        &self,
        workspace: &Path,
    ) -> Result<Option<UserConfigWaiting>, crate::core::OpError> {
        let wanted = crate::own_proposal::own_wanted(workspace);
        let inner = &self.inner;
        let (options, loaded) = crate::assemble::user_config_load(inner, &wanted, true)?;
        Ok(
            listing(inner, &options, &loaded).map(|(resources, entries)| UserConfigWaiting {
                file: file_of(inner, &loaded),
                resources,
                first: first(inner),
                unverified: matches!(options.user_pin, UserPinState::AwaitingYes),
                entries,
            }),
        )
    }

    /// Signs the user's own configuration file as it is now with `key`,
    /// and keeps it, when what waits of it is what was `shown` (nothing,
    /// with `None`), but for
    /// the keys named in `also` (what the front end itself wrote since it
    /// listed them: `extensions.<name>.enabled` for `cineris ext disable`).
    /// Opens this core's approvals with `key`. A store that moved meanwhile
    /// is worked out again, three rounds at most. Blocks.
    ///
    /// # Errors
    ///
    /// When `key` may not sign, the workspace cannot be one, the
    /// configuration does not load, or the store refused the yes.
    pub fn approve_user_config(
        &self,
        workspace: &Path,
        shown: Option<&UserConfigWaiting>,
        also: &[String],
        key: &cineris_policy::signed::PersonKey,
    ) -> Result<UserConfigApproved, crate::core::OpError> {
        self.own_key(key)?;
        let wanted = crate::own_proposal::own_wanted(workspace);
        let others = |entries: &[Entry]| {
            sorted(
                entries
                    .iter()
                    .filter(|(name, _, _)| !also.contains(name))
                    .cloned()
                    .collect(),
            )
        };
        let before = others(shown.map_or(&[][..], |shown| &shown.entries));
        for _ in 0..3 {
            let Some(question) = crate::assemble::user_config_question(&self.inner, &wanted)?
            else {
                return Ok(UserConfigApproved::Nothing);
            };
            if others(&question.entries) != before {
                return Ok(UserConfigApproved::Differs(Box::new(UserConfigWaiting {
                    file: question.file.clone(),
                    resources: question.resources.clone(),
                    first: first(&self.inner),
                    unverified: question.unverified,
                    entries: question.entries,
                })));
            }
            let signature = key.sign(question.proposal.statement());
            match crate::assemble::answer_user_config(
                &self.inner,
                &wanted,
                &question,
                Some(&signature),
            )? {
                Committed::Applied => {
                    return Ok(UserConfigApproved::Approved {
                        revision: question.proposal.revision(),
                    });
                }
                Committed::Moved => {}
                Committed::Refused(why) => {
                    return Err(crate::core::error(
                        cineris_protocol::ErrorKind::Usage,
                        "not_approved",
                        why,
                    ));
                }
            }
        }
        Ok(UserConfigApproved::Changed)
    }
}

/// Whether no approval of the user's file was kept before: the first, which
/// a person is asked once after the upgrade that pins the file.
fn first(inner: &Inner) -> bool {
    let dirs = inner
        .options
        .dirs
        .clone()
        .unwrap_or_else(|| cineris_config::Dirs::from_env(&inner.options.env));
    StateDir::from_dirs(&dirs).is_none_or(|state| {
        matches!(
            UserConfigStore::new(state.user_config_file(), Arc::clone(&inner.options.clock))
                .unchecked(),
            Ok(None)
        )
    })
}

/// `entries`, in one order.
fn sorted(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort();
    entries
}
