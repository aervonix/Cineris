//! Headless runs through the real binary: every exit code of the table in
//! `docs/architecture/10-headless.md`, the three output formats, and
//! standard output carrying the result and nothing else. 130 and 143 are in
//! `signals`.

use std::io::Write;
use std::process::Stdio;

use serde_json::json;

use crate::{Machine, OTHER_MODEL, jsonl, shown};

#[test]
fn sys_exit_0_in_each_format_with_only_the_result_on_standard_output() {
    let machine = Machine::new("sys_exit_0");

    machine.reply_fixture("text");
    let text = machine.run(&["-p", "say hello"]);
    text.expect_code(0);
    assert_eq!(text.stdout, "Hello, test suite!\n", "{}", shown(&text));

    machine.reply_fixture("text");
    let json = machine.run(&["-p", "say hello", "--output", "json"]);
    let record = json.expect_code(0).json();
    assert_eq!(record["type"], "result");
    assert_eq!(record["outcome"], "completed");
    assert_eq!(record["result"], "Hello, test suite!");
    assert_eq!(record["stop_reason"], "end");
    assert_eq!(record["requests"], 1);
    assert_eq!(record["usage"]["input"], 29);
    assert!(record["session_id"].as_str().unwrap().starts_with("s_"));
    assert!(record.get("error").is_none(), "{record}");

    machine.reply_fixture("text");
    let lines = machine.run(&["-p", "say hello", "--output", "jsonl", "--include-deltas"]);
    lines.expect_code(0);
    let lines = jsonl(&lines.stdout);
    assert_eq!(lines[0]["model"], crate::MODEL);
    assert_eq!(lines[0]["session_id"], record_session(&lines));
    let types: Vec<&str> = lines
        .iter()
        .filter_map(|line| line["type"].as_str())
        .collect();
    for wanted in [
        "turn.started",
        "item.delta",
        "item.completed",
        "turn.completed",
    ] {
        assert!(types.contains(&wanted), "{wanted} in {types:?}");
    }
    assert_eq!(lines.last().unwrap()["outcome"], "completed");

    // --quiet leaves standard error empty; the result is still written.
    machine.reply_fixture("text");
    let quiet = machine.run(&["-p", "say hello", "--quiet"]);
    quiet.expect_code(0);
    assert_eq!(quiet.stdout, "Hello, test suite!\n");
    assert_eq!(quiet.stderr, "", "--quiet writes nothing on standard error");

    // Without --include-deltas there are none.
    machine.reply_fixture("text");
    let whole = machine.run(&["-p", "say hello", "--output", "jsonl"]);
    let whole = jsonl(&whole.expect_code(0).stdout);
    assert!(
        whole.iter().all(|line| line["type"] != "item.delta"),
        "{whole:?}"
    );
}

fn record_session(lines: &[serde_json::Value]) -> serde_json::Value {
    lines.last().unwrap()["session_id"].clone()
}

