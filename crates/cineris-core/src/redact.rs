//! Secrets and the session log (`docs/security.md`, section 4;
//! `docs/architecture/07-sessions-and-context.md`, "Secrets in sessions").
//!
//! The filter itself is `cineris-base`'s [`SecretFilter`]. Here it is fitted
//! to the session store's hook, and the two rules the hook cannot apply by
//! itself are applied:
//!
//! **A provider's own block that holds a secret is never written.** The
//! store's hook does not see `raw` blocks, because a changed byte makes the
//! provider refuse the block on replay. So before an assistant message is
//! stored, each of its raw blocks is looked at ([`for_disk`]). If the
//! filter finds a secret in one, the message is stored as its neutral
//! projection: text and tool calls without their raw blocks, reasoning
//! with its visible text only, provider blocks left out, and no origin, so
//! that no protocol ever takes it for something it can replay raw. The
//! session that is running keeps the message as it arrived and replays it
//! as before; only the disk gets the projection, marked as altered.
//!
//! **After a resume, reasoning that was tied to changed history is not
//! replayed** ([`resumed`]). An entry the filter changed, in its text or as
//! above, is marked in the log. On the providers that tie each reasoning
//! block to everything before it, a block written after such an entry no
//! longer matches the history a resumed session would send, and the
//! provider refuses the request. So from the first marked entry to the end
//! of its context epoch, every assistant message is sent as its neutral
//! projection, as a message from another provider would be.

use std::borrow::Cow;

use cineris_base::SecretFilter;
use cineris_protocol::Item;
use cineris_protocol::Part;
use cineris_protocol::item::AssistantMessageItem;
use cineris_session::{Body, Entry, Redactor};
use serde_json::Value;

/// The core's filter, as the session store's hook. It is read each time:
/// a key the core finds while the session runs is masked from then on.
///
/// It masks what stands behind the escapes of JSON too
/// ([`SecretFilter::redact_escaped`]): any text a session keeps may be JSON
/// or hold some, a call's arguments that could not be read among them.
#[derive(Debug, Clone)]
pub(crate) struct LogRedactor(pub(crate) crate::provider::SharedFilter);

impl Redactor for LogRedactor {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .redact_escaped(text)
    }
}

/// The items of a `session/read` with `redacted`, for an export (since
/// step 25): those still in progress left out, and each of the rest masked
/// by the walk the log's writer uses ([`cineris_session::redact::for_export`])
/// with the filter it uses, its provider blocks dropped. A session kept
/// only in memory, whose items were never written, is masked the same.
/// An assistant message is first made its [`neutral`] projection, as the
/// log stores one whose blocks hold a secret: its provider blocks are not
/// parts an export can show. Returns the items and how many values are
/// masked in them, by the log as it was written or by this pass.
pub(crate) fn for_export(
    items: Vec<Item>,
    incomplete: &[cineris_protocol::ItemId],
    filter: crate::provider::SharedFilter,
) -> (Vec<Item>, u32) {
    let redactor = LogRedactor(filter);
    let masks = |value: &Value| {
        let mut count = 0;
        count_masks(value, &mut count);
        count
    };
    let mut masked = 0usize;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if item
            .id()
            .is_some_and(|id| incomplete.iter().any(|open| open.as_str() == id))
        {
            continue;
        }
        let item = match item {
            Item::AssistantMessage(message) => Item::AssistantMessage(neutral(&message)),
            other => other,
        };
        let Ok(mut value) = serde_json::to_value(&item) else {
            continue;
        };
        // The masks it holds, the log's and this pass's: a logged session
        // reads back masked already.
        cineris_session::redact::for_export(&mut value, &redactor);
        masked += masks(&value);
        // An item that does not read back after masking is left out rather
        // than given unmasked.
        if let Ok(item) = serde_json::from_value::<Item>(value) {
            out.push(item);
        }
    }
    (out, u32::try_from(masked).unwrap_or(u32::MAX))
}

