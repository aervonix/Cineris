//! `cineris mcp …` through the real binary (step 30's seventh part;
//! `docs/architecture/13-mcp.md`, "Managing servers"). The server is the
//! test kit's own, this test binary in a role
//! (`cineris_testkit::mcp_server`): no third-party code runs.

use cineris_testkit::mcp_server::{READY, SERVER};
use cineris_testkit::role::this_binary;

use crate::{Machine, Run};

/// The hash a run printed after `label`.
fn hash_after(run: &Run, label: &str) -> String {
    run.stdout
        .lines()
        .find_map(|line| line.strip_prefix(label))
        .unwrap_or_else(|| panic!("no `{label}` in:\n{}\n{}", run.stdout, run.stderr))
        .trim()
        .to_owned()
}

/// A server of the user's is added and approved with no terminal by the
/// two hashes shown, in order, and started for nothing before the first
/// (`inspect` of it unapproved shows it and starts nothing):
/// the entry's hash alone starts it and shows its tools; both pin it and
/// its tool; `inspect` starts it again and shows its standard error;
/// `remove` takes its pins and its entry on its own hash. A project's
/// `.mcp.json` server is listed and never started in an untrusted project.
/// The other clients' files of the user's are imported on their hash, none
/// approved.
#[test]
fn sys_mcp_adds_approves_inspects_and_removes_by_the_hashes_shown() {
    let machine = Machine::new("mcp_commands");
    // The variable the server is given, set where the binary runs: its
    // value is never shown.
    let run = |arguments: &[&str]| {
        let run = Run::of(
            machine
                .command(arguments)
                .env("ECHO_TOKEN", "tk-5e3c7a91")
                .output()
                .expect("the binary runs"),
        );
        assert!(
            !run.stdout.contains("tk-5e3c7a91") && !run.stderr.contains("tk-5e3c7a91"),
            "{arguments:?}: {}\n{}",
            run.stdout,
            run.stderr
        );
        run
    };
    let program = this_binary();
    let arguments = SERVER.arguments("echo");
    let mut add: Vec<&str> = vec!["mcp", "add", "echo", "--env", "ECHO_TOKEN", "--", &program];
    add.extend(arguments.iter().map(String::as_str));

    // Written, then the first question: not answered, nothing started.
    let added = run(&add);
    added.expect_code(2);
    assert!(added.stdout.contains("was added to `~"), "{}", added.stdout);
    assert!(added.stdout.contains("ECHO_TOKEN"), "{}", added.stdout);
    assert!(added.stderr.contains("was not started"), "{}", added.stderr);
    assert!(
        added
            .stderr
            .contains("stays in your configuration, not approved: it grants nothing")
            && added.stderr.contains("mcp approve echo"),
        "{}",
        added.stderr
    );
    let entry = hash_after(&added, "Its entry's hash: ");
    // Not approved: `inspect` shows it and starts nothing.
    let shown = run(&["mcp", "inspect", "echo"]);
    shown.expect_code(0);
    assert!(
        shown.stdout.contains("not started until it is approved") && !shown.stdout.contains(READY),
        "{}\n{}",
        shown.stdout,
        shown.stderr
    );

    // The entry's hash starts it and shows its tools; nothing is pinned.
    let started = run(&["mcp", "approve", "echo", "--hash", &entry]);
    started.expect_code(2);
    assert!(
        started.stdout.contains("Says back `echo`"),
        "{}\n{}",
        started.stdout,
        started.stderr
    );
    assert!(
        started.stderr.contains("was not approved"),
        "{}",
        started.stderr
    );
    let tools = hash_after(&started, "Its tools' hash: ");
    let wrong = run(&["mcp", "approve", "echo", "--hash", &entry, "--hash", &entry]);
    wrong.expect_code(2);
    assert!(wrong.stderr.contains("is not the hash"), "{}", wrong.stderr);

    // Both pin the server and its tool.
    let approved = run(&["mcp", "approve", "echo", "--hash", &entry, "--hash", &tools]);
    approved.expect_code(0);
    assert!(
        approved.stdout.contains("`echo/echo`"),
        "{}",
        approved.stdout
    );
    let listed = run(&["mcp", "list"]);
    listed.expect_code(0);
    assert!(
        listed.stdout.contains("`echo`  approved, yours"),
        "{}",
        listed.stdout
    );
    let inspected = run(&["mcp", "inspect", "echo"]);
    inspected.expect_code(0);
    assert!(inspected.stdout.contains(READY), "{}", inspected.stdout);
    assert!(
        inspected.stdout.contains("(approved)"),
        "{}",
        inspected.stdout
    );

    // Removed on its own hash: its pins and its entry.
    let asked = run(&["mcp", "remove", "echo"]);
    asked.expect_code(2);
    let removal = hash_after(&asked, "Its hash: ");
    run(&["mcp", "remove", "echo", "--hash", &removal]).expect_code(0);
    let listed = run(&["mcp", "list"]);
    assert!(!listed.stdout.contains("`echo`"), "{}", listed.stdout);

    // A project's `.mcp.json`: listed, never started untrusted.
    std::fs::write(
        machine.workspace.join(".mcp.json"),
        format!(
            r#"{{"mcpServers": {{"docs": {{"command": {}, "args": {}}}}}}}"#,
            serde_json::to_string(&program).unwrap(),
            serde_json::to_string(&SERVER.arguments("find")).unwrap()
        ),
    )
    .unwrap();
    let listed = run(&["mcp", "list"]);
    assert!(
        listed
            .stdout
            .contains("`docs`  the project is not trusted, the project's .mcp.json"),
        "{}",
        listed.stdout
    );
    let shown = run(&["mcp", "approve", "docs"]);
    let entry = hash_after(&shown, "Its entry's hash: ");
    let refused = run(&["mcp", "approve", "docs", "--hash", &entry]);
    refused.expect_code(2);
    assert!(refused.stderr.contains("not trusted"), "{}", refused.stderr);

    // Another client's file of the user's own, imported on its hash.
    let cursor = machine.home.join(".cursor");
    std::fs::create_dir_all(&cursor).unwrap();
    std::fs::write(
        cursor.join("mcp.json"),
        r#"{"mcpServers": {"tracker": {"command": "tracker-mcp", "env": {"T": "${T}"}},
            "other": {"command": "other-mcp"}}}"#,
    )
    .unwrap();
    // Narrowed to one by its name: the hash is of it alone.
    let found = run(&["mcp", "import", "tracker"]);
    found.expect_code(2);
    assert!(
        found.stdout.contains("`tracker` from `~"),
        "{}",
        found.stdout
    );
    assert!(
        found.stdout.contains("given the variable `T`"),
        "{}",
        found.stdout
    );
    let hash = hash_after(&found, "Their hash: ");
    assert!(!found.stdout.contains("`other`"), "{}", found.stdout);
    run(&["mcp", "import", "tracker", "--hash", &hash]).expect_code(0);
    let listed = run(&["mcp", "list"]);
    assert!(!listed.stdout.contains("`other`"), "{}", listed.stdout);
    assert!(
        listed.stdout.contains("`tracker`  not approved, yours"),
        "{}",
        listed.stdout
    );
}
