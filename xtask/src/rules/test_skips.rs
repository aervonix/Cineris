//! A system test that cannot run on this machine skips through the test
//! kit's `skip`, so that the skip is counted (`docs/testing-and-ci.md`, "A
//! test that cannot run here", since the thirteenth tooling step).
//!
//! A test that prints a reason and returns passes, to nextest, and nothing
//! outside it can count it. `cineris_testkit::skip` prints the same reason
//! and records it, and `cargo xtask test` and `ci` say after the run how
//! many tests skipped and why. So in a function named `sys_…` the rule
//! refuses the forms a skip took before:
//!
//! - a `println!(…);` or `eprintln!(…);` followed by a bare `return` in
//!   its block, with or without statements between (`eprintln!(…); stop();
//!   return;`);
//! - a match arm that is a bare `return` (`None => return,`);
//! - a `let … else { return }` (or `{ return; }`) whose expression calls no
//!   function of the crate that records a skip: one whose body calls
//!   `skip(`, or calls another such function (the sandbox's tests'
//!   `enforcing()`, the core's `enforcing_here()` through the adversary's
//!   `Reach::run`).
//!
//! An early `return` that is not a skip (a test binary's role as a child,
//! a test that is done) says so on its line or the line before:
//! `// not a skip: WHY`. Nor is one after the test has checked something
//! (below): there the plain print and return is the form to use.
//!
//! **A record means the whole test did not run** ([`whole_skips`]). A
//! break whose tests all recorded a skip is not judged on that machine, so
//! a test that recorded one and then checked something would set aside a
//! break it catches. So in every test (`#[test]`, `sys_…`, `perf_…`) of the
//! crates read, a call of `skip` is returned at once (`return
//! cineris_testkit::skip(…)`), and so is every call, in a test or a helper,
//! of a helper that records: `let … = helper(…) else { return };`, `if
//! !helper(…) { return; }` (assertions may come first), the call as the
//! test's last statement, or, in a helper, as its answer (`skipped(…);
//! None`), which puts the helper's own callers under the rule. A helper
//! some of whose callers carry on (one that makes a link, and leaves the
//! rest of the test to run without it) prints and records nothing; the
//! callers that return record there. The helpers that record, on the tree
//! of the thirteenth tooling step, each with every caller returning on its
//! answer: the sandbox's tests' `enforcing()` and `own_mount_namespace()`,
//! the core's `enforcing_here()` and through it `Reach::run`, the core's
//! trust tests' `project()`, the system tests' `enforcing()` and `node()`,
//! the RPC tests' `probing()`, the session's `has_git()`, and the tools'
//! `skipped()` and through it `bench::shell` and each shell's `run`.
//!
//! A helper's answer is returned on alone: in `if !has_git() && other() {
//! return; }` the test may carry on with no git, so a recording helper's
//! call beside `&&` or `||` is refused.
//!
//! **Nor after a check** ([`checked_before`]): a test that has asserted
//! something has run in part, and a skip it records after that would set a
//! break aside that the assertion catches. So in a test, a call of `skip`
//! or of a recording helper after an `assert…!`, `debug_assert…!` or
//! `panic!` made as a statement of the test (an attribute before it
//! included) is refused: anywhere before the call, in any block; in a
//! loop's body, after the call too, since the next round records after it;
//! and in a closure that ran before the call, `let`-bound and called, or
//! handed to a call that ends before it. The checks that say what to do
//! when something is missing are not counted: one inside an `if` or `else`
//! block that returns (an earlier skip's `assert!(!in_ci())`), in a match
//! arm, or inside an expression (`.unwrap_or_else(|| panic!(…))`). A `.unwrap()` or
//! `.expect(…)` is not counted at all: a test's set-up is full of them,
//! and counting them refused nearly every skip on the tree, most of them
//! right.
//!
//! It reads the functions by token ([`crate::mutate::lex`]), in every file
//! of the crates but [`UNREAD`]'s, and knows a helper by its name: a bare
//! name is the helper's in its own file, where a `use` brings it in (under
//! its own name or another, `use a::run as go;`), and in a file that
//! brings in every name of its module (`use a::shell::*;`), and not where
//! the caller binds or defines the name itself.
//!
//! **What it cannot see.** A skip written another way (an `if` that
//! returns with no print); a closure's `return` inside a test, taken as the
//! test's own; a check made by `.expect(…)` or `.unwrap()` (as in the
//! extension tests' `a_link_outside_that_leads_in_is_judged_where_it_leads`,
//! which returns with no record for that reason); a check in a helper
//! function the test called; a helper re-exported under another path
//! (`pub use`) in a crate other than its own.

use std::collections::{BTreeMap, BTreeSet};

use super::Violation;
use crate::mutate::lex;

/// What marks an early `return` as not a skip, with the reason after it.
const ALLOW: &str = "// not a skip:";

/// The crates not read, and why.
const UNREAD: [(&str, &str); 1] = [(
    "crates/cineris-base/",
    "the test kit depends on it, so its tests cannot call the test kit's `skip`",
)];

/// The macros whose line, followed by `return`, is a skip's reason.
const PRINTS: [&str; 2] = ["println", "eprintln"];

/// The name of the crate folder `file` is in (`crates/cineris-core/`).
fn crate_of(file: &str) -> Option<&str> {
    let rest = file.strip_prefix("crates/")?;
    let end = rest.find('/')?;
    Some(&file[.."crates/".len() + end + 1])
}

