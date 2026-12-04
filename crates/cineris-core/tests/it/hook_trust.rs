//! A trusted project's approved hook commands against what its file does
//! to them and against its trust taken away (the review of step 28,
//! findings 4 and 5).
//!
//! - **An approved gate does not lapse.** Once a project's hook is
//!   approved, its entry changed (its `observe`, its event, its tools, or
//!   only its time), taken out, turned off (`enabled = false`) or no longer
//!   compiling holds a failing gate on `tool.before` for every call and on
//!   `prompt.submit`: what it gated when approved is not known (its pin
//!   keeps its hash alone), and the project's file, which the model may
//!   have written, lifts none of it. The person lifts it: a yes to the
//!   changed entry, or a yes that takes a removed one's approval away
//!   (the trust question, `cineris permissions trust`).
//! - **A project's hooks leave with its trust,** at the reload's look that
//!   sees it taken away, its held gates with them: the person's act, not
//!   the model's.
//! - **An entry that stops counting holds,** at the reload's look that sees
//!   it unsigned or signed by another key: the project's hooks are held
//!   back, every gate its entry names refusing, until the person signs
//!   again; another program that can write the store lifts nothing (the
//!   third review of the signed approvals, finding 2).

use cineris_core::ext::HookOutcome;
use cineris_policy::Definition;
use cineris_protocol::event::{Event, Notice, TurnOutcome};
use cineris_protocol::methods::{ConfigReloadParams, Op, TrustResourceKind};
use serde_json::json;

use crate::extensions_found::{open_answering, project_key, state, trust_store, yes};
use crate::extensions_trust::not_now;
use crate::hook_commands::{entry, for_edit, this_binary};
use crate::{Front, World, calls, says};

/// A project's gate on `tool.before` for the tools `tools` (TOML), with
/// `extra` keys: its program fails, so it refuses what it is on.
fn gate(tools: &str, extra: &str) -> String {
    entry(
        "gate",
        "tool.before",
        &this_binary("fail", &[]),
        &format!("tools = [{tools}]\n{extra}"),
    )
}

/// Trusts the project `key` with `hooks` approved, as `cineris permissions
/// trust` does at the person's password: its rules pinned as read.
fn trust_with(
    core: &cineris_core::Core,
    key: &cineris_core::Project,
    hooks: &[cineris_core::ProjectHookCommand],
) {
    let reading = core.trust_reading(key).unwrap();
    let approving = cineris_core::Approving {
        hooks: hooks.to_vec(),
        ..cineris_core::Approving::default()
    };
    core.trust_project_with(key, &reading, &approving, crate::person_key())
        .unwrap();
}

/// A `config/reload` of what changed, as the interface's look makes it.
async fn reload(
    front: &Front,
) -> Result<cineris_protocol::methods::OpResult, cineris_core::OpError> {
    front
        .op(Op::ConfigReload(ConfigReloadParams {
            changed_only: true,
            ..ConfigReloadParams::default()
        }))
        .await
}

/// Why the last prompt given back to `front`'s client was refused.
fn returned(front: &Front) -> String {
    front.drain();
    front
        .events()
        .into_iter()
        .rev()
        .find_map(|event| match event.event {
            Event::Notice(Notice::PromptReturned(returned)) => Some(returned.message),
            _ => None,
        })
        .expect("a prompt given back")
}

/// The read's outcome in a session of a new core, opened answering the
/// trust question with `answer`: the outcome and what the model was shown,
/// with how many questions were put.
fn read_once(
    world: &World,
    answer: cineris_protocol::methods::TrustResponse,
) -> (String, String, usize) {
    let core = world.core();
    world.run(async {
        let (front, asked) = open_answering(world, &core, answer).await;
        let ended = front.turn("read it").await;
        assert_eq!(ended.outcome, TurnOutcome::Completed, "{ended:?}");
        let (tool, outcome, text) = front.results().first().cloned().expect("the read");
        assert_eq!(tool, "read");
        front.close().await;
        (outcome.to_string(), text, asked.len())
    })
}

