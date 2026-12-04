//! What a dialog does with each key, in its grace and after it. How the
//! application then acts on that is tested in `app::tests`.

use std::time::Instant;

use cineris_protocol::jsonrpc::RequestId;
use cineris_protocol::methods::{
    ApprovalChoice, ApprovalDetail, ApprovalRequest, CommandDetail, ServerResponse,
};
use cineris_protocol::{CallId, SessionId, TurnId};
use cineris_term::ColorDepth;

use super::*;
use crate::glyphs::Glyphs;
use crate::keys::parse;
use crate::theme::Theme;

fn dialog() -> Dialog {
    let request = ApprovalRequest {
        session_id: SessionId::from("s_1"),
        turn_id: TurnId::from("t_1"),
        call_id: CallId::from("c_1"),
        tool: "shell".to_owned(),
        summary: "Run make".to_owned(),
        detail: ApprovalDetail::Command(CommandDetail {
            command: "make".to_owned(),
            cwd: "/work/app".to_owned(),
            outside_sandbox: false,
        }),
        choices: vec![ApprovalChoice::AllowOnce, ApprovalChoice::Deny],
        reasons: Vec::new(),
        adds: Vec::new(),
        hooks: Vec::new(),
        replaced: None,
        proposal: None,
        signs: Vec::new(),
    };
    Dialog::approval(RequestId::Number(1), request, false)
}

fn key(dialog: &mut Dialog, binding: &str, at: Instant) -> Keyed {
    dialog.key(
        parse(binding).expect("a key"),
        at,
        false,
        false,
        &KeyMap::defaults(),
    )
}

#[test]
fn in_its_grace_typing_passes_and_its_own_other_keys_do_nothing() {
    let now = Instant::now();
    let mut dialog = dialog();
    dialog.drawn(now);
    assert_eq!(key(&mut dialog, "y", now), Keyed::Pass);
    assert_eq!(key(&mut dialog, "esc", now), Keyed::Nothing);
    assert_eq!(key(&mut dialog, "backspace", now), Keyed::Pass);
    assert_eq!(
        key(&mut dialog, "ctrl+c", now),
        Keyed::Global(Action::Interrupt)
    );
}

#[test]
fn ctrl_t_opens_the_rounds_box_from_a_dialog_whenever_it_comes() {
    let now = Instant::now();
    let mut dialog = dialog();
    dialog.drawn(now);
    let look = Look::new(Theme::new(ColorDepth::Mono, None), &Glyphs::UNICODE);
    let _ = dialog.view(&KeyMap::defaults(), 20, 80, &look, now + GRACE);
    for at in [now, now + GRACE] {
        assert_eq!(
            key(&mut dialog, "ctrl+t", at),
            Keyed::Global(Action::ToggleRound)
        );
    }
    assert_eq!(
        key(&mut dialog, "n", now + GRACE),
        Keyed::Answer(ServerResponse::Approval(
            cineris_protocol::methods::ApprovalResponse {
                choice: ApprovalChoice::Deny,
                note: None,
                signature: None,
            }
        ))
    );
}

/// A held MCP tool's definition with `properties` in its schema.
fn held_tool(properties: usize) -> ApprovalDetail {
    let properties: serde_json::Map<String, serde_json::Value> = (0..properties)
        .map(|n| (format!("p{n}"), serde_json::json!({"type": "string"})))
        .collect();
    ApprovalDetail::ToolDefinition(Box::new(cineris_protocol::methods::ToolDefinitionDetail {
        tool: "docs/find".to_owned(),
        definition: serde_json::json!({"name": "find", "inputSchema": {"properties": properties}}),
        hash: "ab12cd34".to_owned(),
        held: cineris_protocol::methods::ToolHold::New,
        arguments: serde_json::json!({}),
        pins: Vec::new(),
        proposal: None,
        summary: Vec::new(),
    }))
}

/// A held MCP tool's yes approves the definition shown: it is offered only
/// once every row of it was seen, in the dialog or in the viewer (step 30).
#[test]
fn a_held_tools_yes_waits_for_its_definition_seen_whole() {
    let request = ApprovalRequest {
        session_id: SessionId::from("s_1"),
        turn_id: TurnId::from("t_1"),
        call_id: CallId::from("c_1"),
        tool: "tool_call".to_owned(),
        summary: "Approve the MCP tool `docs/find`".to_owned(),
        detail: held_tool(40),
        choices: vec![ApprovalChoice::AllowOnce, ApprovalChoice::Deny],
        reasons: Vec::new(),
        adds: Vec::new(),
        hooks: Vec::new(),
        replaced: None,
        proposal: None,
        signs: Vec::new(),
    };
    let look = Look::new(Theme::new(ColorDepth::Mono, None), &Glyphs::UNICODE);
    let now = Instant::now();
    let yes = Pick::Act(Action::AllowOnce);
    // Room for all of it: offered.
    let small = ApprovalRequest {
        detail: held_tool(4),
        ..request.clone()
    };
    let mut roomy = Dialog::approval(RequestId::Number(1), small, false);
    roomy.drawn(now);
    let _ = roomy.view(&KeyMap::defaults(), 80, 100, &look, now + GRACE);
    assert!(roomy.offered.contains(&yes), "{:?}", roomy.offered);
    // Cut: not offered, the no is.
    let mut dialog = Dialog::approval(RequestId::Number(2), request, false);
    dialog.drawn(now);
    let _ = dialog.view(&KeyMap::defaults(), 14, 100, &look, now + GRACE);
    assert!(!dialog.offered.contains(&yes), "{:?}", dialog.offered);
    assert!(dialog.offered.contains(&Pick::Act(Action::Deny)));
    // Seen whole in the viewer: offered.
    dialog.seen_whole();
    let _ = dialog.view(&KeyMap::defaults(), 14, 100, &look, now + GRACE);
    assert!(dialog.offered.contains(&yes), "{:?}", dialog.offered);
}
