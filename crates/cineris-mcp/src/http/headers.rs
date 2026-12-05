//! The headers a modern request carries besides its body: `Mcp-Method`,
//! `Mcp-Name`, and `Mcp-Param-*` from a tool's `x-mcp-header` annotations
//! (the specification's Streamable HTTP page of `2026-07-28`; the
//! research notes' sections 2.4 and 2.10).
//!
//! A value is sent as it is when it is printable ASCII with no white space
//! at either end; otherwise, and when it looks like the sentinel itself, as
//! `=?base64?<the base64 of its UTF-8>?=`.
//!
//! A tool whose annotations break the rules is left out of the listing, as
//! the specification requires of a client over HTTP: each must be a token
//! (RFC 9110), unique in any case, on a property of type `string`,
//! `integer` or `boolean`, reached from the schema's root through
//! `properties` alone.

use cineris_tools::Json;

/// One header a tool's arguments give: its name after `Mcp-Param-`, and
/// the path to its property in the arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParamHeader {
    pub(crate) name: String,
    pub(crate) path: Vec<String>,
}

/// The longest value an `Mcp-Param-*` header carries: 8 KiB, as encoded
/// (base64 grows a value that is not printable ASCII by a third). A longer
/// argument fails its call before it is sent, naming the argument, rather
/// than make a request the harness's HTTP refuses (64 KiB of headers in
/// all) or a server refuses (many take 8 or 16 KiB of headers).
pub(crate) const PARAM_VALUE_CAP: usize = 8 * 1024;

/// The keywords whose values are data, not schemas: an annotation's name
/// in them is not one.
const DATA_KEYWORDS: &[&str] = &["const", "enum", "default", "examples"];

/// The headers `schema`'s annotations ask for, or why the tool is left out.
pub(crate) fn param_headers(schema: &Json) -> Result<Vec<ParamHeader>, String> {
    let mut found = Vec::new();
    walk(schema, Some(&mut Vec::new()), &mut found)?;
    for (index, header) in found.iter().enumerate() {
        if found[..index]
            .iter()
            .any(|earlier| earlier.name.eq_ignore_ascii_case(&header.name))
        {
            return Err(format!(
                "its `x-mcp-header` `{}` is named twice",
                header.name
            ));
        }
    }
    Ok(found)
}

