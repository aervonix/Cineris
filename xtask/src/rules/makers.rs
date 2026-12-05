//! Only the named makers build a `Verifier` or an `Anchor`, read by token
//! ([`crate::mutate::lex`]): comments and strings are never taken for code.
//!
//! A session checks every signed store with a `Verifier`, the public half
//! of the person's key. The signed approvals' design review (its finding
//! 10) asked that nothing make one from bytes, text or a file another
//! program could write: only the key a typed password makes
//! (`PersonKey::verifier`) and, as the one exception, the administrator's
//! anchor (`Verifier::from_anchor`, the fourth pull request's C4, pending
//! the owner). That is safe only because an `Anchor` is made only from a
//! file no one but an administrator can change (`Anchor::read`, through
//! `anchor_from_text`).
//!
//! Each kept type is declared, with private fields, in a module of its own
//! with no module below it ([`Kept::declared`]), so that the compiler keeps
//! every other module from naming its fields, building one, or passing its
//! name as a function. The one way from bytes to one is a function of that
//! module ([`ONLY_CALLED_BY`]). This rule keeps the rest:
//!
//! - **In its own module,** it is built, or named in code at all but in a
//!   path (`Self::LEN`), only inside its maker. Outside the maker, nothing
//!   there writes a field, changes one by a method, or is `mut`; and nowhere
//!   in it is anything `unsafe`, a module, a macro but a few of the standard
//!   library's ([`LEAF_MACROS`]), or an attribute but a few
//!   ([`LEAF_ATTRIBUTES`]), whose expansion could do what the code may not.
//! - **Everywhere in its crate,** it is not built outside its maker, not
//!   renamed (`use … T as U`, `type U = T`) and not declared twice; its
//!   fields are not public; it derives only [`DERIVES`]; nothing implements
//!   a trait that makes one from something else ([`MAKING_TRAITS`]); and no
//!   macro takes the name of one its own module may call.
//! - **A function that makes one from bytes or text** ([`ONLY_CALLED_BY`])
//!   is not public, and is named only where it is declared and in a call
//!   from the functions allowed to call it: never passed as a value, and
//!   never brought in by `use`, which could rename it.
//!
//! A maker or a caller is told by its file, the inline modules and the
//! inherent `impl` it is directly in, and its name: a trait's method, a
//! function declared inside another, or one of a type of the same name in
//! an inline module is never taken for one.
//!
//! Test code (`#[cfg(test)]`, `#[test]`) is not read, since no other crate
//! can reach it. Code under any other `cfg`, a feature's included, is read.

use std::collections::BTreeMap;
use std::ops::Range;

use super::Violation;
use super::rust_source::{matching, test_module_files, test_modules};
use crate::mutate::lex::{self, Token};

/// A type that only its maker builds.
struct Kept {
    name: &'static str,
    /// The sources of the crate that declares it.
    crate_src: &'static str,
    /// The file that declares it: a module with none below it, so the only
    /// one that reaches its fields.
    declared: &'static str,
    /// Its maker, in that file: the inherent `impl` it is directly in
    /// (empty for a free function), and its name.
    maker: (&'static str, &'static str),
    /// Its fields' names.
    fields: &'static [&'static str],
}

const POLICY: &str = "crates/cineris-policy/src/";
const VERIFIER_RS: &str = "crates/cineris-policy/src/signed/verifier.rs";
const MADE_RS: &str = "crates/cineris-policy/src/signed/anchor/made.rs";
const KEY_RS: &str = "crates/cineris-policy/src/signed/key.rs";
const ANCHOR_RS: &str = "crates/cineris-policy/src/signed/anchor.rs";

/// The kept types and their makers.
const KEPT: [Kept; 2] = [
    Kept {
        name: "Verifier",
        crate_src: POLICY,
        declared: VERIFIER_RS,
        maker: ("Verifier", "from_key_bytes"),
        fields: &["0"],
    },
    Kept {
        name: "Anchor",
        crate_src: POLICY,
        declared: MADE_RS,
        maker: ("", "anchor_from_text"),
        fields: &["key", "made_at"],
    },
];

/// A function that makes a kept type from bytes or text, and the
/// functions that may call it, each told by its file, the inherent `impl`
/// it is directly in (empty for a free function) and its name.
struct Only {
    name: &'static str,
    crate_src: &'static str,
    declared: &'static str,
    callers: &'static [(&'static str, &'static str, &'static str)],
}

const ONLY_CALLED_BY: [Only; 2] = [
    Only {
        name: "from_key_bytes",
        crate_src: POLICY,
        declared: VERIFIER_RS,
        callers: &[
            (KEY_RS, "PersonKey", "verifier"),
            // C4's, pending the owner: this line goes if C4 goes.
            (ANCHOR_RS, "Verifier", "from_anchor"),
        ],
    },
    Only {
        name: "anchor_from_text",
        crate_src: POLICY,
        declared: MADE_RS,
        // The private `read` that `Anchor::read` calls with where the
        // anchor holds: a seam its tests use, which takes a path, never
        // bytes, and reads only through the administrator's check.
        callers: &[(ANCHOR_RS, "", "read")],
    },
];

/// Traits whose implementation for a kept type would be a way to build one
/// from something else.
const MAKING_TRAITS: [&str; 5] = ["Default", "Deserialize", "From", "TryFrom", "FromStr"];

/// What a kept type may derive: none of these makes one.
const DERIVES: [&str; 8] = [
    "Clone",
    "Copy",
    "PartialEq",
    "Eq",
    "Hash",
    "PartialOrd",
    "Ord",
    "Debug",
];

/// The attributes a kept type's own module may carry: any other could be a
/// macro that writes what the module may not.
const LEAF_ATTRIBUTES: [&str; 6] = ["derive", "must_use", "doc", "inline", "allow", "expect"];

/// The macros a kept type's own module may call, whose expansion changes
/// nothing; no macro elsewhere in its crate may take one of these names.
const LEAF_MACROS: [&str; 4] = ["write", "writeln", "format", "matches"];

/// How the names of the methods that change their receiver in place begin;
/// a method whose name holds `mut` is one too.
const CHANGING_METHODS: [&str; 24] = [
    "sort",
    "swap",
    "rotate",
    "fill",
    "copy_",
    "clone_from",
    "reverse",
    "push",
    "insert",
    "truncate",
    "clear",
    "retain",
    "drain",
    "remove",
    "pop",
    "extend",
    "append",
    "make_ascii",
    "replace",
    "set",
    "take",
    "split_off",
    "dedup",
    "resize",
];

