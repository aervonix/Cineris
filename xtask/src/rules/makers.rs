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
//! `anchor_from_text`). The types' fields are private, so the compiler
//! keeps other modules from building them; this rule keeps their own
//! modules to the makers [`KEPT`] names:
//!
//! - a kept type is built (`T(…)`, `T { … }`, or `Self(…)` and
//!   `Self { … }` in an `impl` of it) only inside one of its makers, told
//!   apart by its file, the `impl` it is in and its name: not in a `const`,
//!   a `static` or a macro, and not in another function of the same name;
//! - it is not renamed (`use … T as U`, `type U = T`), which would hide a
//!   build from the first point;
//! - its fields are not public, it derives neither `Default` nor
//!   `Deserialize`, and nothing implements `Default`, `Deserialize`,
//!   `From`, `TryFrom` or `FromStr` for it;
//! - a maker that is a free function ([`CALLED_ONLY_BY`]) is named only
//!   where it is declared and in a call from the one function allowed to
//!   call it, never passed as a value.
//!
//! Test code (`#[cfg(test)]`, `#[test]`) is not read, since no other crate
//! can reach it. Code under any other `cfg`, a feature's included, is read.

use std::collections::BTreeMap;
use std::ops::Range;

use super::Violation;
use super::rust_source::{matching, test_module_files, test_modules};
use crate::mutate::lex::{self, Token};

/// A type that only its makers build.
struct Kept {
    name: &'static str,
    /// The sources of the crate that declares it: outside them, the
    /// compiler keeps its fields private.
    crate_src: &'static str,
    /// The file that declares it.
    declared: &'static str,
    /// Its makers: the file, the `impl` the function is in (empty for a
    /// free function), and the function's name.
    makers: &'static [(&'static str, &'static str, &'static str)],
}

const POLICY: &str = "crates/cineris-policy/src/";

/// The kept types and their makers.
const KEPT: [Kept; 2] = [
    Kept {
        name: "Verifier",
        crate_src: POLICY,
        declared: "crates/cineris-policy/src/signed.rs",
        makers: &[
            (
                "crates/cineris-policy/src/signed/key.rs",
                "PersonKey",
                "verifier",
            ),
            // C4's, pending the owner: this line goes if C4 goes.
            (
                "crates/cineris-policy/src/signed/anchor.rs",
                "Verifier",
                "from_anchor",
            ),
        ],
    },
    Kept {
        name: "Anchor",
        crate_src: POLICY,
        declared: "crates/cineris-policy/src/signed/anchor.rs",
        makers: &[(
            "crates/cineris-policy/src/signed/anchor.rs",
            "",
            "anchor_from_text",
        )],
    },
];

/// A free function that makes a kept type, and the one function that may
/// call it: for `anchor_from_text`, the private `read` that `Anchor::read`
/// calls with where the anchor holds (a seam its tests use; it takes a
/// path, never bytes).
struct Only {
    name: &'static str,
    crate_src: &'static str,
    file: &'static str,
    /// The caller's `impl` and name.
    caller: (&'static str, &'static str),
}

const CALLED_ONLY_BY: [Only; 1] = [Only {
    name: "anchor_from_text",
    crate_src: POLICY,
    file: "crates/cineris-policy/src/signed/anchor.rs",
    caller: ("", "read"),
}];

/// Traits whose implementation for a kept type would be a way to build one
/// from something else.
const MAKING_TRAITS: [&str; 5] = ["Default", "Deserialize", "From", "TryFrom", "FromStr"];

