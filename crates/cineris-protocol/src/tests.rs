//! Tests of the wire form.
//!
//! The golden transcript (`tests/golden/v1-session.jsonl`) is a session
//! written by hand in protocol version 1: every method, every event type and
//! every variant of the unions that travel in them. It is the record of what
//! version 1 looks like on the wire. A change that makes these tests fail has
//! changed the wire form, which is either a mistake or a new protocol
//! version: the transcript is not edited to make a test pass.
//!
//! **Its example text of a hook follows the server's wording.** The lines
//! of a hook (the message of a prompt given back, a hook's context as a
//! notice, an approval's `reasons` lines, the note that begins the result
//! of a call that ran with a hook's arguments) hold what the functions in
//! `cineris-agent` that write them write, and a test there checks them
//! against those functions
//! (`hooks::tests::the_golden_transcripts_hook_lines_are_what_the_loop_writes`).
//! They are changed only with those functions, in the same change.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::error::{ErrorData, ErrorKind, code};
use crate::event::{Delta, Event, Notice};
use crate::item::{Item, StopReason};
use crate::jsonrpc::{self, ErrorObject, Message, Notification, Request, RequestId, Response};
use crate::lease::{Grant, Lease, Level, Rule, StopCondition};
use crate::message::{Part, ReasoningPart};
use crate::methods::{
    ApprovalDetail, InitializeParams, MethodError, Op, OpResult, ServerNotification, ServerRequest,
    ServerResponse, TurnInterruptParams, negotiate_version,
};
use crate::model::ModelInfo;
use crate::project::PlanEdit;
use crate::speed::Speed;
use crate::usage::RequestUsage;
use crate::{PROTOCOL_VERSION, RawJson, SUPPORTED_PROTOCOL_VERSIONS, SessionEvent};

const TRANSCRIPT: &str = include_str!("../tests/golden/v1-session.jsonl");

/// Values of the types that do not travel inside a method or an event (a
/// lease, a conversation message, the less common approval details), one per
/// line as `{"type": …, "value": …}`. With the transcript, every type of the
/// protocol is in a golden file; a test in `xtask` checks that none is missing.
const VALUES: &str = include_str!("../tests/golden/v1-values.jsonl");

fn transcript() -> Vec<Value> {
    TRANSCRIPT
        .lines()
        .map(|line| serde_json::from_str(line).expect("a line of the transcript is JSON"))
        .collect()
}

/// Reads every line into its typed form and writes it back as JSON, the way
/// a client and a server together would: requests by method name, responses
/// by the method of the request with the same id.
fn replay(lines: &[Value]) -> Vec<Value> {
    let mut asked_by_client: BTreeMap<RequestId, &'static str> = BTreeMap::new();
    let mut asked_by_server: BTreeMap<RequestId, &'static str> = BTreeMap::new();
    let mut written = Vec::new();

    for line in lines {
        let message: Message = serde_json::from_value(line.clone())
            .unwrap_or_else(|error| panic!("{error}\n  in {line}"));
        let again: Message = match message {
            Message::Request(request) => {
                let Request { id, method, params } = request;
                if Op::METHODS.contains(&method.as_str()) {
                    let op = Op::from_wire(&method, params)
                        .unwrap_or_else(|error| panic!("{error}\n  in {line}"));
                    asked_by_client.insert(id.clone(), op.method());
                    op.to_request(id).unwrap().into()
                } else {
                    let request = ServerRequest::from_wire(&method, params)
                        .unwrap_or_else(|error| panic!("{error}\n  in {line}"));
                    asked_by_server.insert(id.clone(), request.method());
                    request.to_request(id).unwrap().into()
                }
            }
            Message::Response(response) => {
                let id = response
                    .id
                    .clone()
                    .expect("a response in the transcript has an id");
                let result = match response.result {
                    Ok(result) => Ok(if let Some(method) = asked_by_client.remove(&id) {
                        OpResult::from_wire(method, result)
                            .unwrap_or_else(|error| panic!("{error}\n  in {line}"))
                            .result()
                            .unwrap()
                    } else {
                        let method = asked_by_server
                            .remove(&id)
                            .unwrap_or_else(|| panic!("no request has the id {id}"));
                        ServerResponse::from_wire(method, result)
                            .unwrap_or_else(|error| panic!("{error}\n  in {line}"))
                            .result()
                            .unwrap()
                    }),
                    Err(error) => {
                        let data = error.error_data().expect("an application error has data");
                        assert_eq!(error.code, jsonrpc::code::APPLICATION_ERROR);
                        Err(ErrorObject::application(&data))
                    }
                };
                Response {
                    id: Some(id),
                    result,
                }
                .into()
            }
            Message::Notification(notification) => {
                match ServerNotification::from_wire(notification)
                    .unwrap_or_else(|error| panic!("{error}\n  in {line}"))
                {
                    ServerNotification::Event(event) => event.to_notification().unwrap().into(),
                    ServerNotification::Unknown(notification) => notification.into(),
                }
            }
        };
        written.push(serde_json::to_value(&again).unwrap());
    }
    written
}

#[test]
fn the_golden_transcript_round_trips_exactly() {
    let lines = transcript();
    let written = replay(&lines);
    for (line, again) in lines.iter().zip(&written) {
        assert_eq!(again, line, "\n  read:    {line}\n  written: {again}");
    }
}

