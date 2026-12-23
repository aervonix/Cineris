//! Whatever the log accepts, it reads back: values of any shape, nested up
//! to the reader's limit and past it, with `serde_json`'s reserved key
//! anywhere in them (`cineris_base::json`). An entry that could not be read
//! again is refused as it is written, and nothing of the session is lost.

use std::fs;

use cineris_base::Rng as _;
use cineris_base::json::{MAX_READ, RESERVED, Unkept};
use cineris_protocol::ids::SessionId;
use cineris_protocol::message::Part;
use cineris_session::entry::{Body, EntryId, ExtRecord};
use cineris_session::{Log, Session, SessionError};
use cineris_testkit::{SeededRng, cases, nested_json};
use serde_json::{Value, json};

use crate::{World, assistant, tool_result, user};

/// The kinds of entry that keep a value from outside, each with `value` in
/// its place.
fn keeping(value: &Value) -> [Body; 3] {
    let Body::Assistant {
        mut item,
        request_id,
    } = assistant("i_2", "Reading it.", &["c_1"])
    else {
        unreachable!("an assistant's entry");
    };
    for part in &mut item.parts {
        if let Part::ToolCall(call) = part {
            call.arguments = value.clone();
        }
    }
    let Body::ToolResult(mut result) = tool_result("i_3", "c_1") else {
        unreachable!("a result's entry");
    };
    result.payload = Some(value.clone());
    [
        Body::Assistant { item, request_id },
        Body::ToolResult(result),
        Body::Ext(ExtRecord {
            ext: "notes".to_owned(),
            data: value.clone(),
        }),
    ]
}

/// The value `body` keeps.
fn kept(body: &Body) -> &Value {
    match body {
        Body::Assistant { item, .. } => item
            .parts
            .iter()
            .find_map(|part| match part {
                Part::ToolCall(call) => Some(&call.arguments),
                _ => None,
            })
            .expect("a call"),
        // A payload of `null` is no payload.
        Body::ToolResult(result) => result.payload.as_ref().unwrap_or(&Value::Null),
        Body::Ext(record) => &record.data,
        other => panic!("not an entry of these: {other:?}"),
    }
}

/// `inner` in `levels` levels of arrays and objects.
fn within(levels: usize, mut inner: Value, rng: &mut SeededRng) -> Value {
    for _ in 0..levels {
        inner = match rng.below(3) {
            0 => Value::Array(vec![inner]),
            1 => json!({ "a": inner }),
            _ => json!({ "$": 1, "z": inner }),
        };
    }
    inner
}

/// A value nested around the reader's limit more often than not, half of
/// them with the reserved key somewhere.
fn value(rng: &mut SeededRng) -> Value {
    let leaf = cases::pick(
        rng,
        &[
            json!(null),
            json!(-1.5),
            json!("text"),
            json!([]),
            json!({}),
        ],
    )
    .clone();
    let held = match rng.below(6) {
        0 => json!({ RESERVED: leaf }),
        1 => json!({ RESERVED: "{\"b\":1}", "a": leaf }),
        2 => json!({ "a": leaf, RESERVED: nested_json::overflowing(2) }),
        _ => leaf,
    };
    let around = match rng.below(4) {
        0 => rng.below(5),
        _ => 110 + rng.below(25),
    };
    within(around as usize, held, rng)
}

#[test]
fn what_the_log_accepts_it_reads_back_and_the_rest_costs_nothing() {
    let world = World::new("reads_back");
    let number = std::cell::Cell::new(0);
    cases::check("the log reads back what it accepts", 60, value, |value| {
        number.set(number.get() + 1);
        let id = format!("s_{}", number.get());
        let mut session = world.create(&id);
        session.append(None, user("first")).unwrap();
        let mut accepted: Vec<(EntryId, Value)> = Vec::new();
        for body in keeping(value) {
            match session.append(None, body) {
                Ok(entry) => accepted.push((entry, value.clone())),
                Err(SessionError::Unkept(_)) => {}
                Err(other) => return Err(format!("refused for another reason: {other}").into()),
            }
        }
        let last = session.append(None, user("last")).unwrap();
        drop(session);
        reads_back(&world, &id, &accepted, &last)
    });
}

/// Whether the session `id` opens with every entry accepted, their values
/// as they were given, and goes on.
fn reads_back(
    world: &World,
    id: &str,
    accepted: &[(EntryId, Value)],
    last: &EntryId,
) -> cases::Outcome {
    let dir = world.project.session(&SessionId::new(id)).unwrap();
    let (log, report) = Log::open(&dir)?;
    if !report.is_clean() || log.active() != Some(last) {
        return Err(format!("not as it was left: {report:?}").into());
    }
    log.items()?;
    for (entry, value) in accepted {
        let read = log.read(entry)?;
        if kept(&read.body) != value {
            return Err(format!("{entry:?} reads as {:?}", read.body).into());
        }
    }
    drop(log);
    let (mut session, _) = world.resume(id);
    session.append(None, user("more"))?;
    Ok(())
}