/// Every break of the rule in `sources`.
pub(super) fn check(sources: &BTreeMap<String, String>) -> Vec<Violation> {
    let mut violations = Vec::new();
    for kept in &KEPT {
        let declared = sources.get(kept.declared).is_some_and(|source| {
            let all = lex::tokens(source);
            all.windows(2)
                .any(|pair| pair[0].text(source) == "struct" && pair[1].text(source) == kept.name)
        });
        if !declared {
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
    let test_files = test_module_files(sources);
    for (file, source) in sources {
        if test_files.contains(file) {
            continue;
        }
        let kept: Vec<&Kept> = KEPT
            .iter()
            .filter(|kept| file.starts_with(kept.crate_src) && source.contains(kept.name))
            .collect();
        let only: Vec<&Only> = CALLED_ONLY_BY
            .iter()
            .filter(|only| file.starts_with(only.crate_src) && source.contains(only.name))
            .collect();
        if !kept.is_empty() || !only.is_empty() {
            violations.extend(in_file(file, source, &kept, &only));
        }
    }
    violations
}

/// The breaks of the rule in one file.
fn in_file(file: &str, source: &str, kept: &[&Kept], only: &[&Only]) -> Vec<Violation> {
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
        let (in_impl, in_fn) = places.at(index);
        for kept in kept {
            let named = word == kept.name;
            let built = matches!(next, Some("(" | "{"))
                && (named || (word == "Self" && in_impl == kept.name))
                && !places.in_header(index)
                && !not_a_build(source, &all, index);
            if built && !kept.makers.contains(&(file, in_impl, in_fn)) {
                violations.push(Violation::new(
                    file,
                    line(index),
                    format!(
                        "builds {} {}: only {} may (the signed approvals' design review, \
                         finding 10). Call one of them; or, if this is to be a new way to one, \
                         say why in the decision record and add it to `KEPT` \
                         (xtask/src/rules/makers.rs).",
                        one_of(kept.name),
                        place_named(in_impl, in_fn),
                        makers_named(kept)
                    ),
                ));
            }
            let renamed = (named && next == Some("as"))
                || (word == "type" && alias_names(source, &all, index, kept.name, in_impl));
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
                            "declares another `{}`: the one in {} is the one only its makers \
                             build. Give this one another name.",
                            kept.name, kept.declared
                        ),
                    ));
                }
                violations.extend(declaration(file, source, &all, index, kept.name));
            }
        }
        for only in only {
            if word != only.name {
                continue;
            }
            let declaration = index > 0 && text(index - 1) == "fn" && file == only.file;
            let called_by_its_caller =
                next == Some("(") && file == only.file && (in_impl, in_fn) == only.caller;
            if !declaration && !called_by_its_caller {
                violations.push(Violation::new(
                    file,
                    line(index),
                    format!(
                        "names `{}` {}: only `{}` may call it, and nothing may pass it on. \
                         Call `{}` instead (xtask/src/rules/makers.rs).",
                        only.name,
                        place_named(in_impl, in_fn),
                        qualified(only.caller),
                        qualified(only.caller)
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
                     its makers may build one (xtask/src/rules/makers.rs).",
                    item.name
                ),
            ));
        }
    }
    violations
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

fn place_named(in_impl: &str, in_fn: &str) -> String {
    match (in_impl.is_empty(), in_fn.is_empty()) {
        (_, false) => format!("in `{}`", qualified((in_impl, in_fn))),
        (false, true) => format!("in an `impl {in_impl}` outside any function"),
        (true, true) => "outside any function (a `const`, a `static` or a macro)".to_owned(),
    }
}

fn makers_named(kept: &Kept) -> String {
    let names: Vec<String> = kept
        .makers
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
/// public field, or a derived `Default` or `Deserialize`.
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
        if let Some(derived) = (at + 2..close)
            .map(text)
            .find(|word| matches!(*word, "Default" | "Deserialize"))
        {
            violations.push(Violation::new(
                file,
                line(at),
                format!(
                    "`{name}` derives `{derived}`, a way to build one from nothing or from \
                     text. Take it off (xtask/src/rules/makers.rs)."
                ),
            ));
        }
    }
    violations
}

/// An `impl` block: its header (from `impl` to before its `{`), its body,
/// and the name of the type it is for.
struct Impl {
    header: Range<usize>,
    body: Range<usize>,
    name: String,
}