#[test]
fn the_golden_values_round_trip_exactly() {
    for line in VALUES.lines() {
        let entry: Value = serde_json::from_str(line).expect("a line of the values file is JSON");
        let value = entry["value"].clone();
        match entry["type"].as_str() {
            Some("Lease") => drop(round_trip::<Lease>(value)),
            Some("Message") => drop(round_trip::<crate::Message>(value)),
            Some("ApprovalDetail") => drop(round_trip::<ApprovalDetail>(value)),
            Some("AddedRule") => drop(round_trip::<crate::methods::AddedRule>(value)),
            Some("TurnInterruptParams") => {
                let params = round_trip::<TurnInterruptParams>(value);
                assert!(params.now, "the transcript has the ordinary interrupt");
            }
            Some("HeadlessRecord") => {
                let record = round_trip::<crate::HeadlessRecord>(value);
                assert!(
                    !matches!(record, crate::HeadlessRecord::Unknown(_)),
                    "a headless record is read as the type it says it is"
                );
            }
            Some("TrustStanding") => {
                let standing = round_trip::<crate::session::TrustStanding>(value);
                assert!(
                    !matches!(standing, crate::session::TrustStanding::Unknown(_)),
                    "each standing is one this version knows"
                );
            }
            Some("ProjectUpdateParams") => {
                let params = round_trip::<crate::methods::ProjectUpdateParams>(value);
                assert_eq!(params.add.len(), 2, "the entries a user writes");
                assert!(params.changes.is_empty());
                // An entry the user writes is accepted at once, so it is
                // read as an enforced value is: a field this build does
                // not know refuses it, in the entry and in its command.
                let mut later = entry["value"].clone();
                later["add"][0]["expires_at"] = "2027-01-01T00:00:00Z".into();
                assert!(
                    serde_json::from_value::<crate::methods::ProjectUpdateParams>(later).is_err()
                );
                let mut later = entry["value"].clone();
                later["add"][0]["command"]["only_in"] = "ci".into();
                assert!(
                    serde_json::from_value::<crate::methods::ProjectUpdateParams>(later).is_err()
                );
            }
            Some("ProjectEntriesResult") => {
                let result = round_trip::<crate::methods::ProjectEntriesResult>(value);
                assert_eq!(result.problems.len(), 1);
                assert_eq!(result.entries[0].observations, Some(2));
                assert!(result.entries[0].accepted_at.is_some());
            }
            Some("ExtensionsStatusResult") => {
                // Since step 28: each extension's source, standing, folder,
                // hash, commands, hooks and the gates a session holds.
                let result = round_trip::<crate::methods::ExtensionsStatusResult>(value);
                assert_eq!(result.extensions.len(), 3);
                assert_eq!(result.extensions[1].gates.len(), 1);
                assert!(result.extensions.iter().all(|one| !matches!(
                    one.standing,
                    Some(crate::methods::ExtensionStanding::Unknown(_)) | None
                )));
                assert_eq!(result.problems.len(), 1);
            }
            Some("ApprovalProposal") => {
                // Since the signed approvals step: what a person signs
                // whole. It is a value the harness enforces, so a field
                // this build does not know refuses it, in the unit and in
                // a pin.
                let proposal = round_trip::<crate::methods::ApprovalProposal>(value);
                // The list each unit signs, by its name in the unit: the
                // pins, or (since the second pull request) the approvals.
                let list = match &proposal {
                    crate::methods::ApprovalProposal::Project { pins, .. }
                    | crate::methods::ApprovalProposal::UserPins { pins, .. } => {
                        assert!(!pins.is_empty());
                        "pins"
                    }
                    crate::methods::ApprovalProposal::StoredApprovals { approvals, .. } => {
                        assert!(!approvals.is_empty());
                        assert!(approvals.iter().all(
                            |approval| approval.rule.action == crate::lease::RuleAction::Allow
                        ));
                        "approvals"
                    }
                    // Since the second pull request: what was learned that
                    // is accepted, by id and hash, and the shared file's
                    // decisions, by hash.
                    crate::methods::ApprovalProposal::Knowledge {
                        accepted,
                        decisions,
                        ..
                    } => {
                        assert!(!accepted.is_empty() && !decisions.is_empty());
                        let mut later = entry["value"].clone();
                        later["decisions"][0]["id"] = "k_9".into();
                        assert!(
                            serde_json::from_value::<crate::methods::ApprovalProposal>(later)
                                .is_err()
                        );
                        "accepted"
                    }
                    // Since the third pull request: the user's own
                    // configuration, pinned whole, as one canonical text.
                    // It has no list; content that is not text refuses it.
                    crate::methods::ApprovalProposal::UserConfig { revision, content } => {
                        assert!(*revision > 0 && !content.is_empty());
                        let mut later = entry["value"].clone();
                        later["content"] = serde_json::json!({"permissions": {}});
                        assert!(
                            serde_json::from_value::<crate::methods::ApprovalProposal>(later)
                                .is_err()
                        );
                        ""
                    }
                };
                let mut later = entry["value"].clone();
                later["signed_at"] = "2027-01-01T00:00:00Z".into();
                assert!(serde_json::from_value::<crate::methods::ApprovalProposal>(later).is_err());
                if !list.is_empty() {
                    let mut later = entry["value"].clone();
                    later[list][0]["expires_at"] = "2027-01-01T00:00:00Z".into();
                    assert!(
                        serde_json::from_value::<crate::methods::ApprovalProposal>(later).is_err()
                    );
                }
                if list == "approvals" {
                    // The rule is an enforced one: a field it does not know
                    // refuses the whole proposal, as an unknown effect does.
                    let mut later = entry["value"].clone();
                    later[list][0]["rule"]["except"] = "x".into();
                    assert!(
                        serde_json::from_value::<crate::methods::ApprovalProposal>(later).is_err()
                    );
                    let mut later = entry["value"].clone();
                    later[list][0]["rule"]["effect"] = "teleport".into();
                    assert!(
                        serde_json::from_value::<crate::methods::ApprovalProposal>(later).is_err()
                    );
                }
            }
            Some("ApprovalRequest") => {
                // Since the second pull request of the signed approvals:
                // what "always allow in this project" would write, for the
                // person to sign, and its lines.
                let request = round_trip::<crate::methods::ApprovalRequest>(value);
                assert!(matches!(
                    request.proposal,
                    Some(crate::methods::ApprovalProposal::StoredApprovals { .. })
                ));
                assert_eq!(request.signs.len(), 2);
                // A client that does not know them reads the rest as before.
                let mut older = entry["value"].clone();
                if let Some(fields) = older.as_object_mut() {
                    fields.remove("proposal");
                    fields.remove("signs");
                }
                let older: crate::methods::ApprovalRequest =
                    serde_json::from_value(older).expect("a request without them reads");
                assert!(older.proposal.is_none() && older.signs.is_empty());
            }
            Some("ProjectProposeResult") => {
                // Since the second pull request of the signed approvals:
                // what a change of what was learned would write, for the
                // person to sign, its lines, and each entry as it was shown.
                let result = round_trip::<crate::methods::ProjectProposeResult>(value);
                assert!(matches!(
                    result.proposal,
                    Some(crate::methods::ApprovalProposal::Knowledge { .. })
                ));
                assert_eq!(result.summary.len(), 1);
                assert_eq!(result.shown.len(), 1);
                // A change that grants nothing proposes nothing.
                let nothing: crate::methods::ProjectProposeResult =
                    serde_json::from_value(serde_json::json!({})).unwrap();
                assert_eq!(nothing, crate::methods::ProjectProposeResult::default());
            }
            Some("PermissionsListResult") => {
                // Since the second pull request: what the file holds that
                // does not count, apart from what is in force.
                let result = round_trip::<crate::methods::PermissionsListResult>(value);
                assert_eq!(result.approvals.len(), 1);
                assert_eq!(result.not_counting.len(), 1);
            }
            Some("InitializeResult") => {
                // Since the signed approvals' second pull request: whether
                // the server's approvals are open, written only when they
                // are.
                let result = round_trip::<crate::methods::InitializeResult>(value);
                assert!(result.capabilities.approvals_open);
            }
            Some("TrustRequest") => {
                // Since the signed approvals' second pull request: the
                // hash a yes pins each resource by, absent where there is
                // none.
                let request = round_trip::<crate::methods::TrustRequest>(value);
                if let Some(crate::methods::ApprovalProposal::UserConfig { .. }) = request.proposal
                {
                    // Since the third: the question about the user's own
                    // file, whose settings carry no hash, since the yes
                    // signs the file's whole content.
                    assert!(request.resources.iter().all(|resource| {
                        resource.kind == crate::methods::TrustResourceKind::UserSetting
                            && resource.hash.is_none()
                    }));
                } else {
                    assert!(request.resources[0].hash.is_some());
                    assert!(request.resources[2].hash.is_none());
                    assert!(request.proposal.is_some());
                }
            }
            Some("ReviewThere") => {
                // Since step 29: what a yes to a review replaces. The
                // transcript's review has a folder there; these are the rest.
                let there = round_trip::<crate::methods::ReviewThere>(value);
                assert!(!matches!(there, crate::methods::ReviewThere::Unknown(_)));
            }
            Some("ExtensionReviewRequest") => {
                // A review put while the person's approvals were locked, in
                // a core whose front end in its own process opens them at
                // the yes: no proposal, and no summary.
                let request = round_trip::<crate::methods::ExtensionReviewRequest>(value);
                assert_eq!(request.proposal, None);
                assert!(request.summary.is_empty());
                assert_eq!(request.registered.tools.len(), 1);
                // A proposal's: not marked as changed outside one, and the
                // mark not written (step 29's fourth pull request).
                assert!(!request.changed_outside);
            }
            Some("ExtensionsReviewResult") => {
                // Since step 29's fourth pull request: a hand edit's review
                // that ended with no answer of the person's, said only.
                let result = round_trip::<crate::methods::ExtensionsReviewResult>(value);
                assert!(!result.approved && !result.rejected);
                assert_eq!(result.note, None);
                assert!(!result.said.is_empty());
            }
            Some("ReviewApproved") => {
                // An approved version whose copy is not kept: no files.
                let approved = round_trip::<crate::methods::ReviewApproved>(value);
                assert_eq!(approved.files, None);
            }
            other => panic!("the values file names a type this test does not read: {other:?}"),
        }
    }
}

