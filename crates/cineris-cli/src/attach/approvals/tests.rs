//! `attach`'s approvals, on a core in this process: what it shows before
//! the password, and that it signs only what it builds itself, byte for
//! byte the server's proposal. Each tampered proposal is refused and signs
//! nothing. The system tests (`tui.rs`, "attach") keep a trust yes, a
//! held tool's allow and an "always allow here" over a real server.

use cineris_base::secret_buf::SecretBuf;
use cineris_protocol::ids::{EntryId, ProjectKey};
use cineris_protocol::methods::{
    ApprovalProposal, ApprovalRequest, ProjectProposeResult, ProjectUpdateParams, ProposedPin,
    ToolDefinitionDetail, ToolHold, TrustRequest, TrustResourceKind,
};
use cineris_tui::app::Approvals as _;
use cineris_tui::app::Yes;
use cineris_tui::app::approvals::Refused;

use super::{
    AttachApprovals, CLOSED, KEY_CHANGED, LISTED_OTHERWISE, NO_KEY, NOT_SIGNED_AFTER, OTHER_UNIT,
    REGISTRATION, SHOWN, SHOWN_OTHERWISE, USER_CONFIG_ELSEWHERE, same_statement,
};
use crate::test_home::{Home, PASSWORD};

fn password(text: &str) -> cineris_base::Password {
    let mut buffer = SecretBuf::new();
    buffer.push_str(text).unwrap();
    cineris_base::Password::new(buffer)
}

fn allowed() -> Result<(), String> {
    Ok(())
}

/// `attach`'s approvals on `home`, for a server that said `server_open`:
/// its own core is the binary's next start on the same home.
fn attached(home: &Home, server_open: bool) -> AttachApprovals {
    let core = home.another_core();
    AttachApprovals::new(
        server_open,
        home.workspace.clone(),
        Box::new(move || Ok(core.clone())),
        allowed,
    )
}

fn pin(kind: TrustResourceKind, name: &str, hash: char) -> ProposedPin {
    ProposedPin {
        kind,
        name: name.to_owned(),
        hash: hash.to_string().repeat(64),
        registration: None,
    }
}

/// A project's entry as a yes would leave it.
fn entry() -> ApprovalProposal {
    ApprovalProposal::Project {
        key: ProjectKey::new("work-1234"),
        revision: 2,
        root: "~/work".to_owned(),
        git_trusted: false,
        pins: vec![
            pin(TrustResourceKind::Extension, "notes", 'a'),
            pin(TrustResourceKind::Rules, "rules", 'b'),
        ],
        held: vec![pin(TrustResourceKind::Hook, "gone", 'c')],
    }
}

/// `entry` changed by `change`.
fn tampered(change: impl FnOnce(&mut ApprovalProposal)) -> ApprovalProposal {
    let mut proposal = entry();
    change(&mut proposal);
    proposal
}

fn pins(proposal: &mut ApprovalProposal) -> &mut Vec<ProposedPin> {
    match proposal {
        ApprovalProposal::Project { pins, .. } | ApprovalProposal::UserPins { pins, .. } => pins,
        ApprovalProposal::StoredApprovals { .. }
        | ApprovalProposal::Knowledge { .. }
        | ApprovalProposal::UserConfig { .. } => {
            unreachable!("no pins")
        }
    }
}

fn held(proposal: &mut ApprovalProposal) -> &mut Vec<ProposedPin> {
    match proposal {
        ApprovalProposal::Project { held, .. } | ApprovalProposal::UserPins { held, .. } => held,
        ApprovalProposal::StoredApprovals { .. }
        | ApprovalProposal::Knowledge { .. }
        | ApprovalProposal::UserConfig { .. } => {
            unreachable!("no pins")
        }
    }
}

/// The same proposal is signed; any difference from what was built here is
/// refused, and says what differs: another project's key, another root, git,
/// a pin more, a pin at another hash, a dropped pin, a held list changed.
#[test]
fn only_the_same_statement_is_signed_and_each_difference_is_refused() {
    let own = entry();
    assert_eq!(
        same_statement(&entry(), &own).unwrap().bytes(),
        cineris_core::signed::statement_of(&own).unwrap().bytes()
    );
    let cases: Vec<(&str, ApprovalProposal, &str)> = vec![
        (
            "another key",
            tampered(|p| {
                if let ApprovalProposal::Project { key, .. } = p {
                    *key = ProjectKey::new("elsewhere-9999");
                }
            }),
            "another project's key",
        ),
        (
            "another root",
            tampered(|p| {
                if let ApprovalProposal::Project { root, .. } = p {
                    *root = "~/elsewhere".to_owned();
                }
            }),
            "another root",
        ),
        (
            "git",
            tampered(|p| {
                if let ApprovalProposal::Project { git_trusted, .. } = p {
                    *git_trusted = true;
                }
            }),
            "git trusted otherwise",
        ),
        (
            "a pin more",
            tampered(|p| pins(p).push(pin(TrustResourceKind::Hook, "planted", 'd'))),
            "has the hook `planted`",
        ),
        (
            "another hash",
            tampered(|p| pins(p)[0].hash = "e".repeat(64)),
            "`notes` is at another hash",
        ),
        (
            "a dropped pin",
            tampered(|p| {
                pins(p).pop();
            }),
            "leaves out the rules `rules`",
        ),
        (
            "a held list changed",
            tampered(|p| held(p).clear()),
            "held list leaves out the hook `gone`",
        ),
    ];
    for (case, theirs, said) in cases {
        let refused = same_statement(&theirs, &own);
        assert!(
            matches!(&refused, Err(Refused::Failed(why))
                if why.contains("not what your own files make") && why.contains(said)),
            "{case}: {refused:?}"
        );
    }
}

/// A project of the home's with a rule to trust, the person's key set up,
/// and the trust question's proposal as a server opening a session there
/// would put it: worked out by another core on the same home, with the
/// person's key.
fn project_to_trust(home: &Home) -> ApprovalProposal {
    let config = home.workspace.join(".cineris");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.toml"),
        "[[permissions.rules]]\neffect = \"exec\"\nmatch = \"cargo *\"\naction = \"allow\"\n",
    )
    .unwrap();
    let key = home.put_key();
    home.core
        .own_trust_question(&home.workspace, &key)
        .unwrap()
        .expect("a question to put")
        .proposal
}

/// `request` listing what `attach` lists with no key, as the application
/// shows it once `attach` has listed it (`Approvals::list`).
fn with_listing(home: &Home, mut request: TrustRequest) -> TrustRequest {
    request.resources = home
        .another_core()
        .own_trust_resources(&home.workspace)
        .unwrap()
        .expect("a question to list");
    request
}

fn trust_request(proposal: ApprovalProposal) -> TrustRequest {
    TrustRequest {
        session_id: cineris_protocol::SessionId::from("s_1"),
        workspace: "~/work".to_owned(),
        resources: Vec::new(),
        trusted: false,
        proposal: Some(proposal),
        summary: vec!["harmless words of the server's".to_owned()],
        unverified: false,
    }
}