/// A project's gate on `read`, approved as `cineris permissions trust`
/// approves it, refuses the read. Then its file changes it in each way
/// that, were the held gate made from the changed entry, would move it off
/// the read (`observe`, its event, its tools), and in a way that would not
/// (its time); takes it out; turns it off; and breaks it. Each time,
/// answered not now, the session holds every prompt, the gate refusing it,
/// and says how to lift it, naming neither the entry nor `enabled = false`
/// as a way out. A yes to a changed entry lifts it: the read runs; a yes to
/// the question that lists a removed one takes its approval away: the read
/// runs, and the next session is not asked. Before the fix, every change
/// but the time let the read run, and a removed or turned off gate held
/// nothing, unsaid.
#[test]
fn an_approved_projects_gate_holds_whatever_its_file_does_to_it() {
    let read = || calls(&[("c1", "read", json!({"path": "a.txt"}))]);
    let world = World::new(
        "hook_trust_held",
        [
            read(),
            says("Done."),
            read(),
            says("Done."),
            read(),
            says("Done."),
        ],
    );
    world.put("a.txt", "the file\n");
    world.project_config(&gate("\"read\"", ""));
    let _ = state(&world);
    let core = world.core();
    let key = core.project(&world.workspace).unwrap();
    let hooks = core.project_hook_commands(&key).unwrap();
    assert_eq!(hooks.len(), 1, "{hooks:?}");
    trust_with(&core, &key, &hooks);

    // Approved as it is: the gate refuses the read, and nothing is asked.
    let (outcome, text, asked) = read_once(&world, not_now());
    assert_eq!((outcome.as_str(), asked), ("denied", 0), "{text}");

    let cases = [
        ("observe", gate("\"read\"", "observe = true"), "has changed"),
        (
            "its event",
            entry(
                "gate",
                "tool.after",
                &this_binary("fail", &[]),
                "tools = [\"read\"]",
            ),
            "has changed",
        ),
        ("its tools", gate("\"edit\"", ""), "has changed"),
        (
            "its time",
            gate("\"read\"", "timeout = \"6s\""),
            "has changed",
        ),
        (
            "taken out",
            String::new(),
            "is no longer in the project's file",
        ),
        (
            "turned off",
            gate("\"read\"", "enabled = false"),
            "turned off",
        ),
        (
            "broken",
            "[hooks.gate]\nevent = \"tool.before\"\ncommand = [\"check\", \"--file={path}\"]\n"
                .to_owned(),
            "no longer compiles",
        ),
    ];
    for (case, config, said) in cases {
        world.project_config(&config);
        let core = world.core();
        world.run(async {
            let (front, _) = open_answering(&world, &core, not_now()).await;
            let ended = front.turn("read it").await;
            assert_eq!(ended.outcome, TurnOutcome::Denied, "{case}: {ended:?}");
            let why = returned(&front);
            for words in ["`gate`", said, "holds every call and every prompt"] {
                assert!(why.contains(words), "{case}: {words}: {why}");
            }
            assert!(!why.contains("Correct its entry"), "{case}: {why}");
            let told = front
                .notices()
                .into_iter()
                .filter(|notice| notice.contains("holds every tool call and every prompt"))
                .count();
            assert_eq!(told, 1, "{case}: {:?}", front.notices());
            assert!(front.results().is_empty(), "{case}: nothing ran");
            front.close().await;
        });
    }

    // Changed, and approved as it is now: on `edit` alone, the read runs.
    world.project_config(&gate("\"edit\"", ""));
    let (outcome, text, asked) = read_once(&world, yes());
    assert_eq!((outcome.as_str(), asked), ("success", 1), "{text}");

    // Taken out, and its approval taken away by a yes to the question that
    // lists it as removed: the read runs, and nothing is asked again.
    world.project_config("");
    let before = trust_store(&world)
        .project(&project_key(&world), Some(&crate::person().verifier()))
        .unwrap()
        .revision();
    let core = world.core();
    world.run(async {
        let (front, asked) = open_answering(&world, &core, yes()).await;
        let [question] = asked.as_slice() else {
            panic!("one question: {asked:?}");
        };
        let [listed] = question.resources.as_slice() else {
            panic!("the removed hook alone: {:?}", question.resources);
        };
        assert_eq!(
            (&listed.kind, listed.name.as_str()),
            (&TrustResourceKind::Hook, "gate")
        );
        for words in [
            "Removed:",
            "is no longer in the project's file",
            "A yes takes its approval away",
        ] {
            assert!(listed.detail.contains(words), "{words}: {}", listed.detail);
        }
        front.turn("read it").await;
        let (_, outcome, text) = front.results().first().cloned().expect("the read");
        assert_eq!(outcome, "success", "{text}");
        front.close().await;
    });
    // Taken away by the yes's one signed change: the entry still counts
    // with the person's key, and holds the pin nowhere, signed or held.
    let after = trust_store(&world)
        .project(&project_key(&world), Some(&crate::person().verifier()))
        .unwrap();
    assert!(after.is_trusted(), "signed whole, by the one yes");
    assert!(
        after.held(&TrustResourceKind::Hook).is_empty(),
        "its pin is gone"
    );
    assert_eq!(after.revision(), before + 1, "one change, not two");
    let (_, asked) = world.run(async {
        let (front, asked) = open_answering(&world, &core, yes()).await;
        front.close().await;
        ((), asked)
    });
    assert!(asked.is_empty(), "{asked:?}");
}

/// `cineris permissions trust`'s way (`Core::project_removed`,
/// `Core::trust_project_dropping`): a trusted project's approved hook that
/// is turned off and its approved extension whose folder is gone (the twin
/// of the hook's: `approve` kept a gone extension's pin, so trusting the
/// project again did not take it away) are each listed as removed, a hook
/// or an extension, and saying so; trusting the project with them takes
/// each approval away, and leaves the rest approved.
#[test]
fn trusting_a_project_again_takes_away_the_approvals_shown_as_removed() {
    let world = World::new("hook_trust_dropping", []);
    world.project_config(
        &[
            gate("\"read\"", ""),
            entry("lint", "turn.end", &this_binary("fail", &[]), ""),
        ]
        .concat(),
    );
    let _ = state(&world);
    let core = world.core();
    let key = core.project(&world.workspace).unwrap();
    let hooks = core.project_hook_commands(&key).unwrap();
    assert_eq!(hooks.len(), 2, "{hooks:?}");
    trust_with(&core, &key, &hooks);
    let gone = Definition::of(TrustResourceKind::Extension, "tracker", ["gone"]);
    crate::person().approve(
        &trust_store(&world),
        &project_key(&world),
        std::slice::from_ref(&gone),
        false,
    );
    assert_eq!(
        core.project_removed(&key).unwrap().len(),
        1,
        "the extension alone"
    );

    world.project_config(
        &[
            gate("\"read\"", "enabled = false"),
            entry("lint", "turn.end", &this_binary("fail", &[]), ""),
        ]
        .concat(),
    );
    let removed = core.project_removed(&key).unwrap();
    let listed: Vec<(TrustResourceKind, &str)> = removed
        .iter()
        .map(|one| (one.kind.clone(), one.name.as_str()))
        .collect();
    assert_eq!(
        listed,
        [
            (TrustResourceKind::Extension, "tracker"),
            (TrustResourceKind::Hook, "gate")
        ]
    );
    assert!(
        removed[0]
            .detail
            .contains("is no longer in its folder of extensions"),
        "{}",
        removed[0].detail
    );
    assert!(
        removed[0].detail.contains("What it gated is not known"),
        "{}",
        removed[0].detail
    );
    assert!(
        removed[1].detail.contains("turned off"),
        "{}",
        removed[1].detail
    );
    let (trusted, dropped) = core
        .trust_project_dropping(
            &key,
            &core.trust_reading(&key).unwrap(),
            &cineris_core::Approving::default(),
            &removed,
            crate::person_key(),
        )
        .unwrap();
    assert!(trusted.was_trusted);
    assert_eq!(dropped, 2);
    assert!(core.project_removed(&key).unwrap().is_empty());
    let stored = trust_store(&world)
        .project(&project_key(&world), Some(&crate::person().verifier()))
        .unwrap();
    let names: Vec<String> = stored
        .pinned_of(&TrustResourceKind::Hook)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["lint"], "the rest stays approved");
}

