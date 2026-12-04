//! What the sandbox did to a command that ended badly, in one line for the
//! model (`docs/architecture/06-permissions-and-sandbox.md`, "Leaving the
//! sandbox").
//!
//! The kernel does not tell a process's parent which rule refused what, so
//! the line is read from what the command printed:
//!
//! - **The launcher's own line** ([`MARK`](crate::launch::MARK)): the
//!   command did not run, and why.
//! - **A write outside the write roots:** a line that reports a refusal
//!   (`Permission denied`, `Operation not permitted`, `EACCES`, `EPERM`,
//!   `Read-only file system`) and names an absolute path that no write
//!   root holds.
//! - **The network,** when it is off: the messages programs print when
//!   they cannot make a socket or look up a name.
//! - **System V IPC,** when it is refused: a refusal on a line that names a
//!   System V call or what it makes (a PostgreSQL server's "could not
//!   create shared memory segment"), with the setting that allows it.
//!
//! It names only what it can name. A refusal of a path inside the
//! workspace is the file system's own (a file's mode), not the sandbox's,
//! and is not explained as one.

use std::path::{Path, PathBuf};

use crate::launch::{FAILED, MARK};
use crate::policy::{Network, Policy, SysvIpc};

/// What a line says when the operating system refused something.
const REFUSALS: &[&str] = &[
    "permission denied",
    "operation not permitted",
    "eacces",
    "eperm",
    "read-only file system",
    "errno 13",
    "errno 1]",
    "os error 13",
    "os error 1)",
];

/// What programs print when they cannot reach the network.
const NETWORK: &[&str] = &[
    "could not resolve host",
    "couldn't resolve host",
    "temporary failure in name resolution",
    "name or service not known",
    "failed to resolve",
    "getaddrinfo",
    "eai_again",
    "enotfound",
    "network is unreachable",
    "failed to establish a new connection",
    "socket: operation not permitted",
    "could not create socket",
    "couldn't connect to server",
    "failed to connect to",
    "dial tcp",
    "connection refused",
    "no route to host",
    "unable to access 'http",
];

/// What a line about System V IPC names: its calls, and what they make.
const SYSV_IPC: &[&str] = &[
    "shmget",
    "shmat",
    "shmctl",
    "semget",
    "semop",
    "semctl",
    "msgget",
    "msgsnd",
    "msgrcv",
    "shared memory segment",
    "semaphore",
    "message queue",
    "sysv",
    "system v",
];

/// The way out the model is told of.
const LEAVE: &str = "To run it outside the sandbox, call `shell` again with `\"sandbox\": false`; \
                     the user is asked first.";

/// The line for a command that ended with `code` after printing `output`.
/// It goes into the command's result, which the model reads, after the
/// output is shaped; the paths in it come from the output and the policy,
/// so every character that would act unseen in it is an escape
/// (`cineris_base::visible`; the independent review of step 18's fixes).
#[must_use]
pub fn explain(policy: &Policy, code: Option<i32>, output: &str) -> Option<String> {
    line(policy, code, output).map(|line| cineris_base::visible(&line).into_owned())
}

