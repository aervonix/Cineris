//! JSON values from outside that the harness keeps: which it takes, and how
//! it reads them back.
//!
//! `serde_json`, with its `raw_value` feature on as the shipped binary has
//! it, takes an object whose first key is [`RESERVED`] for the JSON text its
//! value holds. It looks at the first key only, and writes an object's keys
//! in order, `$` before every letter: so an object with that key anywhere
//! reads as it is written, and what is written from it does not read back.
//! It also reads 128 levels at most, and what the harness keeps a value in
//! (an entry of the log, an event) takes some of them.
//!
//! So a value is looked at once, where it comes in ([`take`], [`check_kept`]),
//! and refused with a word on what is wrong: a tool call's arguments, what an
//! extension gives or stores, a tool a server offers. The session log looks
//! again at each entry it writes, whole, and reads its lines with
//! [`read_line`], which knows no reserved key, so that a log written before
//! this opens.

use std::fmt;

use serde::de::{DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

/// The most levels of arrays and objects in a value from outside: what is
/// left of the reader's 128 is for what the value is kept and sent in.
pub const MAX_LEVELS: usize = 100;

/// The most levels `serde_json` reads.
pub const MAX_READ: usize = 127;

/// The key `serde_json` keeps for itself.
pub const RESERVED: &str = "$serde_json::private::RawValue";

/// What [`read_line`] calls [`RESERVED`] in a line written before it was refused:
/// a name every reader takes as any other.
const RESERVED_SHOWN: &str = "$serde_json::private::RawValue (reserved)";

/// Why a value is not one the harness keeps, as the rest of a sentence that
/// begins with what the value is ("it …").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unkept {
    /// It has more levels than this many.
    TooDeep(usize),
    /// An object in it has the key [`RESERVED`].
    Reserved,
}

impl fmt::Display for Unkept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooDeep(levels) => write!(f, "is nested more than {levels} levels deep"),
            Self::Reserved => write!(f, "has the key `{RESERVED}`, which is reserved"),
        }
    }
}

impl std::error::Error for Unkept {}

/// Whether the harness keeps the value that `value` holds within `around`
/// levels of its own (a hook's answer has its `arguments` in one, and a
/// value that is none but itself is in none): at most [`MAX_LEVELS`] levels
/// of arrays and objects, and no object with the key [`RESERVED`].
///
/// # Errors
///
/// What is wrong with it.
pub fn check_kept(value: &Value, around: usize) -> Result<(), Unkept> {
    check(value, MAX_LEVELS + around).map_err(|unkept| match unkept {
        Unkept::TooDeep(_) => Unkept::TooDeep(MAX_LEVELS),
        Unkept::Reserved => Unkept::Reserved,
    })
}

/// Whether `value` has at most `levels` levels of arrays and objects, and
/// no object with the key [`RESERVED`].
///
/// # Errors
///
/// What is wrong with it.
pub fn check(value: &Value, levels: usize) -> Result<(), Unkept> {
    let mut held: Vec<(&Value, usize)> = vec![(value, 1)];
    while let Some((value, level)) = held.pop() {
        match value {
            Value::Array(_) | Value::Object(_) if level > levels => {
                return Err(Unkept::TooDeep(levels));
            }
            Value::Array(items) => held.extend(items.iter().map(|item| (item, level + 1))),
            Value::Object(fields) => {
                if fields.contains_key(RESERVED) {
                    return Err(Unkept::Reserved);
                }
                held.extend(fields.values().map(|item| (item, level + 1)));
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }
    Ok(())
}

/// Why a text from outside is not a value the harness keeps, as the rest of
/// a sentence that begins with what the text is.
#[derive(Debug)]
pub enum NotTaken {
    /// It is not one JSON value.
    NotJson(serde_json::Error),
    /// It is one that is not kept.
    Unkept(Unkept),
}

impl fmt::Display for NotTaken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotJson(error) => write!(f, "is not valid JSON ({error})"),
            Self::Unkept(unkept) => unkept.fmt(f),
        }
    }
}

impl std::error::Error for NotTaken {}

