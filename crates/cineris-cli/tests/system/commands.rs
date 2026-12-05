//! The subcommands, through the real binary: configuration, credentials,
//! models, and a project trusted through `permissions trust` (step 13a's
//! second carried-over point: the pin covers every rule of the project, so
//! the next start reads it as trusted).

use std::io::Write;
use std::process::Stdio;

use serde_json::Value;

use crate::{MODEL, Machine, OTHER_MODEL, Run, jsonl, shown, shown_hash};

/// The model a headless run's session started on, and its standard error.
fn model_of_a_run(machine: &Machine) -> (String, String) {
    machine.reply_text("Done.");
    let run = machine.run(&["-p", "go", "--output", "jsonl"]);
    run.expect_code(0);
    let lines: Vec<Value> = jsonl(&run.stdout);
    (lines[0]["model"].as_str().unwrap().to_owned(), run.stderr)
}

fn trust_line(machine: &Machine) -> String {
    let list = machine.run(&["permissions", "list"]);
    list.expect_code(0);
    list.stdout.lines().next().unwrap().to_owned()
}

impl Machine {
    /// Adds the command `line`, for `purpose`, in `cwd`, as `cineris
    /// project add command`'s yes at a terminal adds it, with no start of
    /// the binary: the core's own steps of the command (previewed, then
    /// signed with the key made from the person's password, which
    /// [`person`](Self::person) set up). The ids of the entries added.
    fn signed_project_add(
        &self,
        text: &str,
        purpose: &str,
        line: &str,
        cwd: Option<&str>,
    ) -> Vec<String> {
        use cineris_protocol::project::{CommandPurpose, EntryKind, NewCommand, NewEntry};
        let mut env = cineris_config::Env::empty(cineris_config::Platform::CURRENT);
        for (name, value) in self.vars() {
            env.set(name, value.to_str().unwrap());
        }
        let mut options =
            cineris_core::CoreOptions::new(env, std::sync::Arc::new(cineris_core::TokioTimer));
        options.dirs = Some(self.dirs());
        let core = cineris_core::Core::start(options).unwrap_or_else(|e| panic!("{}", e.message));
        let project = core.project(&self.workspace).unwrap();
        let add = [NewEntry {
            kind: EntryKind::Command,
            text: text.to_owned(),
            command: Some(NewCommand {
                purpose: CommandPurpose::from_wire(purpose),
                command: line.to_owned(),
                cwd: cwd.map(str::to_owned),
                read_only: false,
            }),
            check: None,
        }];
        let preview = core.preview_project_entries(&project, &[], &add).unwrap();
        assert!(preview.grants, "a command added grants");
        let key = core
            .person_key(crate::approvals::PASSWORD.as_bytes())
            .unwrap_or_else(|refusal| panic!("{refusal}"));
        let signed = core
            .change_project_entries_signed(&project, &[], &add, &preview.shown, &key)
            .unwrap_or_else(|e| panic!("{}", e.message));
        signed
            .result
            .entries
            .iter()
            .map(|entry| entry.id.to_string())
            .collect()
    }
}

/// `project add` of a command is signed with the person's password at a
/// terminal, after what it lets run without asking (its line, its folder,
/// what it is for) is shown; it is then counted as signed by `approvals
/// status`. Turning it off asks for no password, and narrows: it is not
/// counted as running unasked after it (the signed approvals' second pull
/// request). On Unix alone: a prompt through ConPTY costs a Windows runner
/// a fifth to a third of a second, and its logic is tested in-process on
/// every system (the core's `signed` stories, the application's approvals).
#[cfg(unix)]
#[test]
fn sys_project_add_is_signed_with_the_password_at_a_terminal() {
    use crate::approvals::{PASSWORD, ended, type_password};
    use crate::tui::{LIMIT, shows_ever};
    let mut machine = Machine::new("sys_project_signed");
    machine.quick_dialogs();
    machine.person();
    let mut session = machine.tui(&[
        "project",
        "add",
        "command",
        "Runs the tests.",
        "--purpose",
        "test",
        "--command",
        "cargo test --workspace",
    ]);
    session.wait_for(LIMIT, "the prompt", |t| {
        shows_ever(t, "Type your approvals password to approve:")
    });
    type_password(&mut session, PASSWORD);
    let added = ended(&mut session);
    added.expect_code(0);
    assert!(
        added.says("cargo test --workspace") && added.says("Added k_1"),
        "{}",
        added.screen
    );
    assert!(added.says("What your password signed:"), "{}", added.screen);
    let status = machine.run(&["approvals", "status"]);
    assert!(
        status
            .expect_code(0)
            .stdout
            .contains("knowledge.toml): 1 project(s) carrying a signature"),
        "{}",
        shown(&status)
    );
    // Turning it off takes away, and asks for nothing.
    let off = machine.run(&["project", "disable", "k_1"]);
    assert_eq!(
        off.expect_code(0).stdout,
        "Turned off k_1\n",
        "{}",
        shown(&off)
    );
}