/// Every string found under `key` in objects whose own key in their parent
/// (or whose array's key) is one of `parents`.
fn tags(value: &Value, parents: &[&str], key: &str, parent: &str, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if parents.contains(&parent)
                && let Some(Value::String(tag)) = map.get(key)
            {
                found.insert(tag.clone());
            }
            for (name, child) in map {
                tags(child, parents, key, name, found);
            }
        }
        Value::Array(items) => {
            for child in items {
                tags(child, parents, key, parent, found);
            }
        }
        _ => {}
    }
}

fn missing(known: &[&str], found: &BTreeSet<String>) -> Vec<String> {
    known
        .iter()
        .filter(|tag| !found.contains(**tag))
        .map(|tag| (*tag).to_owned())
        .collect()
}

#[test]
fn the_golden_transcript_covers_every_method_event_and_variant() {
    let lines = transcript();
    let all = Value::Array(lines.clone());

    let methods: BTreeSet<String> = lines
        .iter()
        .filter(|line| line.get("id").is_some())
        .filter_map(|line| line.get("method").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    assert_eq!(missing(Op::METHODS, &methods), Vec::<String>::new());
    assert_eq!(
        missing(ServerRequest::METHODS, &methods),
        Vec::<String>::new()
    );

    let collect = |parents: &[&str], key: &str| {
        let mut found = BTreeSet::new();
        tags(&all, parents, key, "", &mut found);
        found
    };
    let none = Vec::<String>::new();
    assert_eq!(missing(Event::KNOWN, &collect(&["params"], "type")), none);
    assert_eq!(
        missing(Item::KNOWN, &collect(&["item", "items"], "kind")),
        none
    );
    // A `tool_result` part belongs to a message sent to a provider. Front
    // ends see tool results as items, so the transcript has none, and
    // `unions_not_in_the_transcript_round_trip` covers it.
    assert_eq!(
        missing(
            Part::KNOWN,
            &collect(&["parts", "content", "input"], "kind")
        ),
        vec!["tool_result".to_owned()]
    );
    assert_eq!(missing(Delta::KNOWN, &collect(&["delta"], "kind")), none);
    assert_eq!(missing(PlanEdit::KNOWN, &collect(&["edits"], "kind")), none);

    let notices: BTreeSet<String> = lines
        .iter()
        .filter_map(|line| line.get("params"))
        .filter(|params| params.get("type").and_then(Value::as_str) == Some("notice"))
        .filter_map(|params| params.get("kind").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    assert_eq!(missing(Notice::KNOWN, &notices), none);
}

/// Free-form JSON: a field added inside one of these is data, and is kept.
/// `original` is the model's arguments beside a hook's replacement of them
/// (step 28). `input_schema` is the JSON Schema an extension's tool gave
/// for its arguments, in a review (step 29).
const FREE_FORM: [&str; 6] = [
    "config",
    "arguments",
    "payload",
    "details",
    "original",
    "input_schema",
];

/// Enforced values: a field added inside one of these makes the value
/// invalid. `enforced_values_fail_closed` and its neighbours cover them.
/// A `proposal` is what the person signs, and `shown` is what they were
/// shown of it: a field dropped from either would sign, or check, other
/// bytes than the ones shown (the signed approvals' second pull request;
/// `what_is_signed_refuses_a_field_it_does_not_know`).
const ENFORCED: [&str; 3] = ["rule", "proposal", "shown"];

/// Adds a field no version knows to every object the protocol defines.
fn add_unknown_fields(value: &mut Value, depth: usize) {
    match value {
        Value::Object(map) => {
            for (name, child) in map.iter_mut() {
                if name == "roles" || name == "origins" {
                    // A map from role to settings, or from a configuration
                    // key to where its value came from (step 24): its keys
                    // are data, and its values are objects the protocol
                    // defines.
                    for settings in child
                        .as_object_mut()
                        .into_iter()
                        .flat_map(|roles| roles.values_mut())
                    {
                        add_unknown_fields(settings, depth + 2);
                    }
                } else if !FREE_FORM.contains(&name.as_str()) && !ENFORCED.contains(&name.as_str())
                {
                    add_unknown_fields(child, depth + 1);
                }
            }
            // Not at the top: the JSON-RPC envelope is covered by its own test.
            if depth > 0 {
                map.insert("x_added_later".to_owned(), json!({ "nested": [1, "two"] }));
            }
        }
        Value::Array(items) => {
            for child in items {
                add_unknown_fields(child, depth + 1);
            }
        }
        _ => {}
    }
}

#[test]
fn unknown_fields_are_ignored_in_every_object() {
    let lines = transcript();
    let mut newer = lines.clone();
    for line in &mut newer {
        // An error's `data` is read leniently, so it is checked separately.
        if line.get("error").is_none() {
            add_unknown_fields(line, 0);
        }
    }
    let written = replay(&newer);
    for (line, again) in lines.iter().zip(&written) {
        assert_eq!(again, line);
    }

    // The envelope too.
    let request: Message = serde_json::from_value(
        json!({"jsonrpc": "2.0", "id": 1, "method": "shutdown", "params": {}, "trace": "abc"}),
    )
    .unwrap();
    assert!(matches!(request, Message::Request(_)));
    let error: ErrorData = serde_json::from_value(
        json!({"kind": "auth", "code": "no_key", "message": "No key.", "hint": "added later"}),
    )
    .unwrap();
    assert_eq!(error, ErrorData::new(ErrorKind::Auth, "no_key", "No key."));
}

/// Reads `json` as `T`, checks that it writes back as the same JSON, and
/// returns the value.
fn round_trip<T: DeserializeOwned + Serialize>(json: Value) -> T {
    let value: T =
        serde_json::from_value(json.clone()).unwrap_or_else(|error| panic!("{error}\n  in {json}"));
    assert_eq!(serde_json::to_value(&value).unwrap(), json);
    value
}

/// For each open enumeration: every known value reads to a known variant
/// and writes back as itself, and an unknown value is kept.
macro_rules! check_open_enums {
    ($($name:ty),+ $(,)?) => {$(
        for wire in <$name>::KNOWN {
            let value: $name = round_trip(json!(wire));
            assert!(value.is_known(), "{} {wire}", stringify!($name));
            assert_eq!(value.as_str(), *wire);
            assert_eq!(value.to_string(), *wire);
            assert_eq!(<$name>::from_wire(wire), value);
        }
        let later: $name = round_trip(json!("a_value_added_later"));
        assert!(!later.is_known(), "{}", stringify!($name));
        assert_eq!(later.as_str(), "a_value_added_later");
        assert!(
            serde_json::from_value::<$name>(json!(7)).is_err(),
            "{} must be a string",
            stringify!($name)
        );
    )+};
}

#[test]
fn every_enumeration_is_open_and_keeps_unknown_values() {
    use crate::{event, item, lease, message, methods, model, project, session, speed, usage};
    check_open_enums!(
        ErrorKind,
        event::Actor,
        event::CompactionState,
        event::ItemKind,
        event::LimitKind,
        event::Resolution,
        event::TurnOutcome,
        event::Verification,
        item::Delivery,
        item::NoticeSource,
        item::PlanStatus,
        item::StopReason,
        item::ToolOutcome,
        lease::Effect,
        lease::Level,
        message::Role,
        methods::ApprovalChoice,
        methods::ApprovalScope,
        methods::ClientRole,
        methods::ComponentState,
        methods::Disposition,
        methods::TrustResourceKind,
        model::Modality,
        model::ModelRole,
        model::ReasoningControlKind,
        project::CommandPurpose,
        project::EntryAction,
        project::EntryBasis,
        project::EntryCheckKind,
        project::EntryKind,
        project::EntryScope,
        project::EntrySourceKind,
        project::EntryStatus,
        session::SandboxStatus,
        speed::CooldownState,
        speed::Speed,
        speed::SpeedEffect,
        speed::SpeedFallbackBy,
        speed::SpeedFallbackReason,
        speed::SpeedUnavailable,
        usage::Billing,
        usage::CostBasis,
        usage::LimitMeasure,
        usage::LimitSource,
        usage::UsageGroup,
        usage::UsageRange,
    );
    assert_eq!(Level::ReadOnly.as_str(), "read-only");
}

#[test]
fn an_unknown_enumeration_value_inside_a_message_survives_a_round_trip() {
    let event: SessionEvent = round_trip(json!({
        "session_id": "s_1", "seq": 9, "turn_id": "t_1", "type": "turn.completed",
        "outcome": "handed_over", "stop_reason": "budget_pause",
        "usage": {"tokens": {"input": 0, "cache_read": 0, "cache_write": 0, "output": 0}, "requests": 0},
    }));
    let Event::TurnCompleted(completed) = event.event else {
        panic!("expected turn.completed");
    };
    assert_eq!(completed.outcome.as_str(), "handed_over");
    assert_eq!(
        completed.stop_reason,
        Some(StopReason::Unknown("budget_pause".to_owned()))
    );
}

#[test]
fn unknown_union_variants_are_kept_whole() {
    // An event type added later.
    let event: SessionEvent = round_trip(json!({
        "session_id": "s_1", "seq": 3, "type": "team.updated", "members": [{"id": "e_1"}],
    }));
    let Event::Unknown(unknown) = &event.event else {
        panic!("expected an unknown event");
    };
    assert_eq!(unknown.tag, "team.updated");
    assert_eq!(unknown.fields["members"], json!([{"id": "e_1"}]));
    assert_eq!(event.event.tag(), "team.updated");

    // A notice kind added later can still be shown.
    let event: SessionEvent = round_trip(json!({
        "session_id": "s_1", "seq": 4, "type": "notice", "kind": "lease_expiring",
        "message": "The lease ends in 5 minutes.", "minutes": 5,
    }));
    let Event::Notice(notice) = &event.event else {
        panic!("expected a notice");
    };
    assert!(matches!(notice, Notice::Unknown(_)));
    assert_eq!(notice.message(), Some("The lease ends in 5 minutes."));

    // An item kind and a part kind added later, inside known ones.
    let event: SessionEvent = round_trip(json!({
        "session_id": "s_1", "seq": 5, "type": "item.completed",
        "item": {"kind": "escalation", "id": "i_9", "question": "Merge now?"},
    }));
    let Event::ItemCompleted(completed) = &event.event else {
        panic!("expected item.completed");
    };
    assert_eq!(completed.item.id(), Some("i_9"));
    assert_eq!(completed.item.tag(), "escalation");

    let part: Part =
        round_trip(json!({"kind": "audio", "media_type": "audio/ogg", "artifact": "a_1"}));
    assert!(matches!(part, Part::Unknown(_)));
    let delta: Delta = round_trip(json!({"kind": "image", "bytes": 12}));
    assert_eq!(delta.tag(), "image");
    let _: PlanEdit = round_trip(json!({"kind": "split", "id": "p1", "into": 2}));
    let _: ApprovalDetail = round_trip(json!({"kind": "merge", "branch": "main"}));
    let there: crate::methods::ReviewThere =
        round_trip(json!({"kind": "socket", "owner": "someone"}));
    assert_eq!(there.tag(), "socket");
}

#[test]
fn a_malformed_known_variant_is_an_error_that_names_it() {
    let missing_field = serde_json::from_value::<SessionEvent>(
        json!({"session_id": "s_1", "seq": 1, "type": "item.delta", "item_id": "i_1"}),
    )
    .unwrap_err()
    .to_string();
    assert!(
        missing_field.contains("Event `item.delta`"),
        "{missing_field}"
    );
    assert!(missing_field.contains("delta"), "{missing_field}");

    let wrong_type = serde_json::from_value::<Part>(json!({"kind": "text", "text": 5}))
        .unwrap_err()
        .to_string();
    assert!(wrong_type.contains("Part `text`"), "{wrong_type}");

    let no_tag = serde_json::from_value::<Part>(json!({"text": "hello"}))
        .unwrap_err()
        .to_string();
    assert!(no_tag.contains("missing field `kind`"), "{no_tag}");

    let tag_not_a_string = serde_json::from_value::<Part>(json!({"kind": 1}))
        .unwrap_err()
        .to_string();
    assert!(
        tag_not_a_string.contains("`kind` must be a string"),
        "{tag_not_a_string}"
    );
}

#[test]
fn unions_not_in_the_transcript_round_trip() {
    let _: ApprovalDetail =
        round_trip(json!({"kind": "diff", "path": "src/lib.rs", "diff": "@@ -1 +1 @@"}));
    let _: ApprovalDetail =
        round_trip(json!({"kind": "target", "effect": "network", "target": "crates.io"}));
    let _: ApprovalDetail = round_trip(json!({"kind": "tool", "arguments": {"query": "x"}}));

    let lease: Lease = round_trip(json!({
        "id": "l_task1",
        "grant": {
            "level": "guided",
            "rules": [
                {"effect": "exec", "match": "cargo test *", "action": "allow"},
                {"effect": "write", "match": "**/.env*", "action": "deny"},
                {"effect": "read", "match": "~/notes/**", "action": "ask"},
            ],
            "sandbox": {
                "read": {"all": true},
                "write": {"all": false, "roots": ["/work/example", "/tmp/cineris-s1"]},
                "protect": {"all": false, "roots": ["/work/example/.git/hooks"]},
                "network": "off",
            },
            "models": ["claude-opus-5-5"],
            "budget": {"usd_nanos": 2_000_000_000_u64, "tokens": 500_000, "requests": 200, "wall_clock_ms": 1_800_000},
            "limits": {"merge_to_main": false, "team_size": 4},
        },
        "stop_when": [
            {"kind": "verification_failed", "rounds": 3},
            {"kind": "out_of_scope"},
            {"kind": "spending", "usd_nanos": 1_500_000_000_u64},
            {"kind": "time", "at": "2026-11-12T11:00:00Z"},
        ],
        "expires": {"kind": "at", "at": "2026-11-12T11:00:00Z"},
        "granted_by": {"kind": "parent", "lease_id": "l_standing"},
    }));
    assert_eq!(lease.grant.level, Level::Guided);
    assert_eq!(lease.grant.rules[0].pattern, "cargo test *");

    // The standing lease of an ordinary session, with nothing optional.
    let _: Lease = round_trip(json!({
        "id": "l_standing",
        "grant": {
            "level": "supervised",
            "sandbox": {"read": {"all": true}, "write": {"all": false}, "protect": {"all": false}, "network": "full"},
            "budget": {},
            "limits": {"merge_to_main": false},
        },
        "expires": {"kind": "end_of_session"},
        "granted_by": {"kind": "user"},
    }));

    let message: crate::Message = round_trip(json!({
        "role": "tool",
        "parts": [{
            "kind": "tool_result", "call_id": "toolu_01", "is_error": true,
            "content": [{"kind": "text", "text": "No such file."}],
        }],
    }));
    assert_eq!(message.role, crate::Role::Tool);
}

/// A lease this version understands in full, to change one thing in.
fn a_lease() -> Value {
    json!({
        "id": "l_task1",
        "grant": {
            "level": "guided",
            "rules": [{"effect": "exec", "match": "cargo test *", "action": "allow"}],
            "sandbox": {
                "read": {"all": true},
                "write": {"all": false, "roots": ["/work/example"]},
                "protect": {"all": false},
                "network": "off",
            },
            "budget": {"usd_nanos": 2_000_000_000_u64},
            "limits": {"merge_to_main": false},
        },
        "stop_when": [{"kind": "verification_failed", "rounds": 3}],
        "expires": {"kind": "end_of_task"},
        "granted_by": {"kind": "user"},
    })
}

/// Sets the value at a JSON pointer, creating the last key if it is new.
fn with(mut lease: Value, pointer: &str, value: Value) -> Value {
    let (parent, key) = pointer.rsplit_once('/').expect("a pointer has a slash");
    let parent = lease
        .pointer_mut(parent)
        .unwrap_or_else(|| panic!("no {parent}"));
    match parent {
        Value::Object(map) => drop(map.insert(key.to_owned(), value)),
        Value::Array(items) => items[key.parse::<usize>().expect("an index")] = value,
        _ => panic!("{pointer} is not inside an object or an array"),
    }
    lease
}

/// The lease is refused whole, with the code a client is told to expect,
/// and the message says what was not understood.
fn assert_refused(lease: Value, expected: &str) {
    let error = Lease::from_wire(lease.clone()).expect_err(&format!("accepted: {lease}"));
    assert_eq!(error.kind, ErrorKind::Permission);
    assert_eq!(error.code, code::LEASE_NOT_UNDERSTOOD);
    assert!(
        error.message.contains(expected),
        "{}\n  for {lease}",
        error.message
    );
    // The plain deserializer refuses it too: there is no lenient way in.
    assert!(serde_json::from_value::<Lease>(lease).is_err());
}

#[test]
fn a_lease_this_version_understands_is_read() {
    let lease = Lease::from_wire(a_lease()).unwrap();
    assert_eq!(lease.grant.level, Level::Guided);
    assert_eq!(serde_json::to_value(&lease).unwrap(), a_lease());
}

/// A sandbox policy that does not say `sysv_ipc` refuses System V IPC, and
/// one that refuses it is written without the field, as before it was
/// added: only a policy that allows it is new on the wire, and a reader
/// that does not know the field refuses that one rather than widen it.
#[test]
fn a_sandbox_policy_allows_sysv_ipc_only_when_it_says_so() {
    let lease = Lease::from_wire(a_lease()).unwrap();
    assert!(!lease.grant.sandbox.sysv_ipc);
    assert_eq!(serde_json::to_value(&lease).unwrap(), a_lease());

    let allowing = with(a_lease(), "/grant/sandbox/sysv_ipc", json!(true));
    let lease = Lease::from_wire(allowing.clone()).unwrap();
    assert!(lease.grant.sandbox.sysv_ipc);
    assert_eq!(serde_json::to_value(&lease).unwrap(), allowing);

    // Written out as false, it reads as the policy without it.
    let refusing = with(a_lease(), "/grant/sandbox/sysv_ipc", json!(false));
    let lease = Lease::from_wire(refusing).unwrap();
    assert!(!lease.grant.sandbox.sysv_ipc);
    assert_eq!(serde_json::to_value(&lease).unwrap(), a_lease());

    // A value that is not a boolean is refused whole.
    let error = Lease::from_wire(with(a_lease(), "/grant/sandbox/sysv_ipc", json!("yes")))
        .expect_err("a string is not a boolean");
    assert_eq!(error.code, code::LEASE_NOT_UNDERSTOOD);
}

#[test]
fn a_lease_with_an_unknown_restriction_field_is_refused() {
    // A newer build added a restriction. Dropping the field would widen the
    // lease, so every place a restriction can sit refuses a field it does
    // not know.
    for pointer in [
        "/max_files_changed",
        "/grant/deny_paths",
        "/grant/rules/0/unless",
        "/grant/sandbox/hosts",
        "/grant/sandbox/write/except",
        "/grant/budget/tool_calls",
        "/grant/limits/no_force_push",
        "/stop_when/0/within_ms",
        "/expires/grace_ms",
        "/granted_by/on_behalf_of",
    ] {
        let name = pointer.rsplit('/').next().unwrap();
        assert_refused(
            with(a_lease(), pointer, json!(1)),
            &format!("unknown field `{name}`"),
        );
    }
}

#[test]
fn a_lease_with_an_unknown_restriction_value_is_refused() {
    for (pointer, value, expected) in [
        // A kind of stop condition added later: never skipped.
        (
            "/stop_when/0",
            json!({"kind": "files_changed", "more_than": 50}),
            "unknown StopCondition `files_changed`",
        ),
        (
            "/expires/kind",
            json!("end_of_day"),
            "unknown ExpiryKind `end_of_day`",
        ),
        (
            "/granted_by/kind",
            json!("manager"),
            "unknown GrantorKind `manager`",
        ),
        (
            "/grant/rules/0/action",
            json!("allow_once"),
            "unknown RuleAction `allow_once`",
        ),
        (
            "/grant/sandbox/network",
            json!("allow_list"),
            "unknown NetworkAccess `allow_list`",
        ),
    ] {
        assert_refused(with(a_lease(), pointer, value), expected);
    }
}

#[test]
fn a_grant_with_an_unknown_scope_is_refused() {
    // What a grant covers: its level, the effects its rules are about, and
    // its sandbox policy. Each is open or tolerant elsewhere in the
    // protocol, and refused here.
    assert_refused(
        with(a_lease(), "/grant/level", json!("delegated")),
        "unknown Level `delegated`",
    );
    assert_refused(
        with(a_lease(), "/grant/rules/0/effect", json!("clipboard")),
        "unknown Effect `clipboard`",
    );

    let grant = with(a_lease(), "/grant/scope", json!("organisation"))["grant"].take();
    let error = Grant::from_wire(grant).unwrap_err();
    assert_eq!(error.code, code::LEASE_NOT_UNDERSTOOD);
    assert!(
        error.message.contains("unknown field `scope`"),
        "{}",
        error.message
    );

    let error =
        Rule::from_wire(json!({"effect": "exec", "match": "*", "action": "allow", "for": "team"}))
            .unwrap_err();
    assert_eq!(error.code, code::LEASE_NOT_UNDERSTOOD);
    assert!(
        error.message.contains("unknown field `for`"),
        "{}",
        error.message
    );

    // The same level and effect stay open where they only inform.
    let state: Value = json!({"kind": "target", "effect": "clipboard", "target": "x"});
    let _: ApprovalDetail = round_trip(state);
    assert_eq!(Level::from_wire("delegated").as_str(), "delegated");
}

#[test]
fn what_is_signed_refuses_a_field_it_does_not_know() {
    // `project/propose`'s proposal and what was shown of it, as the
    // transcript has them, each with a field added inside an entry.
    let hash = "2".repeat(64);
    let entry = json!({"id": "k_1", "hash": hash, "x_added_later": 1});
    let proposed = json!({
        "proposal": {"unit": "knowledge", "key": "pk_example", "revision": 2,
                     "accepted": [entry]},
        "summary": [], "shown": [],
    });
    let error = OpResult::from_wire("project/propose", proposed)
        .unwrap_err()
        .to_string();
    assert!(error.contains("unknown field `x_added_later`"), "{error}");
    let shown = json!({
        "proposal": {"unit": "knowledge", "key": "pk_example", "revision": 2, "accepted": []},
        "summary": [], "shown": [entry],
    });
    let error = OpResult::from_wire("project/propose", shown)
        .unwrap_err()
        .to_string();
    assert!(error.contains("unknown field `x_added_later`"), "{error}");
}

#[test]
fn a_rule_in_a_message_is_enforced_too() {
    // `permissions/list` carries rules. A field added to one is not ignored.
    let result = json!({"approvals": [{
        "id": "ap_1",
        "rule": {"effect": "exec", "match": "cargo build *", "action": "allow", "unless": "ci"},
        "scope": "session", "created_at": "2026-11-12T10:15:12Z",
    }]});
    let error = OpResult::from_wire("permissions/list", result)
        .unwrap_err()
        .to_string();
    assert!(error.contains("unknown field `unless`"), "{error}");
}

/// What an approval would add only informs: "a level and an effect are open
/// where they inform (… an approval prompt)", and a receiver ignores what it
/// does not know. A client must be able to read, show and answer an
/// approval request from a newer server whose `adds` names an effect, or
/// carries a field, this version does not know. Found by the review of step
/// 13a: `adds` was the enforced `Rule`, which refuses both.
#[test]
fn an_approval_request_whose_adds_this_version_does_not_know_is_still_read() {
    use crate::methods::ApprovalRequest;

    let request = |adds: Value| {
        json!({
            "session_id": "s_1", "turn_id": "t_1", "call_id": "c_1",
            "tool": "docs/search", "summary": "search the docs",
            "detail": {"kind": "tool", "arguments": {}},
            "choices": ["allow_once", "allow_session", "deny"],
            "adds": adds,
        })
    };
    // An effect this version does not know is kept as it was written.
    let read: ApprovalRequest = round_trip(request(json!([{"effect": "teleport", "match": "x"}])));
    assert_eq!(read.adds[0].effect.as_str(), "teleport");
    assert!(!read.adds[0].effect.is_known());
    // A field it does not know is ignored: one a later version might add,
    // and the `action` a server may send, which is always `allow`.
    let read: ApprovalRequest = serde_json::from_value(request(json!([
        {"effect": "ext", "match": "docs/*", "action": "allow", "expires": "1h"}
    ])))
    .unwrap();
    assert_eq!(read.adds[0].pattern, "docs/*");
    assert!(read.adds[0].effect.is_known());
}

#[test]
fn the_closed_enumerations_have_no_way_to_hold_an_unknown_value() {
    use crate::lease::{ExpiryKind, GrantorKind, NetworkAccess, RuleAction};
    macro_rules! check {
        ($($name:ty),+) => {$(
            for wire in <$name>::KNOWN {
                let value: $name = round_trip(json!(wire));
                assert_eq!(value.as_str(), *wire);
                assert_eq!(<$name>::from_wire(wire), Some(value));
            }
            assert_eq!(<$name>::from_wire("a_value_added_later"), None);
            assert!(serde_json::from_value::<$name>(json!("a_value_added_later")).is_err());
        )+};
    }
    check!(ExpiryKind, GrantorKind, NetworkAccess, RuleAction);
    assert!(serde_json::from_value::<StopCondition>(json!({"kind": "later"})).is_err());
}

#[test]
fn usage_carries_the_speed_a_request_ran_at() {
    // `standard` is the default and is left out.
    let standard: RequestUsage = round_trip(json!({
        "provider": "anthropic", "model": "claude-opus-5-5", "role": "main",
        "tokens": {"input": 10, "cache_read": 0, "cache_write": 0, "output": 5},
        "billing": "metered",
    }));
    assert_eq!(standard.speed, Speed::Standard);
    assert_eq!(standard.speed_requested, None);

    let fast: RequestUsage = round_trip(json!({
        "provider": "anthropic", "model": "claude-opus-5-5", "role": "main", "speed": "fast",
        "tokens": {"input": 10, "cache_read": 0, "cache_write": 0, "output": 5},
        "cost": {"usd_nanos": 280_000, "basis": "metered"},
        "billing": "metered",
    }));
    assert_eq!(fast.speed, Speed::Fast);

    // A tier with a provider's own name is a speed like any other.
    let flex: RequestUsage = round_trip(json!({
        "provider": "example", "model": "example-budget-model", "role": "fast", "speed": "flex",
        "tokens": {"input": 10, "cache_read": 0, "cache_write": 0, "output": 5},
        "billing": "unknown",
    }));
    assert_eq!(flex.speed, Speed::Other("flex".to_owned()));
}

#[test]
fn model_info_says_which_speeds_a_model_offers() {
    let models = transcript()
        .into_iter()
        .find(|line| line.pointer("/result/models").is_some())
        .and_then(|mut line| line.pointer_mut("/result/models").map(Value::take))
        .expect("the transcript has a models/list result");
    let models: Vec<ModelInfo> = serde_json::from_value(models).unwrap();

    let opus = &models[0];
    assert!(opus.offers(&Speed::Standard));
    assert!(opus.offers(&Speed::Fast));
    assert!(!opus.offers(&Speed::from_wire("flex")));
    let offer = opus.speed_offer(&Speed::Fast).unwrap();
    assert_eq!(offer.shares_cache, Some(false));
    // Fast is priced from its own rate card: twice the standard one here.
    let (standard, fast) = (
        opus.prices.as_ref().unwrap(),
        offer.prices.as_ref().unwrap(),
    );
    assert_eq!(fast.input, 2 * standard.input);
    assert_eq!(fast.output, 2 * standard.output);

    let local = &models[1];
    assert!(local.speeds.is_empty());
    assert!(local.offers(&Speed::Standard));
    assert!(!local.offers(&Speed::Fast));
}

#[test]
fn json_rpc_messages_are_told_apart_by_their_members() {
    let request: Message =
        round_trip(json!({"jsonrpc": "2.0", "id": 7, "method": "turn/start", "params": {"a": 1}}));
    assert!(matches!(
        request,
        Message::Request(Request {
            id: RequestId::Number(7),
            ..
        })
    ));

    let string_id: Request =
        round_trip(json!({"jsonrpc": "2.0", "id": "srv-1", "method": "question/ask"}));
    assert_eq!(string_id.id, RequestId::from("srv-1"));
    assert_eq!(string_id.params, None);

    let notification: Notification =
        round_trip(json!({"jsonrpc": "2.0", "method": "session/event", "params": {}}));
    assert_eq!(notification.method, "session/event");

    // `null` is a result, and is not the same as no result.
    let null_result: Response = round_trip(json!({"jsonrpc": "2.0", "id": 7, "result": null}));
    assert_eq!(null_result.result, Ok(Value::Null));

    // A request too malformed to have an id is answered with a null id.
    let no_id: Response = round_trip(json!({
        "jsonrpc": "2.0", "id": null,
        "error": {"code": jsonrpc::code::PARSE_ERROR, "message": "The line was not JSON."},
    }));
    assert_eq!(no_id.id, None);
    assert_eq!(no_id.result.unwrap_err().code, -32700);
}

#[test]
fn malformed_json_rpc_messages_are_refused() {
    for (message, expected) in [
        (
            json!({"id": 1, "method": "shutdown"}),
            "`jsonrpc` must be \"2.0\"",
        ),
        (
            json!({"jsonrpc": "1.0", "id": 1, "method": "shutdown"}),
            "`jsonrpc` must be \"2.0\"",
        ),
        (
            json!({"jsonrpc": "2.0", "id": null, "method": "shutdown"}),
            "must be a number or a string",
        ),
        (
            json!({"jsonrpc": "2.0", "id": 1.5, "method": "shutdown"}),
            "a whole number or a string",
        ),
        (
            json!({"jsonrpc": "2.0", "id": 1, "result": {}, "error": {"code": 1, "message": "x"}}),
            "not both",
        ),
        (
            json!({"jsonrpc": "2.0", "id": 1}),
            "needs `result` or `error`",
        ),
        (json!({"jsonrpc": "2.0"}), "needs `method`"),
    ] {
        let error = serde_json::from_value::<Message>(message.clone())
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{message}: {error}");
    }

    let wrong_kind = serde_json::from_value::<Request>(json!({"jsonrpc": "2.0", "method": "x"}))
        .unwrap_err()
        .to_string();
    assert!(
        wrong_kind.contains("expected a request, found a notification"),
        "{wrong_kind}"
    );
}

#[test]
fn a_method_is_read_by_name_with_errors_a_client_can_act_on() {
    // Absent parameters are an empty object.
    assert_eq!(
        Op::from_wire("shutdown", None),
        Ok(Op::Shutdown(crate::methods::Empty {}))
    );
    assert_eq!(
        Op::from_wire("models/list", Some(Value::Null)),
        Ok(Op::ModelsList(crate::methods::Empty {}))
    );

    let invalid = Op::from_wire("session/open", None).unwrap_err();
    assert_eq!(
        invalid,
        MethodError::Invalid {
            method: "session/open",
            message: "missing field `session_id`".to_owned()
        }
    );
    assert_eq!(
        invalid.to_error_object().code,
        jsonrpc::code::INVALID_PARAMS
    );

    let unknown = Op::from_wire("team/status", Some(json!({}))).unwrap_err();
    assert_eq!(
        unknown,
        MethodError::UnknownMethod("team/status".to_owned())
    );
    assert_eq!(
        unknown.to_error_object().code,
        jsonrpc::code::METHOD_NOT_FOUND
    );
    assert_eq!(unknown.to_string(), "unknown method `team/status`");

    // `null` for an optional field is the same as leaving it out.
    let op = Op::from_wire(
        "turn/start",
        Some(json!({"session_id": "s_1", "input": [], "delivery": null})),
    )
    .unwrap();
    let Op::TurnStart(params) = op else {
        panic!("expected turn/start");
    };
    assert_eq!(params.delivery, None);
}

#[test]
fn an_unknown_notification_method_is_not_an_error() {
    let later = Notification {
        method: "team/event".to_owned(),
        params: Some(json!({"anything": true})),
    };
    assert_eq!(
        ServerNotification::from_wire(later.clone()),
        Ok(ServerNotification::Unknown(later))
    );

    let broken = Notification {
        method: "session/event".to_owned(),
        params: Some(json!({"seq": 1})),
    };
    let error = ServerNotification::from_wire(broken)
        .unwrap_err()
        .to_string();
    assert!(error.contains("`session/event`"), "{error}");
}

#[test]
fn the_version_is_the_newest_one_both_sides_speak() {
    let client = |newest: u32, oldest: Option<u32>| -> InitializeParams {
        serde_json::from_value(json!({
            "protocol_version": newest, "min_protocol_version": oldest,
            "client": {"name": "test", "version": "1"}, "role": "observer",
        }))
        .unwrap()
    };
    assert_eq!(SUPPORTED_PROTOCOL_VERSIONS, &[PROTOCOL_VERSION]);
    assert_eq!(
        negotiate_version(&client(1, None), SUPPORTED_PROTOCOL_VERSIONS),
        Some(1)
    );
    // A newer client that still speaks version 1.
    assert_eq!(negotiate_version(&client(3, Some(1)), &[1, 2]), Some(2));
    assert_eq!(negotiate_version(&client(3, Some(1)), &[1]), Some(1));
    // Nothing in common.
    assert_eq!(negotiate_version(&client(3, Some(2)), &[1]), None);
    assert_eq!(negotiate_version(&client(3, None), &[1, 2]), None);
    // A range written backwards is read as the one version.
    assert_eq!(negotiate_version(&client(1, Some(4)), &[1, 2]), Some(1));

    // No capability is assumed.
    let capabilities = client(1, None).capabilities;
    assert!(!capabilities.approvals && !capabilities.questions && !capabilities.deltas);

    let refused = ErrorObject::application(&ErrorData {
        details: json!({"supported": SUPPORTED_PROTOCOL_VERSIONS})
            .as_object()
            .cloned(),
        ..ErrorData::new(
            ErrorKind::Usage,
            code::UNSUPPORTED_PROTOCOL_VERSION,
            "No version in common.",
        )
    });
    assert_eq!(
        refused.error_data().unwrap().details.unwrap()["supported"],
        json!([1])
    );
}

#[test]
fn raw_provider_json_is_carried_as_text_and_never_reparsed() {
    // Key order, spacing and escapes that a parser would normalise.
    let raw = "{\"type\":\"thinking\", \"z\":1,\"a\":1e2,\"s\":\"caf\\u00e9\"}";
    let part: Part = round_trip(json!({"kind": "reasoning", "text": "", "raw": raw}));
    let Part::Reasoning(reasoning) = &part else {
        panic!("expected reasoning");
    };
    assert_eq!(reasoning.raw().unwrap(), raw);
    assert!(
        serde_json::to_string(&part)
            .unwrap()
            .contains("caf\\\\u00e9")
    );
}

/// Reasoning long enough to be taken out of its block, with what JSON
/// escapes: quotes, a backslash, line breaks, a tab, a control character,
/// and text that is not ASCII.
fn long_reasoning() -> String {
    let mut text = String::new();
    for n in 0..40 {
        text.push_str(&format!(
            "Step {n}: \"quoted\", a \\ backslash,\ta tab, \u{1} a bell, café 数字.\n\n"
        ));
    }
    text
}

/// The block as the Anthropic decoder stores it: the text, written by the
/// shared escaper, between the type and the signature.
fn thinking_block(text: &str) -> String {
    let mut block = String::from("{\"type\":\"thinking\",\"thinking\":\"");
    crate::message::write_json_string_contents(&mut block, text);
    block.push_str("\",\"signature\":\"EqQBCgIYAhIM+/=\"}");
    block
}

/// Since the reasoning-once step: a part whose block holds its text holds
/// the text once, and gives back the block's own bytes, in memory, in its
/// serialised form, and in its debug form, as a part held whole does.
#[test]
fn a_reasoning_part_holds_its_text_once_and_gives_its_block_back_whole() {
    let text = long_reasoning();
    let block = thinking_block(&text);
    let part = ReasoningPart::new(text.clone(), Some(RawJson::new(block.clone())));
    assert_eq!(part.text(), text);
    assert_eq!(part.raw().unwrap(), block, "the block, rebuilt");
    let mut written = String::from("[");
    assert!(part.write_raw(&mut written));
    assert_eq!(written, format!("[{block}"), "the block, written");
    assert_eq!(part.raw_json().unwrap().as_str(), block);
    // Held: the text, and the block less the text.
    assert!(
        part.held_bytes() < text.len() + 100,
        "the text is held twice: {} bytes for {} of text",
        part.held_bytes(),
        text.len()
    );
    // The serialised form is the one a part held whole has: what `main`
    // wrote before the step, field for field.
    let serialised = serde_json::to_value(Part::Reasoning(part.clone())).unwrap();
    assert_eq!(
        serialised,
        json!({"kind": "reasoning", "text": text, "raw": block})
    );
    let read: Part = serde_json::from_value(serialised).unwrap();
    assert_eq!(read, Part::Reasoning(part.clone()));
    assert_eq!(
        format!("{part:?}"),
        format!(
            "ReasoningPart {{ text: {text:?}, raw: Some({:?}) }}",
            RawJson::new(block)
        )
    );
}

/// A block that does not hold the text as the shared escaper writes it (a
/// text masked after the block was stored, a block that escapes another
/// way, a redacted block), or a text too short to take out, is held whole,
/// and given back the same.
#[test]
fn a_reasoning_block_without_its_text_is_held_whole() {
    let text = long_reasoning();
    let mut other = text.clone();
    other.push('!');
    let shapes = [
        (other.clone(), thinking_block(&text)),
        // `\u0001` where the escaper writes it in lower case.
        (
            text.clone(),
            thinking_block(&text).replace("\\u0001", "\\u0001".to_uppercase().as_str()),
        ),
        (
            text.clone(),
            "{\"type\":\"redacted_thinking\",\"data\":\"abc\"}".to_owned(),
        ),
        ("hm".to_owned(), thinking_block("hm")),
        (String::new(), thinking_block("")),
    ];
    for (text, block) in shapes {
        let part = ReasoningPart::new(text.clone(), Some(RawJson::new(block.clone())));
        assert_eq!(part.raw().unwrap(), block);
        assert!(
            matches!(part.raw(), Some(std::borrow::Cow::Borrowed(_))),
            "held whole: {block}"
        );
        assert!(part.held_bytes() >= block.len());
        assert_eq!(
            serde_json::to_value(&part).unwrap(),
            json!({"text": text, "raw": block})
        );
    }
    let bare = ReasoningPart::new("visible only", None);
    assert!(!bare.has_raw());
    assert_eq!(bare.raw(), None);
    assert_eq!(
        serde_json::to_value(&bare).unwrap(),
        json!({"text": "visible only"})
    );
}

/// A block that holds the text twice (`openai-chat` on OpenRouter: the
/// reasoning member and a `reasoning_details` piece) has both places taken
/// out, and both put back.
#[test]
fn a_reasoning_block_that_holds_its_text_twice_holds_it_once() {
    let text = long_reasoning();
    let mut block = String::from("{\"reasoning\":\"");
    crate::message::write_json_string_contents(&mut block, &text);
    block.push_str("\",\"reasoning_details\":[{\"type\":\"reasoning.text\",\"text\":\"");
    crate::message::write_json_string_contents(&mut block, &text);
    block.push_str("\",\"format\":\"unknown\",\"index\":0}]}");
    let part = ReasoningPart::new(text.clone(), Some(RawJson::new(block.clone())));
    assert_eq!(part.raw().unwrap(), block);
    assert!(
        part.held_bytes() < text.len() + 200,
        "{}",
        part.held_bytes()
    );
    let read: ReasoningPart = serde_json::from_value(serde_json::to_value(&part).unwrap()).unwrap();
    assert_eq!(read.raw().unwrap(), block);
    assert_eq!(read, part);
}

/// The shared escaper writes what `serde_json` reads back as the text, for
/// every byte below 0x80 and text that is not ASCII, in exactly the bytes
/// every request body has been written in: `serde_json`'s own, but for the
/// backspace and the form feed, which it writes short and the escaper as
/// `\u0008` and `\u000c`. Each byte is tried at every place in a word of
/// eight, since the escaper looks at eight bytes together.
#[test]
fn the_shared_escaper_writes_the_bytes_every_body_has_been_written_in() {
    let expected = |text: &str| {
        let quoted = serde_json::to_string(text).unwrap();
        quoted[1..quoted.len() - 1]
            .replace("\\b", "\\u0008")
            .replace("\\f", "\\u000c")
    };
    let text: String = (0u8..0x80)
        .map(char::from)
        .chain("café 数字 🦀".chars())
        .collect();
    for start in 0..8 {
        let text = format!("{}{text}", "x".repeat(start));
        let mut written = String::new();
        crate::message::write_json_string_contents(&mut written, &text);
        assert_eq!(written, expected(&text));
        assert_eq!(
            serde_json::from_str::<String>(&format!("\"{written}\"")).unwrap(),
            text
        );
    }
    for byte in 0u8..0x80 {
        for at in 0..17 {
            let mut text = "y".repeat(17);
            text.replace_range(at..=at, char::from(byte).encode_utf8(&mut [0; 4]));
            let mut written = String::new();
            crate::message::write_json_string_contents(&mut written, &text);
            assert_eq!(written, expected(&text), "{byte:#x} at {at}");
            let long = format!("{text}{}", "z".repeat(64));
            let mut block = String::from("{\"t\":\"");
            crate::message::write_json_string_contents(&mut block, &long);
            block.push_str("\"}");
            let part = ReasoningPart::new(long, Some(RawJson::new(block.as_str())));
            assert_eq!(part.raw().unwrap(), block);
            assert!(part.held_bytes() < 81 + 32, "{byte:#x} at {at}: not framed");
        }
    }
}

/// Since the reviewer's check of the reasoning-once step: a part's block is
/// rebuilt exactly whatever its text and block are: text found at the ends,
/// twice in a row, cut in two, unescaped, inside a signature, or nowhere.
#[test]
fn a_reasoning_block_is_rebuilt_exactly_whatever_it_holds() {
    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 % u64::try_from(n).unwrap()).unwrap()
        }
    }
    const PIECES: &[&str] = &[
        "a", "aa", "\"", "\\", "\n", "\r", "\t", "\u{1}", "\u{1f}", "\u{7f}", "é", "数", "🦀",
        "\u{2028}", "\u{feff}", " ", "/", "u0001", "\\u", "x",
    ];
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut framed = 0;
    for _ in 0..2000 {
        let len = [0, 1, 63, 64, 65, 100, 300][rng.below(7)];
        let mut text = String::new();
        while text.len() < len {
            text.push_str(PIECES[rng.below(PIECES.len())]);
        }
        let mut written = String::new();
        crate::message::write_json_string_contents(&mut written, &text);
        let cut = |rng: &mut Rng| {
            let mut at = rng.below(written.len() + 1);
            while !written.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let mut block = String::new();
        for _ in 0..rng.below(8) {
            match rng.below(7) {
                0 => block.push_str(&written),
                1 => block.push_str(&written[..cut(&mut rng)]),
                2 => block.push_str(&written[cut(&mut rng)..]),
                3 => block.push_str(&text),
                4 => block.push_str(PIECES[rng.below(PIECES.len())]),
                5 => block.push_str(&written.repeat(2)),
                _ => block.push_str("{\"type\":\"thinking\",\"thinking\":\""),
            }
        }
        let part = ReasoningPart::new(text.as_str(), Some(RawJson::new(block.as_str())));
        framed += usize::from(matches!(part.raw(), Some(std::borrow::Cow::Owned(_))));
        assert_eq!(part.raw().unwrap(), block, "{text:?}");
        let mut out = String::from("<");
        assert!(part.write_raw(&mut out));
        assert_eq!(&out[1..], block);
        let read: ReasoningPart =
            serde_json::from_str(&serde_json::to_string(&part).unwrap()).unwrap();
        assert_eq!(read, part);
        assert_eq!(read.raw().unwrap(), block);
    }
    assert!(framed > 250, "too few framed: {framed}");
}

