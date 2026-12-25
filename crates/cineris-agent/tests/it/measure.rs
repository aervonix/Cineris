//! Measurements, run by hand in a release build
//! (`docs/performance-budgets.md`, "Latency the harness adds"):
//!
//! ```text
//! cargo nextest run -p cineris-agent --cargo-profile release --run-ignored only \
//!     -E 'test(/^measure::/)' --no-capture
//! ```

use std::time::{Duration, Instant};

use cineris_agent::MemorySessionStore;
use cineris_protocol::item::{AssistantMessageItem, ToolOutcome, ToolResultItem, UserMessageItem};
use cineris_protocol::message::{Origin, ReasoningPart, TextPart, ToolCallPart};
use cineris_protocol::{
    CallId, Item, ItemId, ModelId, Part, ProviderId, RawJson, StopReason, TurnId,
};
use serde_json::json;

use crate::{Setup, World, calls, says};

/// A history of about 200,000 tokens: 1,000 rounds of a prompt, a
/// response with reasoning, text and a call, each with its provider's own
/// blocks, and a result.
fn long_history() -> Vec<Item> {
    let mut items = Vec::new();
    let mut id = 0u32;
    let mut next = || {
        id += 1;
        ItemId::new(format!("i_{id}"))
    };
    let origin = Origin {
        protocol: cineris_testkit::fixtures::PROTOCOL.to_owned(),
        provider: ProviderId::new(cineris_testkit::fixtures::PROVIDER),
        model: ModelId::new(cineris_testkit::fixtures::MODEL),
        account_scope: None,
    };
    for round in 0..1_000 {
        items.push(Item::UserMessage(UserMessageItem {
            id: next(),
            parts: vec![Part::text(format!(
                "Look at module {round} and say what it does."
            ))],
            delivery: None,
            command: None,
            created_at: Some("2026-11-14T09:00:00Z".into()),
        }));
        let call = CallId::new(format!("c{round}"));
        let text = "x".repeat(200);
        items.push(Item::AssistantMessage(AssistantMessageItem {
            id: next(),
            parts: vec![
                Part::Reasoning(ReasoningPart::new(
                    "Thinking about it.".to_owned(),
                    Some(RawJson::new(format!(
                        r#"{{"type":"thinking","thinking":"","signature":"{}"}}"#,
                        "s".repeat(120)
                    ))),
                )),
                Part::Text(TextPart {
                    text: text.clone(),
                    raw: Some(RawJson::new(format!(
                        r#"{{"type":"text","text":"{text}"}}"#
                    ))),
                }),
                Part::ToolCall(ToolCallPart {
                    id: call.clone(),
                    name: "read".to_owned(),
                    arguments: json!({"path": format!("src/module_{round}.rs")}),
                    raw: None,
                }),
            ],
            stop_reason: Some(StopReason::ToolCalls),
            raw_stop: None,
            stop_detail: None,
            truncated: false,
            origin: Some(origin.clone()),
            usage: None,
            error: None,
            created_at: None,
        }));
        items.push(Item::ToolResult(ToolResultItem {
            id: next(),
            call_id: call,
            tool: "read".to_owned(),
            outcome: ToolOutcome::Success,
            content: vec![Part::text("fn line() {}\n".repeat(30))],
            payload: None,
            artifacts: Vec::new(),
            duration_ms: None,
            created_at: None,
            replaced: None,
        }));
    }
    items
}

#[test]
#[ignore = "a measurement, run by hand in a release build"]
fn perf_prompt_to_request_with_a_long_history() {
    let world = World::new("perf_prompt", []);
    let mut setup = Setup::new(&world);
    setup.memory = MemorySessionStore::with_items(&TurnId::new("t_1"), long_history());
    let rig = setup.start(&world);
    // Room for the whole history: nothing is compacted.
    rig.window(10_000_000);
    let mut times: Vec<Duration> = Vec::new();
    for turn in 0..16 {
        world.provider.push(says("Fine."));
        let start = Instant::now();
        world.run(async {
            rig.prompt(&format!("Prompt {turn}."));
            // The response is taken when the request reaches the provider.
            // (`requests()` copies every request so far: not here.)
            while world.provider.remaining() > 0 {
                tokio::task::yield_now().await;
            }
        });
        let taken = start.elapsed();
        world.run(async {
            rig.events.turns(turn + 1).await;
        });
        // The first turn also builds the epoch's prompt.
        if turn > 0 {
            times.push(taken);
        }
    }
    let request = world.provider.requests().pop().unwrap();
    let bytes: usize = request
        .messages
        .iter()
        .map(|message| serde_json::to_string(message).unwrap().len())
        .sum();
    times.sort();
    cineris_testkit::numbers::report(
        "agent.prompt_to_request.median",
        times[times.len() / 2].as_secs_f64() * 1e3,
        "ms",
    );
    cineris_testkit::numbers::report(
        "agent.prompt_to_request.slowest",
        times[times.len() - 1].as_secs_f64() * 1e3,
        "ms",
    );
    println!(
        "prompt → request with {} messages ({} KB of messages): median {:?}, slowest {:?}",
        request.messages.len(),
        bytes / 1024,
        times[times.len() / 2],
        times[times.len() - 1]
    );
}

/// What the loop adds to a turn that changed files when no check runs:
/// from entering `Verifying` to entering `Finishing`, with a verifier that
/// skips at once (step 19; `docs/performance-budgets.md`).
#[test]
#[ignore = "a measurement, run by hand in a release build"]
fn perf_the_verification_stage_when_no_check_runs() {
    let world = World::new("measure_verify_stage", []);
    let rig = Setup::new(&world).start(&world);
    let turns = 400;
    for turn in 0..turns {
        world
            .provider
            .push(calls(&[("c1", "write", serde_json::json!({"path": "a"}))]));
        world.provider.push(says("Done."));
        world.run(async {
            rig.prompt(&format!("Change it, {turn}."));
            rig.events.turns(turn + 1).await;
        });
    }
    let stamps = rig.seen.stamps();
    let mut times: Vec<Duration> = stamps
        .windows(2)
        .filter(|pair| {
            pair[0].0 == cineris_agent::TurnState::Verifying
                && pair[1].0 == cineris_agent::TurnState::Finishing
        })
        .map(|pair| pair[1].1.duration_since(pair[0].1))
        .collect();
    assert_eq!(times.len(), turns);
    times.sort();
    let median = times[times.len() / 2];
    cineris_testkit::numbers::report(
        "verify.stage_with_no_check",
        median.as_secs_f64() * 1e6,
        "us",
    );
    println!(
        "Verifying → Finishing, no check: median {median:?}, slowest {:?}",
        times[times.len() - 1]
    );
}