#[test]
fn sys_piped_input_comes_before_the_prompt_and_a_tool_call_is_not_on_standard_output() {
    let machine = Machine::new("sys_piped");
    std::fs::write(machine.workspace.join("notes.txt"), "the notes\n").unwrap();
    machine.reply_tool("toolu_1", "read", &json!({"path": "notes.txt"}));
    machine.reply_text("Read it.");
    let mut child = machine
        .command(&[
            "-p",
            "summarise this",
            "--system-append",
            "Answer in haiku.",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"context from a pipe\n")
        .unwrap();
    let run = crate::Run::of(child.wait_with_output().unwrap());
    run.expect_code(0);
    assert_eq!(run.stdout, "Read it.\n", "{}", shown(&run));
    let first = String::from_utf8(machine.server.requests()[0].body.clone()).unwrap();
    assert!(
        first.contains("context from a pipe\\n\\nsummarise this"),
        "{first}"
    );
    assert!(first.contains("Answer in haiku."), "{first}");

    // Input that is not UTF-8 (a diff of a file in another encoding) is
    // read with U+FFFD in place of what cannot be read, not refused.
    machine.reply_text("Read it.");
    let mut child = machine
        .command(&["-p", "review this"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"caf\xe9 au lait\n")
        .unwrap();
    let run = crate::Run::of(child.wait_with_output().unwrap());
    run.expect_code(0);
    let body = String::from_utf8(machine.server.requests()[2].body.clone()).unwrap();
    assert!(body.contains("caf\u{fffd} au lait"), "{body}");
}

#[test]
fn sys_exit_2_for_mistakes_and_invalid_configuration_before_anything_is_sent() {
    let machine = Machine::new("sys_exit_2");
    machine.run(&["-p", "x", "--output", "xml"]).expect_code(2);
    machine
        .run(&["-p", "x", "--allow", "not-an-effect:x"])
        .expect_code(2);
    // The interactive application refuses it too, before it looks for a
    // terminal: a mistyped deny is never dropped.
    let refused = machine.run(&["--deny", "not-an-effect:x"]);
    refused.expect_code(2);
    assert!(
        refused.stderr.contains("is not an effect"),
        "{}",
        refused.stderr
    );

    let unknown = machine.run(&["-p", "x", "--model", "no-such-model", "--output", "json"]);
    let record = unknown.expect_code(2).json();
    assert_eq!(record["outcome"], "failed");
    assert_eq!(record["error"]["kind"], "config");

    machine.user_config("[limits.turn]\nrequests = \"many\"\n");
    let invalid = machine.run(&["-p", "x", "--output", "json"]);
    let record = invalid.expect_code(2).json();
    assert_eq!(record["error"]["code"], "invalid_configuration");
    assert!(machine.server.requests().is_empty());
}

#[test]
fn sys_exit_3_with_no_key_or_a_rejected_one() {
    let machine = Machine::new("sys_exit_3");
    let no_key = machine
        .command(&["-p", "x", "--output", "json"])
        .env_remove("ANTHROPIC_API_KEY")
        .output()
        .unwrap();
    let no_key = crate::Run::of(no_key);
    assert_eq!(no_key.expect_code(3).json()["error"]["kind"], "auth");
    assert!(machine.server.requests().is_empty());

    machine.reply_fixture("error-authentication");
    let rejected = machine.run(&["-p", "x", "--output", "json"]);
    let record = rejected.expect_code(3).json();
    assert_eq!(record["error"]["kind"], "auth");
    // The key never reaches either stream.
    assert!(!rejected.stdout.contains(crate::KEY) && !rejected.stderr.contains(crate::KEY));
}

#[test]
fn sys_exit_4_5_and_8_for_the_provider_the_model_and_the_context() {
    let machine = Machine::new("sys_exit_4_5_8");
    machine.reply_fixture("error-invalid-request");
    let record = machine.run(&["-p", "x", "--output", "json"]);
    assert_eq!(record.expect_code(4).json()["error"]["kind"], "provider");

    machine.reply_fixture("stop-refusal");
    let refused = machine.run(&["-p", "x", "--output", "json"]);
    let record = refused.expect_code(5).json();
    assert_eq!(record["outcome"], "failed");
    assert_eq!(record["stop_reason"], "refusal");

    machine.server.push(
        cineris_testkit::ServerReply::status(413)
            .header("content-type", "application/json")
            .send(
                json!({"type": "error", "error": {"type": "request_too_large",
                    "message": "Request exceeds the maximum allowed number of bytes."}})
                .to_string(),
            ),
    );
    let large = machine.run(&["-p", "x", "--output", "json"]);
    assert_eq!(
        large.expect_code(8).json()["error"]["kind"],
        "context_overflow"
    );
}

/// Under `--fail-on-denial`, an extension's host call nobody can answer
/// stops its turn from inside its tool's run. When that call was the last
/// of its response the model is not asked again: the turn itself ends
/// `denied`, and the outcome and exit code 6 agree with it. The project's
/// extension is approved with its trust, signed with the person's key as
/// `permissions trust`'s yes signs it ([`Machine::trusted`]), and the run
/// is at a terminal, where it asks for the password to use it (the signed
/// approvals step).
#[test]
fn sys_exit_6_when_an_extensions_host_call_stops_the_last_call_under_fail_on_denial() {
    let mut machine = Machine::new("sys_exit_6_host_call");
    machine.quick_dialogs();
    machine.person();
    let folder = machine.workspace.join(".cineris/extensions/probe");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"probe\"\nversion = \"1\"\ndescription = \"A test extension\"\nmain = \
         \"main.js\"\n[capabilities]\nwrite = [\".env\"]\n",
    )
    .unwrap();
    // A script that catches the refusal and would go on: the stop ends its
    // call all the same.
    std::fs::write(
        folder.join("main.js"),
        "cineris.tool({ name: 'ci', run: async () => { try { await \
         cineris.fs.write('.env', 'TOKEN=1\\n') } catch (e) { } return \
         'went on' } });\n",
    )
    .unwrap();
    machine.trusted(true);

    machine.reply_tool(
        "toolu_1",
        "tool_call",
        &json!({"tool": "probe/ci", "arguments": {}}),
    );
    // What the model would say if it were asked again.
    machine.reply_text("Done anyway.");
    let mut session = machine.tui(&[
        "-p",
        "set up CI",
        "--output",
        "json",
        "--fail-on-denial",
        "--allow",
        "ext probe/*",
    ]);
    session.wait_for(crate::tui::LIMIT, "the approvals' password", |t| {
        t.shows("to use this session's approvals")
    });
    crate::approvals::type_password(&mut session, crate::approvals::PASSWORD);
    let run = crate::approvals::ended(&mut session);
    run.expect_code(6);
    let record = run.json();
    assert_eq!(record["outcome"], "denied", "{record}");
    assert_eq!(record["error"]["code"], "permission_denied", "{record}");
    assert_eq!(
        record["permission_denials"][0]["tool"], "probe/ci",
        "{record}"
    );
    assert_eq!(
        machine.server.requests().len(),
        1,
        "the model was asked again: {record}"
    );
    assert_eq!(record["requests"], 1, "{record}");
    assert!(!machine.workspace.join(".env").exists());
}

#[test]
fn sys_exit_6_with_fail_on_denial_and_a_denial_listed_without_it() {
    let machine = Machine::new("sys_exit_6");
    // The project's own configuration directory is protected: a write there
    // needs an answer at every level below `unrestricted`.
    let target = ".cineris/notes.md";
    let write = json!({"path": target, "content": "new\n"});

    // Without the flag the call is refused, the model is told, and the run
    // goes on to its end.
    machine.reply_tool("toolu_1", "write", &write);
    machine.reply_text("I could not write it.");
    let refused = machine.run(&["-p", "write a note", "--output", "json"]);
    let record = refused.expect_code(0).json();
    assert_eq!(record["result"], "I could not write it.");
    assert_eq!(record["files_changed"], json!([]));
    assert_eq!(record["permission_denials"][0]["tool"], "write");
    assert_eq!(record["permission_denials"][0]["call_id"], "toolu_1");
    assert!(!machine.workspace.join(target).exists());

    // With it, the first such call ends the run.
    machine.reply_tool("toolu_2", "write", &write);
    let failed = machine.run(&["-p", "write a note", "--output", "json", "--fail-on-denial"]);
    let record = failed.expect_code(6).json();
    assert_eq!(record["outcome"], "denied");
    assert_eq!(record["permission_denials"][0]["call_id"], "toolu_2");
    assert_eq!(
        machine.server.requests().len(),
        3,
        "nothing was sent after the denial"
    );

    // An allow rule on the command line lets it through.
    machine.reply_tool("toolu_3", "write", &write);
    machine.reply_text("Written.");
    let allowed = machine.run(&[
        "-p",
        "write a note",
        "--fail-on-denial",
        "--allow",
        "write .cineris/notes.md",
    ]);
    allowed.expect_code(0);
    assert_eq!(allowed.stdout, "Written.\n");
    assert!(machine.workspace.join(target).exists());

    // A deny rule on the command line holds even where nothing is asked.
    std::fs::remove_file(machine.workspace.join(target)).unwrap();
    machine.reply_tool("toolu_4", "write", &write);
    machine.reply_text("Refused.");
    let denied = machine.run(&[
        "-p",
        "write a note",
        "--permission-mode",
        "unrestricted",
        "--deny",
        "write .cineris/notes.md",
    ]);
    denied.expect_code(0);
    assert_eq!(denied.stdout, "Refused.\n");
    assert!(
        !machine.workspace.join(target).exists(),
        "the deny rule held"
    );
}

#[test]
fn sys_exit_7_at_a_limit() {
    let machine = Machine::new("sys_exit_7");
    std::fs::write(machine.workspace.join("notes.txt"), "the notes\n").unwrap();
    machine.reply_tool("toolu_1", "read", &json!({"path": "notes.txt"}));
    let run = machine.run(&[
        "-p",
        "read the notes",
        "--max-requests",
        "1",
        "--output",
        "jsonl",
    ]);
    run.expect_code(7);
    let lines = jsonl(&run.stdout);
    assert_eq!(lines.last().unwrap()["outcome"], "limit");
    // A read changes nothing.
    assert_eq!(lines.last().unwrap()["files_changed"], json!([]));
    assert_eq!(machine.server.requests().len(), 1);
}

#[test]
fn sys_exit_1_when_the_harness_itself_fails() {
    // The data directory is under a plain file, so no session can be
    // written: nothing the user typed, nothing a provider said.
    let machine = Machine::new("sys_exit_1");
    let blocker = machine.home.join("blocker");
    std::fs::write(&blocker, "a file").unwrap();
    let data = blocker.join("data");
    // On the command line: the user's own file's data folder waits for the
    // person's approval, and a run with no terminal has nobody to give it
    // (the signed approvals' third pull request).
    let run = machine.run(&[
        "-p",
        "x",
        "--output",
        "json",
        "-c",
        &format!("session.data_dir={}", toml_string(data.to_str().unwrap())),
    ]);
    let record = run.expect_code(1).json();
    assert_eq!(record["outcome"], "failed");
    assert_eq!(record["error"]["kind"], "internal");
    assert!(machine.server.requests().is_empty());
}

#[test]
fn sys_continue_resumes_the_latest_session_and_no_session_keeps_none() {
    let machine = Machine::new("sys_continue");
    machine.reply_text("First.");
    let first = machine.run(&["-p", "one", "--output", "json"]);
    let session = first.expect_code(0).json()["session_id"].clone();

    machine.reply_text("Second.");
    let second = machine.run(&["-p", "two", "--continue", "--output", "json"]);
    assert_eq!(second.expect_code(0).json()["session_id"], session);
    // The model was sent the first exchange.
    let body = String::from_utf8(machine.server.requests()[1].body.clone()).unwrap();
    assert!(body.contains("First.") && body.contains("two"), "{body}");

    machine.reply_text("Resumed.");
    let resumed = machine.run(&[
        "-p",
        "again",
        "--resume",
        session.as_str().unwrap(),
        "--output",
        "json",
    ]);
    assert_eq!(resumed.expect_code(0).json()["session_id"], session);
    machine.reply_text("Forked.");
    let forked = machine.run(&[
        "-p",
        "aside",
        "--fork",
        session.as_str().unwrap(),
        "--output",
        "json",
    ]);
    let fork = forked.expect_code(0).json()["session_id"].clone();
    assert_ne!(fork, session);
    let body = String::from_utf8(machine.server.requests()[3].body.clone()).unwrap();
    assert!(
        body.contains("Resumed.") && body.contains("aside"),
        "the fork has the history: {body}"
    );
    machine
        .run(&["-p", "x", "--resume", "s_no_such_session"])
        .expect_code(2);

    machine.reply_text("Third.");
    let fresh = machine.run(&["-p", "three", "--no-session", "--output", "json"]);
    let fresh = fresh.expect_code(0).json()["session_id"].clone();
    assert_ne!(fresh, session);
    // The session and its fork are stored; the run with no session is not.
    let listed = machine.run(&["sessions", "list", "--json"]);
    assert_eq!(
        listed.expect_code(0).stdout.lines().count(),
        2,
        "{}",
        shown(&listed)
    );
    assert!(listed.stdout.contains(fork.as_str().unwrap()));
    assert!(!listed.stdout.contains(fresh.as_str().unwrap()));
    assert!(listed.stdout.contains(session.as_str().unwrap()));

    // The flags that choose a model and a speed are the user's own.
    machine.reply_text("Fourth.");
    let chosen = machine.run(&[
        "-p",
        "four",
        "--model",
        OTHER_MODEL,
        "--speed",
        "fast",
        "--output",
        "jsonl",
    ]);
    let lines = jsonl(&chosen.expect_code(0).stdout);
    assert_eq!(lines[0]["model"], OTHER_MODEL);
    let body = String::from_utf8(machine.server.requests().last().unwrap().body.clone()).unwrap();
    assert!(body.contains("\"speed\":\"fast\""), "{body}");
}

/// A string as TOML writes it.
pub fn toml_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// What a log of 10,000 entries adds when the program itself resumes a
/// session (`docs/performance-budgets.md`, "Data paths"): a run that resumes
/// it, less the same run of a session of one turn. Most of it is opening the
/// log, and it is all that grows with one. The other entries are a branch
/// beside the one resumed, so that the request is the same. Run by hand, in
/// the shipped profile (the program is built with the tests' hooks on): the
/// tests of `cineris-session` time the same code in a binary of their own,
/// where it lies elsewhere.
#[test]
#[ignore = "a measurement, run by hand in the build that ships"]
fn perf_resuming_a_session_of_ten_thousand_entries() {
    let median = |entries: usize| {
        let machine = Machine::new(&format!("perf_resuming_{entries}"));
        let line = "    let value = table.get(key).ok_or(Error::Missing)?;\n";
        std::fs::write(machine.workspace.join("notes.txt"), line.repeat(30)).unwrap();
        machine.reply_tool("toolu_1", "read", &json!({"path": "notes.txt"}));
        machine.reply_text(&"The function reads the configuration and checks it. ".repeat(12));
        let first = machine.run(&["-p", "read the notes", "--output", "json"]);
        let session = first.expect_code(0).json()["session_id"].clone();
        let session = session.as_str().unwrap();
        let log = session_log(&machine.home, session).expect("the session's log");
        let text = std::fs::read_to_string(&log).unwrap();
        let (header, turn) = text.split_once('\n').unwrap();
        let root: serde_json::Value = serde_json::from_str(header).unwrap();
        let entries_of_a_turn: Vec<serde_json::Value> = turn
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .filter(|entry: &serde_json::Value| entry.get("item").is_some())
            .collect();
        let mut long = format!("{header}\n");
        let mut parent = root["id"].clone();
        for n in 0..entries {
            let mut entry = entries_of_a_turn[n % entries_of_a_turn.len()].clone();
            let id = json!(format!("beside_{n}"));
            entry["item"]["id"] = json!(format!("beside_item_{n}"));
            entry["parent"] = std::mem::replace(&mut parent, id.clone());
            entry["id"] = id;
            long.push_str(&entry.to_string());
            long.push('\n');
        }
        long.push_str(turn);
        let mut times: Vec<f64> = (0..41)
            .map(|_| {
                // On the disk before the clock starts: the run flushes what
                // it appends, and would wait for these bytes too.
                let mut file = std::fs::File::create(&log).unwrap();
                std::io::Write::write_all(&mut file, long.as_bytes()).unwrap();
                file.sync_all().unwrap();
                drop(file);
                machine.reply_text("Yes.");
                let started = std::time::Instant::now();
                let run = machine.run(&["-p", "go on", "--resume", session, "--output", "json"]);
                let took = started.elapsed().as_secs_f64() * 1e3;
                run.expect_code(0);
                took
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "resuming with {entries} entries beside ({:.1} MB): median {:.2} ms, least {:.2} ms",
            long.len() as f64 / 1e6,
            times[times.len() / 2],
            times[0]
        );
        times[times.len() / 2]
    };
    let (short, long) = (median(0), median(10_000));
    cineris_testkit::numbers::report("resume.of_one_turn", short, "ms");
    cineris_testkit::numbers::report("resume.of_ten_thousand_entries", long, "ms");
    cineris_testkit::numbers::report("resume.the_long_log_adds", long - short, "ms");
}

/// The log of `session` somewhere under `folder`: the file whose first line
/// is the session's.
fn session_log(folder: &std::path::Path, session: &str) -> Option<std::path::PathBuf> {
    std::fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if entry.file_type().ok()?.is_dir() {
            return session_log(&path, session);
        }
        let text = std::fs::read_to_string(&path).ok()?;
        let first: serde_json::Value = serde_json::from_str(text.lines().next()?).ok()?;
        (first["kind"] == "session" && first["session"] == session).then_some(path)
    })
}