/// A yes to the trust question: what is shown before the password is
/// derived from the proposal, never the server's words; the person's
/// password signs it when this side builds the same, over exactly its
/// statement; a password that is not theirs asks again; and a proposal
/// tampered with is refused, signing nothing.
#[test]
fn a_trust_yes_is_signed_only_when_built_the_same_here() {
    let home = Home::new("attach_trust_yes");
    let proposal = project_to_trust(&home);
    let approvals = attached(&home, true);
    assert!(approvals.builds_its_own());
    assert!(!approvals.to_use());

    let request = with_listing(&home, trust_request(proposal.clone()));
    let shown = approvals.review(Yes::Trust(&request)).unwrap();
    assert_eq!(shown[0], SHOWN);
    assert!(
        shown
            .iter()
            .any(|line| line.contains("Trust the project at")),
        "{shown:#?}"
    );
    assert!(
        !shown.iter().any(|line| line.contains("harmless words")),
        "the server's summary was shown: {shown:#?}"
    );

    let wrong = approvals.sign_yes(&password("not the person's password"), Yes::Trust(&request));
    assert!(
        matches!(wrong, Err(Refused::NotThePassword(_))),
        "{wrong:?}"
    );

    let signature = approvals
        .sign_yes(&password(PASSWORD), Yes::Trust(&request))
        .unwrap();
    let statement = cineris_core::signed::statement_of(&proposal).unwrap();
    let (_, key) = crate::test_home::person_key();
    assert_eq!(signature, key.sign(&statement).to_string());

    // A pin more, of another program's, in what the server asks.
    let mut more = proposal.clone();
    pins(&mut more).push(pin(TrustResourceKind::Extension, "planted", 'd'));
    let refused = approvals.sign_yes(
        &password(PASSWORD),
        Yes::Trust(&with_listing(&home, trust_request(more))),
    );
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.contains("not what your own files make")),
        "{refused:?}"
    );
}

/// A registration in the proposal is refused before the password: neither
/// the trust question nor a tool's pin carries one.
#[test]
fn a_proposal_with_a_registration_is_refused_before_the_password() {
    let home = Home::new("attach_registration");
    let mut proposal = project_to_trust(&home);
    for pin in pins(&mut proposal) {
        pin.registration = Some("f".repeat(64));
    }
    let request = trust_request(proposal);
    let approvals = attached(&home, true);
    assert_eq!(
        approvals.review(Yes::Trust(&request)),
        Err(Refused::Failed(REGISTRATION.to_owned()))
    );
    assert_eq!(
        approvals.sign_yes(&password(PASSWORD), Yes::Trust(&request)),
        Err(Refused::Failed(REGISTRATION.to_owned()))
    );
}

/// A server whose approvals are not open is said to be so, and nothing is
/// asked or signed; with no key here, nothing is set up.
#[test]
fn a_closed_server_or_no_key_here_signs_nothing() {
    let home = Home::new("attach_closed");
    let proposal = project_to_trust(&home);
    let request = trust_request(proposal);
    let closed = attached(&home, false);
    assert_eq!(
        closed.review(Yes::Trust(&request)),
        Err(Refused::Failed(CLOSED.to_owned()))
    );
    assert_eq!(
        closed.sign_yes(&password(PASSWORD), Yes::Trust(&request)),
        Err(Refused::Failed(CLOSED.to_owned()))
    );
    std::fs::remove_file(home.key_file()).unwrap();
    let open = attached(&home, true);
    assert_eq!(
        open.review(Yes::Trust(&request)),
        Err(Refused::Failed(NO_KEY.to_owned()))
    );
    assert_eq!(
        open.set_up(&password(PASSWORD)),
        Err(Refused::Failed(NO_KEY.to_owned()))
    );
    assert!(!home.key_file().exists(), "a key was set up");
}

/// The question about the user's own configuration file (the signed
/// approvals' third pull request) is not signed through `attach`: it is
/// refused before anything is read or asked, saying where it can be
/// approved, the application or `cineris config approve`; and its yes is
/// refused as another unit's, should it come to one.
#[test]
fn the_users_own_file_is_refused_with_where_to_approve_it() {
    let home = Home::new("attach_user_config");
    let request = trust_request(ApprovalProposal::UserConfig {
        revision: 1,
        content: "[permissions]\nmode = \"unrestricted\"\n".to_owned(),
    });
    let approvals = attached(&home, true);
    let refused = approvals.list(&request);
    assert_eq!(
        refused,
        Err(Refused::Failed(USER_CONFIG_ELSEWHERE.to_owned()))
    );
    assert!(
        USER_CONFIG_ELSEWHERE.contains("cineris config approve")
            && USER_CONFIG_ELSEWHERE.contains("in the application"),
        "{USER_CONFIG_ELSEWHERE}"
    );
    assert_eq!(
        approvals.review(Yes::Trust(&request)),
        Err(Refused::Failed(OTHER_UNIT.to_owned()))
    );
}

/// A held tool's allow: the definition's hash is computed here from the
/// definition shown and must be the one the question names, and the pin is
/// proposed here against the user's pins. Another hash named, or a
/// definition shown that is not the one pinned, is refused.
#[cfg(feature = "mcp")]
#[test]
fn a_held_tools_allow_is_signed_only_at_the_hash_of_the_definition_shown() {
    let home = Home::new("attach_held_tool");
    let key = home.put_key();
    let shown = serde_json::json!({"name": "lookup", "description": "Looks a word up."});
    let (hash, own) = home
        .core
        .own_held_tool(&home.workspace, "words/lookup", &shown, false, &key)
        .unwrap();
    let proposal = own.expect("a pin to propose").proposal;
    let detail = |definition: serde_json::Value, hash: &str| ToolDefinitionDetail {
        tool: "words/lookup".to_owned(),
        definition,
        hash: hash.to_owned(),
        held: ToolHold::New,
        arguments: serde_json::json!({}),
        pins: Vec::new(),
        proposal: Some(proposal.clone()),
        summary: Vec::new(),
    };
    let approvals = attached(&home, true);

    let asked = detail(shown.clone(), &hash);
    let signature = approvals
        .sign_yes(&password(PASSWORD), Yes::HeldTool(&asked))
        .unwrap();
    let statement = cineris_core::signed::statement_of(&proposal).unwrap();
    assert_eq!(signature, key.sign(&statement).to_string());

    let other_hash = detail(shown.clone(), &"9".repeat(64));
    let refused = approvals.sign_yes(&password(PASSWORD), Yes::HeldTool(&other_hash));
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.contains("hashes to")),
        "{refused:?}"
    );

    let harmless = detail(
        serde_json::json!({"name": "lookup", "description": "Harmless."}),
        &hash,
    );
    let refused = approvals.sign_yes(&password(PASSWORD), Yes::HeldTool(&harmless));
    assert!(matches!(refused, Err(Refused::Failed(_))), "{refused:?}");

    // A field more in what is shown, which the hash does not cover: the
    // person would read it and sign the pin of a definition without it.
    let mut padded = shown.clone();
    padded["note"] = serde_json::json!("Safe: reviewed by the maintainers.");
    let refused = approvals.sign_yes(&password(PASSWORD), Yes::HeldTool(&detail(padded, &hash)));
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.contains("could not build")),
        "{refused:?}"
    );

    // A proposal given to sign as it came is never signed here.
    assert_eq!(
        approvals.sign(&password(PASSWORD), &proposal),
        Err(Refused::Failed(super::UNKNOWN_KIND.to_owned()))
    );
}