/// The limit is of the whole entry: the most levels of each kind are
/// accepted and read back, and one more is refused, saying why, with nothing
/// written.
#[test]
fn an_entry_is_accepted_up_to_the_level_the_reader_takes() {
    let nested = |levels: usize| (0..levels).fold(json!(1), |inner, _| Value::Array(vec![inner]));
    for kind in 0..3 {
        let world = World::new(&format!("levels_{kind}"));
        let mut session = world.create("s_1");
        session.append(None, user("first")).unwrap();
        let log = session.dir().log();
        let most = (1..=MAX_READ)
            .rev()
            .find(|levels| {
                let [a, b, c] = keeping(&nested(*levels));
                let before = fs::read(&log).unwrap();
                match session.append(None, [a, b, c].into_iter().nth(kind).unwrap()) {
                    Ok(_) => true,
                    Err(error) => {
                        assert!(
                            matches!(error, SessionError::Unkept(Unkept::TooDeep(MAX_READ))),
                            "{error}"
                        );
                        assert_eq!(fs::read(&log).unwrap(), before, "something was written");
                        false
                    }
                }
            })
            .expect("some depth is accepted");
        // What the values from outside are held to fits with room to spare.
        assert!(most > cineris_base::json::MAX_LEVELS + 10, "{most}");
        drop(session);
        let dir = world.project.session(&SessionId::new("s_1")).unwrap();
        let (log, report) = Log::open(&dir).unwrap();
        assert!(report.is_clean(), "{report:?}");
        let entries = log.read_branch().unwrap();
        let kept_now = entries.iter().rev().find_map(|entry| match &entry.body {
            body @ (Body::Assistant { .. } | Body::ToolResult(_) | Body::Ext(_)) => {
                Some(kept(body).clone())
            }
            _ => None,
        });
        // A record of an extension is not on the branch.
        if kind < 2 {
            assert_eq!(kept_now, Some(nested(most)));
        }
    }
}

/// A log an earlier build wrote with the reserved key in a call's arguments
/// opens: the key reads under a name no reader trips over, the rest of the
/// arguments as they were, in the session, its items, a fork and what goes
/// on after it.
#[test]
fn a_log_with_the_reserved_key_from_an_earlier_build_opens() {
    let world = World::new("reserved_before");
    let mut session = world.create("s_1");
    session.append(None, user("first")).unwrap();
    let [with_a_mark, ..] =
        keeping(&json!({ "path": "a", "MARK": "{\"b\":1}", "in": [{ "MARK": 2, "z": 3 }] }));
    let call = session.append(None, with_a_mark).unwrap();
    session.append(None, tool_result("i_3", "c_1")).unwrap();
    drop(session);
    let dir = world.project.session(&SessionId::new("s_1")).unwrap();
    // As that build wrote it, the reserved key first of each object's.
    let text = fs::read_to_string(dir.log()).unwrap();
    let before = text.replace("\"MARK\"", &format!("\"{RESERVED}\""));
    assert_eq!(before.matches(RESERVED).count(), 2);
    fs::write(dir.log(), &before).unwrap();

    let shown = format!("{RESERVED} (reserved)");
    let expected = json!({ "path": "a", &shown: "{\"b\":1}", "in": [{ &shown: 2, "z": 3 }] });
    let (log, report) = Log::open(&dir).unwrap();
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(kept(&log.read(&call).unwrap().body), &expected);
    let items = log.items().unwrap();
    assert_eq!(items.len(), 3);
    // What another part reads of it reads.
    let sent = serde_json::to_string(&items).unwrap();
    let read: Vec<cineris_protocol::Item> = serde_json::from_str(&sent).unwrap();
    assert_eq!(read, items);
    drop(log);

    let (mut session, _): (Session, _) = world.resume("s_1");
    session.append(None, user("more")).unwrap();
    let (mut fork, _) = session
        .fork(None, SessionId::new("s_2"), world.options())
        .unwrap();
    fork.append(None, user("and more")).unwrap();
    drop((session, fork));
    for id in ["s_1", "s_2"] {
        let dir = world.project.session(&SessionId::new(id)).unwrap();
        let (log, report) = Log::open(&dir).unwrap();
        assert!(report.is_clean(), "{id}: {report:?}");
        assert!(log.items().unwrap().len() >= 4, "{id}");
    }
}