/// Adds to `count` the masks in the strings and the keys of `value`.
fn count_masks(value: &Value, count: &mut usize) {
    match value {
        Value::String(text) => *count += text.matches(cineris_base::redact::MASK).count(),
        Value::Array(items) => items.iter().for_each(|item| count_masks(item, count)),
        Value::Object(fields) => {
            for (key, item) in fields {
                *count += key.matches(cineris_base::redact::MASK).count();
                count_masks(item, count);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Whether the filter finds a secret in one of the message's raw blocks.
fn has_secret_in_raw(filter: &SecretFilter, message: &AssistantMessageItem) -> bool {
    let in_usage = message
        .usage
        .as_ref()
        .and_then(|usage| usage.raw.as_ref())
        .is_some_and(|raw| filter.finds_escaped(raw.as_str()));
    in_usage
        || message.parts.iter().any(|part| {
            let raw = match part {
                Part::Text(text) => text.raw.as_ref().map(|raw| Cow::Borrowed(raw.as_str())),
                Part::ToolCall(call) => call.raw.as_ref().map(|raw| Cow::Borrowed(raw.as_str())),
                // The block as it is written to the log: with the text it
                // holds put back, since the part holds that text once
                // (since the reasoning-once step). A secret in the text is
                // a secret in the block.
                Part::Reasoning(reasoning) => reasoning.raw(),
                Part::ProviderBlock(block) => Some(Cow::Borrowed(block.raw.as_str())),
                _ => None,
            };
            raw.is_some_and(|raw| filter.finds_escaped(&raw))
        })
}

/// The message as a protocol that did not write it is sent it: text and
/// tool calls kept, reasoning without its opaque payload, provider blocks
/// left out, and nothing that says who produced it.
pub(crate) fn neutral(message: &AssistantMessageItem) -> AssistantMessageItem {
    let mut neutral = message.clone();
    neutral.parts = message.parts.iter().filter_map(neutral_part).collect();
    neutral.origin = None;
    if let Some(usage) = &mut neutral.usage {
        usage.raw = None;
    }
    neutral
}

/// One part without the provider's own block: the part's neutral fields,
/// or nothing when the block was all there was to it.
pub(crate) fn neutral_part(part: &Part) -> Option<Part> {
    match part {
        Part::Text(text) => {
            let mut text = text.clone();
            text.raw = None;
            Some(Part::Text(text))
        }
        Part::ToolCall(call) => {
            let mut call = call.clone();
            call.raw = None;
            Some(Part::ToolCall(call))
        }
        // With no payload and nothing to show there is nothing.
        Part::Reasoning(reasoning) => {
            (!reasoning.text().is_empty()).then(|| Part::Reasoning(reasoning.text_only()))
        }
        Part::ProviderBlock(_) => None,
        other => Some(other.clone()),
    }
}

/// Whether the message has anything a protocol would replay raw.
fn is_replayable(message: &AssistantMessageItem) -> bool {
    message.origin.is_some()
        && message.parts.iter().any(|part| match part {
            Part::Text(text) => text.raw.is_some(),
            Part::ToolCall(call) => call.raw.is_some(),
            Part::Reasoning(reasoning) => reasoning.has_raw(),
            Part::ProviderBlock(_) => true,
            _ => false,
        })
}

/// What `item` is stored as, when that is not the item itself: an
/// assistant message with a secret in one of its raw blocks, as its
/// neutral projection. `None` for every other item, which is stored as it
/// is (its text still passes the store's hook).
pub(crate) fn for_disk(filter: &SecretFilter, item: &Item) -> Option<Item> {
    match item {
        Item::AssistantMessage(message) if has_secret_in_raw(filter, message) => {
            Some(Item::AssistantMessage(neutral(message)))
        }
        _ => None,
    }
}

/// The items of a resumed session's active branch, as they may be sent.
#[derive(Debug, Default)]
pub(crate) struct Resumed {
    /// The items, in order.
    pub(crate) items: Vec<Item>,
    /// How many assistant messages lost what would have been replayed raw,
    /// because the log before them is not what the model was sent.
    pub(crate) projected: usize,
}

/// Reads the items out of a branch's entries. From the first item entry
/// that is marked as altered to the end of its context epoch, an assistant
/// message is given as its neutral projection.
///
/// - **Only an item counts.** A record the model is never sent (`plan`,
///   `lease`, `outcome`, `base`) can be marked when the filter masked
///   something in it, and changes nothing the model was sent.
/// - **A summary begins a new history:** the mark is then set again from
///   what that history holds, which is the summary itself and the turns it
///   did not cover (those after its `covers_through`, replayed after it). A
///   summary the filter masked something in, or a marked turn it replays,
///   marks what follows; otherwise nothing before the summary does.
/// - **An epoch that began a new prefix ends the mark** (`start`,
///   `resume`): what follows it was produced against the history as the
///   log holds it. One begun by a change of model keeps the history and its
///   prefix, and one begun by a compaction follows its summary, so the
///   mark goes on through both, and through an epoch of a reason this
///   build does not know.
pub(crate) fn resumed(entries: &[Entry]) -> Resumed {
    let mut resumed = Resumed::default();
    let mut altered = false;
    // The items of the history the last summary left, the summary first:
    // their ids, whether each is marked, and whether it is a summary. A
    // summary's history is the summary, then what the history before it
    // held after the item it covers through, as the loop replays it.
    let mut held: Vec<(String, bool, bool)> = Vec::new();
    for entry in entries {
        match &entry.body {
            Body::Summary { item, .. } => {
                // From the end, as the loop reads it (`held_after_summaries`
                // in `cineris-agent`): an old log can hold an id twice.
                let after = item
                    .covers_through
                    .as_ref()
                    .and_then(|through| held.iter().rposition(|(id, _, _)| id == through.as_str()));
                let kept: Vec<(String, bool, bool)> = after.map_or_else(Vec::new, |after| {
                    held[after + 1..]
                        .iter()
                        .filter(|(_, _, summary)| !summary)
                        .cloned()
                        .collect()
                });
                let replayed_marked = kept.iter().any(|(_, marked, _)| *marked);
                altered = entry.redacted || replayed_marked;
                held = std::iter::once((item.id.as_str().to_owned(), entry.redacted, true))
                    .chain(kept)
                    .collect();
            }
            Body::Epoch(epoch) if matches!(epoch.reason.as_deref(), Some("start" | "resume")) => {
                altered = false;
            }
            _ => {}
        }
        if let Some(item) = entry.body.as_item()
            && !matches!(entry.body, Body::Summary { .. })
        {
            altered |= entry.redacted;
            held.push((
                item.id().unwrap_or_default().to_owned(),
                entry.redacted,
                false,
            ));
        }
        let Some(item) = entry.body.as_item() else {
            continue;
        };
        match item {
            Item::AssistantMessage(message) if altered && is_replayable(&message) => {
                resumed.projected += 1;
                resumed
                    .items
                    .push(Item::AssistantMessage(neutral(&message)));
            }
            item => resumed.items.push(item),
        }
    }
    resumed
}

#[cfg(test)]
mod tests {
    use cineris_base::Secret;
    use cineris_protocol::ids::{ItemId, RawJson};
    use cineris_protocol::message::{
        Origin, ProviderBlockPart, ReasoningPart, TextPart, ToolCallPart,
    };
    use cineris_protocol::{CallId, ModelId, ProviderId};
    use serde_json::json;

    use super::*;

    const KEY: &str = "cineris-raw-test-key-55aa";

    fn filter() -> SecretFilter {
        SecretFilter::new().with_value(&Secret::new(KEY))
    }

    /// What an export reads: the items in progress left out, the rest
    /// masked by the log's walk, and no provider block, even one with no
    /// secret in it (step 25).
    #[test]
    fn an_export_leaves_out_what_runs_masks_the_rest_and_drops_every_raw_block() {
        let shared: crate::provider::SharedFilter =
            std::sync::Arc::new(std::sync::RwLock::new(filter()));
        let mut done = message(r#"{"type":"thinking","signature":"sig"}"#);
        if let Part::Text(text) = &mut done.parts[2] {
            text.text = format!("the key is {KEY}");
        }
        let mut running = message(r#"{"type":"thinking","signature":"sig"}"#);
        running.id = ItemId::new("i_3");
        let (items, masked) = for_export(
            vec![
                Item::AssistantMessage(done),
                Item::AssistantMessage(running),
            ],
            &[ItemId::new("i_3")],
            shared,
        );
        assert_eq!(items.len(), 1, "the item in progress is left out");
        let text = serde_json::to_string(&items).unwrap();
        assert!(!text.contains(KEY), "{text}");
        assert!(!text.contains("\"raw\""), "{text}");
        assert!(text.contains("the key is [redacted]"), "{text}");
        assert_eq!(masked, 1);
    }

    fn message(reasoning_raw: &str) -> AssistantMessageItem {
        AssistantMessageItem {
            id: ItemId::new("i_2"),
            parts: vec![
                Part::Reasoning(ReasoningPart::new(
                    "thinking it over".to_owned(),
                    Some(RawJson::new(reasoning_raw)),
                )),
                Part::Reasoning(ReasoningPart::new(
                    String::new(),
                    Some(RawJson::new(
                        r#"{"type":"redacted_thinking","data":"AAAA"}"#,
                    )),
                )),
                Part::Text(TextPart {
                    text: "Running it.".to_owned(),
                    raw: Some(RawJson::new(r#"{"type":"text","text":"Running it."}"#)),
                }),
                Part::ToolCall(ToolCallPart {
                    id: CallId::new("c1"),
                    name: "shell".to_owned(),
                    arguments: json!({"command": "ls"}),
                    raw: Some(RawJson::new(r#"{"type":"tool_use","id":"c1"}"#)),
                }),
                Part::ProviderBlock(ProviderBlockPart {
                    block_type: Some("server_tool_use".to_owned()),
                    raw: RawJson::new(r#"{"type":"server_tool_use"}"#),
                }),
            ],
            stop_reason: Some(cineris_protocol::StopReason::ToolCalls),
            raw_stop: None,
            stop_detail: None,
            truncated: false,
            origin: Some(Origin {
                protocol: "anthropic-messages".to_owned(),
                provider: ProviderId::new("anthropic"),
                model: ModelId::new("claude-opus-5-5"),
                account_scope: None,
            }),
            usage: None,
            error: None,
            created_at: None,
        }
    }

    /// A provider's block is JSON text. A key in it stands after a written
    /// out line break, or is written with escapes all through, and is a key
    /// all the same.
    #[test]
    fn a_secret_behind_the_escapes_of_a_raw_block_is_found() {
        // In a known format, so that only its shape gives it away.
        const TOKEN: &str = "ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8";
        let known = filter();
        let unknown = SecretFilter::new();
        let after_break = serde_json::to_string(
            &json!({"type": "thinking", "thinking": format!("Found in .env:\n{TOKEN}\tand more")}),
        )
        .unwrap();
        assert!(after_break.contains("\\nghp_"), "{after_break}");
        // Every character of the harness's own key as a `\u` escape.
        let spelled: String = KEY
            .chars()
            .map(|c| format!("\\u{:04x}", c as u32))
            .collect();
        let escaped_value = format!("{{\"type\":\"thinking\",\"thinking\":\"{spelled}\"}}");
        assert!(!escaped_value.contains(KEY));
        // And one as an object's key.
        let as_a_key = format!("{{\"note\\n{TOKEN}\":1}}");
        for (filter, raw) in [
            (&unknown, after_break.as_str()),
            (&known, escaped_value.as_str()),
            (&unknown, as_a_key.as_str()),
        ] {
            let stored = for_disk(filter, &Item::AssistantMessage(message(raw)));
            assert!(stored.is_some(), "kept as it was: {raw}");
        }
        // A block with escapes and no secret is kept.
        let clean = r#"{"type":"thinking","thinking":"line one\nline two \u00e9"}"#;
        assert!(for_disk(&known, &Item::AssistantMessage(message(clean))).is_none());
    }

    /// Every character of the harness's own key as a `\u` escape.
    fn spelled() -> String {
        KEY.chars()
            .map(|c| format!("\\u{:04x}", c as u32))
            .collect()
    }

    /// A key spelled with escapes is found however deep the block nests, and
    /// behind JSON written in a string of the block's; and a block that nests
    /// as deep with nothing to hide is kept, so that it is replayed.
    #[test]
    fn a_secret_behind_escapes_is_found_however_deep_the_block_is() {
        let deep = |inner: &str| {
            format!(
                r#"{{"type":"later","more":{}{inner}{}}}"#,
                "[".repeat(300),
                "]".repeat(300)
            )
        };
        let in_a_string = Value::String(format!(r#"{{"key":"{}"}}"#, spelled())).to_string();
        for raw in [
            deep(&format!("\"{}\"", spelled())),
            deep(&in_a_string),
            format!(r#"{{"type":"function","arguments":{in_a_string}}}"#),
        ] {
            assert!(!raw.contains(KEY));
            let stored = for_disk(&filter(), &Item::AssistantMessage(message(&raw)));
            assert!(stored.is_some(), "kept as it was: {raw}");
        }
        for clean in [
            deep(r#""line one\nline two \u00e9 \ud83d""#),
            format!(r#"{{"path":{}}}"#, json!(r"D:\work\new\table\\server")),
        ] {
            let stored = for_disk(&filter(), &Item::AssistantMessage(message(&clean)));
            assert!(stored.is_none(), "not kept: {clean}");
        }
    }

    /// Arguments that could not be read are kept as the model's text: a key
    /// spelled with escapes in it is masked where it stands, in the log and
    /// in an export of a session that was never stored.
    #[test]
    fn a_secret_behind_the_escapes_of_arguments_kept_as_text_is_masked() {
        let shared: crate::provider::SharedFilter =
            std::sync::Arc::new(std::sync::RwLock::new(filter()));
        let cut_short = format!(r#"{{"command":"echo {}"#, spelled());
        let masked = r#"{"command":"echo [redacted]"#;
        assert_eq!(LogRedactor(shared.clone()).redact(&cut_short), masked);
        let mut message = message(r#"{"type":"thinking","thinking":"x"}"#);
        for part in &mut message.parts {
            if let Part::ToolCall(call) = part {
                call.arguments = Value::String(cut_short.clone());
            }
        }
        let (items, count) = for_export(vec![Item::AssistantMessage(message)], &[], shared);
        let text = serde_json::to_string(&items).unwrap();
        assert!(text.contains(&json!(masked).to_string()), "{text}");
        assert_eq!(count, 1);
    }

    #[test]
    fn a_message_with_a_secret_in_a_raw_block_is_stored_as_its_neutral_projection() {
        let filter = filter();
        let clean = message(r#"{"type":"thinking","thinking":"x","signature":"sig"}"#);
        assert!(for_disk(&filter, &Item::AssistantMessage(clean)).is_none());

        let leaking = message(&format!(
            r#"{{"type":"thinking","thinking":"the key is {KEY}","signature":"sig"}}"#
        ));
        let Some(Item::AssistantMessage(stored)) =
            for_disk(&filter, &Item::AssistantMessage(leaking))
        else {
            panic!("it was not altered");
        };
        // Nothing raw is left, anywhere, and nothing says who wrote it.
        let text = serde_json::to_string(&stored).unwrap();
        assert!(!text.contains(KEY), "{text}");
        assert!(!text.contains("\"raw\""), "{text}");
        assert!(stored.origin.is_none());
        // Text and tool calls carry over; reasoning keeps what it showed;
        // the reasoning with nothing to show and the provider block go.
        let kinds: Vec<&str> = stored
            .parts
            .iter()
            .map(|part| match part {
                Part::Text(_) => "text",
                Part::ToolCall(_) => "tool_call",
                Part::Reasoning(_) => "reasoning",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["reasoning", "text", "tool_call"]);
        assert!(!is_replayable(&stored));
    }

    /// Since the reasoning-once step a reasoning part holds its text once,
    /// and its block without it. The block the log is written with has the
    /// text back in it, and the store's hook does not look inside a block:
    /// so a secret in the text alone is a secret in the block, and the
    /// message is stored as its projection.
    #[test]
    fn a_secret_in_the_text_a_reasoning_block_holds_counts() {
        let filter = filter();
        let text = format!(
            "{}The key is {KEY}, and I should not repeat it.",
            "Long. ".repeat(20)
        );
        let mut block = String::from(r#"{"type":"thinking","thinking":""#);
        cineris_protocol::message::write_json_string_contents(&mut block, &text);
        block.push_str(r#"","signature":"sig"}"#);
        let mut message = message(r#"{"type":"thinking"}"#);
        message.parts[0] = Part::Reasoning(ReasoningPart::new(
            text.as_str(),
            Some(RawJson::new(block.as_str())),
        ));
        // Held once: the key is in the text, and not in what the part holds
        // beside it.
        let Part::Reasoning(part) = &message.parts[0] else {
            unreachable!()
        };
        assert!(
            part.held_bytes() < text.len() + 128,
            "the text is held twice"
        );
        assert_eq!(part.raw().unwrap(), block);
        let Some(Item::AssistantMessage(stored)) =
            for_disk(&filter, &Item::AssistantMessage(message))
        else {
            panic!("a block with the key in it would be written to disk");
        };
        assert!(!serde_json::to_string(&stored).unwrap().contains("\"raw\""));
    }

    #[test]
    fn a_secret_in_any_kind_of_raw_block_counts() {
        let filter = filter();
        let leak = RawJson::new(format!(r#"{{"x":"{KEY}"}}"#));
        for index in 0..5 {
            let mut message = message(r#"{"type":"thinking"}"#);
            match &mut message.parts[index] {
                Part::Text(part) => part.raw = Some(leak.clone()),
                Part::ToolCall(part) => part.raw = Some(leak.clone()),
                Part::Reasoning(part) => {
                    *part = ReasoningPart::new(part.text(), Some(leak.clone()))
                }
                Part::ProviderBlock(part) => part.raw = leak.clone(),
                _ => unreachable!(),
            }
            assert!(
                for_disk(&filter, &Item::AssistantMessage(message)).is_some(),
                "part {index}"
            );
        }
        // A key in a well-known format counts as the harness's own does.
        let message = message(r#"{"thinking":"ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8"}"#);
        assert!(for_disk(&filter, &Item::AssistantMessage(message)).is_some());
    }

    mod resumed_marks {
        use cineris_protocol::Timestamp;
        use cineris_protocol::item::{SummaryItem, UserMessageItem};
        use cineris_session::EntryId;
        use cineris_session::entry::{Epoch, PlanRecord};

        use super::*;

        fn entry(number: u32, body: Body, redacted: bool) -> Entry {
            Entry {
                id: EntryId::new(format!("e_{number:04}")),
                parent: None,
                ts: Timestamp::from("2026-11-14T00:00:00Z"),
                turn: None,
                redacted,
                body,
            }
        }

        fn user(number: u32, redacted: bool) -> Entry {
            entry(
                number,
                Body::User(UserMessageItem {
                    id: ItemId::new(format!("i_{number}")),
                    parts: vec![Part::text("go")],
                    delivery: None,
                    command: None,
                    created_at: None,
                }),
                redacted,
            )
        }

        fn answer(number: u32) -> Entry {
            let mut item = message(r#"{"type":"thinking","signature":"s"}"#);
            item.id = ItemId::new(format!("i_{number}"));
            entry(
                number,
                Body::Assistant {
                    item,
                    request_id: None,
                },
                false,
            )
        }

        fn epoch(number: u32, reason: &str) -> Entry {
            entry(
                number,
                Body::Epoch(Epoch {
                    provider: ProviderId::new("anthropic"),
                    protocol: "anthropic-messages".to_owned(),
                    model: ModelId::new("claude-opus-5-5"),
                    effort: None,
                    system: "s".to_owned(),
                    tools: Vec::new(),
                    hash: Epoch::hash_of("s", &[]),
                    reason: Some(reason.to_owned()),
                    base: None,
                    instructions: Vec::new(),
                    profile: None,
                    index: None,
                    texts: Vec::new(),
                    variants: std::collections::BTreeMap::new(),
                }),
                false,
            )
        }

        /// Which assistant messages keep what is replayed raw.
        fn raw(entries: &[Entry]) -> Vec<bool> {
            resumed(entries)
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::AssistantMessage(message) => Some(message.origin.is_some()),
                    _ => None,
                })
                .collect()
        }

        #[test]
        fn a_summary_ends_the_mark_and_a_mark_after_it_begins_again() {
            let summary = entry(
                4,
                Body::Summary {
                    item: SummaryItem {
                        id: ItemId::new("i_4"),
                        text: "The summary.".to_owned(),
                        covers_through: None,
                        usage: None,
                        created_at: None,
                    },
                    carried: Value::Null,
                },
                false,
            );
            let entries = [
                user(1, true),
                answer(2),
                answer(3),
                summary,
                answer(5),
                user(6, true),
                answer(7),
            ];
            assert_eq!(raw(&entries), [false, false, true, false]);
            assert_eq!(resumed(&entries).projected, 3);
        }

        #[test]
        fn only_an_item_marks() {
            let plan = entry(
                1,
                Body::Plan(PlanRecord {
                    plan: cineris_protocol::Plan::default(),
                }),
                true,
            );
            assert_eq!(raw(&[plan, user(2, false), answer(3)]), [true]);
        }

        #[test]
        fn an_epoch_of_a_new_prefix_ends_the_mark_and_others_carry_it() {
            for reason in ["model", "compaction", "later"] {
                assert_eq!(
                    raw(&[user(1, true), epoch(2, reason), answer(3)]),
                    [false],
                    "{reason}"
                );
            }
            for reason in ["start", "resume"] {
                assert_eq!(
                    raw(&[user(1, true), epoch(2, reason), answer(3)]),
                    [true],
                    "{reason}"
                );
            }
        }

        fn summary_entry(number: u32, covers_through: Option<&str>, redacted: bool) -> Entry {
            entry(
                number,
                Body::Summary {
                    item: SummaryItem {
                        id: ItemId::new(format!("i_{number}")),
                        text: "The summary.".to_owned(),
                        covers_through: covers_through.map(ItemId::new),
                        usage: None,
                        created_at: None,
                    },
                    carried: Value::Null,
                },
                redacted,
            )
        }

        /// A log written before every notice had an id of its own holds
        /// the core's notice of a change from outside twice under one id.
        /// A summary that covers through the second covers the masked turn
        /// between them, which marks nothing after it (the review of step
        /// 15, its second note: the first match replayed it).
        #[test]
        fn a_summary_covering_an_id_the_log_holds_twice_covers_the_last_of_them() {
            let outside = |number: u32| {
                entry(
                    number,
                    Body::Notice(cineris_protocol::item::NoticeItem {
                        id: ItemId::new("outside-change"),
                        source: cineris_protocol::item::NoticeSource::Harness,
                        text: "A protected path changed.".to_owned(),
                        created_at: None,
                    }),
                    false,
                )
            };
            let entries = [
                user(1, false),
                answer(2),
                outside(3),
                user(4, true),
                answer(5),
                outside(6),
                summary_entry(7, Some("outside-change"), false),
                epoch(8, "compaction"),
                answer(9),
            ];
            assert_eq!(raw(&entries), [true, false, true]);
        }

        #[test]
        fn a_second_summary_holds_what_the_first_replayed_and_not_the_first() {
            // The first summary was masked; the second covers the turn it
            // replayed, so its history holds neither, and nothing marks it.
            let entries = [
                user(1, false),
                answer(2),
                user(3, false),
                answer(4),
                summary_entry(5, Some("i_2"), true),
                epoch(6, "compaction"),
                summary_entry(7, Some("i_4"), false),
                epoch(8, "compaction"),
                answer(9),
            ];
            assert_eq!(raw(&entries), [true, true, true]);
            // A masked turn the first replayed, which the second replays
            // again because it covers only the first summary: it marks.
            let entries = [
                user(1, false),
                answer(2),
                user(3, true),
                answer(4),
                summary_entry(5, Some("i_2"), false),
                epoch(6, "compaction"),
                summary_entry(7, Some("i_5"), false),
                epoch(8, "compaction"),
                answer(9),
            ];
            assert_eq!(raw(&entries), [true, false, false]);
        }

        #[test]
        fn a_masked_summary_or_a_masked_turn_it_replays_marks_what_follows() {
            // The summary itself was masked (the user's last message held a
            // key), and the compaction's epoch follows it.
            let masked = [
                user(1, false),
                answer(2),
                summary_entry(3, None, true),
                epoch(4, "compaction"),
                answer(5),
            ];
            assert_eq!(raw(&masked), [true, false]);
            // A turn after `covers_through` is replayed after the summary:
            // its mark goes on into the new history.
            let replayed = [
                user(1, false),
                answer(2),
                user(3, true),
                answer(4),
                summary_entry(5, Some("i_2"), false),
                epoch(6, "compaction"),
                answer(7),
            ];
            assert_eq!(raw(&replayed), [true, false, false]);
            // A mark among the turns the summary covers does not.
            let covered = [
                user(1, true),
                answer(2),
                summary_entry(3, Some("i_2"), false),
                epoch(4, "compaction"),
                answer(5),
            ];
            assert_eq!(raw(&covered), [false, true]);
        }
    }
}