/// Every break of the rule in `sources`.
pub(super) fn check(sources: &BTreeMap<String, String>) -> Vec<Violation> {
    let mut violations = Vec::new();
    for kept in &KEPT {
        if !declares(sources, kept.declared, "struct", kept.name) {
            violations.push(Violation::new(
                kept.declared,
                None,
                format!(
                    "`{}` is not declared here. Name where it is now in `KEPT` \
                     (xtask/src/rules/makers.rs).",
                    kept.name
                ),
            ));
        }
    }
    for only in &ONLY_CALLED_BY {
        if !declares(sources, only.declared, "fn", only.name) {
            violations.push(Violation::new(
                only.declared,
                None,
                format!(
                    "`{}` is not declared here. Name where it is now in `ONLY_CALLED_BY` \
                     (xtask/src/rules/makers.rs).",
                    only.name
                ),
            ));
        }
    }
    let test_files = test_module_files(sources);
    for (file, source) in sources {
        if test_files.contains(file) {
            continue;
        }
        let kept: Vec<&Kept> = KEPT
            .iter()
            .filter(|kept| file.starts_with(kept.crate_src) && source.contains(kept.name))
            .collect();
        let only: Vec<&Only> = ONLY_CALLED_BY
            .iter()
            .filter(|only| file.starts_with(only.crate_src) && source.contains(only.name))
            .collect();
        let leaf = KEPT.iter().find(|kept| kept.declared == file);
        let macros = KEPT.iter().any(|kept| file.starts_with(kept.crate_src))
            && source.contains("macro_rules");
        if !kept.is_empty() || !only.is_empty() || leaf.is_some() || macros {
            violations.extend(in_file(file, source, &kept, &only, leaf));
        }
    }
    violations
}

/// Whether `file` holds `keyword name` (`struct Verifier`).
fn declares(sources: &BTreeMap<String, String>, file: &str, keyword: &str, name: &str) -> bool {
    sources.get(file).is_some_and(|source| {
        let all = lex::tokens(source);
        all.windows(2)
            .any(|pair| pair[0].text(source) == keyword && pair[1].text(source) == name)
    })
}

/// The breaks of the rule in one file. `leaf` is the kept type whose own
/// module it is, if it is one.
fn in_file(
    file: &str,
    source: &str,
    kept: &[&Kept],
    only: &[&Only],
    leaf: Option<&Kept>,
) -> Vec<Violation> {
    let all = lex::tokens(source);
    let text = |index: usize| all[index].text(source);
    let tests = test_modules(source, &all);
    let places = Places::of(source, &all);
    let line = |index: usize| Some(lex::line_of(source, all[index].start));
    let mut violations = Vec::new();
    for index in 0..all.len() {
        if tests.iter().any(|range| range.contains(&index)) {
            continue;
        }
        let word = text(index);
        let next = (index + 1 < all.len()).then(|| text(index + 1));
        let place = places.at(index);
        let at = (place.maker_impl.as_str(), place.function.as_str());
        for kept in kept {
            let named = word == kept.name;
            let this_type = named || (word == "Self" && place.self_type == kept.name);
            let in_maker = file == kept.declared && at == kept.maker;
            let built = this_type
                && matches!(next, Some("(" | "{"))
                && !places.in_header(index)
                && !not_a_build(source, &all, index);
            // In its own module, in code, only a path (`Self::LEN`): not a
            // pattern, a function or a value.
            let in_code = file == kept.declared && this_type && place.in_code && next != Some(":");
            if (built || in_code) && !in_maker {
                let what = if built {
                    format!("builds {}", one_of(kept.name))
                } else {
                    format!("names `{}` in code, not in a path,", kept.name)
                };
                violations.push(Violation::new(
                    file,
                    line(index),
                    format!(
                        "{what} {}: only `{}`, in {}, may (the signed approvals' design review, \
                         finding 10). Call the functions that call it; or, if this is to be a new \
                         way to one, say why in the decision record and name it in \
                         `ONLY_CALLED_BY` (xtask/src/rules/makers.rs).",
                        place_named(at),
                        qualified(kept.maker),
                        kept.declared
                    ),
                ));
            }
            let renamed = (named && next == Some("as"))
                || (word == "type" && alias_names(source, &all, index, kept.name, place.self_type));
            if renamed {
                violations.push(Violation::new(
                    file,
                    line(index),
                    format!(
                        "renames `{}`, which would hide where one is built from \
                         `cargo xtask rules`. Use its own name (xtask/src/rules/makers.rs).",
                        kept.name
                    ),
                ));
            }
            if word == "struct" && next == Some(kept.name) {
                if file != kept.declared {
                    violations.push(Violation::new(
                        file,
                        line(index),
                        format!(
                            "declares another `{}`: the one in {} is the one only its maker \
                             builds. Give this one another name.",
                            kept.name, kept.declared
                        ),
                    ));
                }
                violations.extend(declaration(file, source, &all, index, kept.name));
            }
        }
        if word == "macro_rules"
            && index + 2 < all.len()
            && text(index + 1) == "!"
            && LEAF_MACROS.contains(&text(index + 2))
        {
            violations.push(Violation::new(
                file,
                line(index),
                format!(
                    "declares a macro `{}!`, a name the kept types' own modules call: theirs \
                     would be this one, whose expansion this rule does not read. Give it \
                     another name (xtask/src/rules/makers.rs).",
                    text(index + 2)
                ),
            ));
        }
        if let Some(leaf) = leaf
            && let Some(why) = in_its_own_module(source, &all, index, leaf, &place)
        {
            violations.push(Violation::new(
                file,
                line(index),
                format!(
                    "{why} {}, in `{}`'s own module, which alone reaches its fields: only its \
                     maker, `{}`, may make one, and nothing there may change one \
                     (xtask/src/rules/makers.rs).",
                    place_named(at),
                    leaf.name,
                    qualified(leaf.maker)
                ),
            ));
        }
        for only in only {
            if word != only.name {
                continue;
            }
            let declaration = index > 0 && text(index - 1) == "fn" && file == only.declared;
            let called_by_its_caller =
                next == Some("(") && only.callers.contains(&(file, at.0, at.1));
            if declaration && is_public(source, &all, index - 1) {
                violations.push(Violation::new(
                    file,
                    line(index),
                    format!(
                        "`{}` is public, so any crate could call it: keep it private to its \
                         module's parent (`pub(super)`) (xtask/src/rules/makers.rs).",
                        only.name
                    ),
                ));
            }
            if !declaration && !called_by_its_caller {
                violations.push(Violation::new(
                    file,
                    line(index),
                    format!(
                        "names `{}` {}: only {} may call it, and nothing may pass it on or bring \
                         it in by `use`. Call one of them instead (xtask/src/rules/makers.rs).",
                        only.name,
                        place_named(at),
                        callers_named(only)
                    ),
                ));
            }
        }
    }
    for item in &places.impls {
        if !kept.iter().any(|kept| kept.name == item.name) {
            continue;
        }
        if let Some(name) = item
            .header
            .clone()
            .map(text)
            .find(|word| MAKING_TRAITS.contains(word))
        {
            violations.push(Violation::new(
                file,
                line(item.header.start),
                format!(
                    "implements `{name}` for `{}`, a way to build one from something else: only \
                     its maker may build one (xtask/src/rules/makers.rs).",
                    item.name
                ),
            ));
        }
    }
    violations
}