/// `permissions trust`, signed with the person's password at a terminal,
/// pins every rule; a session opened with their approvals uses the
/// project's model, and a headless run with no terminal uses no approvals,
/// and says so. A change of the rules sets the trust aside until it is
/// approved again (since the signed approvals step: read through a session
/// opened with the password, since nothing without it checks the
/// signature).
#[test]
fn sys_a_project_trusted_with_permissions_trust_is_trusted_on_the_next_start() {
    use crate::approvals::{PASSWORD, ended, header_with_the_password, type_password};
    use crate::tui::{LIMIT, shows_ever};
    let mut machine = Machine::new("sys_trust");
    machine.quick_dialogs();
    machine.person();
    // A dearer model, which waits for trust, and rules of all three
    // actions: the pin covers each of them.
    let rules = "[[permissions.rules]]\neffect = \"exec\"\nmatch = \"make test\"\naction = \
                 \"allow\"\n\n[[permissions.rules]]\neffect = \"exec\"\nmatch = \"make \
                 deploy\"\naction = \"deny\"\n\n[[permissions.rules]]\neffect = \"read\"\nmatch \
                 = \"secret/**\"\naction = \"ask\"\n";
    machine.project_config(&format!("[model]\nmain = \"{OTHER_MODEL}\"\n\n{rules}"));

    assert!(trust_line(&machine).ends_with(": not trusted"));
    let (model, stderr) = model_of_a_run(&machine);
    assert_eq!(model, MODEL, "an untrusted project's model waits");
    assert!(
        stderr.contains("model.main"),
        "what waits is said: {stderr}"
    );

    // --trust-project trusts it for one run, and pins nothing.
    machine.reply_text("Done.");
    let once = machine.run(&["-p", "go", "--trust-project", "--output", "jsonl"]);
    assert_eq!(jsonl(&once.expect_code(0).stdout)[0]["model"], OTHER_MODEL);
    assert!(trust_line(&machine).ends_with(": not trusted"));

    // With no terminal there is no trust: nothing is asked or written.
    let piped = machine.run(&["permissions", "trust"]);
    piped.expect_code(2);
    assert!(
        piped.stderr.contains("in your own terminal"),
        "{}",
        shown(&piped)
    );
    assert!(trust_line(&machine).ends_with(": not trusted"));
    // Its rules and settings are shown before the password, which signs
    // them as shown: changed while the password is asked, the project is
    // not trusted (the full review of the signed approvals).
    let mut session = machine.tui(&["permissions", "trust"]);
    session.wait_for(LIMIT, "the password's prompt", |t| {
        shows_ever(t, "Type your approvals password to approve:")
    });
    // As the terminal shows it, scrollback and screen, with the lines'
    // breaks folded away: the command wraps its summary to the terminal's
    // width itself, a word at a time, and draws each break with the
    // terminal's own codes, so the project's path (longer on a hosted
    // runner) moves where its lines break.
    let before = session
        .screen()
        .history()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for expected in [
        "allow exec make test",
        "deny exec make deploy",
        "ask read secret/**",
        "model.main",
        "as shown above",
    ] {
        assert!(before.contains(expected), "{expected}: {before}");
    }
    machine.project_config(&format!(
        "[model]\nmain = \"{OTHER_MODEL}\"\n\n{rules}\n[[permissions.rules]]\neffect = \
         \"exec\"\nmatch = \"rm *\"\naction = \"allow\"\n"
    ));
    type_password(&mut session, PASSWORD);
    let moved = ended(&mut session);
    moved.expect_code(2);
    assert!(
        moved.says("changed after they were shown"),
        "{}",
        moved.screen
    );
    assert!(trust_line(&machine).ends_with(": not trusted"));
    machine.project_config(&format!("[model]\nmain = \"{OTHER_MODEL}\"\n\n{rules}"));
    let trusted = machine.signing(&["permissions", "trust"], &[], PASSWORD);
    trusted.expect_code(0);
    assert!(
        trusted.says("with its permission rules and settings as shown above"),
        "{}",
        trusted.screen
    );
    // What a command with no password reads: a signature, whose it is not
    // known, not checked.
    assert!(
        trust_line(&machine).contains("carries a signature, not checked here"),
        "{}",
        trust_line(&machine)
    );
    header_with_the_password(&machine, OTHER_MODEL);
    // A headless run with no terminal uses no approvals, and says why.
    let (model, stderr) = model_of_a_run(&machine);
    assert_eq!(model, MODEL, "{stderr}");
    assert!(
        stderr.contains("no terminal to ask your approvals' password at"),
        "{stderr}"
    );

    // A rule the user has not seen sets the project's settings aside
    // again, until the change is approved, signed.
    machine.project_config(&format!(
        "[model]\nmain = \"{OTHER_MODEL}\"\n\n{rules}\n[[permissions.rules]]\neffect = \
         \"exec\"\nmatch = \"curl *\"\naction = \"allow\"\n"
    ));
    let approved = machine.signing(&["permissions", "trust"], &[], PASSWORD);
    approved.expect_code(0);
    assert!(
        approved.screen.contains("Approved the permission rules of"),
        "{}",
        approved.screen
    );
    header_with_the_password(&machine, OTHER_MODEL);

    // Run headless from a folder below the root, trusted for the run: the
    // root's configuration applies, the workspace is the root, and commands
    // start in the folder, which the model is told (the follow-ups of step
    // 23).
    machine.reply_text("Done.");
    let below = machine.workspace.join("src");
    let run = machine.run_in(
        &below,
        &["-p", "go", "--output", "jsonl", "--trust-project"],
    );
    let start = &jsonl(&run.expect_code(0).stdout)[0];
    assert_eq!(
        start["model"],
        OTHER_MODEL,
        "the root's trust: {}",
        shown(&run)
    );
    assert!(
        std::path::Path::new(start["workspace"].as_str().unwrap())
            .ends_with(machine.workspace.file_name().unwrap()),
        "{start}"
    );
    let sent = String::from_utf8(machine.server.requests().last().unwrap().body.clone()).unwrap();
    assert!(sent.contains("Commands start in: src"), "{sent}");

    machine.run(&["permissions", "untrust"]).expect_code(0);
    assert!(trust_line(&machine).ends_with(": not trusted"));
    assert_eq!(model_of_a_run(&machine).0, MODEL);
}