/// A trusted project's held gate (its approved gate changed, answered not
/// now) refuses every prompt; its trust taken away from outside
/// (`cineris permissions untrust` in another terminal), the reload's look
/// takes the project's hooks and their held gates off the session at once,
/// and says so once: the prompt goes through. Trust taken away is the
/// person's act, which no file of the project's can do, and an untrusted
/// project's hooks are nothing to its session (finding 5, and its bearing
/// on finding 4's held gates).
#[test]
fn a_projects_held_gates_leave_with_its_trust() {
    let world = World::new("hook_trust_untrusted_gates", [says("Done.")]);
    world.project_config(&gate("\"read\"", ""));
    let _ = state(&world);
    let core = world.core();
    let key = core.project(&world.workspace).unwrap();
    let hooks = core.project_hook_commands(&key).unwrap();
    trust_with(&core, &key, &hooks);
    world.project_config(&gate("\"read\"", "observe = true"));
    let core = world.core();
    world.run(async {
        let (front, asked) = open_answering(&world, &core, not_now()).await;
        assert_eq!(asked.len(), 1);
        let ended = front.turn("held").await;
        assert_eq!(ended.outcome, TurnOutcome::Denied, "{ended:?}");
        assert!(trust_store(&world).revoke(&project_key(&world)).unwrap());
        let reloaded = front
            .op(Op::ConfigReload(ConfigReloadParams {
                changed_only: true,
                ..ConfigReloadParams::default()
            }))
            .await;
        assert!(reloaded.is_ok(), "{reloaded:?}");
        let ended = front.turn("free").await;
        assert_eq!(ended.outcome, TurnOutcome::Completed, "{ended:?}");
        let said = front
            .notices()
            .into_iter()
            .filter(|notice| notice.contains("no longer trusted, so its hooks no longer run"))
            .count();
        assert_eq!(said, 1, "{:?}", front.notices());
        front.close().await;
    });
}

/// A trusted project's approved gate, in force, is held while the
/// project's entry stops counting (the third review of the signed
/// approvals, finding 2), as a session opened with that entry holds it:
/// its signature stripped by another program, the reload's look holds the
/// project's hooks back, the gate refusing what it gates without running,
/// said once with the way out; the person's signature again (`cineris
/// permissions trust`, here through the core) puts it back as it was.
/// Before the fix the look withdrew the project's hooks, and the call went
/// through ungated.
#[test]
fn sys_a_projects_approved_gate_holds_while_its_entry_does_not_count() {
    let read = || calls(&[("c1", "read", json!({"path": "a.txt"}))]);
    let world = World::new(
        "hook_trust_uncounted_approved",
        [
            read(),
            says("Done."),
            read(),
            says("Done."),
            read(),
            says("Done."),
        ],
    );
    world.put("a.txt", "the file\n");
    let report = world.dir.join("gate.json");
    let gate = crate::hook_commands::script(&world.dir.join("hooks"), "gate", Some(&report), "{}");
    world.user_config(&format!(
        "[[permissions.rules]]\neffect = \"exec\"\nmatch = '{}'\naction = \"allow\"\n",
        gate.display()
    ));
    world.project_config(&entry(
        "gate",
        "tool.before",
        &[gate.display().to_string()],
        "tools = [\"read\"]",
    ));
    let _ = state(&world);
    let core = world.core();
    let key = core.project(&world.workspace).unwrap();
    let hooks = core.project_hook_commands(&key).unwrap();
    trust_with(&core, &key, &hooks);
    let told = |front: &Front, words: &str| {
        front.drain();
        front
            .notices()
            .iter()
            .filter(|notice| notice.contains(words))
            .count()
    };
    world.run(async {
        let (front, asked) = open_answering(&world, &core, yes()).await;
        assert!(asked.is_empty(), "{asked:?}");
        front.turn("read it").await;
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "success", "{text}");
        assert!(report.exists(), "the gate ran");

        // Its signature stripped: held back, the gate failing unrun.
        assert!(trust_store(&world).strip_signatures().unwrap() > 0);
        assert!(reload(&front).await.is_ok(), "the reload answers");
        std::fs::remove_file(&report).unwrap();
        front.turn("read it").await;
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "denied", "{text}");
        assert!(text.contains("no longer counts"), "{text}");
        assert!(!report.exists(), "held back, the gate did not run");
        assert_eq!(told(&front, "entry in the trust store no longer counts"), 1);

        // Signed again by the person: as it was.
        trust_with(&core, &key, &hooks);
        assert!(reload(&front).await.is_ok(), "the reload answers");
        front.turn("read it").await;
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "success", "{text}");
        assert!(report.exists(), "the gate ran again");
        assert_eq!(told(&front, "trust counts again"), 1);
        front.close().await;
    });
}