/// What the token at `index` of a kept type's own module breaks, outside
/// test code: said as the start of a sentence.
fn in_its_own_module(
    source: &str,
    all: &[Token],
    index: usize,
    leaf: &Kept,
    place: &Place<'_>,
) -> Option<String> {
    let text = |at: usize| all.get(at).map(|token| token.text(source));
    let word = text(index)?;
    let in_maker = (place.maker_impl.as_str(), place.function.as_str()) == leaf.maker;
    match word {
        "unsafe" => return Some("is `unsafe`".to_owned()),
        "mod" if text(index + 1).is_some_and(is_word) => {
            return Some("declares a module, which would reach its fields,".to_owned());
        }
        "mut" if place.in_code && !in_maker => return Some("is `mut`".to_owned()),
        "#" => {
            let open = if text(index + 1) == Some("!") {
                index + 2
            } else {
                index + 1
            };
            if text(open) == Some("[")
                && let Some(name) = text(open + 1)
                && !LEAF_ATTRIBUTES.contains(&name)
            {
                return Some(format!(
                    "carries the attribute `{name}`, which could write what this module may not,"
                ));
            }
            return None;
        }
        _ => {}
    }
    // A macro's name is followed by `!` and a bracket (`macro_rules!` by a
    // name); a keyword before a `!` is a negation (`if !done`).
    let invoked = is_word(word)
        && !matches!(
            word,
            "if" | "while" | "return" | "match" | "in" | "else" | "break" | "let"
        )
        && text(index + 1) == Some("!")
        && text(index + 2).is_some_and(|after| matches!(after, "(" | "[" | "{") || is_word(after));
    if invoked {
        if !LEAF_MACROS.contains(&word) {
            return Some(format!(
                "calls the macro `{word}!`, whose expansion this rule does not read,"
            ));
        }
    } else if LEAF_MACROS.contains(&word) && text(index.wrapping_sub(1)) != Some(".") {
        return Some(format!(
            "names `{word}` other than as the standard macro, which could bring in another,"
        ));
    }
    let receiver = index > 0
        && text(index - 1).is_some_and(|before| is_word(before) || matches!(before, ")" | "]"));
    if word == "."
        && receiver
        && !in_maker
        && let Some(field) = text(index + 1)
        && leaf.fields.contains(&field)
        && let Some(how) = changes(source, all, index + 2)
    {
        return Some(format!("{how} the field `{field}`"));
    }
    None
}

/// Whether what follows a field, from `at`, changes it: after any indexes
/// and fields below it, an assignment, or a method that changes its
/// receiver.
fn changes(source: &str, all: &[Token], mut at: usize) -> Option<&'static str> {
    let text = |at: usize| all.get(at).map(|token| token.text(source));
    loop {
        match text(at) {
            Some("[") => at = matching(source, all, at)? + 1,
            Some(".")
                if text(at + 1).is_some_and(is_word)
                    && !matches!(text(at + 2), Some("(" | ":")) =>
            {
                at += 2;
            }
            _ => break,
        }
    }
    match (text(at), text(at + 1), text(at + 2)) {
        (Some("="), second, _) if !matches!(second, Some("=" | ">")) => Some("writes"),
        (Some("+" | "-" | "*" | "/" | "%" | "^" | "&" | "|"), Some("="), third)
            if third != Some("=") =>
        {
            Some("writes")
        }
        (Some("<"), Some("<"), Some("=")) | (Some(">"), Some(">"), Some("=")) => Some("writes"),
        (Some("."), Some(method), Some("(" | ":"))
            if is_word(method)
                && (method.contains("mut")
                    || CHANGING_METHODS
                        .iter()
                        .any(|start| method.starts_with(start))) =>
        {
            Some("changes, by a method,")
        }
        _ => None,
    }
}

/// Whether the `fn` at `index` is declared `pub` with no bounds.
fn is_public(source: &str, all: &[Token], index: usize) -> bool {
    let text = |at: usize| all[at].text(source);
    let mut at = index;
    while at >= 1 && matches!(text(at - 1), "const" | "async" | "unsafe" | "extern") {
        at -= 1;
    }
    at >= 1 && text(at - 1) == "pub"
}

/// "a `Verifier`", "an `Anchor`".
fn one_of(name: &str) -> String {
    let article = if name.starts_with(['A', 'E', 'I', 'O', 'U']) {
        "an"
    } else {
        "a"
    };
    format!("{article} `{name}`")
}

/// `Type::function`, or the function alone when it is free.
fn qualified((in_impl, in_fn): (&str, &str)) -> String {
    if in_impl.is_empty() {
        in_fn.to_owned()
    } else {
        format!("{in_impl}::{in_fn}")
    }
}

fn place_named((in_impl, in_fn): (&str, &str)) -> String {
    match (in_impl.is_empty(), in_fn.is_empty()) {
        (_, false) => format!("in `{}`", qualified((in_impl, in_fn))),
        (false, true) => format!("in `{in_impl}` outside any function"),
        (true, true) => "outside any function (a `const`, a `static` or a macro)".to_owned(),
    }
}