fn line(policy: &Policy, code: Option<i32>, output: &str) -> Option<String> {
    if code == Some(0) {
        return None;
    }
    let lines = || output.lines().map(str::trim);
    if let Some(line) = lines().find(|line| line.starts_with(MARK))
        && matches!(code, Some(FAILED | 126 | 127))
    {
        let why = line[MARK.len()..].trim();
        return Some(format!("[The sandbox launcher stopped: {why}]"));
    }
    for line in lines() {
        let lower = line.to_lowercase();
        if !REFUSALS.iter().any(|refusal| lower.contains(refusal)) {
            continue;
        }
        // The path a refusal is about comes last on its line, after the
        // program's own name (`/bin/sh: 1: cannot create /x: Permission
        // denied`) and the source of a move.
        let paths: Vec<PathBuf> = paths_in(line).collect();
        if let Some(path) = paths.into_iter().rev().find(|path| outside(policy, path)) {
            return Some(format!(
                "[The sandbox refused a write to {}: commands may write only under {}. {LEAVE}]",
                path.display(),
                roots(policy)
            ));
        }
    }
    if policy.sysv_ipc == SysvIpc::Refused
        && lines().any(|line| {
            let lower = line.to_lowercase();
            REFUSALS.iter().any(|refusal| lower.contains(refusal))
                && SYSV_IPC.iter().any(|sign| lower.contains(sign))
        })
    {
        return Some(format!(
            "[The sandbox refuses System V shared memory, semaphores and message queues \
             (`sandbox.sysv_ipc = false`): a user may allow them with `sandbox.sysv_ipc = true`. \
             {LEAVE}]"
        ));
    }
    if policy.network == Network::Off
        && lines().any(|line| {
            let lower = line.to_lowercase();
            NETWORK.iter().any(|sign| lower.contains(sign))
        })
    {
        return Some(format!(
            "[The sandbox keeps commands off the network (`sandbox.network = \"off\"`): no \
             connection can be made, to this machine's own addresses included. {LEAVE}]"
        ));
    }
    None
}

/// Whether the sandbox, and not the file system, would refuse to write
/// `path`.
fn outside(policy: &Policy, path: &Path) -> bool {
    path != Path::new("/dev/null") && !policy.may_write(path)
}