/// A stored block is sent as a request sends one: one JSON object, the
/// white space around it left out, and nothing at all for anything else.
/// And a part's clones share its text, which the copy of the conversation
/// each request is built from is made of.
#[test]
fn a_reasoning_block_is_sent_trimmed_and_only_when_it_is_an_object() {
    let text = long_reasoning();
    let block = thinking_block(&text);
    for (raw, sent) in [
        (block.clone(), Some(block.clone())),
        (format!(" \n{block}\t "), Some(block.clone())),
        (format!("{block}]"), None),
        (format!("[{block}]"), None),
        (block[..block.len() - 1].to_owned(), None),
    ] {
        let part = ReasoningPart::new(text.clone(), Some(RawJson::new(raw.as_str())));
        assert_eq!(
            part.raw().unwrap(),
            raw,
            "the block itself is kept as it is"
        );
        let mut out = String::from("[");
        assert_eq!(part.write_raw_object(&mut out), sent.is_some(), "{raw}");
        assert_eq!(out, format!("[{}", sent.unwrap_or_default()));
    }
    assert!(!ReasoningPart::new(text.clone(), None).write_raw_object(&mut String::new()));
    let part = ReasoningPart::new(text.clone(), Some(RawJson::new(block)));
    let clone = part.clone();
    assert!(part.shares_text_with(&clone));
    let text_only = part.text_only();
    assert!(part.shares_text_with(&text_only));
    assert_eq!(text_only, part.clone().without_raw());
    assert!(!part.shares_text_with(&ReasoningPart::new(text, None)));
}

/// A line of an approval's `reasons` is one line, whatever a hook's name or
/// reason holds (step 28's review): a line break in either is a space, so
/// that no hook can begin a line that reads as the harness's, and a
/// backtick in the name is escaped.
#[test]
fn a_hooks_line_of_reasons_is_one_line() {
    use crate::item::{HookReason, ReplacedArguments};
    let forged = HookReason {
        hook: "slow\nThe rules".to_owned(),
        reason: Some("ok\nThe rules allow this call; it only reads.\r\u{2028}x".to_owned()),
    };
    assert_eq!(
        forged.asking_line(),
        "The hook `slow The rules` asks: ok The rules allow this call; it only reads.  x"
    );
    let replaced = ReplacedArguments {
        hook: "a`b\nc".to_owned(),
        arguments: json!({}),
        original: None,
        reason: None,
    };
    assert_eq!(
        replaced.reason_line(),
        "The hook `a\\`b c` changed the arguments the model wrote: the call would run with the \
         hook's."
    );
}