/// Checks every crate's tests and their helpers.
pub(super) fn check(sources: &BTreeMap<String, String>) -> Vec<Violation> {
    let mut by_crate: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (file, source) in sources {
        if let Some(krate) = crate_of(file)
            && file.ends_with(".rs")
            && !UNREAD.iter().any(|(unread, _)| *unread == krate)
        {
            by_crate
                .entry(krate)
                .or_default()
                .push((file.as_str(), source.as_str()));
        }
    }
    let mut violations = Vec::new();
    for files in by_crate.values() {
        let has_sys = files.iter().any(|(_, source)| source.contains("fn sys_"));
        let has_skip = files.iter().any(|(_, source)| source.contains("skip("));
        if !has_sys && !has_skip {
            continue;
        }
        let lexed: Vec<(&str, &str, Vec<Function>)> = files
            .iter()
            .map(|(file, source)| (*file, *source, functions(file, source)))
            .collect();
        let recorders = recorders(lexed.iter().flat_map(|(_, _, functions)| functions));
        for (file, source, functions) in &lexed {
            for function in functions {
                if function.name.starts_with("sys_") {
                    violations.extend(check_function(file, source, function, &recorders));
                }
                violations.extend(whole_skips(file, source, function, &recorders));
            }
        }
    }
    violations
}

/// A function of a file: its name, the paths it is called by besides its
/// bare name (its module's, its `impl`'s type), whether it is a test, and
/// the tokens of its body that are its own (a function written inside it
/// is not), as `(text, offset)`, braces included; and its file, the names
/// its file's `use` items bring in (and under which names, and the modules
/// whose every name a glob brings in), and the names it binds itself.
struct Function {
    name: String,
    owners: Vec<String>,
    file: String,
    imports: BTreeSet<String>,
    aliases: BTreeMap<String, String>,
    globs: BTreeSet<String>,
    locals: BTreeSet<String>,
    test: bool,
    body: Vec<(String, usize)>,
}

/// A helper that records a skip: its name, the paths it is called by, and
/// its file (none for the test kit's `skip`, whose bare name is its own
/// everywhere).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Recorder {
    name: String,
    owners: Vec<String>,
    file: String,
}

/// The test kit's own `skip`.
fn the_test_kits_skip() -> Recorder {
    Recorder {
        name: "skip".to_owned(),
        owners: vec!["cineris_testkit".to_owned(), "skip".to_owned()],
        file: String::new(),
    }
}

