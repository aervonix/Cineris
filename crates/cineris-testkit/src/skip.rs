//! A test that cannot run on this machine says so, and is counted
//! (`docs/testing-and-ci.md`, "A test that cannot run here").
//!
//! A system test that needs something a machine may lack (Landlock, a user
//! namespace, a second user, PowerShell 7) returns early without it, and
//! nextest counts it as passed. [`skip`] is how it returns:
//!
//! ```text
//! if landlock < 6 {
//!     return cineris_testkit::skip(format_args!("Landlock {landlock} does not scope signals"));
//! }
//! let Some(node) = node() else {
//!     return cineris_testkit::skip("no Node.js here: nothing to run the client with");
//! };
//! ```
//!
//! It prints the reason on its own line, the text the test printed before,
//! on standard output (some tests printed it on standard error), so a
//! reader of `--no-capture` output sees what they saw. And when
//! [`VARIABLE`] names a folder, it also writes one record there: the test's
//! binary, the test's name and the reason. `cargo xtask test` and
//! `cargo xtask ci` set it, and after the run print how many tests skipped
//! and why. A skip changes no test's result: a test that must not skip on
//! CI still asserts so itself, before it skips.
//!
//! A helper that a test asks whether it can run (the sandbox's tests'
//! `enforcing()`) calls [`skip`] itself where it says no, and leaves the
//! `return` to the test.
//!
//! **A child's skip is not the test's.** A child a test starts from its own
//! binary inherits the test's environment, the folder and nextest's name
//! of the test included. [`crate::rerun::Rerun`] takes the variable out of
//! the child's environment, since its child runs the same test under the
//! same name; and a skip records only on the thread nextest names, so that
//! a child that runs another test as its entry (a role of
//! [`crate::children`] or [`crate::role`]), or a skip on a thread of no
//! test, prints its reason and records nothing.
//!
//! **The record.** One file per process, `<pid>.skips`, in the folder, so
//! that two tests never write one file at once; a line per skip, the three
//! fields separated by tabs:
//!
//! ```text
//! cineris-sandbox::it<TAB>confined::sys_a_new_user_namespace_is_refused<TAB>this machine refuses user namespaces itself: nothing to test
//! ```
//!
//! The binary is nextest's id of it (`NEXTEST_BINARY_ID`), and the name is
//! the test's as nextest gives it (`NEXTEST_TEST_NAME`), or else the name
//! libtest gives the test's thread: together, the test as a break's
//! `caught-by` names it. A tab or a line break in the reason is written as a
//! space. `xtask` reads the files with its own copy of the format
//! (`xtask/src/skips.rs`).

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test support: a record of a line, appended to a file of the test's process as it \
              skips"
)]

use std::fmt::Display;
use std::io::Write as _;

/// The variable that names the folder records are written in.
pub const VARIABLE: &str = "CINERIS_TESTKIT_SKIPS";

/// Says why the running test does nothing on this machine, and records it
/// where [`VARIABLE`] says. Returns nothing, so that a test returns it:
/// `return cineris_testkit::skip("…");`.
///
/// A record that cannot be written is said on standard error and does not
/// fail the test: the count is a convenience, the test's result is not.
#[allow(
    clippy::print_stdout,
    reason = "the reason is printed for a reader of the test's output, as the test printed it before"
)]
pub fn skip(reason: impl Display) {
    let reason = reason.to_string();
    println!("{reason}");
    let Some(folder) = std::env::var_os(VARIABLE) else {
        return;
    };
    if !is_the_test(
        std::env::var("NEXTEST_TEST_NAME").ok().as_deref(),
        std::thread::current().name(),
    ) {
        return;
    }
    let folder = std::path::Path::new(&folder);
    if let Err(error) = write(folder, &record(&binary(), &test_name(), &reason)) {
        #[allow(
            clippy::print_stderr,
            reason = "a record that was not written is said, and fails nothing"
        )]
        {
            eprintln!("the skip was not recorded in {}: {error}", folder.display());
        }
    }
}

/// Whether a process whose environment names the test `named` (nextest's
/// `NEXTEST_TEST_NAME`) and that asks from the thread called `thread` is
/// that test itself. A child a test starts from its own binary inherits the
/// test's environment, the variable and the folder included, and runs
/// another test as its entry (a role), or its `main` thread is no test's: a
/// skip there is the child's, printed and not recorded, or it would be
/// filed under the test that started it. With no name from nextest there
/// is nothing to tell them apart by, and the skip is recorded.
fn is_the_test(named: Option<&str>, thread: Option<&str>) -> bool {
    named.is_none_or(|named| thread == Some(named))
}