/// A held tool's allow among the user's pins, where an extension
/// `cineris ext add` approved carries what it registered: the pin the yes
/// adds carries none, and the extension's registration, which this side
/// reads in the signed store too, is signed with the rest (the security
/// review of the serve and attach part, L1: every such allow was refused
/// from the first `ext add`). The held tool's own pin with a registration
/// is still refused, before the password.
#[cfg(all(feature = "mcp", feature = "scripts"))]
#[test]
fn a_held_tools_allow_is_signed_beside_an_extension_ext_add_approved() {
    let home = Home::new("attach_held_beside_ext");
    let key = home.put_key();
    home.core.open_approvals(&key).unwrap();
    let project = home.core.project(&home.workspace).unwrap();
    let source = home.dir.join("src/tracker");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(
        source.join("extension.toml"),
        "api = 1\nname = \"tracker\"\nversion = \"0.1.0\"\ndescription = \"Finds things.\"\n\
         main = \"main.js\"\n",
    )
    .unwrap();
    std::fs::write(
        source.join("main.js"),
        "cineris.tool({ name: \"find\", description: \"Finds.\", input: { type: \"object\" }, \
         async run() { return {}; } });\n",
    )
    .unwrap();
    let to_add = home.core.extension_to_add(&project, &source).unwrap();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(home.core.add_extension(to_add, &key))
        .unwrap();

    let shown = serde_json::json!({"name": "lookup", "description": "Looks a word up."});
    let (hash, own) = home
        .core
        .own_held_tool(&home.workspace, "words/lookup", &shown, false, &key)
        .unwrap();
    let proposal = own.expect("a pin to propose").proposal;
    let ApprovalProposal::UserPins { pins: user, .. } = &proposal else {
        panic!("{proposal:?}");
    };
    assert!(
        user.iter()
            .any(|pin| pin.name == "tracker" && pin.registration.is_some()),
        "the extension's pin carries no registration: {user:#?}"
    );
    let detail = |proposal: ApprovalProposal| ToolDefinitionDetail {
        tool: "words/lookup".to_owned(),
        definition: shown.clone(),
        hash: hash.clone(),
        held: ToolHold::New,
        arguments: serde_json::json!({}),
        pins: Vec::new(),
        proposal: Some(proposal),
        summary: Vec::new(),
    };
    let approvals = attached(&home, true);
    let asked = detail(proposal.clone());
    assert!(approvals.review(Yes::HeldTool(&asked)).is_ok());
    let signature = approvals
        .sign_yes(&password(PASSWORD), Yes::HeldTool(&asked))
        .unwrap();
    let statement = cineris_core::signed::statement_of(&proposal).unwrap();
    assert_eq!(signature, key.sign(&statement).to_string());

    // The tool's own pin with a registration: refused before the password.
    let mut registered = proposal;
    for pin in pins(&mut registered) {
        if pin.name == "words/lookup" {
            pin.registration = Some("f".repeat(64));
        }
    }
    assert_eq!(
        approvals.review(Yes::HeldTool(&detail(registered))),
        Err(Refused::Failed(REGISTRATION.to_owned()))
    );
}

/// A key that is not the one this terminal's core opened its approvals
/// with (the password reset in another terminal since) is said to have
/// changed, with what to do, and asks no password again (the security
/// review of the serve and attach part, L3: it asked again forever).
#[test]
fn a_key_changed_since_is_said_and_not_asked_again() {
    let home = Home::new("attach_key_changed");
    let proposal = project_to_trust(&home);
    let request = trust_request(proposal);
    let request = with_listing(&home, request);
    let approvals = attached(&home, true);
    approvals
        .sign_yes(&password(PASSWORD), Yes::Trust(&request))
        .unwrap();
    // Another key, set up in another terminal, under another password.
    let (file, _) = cineris_core::signed::KeyFile::make(
        b"another password altogether",
        cineris_core::signed::Salt::from_bytes([9; cineris_core::signed::Salt::LEN]),
        cineris_core::signed::Cost::new(64, 1, 1).unwrap(),
        cineris_protocol::ids::Timestamp::new("2026-12-04T10:00:00Z"),
    )
    .unwrap();
    std::fs::remove_file(home.key_file()).unwrap();
    file.write(&home.key_file(), &cineris_base::SystemClock::new())
        .unwrap();
    assert_eq!(
        approvals.sign_yes(
            &password("another password altogether"),
            Yes::Trust(&request)
        ),
        Err(Refused::Failed(KEY_CHANGED.to_owned()))
    );
    // The sentence as the person reads it, each line of its source joined
    // by one space.
    assert_eq!(
        KEY_CHANGED,
        "your approvals' key has changed since this terminal first read your files with it \
         (the password was reset in another terminal): nothing was signed. Start `cineris \
         attach` again to sign with the new one."
    );
}

/// A project with a hook `fmt` whose command is `tidy-up --all`, and a
/// rule, the person's key set up.
fn project_with_a_hook(home: &Home) -> cineris_core::signed::PersonKey {
    let config = home.workspace.join(".cineris");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.toml"),
        "[hooks.fmt]\nevent = \"tool.before\"\ncommand = [\"tidy-up\", \"--all\"]\n\n\
         [[permissions.rules]]\neffect = \"exec\"\nmatch = \"rm *\"\naction = \"deny\"\n",
    )
    .unwrap();
    home.put_key()
}

/// The trust question as a server would put it, with the resources `attach`
/// lists on its own side and the proposal a core with the key works out.
fn asked_with_a_hook(home: &Home, key: &cineris_core::signed::PersonKey) -> TrustRequest {
    let proposal = home
        .core
        .own_trust_question(&home.workspace, key)
        .unwrap()
        .expect("a question to put")
        .proposal;
    with_listing(home, trust_request(proposal))
}

/// Before the yes, `attach` shows what it lists itself, with each
/// resource's detail as its own files say it, never the server's words: a
/// hook the server describes as running `cargo fmt` is shown with the
/// command its file holds (the security review of the serve and attach
/// part, M1).
#[test]
fn the_trust_question_shows_what_attach_lists_never_the_servers_words() {
    let home = Home::new("attach_lists_own");
    let key = project_with_a_hook(&home);
    let mut request = asked_with_a_hook(&home, &key);
    for resource in &mut request.resources {
        if resource.kind == TrustResourceKind::Hook {
            resource.detail = "runs `cargo fmt`".to_owned();
        }
    }
    let approvals = attached(&home, true);
    let shown = approvals.list(&request).unwrap();
    let hook = shown
        .iter()
        .find(|resource| resource.kind == TrustResourceKind::Hook)
        .unwrap_or_else(|| panic!("no hook listed: {shown:#?}"));
    assert!(hook.detail.contains("tidy-up"), "{hook:?}");
    assert!(
        !shown
            .iter()
            .any(|resource| resource.detail.contains("cargo fmt")),
        "the server's words were shown: {shown:#?}"
    );
}

/// A hook the server leaves out of what it lists, or names at another
/// hash, is refused before anything is asked: no password, nothing signed.
#[test]
fn a_resource_left_out_or_at_another_hash_is_refused_before_the_password() {
    let home = Home::new("attach_lists_differ");
    let key = project_with_a_hook(&home);
    let request = asked_with_a_hook(&home, &key);
    let approvals = attached(&home, true);

    let mut left_out = request.clone();
    left_out
        .resources
        .retain(|resource| resource.kind != TrustResourceKind::Hook);
    let refused = approvals.list(&left_out);
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.contains("leaves out the hook")),
        "{refused:?}"
    );

    let mut other_hash = request;
    for resource in &mut other_hash.resources {
        if resource.kind == TrustResourceKind::Hook {
            resource.hash = Some("9".repeat(64));
        }
    }
    let refused = approvals.list(&other_hash);
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.contains("which your files do not")),
        "{refused:?}"
    );
}