/// 06-permissions-and-sandbox ("A session runs a project's hook only while
/// the project is trusted") and 08-configuration ("Lowered trust takes at
/// once everything trust gave … a hook"): a project's approved hook command
/// starts its program while the project is trusted; its trust taken away
/// from outside, seen by the reload's look, it is no longer the session's.
/// Before the fix it went on starting its program until the session closed
/// (the review of step 28, finding 5).
#[test]
fn sys_a_projects_hook_command_stops_with_its_trust() {
    let world = World::new("hook_trust_untrust", [says("Done.")]);
    let program = std::env::current_exe().expect("the test binary has a path");
    world.user_config(&format!(
        "[[permissions.rules]]\neffect = \"exec\"\nmatch = '{} *'\naction = \"allow\"\n",
        program.display()
    ));
    world.project_config(&entry(
        "lint",
        "tool.after",
        &this_binary("fail", &[]),
        "tools = [\"edit\"]",
    ));
    let _ = state(&world);
    let core = world.core();
    let key = core.project(&world.workspace).unwrap();
    let hooks = core.project_hook_commands(&key).unwrap();
    trust_with(&core, &key, &hooks);
    world.run(async {
        let (front, asked) = open_answering(&world, &core, yes()).await;
        assert!(asked.is_empty(), "{asked:?}");
        let before = core
            .run_hook_command(&front.session, "lint", for_edit(&["src/a.rs"]))
            .await;
        let Ok(HookOutcome::Failed(why)) = &before else {
            panic!("trusted, its program ran, and failed as its mode says: {before:?}");
        };
        assert!(!why.contains("never asks"), "{why}");
        assert!(trust_store(&world).revoke(&project_key(&world)).unwrap());
        let reloaded = front
            .op(Op::ConfigReload(ConfigReloadParams {
                changed_only: true,
                ..ConfigReloadParams::default()
            }))
            .await;
        assert!(reloaded.is_ok(), "{reloaded:?}");
        let after = core
            .run_hook_command(&front.session, "lint", for_edit(&["src/a.rs"]))
            .await;
        assert!(
            after.is_err(),
            "untrusted, its hook is no longer the session's: {after:?}"
        );
        front.close().await;
    });
}

/// A user's `tool.before` hook that takes `{path}` is handed a file the
/// engine asks about for what it is (here `.env`, which looks like it holds
/// secrets) only after the person's yes to the call's question, and before
/// the call runs (the review of step 28, finding 14, and the owner's
/// choice): while the question is open it has not run; after a yes it runs
/// with the file and the read runs; after a no it never runs; and after a
/// yes it can still refuse the call, which then reads nothing. A file asked
/// about for no such reason is handed to it before anything, as before.
/// Before the fix it ran with `.env` before the question was put.
#[test]
fn sys_a_users_hook_is_handed_a_secret_file_only_after_the_yes() {
    let read = |path: &str| calls(&[("c1", "read", json!({"path": path}))]);
    let world = World::new(
        "hook_trust_secret",
        [
            read(".env"),
            says("Done."),
            read(".env"),
            says("Done."),
            read(".env"),
            says("Done."),
            read("a.txt"),
            says("Done."),
        ],
    );
    world.put(".env", "KEY=1\n");
    world.put("a.txt", "plain\n");
    let program = std::env::current_exe().expect("the test binary has a path");
    let report = world.dir.join("report.json");
    let scanner =
        crate::hook_commands::script(&world.dir.join("hooks"), "scanner", Some(&report), "{}");
    let hook = |mode: &str| {
        let command = if mode == "report" {
            vec![scanner.display().to_string(), "{path}".to_owned()]
        } else {
            this_binary("fail", &["{path}"])
        };
        entry("scanner", "tool.before", &command, "tools = [\"read\"]")
    };
    let allow = format!(
        "[[permissions.rules]]\neffect = \"exec\"\nmatch = '{} *'\naction = \"allow\"\n",
        program.display()
    );
    // An observer that takes `{path}` too: it decides nothing, so it does
    // not run for a call whose file waits for the yes (the review of step
    // 28's fixes: no test held it back).
    let watched = world.dir.join("watched.json");
    let watcher =
        crate::hook_commands::script(&world.dir.join("hooks"), "watcher", Some(&watched), "{}");
    let watcher = entry(
        "watcher",
        "tool.before",
        &[watcher.display().to_string(), "{path}".to_owned()],
        "tools = [\"read\"]\nobserve = true",
    );
    world.user_config(&format!("{allow}{}{watcher}", hook("report")));
    let core = world.core();
    let seen_at_the_question = std::rc::Rc::new(std::cell::Cell::new(None));
    world.run(async {
        let front = crate::extensions_found::start(&world, &core).await;
        // A yes: not run while it is asked, run with the file after it.
        let seen = std::rc::Rc::clone(&seen_at_the_question);
        let at_the_question = report.clone();
        front.answering(crate::Answering::with(move |_| {
            seen.set(Some(at_the_question.exists()));
            cineris_protocol::methods::ApprovalChoice::AllowOnce
        }));
        front.turn("read the secret").await;
        assert_eq!(
            seen_at_the_question.get(),
            Some(false),
            "not before the answer"
        );
        let reported = std::fs::read_to_string(&report).expect("it ran after the yes");
        assert!(reported.contains(".env"), "{reported}");
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "success", "{text}");
        std::fs::remove_file(&report).unwrap();

        // A no: it never runs.
        front.answering(crate::Answering::deny_all());
        front.turn("read it again").await;
        assert!(!report.exists(), "a no runs it no more");
        let (_, outcome, _) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "denied");
        // An observer started for the first read, before its question, has
        // had both turns to write by now.
        front.close().await;
    });
    assert!(
        !watched.exists(),
        "an observer was handed the secret file: {:?}",
        std::fs::read_to_string(&watched)
    );

    // A yes, and the hook refuses after it: the call reads nothing.
    world.user_config(&format!("{allow}{}", hook("fail")));
    let core = world.core();
    world.run(async {
        let front = crate::extensions_found::start(&world, &core).await;
        front.answering(crate::Answering::allow_all());
        front.turn("read the secret").await;
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "denied", "{text}");
        assert!(text.contains("`scanner`"), "{text}");
        assert!(!text.contains("KEY=1"), "{text}");
        front.close().await;
    });

    // A file asked about for nothing: handed to it at once, unasked. (An
    // observer is let go when its session closes, so whether this one has
    // written by then is a race, and not asked here; the break that starts
    // it for the secret file shows that it writes when it runs.)
    world.user_config(&format!("{allow}{}", hook("report")));
    let core = world.core();
    world.run(async {
        let front = crate::extensions_found::start(&world, &core).await;
        front.turn("read the plain file").await;
        let reported = std::fs::read_to_string(&report).expect("it ran");
        assert!(reported.contains("a.txt"), "{reported}");
        front.close().await;
    });
}