#[test]
fn sys_config_shows_and_checks_what_a_session_would_load() {
    let machine = Machine::new("sys_config");
    let show = machine.run(&["config", "show"]);
    assert!(
        show.expect_code(0)
            .stdout
            .contains(&format!("model.main = \"{MODEL}\"")),
        "{}",
        shown(&show)
    );
    let origin = machine.run(&["config", "show", "--origin"]);
    assert!(
        origin.expect_code(0).stdout.contains("# user: "),
        "{}",
        shown(&origin)
    );
    let layer = machine.run(&["config", "show", "--layer", "user"]);
    assert!(layer.expect_code(0).stdout.contains("retry.attempts = 1"));
    machine
        .run(&["config", "show", "--layer", "nowhere"])
        .expect_code(2);
    let defaults = machine.run(&["config", "defaults"]);
    assert!(
        defaults
            .expect_code(0)
            .stdout
            .contains("config_version = 1")
    );
    machine.run(&["config", "check"]).expect_code(0);

    // Run in a folder below the project's root, the project's own file is
    // read: the root is found by walking up (the follow-ups of step 23).
    machine.project_config("[retry]\nattempts = 2\n");
    let below = machine.run_in(
        &machine.workspace.join("src").join("deep"),
        &["config", "show", "--layer", "project"],
    );
    assert!(
        below.expect_code(0).stdout.contains("attempts = 2"),
        "{}",
        shown(&below)
    );

    // An unknown key is a warning to a run, and an error to `check`.
    machine.user_config("model.mian = \"x\"\n");
    let shown_anyway = machine.run(&["config", "show"]);
    assert!(shown_anyway.expect_code(0).stderr.contains("mian"));
    let checked = machine.run(&["config", "check"]);
    assert!(
        checked.expect_code(2).stderr.contains("mian"),
        "{}",
        shown(&checked)
    );
}