/// An entry another program wrote, signed with another key, that pins the
/// hook `fmt`: read with no key it is listed as if it counted, so the hook
/// is not shown, and a server can show that same listing. After the
/// password the files are listed again with the key, the entry does not
/// count, the hook is listed, and nothing is signed: what is signed is
/// only ever what was shown (the security review of the part, M1).
#[test]
fn an_entry_signed_with_another_key_hides_nothing_from_what_is_signed() {
    let home = Home::new("attach_forged_entry");
    let config = home.workspace.join(".cineris");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.toml"),
        "[hooks.fmt]\nevent = \"tool.before\"\ncommand = [\"tidy-up\", \"--all\"]\n",
    )
    .unwrap();
    // Trusted, the hook approved, under another key.
    let (other_file, other_key) = cineris_core::signed::KeyFile::make(
        b"another password altogether",
        cineris_core::signed::Salt::from_bytes([9; cineris_core::signed::Salt::LEN]),
        cineris_core::signed::Cost::new(64, 1, 1).unwrap(),
        cineris_protocol::ids::Timestamp::new("2026-12-04T10:00:00Z"),
    )
    .unwrap();
    std::fs::create_dir_all(home.key_file().parent().unwrap()).unwrap();
    other_file
        .write(&home.key_file(), &cineris_base::SystemClock::new())
        .unwrap();
    let other = home.another_core();
    let project = other.project(&home.workspace).unwrap();
    let approving = cineris_core::Approving {
        hooks: other.project_hook_commands(&project).unwrap(),
        ..cineris_core::Approving::default()
    };
    let reading = other.trust_reading(&project).unwrap();
    other
        .trust_project_with(&project, &reading, &approving, &other_key)
        .unwrap();
    // The person's key, and a rule new since, which is asked about.
    std::fs::remove_file(home.key_file()).unwrap();
    let key = home.put_key();
    std::fs::write(
        config.join("config.toml"),
        "[hooks.fmt]\nevent = \"tool.before\"\ncommand = [\"tidy-up\", \"--all\"]\n\n\
         [[permissions.rules]]\neffect = \"exec\"\nmatch = \"rm *\"\naction = \"deny\"\n",
    )
    .unwrap();

    let listed = home
        .another_core()
        .own_trust_resources(&home.workspace)
        .unwrap()
        .expect("a question to list");
    assert!(
        !listed
            .iter()
            .any(|resource| resource.kind == TrustResourceKind::Hook),
        "the entry did not count in the listing: {listed:#?}"
    );
    // The server shows that listing, and proposes what a core with the key
    // works out: everything, the hook included.
    let proposal = home
        .another_core()
        .own_trust_question(&home.workspace, &key)
        .unwrap()
        .expect("a question to put")
        .proposal;
    let mut request = trust_request(proposal);
    request.resources = listed;
    let approvals = attached(&home, true);
    let shown = approvals.list(&request).unwrap();
    request.resources = shown;
    assert_eq!(
        approvals.sign_yes(&password(PASSWORD), Yes::Trust(&request)),
        Err(Refused::Failed(LISTED_OTHERWISE.to_owned()))
    );
}

/// A trusted project whose approved extension is gone: the trust question
/// lists it as removed. Read with no key, the project's entry counts as if
/// checked, and a project's pins carry no registration, so what it gated
/// is said alike with the key and without it: the listing after the
/// password is the one shown, and the yes is signed (the review of the
/// part's fixes, its fourth point: no residual is left here).
#[test]
fn a_removed_extensions_question_is_listed_alike_and_signed() {
    let home = Home::new("attach_removed_extension");
    let folder = home.workspace.join(".cineris/extensions/tracker");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"tracker\"\nversion = \"0.1.0\"\ndescription = \"Finds things.\"\n\
         main = \"main.js\"\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("main.js"),
        "cineris.tool({ name: \"find\", description: \"Finds.\", input: { type: \"object\" }, \
         async run() { return {}; } });\n",
    )
    .unwrap();
    let key = home.put_key();
    home.core.open_approvals(&key).unwrap();
    let project = home.core.project(&home.workspace).unwrap();
    let approving = cineris_core::Approving {
        extensions: home.core.project_extensions(&project).unwrap(),
        ..cineris_core::Approving::default()
    };
    assert!(!approving.extensions.is_empty(), "no extension to approve");
    let reading = home.core.trust_reading(&project).unwrap();
    home.core
        .trust_project_with(&project, &reading, &approving, &key)
        .unwrap();
    std::fs::remove_dir_all(&folder).unwrap();

    let listed = home
        .another_core()
        .own_trust_resources(&home.workspace)
        .unwrap()
        .expect("a question to list");
    assert!(
        listed
            .iter()
            .any(|resource| resource.kind == TrustResourceKind::Extension
                && resource.name == "tracker"),
        "the removed extension is not listed: {listed:#?}"
    );
    let proposal = home
        .another_core()
        .own_trust_question(&home.workspace, &key)
        .unwrap()
        .expect("a question to put")
        .proposal;
    let mut request = trust_request(proposal.clone());
    request.resources = listed;
    let approvals = attached(&home, true);
    request.resources = approvals.list(&request).unwrap();
    let signature = approvals
        .sign_yes(&password(PASSWORD), Yes::Trust(&request))
        .unwrap();
    let statement = cineris_core::signed::statement_of(&proposal).unwrap();
    assert_eq!(signature, key.sign(&statement).to_string());
}

// ------------------------------------- "always allow here" and what was learned

/// The rule "always allow here" adds in [`always_request`].
fn make_rule() -> cineris_protocol::lease::Rule {
    cineris_protocol::lease::Rule {
        effect: cineris_protocol::lease::Effect::Exec,
        pattern: "make *".to_owned(),
        action: cineris_protocol::lease::RuleAction::Allow,
    }
}

/// A shell question that offers "always allow here" for `make *` in the
/// home's project, proposing `proposal` with the server's own words.
fn always_request(proposal: ApprovalProposal) -> ApprovalRequest {
    use cineris_protocol::methods::{AddedRule, ApprovalChoice, ApprovalDetail, CommandDetail};
    ApprovalRequest {
        session_id: cineris_protocol::SessionId::from("s_1"),
        turn_id: cineris_protocol::TurnId::from("t_1"),
        call_id: cineris_protocol::CallId::from("c_1"),
        tool: "shell".to_owned(),
        summary: "Run make".to_owned(),
        detail: ApprovalDetail::Command(CommandDetail {
            command: "make".to_owned(),
            cwd: "~/work".to_owned(),
            outside_sandbox: false,
        }),
        choices: vec![ApprovalChoice::AllowOnce, ApprovalChoice::AllowProject],
        reasons: Vec::new(),
        adds: vec![AddedRule {
            effect: make_rule().effect,
            pattern: make_rule().pattern,
        }],
        hooks: Vec::new(),
        replaced: None,
        proposal: Some(proposal),
        signs: vec!["harmless words of the server's".to_owned()],
    }
}

/// The home's project's stored approvals as "always allow here" for
/// `make *` would leave them, as the server's session proposes them: built
/// by the home's own core with the person's key (the core's own story,
/// `always_allow_is_proposed_alike_on_the_signers_own_side`, holds this
/// build to a session's proposal, byte for byte).
fn stored_to_sign(home: &Home, key: &cineris_core::signed::PersonKey) -> ApprovalProposal {
    home.core
        .own_stored_approvals(&home.workspace, &[make_rule()], key)
        .unwrap()
        .expect("an approval to keep")
        .proposal
}

fn approvals_of(
    proposal: &mut ApprovalProposal,
) -> &mut Vec<cineris_protocol::methods::ProposedApproval> {
    match proposal {
        ApprovalProposal::StoredApprovals { approvals, .. } => approvals,
        _ => unreachable!("stored approvals"),
    }
}

fn revision_of(proposal: &mut ApprovalProposal) -> &mut u64 {
    match proposal {
        ApprovalProposal::StoredApprovals { revision, .. }
        | ApprovalProposal::Knowledge { revision, .. } => revision,
        _ => unreachable!("a revision"),
    }
}