/// A trust store that cannot be read says nothing of the project, and may
/// be read again (a newer build's file, its permissions, a read while
/// another process replaces it): a reload that cannot read it holds the
/// project's hooks back, its approved gate failing on what it gates, and
/// one that reads it again puts them back as they were; only a store read
/// that no longer trusts the project takes them away for the session (the
/// review of step 28's fixes: an unreadable store withdrew them, every
/// gate with them, for the rest of the session).
#[test]
fn sys_an_unreadable_trust_store_holds_a_projects_gates_until_it_is_read() {
    let read = || calls(&[("c1", "read", json!({"path": "a.txt"}))]);
    let world = World::new(
        "hook_trust_unread",
        [
            read(),
            says("Done."),
            read(),
            says("Done."),
            read(),
            says("Done."),
            read(),
            says("Done."),
        ],
    );
    world.put("a.txt", "the file\n");
    // A gate that lets the read go: it runs, writes its report and answers
    // no opinion. A project's hook never asks, so a rule allows its start.
    let report = world.dir.join("gate.json");
    let gate = crate::hook_commands::script(&world.dir.join("hooks"), "gate", Some(&report), "{}");
    world.user_config(&format!(
        "[[permissions.rules]]\neffect = \"exec\"\nmatch = '{}'\naction = \"allow\"\n",
        gate.display()
    ));
    world.project_config(&entry(
        "gate",
        "tool.before",
        &[gate.display().to_string()],
        "tools = [\"read\"]",
    ));
    let trust_file = state(&world).trust_file();
    let core = world.core();
    let key = core.project(&world.workspace).unwrap();
    let hooks = core.project_hook_commands(&key).unwrap();
    trust_with(&core, &key, &hooks);
    let told = |front: &Front, words: &str| {
        front.drain();
        front
            .notices()
            .iter()
            .filter(|notice| notice.contains(words))
            .count()
    };
    world.run(async {
        let (front, asked) = open_answering(&world, &core, yes()).await;
        assert!(asked.is_empty(), "{asked:?}");
        front.turn("read it").await;
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "success", "{text}");
        assert!(report.exists(), "the gate ran");

        // Unreadable: held back, the gate failing.
        let kept = std::fs::read_to_string(&trust_file).unwrap();
        std::fs::write(&trust_file, "version = 99\n").unwrap();
        assert!(reload(&front).await.is_ok(), "the reload answers");
        front.turn("read it").await;
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "denied", "{text}");
        assert!(text.contains("the trust store cannot be read"), "{text}");
        assert_eq!(told(&front, "The trust store cannot be read"), 1);

        // Read again, trusting it: as it was.
        std::fs::write(&trust_file, kept).unwrap();
        assert!(reload(&front).await.is_ok(), "the reload answers");
        std::fs::remove_file(&report).unwrap();
        front.turn("read it").await;
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "success", "{text}");
        assert!(report.exists(), "the gate ran again");
        assert_eq!(told(&front, "The trust store can be read again"), 1);

        // Read, and no longer trusting it: withdrawn.
        assert!(trust_store(&world).revoke(&project_key(&world)).unwrap());
        assert!(reload(&front).await.is_ok(), "the reload answers");
        std::fs::remove_file(&report).unwrap();
        front.turn("read it").await;
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "success", "{text}");
        assert!(!report.exists(), "withdrawn, the gate ran no more");
        front.close().await;
    });
}

/// A project's hook whose program is running when the project's trust is
/// taken away, or its entry stops counting (the third review of the signed
/// approvals, finding 2: its runs are ended as it is held back), is
/// stopped by the reload that sees it, its process with it,
/// though its own time is far off; the call it gated is refused, and the
/// turn goes on (the review of step 28's fixes: nothing tested that runs
/// already going stop). Its time is on the session's clock, which does not
/// move: only the withdrawal ends it, and at once, with no grace on that
/// clock between asking the program to stop and killing it (on Windows a
/// program may not answer the polite stop: under stress the run waited for
/// a 2 s grace that nothing moved the clock past).
#[test]
fn sys_a_projects_hook_run_going_on_stops_when_its_trust_is_taken_away() {
    for uncounted in [false, true] {
        run_going_on_stops(uncounted);
    }
}

