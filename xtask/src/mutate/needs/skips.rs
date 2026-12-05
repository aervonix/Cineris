//! Which tests return early on a machine that lacks something, read from
//! their source, and whether each break says it needs what the tests it
//! names lack (review round 2, finding 2).
//!
//! A break caught only by a test that returns early below Landlock 3 is
//! reported not caught on such a machine, though nothing is wrong with the
//! tests. So a break that names such a test must need what the test needs,
//! and a break that names none must not: a need said where no test asks it
//! keeps the break from being judged where it could be.
//!
//! The tests are found by reading the test functions of [`SCANNED`]'s
//! crates, token by token ([`crate::mutate::lex`]): a `#[test]` function
//! whose body has a `return` and one of [`LANDLOCK_CALLS`] (or `landlock <
//! N`, or the user namespace's `"--user"`, or the bind test's
//! [`MOUNT_CALL`]) is taken to return early without it. A function that is
//! not a test and does the same is a helper that skips for the tests that
//! call it: [`HELPERS`] names the one known (the adversary's `Reach::run`,
//! whose call is among the [`LANDLOCK_CALLS`]), and another is an error
//! until it is named there and its call added.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::Need;
use crate::mutate::lex;
use crate::mutate::list::{Break, names_id};

/// The crates whose tests are read.
pub(super) const SCANNED: [&str; 3] = ["cineris-sandbox", "cineris-core", "cineris-cli"];

/// What a test returns early without.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Skip {
    /// A Landlock ABI of at least this.
    Landlock(u32),
    /// A user namespace an unprivileged user may make.
    UserNamespaces,
    /// A mount namespace of the test's own, unprivileged or as root on a
    /// runner.
    MountOrRoot,
}

/// The calls, as tokens, after which a test returns when the sandbox does
/// not enforce: the confined tests' `enforcing()`, the core's
/// `enforcing_here()`, the sandbox's own `detect().assess()`, and the
/// adversary's `Reach::run`.
pub(super) const LANDLOCK_CALLS: [&[&str]; 4] = [
    &["enforcing", "(", ")"],
    &["enforcing_here", "(", ")"],
    &["detect", "(", ")", ".", "assess", "(", ")"],
    &["Reach", ":", ":", "run", "("],
];

/// The bind test's helper, which makes its mount namespace or says there
/// is none.
pub(super) const MOUNT_CALL: [&str; 2] = ["own_mount_namespace", "("];

/// The helpers, not tests, that return early for the tests that call them,
/// each by its module path and name.
pub(super) const HELPERS: [&str; 1] = ["cineris-core::it adversary::run"];

/// What the test whose body is `body` returns early without.
pub(super) fn skips_of(body: &[&str]) -> BTreeSet<Skip> {
    let mut skips = BTreeSet::new();
    if !body.contains(&"return") {
        return skips;
    }
    let has = |call: &[&str]| body.windows(call.len()).any(|window| window == call);
    if LANDLOCK_CALLS.iter().any(|call| has(call)) {
        skips.insert(Skip::Landlock(3));
    }
    for window in body.windows(3) {
        if window[0] == "landlock"
            && window[1] == "<"
            && let Ok(abi) = window[2].parse::<u32>()
        {
            skips.insert(Skip::Landlock(abi));
        }
    }
    if body.contains(&"\"--user\"") {
        skips.insert(Skip::UserNamespaces);
    }
    if has(&MOUNT_CALL) {
        skips.insert(Skip::MountOrRoot);
    }
    skips
}

/// A function of a source file: its path inside the file's module, whether
/// it is a test, and the texts of its body's tokens.
pub(super) struct Function {
    pub(super) path: Vec<String>,
    pub(super) test: bool,
    pub(super) body: Vec<String>,
}

/// The functions of `source`, in modules written inline too.
pub(super) fn functions(source: &str) -> Vec<Function> {
    let all = lex::tokens(source);
    let texts: Vec<&str> = all.iter().map(|token| token.text(source)).collect();
    let mut found = Vec::new();
    walk(&texts, 0, texts.len(), &mut Vec::new(), &mut found);
    found
}