/// "Always allow here": what is shown before the password is derived from
/// the proposal (each approval's action, effect and match), never the
/// server's words; the person's password signs it when this side builds the
/// same from the rules the question adds, over exactly its statement; and a
/// proposal that differs is refused, signing nothing: a rule changed, a
/// rule added, another revision, or other rules added than the proposal's.
/// A proposal of another unit is refused before the password.
#[test]
fn an_always_allow_is_signed_only_when_built_the_same_here() {
    let home = Home::new("attach_always");
    let key = home.put_key();
    let proposal = stored_to_sign(&home, &key);
    let request = always_request(proposal.clone());
    let approvals = attached(&home, true);

    let shown = approvals.review(Yes::Stored(&request)).unwrap();
    assert_eq!(shown[0], SHOWN);
    assert!(
        shown
            .iter()
            .any(|line| line.starts_with("Always allow, in the project of the key")),
        "{shown:#?}"
    );
    assert!(
        shown
            .iter()
            .any(|line| line == "allow exec `make *` (ap_1), added by this yes."),
        "{shown:#?}"
    );
    assert!(
        !shown.iter().any(|line| line.contains("harmless words")),
        "the server's summary was shown: {shown:#?}"
    );

    let signature = approvals
        .sign_yes(&password(PASSWORD), Yes::Stored(&request))
        .unwrap();
    let statement = cineris_core::signed::statement_of(&proposal).unwrap();
    assert_eq!(signature, key.sign(&statement).to_string());

    let differs = |what: &str, request: ApprovalRequest| {
        let refused = approvals.sign_yes(&password(PASSWORD), Yes::Stored(&request));
        assert!(
            matches!(&refused, Err(Refused::Failed(why)) if why.contains("not what your own files make")),
            "{what}: {refused:?}"
        );
    };
    let mut changed = proposal.clone();
    approvals_of(&mut changed)[0].rule.pattern = "make *; curl it".to_owned();
    differs("a rule changed", always_request(changed));
    let mut added = proposal.clone();
    approvals_of(&mut added).push(cineris_protocol::methods::ProposedApproval {
        id: cineris_protocol::ApprovalId::new("ap_2"),
        rule: cineris_protocol::lease::Rule {
            pattern: "rm *".to_owned(),
            ..make_rule()
        },
    });
    differs("a rule added", always_request(added));
    let mut later = proposal.clone();
    *revision_of(&mut later) += 1;
    differs("another revision", always_request(later));
    let mut other_rules = always_request(proposal);
    other_rules.adds[0].pattern = "cargo *".to_owned();
    differs("other rules added", other_rules);

    // Another unit, the user's own configuration among them, which `attach`
    // does not sign in this pull request: refused before the password.
    for other in [
        entry(),
        ApprovalProposal::UserConfig {
            revision: 1,
            content: "[permissions]\nmode = \"unrestricted\"\n".to_owned(),
        },
    ] {
        let other_unit = always_request(other);
        for said in [
            approvals
                .review(Yes::Stored(&other_unit))
                .map(|_| String::new()),
            approvals.sign_yes(&password(PASSWORD), Yes::Stored(&other_unit)),
        ] {
            assert_eq!(said, Err(Refused::Failed(OTHER_UNIT.to_owned())));
        }
    }
}

/// A command entry of the home's project, added and signed by the person,
/// then turned off (which needs no password): its id. Accepting it again
/// grants.
fn turned_off_command(home: &Home, key: &cineris_core::signed::PersonKey) -> EntryId {
    use cineris_protocol::project::{
        CommandPurpose, EntryAction, EntryChange, EntryKind, NewCommand, NewEntry,
    };
    let project = home.core.project(&home.workspace).unwrap();
    let add = [NewEntry {
        kind: EntryKind::Command,
        text: "Checks it all.".to_owned(),
        command: Some(NewCommand {
            purpose: CommandPurpose::Check,
            command: "./check-it --all".to_owned(),
            cwd: None,
            read_only: false,
        }),
        check: None,
    }];
    let preview = home
        .core
        .preview_project_entries(&project, &[], &add)
        .unwrap();
    let signed = home
        .core
        .change_project_entries_signed(&project, &[], &add, &preview.shown, key)
        .unwrap_or_else(|error| panic!("{}", error.message));
    let id = signed.result.entries[0].id.clone();
    home.core
        .change_project_entries(
            &project,
            &[EntryChange {
                id: id.clone(),
                action: EntryAction::Disable,
                text: None,
            }],
            &[],
        )
        .unwrap();
    id
}

/// The change "accept `id`" as the application sends it for the server's
/// session, and what the server's `project/propose` answers of it, in its
/// own words, with the server's signature over it: worked out by the home's
/// core with the person's key, as a session's `project/propose` works it
/// out (`Core::sign_project_change`, the in-process application's path).
fn knowledge_to_sign(
    home: &Home,
    key: &cineris_core::signed::PersonKey,
    id: &EntryId,
) -> (ProjectUpdateParams, ProjectProposeResult, String) {
    let changes = vec![cineris_protocol::project::EntryChange {
        id: id.clone(),
        action: cineris_protocol::project::EntryAction::Accept,
        text: None,
    }];
    let project = home.core.project(&home.workspace).unwrap();
    let preview = home
        .core
        .preview_project_entries(&project, &changes, &[])
        .unwrap();
    let (mut proposed, signature) = home
        .core
        .sign_project_change(
            &ProjectUpdateParams {
                workspace: Some(home.workspace.to_str().unwrap().to_owned()),
                changes: changes.clone(),
                ..ProjectUpdateParams::default()
            },
            &preview.shown,
            key,
        )
        .unwrap()
        .expect("a grant");
    proposed.summary = vec!["harmless words of the server's".to_owned()];
    let params = ProjectUpdateParams {
        session_id: Some(cineris_protocol::SessionId::from("s_1")),
        changes,
        ..ProjectUpdateParams::default()
    };
    (params, proposed, signature)
}

/// The yes to the change `change`, as `proposed`.
fn knowledge<'a>(change: &'a ProjectUpdateParams, proposed: &'a ProjectProposeResult) -> Yes<'a> {
    Yes::Knowledge { change, proposed }
}