/// [`sys_a_projects_hook_run_going_on_stops_when_its_trust_is_taken_away`],
/// the trust revoked, or (`uncounted`) its entry's signature stripped.
fn run_going_on_stops(uncounted: bool) {
    const STUCK: std::time::Duration = std::time::Duration::from_secs(50);
    let world = World::new(
        "hook_trust_run_stops",
        [
            calls(&[("c1", "read", json!({"path": "a.txt"}))]),
            says("Done."),
        ],
    );
    world.put("a.txt", "the file\n");
    let stuck = crate::hook_commands::Lingering::new(&world.dir.join("hooks"), "stuck");
    let program = std::env::current_exe().expect("the test binary has a path");
    world.user_config(&format!(
        "[[permissions.rules]]\neffect = \"exec\"\nmatch = '{} *'\naction = \"allow\"\n\
         [[permissions.rules]]\neffect = \"exec\"\nmatch = '{}'\naction = \"allow\"\n",
        program.display(),
        stuck.command[0]
    ));
    world.project_config(&entry(
        "stuck",
        "tool.before",
        &stuck.command,
        "tools = [\"read\"]\ntimeout = \"50s\"",
    ));
    let _ = state(&world);
    let core = world.core();
    let key = core.project(&world.workspace).unwrap();
    let hooks = core.project_hook_commands(&key).unwrap();
    trust_with(&core, &key, &hooks);
    world.run(async {
        let (front, asked) = open_answering(&world, &core, yes()).await;
        assert!(asked.is_empty(), "{asked:?}");
        let started = std::cell::Cell::new(None);
        let revoked = std::cell::Cell::new(false);
        let mut turn = std::pin::pin!(front.turn("read it"));
        let mut untrust = std::pin::pin!(async {
            // The loop's wait for it, and its run's own time: its program
            // has started.
            while world
                .timer
                .running()
                .iter()
                .filter(|wait| **wait == STUCK)
                .count()
                < 2
            {
                tokio::task::yield_now().await;
            }
            started.set(stuck.started());
            if uncounted {
                assert!(trust_store(&world).strip_signatures().unwrap() > 0);
            } else {
                assert!(trust_store(&world).revoke(&project_key(&world)).unwrap());
            }
            revoked.set(true);
            // The reload takes the project's hooks away as soon as it has
            // judged the trust, before it is done: the turn may end first.
            let reloaded = front
                .op(Op::ConfigReload(ConfigReloadParams {
                    changed_only: true,
                    ..ConfigReloadParams::default()
                }))
                .await;
            assert!(reloaded.is_ok(), "{reloaded:?}");
        });
        let mut untrusted = false;
        let ended = std::future::poll_fn(|context| {
            if !untrusted {
                untrusted = untrust.as_mut().poll(context).is_ready();
            }
            turn.as_mut().poll(context)
        })
        .await;
        assert!(revoked.get(), "the trust was taken away while it ran");
        if !untrusted {
            untrust.await;
        }
        assert_eq!(ended.outcome, TurnOutcome::Completed, "{ended:?}");
        let (_, outcome, text) = front.results().last().cloned().expect("the read");
        assert_eq!(outcome, "denied", "{text}");
        assert!(text.contains("`stuck`"), "{text}");
        front.close().await;
        crate::hook_commands::Lingering::assert_gone(
            started.get(),
            "the project's hook ran on after its trust was taken away",
        );
    });
}

/// A project's extension `probe`, in `folder`: a tool, `probe/echo`, and a
/// gate on `list` that lets it through, so that a `list` refused is its
/// gate held, failing, and not the gate run.
fn write_gated_extension(folder: &std::path::Path) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"probe\"\nversion = \"1\"\ndescription = \"A gate\"\nmain = \
         \"main.js\"\n[capabilities]\nhooks = [\"tool.before\"]\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("main.js"),
        "cineris.tool({ name: 'echo', description: 'Echoes.', input: { type: 'object' }, run: \
         (args) => ({ got: args }) });\ncineris.on('tool.before', { tools: ['list'] }, () => \
         undefined);\n",
    )
    .unwrap();
}

/// A turn whose model looks for the extension's tool and lists the
/// workspace, then ends.
fn looks() -> [cineris_testkit::Response; 2] {
    [
        calls(&[
            ("s1", "tool_search", json!({"query": "probe/"})),
            ("c1", "list", json!({"path": "."})),
        ]),
        says("Done."),
    ]
}

/// What the session's last turn of [`looks`] found: whether the
/// extension's tool was offered, and how its `list` ended, with what the
/// model was shown.
fn looked(front: &Front) -> (bool, String, String) {
    let results = front.results();
    let last = |tool: &str| {
        results
            .iter()
            .rev()
            .find(|(called, _, _)| called == tool)
            .map(|(_, outcome, text)| (outcome.to_string(), text.clone()))
            .unwrap_or_else(|| panic!("no call of `{tool}`: {results:?}"))
    };
    let (searched, found) = last("tool_search");
    let (outcome, text) = last("list");
    (
        searched == "success" && found.contains("probe/echo"),
        outcome,
        text,
    )
}