fn walk(
    texts: &[&str],
    from: usize,
    to: usize,
    module: &mut Vec<String>,
    found: &mut Vec<Function>,
) {
    let mut at = from;
    while at < to {
        if texts[at] == "mod" && at + 2 < to && texts[at + 2] == "{" {
            let Some(close) = matching(texts, at + 2) else {
                return;
            };
            module.push(texts[at + 1].to_owned());
            walk(texts, at + 3, close, module, found);
            module.pop();
            at = close + 1;
            continue;
        }
        if texts[at] == "fn" && at + 1 < to {
            let Some(open) = (at..to).find(|&index| matches!(texts[index], "{" | ";")) else {
                return;
            };
            if texts[open] == ";" {
                at = open + 1;
                continue;
            }
            let Some(close) = matching(texts, open) else {
                return;
            };
            let mut path = module.clone();
            path.push(texts[at + 1].to_owned());
            found.push(Function {
                path,
                test: is_test(texts, at),
                body: texts[open..=close]
                    .iter()
                    .map(|text| (*text).to_owned())
                    .collect(),
            });
            at = close + 1;
            continue;
        }
        at += 1;
    }
}

/// The index of the bracket that closes the one at `open`.
fn matching(texts: &[&str], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, text) in texts.iter().enumerate().skip(open) {
        match *text {
            "{" | "(" | "[" => depth += 1,
            "}" | ")" | "]" => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether the function whose `fn` is at `at` has `#[test]` or
/// `#[tokio::test…]` among the attributes before it.
fn is_test(texts: &[&str], at: usize) -> bool {
    let mut end = at;
    while end > 0
        && matches!(
            texts[end - 1],
            "pub" | "crate" | "(" | ")" | "async" | "const"
        )
    {
        end -= 1;
    }
    while end > 0 && texts[end - 1] == "]" {
        let mut depth = 0usize;
        let mut open = None;
        for index in (0..end).rev() {
            match texts[index] {
                "]" => depth += 1,
                "[" => {
                    depth -= 1;
                    if depth == 0 {
                        open = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(open) = open.filter(|open| *open > 0 && texts[open - 1] == "#") else {
            return false;
        };
        let words = &texts[open + 1..end - 1];
        if words == ["test"] || words.starts_with(&["tokio", ":", ":", "test"]) {
            return true;
        }
        end = open - 1;
    }
    false
}

/// The tests of [`SCANNED`]'s crates that return early without something,
/// by their id (`<binary> <path>`, as a `caught-by` names them), and the
/// helpers that do it that [`HELPERS`] does not name.
pub(super) fn skipping_tests(root: &Path) -> (BTreeMap<String, BTreeSet<Skip>>, Vec<String>) {
    let mut tests = BTreeMap::new();
    let mut helpers = Vec::new();
    for krate in SCANNED {
        let folder = root.join("crates").join(krate);
        for (place, binary) in [("tests", None), ("src", Some(krate.to_owned()))] {
            for file in rust_files(&folder.join(place)) {
                let relative = file
                    .strip_prefix(folder.join(place))
                    .expect("under its folder");
                let mut parts: Vec<String> = relative
                    .with_extension("")
                    .iter()
                    .map(|part| part.to_string_lossy().into_owned())
                    .collect();
                let binary = match &binary {
                    Some(binary) => binary.clone(),
                    None => format!("{krate}::{}", parts.remove(0)),
                };
                if parts
                    .last()
                    .is_some_and(|last| matches!(last.as_str(), "lib" | "main" | "mod"))
                {
                    parts.pop();
                }
                let source = std::fs::read_to_string(&file).expect("a source file reads");
                for function in functions(&source) {
                    let body: Vec<&str> = function.body.iter().map(String::as_str).collect();
                    let skips = skips_of(&body);
                    if skips.is_empty() {
                        continue;
                    }
                    let mut path = parts.clone();
                    path.extend(function.path);
                    let id = format!("{binary} {}", path.join("::"));
                    if function.test {
                        tests.insert(id, skips);
                    } else if !HELPERS.contains(&id.as_str()) {
                        helpers.push(id);
                    }
                }
            }
        }
    }
    (tests, helpers)
}

/// The `.rs` files under `folder`, in order.
fn rust_files(folder: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// What is wrong with what `one` says it needs, against what the tests it
/// names return early without: one line for each.
pub(super) fn said_against_skips(
    one: &Break,
    skipping: &BTreeMap<String, BTreeSet<Skip>>,
) -> Vec<String> {
    let skips: BTreeSet<Skip> = skipping
        .iter()
        .filter(|(id, _)| one.caught_by.iter().any(|entry| names_id(entry, id)))
        .flat_map(|(_, skips)| skips.iter().copied())
        .collect();
    let mut wrong = Vec::new();
    let landlock = skips
        .iter()
        .filter_map(|skip| match skip {
            Skip::Landlock(abi) => Some(*abi),
            _ => None,
        })
        .max();
    let said: Vec<u32> = one
        .needs
        .iter()
        .flat_map(|entry| entry.0.iter())
        .filter_map(|need| match need {
            Need::Landlock(abi) => Some(*abi),
            _ => None,
        })
        .collect();
    let alone = |need: Need| one.needs.iter().any(|entry| entry.0 == [need]);
    match (landlock, said.as_slice()) {
        (None, []) => {}
        (Some(abi), [one_abi]) if *one_abi == abi && alone(Need::Landlock(abi)) => {}
        (Some(abi), []) => wrong.push(format!(
            "does not need `landlock>={abi}`, though a test it names returns early without it"
        )),
        (Some(abi), _) => wrong.push(format!(
            "needs another Landlock than `landlock>={abi}`, the most a test it names returns \
             early without"
        )),
        (None, _) => wrong.push(
            "needs `landlock`, though no test it names returns early without Landlock".to_owned(),
        ),
    }
    let namespaces: [(Skip, &[Need], &str); 2] = [
        (
            Skip::UserNamespaces,
            &[Need::UserNamespaces],
            "user-namespaces",
        ),
        (
            Skip::MountOrRoot,
            &[Need::MountNamespaces, Need::SudoOnRunner],
            "mount-namespaces | sudo-on-runner",
        ),
    ];
    for (skip, wanted, word) in namespaces {
        let says = one.needs.iter().any(|entry| {
            entry.0.len() == wanted.len() && wanted.iter().all(|need| entry.0.contains(need))
        });
        let mentions = one
            .needs
            .iter()
            .any(|entry| wanted.iter().any(|need| entry.0.contains(need)));
        if skips.contains(&skip) && !says {
            wrong.push(format!(
                "does not need `{word}`, though a test it names returns early without it"
            ));
        }
        if !skips.contains(&skip) && mentions {
            wrong.push(format!(
                "needs `{word}`, though no test it names returns early without it"
            ));
        }
    }
    wrong
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bodies(source: &str) -> Vec<(String, bool, BTreeSet<Skip>)> {
        functions(source)
            .into_iter()
            .map(|function| {
                let body: Vec<&str> = function.body.iter().map(String::as_str).collect();
                (function.path.join("::"), function.test, skips_of(&body))
            })
            .collect()
    }

    #[test]
    fn a_test_that_returns_early_is_read_from_its_source_with_its_module() {
        let source = r#"
// A comment that says enforcing() and return is not code.
fn enforcing() -> Option<u8> { detect().assess(); None }

#[test]
fn sys_confined() {
    let Some(landlock) = enforcing() else { return };
    if landlock < 6 {
        return;
    }
}

mod confined {
    #[test]
    #[cfg(target_os = "linux")]
    fn sys_core() {
        if !crate::sandbox::enforcing_here() {
            return;
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn sys_namespace() {
        let Some(_) = enforcing() else { return };
        let _ = ["--user", "true"];
        if own_mount_namespace(&bind).is_none() { return; }
    }

    #[test]
    fn sys_always() {
        assert!(enforcing_here() || true);
    }
}

#[test]
fn sys_adversary() {
    let Some(_) = Reach::run("x", "y") else { return };
}

fn helper() -> bool {
    if !enforcing_here() {
        return false;
    }
    true
}
"#;
        let read = bodies(source);
        let of = |name: &str| {
            read.iter()
                .find(|(path, _, _)| path == name)
                .unwrap_or_else(|| panic!("{name} in {read:?}"))
                .clone()
        };
        assert_eq!(
            of("enforcing"),
            ("enforcing".into(), false, BTreeSet::new())
        );
        assert_eq!(
            of("sys_confined").2,
            BTreeSet::from([Skip::Landlock(3), Skip::Landlock(6)])
        );
        assert_eq!(
            of("confined::sys_core"),
            (
                "confined::sys_core".into(),
                true,
                BTreeSet::from([Skip::Landlock(3)])
            )
        );
        assert_eq!(
            of("confined::sys_namespace").2,
            BTreeSet::from([Skip::Landlock(3), Skip::UserNamespaces, Skip::MountOrRoot])
        );
        assert!(of("confined::sys_namespace").1);
        assert_eq!(of("confined::sys_always").2, BTreeSet::new());
        assert_eq!(of("sys_adversary").2, BTreeSet::from([Skip::Landlock(3)]));
        assert_eq!(
            of("helper"),
            ("helper".into(), false, BTreeSet::from([Skip::Landlock(3)]))
        );
    }

    fn the_lists() -> Vec<Break> {
        crate::mutate::list::load_all(&crate::workspace::root()).unwrap()
    }

    fn the_tests() -> BTreeMap<String, BTreeSet<Skip>> {
        let (tests, helpers) = skipping_tests(&crate::workspace::root());
        assert!(
            helpers.is_empty(),
            "functions that are not tests return early as a test does: {helpers:?}; name each \
             in `HELPERS` and its call in `LANDLOCK_CALLS`"
        );
        tests
    }

    #[test]
    fn every_break_needs_exactly_what_the_tests_it_names_return_early_without() {
        let tests = the_tests();
        // 94 when this was written: far fewer is a reading that no longer
        // finds them.
        assert!(tests.len() >= 90, "{} tests found: {tests:?}", tests.len());
        let skip = |id: &str| tests.get(id).cloned().unwrap_or_default();
        assert_eq!(
            skip(
                "cineris-sandbox::it confined::sys_a_signal_to_a_process_outside_the_sandbox_is_refused"
            ),
            BTreeSet::from([Skip::Landlock(3), Skip::Landlock(6)])
        );
        assert!(
            skip("cineris-sandbox::it confined::sys_a_new_user_namespace_is_refused")
                .contains(&Skip::UserNamespaces)
        );
        assert!(
            skip("cineris-sandbox::it confined::sys_a_bind_of_dev_elsewhere_is_left_out")
                .contains(&Skip::MountOrRoot)
        );
        assert!(
            skip("cineris-core::it adversary::sys_an_adversarial_command_reaches_only_what_it_may")
                .contains(&Skip::Landlock(3))
        );
        assert!(skip(
            "cineris-sandbox::it bare::launched::sys_a_bare_child_through_its_launcher_reads_only_what_it_needs_to_start"
        )
        .contains(&Skip::Landlock(3)));
        let wrong: Vec<String> = the_lists()
            .iter()
            .flat_map(|one| {
                said_against_skips(one, &tests)
                    .into_iter()
                    .map(|why| format!("{} ({}): {why}", one.id, one.place()))
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A break of the lists, its `needs:` made `needs`.
    fn saying(all: &[Break], id: &str, needs: &str) -> Break {
        let mut one = all
            .iter()
            .find(|one| one.id == id)
            .unwrap_or_else(|| panic!("{id} is in the lists"))
            .clone();
        one.needs = if needs.is_empty() {
            Vec::new()
        } else {
            super::super::parse(needs).unwrap()
        };
        one
    }

    #[test]
    fn a_break_that_needs_more_or_less_than_its_tests_is_refused() {
        let all = the_lists();
        let tests = the_tests();
        let wrong = |id: &str, needs: &str| said_against_skips(&saying(&all, id, needs), &tests);
        // The review's two: one said too much, one too little.
        assert_eq!(
            wrong("step-26/network-filter-not-loaded", "landlock>=6, btrfs"),
            [
                "needs another Landlock than `landlock>=3`, the most a test it names returns early \
              without"
            ]
        );
        assert_eq!(
            wrong("security-fix-3/harness-git-as-it-is-at-unrestricted", ""),
            ["does not need `landlock>=3`, though a test it names returns early without it"]
        );
        // A need no test asks.
        assert_eq!(
            wrong("tooling-13/needs-budget-counts-the-unjudged", "landlock>=3"),
            ["needs `landlock`, though no test it names returns early without Landlock"]
        );
        assert_eq!(
            wrong(
                "step-26/network-filter-not-loaded",
                "landlock>=3, user-namespaces"
            ),
            ["needs `user-namespaces`, though no test it names returns early without it"]
        );
        assert_eq!(
            wrong("step-26/user-namespaces-allowed", "landlock>=3"),
            ["does not need `user-namespaces`, though a test it names returns early without it"]
        );
        assert_eq!(
            wrong(
                "sandbox-fixes/the-mount-table-not-read",
                "landlock>=3, mount-namespaces"
            ),
            [
                "does not need `mount-namespaces | sudo-on-runner`, though a test it names returns \
              early without it"
            ]
        );
        assert_eq!(
            wrong("step-26/signals-not-scoped", "landlock>=3"),
            [
                "needs another Landlock than `landlock>=6`, the most a test it names returns early \
              without"
            ]
        );
        assert!(wrong("step-26/signals-not-scoped", "landlock>=6").is_empty());
    }
}
