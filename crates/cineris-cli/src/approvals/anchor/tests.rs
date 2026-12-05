use std::path::{Path, PathBuf};

use cineris_core::signed::anchor::Holding;
use cineris_protocol::ids::Timestamp;

use super::*;

fn holds() -> Holding {
    Holding::default()
}

fn refused(why: &str) -> Holding {
    Holding {
        refusal: Some(why.to_owned()),
        warnings: Vec::new(),
    }
}

/// What `approvals status` says of the anchor: none, one set (its key and
/// that the password's key is checked at the next yes), one not used and
/// why; whether one holds here and why not; and each warning, the `sudo`
/// rule with no password among them.
#[test]
fn the_status_says_whether_an_anchor_is_set_and_holds_and_warns_of_nopasswd() {
    let file = Some("/etc/cineris/anchors/1000.pub".to_owned());
    let none = status_lines(&AnchorStatus {
        file: file.clone(),
        read: Ok(None),
        holding: holds(),
        nopasswd: false,
        opens: None,
    });
    assert_eq!(
        none,
        "Administrator's anchor: none is set (`/etc/cineris/anchors/1000.pub`).\nAn anchor holds \
         here.\n"
    );

    let set = status_lines(&AnchorStatus {
        file: file.clone(),
        read: Ok(Some((
            "0123456789abcdef".to_owned(),
            Timestamp::new("2026-12-05T10:00:00Z"),
        ))),
        holding: Holding {
            refusal: None,
            warnings: vec!["something to know".to_owned()],
        },
        nopasswd: true,
        opens: Some("A session opens your approvals with it as it starts.".to_owned()),
    });
    assert!(
        set.contains(
            "set (`/etc/cineris/anchors/1000.pub`), key 0123456789abcdef, made 2026-12-05T10:00:00Z"
        ),
        "{set}"
    );
    assert!(set.contains("checked at your next approval"), "{set}");
    assert!(
        set.contains("\nA session opens your approvals with it as it starts.\n"),
        "{set}"
    );
    assert!(set.contains("An anchor holds here."), "{set}");
    assert!(set.contains("Warning: something to know.\n"), "{set}");
    assert!(
        set.contains("`sudo` runs a command of yours with no password"),
        "{set}"
    );

    let not_used = status_lines(&AnchorStatus {
        file: file.clone(),
        read: Err("it is not an administrator's".to_owned()),
        holding: refused("you hold the `docker` group, which gives root with no password"),
        nopasswd: false,
        opens: None,
    });
    assert!(not_used.contains("Administrator's anchor: not used (`/etc/cineris/anchors/1000.pub`): it is not an administrator's\n"), "{not_used}");
    assert!(
        not_used.contains("An anchor does not hold here: you hold the `docker` group"),
        "{not_used}"
    );
    assert!(!not_used.contains("no password: if the rule"), "{not_used}");
}

/// `id -Gn`'s groups that give root, by whole name.
#[test]
fn the_groups_that_give_root_are_read_from_id() {
    assert_eq!(
        root_groups_in("runner adm  docker\tlxd systemd-journal\n"),
        ["docker", "lxd"]
    );
    assert_eq!(
        root_groups_in("disk incus-admin libvirt"),
        ["disk", "incus-admin", "libvirt"]
    );
    assert_eq!(root_groups_in("wheel microk8s"), ["microk8s"]);
    assert!(root_groups_in("dockers my-docker wheel sudo").is_empty());
    assert!(root_groups_in("").is_empty());
}

/// Set-up offers the anchor only where it holds, and on Linux only where
/// `id -Gn` names no group that gives root, or could be run at all; it
/// says why not.
#[test]
fn set_up_offers_the_anchor_only_where_it_holds() {
    assert_eq!(offer(&holds(), &Groups::NotAsked), Ok(()));
    assert_eq!(
        offer(&holds(), &Groups::Read("person wheel sudo\n".to_owned())),
        Ok(())
    );
    let docker = offer(&holds(), &Groups::Read("person docker\n".to_owned())).unwrap_err();
    assert!(docker.contains("`docker` group"), "{docker}");
    let unread = offer(&holds(), &Groups::Unread).unwrap_err();
    assert!(unread.contains("`id -Gn` could not be run"), "{unread}");
    // The place's own refusal comes first, in its words (WSL, a namespace,
    // a group held, an account that is not a standard user).
    let wsl = offer(
        &refused("WSL's interop is on"),
        &Groups::Read("person\n".to_owned()),
    );
    assert_eq!(wsl, Err("WSL's interop is on".to_owned()));
}