#[test]
fn sys_a_key_stored_with_auth_login_is_used_and_never_shown() {
    let machine = Machine::new("sys_auth");
    let status = machine.run(&["auth", "status"]);
    assert!(
        status
            .expect_code(0)
            .stdout
            .contains("anthropic: key from the environment variable ANTHROPIC_API_KEY"),
        "{}",
        shown(&status)
    );
    // Nothing on standard input is no key.
    machine.run(&["auth", "login", "anthropic"]).expect_code(2);
    // A provider nobody knows is refused, not stored under a typo.
    let typo = machine.run(&["auth", "logout", "anthropc"]);
    assert!(
        typo.expect_code(2).stderr.contains("anthropic"),
        "{}",
        shown(&typo)
    );

    let stored = "sk-ant-stored-1111";
    let mut login = machine
        .command(&["auth", "login", "anthropic"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    login
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{stored}\n").as_bytes())
        .unwrap();
    let login = Run::of(login.wait_with_output().unwrap());
    login.expect_code(0);

    let without_variable = |arguments: &[&str]| {
        Run::of(
            machine
                .command(arguments)
                .env_remove("ANTHROPIC_API_KEY")
                .output()
                .unwrap(),
        )
    };
    let status = without_variable(&["auth", "status"]);
    assert!(
        status
            .expect_code(0)
            .stdout
            .contains("anthropic: key from the")
    );
    machine.reply_text("Done.");
    let run = without_variable(&["-p", "go"]);
    run.expect_code(0);
    assert_eq!(
        machine.server.requests()[0].header("x-api-key"),
        Some(stored)
    );
    for output in [&login, &status, &run] {
        assert!(!output.stdout.contains(stored) && !output.stderr.contains(stored));
    }

    let logout = machine.run(&["auth", "logout", "anthropic"]);
    assert!(logout.expect_code(0).stdout.starts_with("Removed"));
    let status = without_variable(&["auth", "status"]);
    assert!(status.expect_code(0).stdout.contains("anthropic: no key"));
}

#[test]
fn sys_models_lists_the_catalog() {
    let machine = Machine::new("sys_models");
    let models = machine.run(&["models"]);
    let out = &models.expect_code(0).stdout;
    assert!(out.contains(MODEL) && out.contains(OTHER_MODEL), "{out}");
}

/// `cineris project`, through the real binary: an entry is written, listed
/// with its command in full, the repository's entries are accepted with
/// one command, an entry is turned off and deleted, and a mistake is said.
#[test]
fn sys_project_writes_lists_accepts_and_turns_off_entries() {
    let machine = Machine::new("sys_project");
    std::fs::create_dir_all(machine.workspace.join(".cineris")).unwrap();
    std::fs::write(
        machine.workspace.join(".cineris").join("profile.toml"),
        "version = 1\n\n[[entry]]\nkind = \"convention\"\ntext = \"Errors are returned.\"\n",
    )
    .unwrap();

    let line = "cargo nextest run --workspace --no-fail-fast --features a,b";
    let adding = [
        "project",
        "add",
        "command",
        "Runs the tests.",
        "--purpose",
        "test",
        "--command",
        line,
        "--cwd",
        "crates/app",
    ];
    // A command the user writes runs without asking once it is accepted,
    // which is signed at their password: with no terminal nothing is
    // written, what it would let run is shown, and the person is told to
    // run it in their own terminal (the signed approvals' second pull
    // request).
    let piped = machine.run(&adding);
    piped.expect_code(2);
    assert!(
        piped.stderr.contains(line)
            && piped.stderr.contains("in your own terminal")
            && piped.stderr.contains("Nothing was changed"),
        "{}",
        shown(&piped)
    );
    let empty = machine.run(&["project", "list", "--kind", "command", "--json"]);
    let listed: Value = serde_json::from_str(empty.expect_code(0).stdout.trim()).unwrap();
    assert_eq!(listed["entries"].as_array().unwrap().len(), 0, "{listed}");
    // Signed as the command's yes at a terminal signs it
    // (`sys_project_add_is_signed_with_the_password_at_a_terminal` holds the
    // command itself): accepted at once, and still asking until the project
    // is trusted, which is said.
    machine.person();
    let out = machine.signed_project_add("Runs the tests.", "test", line, Some("crates/app"));
    assert_eq!(out, ["k_1"]);
    let added = machine.run(&["project", "add", "fact", "The docs are in docs/."]);
    assert_eq!(
        added.expect_code(0).stdout,
        "Added k_2\n",
        "{}",
        shown(&added)
    );

    // The listing: the repository's entry waits, the user's are in use,
    // and the command's line and directory are whole.
    let list = machine.run(&["project"]);
    let out = &list.expect_code(0).stdout;
    assert!(out.contains("Waiting for your review:\n  s_"), "{out}");
    assert!(
        out.contains("[proposed, shared]  convention: Errors are returned."),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "  k_1  [active, accepted]  test: `{line}` (in `crates/app`)  Runs the tests.\n      written by you\n"
        )),
        "{out}"
    );
    assert!(
        out.contains("  k_2  [active]  fact: The docs are in docs/."),
        "{out}"
    );

    // One command accepts every entry of the repository's file.
    let accepted = machine.run(&["project", "accept", "--shared"]);
    assert!(
        accepted.expect_code(0).stdout.starts_with("Accepted s_"),
        "{}",
        shown(&accepted)
    );
    let again = machine.run(&["project", "accept", "--shared"]);
    assert_eq!(
        again.expect_code(0).stdout,
        "No entry of the repository's file waits for you.\n"
    );

    // `--json` prints the listing's own choice of entries.
    let commands = machine.run(&["project", "list", "--kind", "command", "--json"]);
    let listed: Value = serde_json::from_str(commands.expect_code(0).stdout.trim()).unwrap();
    assert_eq!(listed["entries"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["entries"][0]["id"], "k_1");

    // What is turned off is listed only with --all.
    let off = machine.run(&["project", "disable", "k_2"]);
    assert_eq!(
        off.expect_code(0).stdout,
        "Turned off k_2\n",
        "{}",
        shown(&off)
    );
    let all = machine.run(&["project", "list", "--all", "--json"]);
    let listed: Value = serde_json::from_str(all.expect_code(0).stdout.trim()).unwrap();
    let statuses: Vec<(&str, &str)> = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["kind"].as_str().unwrap(),
                entry["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        statuses,
        [
            ("command", "active"),
            ("fact", "disabled"),
            ("convention", "active")
        ]
    );
    let deleted = machine.run(&["project", "delete", "k_2"]);
    assert_eq!(deleted.expect_code(0).stdout, "Deleted k_2\n");

    // A mistake is said, and is a usage error.
    let wrong = machine.run(&["project", "accept", "k_7"]);
    assert!(
        wrong
            .expect_code(2)
            .stderr
            .contains("no entry of this project has the id 'k_7'"),
        "{}",
        shown(&wrong)
    );
    let paths = machine.run(&["project", "path"]);
    let out = &paths.expect_code(0).stdout;
    assert!(
        out.contains("knowledge.toml") && out.contains("profile.toml"),
        "{out}"
    );

    // A repository's file that cannot be read is said, not taken for one
    // with nothing in it.
    std::fs::write(
        machine.workspace.join(".cineris").join("profile.toml"),
        "version = 99\n",
    )
    .unwrap();
    let unread = machine.run(&["project", "accept", "--shared"]);
    assert!(
        unread.expect_code(2).stderr.contains("profile.toml"),
        "{}",
        shown(&unread)
    );
}

/// `permissions trust` shows a project's extensions and MCP servers as the
/// trust question does (step 28, and step 30 for the servers), and
/// approves them on one yes at a terminal, the trust signed with the
/// person's password (the signed approvals step): with no terminal nothing
/// is trusted, whatever is named; a name with another hash, of either
/// kind, is refused before anything is asked (for a server, the full
/// review of step 30's third part); a no trusts the rules and leaves both
/// unapproved. The test kit's trust, which other tests start from, writes
/// what the no and the yes wrote. One project with both, since the signed
/// approvals' cost of the tests on Windows: they were two tests, which
/// started the binary for each kind (the extensions'
/// `sys_permissions_trust_approves_a_projects_extensions_on_a_signed_yes`,
/// the servers' `sys_permissions_trust_approves_a_projects_mcp_server_on_a_signed_yes`).
///
/// What a no does once they are approved is
/// `sys_permissions_trust_shows_what_it_approved_again_unchecked`: the
/// three answers at a terminal in one test took 52 to 60 s of its 60 on a
/// Windows runner squeezed onto two cores beside six busy loops, each
/// through ConPTY nearly 20 s (small fixes IV).
#[test]
fn sys_permissions_trust_approves_a_projects_extensions_and_mcp_servers_on_a_signed_yes() {
    use crate::approvals::PASSWORD;
    let machine = with_an_extension_and_a_server("sys_trust_extensions");
    let trust_file = machine.dirs().state.unwrap().join("trust.toml");
    let pinned = || std::fs::read_to_string(&trust_file).unwrap_or_default();

    let plain = machine.run(&["permissions", "trust"]);
    plain.expect_code(2);
    for shown_too in [
        "Its extensions",
        "`probe` in `.cineris/extensions/probe`.",
        "It may run `gh`",
        // Its programs get the user's environment (the fixes of the full
        // review of step 28, its finding 11).
        cineris_core::ext::ITS_ENVIRONMENT,
        "Its MCP servers",
        "command = \"docs-mcp\"",
    ] {
        assert!(
            plain.stdout.contains(shown_too),
            "{shown_too}: {}",
            shown(&plain)
        );
    }
    // What it says the programs can do is what a session on this machine
    // would let them do (the fresh review of step 28: the command's core
    // had no launcher, and said they were not confined where sessions
    // confine them).
    let enforcing = matches!(
        cineris_sandbox::support::detect().assess(),
        cineris_sandbox::support::Assessment::Enforcing { .. }
    );
    assert_eq!(
        plain.stdout.contains(cineris_core::ext::NOT_CONFINED),
        !enforcing,
        "{}",
        shown(&plain)
    );
    assert!(
        plain.stderr.contains("in your own terminal"),
        "{}",
        shown(&plain)
    );
    assert!(pinned().is_empty(), "{}", pinned());

    // Named with another hash, of either kind, nothing is trusted or
    // pinned; named with the hashes shown and no terminal, nothing either.
    let hash = shown_hash(&plain.stdout, "`probe` in");
    let server_hash = shown_hash(&plain.stdout, "`docs`, from");
    let wrong = machine.run(&["permissions", "trust", "--extension", "probe=0000"]);
    wrong.expect_code(2);
    assert!(
        wrong.stderr.contains("not the hash it is shown with"),
        "{}",
        shown(&wrong)
    );
    let wrong = machine.run(&["permissions", "trust", "--mcp-server", "docs=0000"]);
    wrong.expect_code(2);
    assert!(
        wrong.stderr.contains("which is not the hash"),
        "{}",
        shown(&wrong)
    );
    assert!(pinned().is_empty(), "{}", pinned());
    let named = format!("probe={hash}");
    let named_server = format!("docs={server_hash}");
    let flagged = machine.run(&[
        "permissions",
        "trust",
        "--extension",
        &named,
        "--mcp-server",
        &named_server,
    ]);
    flagged.expect_code(2);
    assert!(pinned().is_empty(), "{}", pinned());

    // At a terminal, a no trusts the rules alone, signed; a yes approves the
    // extension and the server with them.
    let rules_only = machine.signing(&["permissions", "trust"], &["n"], PASSWORD);
    rules_only.expect_code(0);
    assert!(
        rules_only.screen.contains("left unapproved"),
        "{}",
        rules_only.screen
    );
    assert!(!pinned().contains("kind = \"extension\""), "{}", pinned());
    assert!(!pinned().contains("kind = \"mcp_server\""), "{}", pinned());
    let trusted_by_its_no = signed_entry(&pinned());
    let flagged = machine.signing(&["permissions", "trust"], &["y"], PASSWORD);
    flagged.expect_code(0);
    assert!(
        flagged.screen.contains("Approved its extensions: `probe`."),
        "{}",
        flagged.screen
    );
    assert!(
        flagged.screen.contains("Approved its MCP servers: `docs`."),
        "{}",
        flagged.screen
    );
    let approved_by_its_yes = signed_entry(&pinned());
    let file = pinned();
    assert!(
        file.contains("kind = \"extension\"") && file.contains("name = \"probe\""),
        "{file}"
    );
    assert!(
        file.contains("kind = \"mcp_server\"") && file.contains("name = \"docs\""),
        "{file}"
    );

    // The test kit's trust (`Machine::trusted`), which the tests that need
    // a trusted project start from, writes what the command's no and yes
    // wrote: the same entry, revision, pins and signature, the server's pin
    // with the extension's.
    machine.run(&["permissions", "forget"]).expect_code(0);
    assert!(!pinned().contains("[[project]]"), "{}", pinned());
    machine.trusted(false);
    assert_eq!(signed_entry(&pinned()), trusted_by_its_no);
    machine.trusted(true);
    assert_eq!(signed_entry(&pinned()), approved_by_its_yes);
}

/// `permissions trust` asked again once a project's extensions and MCP
/// servers are approved shows them again: a subcommand's core checks no
/// signature before the password is typed, so what the entry approves is
/// not seen as approved until then, and what the store names is said to be
/// unchecked (the full review of the signed approvals). A no keeps the
/// pins. The approval is the test kit's trust, which writes what the
/// command's no and then its yes write
/// (`sys_permissions_trust_approves_a_projects_extensions_and_mcp_servers_on_a_signed_yes`
/// holds the two to the same file); this was that test's last answer until
/// small fixes IV.
#[test]
fn sys_permissions_trust_shows_what_it_approved_again_unchecked() {
    use crate::approvals::PASSWORD;
    let machine = with_an_extension_and_a_server("sys_trust_again");
    let trust_file = machine.dirs().state.unwrap().join("trust.toml");
    let pinned = || std::fs::read_to_string(&trust_file).unwrap_or_default();
    machine.trusted(false);
    machine.trusted(true);
    let approved = signed_entry(&pinned());
    assert!(
        approved.contains("kind = \"extension\"") && approved.contains("kind = \"mcp_server\""),
        "{approved}"
    );

    let again = machine.signing(&["permissions", "trust"], &["n"], PASSWORD);
    again.expect_code(0);
    assert!(again.screen.contains("Its extensions"), "{}", again.screen);
    assert!(
        again.says(
            "The trust store names it at this hash; this is not checked here: if you do not \
             remember approving it, answer no."
        ),
        "{}",
        again.screen
    );
    assert!(!again.says("Approved before"), "{}", again.screen);
    let file = pinned();
    assert!(
        file.contains("kind = \"extension\"") && file.contains("name = \"probe\""),
        "{file}"
    );
    assert!(
        file.contains("kind = \"mcp_server\"") && file.contains("name = \"docs\""),
        "{file}"
    );
}

/// A machine whose person has approvals set up, in a project with an
/// extension, `probe`, that may run `gh`, and an MCP server, `docs`.
fn with_an_extension_and_a_server(name: &str) -> Machine {
    let mut machine = Machine::new(name);
    machine.quick_dialogs();
    machine.person();
    let folder = machine.workspace.join(".cineris/extensions/probe");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"probe\"\nversion = \"1\"\ndescription = \"A test extension\"\nmain = \
         \"main.js\"\n[capabilities]\nexec = [\"gh\"]\n",
    )
    .unwrap();
    std::fs::write(folder.join("main.js"), "// nothing yet\n").unwrap();
    std::fs::write(
        machine.workspace.join(".cineris").join("config.toml"),
        "[mcp.servers.docs]\ncommand = \"docs-mcp\"\nargs = [\"--root\", \".\"]\n",
    )
    .unwrap();
    machine
}