fn callers_named(only: &Only) -> String {
    let names: Vec<String> = only
        .callers
        .iter()
        .map(|(_, in_impl, in_fn)| format!("`{}`", qualified((in_impl, in_fn))))
        .collect();
    names.join(" and ")
}

/// Whether the name at `index`, followed by a bracket, is not a build: a
/// declaration (`struct T(`), a function's return type (`-> Self {`,
/// `-> &T {`), or a pattern (`let T(…) =`, `T { .. } =>`).
fn not_a_build(source: &str, all: &[Token], index: usize) -> bool {
    let text = |at: usize| all[at].text(source);
    // Back over the path (`a::b::T`) and any `&`, `mut` and lifetimes.
    let mut at = index;
    while at >= 2 && text(at - 1) == ":" && text(at - 2) == ":" {
        at -= 2;
        if at >= 1 && is_word(text(at - 1)) {
            at -= 1;
        }
    }
    while at >= 1 && (matches!(text(at - 1), "&" | "mut") || text(at - 1).starts_with('\'')) {
        at -= 1;
    }
    let before = (at >= 1).then(|| text(at - 1));
    if matches!(
        before,
        Some("struct" | "enum" | "union" | "trait" | "dyn" | "impl" | "let")
    ) {
        return true;
    }
    if at >= 2 && text(at - 1) == ">" && text(at - 2) == "-" {
        return true;
    }
    // A pattern: what follows the brackets is `=>`, `|` or `=` (a `let`
    // without its keyword is not Rust, so `=` after brackets follows `let`
    // or `if let`, which the check above has taken).
    if let Some(close) = matching(source, all, index + 1) {
        let after = (close + 1 < all.len()).then(|| text(close + 1));
        let then = (close + 2 < all.len()).then(|| text(close + 2));
        if (after == Some("=") && then == Some(">")) || after == Some("|") {
            return true;
        }
    }
    false
}

fn is_word(token: &str) -> bool {
    token
        .chars()
        .next()
        .is_some_and(|first| first.is_alphanumeric() || first == '_')
}

/// Whether the `type` item at `index` is another name for `name` (or for
/// `Self` in an `impl` of it): after its `=`, a path that ends in it
/// (`type V = super::Verifier;`). A type that only holds one
/// (`type Live = Arc<dyn Fn() -> Option<Verifier>>;`) cannot build one.
fn alias_names(source: &str, all: &[Token], index: usize, name: &str, in_impl: &str) -> bool {
    let text = |at: usize| all[at].text(source);
    let Some(end) = (index..all.len()).find(|&at| text(at) == ";") else {
        return false;
    };
    let Some(equals) = (index..end).find(|&at| text(at) == "=") else {
        return false;
    };
    let path: Vec<&str> = (equals + 1..end).map(text).collect();
    let Some((last, before)) = path.split_last() else {
        return false;
    };
    let names_it = *last == name || (*last == "Self" && in_impl == name);
    names_it && before.iter().all(|token| *token == ":" || is_word(token))
}

/// What the declaration of a kept type at `index` (`struct`) breaks: a
/// public field, or a derive that is not one of [`DERIVES`].
fn declaration(
    file: &str,
    source: &str,
    all: &[Token],
    index: usize,
    name: &str,
) -> Vec<Violation> {
    let text = |at: usize| all[at].text(source);
    let line = |at: usize| Some(lex::line_of(source, all[at].start));
    let mut violations = Vec::new();
    if let Some(open) = (index + 2 < all.len()).then_some(index + 2)
        && matches!(text(open), "(" | "{")
        && let Some(close) = matching(source, all, open)
        && let Some(public) = (open..close).find(|&at| text(at) == "pub")
    {
        violations.push(Violation::new(
            file,
            line(public),
            format!(
                "a field of `{name}` is public, so any crate could build one. Keep its fields \
                 private (xtask/src/rules/makers.rs)."
            ),
        ));
    }
    // Its attributes: back to the item before it.
    let start = (0..index)
        .rev()
        .find(|&at| matches!(text(at), "}" | ";" | "{"))
        .map_or(0, |at| at + 1);
    for at in start..index {
        if text(at) != "derive" || at + 1 >= index || text(at + 1) != "(" {
            continue;
        }
        let Some(close) = matching(source, all, at + 1) else {
            continue;
        };
        // The last word of each path (`serde::Deserialize`).
        if let Some(derived) = (at + 2..close)
            .filter(|&word| is_word(text(word)) && text(word + 1) != ":")
            .map(text)
            .find(|word| !DERIVES.contains(word))
        {
            violations.push(Violation::new(
                file,
                line(at),
                format!(
                    "`{name}` derives `{derived}`, which could build one from nothing or from \
                     text: a kept type derives only {} (xtask/src/rules/makers.rs).",
                    DERIVES.join(", ")
                ),
            ));
        }
    }
    violations
}

/// An `impl` block: its header (from `impl` to before its `{`), its body,
/// the name of the type it is for, and the trait's name when it is a
/// trait's.
struct Impl {
    header: Range<usize>,
    body: Range<usize>,
    name: String,
    of_trait: Option<String>,
}

impl Impl {
    /// How it is named in a place: the type's name for an inherent one,
    /// `<Type as Trait>` for a trait's, which no maker or caller is in.
    fn shown(&self) -> String {
        match &self.of_trait {
            None => self.name.clone(),
            Some(name) => format!("<{} as {name}>", self.name),
        }
    }
}

/// A function: its keyword's index, its body and its name.
struct Function {
    keyword: usize,
    body: Range<usize>,
    name: String,
}

/// Where a token is.
struct Place<'a> {
    /// The type of the innermost `impl` it is in: what `Self` names there.
    self_type: &'a str,
    /// The inline modules and the `impl` its outermost function is in,
    /// joined by `::` (`sneaky::PersonKey`, `<PersonKey as Plant>`); empty
    /// for a free function at the top of its file.
    maker_impl: String,
    /// The functions it is in, outermost first, joined by `::`: a function
    /// declared inside another is never taken for one of the same name.
    function: String,
    /// Whether it is in code that runs: a function's body, or the value of
    /// a `const` or a `static`.
    in_code: bool,
}