/// Where the `impl` blocks and the functions of a file are.
struct Places {
    impls: Vec<Impl>,
    /// Each function's body, and its name.
    functions: Vec<(Range<usize>, String)>,
}

impl Places {
    fn of(source: &str, all: &[Token]) -> Self {
        let text = |at: usize| all[at].text(source);
        let mut impls = Vec::new();
        let mut functions = Vec::new();
        for index in 0..all.len() {
            match text(index) {
                "impl"
                    if index == 0
                        || matches!(text(index - 1), "}" | ";" | "]" | "{" | "unsafe") =>
                {
                    if let Some(open) = body_open(source, all, index)
                        && let Some(close) = matching(source, all, open)
                    {
                        impls.push(Impl {
                            header: index..open,
                            body: open..close + 1,
                            name: self_type(source, all, index, open),
                        });
                    }
                }
                "fn" if index + 1 < all.len() && is_word(text(index + 1)) => {
                    if let Some(open) = body_open(source, all, index)
                        && let Some(close) = matching(source, all, open)
                    {
                        functions.push((open..close + 1, text(index + 1).to_owned()));
                    }
                }
                _ => {}
            }
        }
        Self { impls, functions }
    }

    /// The `impl` and the function `index` is in, innermost; empty where
    /// there is none.
    fn at(&self, index: usize) -> (&str, &str) {
        let in_impl = self
            .impls
            .iter()
            .filter(|item| item.body.contains(&index))
            .max_by_key(|item| item.body.start)
            .map_or("", |item| item.name.as_str());
        let in_fn = self
            .functions
            .iter()
            .filter(|(body, _)| body.contains(&index))
            .max_by_key(|(body, _)| body.start)
            .map_or("", |(_, name)| name.as_str());
        (in_impl, in_fn)
    }

    fn in_header(&self, index: usize) -> bool {
        self.impls.iter().any(|item| item.header.contains(&index))
    }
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

/// The name of the type an `impl` from `start` to `open` is for: after its
/// last `for` (not `for<'a>`), or after `impl` and its generics; the last
/// word of the path, before its own generics or a `where`.
fn self_type(source: &str, all: &[Token], start: usize, open: usize) -> String {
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
    if let Some(after_for) = (from..open)
        .rev()
        .find(|&at| text(at) == "for" && (at + 1 >= open || text(at + 1) != "<"))
    {
        from = after_for + 1;
    }
    let mut name = "";
    for at in from..open {
        match text(at) {
            "<" | "where" => break,
            word if is_word(word) && !matches!(word, "dyn" | "mut") => name = word,
            _ => {}
        }
    }
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::check;

    const SIGNED: &str = "crates/cineris-policy/src/signed.rs";
    const KEY: &str = "crates/cineris-policy/src/signed/key.rs";
    const ANCHOR: &str = "crates/cineris-policy/src/signed/anchor.rs";

    /// The kept types as the tree has them, cut down.
    fn tree() -> BTreeMap<String, String> {
        let signed = "
/// The public half of the person's key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Verifier([u8; Self::LEN]);

impl Verifier {
    pub const LEN: usize = 32;

    pub fn verify(&self, statement: &Statement) -> bool {
        check(&self.0, statement)
    }
}

impl fmt::Debug for Verifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, \"Verifier({})\", self.fingerprint())
    }
}

impl Signature {
    pub fn from_bytes(bytes: [u8; Self::LEN]) -> Self {
        Self(bytes)
    }
}

#[cfg(test)]
mod tests {
    fn any() -> Verifier {
        Verifier([0xff; 32])
    }
}
";
        let key = "
impl PersonKey {
    pub fn verifier(&self) -> Verifier {
        let mut bytes = [0; Verifier::LEN];
        bytes.copy_from_slice(self.pair.public_key().as_ref());
        Verifier(bytes)
    }
}
";
        let anchor = "
#[derive(Clone, PartialEq, Eq)]
pub struct Anchor {
    key: [u8; Verifier::LEN],
    made_at: Timestamp,
}

impl Anchor {
    pub fn read(path: &Path) -> Result<Option<Self>, AnchorError> {
        read(path, &holds_here())
    }