/// Appends `line` to this process's file in `folder`, made if need be.
fn write(folder: &std::path::Path, line: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join(format!("{}.skips", std::process::id())))?
        .write_all(line.as_bytes())
}

/// The line recorded for a skip of `test` in `binary` for `reason`, its
/// line break included.
pub fn record(binary: &str, test: &str, reason: &str) -> String {
    let field = |text: &str| text.replace(['\t', '\r', '\n'], " ");
    format!("{}\t{}\t{}\n", field(binary), field(test), field(reason))
}

/// The running test's binary, as nextest names it; else the executable's
/// file name.
fn binary() -> String {
    std::env::var("NEXTEST_BINARY_ID").unwrap_or_else(|_| {
        std::env::current_exe()
            .ok()
            .and_then(|path| {
                path.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "unknown".to_owned())
    })
}

/// The running test's name, as nextest gives it; else the name of the
/// thread libtest runs it on, which is the test's own unless the test asks
/// from a thread of its own.
fn test_name() -> String {
    std::env::var("NEXTEST_TEST_NAME").unwrap_or_else(|_| {
        std::thread::current()
            .name()
            .unwrap_or("unknown")
            .to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_is_one_line_of_three_fields() {
        assert_eq!(
            record(
                "cineris-sandbox::it",
                "confined::sys_x",
                "no\tLandlock\r\nhere"
            ),
            "cineris-sandbox::it\tconfined::sys_x\tno Landlock  here\n"
        );
    }

    #[test]
    fn records_are_appended_to_the_processs_own_file() {
        let scratch = crate::Scratch::outside("cineris-testkit-skip", "records");
        let folder = scratch.join("skips");
        write(&folder, &record("b", "t", "one")).unwrap();
        write(&folder, &record("b", "t", "two")).unwrap();
        let file = folder.join(format!("{}.skips", std::process::id()));
        assert_eq!(
            std::fs::read_to_string(file).unwrap(),
            "b\tt\tone\nb\tt\ttwo\n"
        );
    }

    #[test]
    fn only_the_test_nextest_names_records() {
        assert!(is_the_test(Some("m::a"), Some("m::a")));
        // A child run as another test's role, or on a thread of no test.
        assert!(!is_the_test(Some("m::a"), Some("m::child_entry")));
        assert!(!is_the_test(Some("m::a"), Some("main")));
        assert!(!is_the_test(Some("m::a"), None));
        // Outside nextest there is no name to go by.
        assert!(is_the_test(None, Some("m::a")));
    }

    #[test]
    fn a_rerun_of_the_test_is_not_given_the_folder() {
        let command = crate::rerun::Rerun::test("m::a").command();
        assert!(
            command
                .get_envs()
                .any(|(name, value)| name == VARIABLE && value.is_none()),
            "{command:?}"
        );
    }

    /// The child of [`sys_a_child_that_skips_records_nothing`]: it skips,
    /// when started as that child, and does nothing otherwise.
    #[test]
    fn child_that_skips() {
        if std::env::var_os("CINERIS_TESTKIT_SKIP_CHILD").is_none() {
            return;
        }
        skip("the child skips");
    }

    /// A child started from the test binary inherits the test's
    /// environment, and with it the folder and the test's name: its skip
    /// is printed and not recorded, while the test itself, named, records.
    #[test]
    fn sys_a_child_that_skips_records_nothing() {
        let scratch = crate::Scratch::outside("cineris-testkit-skip", "child");
        let folder = scratch.join("skips");
        let entry = "skip::tests::child_that_skips";
        let run = |named: &str| {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([entry, "--exact", "--nocapture", "--test-threads", "1"])
                .env("CINERIS_TESTKIT_SKIP_CHILD", "1")
                .env(VARIABLE, &folder)
                .env("NEXTEST_TEST_NAME", named)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("the child skips"),
                "{output:?}"
            );
        };
        run("skip::tests::sys_a_child_that_skips_records_nothing");
        let records = || {
            std::fs::read_dir(&folder)
                .map(|entries| entries.count())
                .unwrap_or(0)
        };
        assert_eq!(records(), 0, "a child's skip was filed under its parent");
        // The same child, named as the test it runs, records.
        run(entry);
        assert_eq!(records(), 1);
    }

    #[test]
    fn a_test_is_named_as_libtest_names_its_thread() {
        // Under nextest the name is the variable's, and it is the same.
        let name = test_name();
        assert!(
            name.ends_with("a_test_is_named_as_libtest_names_its_thread"),
            "{name}"
        );
    }
}