/// Where the `impl` blocks, the functions, the inline modules and the
/// values of `const` and `static` items of a file are.
struct Places {
    impls: Vec<Impl>,
    functions: Vec<Function>,
    modules: Vec<(Range<usize>, String)>,
    values: Vec<Range<usize>>,
}

impl Places {
    fn of(source: &str, all: &[Token]) -> Self {
        let text = |at: usize| all[at].text(source);
        let mut places = Self {
            impls: Vec::new(),
            functions: Vec::new(),
            modules: Vec::new(),
            values: Vec::new(),
        };
        for index in 0..all.len() {
            match text(index) {
                "impl"
                    if index == 0
                        || matches!(text(index - 1), "}" | ";" | "]" | "{" | "unsafe") =>
                {
                    if let Some(open) = body_open(source, all, index)
                        && let Some(close) = matching(source, all, open)
                    {
                        let (name, of_trait) = impl_names(source, all, index, open);
                        places.impls.push(Impl {
                            header: index..open,
                            body: open..close + 1,
                            name,
                            of_trait,
                        });
                    }
                }
                "fn" if index + 1 < all.len() && is_word(text(index + 1)) => {
                    if let Some(open) = body_open(source, all, index)
                        && let Some(close) = matching(source, all, open)
                    {
                        places.functions.push(Function {
                            keyword: index,
                            body: open..close + 1,
                            name: text(index + 1).to_owned(),
                        });
                    }
                }
                "mod"
                    if index + 2 < all.len()
                        && is_word(text(index + 1))
                        && text(index + 2) == "{" =>
                {
                    if let Some(close) = matching(source, all, index + 2) {
                        places
                            .modules
                            .push((index + 2..close + 1, text(index + 1).to_owned()));
                    }
                }
                "const" | "static" if index == 0 || text(index - 1) != "*" => {
                    if let Some(value) = item_value(source, all, index) {
                        places.values.push(value);
                    }
                }
                _ => {}
            }
        }
        places
    }

    /// Where `index` is.
    fn at(&self, index: usize) -> Place<'_> {
        let innermost_impl = |at: usize| {
            self.impls
                .iter()
                .filter(|item| item.body.contains(&at))
                .max_by_key(|item| item.body.start)
        };
        let self_type = innermost_impl(index).map_or("", |item| item.name.as_str());
        let mut around: Vec<&Function> = self
            .functions
            .iter()
            .filter(|function| function.body.contains(&index))
            .collect();
        around.sort_by_key(|function| function.body.start);
        let function = around
            .iter()
            .map(|function| function.name.as_str())
            .collect::<Vec<_>>()
            .join("::");
        let outermost = around.first().map_or(index, |function| function.keyword);
        let mut modules: Vec<&(Range<usize>, String)> = self
            .modules
            .iter()
            .filter(|(body, _)| body.contains(&outermost))
            .collect();
        modules.sort_by_key(|(body, _)| body.start);
        let mut parts: Vec<String> = modules.iter().map(|(_, name)| name.clone()).collect();
        if let Some(item) = innermost_impl(outermost) {
            parts.push(item.shown());
        }
        let in_code = !around.is_empty() || self.values.iter().any(|value| value.contains(&index));
        Place {
            self_type,
            maker_impl: parts.join("::"),
            function,
            in_code,
        }
    }

    fn in_header(&self, index: usize) -> bool {
        self.impls.iter().any(|item| item.header.contains(&index))
    }
}

/// The value of the `const` or `static` item whose keyword is at `start`:
/// from its `=` to its `;`. `None` for a `const fn`, or a `const` with no
/// value.
fn item_value(source: &str, all: &[Token], start: usize) -> Option<Range<usize>> {
    let text = |at: usize| all.get(at).map(|token| token.text(source));
    if matches!(
        text(start + 1),
        Some("fn" | "unsafe" | "extern" | "async" | "{")
    ) {
        return None;
    }
    let mut depth = 0usize;
    let mut equals = None;
    for at in start + 1..all.len() {
        match text(at)? {
            "{" if depth == 0 && equals.is_none() => return None,
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.checked_sub(1)?,
            "=" if depth == 0 && equals.is_none() => equals = Some(at),
            ";" if depth == 0 => return equals.map(|equals| equals..at + 1),
            _ => {}
        }
    }
    None
}