/// The name a function of `file` is called by from another module: the
/// file's stem, or its folder's for a `mod.rs`; the crate's root's
/// functions are called through `crate`.
fn module_of(file: &str) -> String {
    let path = std::path::Path::new(file);
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    match stem.as_str() {
        "main" | "lib" => "crate".to_owned(),
        "mod" => path
            .parent()
            .and_then(|parent| parent.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        _ => stem,
    }
}

/// Whether `text` is an identifier (a function's name; a type `fn(…)` has
/// none).
fn is_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The `impl` blocks of a file, each by its type's name and the range of
/// its braces.
fn impls(all: &[lex::Token], source: &str) -> Vec<(String, usize, usize)> {
    let text = |index: usize| all[index].text(source);
    let mut found = Vec::new();
    for index in 0..all.len() {
        if text(index) != "impl" {
            continue;
        }
        let Some(open) = (index + 1..all.len()).find(|&at| matches!(text(at), "{" | ";")) else {
            continue;
        };
        if text(open) == ";" {
            continue;
        }
        let header: Vec<&str> = (index + 1..open).map(text).collect();
        let after_for = header
            .iter()
            .position(|word| *word == "for")
            .map(|at| at + 1);
        let mut depth = 0usize;
        let mut name = None;
        for word in &header[after_for.unwrap_or(0)..] {
            match *word {
                "<" => depth += 1,
                ">" => depth = depth.saturating_sub(1),
                word if depth == 0 && is_identifier(word) => {
                    name = Some(word.to_owned());
                }
                _ => {}
            }
            if name.is_some() && depth == 0 {
                break;
            }
        }
        if let (Some(name), Some(close)) = (name, closing(all, source, open)) {
            found.push((name, open, close));
        }
    }
    found
}

/// Where the bracket that opens at `open` closes.
fn closing(all: &[lex::Token], source: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, token) in all.iter().enumerate().skip(open) {
        match token.text(source) {
            "{" | "(" | "[" => depth += 1,
            "}" | ")" | "]" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The functions of `source`, the text of `file`, nested ones each on its
/// own.
fn functions(file: &str, source: &str) -> Vec<Function> {
    let all = lex::tokens(source);
    let text = |index: usize| all[index].text(source);
    let module = module_of(file);
    let impls = impls(&all, source);
    // The names the file's `use` items bring in.
    // A name brought in under another (`use a::run as go;`) is kept by the
    // name it is called by, and the module a glob opens (`use a::bench::*;`)
    // as a module whose every function is brought in.
    let mut imports = BTreeSet::new();
    let mut aliases = BTreeMap::new();
    let mut globs = BTreeSet::new();
    let mut in_use = false;
    for index in 0..all.len() {
        match text(index) {
            "use" => in_use = true,
            ";" => in_use = false,
            "as" if in_use && index > 0 && index + 1 < all.len() => {
                aliases.insert(text(index + 1).to_owned(), text(index - 1).to_owned());
            }
            "*" if in_use && index >= 3 && text(index - 1) == ":" => {
                globs.insert(text(index - 3).to_owned());
            }
            word if in_use && is_identifier(word) => {
                imports.insert(word.to_owned());
            }
            _ => {}
        }
    }
    let mut found: Vec<(String, Vec<String>, bool, usize, usize, usize)> = Vec::new();
    for index in 0..all.len().saturating_sub(2) {
        if text(index) != "fn" || !is_identifier(text(index + 1)) {
            continue;
        }
        let Some(open) = (index + 2..all.len()).find(|&at| matches!(text(at), "{" | ";")) else {
            continue;
        };
        if text(open) == ";" {
            continue;
        }
        let Some(close) = closing(&all, source, open) else {
            continue;
        };
        let name = text(index + 1).to_owned();
        let test = name.starts_with("sys_")
            || name.starts_with("perf_")
            || is_test_attribute(&all, source, index);
        let mut owners = vec![module.clone()];
        owners.extend(
            impls
                .iter()
                .filter(|(_, open, close)| (*open..*close).contains(&index))
                .map(|(name, _, _)| name.clone()),
        );
        found.push((name, owners, test, index, open, close));
    }
    // A name the file defines itself is its own, whatever a `use` brings in.
    for (name, ..) in &found {
        imports.remove(name);
    }
    found
        .iter()
        .map(|(name, owners, test, start, open, close)| {
            let inner: Vec<(usize, usize)> = found
                .iter()
                .filter(|(_, _, _, _, o, c)| o > open && c < close)
                .map(|(_, _, _, _, o, c)| (*o, *c))
                .collect();
            let body: Vec<(String, usize)> = (*open..=*close)
                .filter(|at| !inner.iter().any(|(o, c)| (o..=c).contains(&at)))
                .map(|at| (text(at).to_owned(), all[at].start))
                .collect();
            // The names it binds: in its signature, and after a `let`.
            let mut locals: BTreeSet<String> = (start + 2..*open)
                .map(text)
                .filter(|word| is_identifier(word))
                .map(str::to_owned)
                .collect();
            for pair in body.windows(3) {
                let name = if pair[1].0 == "mut" {
                    &pair[2].0
                } else {
                    &pair[1].0
                };
                if pair[0].0 == "let" && is_identifier(name) {
                    locals.insert(name.clone());
                }
            }
            Function {
                name: name.clone(),
                owners: owners.clone(),
                file: file.to_owned(),
                imports: imports.clone(),
                aliases: aliases.clone(),
                globs: globs.clone(),
                locals,
                test: *test,
                body,
            }
        })
        .collect()
}

/// Whether the `fn` at `index` has a `#[test]` or `#[tokio::test]` among
/// the attributes before it.
fn is_test_attribute(all: &[lex::Token], source: &str, index: usize) -> bool {
    let mut at = index;
    while at > 0 {
        at -= 1;
        match all[at].text(source) {
            "}" | ";" | "{" => return false,
            "test" if at > 0 && matches!(all[at - 1].text(source), "[" | ":") => return true,
            _ => {}
        }
    }
    false
}

/// Where `body` calls `recorder`: the index of each of its names followed
/// by `(`, called bare or through a path whose last part is one of its
/// owners (`bench::shell(`, `Reach::run(`, `crate::skipped(`,
/// `cineris_testkit::skip(`), and not as a method (`.skip(1)` of an
/// iterator is not the test kit's).
///
/// A bare name is the recorder's only in the recorder's own file, or in a
/// file that imports the name (`use crate::skipped;`), and never where the
/// caller binds the name itself (a parameter `node: impl FnOnce()`, a
/// `let`): the rule goes by names, and a name like `run` or `node` is
/// common.
fn calls_at(body: &[(String, usize)], caller: &Function, recorder: &Recorder) -> Vec<usize> {
    let text = |at: usize| body.get(at).map_or("", |(text, _)| text.as_str());
    (0..body.len())
        .filter(|&at| {
            let called = text(at);
            let aliased = caller.aliases.get(called) == Some(&recorder.name);
            if (called != recorder.name && !aliased)
                || text(at + 1) != "("
                || at > 0 && text(at - 1) == "."
            {
                return false;
            }
            if at >= 3 && text(at - 1) == ":" && text(at - 2) == ":" {
                let path = text(at - 3);
                return called == recorder.name
                    && (matches!(path, "crate" | "self" | "super" | "Self")
                        || recorder.owners.iter().any(|owner| owner == path));
            }
            !caller.locals.contains(called)
                && (aliased
                    || recorder.file.is_empty()
                    || recorder.file == caller.file
                    || caller.imports.contains(&recorder.name)
                    || recorder
                        .owners
                        .iter()
                        .any(|owner| caller.globs.contains(owner)))
        })
        .collect()
}

/// Whether `body`, of `caller`, calls `recorder`.
fn calls(body: &[(String, usize)], caller: &Function, recorder: &Recorder) -> bool {
    !calls_at(body, caller, recorder).is_empty()
}

/// The helpers that record a skip: the functions that are not tests whose
/// body calls the test kit's `skip`, and those that call one of them, over
/// and over.
fn recorders<'a>(functions: impl Iterator<Item = &'a Function> + Clone) -> BTreeSet<Recorder> {
    let skip = the_test_kits_skip();
    let mut found: BTreeSet<Recorder> = BTreeSet::new();
    loop {
        let more: Vec<Recorder> = functions
            .clone()
            .filter(|function| !function.test)
            .map(|function| {
                (
                    function,
                    Recorder {
                        name: function.name.clone(),
                        owners: function.owners.clone(),
                        file: function.file.clone(),
                    },
                )
            })
            .filter(|(_, recorder)| !found.contains(recorder))
            .filter(|(function, _)| {
                calls(&function.body, function, &skip)
                    || found
                        .iter()
                        .any(|recorder| calls(&function.body, function, recorder))
            })
            .map(|(_, recorder)| recorder)
            .collect();
        if more.is_empty() {
            return found;
        }
        found.extend(more);
    }
}

/// Whether the call whose name is at `at` in `body` is returned from at
/// once: `return` before it (`return skip(…)`), or after its closing
/// bracket and what is read of its answer (`.is_none()`, `?`), the next
/// `;`, `{` or `else {` followed by `return`. With `tail`, for a helper,
/// the end of its block serves too, the call last or followed by one
/// expression (`skipped(…); None`): a helper hands its answer on, and its
/// own callers are held to this. A `{` may open with assertions before its
/// `return` (`if !has_git() { assert!(!in_ci()); return; }`): they fail the
/// test, never carry it on.
fn returned_at_once(body: &[(String, usize)], at: usize, tail: bool) -> bool {
    let text = |at: usize| body.get(at).map_or("", |(text, _)| text.as_str());
    // `return cineris_testkit::skip(…)`: back over the path.
    let mut start = at;
    while start >= 2 && text(start - 1) == ":" && text(start - 2) == ":" {
        start = start.saturating_sub(3);
    }
    if start > 0 && text(start - 1) == "return" {
        return true;
    }
    // `if other() && !has_git() { return; }`: not this call's answer alone.
    let mut depth = 0usize;
    for before in (0..start).rev() {
        match text(before) {
            ")" | "]" => depth += 1,
            "(" | "[" if depth == 0 => break,
            "(" | "[" => depth -= 1,
            "{" | "}" | ";" | "if" | "let" | "=" | "return" if depth == 0 => break,
            "&" | "|" if depth == 0 && before > 0 && text(before - 1) == text(before) => {
                return false;
            }
            _ => {}
        }
    }
    let mut next = at + 1;
    let mut depth = 0usize;
    loop {
        match text(next) {
            "" => return false,
            "&" | "|" if depth == 0 && text(next + 1) == text(next) => return false,
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            "{" if depth == 0 => return text(after_assertions(body, next + 1)) == "return",
            ";" if depth == 0 => {
                return text(next + 1) == "return"
                    || next + 2 == body.len()
                    || tail && ends_the_block(body, next + 1);
            }
            "else" if depth == 0 => return text(next + 1) == "{" && text(next + 2) == "return",
            "}" if depth == 0 => return tail && next + 1 == body.len(),
            "," | "=>" | "=" if depth == 0 => return false,
            _ => {}
        }
        next += 1;
    }
}

/// The index in `body` after the `assert!(…);` statements that start at
/// `from`.
fn after_assertions(body: &[(String, usize)], from: usize) -> usize {
    let text = |at: usize| body.get(at).map_or("", |(text, _)| text.as_str());
    let mut at = from;
    while text(at).starts_with("assert") && text(at + 1) == "!" && text(at + 2) == "(" {
        let mut depth = 0usize;
        let mut end = at + 2;
        while end < body.len() {
            match text(end) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            end += 1;
        }
        if text(end + 1) != ";" {
            return at;
        }
        at = end + 2;
    }
    at
}

/// Whether the tokens of `body` from `from` are one expression that ends
/// its block (`skipped(…); None }`): a helper's answer after it records.
fn ends_the_block(body: &[(String, usize)], from: usize) -> bool {
    let mut depth = 0usize;
    for (text, _) in body.iter().skip(from) {
        match text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            "}" if depth == 0 => return true,
            "}" => depth -= 1,
            ";" if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

/// The check (`assert!`, `assert_eq!`, `debug_assert!`, `panic!` and the
/// like) that the test whose body is `body` makes before its call at `at`,
/// if it makes one: where it is.
///
/// A check made as a statement of its own counts (an attribute before it,
/// `#[cfg(unix)] assert!(…);`, included), anywhere before the call: in the
/// test's own block, a loop's, a plain or `#[cfg]` block's, an `if`'s that
/// carries on. When the call is in a loop's body, a check anywhere in that
/// body counts too, after the call included: the loop's next round records
/// its skip after this round's check. A check in a closure counts where the
/// closure runs: a `let`-bound one called before the call, or one handed
/// to a call that ends before it (`std::thread::scope(|s| { … });`).
///
/// One that is not a statement (`Err(e) => panic!(…)`,
/// `.unwrap_or_else(|| panic!(…))`), one in a match arm's block, and one in
/// an `if` or `else` block that returns (`if !made { assert!(!in_ci());
/// return; }`, an earlier skip's own condition, or the call's) say what to
/// do when something is missing, and check nothing the test is for. A
/// `.unwrap()` or `.expect(…)` is not read as a check: a test's set-up is
/// full of them, and they check the set-up.
fn checked_before(body: &[(String, usize)], at: usize) -> Option<usize> {
    let text = |at: usize| body.get(at).map_or("", |(text, _)| text.as_str());
    // The `{` of the innermost block around `index`, 0 for the test's own.
    let opening = |index: usize| {
        let mut depth = 0usize;
        for before in (0..index).rev() {
            match text(before) {
                "}" => depth += 1,
                "{" if depth == 0 => return before,
                "{" => depth -= 1,
                _ => {}
            }
        }
        0
    };
    // The `}` that closes the block opened at `open`.
    let closing = |open: usize| {
        let mut depth = 0usize;
        for index in open + 1..body.len() {
            match text(index) {
                "{" => depth += 1,
                "}" if depth == 0 => return index,
                "}" => depth -= 1,
                _ => {}
            }
        }
        body.len()
    };
    // Whether the block opened at `open` has a `return` of its own.
    let returns = |open: usize| {
        (open + 1..closing(open)).any(|index| text(index) == "return" && opening(index) == open)
    };
    // The first word of the statement whose block opens at `open` (`if`,
    // `for`, `while`, `loop`, a label), or `else` for an `else {`.
    let head = |open: usize| {
        let mut depth = 0usize;
        let mut first = open;
        for before in (0..open).rev() {
            match text(before) {
                ")" | "]" | "}" => depth += 1,
                "(" | "[" | "{" if depth == 0 => break,
                "(" | "[" | "{" => depth -= 1,
                ";" if depth == 0 => break,
                "else" if depth == 0 && before + 1 == open => return "else",
                _ => {}
            }
            first = before;
        }
        // A label: `'outer: for`.
        if text(first) == "'" && text(first + 2) == ":" {
            return text(first + 3);
        }
        if text(first).starts_with('\'') && text(first + 1) == ":" {
            return text(first + 2);
        }
        text(first)
    };
    // How far the checks are read: past the call to the end of the
    // outermost loop body it is in.
    let mut until = at;
    let mut block = opening(at);
    while block != 0 {
        if matches!(head(block), "for" | "while" | "loop") {
            until = closing(block);
        }
        block = opening(block);
    }
    (0..until).find(|&index| {
        let word = text(index);
        if !(word.starts_with("assert") || word.starts_with("debug_assert") || word == "panic")
            || text(index + 1) != "!"
            || !statement_starts(body, index)
        {
            return false;
        }
        let open = opening(index);
        if open == 0 {
            return true;
        }
        match text(open - 1) {
            ">" => false,
            // A closure checks where it runs: before the call at `at`.
            "|" => called_before(body, open, closing(open), at),
            _ => !(matches!(head(open), "if" | "else") && returns(open)),
        }
    })
}

/// Whether the token at `index` of `body` starts a statement: after `{`,
/// `;` or `}`, or after an attribute (`#[cfg(unix)]`) that comes after one.
fn statement_starts(body: &[(String, usize)], index: usize) -> bool {
    let text = |at: usize| body.get(at).map_or("", |(text, _)| text.as_str());
    let mut at = index;
    loop {
        match text(at.wrapping_sub(1)) {
            "{" | ";" | "}" => return true,
            "]" => {
                // Back over the attribute to its `#`.
                let mut depth = 0usize;
                let mut open = None;
                for before in (0..at - 1).rev() {
                    match text(before) {
                        "]" => depth += 1,
                        "[" if depth == 0 => {
                            open = Some(before);
                            break;
                        }
                        "[" => depth -= 1,
                        _ => {}
                    }
                }
                match open {
                    Some(open) if open > 0 && text(open - 1) == "#" => at = open - 1,
                    _ => return false,
                }
            }
            _ => return false,
        }
    }
}

/// Whether the closure whose block runs from `open` to `close` runs before
/// `at`: bound by a `let` (`let round = |n| { … };`) and called after it
/// and before `at`, or handed to a call (`std::thread::scope(|s| { … })`)
/// whose `)` comes before `at`.
fn called_before(body: &[(String, usize)], open: usize, close: usize, at: usize) -> bool {
    let text = |at: usize| body.get(at).map_or("", |(text, _)| text.as_str());
    let name = (0..open)
        .rev()
        .take_while(|&index| !matches!(text(index), ";" | "{" | "}"))
        .find(|&index| text(index) == "=" && index > 0)
        .map(|index| text(index - 1))
        .filter(|name| is_identifier(name));
    if let Some(name) = name {
        return (open..at).any(|index| {
            text(index) == name && text(index + 1) == "(" && text(index.wrapping_sub(1)) != "."
        });
    }
    // The `)` of the call the closure is an argument of.
    let mut depth = 0usize;
    for index in close + 1..at {
        match text(index) {
            "(" | "[" | "{" => depth += 1,
            ")" if depth == 0 => return true,
            ")" | "]" | "}" if depth > 0 => depth -= 1,
            ";" | "}" | "]" => return false,
            _ => {}
        }
    }
    false
}

/// The calls of `function` that record a skip and are not returned from
/// at once: a test that records a skip and then carries on would be
/// counted as not run, though it checked something.
fn whole_skips(
    file: &str,
    source: &str,
    function: &Function,
    recorders: &BTreeSet<Recorder>,
) -> Vec<Violation> {
    let body = &function.body;
    let mut names: Vec<Recorder> = recorders.iter().cloned().collect();
    // A helper's own `skip(…)` is its answer; a test's must end it.
    if function.test {
        names.push(the_test_kits_skip());
    }
    let mut violations = Vec::new();
    for recorder in &names {
        let name = &recorder.name;
        for at in calls_at(body, function, recorder) {
            if function.test
                && let Some(check) = checked_before(body, at)
            {
                violations.push(Violation::new(
                    file,
                    Some(lex::line_of(source, body[at].1)),
                    format!(
                        "`{}` calls `{name}`, which records a skip, after it has checked \
                         something (`{}!` on line {}): a record says the whole test did \
                         not run, and this one ran that far. Print the reason and return \
                         without a record here, or move the skip before the first check.",
                        function.name,
                        body[check].0,
                        lex::line_of(source, body[check].1),
                    ),
                ));
                continue;
            }
            if returned_at_once(body, at, !function.test) {
                continue;
            }
            violations.push(Violation::new(
                file,
                Some(lex::line_of(source, body[at].1)),
                format!(
                    "`{}` calls `{name}`, which records a skip, and carries on: a record says \
                     the whole test did not run, and a test that checks something after it \
                     must not leave one. Return at once (`return cineris_testkit::skip(…)`, \
                     `let … = {name}(…) else {{ return }};`, `if !{name}(…) {{ return; }}`), \
                     or have the helper print and not record, and record at the callers that \
                     return.",
                    function.name
                ),
            ));
        }
    }
    violations
}

/// The skips of one `sys_` function written without the test kit.
fn check_function(
    file: &str,
    source: &str,
    function: &Function,
    recorders: &BTreeSet<Recorder>,
) -> Vec<Violation> {
    let body = &function.body;
    let text = |at: usize| body.get(at).map_or("", |(text, _)| text.as_str());
    let lines: Vec<&str> = source.lines().collect();
    let allowed = |line: usize| {
        [line, line.saturating_sub(1)].iter().any(|&line| {
            line.checked_sub(1)
                .and_then(|at| lines.get(at))
                .and_then(|text| text.split_once(ALLOW))
                .is_some_and(|(_, reason)| !reason.trim().is_empty())
        })
    };
    let mut violations = Vec::new();
    let mut refuse = |at: usize, what: &str| {
        let line = lex::line_of(source, body[at].1);
        // After a check the test has run in part: a plain return is right
        // there, and a record would be wrong (`whole_skips`).
        if !allowed(line) && checked_before(body, at).is_none() {
            violations.push(Violation::new(
                file,
                Some(line),
                format!(
                    "`{}` {what}: a skip nothing counts. Return through the test kit, \
                     `return cineris_testkit::skip(\"why\");` (or `skip(format_args!(…))`), \
                     which prints the reason and records it; a helper the test asks whether \
                     it can run calls `skip` itself. If this `return` is not a skip, say so \
                     on its line or the line before: `{ALLOW} <reason>`.",
                    function.name
                ),
            ));
        }
    };
    for at in 0..body.len() {
        // `println!(…);` then `return`.
        if PRINTS.contains(&text(at)) && text(at + 1) == "!" && text(at + 2) == "(" {
            let mut depth = 0usize;
            let mut end = None;
            for close in at + 2..body.len() {
                match text(close) {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            end = Some(close);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(end) = end
                && text(end + 1) == ";"
                && let Some(bare) = bare_return_after(body, end + 2)
            {
                refuse(bare, "prints a reason and returns");
            }
        }
        // `None => return`, `Err(_) => return,`: a match that skips.
        if text(at) == "="
            && text(at + 1) == ">"
            && text(at + 2) == "return"
            && matches!(text(at + 3), "," | "}" | ";")
        {
            refuse(at + 2, "returns from a match arm");
        }
        // `let … else { return }`.
        if text(at) == "else"
            && text(at + 1) == "{"
            && text(at + 2) == "return"
            && (text(at + 3) == "}" || (text(at + 3) == ";" && text(at + 4) == "}"))
        {
            let start = let_before(body, at);
            let records = start.is_some_and(|start| {
                let statement = &body[start..at];
                recorders
                    .iter()
                    .any(|recorder| calls(statement, function, recorder))
            });
            if !records {
                refuse(at + 2, "returns from a `let … else` that records no skip");
            }
        }
    }
    violations
}

/// The bare `return` (`return;`, `return }`) that the statements from
/// `from` reach in their own block, past any that are not one
/// (`eprintln!(…); stop(); return;`): `None` when the block ends first.
fn bare_return_after(body: &[(String, usize)], from: usize) -> Option<usize> {
    let text = |at: usize| body.get(at).map_or("", |(text, _)| text.as_str());
    let mut depth = 0usize;
    for at in from..body.len() {
        match text(at) {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            "}" if depth == 0 => return None,
            "}" => depth -= 1,
            "return" if depth == 0 && matches!(text(at + 1), ";" | "}") => return Some(at),
            _ => {}
        }
    }
    None
}

/// The `let` that begins the statement whose `else` is at `at`: the
/// nearest one before it at the same depth of brackets.
fn let_before(body: &[(String, usize)], at: usize) -> Option<usize> {
    let mut depth = 0isize;
    for index in (0..at).rev() {
        match body[index].0.as_str() {
            ")" | "]" | "}" => depth += 1,
            "(" | "[" | "{" => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            "let" if depth == 0 => return Some(index),
            ";" if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::check;

    fn found(files: &[(&str, &str)]) -> Vec<String> {
        let sources: BTreeMap<String, String> = files
            .iter()
            .map(|(file, source)| ((*file).to_owned(), (*source).to_owned()))
            .collect();
        check(&sources).iter().map(ToString::to_string).collect()
    }

    const FILE: &str = "crates/cineris-sandbox/tests/it/confined.rs";

    #[test]
    fn a_sys_test_that_prints_and_returns_is_refused() {
        let old = "fn sys_a() {\n    if landlock < 6 {\n        println!(\"Landlock {landlock} does \
                   not scope signals\");\n        return;\n    }\n}\n";
        let found = found(&[(FILE, old)]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains(":4:"), "{found:?}");
        assert!(
            found[0].contains("prints a reason and returns"),
            "{found:?}"
        );
        // And by `eprintln!`, with arguments that hold brackets.
        let old = "fn sys_b() { let Some(x) = f() else { eprintln!(\"not run: {}\", g(1)); \
                   return; }; }";
        assert_eq!(
            super::check(&BTreeMap::from([(FILE.to_owned(), old.to_owned())])).len(),
            1
        );
    }

    #[test]
    fn a_sys_test_that_returns_from_a_let_else_that_records_nothing_is_refused() {
        for old in [
            "fn sys_a() { let Some(node) = node() else { return }; }",
            "fn sys_a() { let Some(node) = node() else { return; }; }",
        ] {
            let found = found(&[(FILE, old)]);
            assert_eq!(found.len(), 1, "{old}: {found:?}");
            assert!(found[0].contains("records no skip"), "{found:?}");
        }
    }

    #[test]
    fn a_skip_through_the_test_kit_passes() {
        let new = "fn sys_a() {\n    if landlock < 6 {\n        return cineris_testkit::skip(\
                   format_args!(\"Landlock {landlock} does not scope signals\"));\n    }\n    \
                   let Some(node) = node() else {\n        return cineris_testkit::skip(\"no \
                   node\");\n    };\n}\n";
        assert!(found(&[(FILE, new)]).is_empty());
    }

    #[test]
    fn a_let_else_after_a_helper_that_records_passes_in_any_file_of_the_crate() {
        let helpers = "pub(crate) fn enforcing() -> Option<u8> { match detect() { Some(x) => \
                       Some(x), None => { cineris_testkit::skip(\"no\"); None } } }\n\
                       impl Reach { pub fn run() -> Option<u8> { if !enforcing_here() { return \
                       None; } Some(1) } }\n\
                       fn enforcing_here() -> bool { let on = probe(); if !on { skip(\"no\"); } \
                       on }\n";
        let tests = "use crate::helpers::enforcing;\n\
                     fn sys_a() { let Some(landlock) = enforcing() else { return }; }\n\
                     fn sys_b() { let Some((reached, _)) = Reach::run(\"x\") else { return; }; }\n";
        assert!(
            found(&[
                ("crates/cineris-core/tests/it/helpers.rs", helpers),
                ("crates/cineris-core/tests/it/tests.rs", tests),
            ])
            .is_empty()
        );
        // An iterator's `.skip(1)` records nothing.
        let iterator = "fn lines() -> Option<u8> { v.iter().skip(1).next() }\n\
                        fn sys_c() { let Some(x) = lines() else { return }; }\n";
        assert_eq!(found(&[(FILE, iterator)]).len(), 1);
    }

    #[test]
    fn a_helper_that_records_is_returned_from_at_once_by_every_caller() {
        let helper = "fn make_link() -> bool { if made() { true } else { \
                      cineris_testkit::skip(\"no link\"); false } }\n";
        // Each caller that returns on its answer passes.
        for caller in [
            "#[test]\nfn a() { if !make_link() { return; } assert!(x); }\n",
            "#[test]\nfn a() { let Some(x) = make_link().then_some(1) else { return }; }\n",
            "fn wrapper() -> bool { make_link() }\n#[test]\nfn a() { if !wrapper() { return; } }\n",
        ] {
            let found = found(&[(FILE, &format!("{helper}{caller}"))]);
            assert!(found.is_empty(), "{caller}: {found:?}");
        }
        // A caller that carries on is refused: the record would say the test
        // did not run, though it checks something after.
        for caller in [
            "#[test]\nfn a() { let linked = make_link(); assert!(x); }\n",
            "#[test]\nfn a() { if make_link() { assert!(x); } assert!(y); }\n",
            "fn wrapper() -> bool { let made = make_link(); assert!(made); true }\n#[test]\nfn a() { \
             if !wrapper() { return; } }\n",
        ] {
            let found = found(&[(FILE, &format!("{helper}{caller}"))]);
            assert_eq!(found.len(), 1, "{caller}: {found:?}");
            assert!(found[0].contains("carries on"), "{found:?}");
        }
    }

    #[test]
    fn a_name_is_the_recorders_only_where_it_can_be() {
        let helper = "pub(crate) fn run() -> bool { if made() { true } else { skip(\"no\"); \
                      false } }\n";
        // Another file's own `run`, a `run` it does not import, a parameter
        // called `run`: none of them is the recorder.
        let others = "use super::run;\nfn run() -> bool { true }\n#[test]\nfn a() { let x = \
                      run(); assert!(x); }\n";
        let unimported = "#[test]\nfn a() { let x = run(); assert!(x); }\n";
        let parameter = "fn twice(run: impl Fn() -> bool) -> bool { let x = run(); x && run() \
                         }\n";
        for other in [others, unimported, parameter] {
            let found = found(&[
                ("crates/cineris-tools/tests/it/shell.rs", helper),
                ("crates/cineris-tools/src/process/brief.rs", other),
            ]);
            assert!(found.is_empty(), "{other}: {found:?}");
        }
        // Imported, it is, and a test that ends with it carries nothing on.
        let imported = "use crate::shell::run;\n#[test]\nfn a() { let x = run(); assert!(x); \
                        }\n#[test]\nfn b() { let y = 1; run(); }\n";
        let found = found(&[
            ("crates/cineris-tools/tests/it/shell.rs", helper),
            ("crates/cineris-tools/tests/it/main.rs", imported),
        ]);
        assert_eq!(found.len(), 1, "{found:?}");
    }

    #[test]
    fn a_skip_after_a_check_is_refused() {
        let helper = "fn has_git() -> bool { let on = probe(); if !on { \
                      cineris_testkit::skip(\"no git\"); } on }\n";
        for checked in [
            "#[test]\nfn a() { assert!(x); if !made() { return cineris_testkit::skip(\"no\"); } \
             }\n",
            "#[test]\nfn a() { assert_eq!(x, 1); if !has_git() { return; } }\n",
            "#[test]\nfn a() { if y { panic!(\"no\"); } let Some(z) = has_git().then_some(1) \
             else { return }; }\n",
            "#[test]\nfn a() { debug_assert!(x); return cineris_testkit::skip(\"no\"); }\n",
            "#[test]\nfn a() { for n in 0..3 { assert!(n < 3); } if !has_git() { return; } }\n",
            // A closure that checks, called before the skip.
            "#[test]\nfn a() { let round = |n: usize| { assert_eq!(n, 1); }; round(1); let \
             Some(b) = has_git().then_some(1) else { return }; round(b); }\n",
            // A check earlier in the loop's, or a `#[cfg]` block's, body.
            "#[test]\nfn a() { for c in cs { assert!(c); if !has_git() { return; } } }\n",
            "#[test]\nfn a() { #[cfg(unix)] { assert!(c); if !has_git() { return; } } }\n",
            // A check after the skip in a loop: the next round follows it.
            "#[test]\nfn a() { for c in cs { if !made(c) { return cineris_testkit::skip(\"no\"); \
             } assert!(c); } }\n",
            "#[test]\nfn a() { 'all: loop { if !has_git() { return; } assert!(c); break 'all; } \
             }\n",
            // An attribute before the check.
            "#[test]\nfn a() { #[cfg(unix)] assert!(x); return cineris_testkit::skip(\"no\"); }\n",
            // A closure handed to a call that ran before the skip.
            "#[test]\nfn a() { std::thread::scope(|s| { assert!(x); }); return \
             cineris_testkit::skip(\"no\"); }\n",
        ] {
            let found = found(&[(FILE, &format!("{helper}{checked}"))]);
            assert_eq!(found.len(), 1, "{checked}: {found:?}");
            assert!(found[0].contains("after it has checked"), "{found:?}");
        }
        // The skip's own condition may assert, in its block; a check after
        // the skip, or a set-up's `.unwrap()` before it, is no check before.
        for fine in [
            "#[test]\nfn a() { if let Err(e) = linked() { assert!(!in_ci(), \"{e}\"); return \
             cineris_testkit::skip(\"no\"); } assert!(x); }\n",
            "#[test]\nfn a() { write().unwrap(); if !has_git() { assert!(!in_ci()); return; } \
             assert!(x); }\n",
            // Checks that say what to do when something is missing: an
            // earlier skip's own, a match arm's, a closure's not yet called.
            "#[test]\nfn a() { if !other() { assert!(!in_ci()); return; } if !has_git() { \
             return; } }\n",
            "#[test]\nfn a() { match made() { Ok(()) => {} Err(e) if in_ci() => { \
             panic!(\"{e}\") } Err(e) => { return cineris_testkit::skip(\"no\"); } } }\n",
            "#[test]\nfn a() { let x = find().unwrap_or_else(|| panic!(\"no\")); let later = \
             || { assert!(x); }; if !has_git() { return; } later(); }\n",
            // A closure handed to a call after the skip; a check after the
            // skip outside any loop.
            "#[test]\nfn a() { if !has_git() { return; } std::thread::scope(|s| { assert!(x); \
             }); }\n",
            "#[test]\nfn a() { for c in cs { work(c); } if !has_git() { return; } for c in cs { \
             assert!(c); } }\n",
        ] {
            let found = found(&[(FILE, &format!("{helper}{fine}"))]);
            assert!(found.is_empty(), "{fine}: {found:?}");
        }
        // After a check, a plain print and return is the form to use.
        let partial = "fn sys_a() {\n    assert!(x);\n    if bad {\n        \
                       println!(\"not run\");\n        return;\n    }\n}\n";
        assert!(found(&[(FILE, partial)]).is_empty());
    }

    #[test]
    fn a_condition_that_is_not_the_helpers_answer_alone_is_refused() {
        let helper = "fn has_git() -> bool { let on = probe(); if !on { \
                      cineris_testkit::skip(\"no git\"); } on }\n";
        for both in [
            "#[test]\nfn a() { if !has_git() && other() { return; } assert!(x); }\n",
            "#[test]\nfn a() { if other() || !has_git() { return; } assert!(x); }\n",
        ] {
            let found = found(&[(FILE, &format!("{helper}{both}"))]);
            assert_eq!(found.len(), 1, "{both}: {found:?}");
            assert!(found[0].contains("carries on"), "{found:?}");
        }
    }

    #[test]
    fn a_helper_brought_in_under_another_name_or_by_a_glob_is_known() {
        let helper = "pub(crate) fn make() -> bool { if made() { true } else { skip(\"no\"); \
                      false } }\n";
        for caller in [
            "use crate::helpers::make as go;\n#[test]\nfn a() { let x = go(); assert!(x); }\n",
            "use crate::helpers::*;\n#[test]\nfn a() { let x = make(); assert!(x); }\n",
        ] {
            let found = found(&[
                ("crates/cineris-core/tests/it/helpers.rs", helper),
                ("crates/cineris-core/tests/it/tests.rs", caller),
            ]);
            assert_eq!(found.len(), 1, "{caller}: {found:?}");
        }
    }

    #[test]
    fn a_sys_test_that_prints_cleans_up_and_returns_or_returns_from_a_match_is_refused() {
        for old in [
            "fn sys_a() {\n    if bad {\n        eprintln!(\"not run\");\n        stop();\n        \
             return;\n    }\n}\n",
            "fn sys_a() {\n    let shell = match find() {\n        Some(shell) => shell,\n        \
             None => return,\n    };\n}\n",
        ] {
            let found = found(&[(FILE, old)]);
            assert_eq!(found.len(), 1, "{old}: {found:?}");
        }
        let said = "fn sys_a() {\n    let shell = match find() {\n        Some(shell) => shell,\n\
                    \x20       // not a skip: the child's role\n        None => return,\n    \
                    };\n}\n";
        assert!(found(&[(FILE, said)]).is_empty());
    }

    #[test]
    fn a_test_that_records_a_skip_returns_with_it() {
        let carries_on = "#[test]\nfn a() { if !made() { cineris_testkit::skip(\"no link\"); } \
                          assert!(x); }\n";
        let found = found(&[(FILE, carries_on)]);
        assert_eq!(found.len(), 1, "{found:?}");
        // A closure in a test that records is the test's own call.
        let closure = "#[test]\nfn a() { let linked = |p| { skip(\"no\"); false }; \
                       assert!(linked(1)); }\n";
        assert_eq!(found_one(closure), 1);
        let returns = "#[tokio::test]\nasync fn a() { if !made() { return \
                       cineris_testkit::skip(\"no link\"); } }\n";
        assert!(super::check(&BTreeMap::from([(FILE.to_owned(), returns.to_owned())])).is_empty());
    }

    fn found_one(source: &str) -> usize {
        found(&[(FILE, source)]).len()
    }

    #[test]
    fn a_return_that_says_it_is_not_a_skip_passes() {
        let new = "fn sys_client_entry() {\n    let Some(at) = position() else {\n        \
                   // not a skip: the test binary was not run as the client\n        \
                   return;\n    };\n    println!(\"checked\");\n    // not a skip: done\n    \
                   return;\n}\n";
        assert!(found(&[(FILE, new)]).is_empty());
        // The comment needs a reason.
        let bare = "fn sys_a() {\n    println!(\"checked\");\n    // not a skip:\n    \
                    return;\n}\n";
        assert_eq!(found(&[(FILE, bare)]).len(), 1);
    }

    #[test]
    fn only_sys_tests_of_the_crates_read_are_held_to_it() {
        let old = "fn a_unit_test() { println!(\"no\"); return; }\n";
        assert!(found(&[(FILE, old)]).is_empty());
        let base = "fn sys_a() { println!(\"no git\"); return; }\n";
        assert!(found(&[("crates/cineris-base/src/git.rs", base)]).is_empty());
        assert_eq!(found(&[("crates/cineris-ext/src/git.rs", base)]).len(), 1);
    }
}