/// The trust store's file, `text`, as its signature covers it: every line
/// but the time the project was trusted at, which is the clock's.
fn signed_entry(text: &str) -> String {
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| !line.starts_with("trusted_at"))
        .collect();
    assert!(
        kept.iter().any(|line| line.starts_with("signature"))
            && kept.iter().any(|line| line.starts_with("revision")),
        "no signed entry: {text}"
    );
    kept.join("\n")
}

/// `setup skill-folders off` loads the configuration in force after its
/// write and says when it still reads the user's skill folders without
/// asking: here the profile the user's file selects sets it on (the full
/// review of step 28, its finding 15: it said only that reads were asked
/// about). Turned on, which the profile agrees with, nothing more is said.
#[test]
fn sys_setup_skill_folders_off_says_when_the_profile_keeps_them_read() {
    let machine = Machine::new("sys_setup_skills_in_force");
    machine.raw_user_config(
        "profile = \"wide\"\n\n[permissions]\nread_skill_folders = false\n\n\
         [profiles.wide.permissions]\nread_skill_folders = true\n",
    );
    // The profile it selects, approved (the signed approvals' third pull
    // request): what applies is said as a session with the approvals open
    // would apply it.
    machine.approve_user_config();
    let off = machine.run(&["setup", "skill-folders", "off"]);
    off.expect_code(0);
    assert!(
        off.stdout.contains("is asked about already")
            && off.stdout.contains(
                "But the configuration in force here still reads your own skill folders without \
                 asking"
            )
            && off.stdout.contains("comes from profile wide"),
        "{}",
        shown(&off)
    );
    let on = machine.run(&["setup", "skill-folders", "on"]);
    on.expect_code(0);
    assert!(
        on.stdout.contains("read without asking") && !on.stdout.contains("But the configuration"),
        "{}",
        shown(&on)
    );
    // Turned on in the file itself, which widens: it waits for the
    // person's approval, and the two places it is given are named. Setup
    // asks no password.
    assert!(
        on.stdout.contains("wait for your approval")
            && on.stdout.contains("permissions.read_skill_folders = true")
            && on.stdout.contains("config approve"),
        "{}",
        shown(&on)
    );
}