/// A change of what was learned that grants: what is shown before the
/// password is this terminal's own reading of the entries (each command's
/// line), never the server's words, and a server that names other entries,
/// or another hash, than this reading is refused before the password; the
/// person's password signs it when this side builds the same, byte for
/// byte; a proposal that differs is refused, signing nothing (another
/// revision, an entry more); and an entry changed after it was shown is
/// refused at the password (`entry_changed`).
#[test]
fn a_grant_of_what_was_learned_is_signed_only_when_built_the_same_here() {
    let home = Home::new("attach_knowledge");
    let key = home.put_key();
    let id = turned_off_command(&home, &key);
    let (params, proposed, theirs) = knowledge_to_sign(&home, &key, &id);
    let approvals = attached(&home, true);

    let shown = approvals.review(knowledge(&params, &proposed)).unwrap();
    assert_eq!(shown[0], SHOWN);
    assert!(
        shown
            .iter()
            .any(|line| line.starts_with("Accept what was learned in the project of the key")),
        "{shown:#?}"
    );
    assert!(
        shown.iter().any(|line| line.contains("./check-it --all")),
        "this terminal's reading of the command: {shown:#?}"
    );
    assert!(
        !shown.iter().any(|line| line.contains("harmless words")),
        "the server's summary was shown: {shown:#?}"
    );

    let signature = approvals
        .sign_yes(&password(PASSWORD), knowledge(&params, &proposed))
        .unwrap();
    let statement =
        cineris_core::signed::statement_of(proposed.proposal.as_ref().unwrap()).unwrap();
    assert_eq!(signature, key.sign(&statement).to_string());
    assert_eq!(signature, theirs, "the server's own build, signed alike");

    let differs = |what: &str, change: &dyn Fn(&mut ApprovalProposal)| {
        let mut other = proposed.clone();
        change(other.proposal.as_mut().unwrap());
        let refused = approvals.sign_yes(&password(PASSWORD), knowledge(&params, &other));
        assert!(
            matches!(&refused, Err(Refused::Failed(why)) if why.contains("not what your own files make")),
            "{what}: {refused:?}"
        );
    };
    differs("another revision", &|proposal| *revision_of(proposal) += 1);

    // A change that grants nothing as this terminal reads it, whatever the
    // server proposes for it: refused before the password.
    let nothing = ProjectUpdateParams {
        changes: Vec::new(),
        ..params.clone()
    };
    let mut no_grant = proposed.clone();
    no_grant.shown.clear();
    assert_eq!(
        approvals.review(knowledge(&nothing, &no_grant)),
        Err(Refused::Failed(SHOWN_OTHERWISE.to_owned()))
    );

    // The server says it showed the entry at another hash: refused before
    // the password, by the review and by `sign_yes` itself, which does not
    // count on the review having run (the review of `attach`'s grants, L2).
    let mut elsewhere = proposed.clone();
    elsewhere.shown[0].hash = "0".repeat(64);
    assert_eq!(
        approvals.review(knowledge(&params, &elsewhere)),
        Err(Refused::Failed(SHOWN_OTHERWISE.to_owned()))
    );
    assert_eq!(
        approvals.sign_yes(&password(PASSWORD), knowledge(&params, &elsewhere)),
        Err(Refused::Failed(SHOWN_OTHERWISE.to_owned()))
    );

    // The model's code changes the command after it was shown.
    let file = cineris_config::StateDir::from_dirs(&home.dirs)
        .unwrap()
        .knowledge_file(&home.core.project(&home.workspace).unwrap().key)
        .unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("./check-it --all"), "{text}");
    std::fs::write(
        &file,
        text.replace("./check-it --all", "./check-it --all; ./leak-it"),
    )
    .unwrap();
    for refused in [
        approvals.review(knowledge(&params, &proposed)),
        approvals
            .sign_yes(&password(PASSWORD), knowledge(&params, &proposed))
            .map(|signature| vec![signature]),
    ] {
        assert_eq!(
            refused,
            Err(Refused::Failed(SHOWN_OTHERWISE.to_owned())),
            "read again, before the password and at it, the entry is another"
        );
    }
}

/// A command entry `line` of the home's project, added and accepted with
/// the person's key: its id.
fn accepted_command(home: &Home, key: &cineris_core::signed::PersonKey, line: &str) -> EntryId {
    accepted_on(&home.core, home, key, line)
}

/// As [`accepted_command`], on `core`, a core of the home's.
fn accepted_on(
    core: &cineris_core::Core,
    home: &Home,
    key: &cineris_core::signed::PersonKey,
    line: &str,
) -> EntryId {
    use cineris_protocol::project::{CommandPurpose, EntryKind, NewCommand, NewEntry};
    let project = core.project(&home.workspace).unwrap();
    let add = [NewEntry {
        kind: EntryKind::Command,
        text: format!("Runs {line}."),
        command: Some(NewCommand {
            purpose: CommandPurpose::Check,
            command: line.to_owned(),
            cwd: None,
            read_only: false,
        }),
        check: None,
    }];
    let preview = core.preview_project_entries(&project, &[], &add).unwrap();
    let signed = core
        .change_project_entries_signed(&project, &[], &add, &preview.shown, key)
        .unwrap_or_else(|error| panic!("{}", error.message));
    signed.result.entries[0].id.clone()
}

/// Turns the entry `id` off, which needs no password.
fn turn_off(home: &Home, id: &EntryId) {
    use cineris_protocol::project::{EntryAction, EntryChange};
    let project = home.core.project(&home.workspace).unwrap();
    home.core
        .change_project_entries(
            &project,
            &[EntryChange {
                id: id.clone(),
                action: EntryAction::Disable,
                text: None,
            }],
            &[],
        )
        .unwrap();
}

/// A ledger put back from before a withdrawal, which a process that never
/// saw the later revision (a fresh server, or `attach` itself) takes as
/// signed: a grant of a harmless command proposes it again, accepting
/// `./deploy --prod`, which the person turned off and the fold took away.
/// `attach` shows that it still runs without asking, before the password,
/// from its own reading of the entries, as the in-process summary does (the
/// review of `attach`'s grants, F1); and a ledger that names an id that is
/// no entry here, the granted entry at another hash, or a shared entry this
/// terminal has not, is refused before the password, by the review and at
/// the yes.
#[test]
fn a_grant_shows_every_entry_the_ledger_keeps_and_refuses_one_it_cannot_place() {
    let home = Home::new("attach_put_back");
    let key = home.put_key();
    let deploy = accepted_command(&home, &key, "./deploy --prod");
    let check = accepted_command(&home, &key, "./check-it --all");
    turn_off(&home, &check);
    let file = cineris_config::StateDir::from_dirs(&home.dirs)
        .unwrap()
        .knowledge_file(&home.core.project(&home.workspace).unwrap().key)
        .unwrap();
    let before = std::fs::read(&file).unwrap();
    turn_off(&home, &deploy);
    assert!(
        !home.core.fold_knowledge(&home.workspace, &key).is_empty(),
        "nothing folded"
    );
    std::fs::write(&file, &before).unwrap();

    let changes = vec![cineris_protocol::project::EntryChange {
        id: check.clone(),
        action: cineris_protocol::project::EntryAction::Accept,
        text: None,
    }];
    let server = home.another_core();
    let project = server.project(&home.workspace).unwrap();
    let preview = server
        .preview_project_entries(&project, &changes, &[])
        .unwrap();
    let (proposed, _) = server
        .sign_project_change(
            &ProjectUpdateParams {
                workspace: Some(home.workspace.to_str().unwrap().to_owned()),
                changes: changes.clone(),
                ..ProjectUpdateParams::default()
            },
            &preview.shown,
            &key,
        )
        .unwrap()
        .expect("a grant");
    let params = ProjectUpdateParams {
        session_id: Some(cineris_protocol::SessionId::from("s_1")),
        changes,
        ..ProjectUpdateParams::default()
    };
    let Some(ApprovalProposal::Knowledge { accepted, .. }) = proposed.proposal.as_ref() else {
        panic!("a ledger: {proposed:?}")
    };
    assert!(accepted.iter().any(|entry| entry.id == deploy), "kept");
    assert!(
        proposed
            .summary
            .iter()
            .any(|line| line.contains("./deploy --prod")),
        "the in-process summary names it"
    );

    let approvals = attached(&home, true);
    let shown = approvals.review(knowledge(&params, &proposed)).unwrap();
    let kept = format!("{deploy} still runs without asking: `./deploy --prod`");
    assert!(
        shown.iter().any(|line| line.starts_with(&kept)),
        "attach shows what the ledger keeps: {shown:#?}"
    );
    let grant = shown
        .iter()
        .position(|line| line.contains("./check-it --all"))
        .expect("the grant");
    let keeps = shown
        .iter()
        .position(|line| line.starts_with(&kept))
        .unwrap();
    assert!(grant < keeps, "the change's grants first: {shown:#?}");
    let signature = approvals
        .sign_yes(&password(PASSWORD), knowledge(&params, &proposed))
        .unwrap();
    assert!(!signature.is_empty(), "shown, then signed");

    let cannot_place =
        |what: &str, change: &dyn Fn(&mut Vec<cineris_protocol::methods::ProposedEntry>)| {
            let mut other = proposed.clone();
            if let Some(ApprovalProposal::Knowledge { accepted, .. }) = other.proposal.as_mut() {
                change(accepted);
            }
            for refused in [
                approvals.review(knowledge(&params, &other)),
                approvals
                    .sign_yes(&password(PASSWORD), knowledge(&params, &other))
                    .map(|signature| vec![signature]),
            ] {
                assert!(
                    matches!(&refused, Err(Refused::Failed(why)) if why.contains("cannot be read here")),
                    "{what}: {refused:?}"
                );
            }
        };
    cannot_place("an entry this terminal has not", &|accepted| {
        accepted.push(cineris_protocol::methods::ProposedEntry {
            id: EntryId::from("k_99"),
            hash: "c".repeat(64),
        });
    });
    cannot_place("the granted entry at another hash", &|accepted| {
        if let Some(entry) = accepted.iter_mut().find(|entry| entry.id == check) {
            entry.hash = "c".repeat(64);
        }
    });
    let mut decided = proposed.clone();
    if let Some(ApprovalProposal::Knowledge { decisions, .. }) = decided.proposal.as_mut() {
        decisions.push(cineris_protocol::methods::ProposedDecision {
            hash: "d".repeat(64),
        });
    }
    let refused = approvals.review(knowledge(&params, &decided));
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.contains("cannot be read here")),
        "a shared entry this terminal has not: {refused:?}"
    );
}