/// Reads a value from outside that the harness is to keep, or one that
/// holds such a value within `around` levels of its own ([`check_kept`]).
///
/// # Errors
///
/// What is wrong with it.
pub fn take(text: &[u8], around: usize) -> Result<Value, NotTaken> {
    let value = read(text, How::AsWritten).map_err(|error| {
        // Past what the reader takes at all, it is as deep as past what the
        // harness takes. Its errors have no kind of their own for this.
        if error.to_string().starts_with("recursion limit exceeded") {
            NotTaken::Unkept(Unkept::TooDeep(MAX_LEVELS))
        } else {
            NotTaken::NotJson(error)
        }
    })?;
    check_kept(&value, around).map_err(NotTaken::Unkept)?;
    Ok(value)
}

/// Reads one line of the harness's own, which a build that did not refuse
/// [`RESERVED`] may have written: the key is given back as
/// `$serde_json::private::RawValue (reserved)`, which no reader trips over.
///
/// # Errors
///
/// When it is not one JSON value of at most [`MAX_READ`] levels.
pub fn read_line(line: &[u8]) -> Result<Value, serde_json::Error> {
    read(line, How::Renamed)
}

/// Reads one JSON value in which no object, at any depth, holds a key twice:
/// a reader that takes the first of two and one that takes the last would
/// see two values.
///
/// # Errors
///
/// When it is not one JSON value, or an object in it holds a key twice.
pub fn read_strictly(text: &[u8]) -> Result<Value, serde_json::Error> {
    read(text, How::Strictly)
}

fn read(text: &[u8], how: How) -> Result<Value, serde_json::Error> {
    let mut reader = serde_json::Deserializer::from_slice(text);
    let value = Reader(how).deserialize(&mut reader)?;
    reader.end()?;
    Ok(value)
}

/// How an object's keys are read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// As they are; the last of two that are the same counts, as
    /// `serde_json` reads them.
    AsWritten,
    /// The same, with [`RESERVED`] as [`RESERVED_SHOWN`].
    Renamed,
    /// As they are; two that are the same are an error.
    Strictly,
}

/// Reads one JSON value of any kind, with no key of its own.
#[derive(Clone, Copy)]
struct Reader(How);

