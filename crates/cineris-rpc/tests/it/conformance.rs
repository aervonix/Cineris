//! The conformance test: every scenario of `cineris_testkit::conformance`
//! in process and over the wire, and what the client was sent compared
//! (`docs/architecture/11-rpc-protocol.md`, "One contract, two carriers").
//! The real binary's `serve --stdio` runs the same list in `cineris-cli`'s
//! system tests.
//!
//! Each carrier runs every scenario on one core, each scenario in a
//! workspace of its own (`work/sNN`), so that what the core knows of a
//! project never carries from one scenario to the next, and the scenarios
//! cost one core a carrier, not one each. A scenario with an MCP server
//! starts a process (this binary, in the test kit's server role), which a
//! test of the integration tier may not: those run in a system test of
//! their own, on both carriers, compared the same way.
//!
//! **A yes is signed** (the signed approvals step): each core has its
//! approvals open with the person's key, as after they typed their
//! password, and a yes to a trust question is signed with that key, as
//! the person's front end signs it.

use cineris_testkit::conformance::{self, Carrier, Transcript};

use crate::{InProcess, Wire, World};

/// Runs every scenario that starts a process (`with_mcp`) or none, on one
/// world, through the carrier `connect` makes.
fn transcripts(
    test: &str,
    with_mcp: bool,
    connect: impl FnOnce(&World, &crate::CoreThread) -> Box<dyn Carrier>,
) -> Vec<(&'static str, Transcript)> {
    let world = World::new(test);
    let core = world.core();
    core.core
        .open_approvals(&crate::person_key())
        .expect("the approvals open");
    // The person set up, for the pin of a scenario's MCP server, which is
    // signed and checked against their key file first; and the user's own
    // file approved as it is, since with the approvals open where a
    // provider's key is sent waits for their yes (the review of the signed
    // approvals' third pull request, finding 1), and a question about it
    // would wait for an answer no scenario gives.
    let key = crate::set_up_person(&world, &core);
    crate::approve_user_file(&world, &core);
    let key = with_mcp.then_some(key);
    let mut carrier = connect(&world, &core);
    let root = world.root.to_str().unwrap().to_owned();
    let server = world.server.base_url();
    let known = [(root.as_str(), "<root>"), (server.as_str(), "<server>")];
    // A fresh list: a gate a scenario opens is opened for good.
    let mut out = Vec::new();
    for (number, scenario) in conformance::scenarios().into_iter().enumerate() {
        if scenario.mcp.is_some() != with_mcp {
            continue;
        }
        let workspace = world.root.join("work").join(format!("s{number:02}"));
        std::fs::create_dir_all(&workspace).unwrap();
        for (path, text) in &scenario.files {
            let path = workspace.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        if scenario.name == conformance::PLANTED {
            plant(&world, &workspace);
        }
        for reply in scenario.model.clone() {
            world.server.push(reply);
        }
        // The scenario's MCP server: in the user's configuration, its entry
        // pinned and its tools not, for this scenario alone.
        let config = world.dirs().user_config.unwrap();
        let put_back = scenario.mcp.as_ref().map(|server| {
            let put_back = server.written(&config);
            core.core
                .mcp_pin_entry(
                    &workspace,
                    server.name,
                    key.as_ref()
                        .expect("the person, for a scenario with a server"),
                )
                .expect("the server's entry is pinned");
            put_back
        });
        let workspace = workspace.to_str().unwrap().to_owned();
        let transcript =
            conformance::run(&scenario, carrier.as_mut(), &workspace, &known, Some(&sign));
        drop(put_back);
        out.push((scenario.name, transcript));
    }
    drop(carrier);
    drop(core);
    out
}

/// Writes the entry another program wrote for the project at `workspace`
/// into the world's trust store, before its scenario starts
/// ([`conformance::PLANTED`]): unsigned, beside whatever the scenarios
/// before it had the core write.
fn plant(world: &World, workspace: &std::path::Path) {
    let key = cineris_base::PathResolver::new(workspace, cineris_base::PathOptions::new())
        .unwrap()
        .root()
        .project_key();
    let state = cineris_config::StateDir::from_dirs(&world.dirs()).unwrap();
    std::fs::create_dir_all(state.root()).unwrap();
    let file = state.trust_file();
    let mut text = std::fs::read_to_string(&file).unwrap_or_else(|_| "version = 3\n".to_owned());
    text.push_str(&conformance::planted_entry(
        key.as_str(),
        workspace.to_str().unwrap(),
    ));
    std::fs::write(&file, text).unwrap();
}

/// What the scenario of a project whose entry another program wrote
/// shows of its own, on one carrier's transcript
/// ([`conformance::PLANTED`]): the trust question's proposal carries the
/// planted pin as held, not as a pin it signs, and its summary says so;
/// and the yes, signed over the statement rebuilt from that proposal, is
/// what the store kept and checks, so the session is `trusted`, not
/// trusted for the run alone.
fn the_planted_scenario_signs_the_held_list(transcript: &Transcript) {
    let entries = &transcript.0;
    let asked = entries
        .iter()
        .find(|entry| entry["request"] == "trust/request")
        .unwrap_or_else(|| panic!("no trust question: {entries:#?}"));
    let proposal = &asked["params"]["proposal"];
    let named =
        |list: &str| {
            proposal[list].as_array().into_iter().flatten().any(|pin| {
                pin["kind"] == "extension" && pin["name"] == conformance::PLANTED_EXTENSION
            })
        };
    assert!(named("held"), "not held: {proposal:#}");
    assert!(!named("pins"), "signed as a pin: {proposal:#}");
    assert!(
        asked["params"]["summary"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|line| line.as_str())
            .any(|line| line.contains(conformance::PLANTED_EXTENSION) && line.contains("held")),
        "the summary does not say it is held: {asked:#}"
    );
    let opened = entries
        .iter()
        .find(|entry| entry["method"] == "session/new")
        .unwrap_or_else(|| panic!("no session: {entries:#?}"));
    assert_eq!(
        opened["result"]["session"]["trust"], "trusted",
        "the signed yes was not kept: {opened:#}"
    );
}

/// Signs `proposal` as the person's front end signs a yes: with the key the
/// core's approvals are open with, over the statement rebuilt from it.
fn sign(proposal: &cineris_protocol::methods::ApprovalProposal) -> String {
    let statement = cineris_core::signed::statement_of(proposal).expect("the proposal reads");
    crate::person_key().sign(&statement).to_string()
}

/// Says where two transcripts first differ.
pub fn compare(name: &str, first: &Transcript, second: &Transcript) {
    for (at, (one, other)) in first.0.iter().zip(&second.0).enumerate() {
        assert_eq!(
            one, other,
            "{name}: entry {at} differs between the carriers"
        );
    }
    assert_eq!(
        first.0.len(),
        second.0.len(),
        "{name}: one carrier has more entries: {:#?}",
        if first.0.len() > second.0.len() {
            &first.0[second.0.len()..]
        } else {
            &second.0[first.0.len()..]
        }
    );
}

/// What the `release` example's scenario ("a project's commands and
/// extensions") shows of its own, on one carrier's transcript, so that a
/// change that broke every carrier alike would not pass for agreement: the
/// trust question lists the project's extension `changelog`, the command
/// file's body is the prompt sent, with its arguments put in, `commands/list`
/// has both of the project's commands, and `extensions/status` says the
/// extension is `ready` (the review of step 28's close, L4).
fn the_release_scenario_says_what_the_example_does(transcript: &Transcript) {
    let entries = &transcript.0;
    let asked = entries
        .iter()
        .find(|entry| entry["request"] == "trust/request")
        .unwrap_or_else(|| panic!("no trust question: {entries:#?}"));
    assert!(
        asked["params"]["resources"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|resource| resource["kind"] == "extension" && resource["name"] == "changelog"),
        "{asked:#}"
    );
    let sent = entries
        .iter()
        .filter_map(|entry| {
            let item = &entry["event"]["item"];
            (item["command"]["name"] == "release-notes").then(|| item.to_string())
        })
        .next()
        .unwrap_or_else(|| panic!("no prompt of the command: {entries:#?}"));
    assert!(
        sent.contains(
            "Write the release notes for version 0.2.0 of this project, for the people who use it."
        ) && !sent.contains("{{")
            && !sent.contains("description:"),
        "{sent}"
    );
    let result_of = |method: &str| {
        entries
            .iter()
            .find(|entry| entry["method"] == method)
            .map(|entry| entry["result"].clone())
            .unwrap_or_else(|| panic!("no result of `{method}`: {entries:#?}"))
    };
    let listed = result_of("commands/list");
    let mut names: Vec<&str> = listed["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|command| command["name"].as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["changelog:draft", "release-notes"], "{listed:#}");
    let status = result_of("extensions/status");
    assert!(
        status["extensions"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|extension| extension["name"] == "changelog" && extension["state"] == "ready"),
        "{status:#}"
    );
}

/// Every scenario gives the same transcript in process and over the wire.
#[test]
fn every_scenario_is_the_same_in_process_and_over_the_wire() {
    // Folders of one length: a path's length shows in a token estimate.
    let in_process = transcripts("carrier-a", false, |_, core| {
        Box::new(InProcess::connect(core))
    });
    let over_the_wire = transcripts("carrier-b", false, |world, core| {
        Box::new(Wire::connect(core, world.serve_options()).lines)
    });
    let without = conformance::scenarios()
        .iter()
        .filter(|scenario| scenario.mcp.is_none())
        .count();
    assert_eq!(in_process.len(), without);
    for ((name, first), (_, second)) in in_process.iter().zip(&over_the_wire) {
        assert!(!first.0.is_empty(), "{name}: nothing was kept");
        compare(name, first, second);
    }
    let (_, release) = in_process
        .iter()
        .find(|(name, _)| *name == "a project's commands and extensions")
        .expect("the release example's scenario");
    the_release_scenario_says_what_the_example_does(release);
    let (_, planted) = in_process
        .iter()
        .find(|(name, _)| *name == conformance::PLANTED)
        .expect("the planted entry's scenario");
    the_planted_scenario_signs_the_held_list(planted);
}

/// Every scenario with an MCP server gives the same transcript in process
/// and over the wire: the server is this binary, started by the core.
#[test]
fn sys_every_mcp_scenario_is_the_same_in_process_and_over_the_wire() {
    let in_process = transcripts("carrier-c", true, |_, core| {
        Box::new(InProcess::connect(core))
    });
    let over_the_wire = transcripts("carrier-d", true, |world, core| {
        Box::new(Wire::connect(core, world.serve_options()).lines)
    });
    assert!(!in_process.is_empty());
    for ((name, first), (_, second)) in in_process.iter().zip(&over_the_wire) {
        compare(name, first, second);
    }
    let (_, held) = in_process
        .iter()
        .find(|(name, _)| *name == conformance::HELD_TOOL)
        .expect("the held tool's scenario");
    conformance::the_held_tool_scenario_says_what_it_does(held);
}