/// `cineris permissions trust`'s listing, and what it takes out (the third
/// review of the signed approvals, finding 1), on one project (folded by
/// the signed approvals' cost part, each step's assertions as they were):
///
/// 1. The command's core has no approvals open before the password, so a
///    listing read with its key lists nothing, and a gone extension stayed
///    pinned, holding its gates, with no way out. Read as the store names
///    it, with no key, the gone extension is listed, as named by the trust
///    store, with its kind, name and hash, and never as approved. (Was
///    `a_core_with_no_key_lists_what_the_store_names_and_is_removed`.)
/// 2. All the way: what a core with no key lists as removed, given to
///    `trust_project_dropping` with the person's key, is taken out of the
///    entry in the one signed change, and the entry still counts; a listing
///    whose hash the entry no longer names (approved again at another hash
///    after it was shown) takes out nothing, and the pin at its new hash
///    stays. Step 1's project, trusted and the gone extension approved as
///    that test of its own had them. (Was
///    `what_a_core_with_no_key_lists_as_removed_is_taken_out_only_as_listed`.)
#[test]
fn a_core_with_no_key_lists_what_the_store_names_and_takes_out_only_that() {
    // 1. Listed as the store names it.
    let world = World::new("hook_trust_removed_as_named", []);
    let core = world.core();
    let key = core.project(&world.workspace).unwrap();
    trust_with(&core, &key, &[]);
    let gone = Definition::of(TrustResourceKind::Extension, "tracker", ["gone"]);
    crate::person().approve(
        &trust_store(&world),
        &project_key(&world),
        std::slice::from_ref(&gone),
        false,
    );
    assert_eq!(core.project_removed(&key).unwrap().len(), 1);
    let fresh = world.closed_core();
    assert!(!fresh.approvals_open());
    assert!(
        fresh.project_removed(&key).unwrap().is_empty(),
        "judged with no key, an entry that does not count lists nothing"
    );
    let removed = fresh.project_removed_as_named(&key).unwrap();
    assert_eq!(
        removed.len(),
        1,
        "the command's core lists the gone extension, so its y/N for removals shows"
    );
    assert_eq!(removed[0].kind, TrustResourceKind::Extension);
    assert_eq!(removed[0].name, "tracker");
    let detail = &removed[0].detail;
    assert!(detail.contains("named by the trust store"), "{detail}");
    assert!(detail.contains(&gone.hash.to_string()), "{detail}");
    assert!(!detail.contains("approved"), "{detail}");

    // 2. Taken out only as listed: the project trusted, and `gone`
    // approved, by step 1.
    let store = trust_store(&world);
    let approve = |definition: &Definition| {
        crate::person().approve(
            &store,
            &project_key(&world),
            std::slice::from_ref(definition),
            false,
        );
    };
    let stored = || {
        store
            .project(&project_key(&world), Some(&crate::person().verifier()))
            .unwrap()
    };

    let fresh = world.closed_core();
    let removed = fresh.project_removed_as_named(&key).unwrap();
    assert_eq!(removed.len(), 1);
    let (trusted, dropped) = fresh
        .trust_project_dropping(
            &key,
            &fresh.trust_reading(&key).unwrap(),
            &cineris_core::Approving::default(),
            &removed,
            crate::person_key(),
        )
        .unwrap();
    assert!(trusted.was_trusted);
    assert_eq!(dropped, 1);
    let now = stored();
    assert!(now.is_trusted(), "the entry still counts");
    assert!(now.held(&TrustResourceKind::Extension).is_empty());

    // Shown at one hash, approved again at another before the yes.
    approve(&gone);
    let fresh = world.closed_core();
    let stale = fresh.project_removed_as_named(&key).unwrap();
    assert_eq!(stale.len(), 1);
    let moved = Definition::of(TrustResourceKind::Extension, "tracker", ["moved"]);
    approve(&moved);
    let (_, dropped) = fresh
        .trust_project_dropping(
            &key,
            &fresh.trust_reading(&key).unwrap(),
            &cineris_core::Approving::default(),
            &stale,
            crate::person_key(),
        )
        .unwrap();
    assert_eq!(dropped, 0, "what was not shown is not taken out");
    let now = stored();
    assert!(now.is_trusted());
    assert_eq!(
        now.pinned_of(&TrustResourceKind::Extension),
        [("tracker".to_owned(), moved.hash)]
    );

    // An entry that does not count: the trust replaces it whole, and what
    // it named and was listed as removed goes in that same signed change,
    // not carried forward as held.
    approve(&gone);
    store.strip_signatures().unwrap();
    let fresh = world.closed_core();
    let removed = fresh.project_removed_as_named(&key).unwrap();
    assert_eq!(removed.len(), 1);
    let (trusted, dropped) = fresh
        .trust_project_dropping(
            &key,
            &fresh.trust_reading(&key).unwrap(),
            &cineris_core::Approving::default(),
            &removed,
            crate::person_key(),
        )
        .unwrap();
    assert!(!trusted.was_trusted);
    assert_eq!(dropped, 1);
    let now = stored();
    assert!(now.is_trusted(), "the entry counts again");
    assert!(
        now.held(&TrustResourceKind::Extension).is_empty(),
        "{now:?}"
    );
}