/// The `{` that opens the body of the item whose keyword is at `start`:
/// the first outside brackets, unless a `;` ends the item first.
fn body_open(source: &str, all: &[Token], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, token) in all.iter().enumerate().skip(start + 1) {
        match token.text(source) {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            "{" if depth == 0 => return Some(at),
            ";" if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// The names of the type an `impl` from `start` to `open` is for, and of
/// its trait when it is a trait's: the type after its last `for` (not
/// `for<'a>`), the trait between `impl` and its generics and that `for`;
/// each the last word of its path, before its own generics or a `where`.
fn impl_names(source: &str, all: &[Token], start: usize, open: usize) -> (String, Option<String>) {
    let text = |at: usize| all[at].text(source);
    let mut from = start + 1;
    if from < open && text(from) == "<" {
        let mut depth = 0usize;
        while from < open {
            match text(from) {
                "<" => depth += 1,
                ">" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        from += 1;
                        break;
                    }
                }
                _ => {}
            }
            from += 1;
        }
    }
    let last_word = |range: Range<usize>| {
        let mut name = "";
        for at in range {
            match text(at) {
                "<" | "where" => break,
                word if is_word(word) && !matches!(word, "dyn" | "mut") => name = word,
                _ => {}
            }
        }
        name.to_owned()
    };
    match (from..open)
        .rev()
        .find(|&at| text(at) == "for" && (at + 1 >= open || text(at + 1) != "<"))
    {
        Some(after_for) => (
            last_word(after_for + 1..open),
            Some(last_word(from..after_for)),
        ),
        None => (last_word(from..open), None),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::check;

    const SIGNED: &str = "crates/cineris-policy/src/signed.rs";
    const VERIFIER: &str = "crates/cineris-policy/src/signed/verifier.rs";
    const KEY: &str = "crates/cineris-policy/src/signed/key.rs";
    const ANCHOR: &str = "crates/cineris-policy/src/signed/anchor.rs";
    const MADE: &str = "crates/cineris-policy/src/signed/anchor/made.rs";

    /// The kept types as the tree has them, cut down.
    fn tree() -> BTreeMap<String, String> {
        let signed = "
mod verifier;

pub use verifier::Verifier;

impl Signature {
    pub fn from_bytes(bytes: [u8; Self::LEN]) -> Self {
        Self(bytes)
    }
}

#[cfg(test)]
mod tests {
    fn any() -> Verifier {
        Verifier::from_key_bytes([0xff; 32])
    }
}
";
        let verifier = "
use std::fmt;

/// The public half of the person's key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Verifier([u8; Self::LEN]);

impl Verifier {
    pub const LEN: usize = 32;

    pub(super) fn from_key_bytes(bytes: [u8; Self::LEN]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub fn verify(&self, statement: &Statement, signature: &Signature) -> bool {
        check(&self.0, &statement.bytes, &signature.0)
    }

    pub fn fingerprint(&self) -> String {
        to_hex(&self.0[..8])
    }

    pub(super) fn as_bytes(&self) -> &[u8; Self::LEN] {
        &self.0
    }
}

impl fmt::Debug for Verifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, \"Verifier({})\", self.fingerprint())
    }
}
";
        let key = "
impl PersonKey {
    pub fn verifier(&self) -> Verifier {
        let mut bytes = [0; Verifier::LEN];
        bytes.copy_from_slice(self.pair.public_key().as_ref());
        Verifier::from_key_bytes(bytes)
    }
}
";
        let anchor = "
mod made;

pub use made::Anchor;

impl Anchor {
    pub fn read(path: &Path) -> Result<Option<Self>, AnchorError> {
        read(path, &holds_here())
    }
}

fn read(path: &Path, holding: &Holding) -> Result<Option<Anchor>, AnchorError> {
    if let Some(reason) = &holding.refusal {
        return Err(AnchorError::DoesNotHold { reason: reason.clone() });
    }
    let bytes = admin_file::read_below(root_of(path), path)?;
    made::anchor_from_text(&bytes).map(Some).map_err(AnchorError::from)
}

impl Verifier {
    pub fn from_anchor(anchor: &Anchor) -> Self {
        Self::from_key_bytes(made::anchor_key(anchor))
    }
}

impl Anchor {
    pub fn is_made_by(&self, key: &PersonKey) -> bool {
        key.verifier().as_bytes() == &made::anchor_key(self)
    }
}

pub fn opening_verifier(anchor: Option<&Anchor>, typed: Option<&PersonKey>) -> Option<Verifier> {
    match (anchor, typed) {
        (_, Some(typed)) => Some(typed.verifier()),
        (Some(anchor), None) => Some(Verifier::from_anchor(anchor)),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    fn anchor_of(text: &str) -> Anchor {
        made::anchor_from_text(text.as_bytes()).unwrap()
    }
}
";
        let made = "
use std::fmt;

#[derive(Clone, PartialEq, Eq)]
pub struct Anchor {
    key: [u8; Verifier::LEN],
    made_at: Timestamp,
}

impl Anchor {
    #[must_use]
    pub fn fingerprint(&self) -> String {
        to_hex(&self.key[..8])
    }

    #[must_use]
    pub fn made_at(&self) -> &Timestamp {
        &self.made_at
    }
}

pub(super) fn anchor_key(anchor: &Anchor) -> [u8; Verifier::LEN] {
    anchor.key
}

impl fmt::Debug for Anchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, \"Anchor({}, made {})\", self.fingerprint(), self.made_at.as_str())
    }
}

pub(super) fn anchor_from_text(bytes: &[u8]) -> Result<Anchor, String> {
    let disk: OnDisk = parse(bytes)?;
    let mut key = [0; Verifier::LEN];
    key.copy_from_slice(&disk.key);
    Ok(Anchor {
        key,
        made_at: disk.made_at,
    })
}
";
        [
            (SIGNED, signed),
            (VERIFIER, verifier),
            (KEY, key),
            (ANCHOR, anchor),
            (MADE, made),
        ]
        .into_iter()
        .map(|(file, text)| (file.to_owned(), text.to_owned()))
        .collect()
    }

    /// The violations of `tree()` with `added` put at the end of `file`.
    fn with(file: &str, added: &str) -> Vec<String> {
        let mut sources = tree();
        sources.entry(file.to_owned()).or_default().push_str(added);
        check(&sources).iter().map(ToString::to_string).collect()
    }

    fn one_saying(found: &[String], words: &str) {
        assert!(
            found.len() == 1 && found[0].contains(words),
            "wanted one violation saying {words:?}: {found:#?}"
        );
    }

    fn some_saying(found: &[String], words: &str) {
        assert!(
            found.iter().any(|one| one.contains(words)),
            "wanted a violation saying {words:?}: {found:#?}"
        );
    }

    #[test]
    fn the_tree_as_it_is_follows_the_rule() {
        let found: Vec<String> = check(&tree()).iter().map(ToString::to_string).collect();
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn a_verifier_from_the_key_file_under_an_allowed_name_is_refused() {
        // The review's case: `verifier` is a maker's name, but not in
        // `KeyFile`.
        let found = with(
            KEY,
            "impl KeyFile {\n    pub fn verifier(&self) -> Verifier {\n        Verifier::from_key_bytes(self.public_key)\n    }\n}\n",
        );
        one_saying(&found, "names `from_key_bytes` in `KeyFile::verifier`");
        let found = with(
            KEY,
            "impl KeyFile {\n    pub fn verifier(&self) -> Verifier {\n        Verifier(self.public_key)\n    }\n}\n",
        );
        one_saying(&found, "builds a `Verifier` in `KeyFile::verifier`");
    }

    #[test]
    fn a_verifier_in_brace_form_is_refused() {
        let found = with(
            VERIFIER,
            "impl Verifier {\n    pub fn of_bytes(bytes: [u8; 32]) -> Self {\n        Self { 0: bytes }\n    }\n}\n",
        );
        one_saying(&found, "builds a `Verifier` in `Verifier::of_bytes`");
        let found = with(
            SIGNED,
            "fn other(b: [u8; 32]) -> Verifier {\n    Verifier { 0: b }\n}\n",
        );
        one_saying(&found, "builds a `Verifier` in `other`");
    }

    #[test]
    fn a_verifier_through_a_path_is_refused() {
        let found = with(
            KEY,
            "fn other(b: [u8; 32]) -> Verifier {\n    super::Verifier(b)\n}\n",
        );
        one_saying(&found, "builds a `Verifier` in `other`");
    }

    /// The second review's first case: outside its own module the compiler
    /// refuses the name as a function, since its field is private there.
    #[test]
    fn the_name_as_a_function_in_its_own_module_is_refused() {
        let found = with(
            VERIFIER,
            "pub fn planted(bytes: [u8; 32]) -> Verifier {\n    Some(bytes).map(Verifier).unwrap()\n}\n",
        );
        one_saying(
            &found,
            "names `Verifier` in code, not in a path, in `planted`",
        );
    }

    #[test]
    fn self_as_a_function_in_its_own_module_is_refused() {
        let found = with(
            VERIFIER,
            "impl Verifier {\n    pub fn of(bytes: [u8; 32]) -> Self {\n        Some(bytes).map(Self).unwrap()\n    }\n}\n",
        );
        one_saying(
            &found,
            "names `Verifier` in code, not in a path, in `Verifier::of`",
        );
    }

    #[test]
    fn a_maker_nested_in_another_function_is_refused() {
        let found = with(
            KEY,
            "impl PersonKey {\n    pub fn planted(bytes: [u8; 32]) -> Verifier {\n        fn verifier(b: [u8; 32]) -> Verifier {\n            Verifier::from_key_bytes(b)\n        }\n        verifier(bytes)\n    }\n}\n",
        );
        one_saying(
            &found,
            "names `from_key_bytes` in `PersonKey::planted::verifier`",
        );
    }

    #[test]
    fn a_traits_method_named_as_a_caller_is_refused() {
        let found = with(
            KEY,
            "pub trait Plant { fn verifier(b: [u8; 32]) -> Verifier; }\nimpl Plant for PersonKey {\n    fn verifier(b: [u8; 32]) -> Verifier {\n        Verifier::from_key_bytes(b)\n    }\n}\n",
        );
        one_saying(
            &found,
            "names `from_key_bytes` in `<PersonKey as Plant>::verifier`",
        );
        // In a trait's own default method too.
        let found = with(
            KEY,
            "pub trait Plant {\n    fn verifier(b: [u8; 32]) -> Verifier {\n        Verifier::from_key_bytes(b)\n    }\n}\n",
        );
        one_saying(&found, "names `from_key_bytes` in `verifier`");
    }

    #[test]
    fn a_caller_of_the_same_name_in_an_inline_module_is_refused() {
        let found = with(
            KEY,
            "mod sneaky {\n    pub struct PersonKey;\n    impl PersonKey {\n        pub fn verifier() -> super::Verifier {\n            super::Verifier::from_key_bytes([7; 32])\n        }\n    }\n}\n",
        );
        one_saying(
            &found,
            "names `from_key_bytes` in `sneaky::PersonKey::verifier`",
        );
    }

    #[test]
    fn a_field_changed_in_its_own_module_is_refused() {
        for (code, says) in [
            ("v.0 = b;", "writes the field `0`"),
            ("v.0[3] ^= 1;", "writes the field `0`"),
            (
                "v.0[..4].copy_from_slice(&b[..4]);",
                "changes, by a method, the field `0`",
            ),
            ("v.0.fill(7);", "changes, by a method, the field `0`"),
            (
                "for byte in v.0.iter_mut() { *byte = 0; }",
                "changes, by a method, the field `0`",
            ),
        ] {
            let found = with(
                VERIFIER,
                &format!("pub fn rekey(v: &Verifier, b: [u8; 32]) {{\n    {code}\n}}\n"),
            );
            one_saying(&found, says);
        }
        let found = with(
            MADE,
            "fn rekey(anchor: &Anchor, k: [u8; 32]) {\n    anchor.key = k;\n}\n",
        );
        one_saying(&found, "writes the field `key`");
        // Reading one is not changing it.
        let found = with(
            VERIFIER,
            "fn same(a: &Verifier, b: &Verifier) -> bool {\n    a.0 == b.0 && a.0 <= b.0\n}\n",
        );
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn mut_in_its_own_module_outside_its_maker_is_refused() {
        let found = with(
            VERIFIER,
            "fn rekey(v: &Verifier) -> [u8; 32] {\n    let r = &mut v.clone();\n    r.as_bytes().to_owned()\n}\n",
        );
        one_saying(&found, "is `mut` in `rekey`");
        let found = with(
            MADE,
            "impl Anchor {\n    fn rekey(&mut self, k: [u8; 32]) {\n        let Self { ref mut key, .. } = self;\n        *key = k;\n    }\n}\n",
        );
        some_saying(
            &found,
            "names `Anchor` in code, not in a path, in `Anchor::rekey`",
        );
        some_saying(&found, "is `mut` in `Anchor::rekey`");
    }

    #[test]
    fn unsafe_a_module_a_macro_or_an_attribute_in_its_own_module_is_refused() {
        let found = with(
            VERIFIER,
            "fn rekey(v: &Verifier) {\n    unsafe { core::ptr::read(v) };\n}\n",
        );
        one_saying(&found, "is `unsafe` in `rekey`");
        let found = with(VERIFIER, "mod below;\n");
        one_saying(&found, "declares a module");
        let found = with(VERIFIER, "planted!(Verifier);\n");
        some_saying(&found, "calls the macro `planted!`");
        let found = with(VERIFIER, "#[planted]\nfn later() {}\n");
        one_saying(&found, "carries the attribute `planted`");
        let found = with(VERIFIER, "use crate::other::write;\n");
        one_saying(&found, "names `write` other than as the standard macro");
        let found = with(
            "crates/cineris-policy/src/lib.rs",
            "macro_rules! write {\n    ($v:expr, $b:expr) => {\n        $v.0 = $b\n    };\n}\n",
        );
        one_saying(&found, "declares a macro `write!`");
    }

    #[test]
    fn the_name_held_in_a_value_in_its_own_module_is_refused() {
        let found = with(
            VERIFIER,
            "pub(crate) const MAKE: fn([u8; 32]) -> Verifier = Verifier;\n",
        );
        one_saying(
            &found,
            "names `Verifier` in code, not in a path, outside any function",
        );
        let found = with(
            VERIFIER,
            "pub(crate) static HELD: Holder = Holder { make: Verifier };\n",
        );
        one_saying(
            &found,
            "names `Verifier` in code, not in a path, outside any function",
        );
    }

    #[test]
    fn a_kept_type_renamed_is_refused() {
        let found = with(KEY, "use super::Verifier as Key;\n");
        one_saying(&found, "renames `Verifier`");
        let found = with(KEY, "type V = super::Verifier;\n");
        one_saying(&found, "renames `Verifier`");
        // A type that only holds one is not another name for it.
        let found = with(
            KEY,
            "pub type LiveKey = Arc<dyn Fn() -> Option<Verifier> + Send + Sync>;\n",
        );
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn a_const_after_a_maker_is_refused() {
        let found = with(KEY, "pub const PLANTED: Verifier = Verifier([7; 32]);\n");
        one_saying(&found, "builds a `Verifier` outside any function");
    }

    #[test]
    fn a_macro_that_builds_one_is_refused() {
        let found = with(
            SIGNED,
            "macro_rules! planted {\n    ($bytes:expr) => {\n        Verifier($bytes)\n    };\n}\n",
        );
        one_saying(&found, "builds a `Verifier` outside any function");
    }

    #[test]
    fn code_after_a_test_module_is_read() {
        let found = with(
            ANCHOR,
            "fn later() -> Anchor {\n    Anchor { key: [7; 32], made_at: at() }\n}\n",
        );
        one_saying(&found, "builds an `Anchor` in `later`");
    }

    #[test]
    fn a_build_under_a_feature_is_refused_and_one_under_test_is_not() {
        let found = with(
            SIGNED,
            "#[cfg(feature = \"test-support\")]\nimpl Verifier {\n    pub fn for_tests(b: [u8; 32]) -> Self {\n        Self(b)\n    }\n}\n",
        );
        one_saying(&found, "builds a `Verifier` in `Verifier::for_tests`");
        let found = with(
            SIGNED,
            "#[cfg(test)]\nimpl Verifier {\n    pub fn for_tests(b: [u8; 32]) -> Self {\n        Self(b)\n    }\n}\n",
        );
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn the_makers_passed_as_a_value_or_called_elsewhere_are_refused() {
        let found = with(
            ANCHOR,
            "fn all(texts: &[&[u8]]) -> Vec<Result<Anchor, String>> {\n    texts.iter().copied().map(made::anchor_from_text).collect()\n}\n",
        );
        one_saying(&found, "names `anchor_from_text` in `all`");
        let found = with(
            ANCHOR,
            "impl Holding {\n    pub fn read(bytes: &[u8]) -> Result<Anchor, String> {\n        made::anchor_from_text(bytes)\n    }\n}\n",
        );
        one_saying(&found, "names `anchor_from_text` in `Holding::read`");
        // `Anchor::read` itself goes through the private `read`, which
        // first asks where the anchor holds: a direct call would skip that.
        let found = with(
            ANCHOR,
            "impl Anchor {\n    pub fn read_now(bytes: &[u8]) -> Result<Anchor, String> {\n        made::anchor_from_text(bytes)\n    }\n}\n",
        );
        one_saying(&found, "names `anchor_from_text` in `Anchor::read_now`");
        // Not even by its one caller.
        let found = with(
            ANCHOR,
            "fn read(texts: &[&[u8]]) -> Vec<Result<Anchor, String>> {\n    texts.iter().copied().map(made::anchor_from_text).collect()\n}\n",
        );
        one_saying(&found, "names `anchor_from_text` in `read`");
        let found = with(ANCHOR, "use made::anchor_from_text as parse;\n");
        one_saying(&found, "names `anchor_from_text` outside any function");
        let found = with(
            KEY,
            "impl PersonKey {\n    pub fn maker() -> fn([u8; 32]) -> Verifier {\n        Verifier::from_key_bytes\n    }\n}\n",
        );
        one_saying(&found, "names `from_key_bytes` in `PersonKey::maker`");
    }

    #[test]
    fn a_public_maker_is_refused() {
        let mut sources = tree();
        let verifier =
            sources[VERIFIER].replace("pub(super) fn from_key_bytes", "pub fn from_key_bytes");
        sources.insert(VERIFIER.to_owned(), verifier);
        let found: Vec<String> = check(&sources).iter().map(ToString::to_string).collect();
        one_saying(&found, "`from_key_bytes` is public");
    }

    #[test]
    fn a_public_field_or_a_derived_maker_is_refused() {
        let mut sources = tree();
        let verifier = sources[VERIFIER].replace("Verifier([u8;", "Verifier(pub [u8;");
        sources.insert(VERIFIER.to_owned(), verifier);
        let found: Vec<String> = check(&sources).iter().map(ToString::to_string).collect();
        one_saying(&found, "a field of `Verifier` is public");

        for derived in ["Default", "serde::Deserialize", "bytemuck::Zeroable"] {
            let mut sources = tree();
            let made = sources[MADE].replace(
                "#[derive(Clone, PartialEq, Eq)]",
                &format!("#[derive(Clone, {derived})]"),
            );
            sources.insert(MADE.to_owned(), made);
            let found: Vec<String> = check(&sources).iter().map(ToString::to_string).collect();
            let last = derived.rsplit("::").next().unwrap_or(derived);
            one_saying(&found, &format!("`Anchor` derives `{last}`"));
        }
    }

    #[test]
    fn a_making_trait_implemented_for_a_kept_type_is_refused() {
        let found = with(
            SIGNED,
            "impl From<[u8; 32]> for Verifier {\n    fn from(bytes: [u8; 32]) -> Self {\n        PersonKey::planted(bytes).verifier()\n    }\n}\n",
        );
        one_saying(&found, "implements `From` for `Verifier`");
    }

    #[test]
    fn a_kept_type_moved_is_named() {
        let mut sources = tree();
        sources.remove(VERIFIER);
        let found: Vec<String> = check(&sources).iter().map(ToString::to_string).collect();
        some_saying(&found, "`Verifier` is not declared here");
        some_saying(&found, "`from_key_bytes` is not declared here");
    }

    #[test]
    fn another_type_of_the_same_name_in_another_crate_is_not_read() {
        let found = with(
            "crates/cineris-tui/src/app/scroll.rs",
            "pub(crate) struct Anchor { pub(crate) row: usize }\nfn top() -> Anchor {\n    Anchor { row: 0 }\n}\n",
        );
        assert!(found.is_empty(), "{found:#?}");
    }
}
