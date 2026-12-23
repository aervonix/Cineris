//! JSON text that nests deeper than its reader counts, for tests of the
//! places that read JSON from outside (RUSTSEC-2026-0650;
//! `docs/steps/dependency-advisories/answered.md`).
//!
//! With `serde_json`'s `raw_value` feature, an object whose first key is
//! [`KEY`] is read as the JSON text its value holds, by a reader of its own
//! with a depth limit of its own. Up to 1.0.156 that text could hold another
//! such object, and so on: each layer passed the limit of 128 levels again,
//! and a text of 24 KB overflowed a stack of 2 MiB. An overflow ends the
//! process, and nothing can catch it. Since 1.0.157 a second layer is
//! refused.
//!
//! **Cargo unifies features:** the shipped binary has `raw_value` on in
//! every crate, because `cineris-llm` turns it on. A test binary has it only
//! when its build reaches `cineris-llm`, as every one with this test kit
//! does. [`overflowing`] checks that it is on, so a test that uses it cannot
//! pass because the feature is missing.

use serde_json::Value;

/// The key `serde_json` reads as "the JSON text in this string".
pub const KEY: &str = "$serde_json::private::RawValue";

/// Layers enough to overflow the 2 MiB stack of a worker or a test thread in
/// every profile, in about 180 KB of text. How much stack a level takes is
/// the build's: 44 layers overflow it at `opt-level = "s"`, and 60 did not in
/// the `dev` profile.
pub const LAYERS_2_MIB: usize = 120;

/// Layers enough to overflow the 8 MiB stack of a main thread on Linux, in
/// about 460 KB of text.
pub const LAYERS_8_MIB: usize = 200;

/// The arrays round each layer: with the object, just under the 128 levels
/// one reader takes.
const ARRAYS: usize = 120;

/// JSON text of `layers` layers, each read by a reader of its own. It starts
/// with `[`, so its first layer is not an object on its own.
#[must_use]
pub fn overflowing(layers: usize) -> String {
    assert_raw_value_is_on();
    let mut text = "0".to_owned();
    for _ in 0..layers {
        text = format!(
            "{}{{\"{KEY}\":\"{}\"}}{}",
            "[".repeat(ARRAYS),
            escaped(&text),
            "]".repeat(ARRAYS)
        );
    }
    text
}

/// Escapes text for a JSON string so that escaping it again and again grows
/// it by a constant for each time, and not twofold: a backslash is written
/// `\u005c`, which holds one backslash.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\u005c").replace('"', "\\u0022")
}

/// Fails unless this build of `serde_json` has `raw_value` on.
///
/// # Panics
///
/// When it is off: a test of the nesting would pass and show nothing.
#[track_caller]
pub fn assert_raw_value_is_on() {
    let read: Value =
        serde_json::from_str(&format!("{{\"{KEY}\":\"7\"}}")).expect("an object is JSON");
    assert_eq!(
        read,
        Value::from(7),
        "this build of `serde_json` has no `raw_value`, which the shipped binary has: the test \
         would show nothing"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text is what it says: one layer is JSON that reads as what it
    /// holds.
    #[test]
    fn one_layer_reads_as_what_it_holds() {
        let mut inner: Value = serde_json::from_str(&overflowing(1)).unwrap();
        for _ in 0..ARRAYS {
            inner = inner[0].take();
        }
        assert_eq!(inner, Value::from(0));
    }

    /// The sizes the module's page gives.
    #[test]
    fn the_texts_are_as_small_as_they_say() {
        assert!(overflowing(LAYERS_2_MIB).len() < 200_000);
        assert!(overflowing(LAYERS_8_MIB).len() < 500_000);
    }

    /// The reader refuses a second layer, on this thread's own stack.
    #[test]
    fn a_reader_refuses_the_nesting() {
        for layers in [2, LAYERS_2_MIB, LAYERS_8_MIB] {
            let error = serde_json::from_str::<Value>(&overflowing(layers)).unwrap_err();
            assert!(error.to_string().contains("RawValue"), "{error}");
        }
    }
}
