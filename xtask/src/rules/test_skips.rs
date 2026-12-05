//! A system test that cannot run on this machine skips through the test
//! kit's `skip`, so that the skip is counted (`docs/testing-and-ci.md`, "A
//! test that cannot run here", since the thirteenth tooling step).
//!
//! A test that prints a reason and returns passes, to nextest, and nothing
//! outside it can count it. `cineris_testkit::skip` prints the same reason
//! and records it, and `cargo xtask test` and `ci` say after the run how
//! many tests skipped and why. So in a function named `sys_…` the rule
//! refuses the two forms a skip took before:
//!
//! - a `println!(…);` or `eprintln!(…);` followed at once by `return`;
//! - a `let … else { return }` (or `{ return; }`) whose expression calls no
//!   function of the crate that records a skip: one whose body calls
//!   `skip(`, or calls another such function (the sandbox's tests'
//!   `enforcing()`, the core's `enforcing_here()` through the adversary's
//!   `Reach::run`).
//!
//! An early `return` that is not a skip (a test binary's role as a child,
//! a test that is done) says so on its line or the line before:
//! `// not a skip: WHY`.
//!
//! It reads the functions by token ([`crate::mutate::lex`]), in every file
//! of the crates but [`UNREAD`]'s. It cannot see a skip written another way
//! (an `if` that returns with no print), nor tell a closure's `return`
//! inside a test from the test's own.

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

/// Checks every crate's `sys_` functions.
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
        if !files.iter().any(|(_, source)| source.contains("fn sys_")) {
            continue;
        }
        let lexed: Vec<(&str, &str, Vec<Function>)> = files
            .iter()
            .map(|(file, source)| (*file, *source, functions(source)))
            .collect();
        let recorders = recorders(lexed.iter().flat_map(|(_, _, functions)| functions));
        for (file, source, functions) in &lexed {
            for function in functions.iter().filter(|f| f.name.starts_with("sys_")) {
                violations.extend(check_function(file, source, function, &recorders));
            }
        }
    }
    violations
}

/// A function of a file: its name and its body's tokens, as
/// `(text, offset)`, braces included.
struct Function {
    name: String,
    body: Vec<(String, usize)>,
}

/// The functions of `source`, nested ones each on its own too.
fn functions(source: &str) -> Vec<Function> {
    let all = lex::tokens(source);
    let text = |index: usize| all[index].text(source);
    let mut found = Vec::new();
    for index in 0..all.len().saturating_sub(2) {
        if text(index) != "fn" {
            continue;
        }
        let Some(open) = (index + 2..all.len()).find(|&at| matches!(text(at), "{" | ";")) else {
            continue;
        };
        if text(open) == ";" {
            continue;
        }
        let mut depth = 0usize;
        let mut close = None;
        for at in open..all.len() {
            match text(at) {
                "{" | "(" | "[" => depth += 1,
                "}" | ")" | "]" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        close = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else { continue };
        found.push(Function {
            name: text(index + 1).to_owned(),
            body: (open..=close)
                .map(|at| (text(at).to_owned(), all[at].start))
                .collect(),
        });
    }
    found
}

/// Whether `body` calls `name`: the name, then `(`, and not a method of
/// that name (`.skip(1)` of an iterator is not the test kit's).
fn calls(body: &[(String, usize)], name: &str) -> bool {
    body.windows(2).enumerate().any(|(at, pair)| {
        pair[0].0 == name && pair[1].0 == "(" && (at == 0 || body[at - 1].0 != ".")
    })
}

/// The names of the functions that record a skip: those whose body calls
/// `skip(`, and those that call one of them, over and over.
fn recorders<'a>(functions: impl Iterator<Item = &'a Function> + Clone) -> BTreeSet<String> {
    let mut found: BTreeSet<String> = BTreeSet::new();
    loop {
        let more: Vec<String> = functions
            .clone()
            .filter(|function| !found.contains(&function.name))
            .filter(|function| {
                calls(&function.body, "skip")
                    || found.iter().any(|name| calls(&function.body, name))
            })
            .map(|function| function.name.clone())
            .collect();
        if more.is_empty() {
            return found;
        }
        found.extend(more);
    }
}

/// The skips of one `sys_` function written without the test kit.
fn check_function(
    file: &str,
    source: &str,
    function: &Function,
    recorders: &BTreeSet<String>,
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
        if !allowed(line) {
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
                && text(end + 2) == "return"
            {
                refuse(end + 2, "prints a reason and returns");
            }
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
                recorders.iter().any(|name| calls(statement, name))
            });
            if !records {
                refuse(at + 2, "returns from a `let … else` that records no skip");
            }
        }
    }
    violations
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
        let tests = "fn sys_a() { let Some(landlock) = enforcing() else { return }; }\n\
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