/// A project's entry that stops counting mid-session holds the gates it
/// names, and one deleted whole is a trust taken away (folded by the signed
/// approvals' cost part, each step's assertions as they were; each step's
/// cases, a world each before, are now one session's in turn, the person
/// signing again between two, and what a case is told counted from where
/// the case began):
///
/// 1. Trust that stops counting holds what its entry names (the third
///    review of the signed approvals, finding 2; 12-extensions: what the
///    pins hold restricts while they do not count): the project's entry
///    left in the store but unsigned, or signed again by another key than
///    the session's, is seen by the reload's look, judged with the
///    session's key as the open was, and the gate its changed hook held
///    goes on refusing, as a session opened with that entry holds it, said
///    once with the way out: another program that can write the store
///    lifts nothing. Before the fix the look took the project's hooks and
///    their held gates off the session, as a trust revoked does. The entry
///    deleted whole is a trust taken away, and its gates lapse with it: the
///    residual the docs name. (Was
///    `a_projects_held_gates_hold_when_its_trust_stops_counting`.)
/// 2. A trusted project's extension, approved and loaded with a gate, while
///    its project's entry stops counting mid-session (the signed approvals'
///    part on a project's extensions, which the third review's finding 2
///    left open): its signature stripped, or the entry signed again by
///    another key with the same pins, the next turn's re-check holds the
///    extension's gate, failing, as a session opened with that entry holds
///    it: the extension is withdrawn, the `list` it gates is refused, its
///    gate not run, and the session is told once why it is not loaded.
///    Before the fix the re-check forgot it as a trust taken away, and the
///    `list` went through. The person's signature again loads it, its gate
///    running. With the registration cache emptied meanwhile, the gate held
///    is the one the session saw it register, on `list` alone, and not both
///    gates on every prompt and call: the extension is not forgotten as one
///    whose trust was taken away. The entry deleted whole is a trust taken
///    away: the extension leaves and its gate with it, the residual the
///    docs name. The cases in two sessions of one core: a session is told a
///    thing once, and the cache emptied is unsigned too. (Was
///    `a_projects_extension_holds_its_gates_when_its_trust_stops_counting`.)
#[test]
fn a_projects_trust_that_stops_counting_mid_session_holds_its_gates() {
    // 1. The changed hook's held gate.
    {
        let world = World::new("hook_trust_uncounted_gates", [says("Done.")]);
        world.project_config(&gate("\"read\"", ""));
        let _ = state(&world);
        let core = world.core();
        let key = core.project(&world.workspace).unwrap();
        let hooks = core.project_hook_commands(&key).unwrap();
        trust_with(&core, &key, &hooks);
        world.project_config(&gate("\"read\"", "observe = true"));
        let opened = world.core();
        world.run(async {
            let (front, asked) = open_answering(&world, &opened, not_now()).await;
            assert_eq!(asked.len(), 1);
            let ended = front.turn("held").await;
            assert_eq!(ended.outcome, TurnOutcome::Denied, "{ended:?}");
            let count = |words: &str| {
                front.drain();
                front
                    .notices()
                    .into_iter()
                    .filter(|notice| notice.contains(words))
                    .count()
            };
            let held = "entry in the trust store no longer counts";
            let way_out = "until you sign its trust again: `cineris permissions trust`";
            for (case, stop) in [
                ("unsigned", 0),
                ("signed by another key", 1),
                ("deleted whole", 2),
            ] {
                let (held_before, way_out_before) = (count(held), count(way_out));
                let store = trust_store(&world);
                match stop {
                    0 => assert!(store.strip_signatures().unwrap() > 0, "{case}"),
                    1 => {
                        crate::model_key().trust(
                            &store,
                            &project_key(&world),
                            "~/work/app",
                            &[],
                            false,
                        );
                    }
                    _ => assert!(store.revoke(&project_key(&world)).unwrap(), "{case}"),
                }
                assert_eq!(
                    store
                        .project(&project_key(&world), Some(&crate::person().verifier()))
                        .unwrap()
                        .has_entry(),
                    stop < 2,
                    "{case}: whether the entry is still there"
                );
                let reloaded = reload(&front).await;
                assert!(reloaded.is_ok(), "{case}: {reloaded:?}");
                if stop < 2 {
                    let ended = front.turn("still held").await;
                    assert_eq!(ended.outcome, TurnOutcome::Denied, "{case}: {ended:?}");
                    let said = count(held) - held_before;
                    assert_eq!(said, 1, "{case}: {:?}", front.notices());
                    assert_eq!(
                        count(way_out) - way_out_before,
                        1,
                        "{case}: the way out is said"
                    );
                    assert_eq!(count("are lifted"), 0, "{case}: {:?}", front.notices());
                    // Signed again by the person, for the next case.
                    trust_with(&core, &key, &hooks);
                    assert!(reload(&front).await.is_ok(), "{case}: the reload answers");
                } else {
                    let ended = front.turn("free").await;
                    assert_eq!(ended.outcome, TurnOutcome::Completed, "{case}: {ended:?}");
                    let said = count("no longer trusted, so its hooks no longer run");
                    assert_eq!(said, 1, "{case}: {:?}", front.notices());
                }
            }
            front.close().await;
        });
    }

    // 2. The project's extension.
    {
        let turns: Vec<_> = (0..9).flat_map(|_| looks()).collect();
        let world = World::new("hook_trust_extension_uncounted", turns);
        let folder = crate::extensions_found::projects(&world);
        write_gated_extension(&folder);
        crate::extensions_found::cache(&world, &folder);
        let pinned = [crate::extensions_found::definition(&folder)];
        crate::extensions_found::trust(&world, &pinned);
        let core = world.core();
        let sessions: [&[(&str, u8, bool)]; 2] = [
            &[("unsigned", 0, false), ("signed by another key", 1, false)],
            &[
                ("unsigned, the cache emptied", 0, true),
                ("deleted whole", 2, false),
            ],
        ];
        for session in sessions {
            world.run(async {
                let (front, asked) = open_answering(&world, &core, not_now()).await;
                assert!(asked.is_empty(), "{session:?}: {asked:?}");
                front.turn("look").await;
                let (offered, outcome, text) = looked(&front);
                assert!(offered, "{session:?}: the approved extension is loaded");
                assert_eq!(outcome, "success", "{session:?}: its gate runs: {text}");
                let told = || {
                    front.drain();
                    front
                        .notices()
                        .into_iter()
                        .filter(|notice| {
                            notice.contains("extension `probe`")
                                && notice
                                    .contains("is not loaded: this project's trust does not count")
                        })
                        .count()
                };
                for &(case, stop, emptied) in session {
                    let told_before = told();
                    if emptied {
                        std::fs::remove_file(state(&world).registration_cache_file()).unwrap();
                    }

                    let store = trust_store(&world);
                    match stop {
                        0 => assert!(store.strip_signatures().unwrap() > 0, "{case}"),
                        1 => {
                            crate::model_key().trust(
                                &store,
                                &project_key(&world),
                                "~/work/app",
                                &pinned,
                                false,
                            );
                        }
                        _ => assert!(store.revoke(&project_key(&world)).unwrap(), "{case}"),
                    }
                    assert_eq!(
                        store
                            .project(&project_key(&world), Some(&crate::person().verifier()))
                            .unwrap()
                            .has_entry(),
                        stop < 2,
                        "{case}: whether the entry is still there"
                    );
                    assert!(reload(&front).await.is_ok(), "{case}: the reload answers");
                    let ended = front.turn("look again").await;
                    assert_eq!(
                        ended.outcome,
                        TurnOutcome::Completed,
                        "{case}: the prompt itself refused: {ended:?}"
                    );
                    let (offered, outcome, text) = looked(&front);
                    assert!(!offered, "{case}: the extension stays loaded");
                    if stop < 2 {
                        assert_eq!(outcome, "denied", "{case}: its gate was lifted: {text}");
                        assert!(
                            text.contains("does not count in this session"),
                            "{case}: {text}"
                        );
                        let said = told() - told_before;
                        assert_eq!(said, 1, "{case}: {:?}", front.notices());

                        // Signed again by the person: loaded, its gate running.
                        crate::extensions_found::trust(&world, &pinned);
                        assert!(reload(&front).await.is_ok(), "{case}: the reload answers");
                        front.turn("look once more").await;
                        let (offered, outcome, text) = looked(&front);
                        assert!(offered, "{case}: the person's signature loads it again");
                        assert_eq!(outcome, "success", "{case}: {text}");
                    } else {
                        assert_eq!(outcome, "success", "{case}: the residual: {text}");
                    }
                }
                front.close().await;
            });
        }
    }
}