/// The Linux command installs the key's text with `sudo install`, root's
/// and read by all, and ends with `sudo -k`; the one that removes it too.
#[test]
fn the_linux_commands_install_as_root_and_end_with_sudo_k() {
    let text = "key = \"00ff\"\nmade_at = \"2026-12-05T10:00:00Z\"\n";
    let command = install_command(Path::new("/etc/cineris/anchors/1000.pub"), text, false).unwrap();
    assert_eq!(
        command,
        format!(
            "sudo install -D -m 0644 -o root -g root /dev/stdin \
             '/etc/cineris/anchors/1000.pub' <<'END'\n{text}END\nsudo -k\n"
        )
    );
    assert!(command.ends_with("\nsudo -k\n"));
    // A quote in the place is kept inside the quotes.
    let quoted = install_command(Path::new("/tmp/it's/1000.pub"), text, false).unwrap();
    assert!(quoted.contains(r"'/tmp/it'\''s/1000.pub'"), "{quoted}");
    assert_eq!(
        remove_command(Path::new("/etc/cineris/anchors/1000.pub"), false),
        "sudo rm -f '/etc/cineris/anchors/1000.pub'\nsudo -k\n"
    );
}

/// The Windows command makes or takes both folders, `cineris` and
/// `cineris\anchors`, each owned by the Administrators group with a list
/// of the Administrators' and the system's full control and the user's
/// read, nothing inherited, by well-known SIDs; then writes the file
/// afresh. A file not at an anchor's place has none.
#[test]
fn the_windows_command_takes_both_folders_by_well_known_sids() {
    let program_data = PathBuf::from(r"C:\ProgramData");
    let cineris = program_data.join("cineris");
    let anchors = cineris.join("anchors");
    let file = anchors.join("S-1-5-21-1-2-3-1001.pub");
    let text = "key = \"00ff\"\nmade_at = \"2026-12-05T10:00:00Z\"\n";
    let command = install_command(&file, text, true).unwrap();
    let folders = format!(
        "foreach ($folder in @('{}', '{}'))",
        cineris.display(),
        anchors.display()
    );
    assert!(command.contains(&folders), "{command}");
    assert!(command.contains("takeown.exe\" /F $folder /A"), "{command}");
    assert!(command.contains("icacls.exe\" $folder /reset"), "{command}");
    assert!(
        command.contains(
            "/inheritance:r /grant:r '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' \
             '*S-1-5-21-1-2-3-1001:(OI)(CI)RX'"
        ),
        "{command}"
    );
    assert!(command.contains("ReparsePoint"), "{command}");
    assert!(
        command.contains(&format!(
            "Remove-Item -LiteralPath '{}' -Force",
            file.display()
        )),
        "{command}"
    );
    assert!(
        command.contains(&format!(
            "Set-Content -LiteralPath '{}' -Encoding ascii -Value @'\n{}\n'@\n",
            file.display(),
            text.trim_end()
        )),
        "{command}"
    );
    assert!(
        !command.contains("Administrators"),
        "a localised name: {command}"
    );
    assert_eq!(
        install_command(&anchors.join("not-a-sid.pub"), text, true),
        None
    );
    assert_eq!(
        remove_command(&file, true),
        format!("Remove-Item -LiteralPath '{}' -Force\n", file.display())
    );
}

/// A reset where an anchor is set says it revokes nothing the old key
/// signed, and gives the command that removes the anchor and the one that
/// installs the new key's.
#[test]
fn a_reset_says_it_does_not_revoke_and_gives_both_commands() {
    let file = Path::new("/etc/cineris/anchors/1000.pub");
    let install = install_command(file, "key = \"00ff\"\n", false).unwrap();
    let said = after_reset(file, Some(&install), false);
    assert!(
        said.contains("A reset does not revoke what the old key signed"),
        "{said}"
    );
    assert!(
        said.contains("until an administrator replaces or removes it"),
        "{said}"
    );
    assert!(said.contains(&remove_command(file, false)), "{said}");
    assert!(said.contains(&install), "{said}");
    assert!(said.contains("`sudo -k`"), "{said}");
}

/// What set-up says once the command ran: nothing found, or not used and
/// why.
#[test]
fn set_up_reads_the_anchor_back_through_the_check() {
    let verifier = a_verifier();
    let at = Timestamp::new("2026-12-05T10:00:00Z");
    let none = installed(Ok(None), &verifier, &at);
    assert!(none.contains("nothing was installed"), "{none}");
    if cfg!(unix) {
        // A file of root's that is no anchor: refused, and said.
        let not = installed(Anchor::read(Path::new("/etc/passwd")), &verifier, &at);
        assert!(
            not.starts_with("The administrator's anchor is not used: "),
            "{not}"
        );
    }
}

/// A key's verifier, as the unit tests of the subcommands make one.
fn a_verifier() -> Verifier {
    crate::test_home::person_key().1.verifier()
}

/// On Linux the offer says, before it asks, that a `sudo` password typed
/// in a shell the person's programs can change is not out of their reach,
/// and where to install the anchor from instead; Windows refuses an
/// administrator's account outright.
#[test]
fn set_up_says_where_to_install_the_anchor_from_when_sudo_is_typed_here() {
    let caution = sudo_caution(false).unwrap_or_default();
    for words in [
        "only as strong as root is out of the reach",
        "your `sudo` password",
        "from another account or a root console",
    ] {
        assert!(caution.contains(words), "{words:?} not in {caution:?}");
    }
    assert_eq!(sudo_caution(true), None);
}