/// The write roots, for a sentence.
fn roots(policy: &Policy) -> String {
    match policy.write.as_slice() {
        [] => "nothing: this command may write nowhere".to_owned(),
        roots => roots
            .iter()
            .map(|root| root.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// The absolute paths a line names, as programs quote them: bare, or in
/// single, double or typographic quotes, with a trailing `:` or `,` left
/// off.
fn paths_in(line: &str) -> impl Iterator<Item = PathBuf> + '_ {
    line.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`' | '‘' | '’' | '(' | ')'))
        .map(|word| word.trim_end_matches([':', ',', ';', '.']))
        .filter(|word| word.starts_with('/') && word.len() > 1)
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Reach, SysvIpc};

    fn policy(network: Network) -> Policy {
        Policy {
            read: Reach::All,
            write: vec![PathBuf::from("/work"), PathBuf::from("/tmp/cin-s1")],
            network,
            sysv_ipc: SysvIpc::Refused,
            temp: Some(PathBuf::from("/tmp/cin-s1")),
            landlock: 6,
        }
    }

    #[test]
    fn a_refused_write_outside_the_roots_is_named() {
        let policy = policy(Network::Off);
        for (output, path) in [
            (
                "touch: cannot touch '/srv/u/x': Permission denied",
                "/srv/u/x",
            ),
            ("bash: /etc/hosts: Permission denied", "/etc/hosts"),
            (
                "/bin/sh: 1: cannot create /srv/u/new: Permission denied",
                "/srv/u/new",
            ),
            (
                "mv: cannot move '/work/a' to '/srv/u/a': Permission denied",
                "/srv/u/a",
            ),
            (
                "PermissionError: [Errno 13] Permission denied: '/srv/u/.cache/pip'",
                "/srv/u/.cache/pip",
            ),
            (
                "Error: EACCES: permission denied, open '/srv/u/.npm/_cacache/tmp'",
                "/srv/u/.npm/_cacache/tmp",
            ),
            (
                "mkdir: cannot create directory ‘/opt/y’: Permission denied",
                "/opt/y",
            ),
        ] {
            let line = explain(&policy, Some(1), output).expect(output);
            assert!(line.contains(path), "{line}");
            assert!(line.contains("/work, /tmp/cin-s1"), "{line}");
            assert!(line.contains("\"sandbox\": false"), "{line}");
        }
    }

    /// The line goes into the result the model reads: a path from the
    /// output or a root that holds a character that would act unseen is an
    /// escape there (the independent review of step 18's fixes).
    #[test]
    fn a_path_the_line_names_is_written_as_an_escape() {
        use cineris_testkit::hostile::{self, Kind};
        // Every name of the hostile set that acts unseen, in the output's
        // path and in a root of the policy. The text of a path never holds
        // a NUL.
        for kind in [Kind::Control, Kind::Bidi, Kind::Format, Kind::Escape] {
            for name in hostile::of(kind) {
                if name.text.contains('\0') {
                    continue;
                }
                let (text, shown) = (&name.text, &name.shown);
                let mut policy = policy(Network::Off);
                policy.write.push(PathBuf::from(format!("/work/r{text}t")));
                let line = explain(
                    &policy,
                    Some(1),
                    &format!("touch: cannot touch '/srv/x{text}y': Permission denied"),
                )
                .expect("a line");
                // A path in the output ends at whitespace, as it does at a
                // space: what follows a tab is not part of it.
                if !text.chars().any(char::is_whitespace) {
                    assert!(
                        line.contains(&format!("/srv/x{shown}y")),
                        "{}: {line}",
                        name.label
                    );
                }
                assert!(
                    line.contains(&format!("/work/r{shown}t")),
                    "{}: {line}",
                    name.label
                );
                assert!(
                    !line.chars().any(cineris_base::acts_unseen),
                    "{}: {line:?}",
                    name.label
                );
            }
        }
    }

    #[test]
    fn a_refusal_inside_the_roots_is_not_the_sandboxs() {
        let policy = policy(Network::Full);
        for output in [
            "touch: cannot touch '/work/locked': Permission denied",
            "bash: /dev/null: Permission denied",
            "rm: cannot remove 'relative': Permission denied",
            "Permission denied (publickey).",
        ] {
            assert_eq!(explain(&policy, Some(1), output), None, "{output}");
        }
        // A command that succeeded is left alone, whatever it printed.
        assert_eq!(
            explain(
                &policy,
                Some(0),
                "touch: cannot touch '/etc/x': Permission denied"
            ),
            None
        );
    }

    #[test]
    fn a_network_failure_is_named_only_when_the_network_is_off() {
        for output in [
            "curl: (6) Could not resolve host: example.com",
            "fatal: unable to access 'https://github.com/a/b/': Could not resolve host: github.com",
            "socket: Operation not permitted",
            "urllib.error.URLError: <urlopen error [Errno -3] Temporary failure in name resolution>",
            "npm error getaddrinfo EAI_AGAIN registry.npmjs.org",
        ] {
            let line = explain(&policy(Network::Off), Some(6), output).expect(output);
            assert!(line.contains("network"), "{line}");
            assert_eq!(explain(&policy(Network::Full), Some(6), output), None);
        }
    }

    #[test]
    fn a_refused_system_v_call_names_the_setting_that_allows_it() {
        for output in [
            "FATAL:  could not create shared memory segment: Operation not permitted\n\
             DETAIL:  Failed system call was shmget(key=5432001, size=56, 03600).",
            "PermissionError: [Errno 1] Operation not permitted: semget",
            "msgget: Operation not permitted",
        ] {
            let line = explain(&policy(Network::Full), Some(1), output).expect(output);
            assert!(line.contains("`sandbox.sysv_ipc = true`"), "{line}");
            let allowed = Policy {
                sysv_ipc: SysvIpc::Allowed,
                ..policy(Network::Full)
            };
            assert_eq!(explain(&allowed, Some(1), output), None);
        }
        // A semaphore that is only named is not a refusal.
        assert_eq!(
            explain(&policy(Network::Full), Some(1), "waiting on the semaphore"),
            None
        );
    }

    #[test]
    fn the_launchers_own_line_says_why_the_command_did_not_run() {
        let output = format!(
            "{MARK} the sandbox could not be applied, so the command was not run: seccomp: x"
        );
        let line = explain(&policy(Network::Off), Some(FAILED), &output).unwrap();
        assert!(
            line.contains("seccomp: x") && line.contains("not run"),
            "{line}"
        );
        // The same text from a command that exited otherwise is not the
        // launcher's.
        assert_eq!(explain(&policy(Network::Full), Some(3), &output), None);
    }
}