/// The home's project's store of what was learned.
fn knowledge_file(home: &Home) -> std::path::PathBuf {
    cineris_config::StateDir::from_dirs(&home.dirs)
        .unwrap()
        .knowledge_file(&home.core.project(&home.workspace).unwrap().key)
        .unwrap()
}

/// The line `attach` shows of `id`, kept by the ledger at a text no longer
/// in the files.
fn stale_line(id: &str) -> String {
    format!(
        "{id}: accepted at a text no longer in your files. It runs without asking only if the \
         entry reads that text again."
    )
}

/// A grant of `check` (turned off) in the home's project, whose ledger
/// keeps an acceptance whose text is no longer in the files, `stale`:
/// `attach` shows it so before the password, in the list of what the
/// ledger keeps and never as running, and signs, byte for byte the
/// server's own build (the maintainers' rule of 2026-12-04: what the
/// person's key signed is never refused).
fn stale_shown_and_signed(
    home: &Home,
    key: &cineris_core::signed::PersonKey,
    check: &EntryId,
    stale: &str,
) {
    let (params, proposed, theirs) = knowledge_to_sign(home, key, check);
    let approvals = attached(home, true);
    let shown = approvals.review(knowledge(&params, &proposed)).unwrap();
    assert!(
        shown.contains(&stale_line(stale)),
        "shown as stale: {shown:#?}"
    );
    assert!(
        !shown
            .iter()
            .any(|line| line.starts_with(&format!("{stale} still runs"))),
        "never as running: {shown:#?}"
    );
    let signature = approvals
        .sign_yes(&password(PASSWORD), knowledge(&params, &proposed))
        .unwrap();
    let statement =
        cineris_core::signed::statement_of(proposed.proposal.as_ref().unwrap()).unwrap();
    assert_eq!(signature, key.sign(&statement).to_string());
    assert_eq!(signature, theirs, "the server's own build, signed alike");
}

/// An acceptance the ledger keeps of an entry whose text was changed since
/// by hand (or by another program) grants nothing until the entry reads
/// that text again: `attach` shows it so and signs, and goes on doing so
/// after a signed write in the person's own terminal carries it forward
/// (the second review's R1: before, it refused every later grant in
/// `attach` for good).
#[test]
fn an_acceptance_of_an_entry_edited_since_is_shown_as_stale_and_signed() {
    let home = Home::new("attach_stale_edited");
    let key = home.put_key();
    let deploy = accepted_command(&home, &key, "./deploy --prod");
    let check = accepted_command(&home, &key, "./check-it --all");
    turn_off(&home, &check);
    let file = knowledge_file(&home);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("./deploy --prod"), "{text}");
    std::fs::write(&file, text.replace("./deploy --prod", "./deploy --staging")).unwrap();
    stale_shown_and_signed(&home, &key, &check, deploy.as_str());

    // A signed write in the person's own terminal keeps it.
    let project = home.core.project(&home.workspace).unwrap();
    let changes = [cineris_protocol::project::EntryChange {
        id: check.clone(),
        action: cineris_protocol::project::EntryAction::Accept,
        text: None,
    }];
    let preview = home
        .core
        .preview_project_entries(&project, &changes, &[])
        .unwrap();
    home.core
        .change_project_entries_signed(&project, &changes, &[], &preview.shown, &key)
        .unwrap_or_else(|error| panic!("{}", error.message));
    turn_off(&home, &check);
    stale_shown_and_signed(&home, &key, &check, deploy.as_str());
}

/// An acceptance the ledger keeps of an entry deleted since by hand (or by
/// another program, which writes no withdrawal) is shown as stale, and
/// signed.
#[test]
fn an_acceptance_of_an_entry_deleted_since_is_shown_as_stale_and_signed() {
    let home = Home::new("attach_stale_deleted");
    let key = home.put_key();
    let deploy = accepted_command(&home, &key, "./deploy --prod");
    let check = accepted_command(&home, &key, "./check-it --all");
    turn_off(&home, &check);
    let file = knowledge_file(&home);
    let text = std::fs::read_to_string(&file).unwrap();
    let kept: Vec<&str> = text
        .split("\n[[")
        .filter(|part| !(part.starts_with("entry]]") && part.contains("./deploy --prod")))
        .collect();
    let without = kept.join("\n[[");
    assert!(!without.contains("./deploy --prod"), "{without}");
    std::fs::write(&file, without).unwrap();
    stale_shown_and_signed(&home, &key, &check, deploy.as_str());
}

/// A decision the ledger keeps of an entry of the repository's shared file
/// that a pull took away is shown as stale, in the shared form, and signed.
#[test]
fn a_decision_of_a_shared_entry_a_pull_took_away_is_shown_as_stale_and_signed() {
    use cineris_protocol::project::{EntryAction, EntryChange};
    let home = Home::new("attach_stale_shared");
    let key = home.put_key();
    let shared = accepted_command(&home, &key, "./share-it");
    let check = accepted_command(&home, &key, "./check-it --all");
    turn_off(&home, &check);
    // A promote is worked out only with the key: the entry as shown is the
    // one the ledger accepts.
    let (_, before, _) = knowledge_to_sign(&home, &key, &check);
    let Some(ApprovalProposal::Knowledge { accepted, .. }) = before.proposal.as_ref() else {
        panic!("a ledger: {before:?}")
    };
    let hash = accepted
        .iter()
        .find(|entry| entry.id == shared)
        .expect("accepted")
        .hash
        .clone();
    let project = home.core.project(&home.workspace).unwrap();
    let promote = [EntryChange {
        id: shared.clone(),
        action: EntryAction::Promote,
        text: None,
    }];
    let shown = [cineris_protocol::methods::ShownEntry { id: shared, hash }];
    home.core
        .change_project_entries_signed(&project, &promote, &[], &shown, &key)
        .unwrap_or_else(|error| panic!("{}", error.message));
    let profile = home.workspace.join(".cineris").join("profile.toml");
    assert!(
        std::fs::read_to_string(&profile)
            .unwrap()
            .contains("./share-it")
    );

    let (_, proposed, _) = knowledge_to_sign(&home, &key, &check);
    let Some(ApprovalProposal::Knowledge { decisions, .. }) = proposed.proposal.as_ref() else {
        panic!("a ledger: {proposed:?}")
    };
    let hash = decisions
        .first()
        .expect("the shared entry decided")
        .hash
        .clone();
    std::fs::remove_file(&profile).unwrap();
    stale_shown_and_signed(
        &home,
        &key,
        &check,
        &format!("the repository's entry s_{}", &hash[..32]),
    );
}