/// Walks one schema. `reach` is its path when it is reached from the root
/// through `properties` alone.
fn walk(
    node: &Json,
    reach: Option<&mut Vec<String>>,
    found: &mut Vec<ParamHeader>,
) -> Result<(), String> {
    match node {
        Json::Array(items) => {
            for item in items {
                walk(item, None, found)?;
            }
            Ok(())
        }
        Json::Object(object) => {
            if let Some(annotation) = object.get("x-mcp-header") {
                let path = match &reach {
                    Some(path) if !path.is_empty() => (*path).clone(),
                    _ => {
                        return Err("its `x-mcp-header` is on something other than a property \
                                    reached through `properties` alone"
                            .to_owned());
                    }
                };
                let name = annotation.as_str().unwrap_or_default();
                if name.is_empty() || !name.bytes().all(is_token) {
                    return Err("its `x-mcp-header` is not a header's name".to_owned());
                }
                let kind = object.get("type").and_then(Json::as_str);
                if !matches!(kind, Some("string" | "integer" | "boolean")) {
                    return Err(format!(
                        "its `x-mcp-header` `{name}` is on a property that is not a string, an \
                         integer or a boolean"
                    ));
                }
                found.push(ParamHeader {
                    name: name.to_owned(),
                    path,
                });
            }
            let mut reach = reach;
            for (key, value) in object {
                if key == "x-mcp-header" || DATA_KEYWORDS.contains(&key.as_str()) {
                    continue;
                }
                match (key.as_str(), value, reach.as_deref_mut()) {
                    ("properties", Json::Object(properties), Some(path)) => {
                        for (name, property) in properties {
                            path.push(name.clone());
                            let walked = walk(property, Some(path), found);
                            path.pop();
                            walked?;
                        }
                    }
                    ("properties", Json::Object(properties), None) => {
                        for property in properties.values() {
                            walk(property, None, found)?;
                        }
                    }
                    _ => walk(value, None, found)?,
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Whether a byte may be in a token (RFC 9110, `tchar`).
fn is_token(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// A value as a header carries it: as it is, or in the sentinel's form.
pub(crate) fn encode(value: &str) -> String {
    let plain = value.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
        && !value.starts_with([' ', '\t'])
        && !value.ends_with([' ', '\t'])
        && !looks_encoded(value);
    if plain {
        value.to_owned()
    } else {
        format!("=?base64?{}?=", base64(value.as_bytes()))
    }
}

/// Whether a value looks like the sentinel, in any case.
fn looks_encoded(value: &str) -> bool {
    value
        .get(..9)
        .is_some_and(|start| start.eq_ignore_ascii_case("=?base64?"))
        && value.ends_with("?=")
}

/// Standard base64, with padding.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let triple = chunk.iter().enumerate().fold(0u32, |acc, (index, byte)| {
            acc | (u32::from(*byte) << (16 - 8 * index))
        });
        for index in 0..4 {
            if index <= chunk.len() {
                let six = (triple >> (18 - 6 * index)) & 0x3f;
                out.push(char::from(ALPHABET[six as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The value at `path` in `arguments`, as a header carries it: a string, an
/// integer in decimal, a boolean; nothing for one absent, null or of
/// another kind.
pub(crate) fn value_at(arguments: &Json, path: &[String]) -> Option<String> {
    let mut value = arguments;
    for key in path {
        value = value.get(key)?;
    }
    match value {
        Json::String(text) => Some(encode(text)),
        Json::Bool(flag) => Some(flag.to_string()),
        Json::Number(number) if number.is_i64() || number.is_u64() => Some(number.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_value_is_sent_plain_or_in_the_sentinels_form() {
        assert_eq!(encode("us-west-1"), "us-west-1");
        // Not ASCII, white space at an end, a control character, and a
        // value that looks like the sentinel: each encoded.
        assert_eq!(encode("é"), "=?base64?w6k=?=");
        assert_eq!(encode(" x"), "=?base64?IHg=?=");
        assert_eq!(encode("a\nb"), "=?base64?YQpi?=");
        assert_eq!(encode("=?BASE64?eA==?="), "=?base64?PT9CQVNFNjQ/ZUE9PT89?=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b""), "");
    }

    #[test]
    fn annotations_are_read_and_a_broken_one_leaves_the_tool_out() {
        let schema = json!({"type": "object", "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "where": {"type": "object", "properties": {
                "zone": {"type": "integer", "x-mcp-header": "Zone"}}},
            "note": {"type": "string", "default": {"x-mcp-header": "Data"}}
        }});
        let found = param_headers(&schema).unwrap();
        let names: Vec<&str> = found.iter().map(|header| header.name.as_str()).collect();
        assert_eq!(names, ["Region", "Zone"]);
        assert_eq!(found[1].path, ["where", "zone"]);
        let arguments = json!({"region": "eu", "where": {"zone": 3}, "note": null});
        assert_eq!(value_at(&arguments, &found[1].path).as_deref(), Some("3"));
        assert_eq!(value_at(&arguments, &["note".to_owned()]), None);

        let broken = [
            json!({"properties": {"a": {"type": "number", "x-mcp-header": "A"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "A B"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": ""}}}),
            json!({"properties": {
                "a": {"type": "string", "x-mcp-header": "Same"},
                "b": {"type": "string", "x-mcp-header": "same"}}}),
            json!({"properties": {"a": {"type": "array",
                "items": {"type": "string", "x-mcp-header": "A"}}}}),
            json!({"anyOf": [{"properties": {"a": {"type": "string", "x-mcp-header": "A"}}}]}),
            json!({"type": "string", "x-mcp-header": "Root"}),
        ];
        for schema in broken {
            assert!(param_headers(&schema).is_err(), "{schema}");
        }
    }
}
