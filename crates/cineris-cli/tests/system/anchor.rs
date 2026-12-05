//! The administrator's anchor, installed for real (the signed approvals'
//! fourth pull request; `docs/steps/signed-approvals/parts/admin-anchor.md`,
//! "The anchor in the core's stories"): a test cannot make a file of
//! root's, so this one asks `sudo` for it, which a hosted Linux runner
//! gives with no password. Where `sudo -n true` fails it is not run, and
//! says so; where `CI` is set it must run.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::CINERIS;

/// `sudo`, from the system's folder.
const SUDO: &str = "/usr/bin/sudo";

/// `sudo -n` with `arguments`: its output.
fn sudo(arguments: &[&str]) -> Output {
    Command::new(SUDO)
        .arg("-n")
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .expect("sudo starts")
}

/// `nobody`'s user and group ids, from `/etc/passwd`.
fn nobody() -> Option<(u32, u32)> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        (fields.first() == Some(&"nobody"))
            .then(|| Some((fields.get(2)?.parse().ok()?, fields.get(3)?.parse().ok()?)))
            .flatten()
    })
}

/// The folder root made under `/tmp`, removed with `sudo rm` whatever the
/// test's outcome.
struct RootFolder(PathBuf);

impl Drop for RootFolder {
    fn drop(&mut self) {
        let _ = sudo(&["rm", "-rf", "--", self.0.to_str().unwrap()]);
    }
}

/// `cineris approvals status` run as `nobody`, with no group, through
/// `sudo setpriv`, its anchors' folder `anchors` (the test hook of a build
/// for tests) and its home `home`: what it printed.
fn status_as(uid: u32, gid: u32, binary: &Path, anchors: &Path, home: &Path) -> Output {
    sudo(&[
        "/usr/bin/setpriv",
        &format!("--reuid={uid}"),
        &format!("--regid={gid}"),
        "--clear-groups",
        "/usr/bin/env",
        "-i",
        &format!("HOME={}", home.display()),
        "PATH=/usr/bin:/bin",
        &format!(
            "{}={}",
            cineris_core::anchor::TEST_ANCHORS,
            anchors.display()
        ),
        binary.to_str().unwrap(),
        "approvals",
        "status",
    ])
}

fn shown(output: &Output) -> String {
    format!(
        "status {:?}\n--- stdout:\n{}\n--- stderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// A real anchor, root's, in a folder root made directly under `/tmp`,
/// opens a core's approvals with no password: `approvals status`, run as
/// `nobody` with every group cleared, finds the anchor of its key, says
/// that it holds there, and that a session opens the approvals with it,
/// having checked the stores. `nobody`, and not the runner's own user,
/// since the runner's user is listed in `docker` in `/etc/group`, which
/// refuses the anchor whatever the process holds. And apart: the runner's
/// user, holding `docker`, is refused, and says why.
#[test]
fn sys_a_real_anchor_opens_the_approvals_and_docker_refuses_it() {
    let can = Path::new(SUDO).exists() && sudo(&["true"]).status.success();
    let nobody = nobody();
    let (Some((uid, gid)), true) = (nobody, can) else {
        assert!(
            std::env::var_os("CI").is_none(),
            "a Linux runner has `sudo` with no password and `nobody`"
        );
        return cineris_testkit::skip(
            "not run: `sudo -n true` fails here, or there is no `nobody`",
        );
    };
    // Under WSL the anchor never holds (`wsl.exe -u root`).
    let wsl = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .is_ok_and(|release| release.to_ascii_lowercase().contains("microsoft"));
    if wsl {
        return cineris_testkit::skip("not run: under WSL the administrator's anchor never holds");
    }
    let made = sudo(&["mktemp", "-d", "/tmp/cineris-anchors-XXXXXXXX"]);
    assert!(made.status.success(), "{}", shown(&made));
    let folder = PathBuf::from(String::from_utf8(made.stdout).unwrap().trim());
    let _gone = RootFolder(folder.clone());
    let folder_text = folder.to_str().unwrap().to_owned();
    assert!(sudo(&["chmod", "0755", &folder_text]).status.success());

    // The anchor of the person's key. The core opens with it whether or
    // not a key file is there: the key file takes no part.
    let (_, key) = cineris_core::signed::KeyFile::make(
        b"the person's own password",
        cineris_core::signed::Salt::from_bytes([5; cineris_core::signed::Salt::LEN]),
        cineris_core::signed::Cost::new(64, 1, 1).unwrap(),
        cineris_protocol::ids::Timestamp::new("2026-12-05T10:00:00Z"),
    )
    .unwrap();
    let text = cineris_core::signed::anchor::anchor_text(
        &key.verifier(),
        &cineris_protocol::ids::Timestamp::new("2026-12-05T10:00:00Z"),
    );
    let scratch = cineris_testkit::Scratch::outside("cineris-cli-anchor", "real");
    let written = scratch.join("anchor.pub");
    std::fs::write(&written, &text).unwrap();
    let anchor = folder.join(format!("{uid}.pub"));
    for arguments in [
        vec![
            "install",
            "-m",
            "0644",
            "-o",
            "root",
            "-g",
            "root",
            written.to_str().unwrap(),
            anchor.to_str().unwrap(),
        ],
        // The binary where `nobody` can run it, and a home of its own.
        vec![
            "install",
            "-m",
            "0755",
            "-o",
            "root",
            "-g",
            "root",
            CINERIS,
            &format!("{folder_text}/cineris"),
        ],
        vec![
            "install",
            "-d",
            "-m",
            "0700",
            "-o",
            &uid.to_string(),
            "-g",
            &gid.to_string(),
            &format!("{folder_text}/home"),
        ],
    ] {
        let done = sudo(&arguments);
        assert!(done.status.success(), "{arguments:?}: {}", shown(&done));
    }
    let opened = status_as(
        uid,
        gid,
        &folder.join("cineris"),
        &folder,
        &folder.join("home"),
    );
    let said = String::from_utf8_lossy(&opened.stdout);
    assert!(opened.status.success(), "{}", shown(&opened));
    assert!(
        said.contains(&format!(
            "Administrator's anchor: set (`{}`), key {}",
            anchor.display(),
            key.verifier().fingerprint()
        )),
        "{}",
        shown(&opened)
    );
    assert!(said.contains("An anchor holds here."), "{}", shown(&opened));
    assert!(
        said.contains("A session opens your approvals with it as it starts, without your password"),
        "{}",
        shown(&opened)
    );

    // The runner's own user, holding `docker`: refused, and why.
    let groups = Command::new("/usr/bin/id")
        .arg("-Gn")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    if groups.split_whitespace().any(|group| group == "docker") {
        let home = scratch.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let refused = Command::new(CINERIS)
            .args(["approvals", "status"])
            .env_clear()
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .env(cineris_core::anchor::TEST_ANCHORS, &folder)
            .stdin(Stdio::null())
            .output()
            .expect("the binary starts");
        let said = String::from_utf8_lossy(&refused.stdout);
        assert!(
            said.contains("An anchor does not hold here: you hold the `docker` group"),
            "{}",
            shown(&refused)
        );
    } else {
        assert!(
            std::env::var_os("CI").is_none(),
            "a hosted Linux runner's user holds `docker`: {groups}"
        );
    }
}