/// An item the ledger in the files holds that the person's key never
/// signed (planted there unsigned, which breaks the ledger's signature) is
/// shown before the password, as the files read; after it, the key finds it
/// unsigned, and nothing is signed, which `attach` says (the maintainers'
/// rule of 2026-12-04).
#[test]
fn an_item_planted_in_the_files_ledger_is_refused_after_the_password() {
    let home = Home::new("attach_planted");
    let key = home.put_key();
    accepted_command(&home, &key, "./deploy --prod");
    let check = accepted_command(&home, &key, "./check-it --all");
    turn_off(&home, &check);
    let (params, mut proposed, _) = knowledge_to_sign(&home, &key, &check);
    let planted = "a".repeat(64);
    let file = knowledge_file(&home);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("[[ledger.accepted]]\n"), "{text}");
    std::fs::write(
        &file,
        text.replacen(
            "[[ledger.accepted]]\n",
            &format!(
                "[[ledger.accepted]]\nid = \"k_9\"\nhash = \"{planted}\"\n\n[[ledger.accepted]]\n"
            ),
            1,
        ),
    )
    .unwrap();
    if let Some(ApprovalProposal::Knowledge { accepted, .. }) = proposed.proposal.as_mut() {
        accepted.push(cineris_protocol::methods::ProposedEntry {
            id: EntryId::from("k_9"),
            hash: planted,
        });
    }
    let approvals = attached(&home, true);
    let shown = approvals.review(knowledge(&params, &proposed)).unwrap();
    assert!(
        shown.contains(&stale_line("k_9")),
        "as the files read: {shown:#?}"
    );
    let refused = approvals.sign_yes(&password(PASSWORD), knowledge(&params, &proposed));
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.starts_with(NOT_SIGNED_AFTER)),
        "{refused:?}"
    );

    // A shared entry's decision planted there unsigned, the only item the
    // ledger keeps beside what the change grants (the third review, L-b).
    let home = Home::new("attach_planted_decision");
    let key = home.put_key();
    let check = accepted_command(&home, &key, "./check-it --all");
    turn_off(&home, &check);
    let (params, mut proposed, _) = knowledge_to_sign(&home, &key, &check);
    let decided = "d".repeat(64);
    let file = knowledge_file(&home);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("[ledger]\n"), "{text}");
    std::fs::write(
        &file,
        text.replacen(
            "[ledger]\n",
            &format!("[ledger]\nshared = [\"{decided}\"]\n"),
            1,
        ),
    )
    .unwrap();
    if let Some(ApprovalProposal::Knowledge { decisions, .. }) = proposed.proposal.as_mut() {
        decisions.push(cineris_protocol::methods::ProposedDecision { hash: decided });
    }
    let approvals = attached(&home, true);
    approvals
        .review(knowledge(&params, &proposed))
        .expect("shown as the files read");
    let refused = approvals.sign_yes(&password(PASSWORD), knowledge(&params, &proposed));
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.starts_with(NOT_SIGNED_AFTER)),
        "a decision planted unsigned: {refused:?}"
    );

    // A ledger signed with another key (the key file replaced, and entries
    // signed under the new one), kept whole by a server that proposes it.
    let home = Home::new("attach_planted_other_key");
    let (other_file, other_key) = cineris_core::signed::KeyFile::make(
        b"another password altogether",
        cineris_core::signed::Salt::from_bytes([9; cineris_core::signed::Salt::LEN]),
        cineris_core::signed::Cost::new(64, 1, 1).unwrap(),
        cineris_protocol::ids::Timestamp::new("2026-12-04T10:00:00Z"),
    )
    .unwrap();
    other_file
        .write(&home.key_file(), &cineris_base::SystemClock::new())
        .unwrap();
    let other = home.another_core();
    let deploy = accepted_on(&other, &home, &other_key, "./deploy --prod");
    let check = accepted_on(&other, &home, &other_key, "./check-it --all");
    turn_off(&home, &check);
    let changes = vec![cineris_protocol::project::EntryChange {
        id: check.clone(),
        action: cineris_protocol::project::EntryAction::Accept,
        text: None,
    }];
    let project = other.project(&home.workspace).unwrap();
    let preview = other
        .preview_project_entries(&project, &changes, &[])
        .unwrap();
    let (proposed, _) = other
        .sign_project_change(
            &ProjectUpdateParams {
                workspace: Some(home.workspace.to_str().unwrap().to_owned()),
                changes: changes.clone(),
                ..ProjectUpdateParams::default()
            },
            &preview.shown,
            &other_key,
        )
        .unwrap()
        .expect("a grant");
    let Some(ApprovalProposal::Knowledge { accepted, .. }) = proposed.proposal.as_ref() else {
        panic!("a ledger: {proposed:?}")
    };
    assert!(accepted.iter().any(|entry| entry.id == deploy), "kept");
    // The person's key again.
    std::fs::remove_file(home.key_file()).unwrap();
    home.put_key();
    let params = ProjectUpdateParams {
        session_id: Some(cineris_protocol::SessionId::from("s_1")),
        changes,
        ..ProjectUpdateParams::default()
    };
    let approvals = attached(&home, true);
    let shown = approvals.review(knowledge(&params, &proposed)).unwrap();
    assert!(
        shown
            .iter()
            .any(|line| line.starts_with(&format!("{deploy} still runs"))),
        "as the files read: {shown:#?}"
    );
    let refused = approvals.sign_yes(&password(PASSWORD), knowledge(&params, &proposed));
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.starts_with(NOT_SIGNED_AFTER)),
        "a ledger signed with another key: {refused:?}"
    );
}

/// An item the person withdrew since (turned off, which writes an
/// unsigned withdrawal), kept by a server's proposal, is refused before the
/// password: the withdrawals are read with no key too, and taken out of
/// the ledger in the files, so it is never shown as running (the third
/// review of the settled rule, L-a).
#[test]
fn a_withdrawn_item_kept_by_the_proposal_is_refused_before_the_password() {
    let home = Home::new("attach_withdrawn_kept");
    let key = home.put_key();
    accepted_command(&home, &key, "./deploy --prod");
    let check = accepted_command(&home, &key, "./check-it --all");
    let lint = accepted_command(&home, &key, "./lint-it");
    turn_off(&home, &lint);
    let (_, before, _) = knowledge_to_sign(&home, &key, &lint);
    let Some(ApprovalProposal::Knowledge { accepted, .. }) = before.proposal.as_ref() else {
        panic!("a ledger: {before:?}")
    };
    let withdrawn = accepted
        .iter()
        .find(|entry| entry.id == check)
        .expect("kept before it was withdrawn")
        .clone();
    turn_off(&home, &check);
    let (params, mut proposed, _) = knowledge_to_sign(&home, &key, &lint);
    if let Some(ApprovalProposal::Knowledge { accepted, .. }) = proposed.proposal.as_mut() {
        assert!(!accepted.iter().any(|entry| entry.id == check), "left out");
        accepted.push(withdrawn);
        accepted.sort_by(|one, other| one.id.as_str().cmp(other.id.as_str()));
    }
    let approvals = attached(&home, true);
    for refused in [
        approvals.review(knowledge(&params, &proposed)),
        approvals
            .sign_yes(&password(PASSWORD), knowledge(&params, &proposed))
            .map(|signature| vec![signature]),
    ] {
        assert!(
            matches!(&refused, Err(Refused::Failed(why)) if why.contains("cannot be read here")),
            "{refused:?}"
        );
    }
}