impl<'de> DeserializeSeed<'de> for Reader {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Reader {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("a number JSON cannot hold"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element_seed(self)? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(mut key) = map.next_key::<String>()? {
            match self.0 {
                How::Strictly if object.contains_key(&key) => {
                    return Err(A::Error::custom(format_args!(
                        "the key `{}` is given twice",
                        crate::in_code(crate::text::truncate_bytes(&key, 40))
                    )));
                }
                How::Renamed if key == RESERVED => RESERVED_SHOWN.clone_into(&mut key),
                _ => {}
            }
            object.insert(key, map.next_value_seed(self)?);
        }
        Ok(Value::Object(object))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn nested(levels: usize) -> Value {
        (0..levels).fold(json!(1), |inner, level| {
            if level % 2 == 0 {
                Value::Array(vec![inner])
            } else {
                json!({ "a": inner })
            }
        })
    }

    #[test]
    fn a_value_is_kept_up_to_its_levels_and_without_the_reserved_key() {
        for levels in [1, 2, MAX_LEVELS, MAX_READ] {
            assert_eq!(check(&nested(levels), levels), Ok(()));
            assert_eq!(
                check(&nested(levels + 1), levels),
                Err(Unkept::TooDeep(levels))
            );
        }
        // A scalar has no level of its own.
        assert_eq!(check(&json!("text"), 0), Ok(()));
        // The reserved key, first or not, and at any depth; as a text or as
        // part of a longer key it is nothing.
        for held in [
            json!({ RESERVED: "1" }),
            json!({ "a": 1, RESERVED: null }),
            json!([{ "a": [{ "b": 1, RESERVED: {} }] }]),
        ] {
            assert_eq!(check(&held, MAX_LEVELS), Err(Unkept::Reserved), "{held}");
        }
        assert_eq!(
            check(&json!({ "a": RESERVED, RESERVED_SHOWN: 1 }), MAX_LEVELS),
            Ok(())
        );
    }

    #[test]
    fn what_is_wrong_is_said() {
        assert_eq!(
            Unkept::TooDeep(MAX_LEVELS).to_string(),
            "is nested more than 100 levels deep"
        );
        assert_eq!(
            Unkept::Reserved.to_string(),
            "has the key `$serde_json::private::RawValue`, which is reserved"
        );
    }

    /// The most levels the reader takes is the constant, for both readers.
    #[test]
    fn a_value_reads_back_at_the_most_levels_and_not_past_them() {
        for (levels, reads) in [(MAX_READ, true), (MAX_READ + 1, false)] {
            let text = nested(levels).to_string();
            assert_eq!(read_line(text.as_bytes()).is_ok(), reads);
            assert_eq!(read_strictly(text.as_bytes()).is_ok(), reads);
            assert_eq!(serde_json::from_str::<Value>(&text).is_ok(), reads);
        }
    }

    /// Every kind of value reads as `serde_json` reads it, and the reserved
    /// key under a name every reader takes.
    #[test]
    fn a_line_reads_as_it_is_written_with_the_reserved_key_renamed() {
        let text = r#" {"a":[1,-2,3.5,18446744073709551615,true,null,"\u00e9"],"b":{},"a":[]} "#;
        assert_eq!(
            read_line(text.as_bytes()).unwrap(),
            serde_json::from_str::<Value>(text).unwrap()
        );
        let held = json!({ "path": "a", "in": [{ RESERVED: "{\"b\":2}", "z": 1 }], RESERVED: "1" });
        let given = read_line(held.to_string().as_bytes()).unwrap();
        assert_eq!(
            given,
            json!({ "path": "a", "in": [{ RESERVED_SHOWN: "{\"b\":2}", "z": 1 }], RESERVED_SHOWN: "1" })
        );
        assert_eq!(check(&given, MAX_LEVELS), Ok(()));
        for not_one in ["", "{", "1 2", "{} x"] {
            assert!(read_line(not_one.as_bytes()).is_err(), "{not_one}");
        }
    }

    #[test]
    fn a_strict_reader_refuses_a_key_given_twice_and_says_when_more_follows() {
        let twice = read_strictly(br#"{"a":{"b":1,"b":2}}"#).unwrap_err();
        assert!(
            twice.to_string().contains("the key `b` is given twice"),
            "{twice}"
        );
        assert!(read_strictly(b"[1] [2]").is_err());
        assert_eq!(read_strictly(b" [1] ").unwrap(), json!([1]));
        let held = json!({ RESERVED: "1" });
        assert_eq!(read_strictly(held.to_string().as_bytes()).unwrap(), held);
    }

    /// A text is taken up to the most levels, and what is wrong with one
    /// that is not is said the same way however deep it is.
    #[test]
    fn a_text_is_taken_or_what_is_wrong_with_it_is_said() {
        let value = nested(MAX_LEVELS);
        assert_eq!(take(value.to_string().as_bytes(), 0).unwrap(), value);
        for levels in [MAX_LEVELS + 1, MAX_READ, MAX_READ + 1, 100_000] {
            let text = format!("{}{}", "[".repeat(levels), "]".repeat(levels));
            assert_eq!(
                take(text.as_bytes(), 0).unwrap_err().to_string(),
                "is nested more than 100 levels deep",
                "{levels}"
            );
        }
        for held in [json!({ RESERVED: "1" }), json!({ "a": 1, RESERVED: "1" })] {
            assert!(matches!(
                take(held.to_string().as_bytes(), 0),
                Err(NotTaken::Unkept(Unkept::Reserved))
            ));
        }
        let told = take(b"{\"path\": ", 0).unwrap_err().to_string();
        assert!(told.starts_with("is not valid JSON (EOF"), "{told}");
        // Within a level that is not its own, it has all of its own.
        for (levels, taken) in [(MAX_LEVELS + 1, true), (MAX_LEVELS + 2, false)] {
            let text = nested(levels).to_string();
            assert_eq!(take(text.as_bytes(), 1).is_ok(), taken, "{levels}");
        }
        // The last of two counts, as `serde_json` has it.
        assert_eq!(take(br#"{"a":1,"a":2}"#, 0).unwrap(), json!({ "a": 2 }));
    }
}