    pub fn is_made_by(&self, key: &PersonKey) -> bool {
        let Self { key: mine, .. } = self;
        key.verifier().0 == *mine
    }
}

impl fmt::Debug for Anchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, \"Anchor({})\", self.fingerprint())
    }
}

fn read(path: &Path, holding: &Holding) -> Result<Option<Anchor>, AnchorError> {
    if let Some(reason) = &holding.refusal {
        return Err(AnchorError::DoesNotHold { reason: reason.clone() });
    }
    let bytes = admin_file::read_below(root_of(path), path)?;
    anchor_from_text(&bytes).map(Some).map_err(AnchorError::from)
}

fn anchor_from_text(bytes: &[u8]) -> Result<Anchor, String> {
    let disk: OnDisk = parse(bytes)?;
    Ok(Anchor {
        key: disk.key,
        made_at: disk.made_at,
    })
}

impl Verifier {
    pub fn from_anchor(anchor: &Anchor) -> Self {
        Self(anchor.key)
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
        anchor_from_text(text.as_bytes()).unwrap()
    }

    fn planted() -> Anchor {
        Anchor { key: [7; 32], made_at: at() }
    }
}
";
        [(SIGNED, signed), (KEY, key), (ANCHOR, anchor)]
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
            "impl KeyFile {\n    pub fn verifier(&self) -> Verifier {\n        Verifier(self.public_key)\n    }\n}\n",
        );
        one_saying(&found, "builds a `Verifier` in `KeyFile::verifier`");
    }

    #[test]
    fn a_verifier_in_brace_form_is_refused() {
        let found = with(
            SIGNED,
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
    fn the_anchors_maker_passed_as_a_value_or_called_elsewhere_is_refused() {
        let found = with(
            ANCHOR,
            "fn all(texts: &[&[u8]]) -> Vec<Result<Anchor, String>> {\n    texts.iter().copied().map(anchor_from_text).collect()\n}\n",
        );
        one_saying(&found, "names `anchor_from_text` in `all`");
        let found = with(
            ANCHOR,
            "impl Holding {\n    pub fn read(bytes: &[u8]) -> Result<Anchor, String> {\n        anchor_from_text(bytes)\n    }\n}\n",
        );
        one_saying(&found, "names `anchor_from_text` in `Holding::read`");
        // `Anchor::read` itself goes through the private `read`, which
        // first asks where the anchor holds: a direct call would skip that.
        let found = with(
            ANCHOR,
            "impl Anchor {\n    pub fn read_now(bytes: &[u8]) -> Result<Anchor, String> {\n        anchor_from_text(bytes)\n    }\n}\n",
        );
        one_saying(&found, "names `anchor_from_text` in `Anchor::read_now`");
    }

    #[test]
    fn a_public_field_or_a_derived_maker_is_refused() {
        let mut sources = tree();
        let signed = sources[SIGNED].replace("Verifier([u8;", "Verifier(pub [u8;");
        sources.insert(SIGNED.to_owned(), signed);
        let found: Vec<String> = check(&sources).iter().map(ToString::to_string).collect();
        one_saying(&found, "a field of `Verifier` is public");

        let mut sources = tree();
        let anchor = sources[ANCHOR].replace(
            "#[derive(Clone, PartialEq, Eq)]",
            "#[derive(Clone, Default)]",
        );
        sources.insert(ANCHOR.to_owned(), anchor);
        let found: Vec<String> = check(&sources).iter().map(ToString::to_string).collect();
        one_saying(&found, "`Anchor` derives `Default`");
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
        sources.remove(SIGNED);
        let found: Vec<String> = check(&sources).iter().map(ToString::to_string).collect();
        one_saying(&found, "`Verifier` is not declared here");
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