/// `ext add` shows what the script registers, evaluated before its
/// question, and approves only on the person's password at a terminal (the
/// signed approvals step); `disable` of one that holds a gate asks first,
/// and with no terminal turns it off only with its pinned version's hash
/// (the owner's answer to the early review of step 28's third pull
/// request); `remove` of a pinned extension unpins and deletes on the
/// password, and not with the hash alone.
#[test]
fn sys_ext_add_disable_and_remove_act_only_on_what_is_shown() {
    use crate::approvals::PASSWORD;
    let mut machine = Machine::new("sys_ext_by_hash");
    machine.quick_dialogs();
    machine.person();
    let folder = machine.home.join("src").join("guard");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"guard\"\nversion = \"1\"\ndescription = \"Guards.\"\nmain = \
         \"main.js\"\n[capabilities]\nhooks = [\"tool.before\"]\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("main.js"),
        "cineris.tool({ name: 'look', description: 'Looks around.', input: { type: 'object' }, \
         async run() { return {}; } });\n\
         cineris.on('tool.before', { tools: ['shell'] }, async () => ({ decision: 'allow' }));\n",
    )
    .unwrap();
    let path = folder.to_string_lossy().into_owned();
    let pins = machine.dirs().state.unwrap().join("pins.toml");
    let pinned = || std::fs::read_to_string(&pins).unwrap_or_default();
    let kept = machine
        .dirs()
        .config
        .unwrap()
        .join("extensions")
        .join("guard");
    let hash_of = |text: &str, before: &str| -> String {
        let at = text
            .find(before)
            .unwrap_or_else(|| panic!("{before}: {text}"));
        text[at + before.len()..]
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .collect()
    };

    // Shown, evaluated, and not approved without the hash.
    let plain = machine.run(&["ext", "add", &path]);
    plain.expect_code(2);
    assert!(
        plain.stdout.contains("Its tools:") && plain.stdout.contains("\"Looks around.\""),
        "{}",
        shown(&plain)
    );
    let hash = hash_of(&plain.stdout, "(its hash is ");
    assert!(
        plain.stderr.contains("in your own terminal"),
        "{}",
        shown(&plain)
    );
    let hashed = machine.run(&["ext", "add", &path, "--hash", &hash]);
    hashed.expect_code(2);
    assert!(
        !kept.exists() && !pinned().contains("guard"),
        "{}",
        pinned()
    );
    let added = machine.signing(&["ext", "add", &path], &[], PASSWORD);
    added.expect_code(0);
    assert!(
        kept.exists() && pinned().contains("guard"),
        "{}",
        added.screen
    );

    // That it may hold gates is said, and it is not turned off without the
    // hash. Which gates is not said: with no password typed, the pin's
    // signed registration is not checked, so the registration cache is not
    // taken for it (`cineris-core`'s `signed` tests have the open key's case).
    let config = machine.dirs().user_config.unwrap();
    let before = std::fs::read_to_string(&config).unwrap_or_default();
    let asked = machine.run(&["ext", "disable", "guard"]);
    asked.expect_code(2);
    assert!(
        asked.stdout.contains("may hold gates") && !asked.stdout.contains("tool.before on shell"),
        "{}",
        shown(&asked)
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap_or_default(), before);
    let wrong = machine.run(&["ext", "disable", "guard", "--hash", "00"]);
    wrong.expect_code(2);
    assert_eq!(std::fs::read_to_string(&config).unwrap_or_default(), before);
    let off = machine.run(&["ext", "disable", "guard", "--hash", &hash]);
    off.expect_code(0);
    assert!(
        std::fs::read_to_string(&config)
            .unwrap()
            .contains("enabled = false"),
        "{}",
        shown(&off)
    );

    // Not removed at all with no terminal, the hash given or not; unpinned
    // and deleted on the password.
    for words in [
        &["ext", "remove", "guard"][..],
        &["ext", "remove", "guard", "--hash", &hash],
    ] {
        let kept_pin = machine.run(words);
        kept_pin.expect_code(2);
        assert!(
            kept.exists() && pinned().contains("guard"),
            "{}",
            shown(&kept_pin)
        );
    }
    let removed = machine.signing(&["ext", "remove", "guard"], &[], PASSWORD);
    removed.expect_code(0);
    assert!(!kept.exists(), "{}", removed.screen);
    assert!(!pinned().contains("guard"), "{}", pinned());
}
/// A harness whose mark of its sessions' commands failed (on Windows, a job
/// it could not make or join; here the test hooks' switch) does not run at
/// full width: each part is a front end, with a machine of its own whose
/// configuration says `unrestricted` (the coordinator's condition on the
/// full review's fixes of the third part).
#[test]
fn sys_a_harness_whose_mark_failed_holds_its_sessions_at_supervised_and_says_so() {
    parts![
        a_headless_run_whose_mark_failed_is_held_at_supervised_and_says_so,
        crate::serve::a_server_whose_mark_failed_refuses_a_raise_past_supervised,
        crate::tui::the_application_whose_mark_failed_says_so,
    ];
}

/// A headless run whose mark failed is held at `supervised`: a write past
/// the workspace, which its configuration's `unrestricted` would make, is
/// refused where nobody can be asked; and it says so on standard error and
/// in its result's `capped`, with no open item.
fn a_headless_run_whose_mark_failed_is_held_at_supervised_and_says_so() {
    let mut machine = Machine::with_config("sys_mark_failed_headless", "");
    machine.fail_the_mark();
    let outside = machine.home.join("outside.txt");
    machine.reply_tool(
        "toolu_1",
        "write",
        &serde_json::json!({"path": outside.to_str().unwrap(), "content": "x\n"}),
    );
    machine.reply_text("Done.");
    let run = machine.run(&[
        "-p",
        "write it",
        "--output",
        "json",
        "--permission-mode",
        "unrestricted",
    ]);
    let result = run.expect_code(0).json();
    assert!(!outside.exists(), "{result}");
    assert_eq!(result["capped"]["level"], "supervised", "{result}");
    assert!(result["capped"].get("item").is_none(), "{result}");
    let reason = result["capped"]["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("could not make a job"), "{result}");
    assert!(
        run.stderr
            .contains("holds its sessions at `supervised` at most"),
        "{}",
        shown(&run)
    );
}
