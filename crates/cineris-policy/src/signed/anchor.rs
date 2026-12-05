//! The administrator's anchor: the person's public key, kept where only an
//! administrator can write it (the signed approvals step's fourth pull
//! request; `docs/steps/signed-approvals/parts/admin-anchor.md`).
//!
//! # Where it is
//!
//! One file per user ([`anchor_path`]):
//!
//! - **Linux:** `/etc/cineris/anchors/<uid>.pub`, with the effective user
//!   id read from `/proc/self/status`.
//! - **Windows:** `cineris\anchors\<SID>.pub` in the program data folder
//!   the system records (`cineris_base::program_data`), with the user's
//!   SID from the process's token.
//!
//! The file holds the public key in hexadecimal and a `made_at` line
//! saying when set-up wrote it ([`anchor_text`]):
//!
//! ```toml
//! public_key = "5e88…"   # 64 hexadecimal digits
//! made_at = "2026-12-05T10:15:02Z"
//! ```
//!
//! # Made only by the check
//!
//! [`Anchor::read`] is the only way to an [`Anchor`]: it asks
//! [`holds_here`] first, and reads nothing where the anchor does not hold
//! ([`AnchorError::DoesNotHold`]); then it reads the file through
//! [`cineris_base::admin_file::read_below`], which gives its bytes only
//! when no one but an administrator can change it, or any folder from
//! `<program data>\cineris` down on Windows, whatever the group.
//! There is no constructor from bytes, from text or from a file the check
//! did not pass, and none for tests in a build another crate can turn on:
//! this crate's own unit tests make one in their `#[cfg(test)]` module. A
//! test of this crate reads the workspace's sources and fails on any other
//! constructor of an `Anchor` or of a `Verifier`
//! (`tests::nothing_else_makes_an_anchor_or_a_verifier`).
//!
//! # Where it holds
//!
//! The check that the file is an administrator's means nothing where a
//! program of the user's becomes an administrator without the person.
//! [`holds_here`] says whether the anchor may be used where this process
//! runs, from facts each of which has a pure function of its own, tested
//! on every system:
//!
//! - **Linux in a user namespace** is refused ([`namespace_refusal`]):
//!   there a file of the namespace's root passes the owner check.
//! - **Linux run as root, or holding a capability** ([`root_refusal`]):
//!   an effective user id of 0, or a `CapEff`, `CapPrm` or `CapAmb` set
//!   that is not empty; such a harness can write the file itself.
//! - **Linux under WSL, whatever its interop** ([`wsl_refusal`]): through
//!   the Windows drives, a program of the user's can make Windows run
//!   `wsl.exe -u root` at the next log-on.
//! - **A Linux user holding, or listed in, `docker`, `lxd`,
//!   `incus-admin`, `libvirt`, `disk` or `microk8s`** ([`group_refusal`]):
//!   each gives root with no password and no scoping.
//! - **Windows: only a standard user, not elevated** ([`token_refusal`]):
//!   not an administrator, not in Hyper-V Administrators, and no privilege
//!   outside a standard user's.
//!
//! A `sudo` rule with `NOPASSWD` is a warning, not a refusal, since the
//! rule may be scoped to other commands ([`sudo_warning`]). Asking it
//! starts a process (`sudo -n true`), so the command line asks it and
//! passes the answer here; a session's open does not.

#![allow(
    clippy::disallowed_methods,
    reason = "a few small reads of /proc and /etc, and of the anchor, where a session opens or set-up runs"
)]

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use cineris_base::admin_file::{self, AdminFileError, ElevationType, WindowsToken};
use cineris_protocol::ids::Timestamp;
use serde::{Deserialize, Serialize};

use super::{PersonKey, Verifier, from_hex, to_hex};

/// The folder of the anchors, under the managed folder, on Linux.
pub const LINUX_FOLDER: &str = "/etc/cineris/anchors";

/// The anchor's file name after the user's id or SID.
const EXTENSION: &str = "pub";

/// The person's public key, read from a file only an administrator can
/// change: see the [module documentation](self). Made only by
/// [`Anchor::read`].
#[derive(Clone, PartialEq, Eq)]
pub struct Anchor {
    key: [u8; Verifier::LEN],
    made_at: Timestamp,
}

/// Why an anchor was not read.
#[derive(Debug, thiserror::Error)]
pub enum AnchorError {
    /// The anchor may not be used where Cineris runs ([`holds_here`]): no
    /// file was looked at, and the password is asked as before.
    #[error("the administrator's key is not used here: {reason}")]
    DoesNotHold {
        /// Why, a sentence: [`Holding::refusal`].
        reason: String,
    },
    /// Someone other than an administrator could change it, or what it is
    /// in: it is not used, and the password is asked as before.
    #[error(
        "the administrator's key `{path}` is not used: {why}. It must be a file only an administrator can change"
    )]
    NotAdministrators {
        /// The file.
        path: String,
        /// What the user could change, in the managed file's words.
        why: String,
    },
    /// It could not be read.
    #[error("the administrator's key `{path}` could not be read: {problem}")]
    Unreadable {
        /// The file.
        path: String,
        /// Why.
        problem: String,
    },
    /// It is not an anchor this build understands in full.
    #[error("the administrator's key `{path}` is not understood: {problem}")]
    NotUnderstood {
        /// The file.
        path: String,
        /// What is wrong with it.
        problem: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OnDisk {
    public_key: String,
    made_at: Timestamp,
}

impl Anchor {
    /// The anchor at `path`, read only where it holds ([`holds_here`],
    /// asked first, before any file is looked at) and only when the file is
    /// an administrator's ([`cineris_base::admin_file::read_below`], from
    /// the folder that holds `anchors`, `<program data>\cineris` on
    /// Windows, down). `None` when there is none. This is the only way to
    /// an `Anchor`.
    ///
    /// # Errors
    ///
    /// [`AnchorError::DoesNotHold`] where the anchor may not be used; when
    /// the file is there and the user could change it, or what it is in;
    /// when it cannot be read; when it is not an anchor.
    pub fn read(path: &Path) -> Result<Option<Self>, AnchorError> {
        read(path, &holds_here())
    }

    /// The first eight bytes of the key, in hexadecimal, as
    /// [`Verifier::fingerprint`] gives a key's.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        to_hex(&self.key[..8])
    }

    /// When set-up wrote it.
    #[must_use]
    pub fn made_at(&self) -> &Timestamp {
        &self.made_at
    }
}

impl fmt::Debug for Anchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Anchor({}, made {})",
            self.fingerprint(),
            self.made_at.as_str()
        )
    }
}

/// [`Anchor::read`] with `holding` for where it holds: the seam its tests
/// use, since no test can make [`holds_here`] refuse, or hold, on every
/// machine. Private: no other crate can reach it in any build, and it
/// takes a path, never bytes, and reads only through the administrator's
/// check. Named `read` because it is the one caller of
/// [`anchor_from_text`].
fn read(path: &Path, holding: &Holding) -> Result<Option<Anchor>, AnchorError> {
    if let Some(reason) = &holding.refusal {
        return Err(AnchorError::DoesNotHold {
            reason: reason.clone(),
        });
    }
    let shown = || path.display().to_string();
    // The folder that holds `anchors`: `<program data>\cineris` on
    // Windows, every folder from which down is asked of; on Linux the walk
    // asks of every folder from `/` whatever it is.
    let root = path.parent().and_then(Path::parent).unwrap_or(path);
    let bytes = match admin_file::read_below(root, path) {
        Ok(bytes) => bytes,
        Err(AdminFileError::Missing { .. }) => return Ok(None),
        Err(AdminFileError::NotAdministrators { why, .. }) => {
            return Err(AnchorError::NotAdministrators { path: shown(), why });
        }
        Err(AdminFileError::Unreadable { source, .. }) => {
            return Err(AnchorError::Unreadable {
                path: shown(),
                problem: source.to_string(),
            });
        }
        Err(error @ AdminFileError::TooLarge { .. }) => {
            return Err(AnchorError::NotUnderstood {
                path: shown(),
                problem: error.to_string(),
            });
        }
    };
    anchor_from_text(&bytes)
        .map(Some)
        .map_err(|problem| AnchorError::NotUnderstood {
            path: shown(),
            problem,
        })
}

/// An anchor's text, from its file's bytes: the only place an [`Anchor`]
/// is put together, and called only by [`Anchor::read`].
fn anchor_from_text(bytes: &[u8]) -> Result<Anchor, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not text".to_owned())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let disk: OnDisk = toml::from_str(text).map_err(|error| error.message().to_owned())?;
    let key = from_hex::<{ Verifier::LEN }>(&disk.public_key)
        .ok_or_else(|| "its public key is not 64 hexadecimal digits".to_owned())?;
    // Printed to the person, so a time and nothing else.
    cineris_base::UtcTime::parse(disk.made_at.as_str())
        .map_err(|_| "its `made_at` is not a time in UTC (`2026-12-05T10:15:02Z`)".to_owned())?;
    Ok(Anchor {
        key,
        made_at: disk.made_at,
    })
}

/// The text of an anchor of `key`, written at `made_at`: what set-up
/// prints for the person to install as an administrator. Text, never an
/// [`Anchor`]: one is made only by reading the installed file.
#[must_use]
pub fn anchor_text(key: &Verifier, made_at: &Timestamp) -> String {
    let disk = OnDisk {
        public_key: to_hex(&key.0),
        made_at: made_at.clone(),
    };
    // Two strings serialise, always.
    toml::to_string(&disk).unwrap_or_default()
}

// ------------------------------------------------------- its effect (C4)

impl Verifier {
    /// What a session checks with when the administrator's anchor holds:
    /// the anchor's key (C4, the owner's call; the design note
    /// `docs/steps/signed-approvals/parts/admin-anchor.md`, "Its effect").
    ///
    /// **The one exception to the review's finding 10** ("no constructor
    /// from bytes, text or a file"): beside [`PersonKey::verifier`], which
    /// only a typed password makes, this is the second way to a
    /// `Verifier`. It is safe only because an [`Anchor`] is made only by
    /// [`Anchor::read`], after the check that no one but an administrator
    /// can change its file; the test that reads the workspace's sources
    /// holds both to that. Pending the owner.
    #[must_use]
    pub fn from_anchor(anchor: &Anchor) -> Self {
        Self(anchor.key)
    }
}

impl Anchor {
    /// Whether `key`, made from the typed password, is the anchor's: a yes
    /// signed with any other key is refused, since nothing it signs would
    /// check against the anchor (after a reset, the anchor must be
    /// replaced).
    #[must_use]
    pub fn is_made_by(&self, key: &PersonKey) -> bool {
        key.verifier().0 == self.key
    }
}

/// What a session's approvals open with (C4, the owner's call).
///
/// - **With an anchor and no typed key,** the anchor's key
///   ([`Verifier::from_anchor`]): no password is asked at the open.
/// - **With a typed key,** that key alone: the person typed the password
///   because no anchor holds, or because a store did not check with the
///   anchor's key (the fallback, C5), and after a fallback every store is
///   checked with the typed key alone, never with the anchor's and the
///   typed key in turn.
/// - **With neither,** nothing: the password is to be asked.
///
/// **The anchor alone decides.** The key file takes no part: it is the
/// user's, and the model's code could rewrite its public key to match an
/// old anchor, so it is never compared with the anchor to choose between
/// them, and is not an argument here.
#[must_use]
pub fn opening_verifier(anchor: Option<&Anchor>, typed: Option<&PersonKey>) -> Option<Verifier> {
    match (typed, anchor) {
        (Some(key), _) => Some(key.verifier()),
        (None, Some(anchor)) => Some(Verifier::from_anchor(anchor)),
        (None, None) => None,
    }
}

// ------------------------------------------------------------ where it is

/// What the anchor's place is made from: the system, and who the user is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place<'a> {
    /// Linux, and the process's effective user id.
    Linux {
        /// The effective user id.
        euid: u32,
    },
    /// Windows, the program data folder the system records, and the
    /// user's SID in text.
    Windows {
        /// The program data folder (`C:\ProgramData`).
        program_data: &'a Path,
        /// The user's security identifier (`S-1-5-21-…`).
        sid: &'a str,
    },
}

/// Where the anchor of `place` is. `None` for a SID that is not `S`, digits
/// and hyphens, which is never a name to put in a path.
#[must_use]
pub fn anchor_path_at(place: Place<'_>) -> Option<PathBuf> {
    match place {
        Place::Linux { euid } => Some(Path::new(LINUX_FOLDER).join(format!("{euid}.{EXTENSION}"))),
        Place::Windows { program_data, sid } => {
            let plain = sid.starts_with("S-")
                && sid
                    .bytes()
                    .all(|byte| byte == b'S' || byte == b'-' || byte.is_ascii_digit());
            plain.then(|| {
                program_data
                    .join("cineris")
                    .join("anchors")
                    .join(format!("{sid}.{EXTENSION}"))
            })
        }
    }
}

/// The effective user id in the text of `/proc/self/status`: the second
/// number of its `Uid:` line.
#[must_use]
pub fn effective_uid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|ids| ids.split_whitespace().nth(1))
        .and_then(|euid| euid.parse().ok())
}

/// Where this user's anchor is. It blocks for a read of
/// `/proc/self/status`, or on Windows of the registry and the token.
///
/// # Errors
///
/// When the user or the folder cannot be read.
pub fn anchor_path() -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        let program_data = cineris_base::program_data::folder()?;
        let sid = cineris_base::private::current_user_sid()?;
        anchor_path_at(Place::Windows {
            program_data: &program_data,
            sid,
        })
        .ok_or_else(|| io::Error::other("the user's identifier is not in the expected form"))
    }
    #[cfg(not(windows))]
    {
        let status = std::fs::read_to_string("/proc/self/status")?;
        let euid = effective_uid(&status)
            .ok_or_else(|| io::Error::other("`/proc/self/status` names no effective user"))?;
        anchor_path_at(Place::Linux { euid })
            .ok_or_else(|| io::Error::other("no place for the anchor"))
    }
}

// --------------------------------------------------------- where it holds

/// Whether the anchor may be used where this process runs: what
/// [`holds_here`] and [`holding`] give.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Holding {
    /// Why it may not, a sentence; `None` when it may.
    pub refusal: Option<String>,
    /// What the person should know where it may: the command line adds
    /// [`sudo_warning`]'s here.
    pub warnings: Vec<String>,
}

impl Holding {
    /// Whether the anchor may be used.
    #[must_use]
    pub fn holds(&self) -> bool {
        self.refusal.is_none()
    }
}

/// The facts [`holding`] judges, read by [`PlaceFacts::read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceFacts {
    /// Linux's.
    Linux(LinuxFacts),
    /// Windows's: the process's token, or why it could not be read.
    Windows(Result<WindowsToken, String>),
}

/// What Linux says about where the process runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxFacts {
    /// `/proc/self/uid_map`, or `None` when it cannot be read.
    pub uid_map: Option<String>,
    /// `/proc/self/status`, or `None` when it cannot be read: the
    /// effective user id and the capability sets ([`root_refusal`]).
    pub status: Option<String>,
    /// Whether it is WSL.
    pub wsl: WslFacts,
    /// The user's groups.
    pub groups: GroupFacts,
}

/// What tells WSL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WslFacts {
    /// `/proc/sys/kernel/osrelease`, or `None` when it cannot be read.
    pub osrelease: Option<String>,
    /// Whether `WSL_DISTRO_NAME` is set.
    pub distro_name_set: bool,
    /// Whether `WSL_INTEROP` is set.
    pub interop_set: bool,
}

/// What tells which groups the user has: those the process holds, and
/// those the system's files list the user in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupFacts {
    /// The group ids the process holds: the `Gid:` line of
    /// `/proc/self/status` and its `Groups:` line ([`held_groups`]);
    /// `None` when they cannot be read.
    pub held: Option<Vec<u32>>,
    /// The user's name and primary group in `/etc/passwd`, by the
    /// effective user id; `None` when they cannot be read.
    pub user: Option<(String, u32)>,
    /// `/etc/group`, or `None` when it cannot be read.
    pub group_file: Option<String>,
}

/// The groups that give root with no password and no scoping: a member of
/// any of them is refused the anchor.
pub const ROOT_GROUPS: [&str; 6] = [
    "docker",
    "lxd",
    "incus-admin",
    "libvirt",
    "disk",
    "microk8s",
];

/// Why a user namespace refuses the anchor: `uid_map` (`None` when it
/// cannot be read) is not the initial map, one line of the numbers 0, 0 and
/// 4294967295, read as numbers, since the file pads its fields.
#[must_use]
pub fn namespace_refusal(uid_map: Option<&str>) -> Option<String> {
    let Some(map) = uid_map else {
        return Some(
            "`/proc/self/uid_map` could not be read, so a user namespace cannot be ruled out"
                .to_owned(),
        );
    };
    let lines: Vec<&str> = map.lines().filter(|line| !line.trim().is_empty()).collect();
    let initial = match lines.as_slice() {
        [line] => {
            let numbers: Vec<Option<u64>> = line
                .split_whitespace()
                .map(|number| number.parse().ok())
                .collect();
            numbers == [Some(0), Some(0), Some(4_294_967_295)]
        }
        _ => false,
    };
    (!initial).then(|| {
        "Cineris runs in a user namespace, where a file of the namespace's root passes as an \
         administrator's"
            .to_owned()
    })
}

/// Why root or a capability refuses the anchor, from the text of
/// `/proc/self/status` (`None` when it cannot be read): an effective user
/// id of 0 (or a real, saved or file system one, to which the effective
/// one can return), or a `CapEff`, `CapPrm` or `CapAmb` set that is not
/// empty. A
/// harness that is root, or holds a capability, can write the anchor's file
/// itself, or past its owner and mode. What cannot be read refuses.
#[must_use]
pub fn root_refusal(status: Option<&str>) -> Option<String> {
    let unread = |what: &str| {
        Some(format!(
            "{what} could not be read from `/proc/self/status`, so root cannot be ruled out"
        ))
    };
    let Some(status) = status else {
        return unread("the process's user and capabilities");
    };
    // Every id of the `Uid:` line: the real, effective, saved and file
    // system user. A process may set its effective user back to its real
    // or saved one with no capability, so root in any of them is root.
    let ids: Vec<Option<u32>> = status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .map(|ids| ids.split_whitespace().map(|id| id.parse().ok()).collect())
        .unwrap_or_default();
    if ids.len() != 4 || ids.contains(&None) {
        return unread("the process's user");
    }
    if ids.contains(&Some(0)) {
        return Some(
            "a harness run as root can write the administrator's key itself: run Cineris as \
             your own user"
                .to_owned(),
        );
    }
    for set in ["CapEff", "CapPrm", "CapAmb"] {
        let value = status
            .lines()
            .find_map(|line| line.strip_prefix(set)?.strip_prefix(':'))
            .and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok());
        match value {
            None => return unread(&format!("`{set}`")),
            Some(0) => {}
            Some(_) => {
                return Some(format!(
                    "a harness holding capabilities (`{set}` is not empty) can write past the \
                     administrator's key's owner: run Cineris without them"
                ));
            }
        }
    }
    None
}

/// Why WSL refuses the anchor: it is WSL, told by `osrelease` naming
/// Microsoft, or by `WSL_DISTRO_NAME` or `WSL_INTEROP` being set. Not on
/// WSL: `None`. Whether Windows interop is on does not matter: through the
/// Windows drives, code here can arrange for Windows to run
/// `wsl.exe -u root` at the next log-on.
#[must_use]
pub fn wsl_refusal(facts: &WslFacts) -> Option<String> {
    let on_wsl = facts.distro_name_set
        || facts.interop_set
        || facts
            .osrelease
            .as_deref()
            .is_some_and(|release| release.to_ascii_lowercase().contains("microsoft"));
    on_wsl.then(|| {
        "Cineris runs under WSL: through the Windows drives, a program of yours here can make \
         Windows run `wsl.exe -u root` at your next log-on, so an administrator's file in this \
         Linux is not out of its reach"
            .to_owned()
    })
}

/// The group ids the process holds, in the text of `/proc/self/status`:
/// the four of its `Gid:` line and those of its `Groups:` line. `None`
/// without a `Gid:` line.
#[must_use]
pub fn held_groups(status: &str) -> Option<Vec<u32>> {
    let numbers = |prefix: &str| -> Option<Vec<u32>> {
        status
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .map(|ids| {
                ids.split_whitespace()
                    .filter_map(|id| id.parse().ok())
                    .collect()
            })
    };
    let mut held = numbers("Gid:")?;
    held.extend(numbers("Groups:").unwrap_or_default());
    Some(held)
}

/// The name and primary group of user `uid` in the text of `/etc/passwd`.
#[must_use]
pub fn passwd_user(passwd: &str, uid: u32) -> Option<(String, u32)> {
    passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        let (name, id, group) = (fields.first()?, fields.get(2)?, fields.get(3)?);
        (id.parse::<u32>().ok()? == uid).then_some(((*name).to_owned(), group.parse().ok()?))
    })
}

/// Why the user's groups refuse the anchor: the process holds one of
/// [`ROOT_GROUPS`], or `/etc/group` lists the user in one, as a member or
/// by its primary group. What cannot be read refuses.
#[must_use]
pub fn group_refusal(facts: &GroupFacts) -> Option<String> {
    let (Some(held), Some((user, primary)), Some(group_file)) =
        (&facts.held, &facts.user, &facts.group_file)
    else {
        return Some(
            "your groups could not be read, so a group that gives root cannot be ruled out"
                .to_owned(),
        );
    };
    for line in group_file.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        let [name, _, gid, members] = fields.as_slice() else {
            continue;
        };
        if !ROOT_GROUPS.contains(name) {
            continue;
        }
        let Ok(gid) = gid.parse::<u32>() else {
            continue;
        };
        let how = if held.contains(&gid) {
            "you hold"
        } else if gid == *primary || members.split(',').any(|member| member.trim() == user) {
            "you are listed in"
        } else {
            continue;
        };
        return Some(format!(
            "{how} the `{name}` group, which gives root with no password"
        ));
    }
    None
}

/// Why a Windows token refuses the anchor: anything but a standard user,
/// not elevated. Its elevation type must be `TokenElevationTypeDefault` and
/// `TokenIsElevated` false; it must hold the Administrators group neither
/// enabled nor for deny only, and the Hyper-V Administrators group neither;
/// and every privilege it holds, enabled or not, must be one of a standard
/// user's ([`admin_file::STANDARD_USER_PRIVILEGES`]). A token that could
/// not be read refuses.
#[must_use]
pub fn token_refusal(token: Result<&WindowsToken, &str>) -> Option<String> {
    let token = match token {
        Ok(token) => token,
        Err(why) => return Some(format!("the account's standing could not be read: {why}")),
    };
    let standard = token.elevation_type == ElevationType::Default
        && !token.elevated
        && !token.administrators_enabled
        && !token.administrators_deny_only;
    if !standard {
        return Some(
            "the account is an administrator's, or runs elevated: the anchor holds only for a \
             standard user"
                .to_owned(),
        );
    }
    if token.hyper_v_administrators {
        return Some(
            "the account is in Hyper-V Administrators, which can give a virtual machine of \
             yours the system's disk to write: the anchor holds only for a standard user"
                .to_owned(),
        );
    }
    token
        .privileges
        .iter()
        .find(|privilege| !admin_file::STANDARD_USER_PRIVILEGES.contains(&privilege.as_str()))
        .map(|privilege| {
            format!(
                "the account holds `{privilege}`, which a standard user does not: the anchor \
                 holds only for a standard user"
            )
        })
}

/// Whether the anchor may be used where `facts` say the process runs.
#[must_use]
pub fn holding(facts: &PlaceFacts) -> Holding {
    let refusal = match facts {
        PlaceFacts::Linux(linux) => namespace_refusal(linux.uid_map.as_deref())
            .or_else(|| root_refusal(linux.status.as_deref()))
            .or_else(|| wsl_refusal(&linux.wsl))
            .or_else(|| group_refusal(&linux.groups)),
        PlaceFacts::Windows(token) => token_refusal(token.as_ref().map_err(String::as_str)),
    };
    Holding {
        refusal,
        warnings: Vec::new(),
    }
}

/// Whether the anchor may be used where this process runs: [`holding`] of
/// [`PlaceFacts::read`]. It blocks for a few small reads, and starts no
/// process.
#[must_use]
pub fn holds_here() -> Holding {
    holding(&PlaceFacts::read())
}

/// The warning for a `sudo` rule with `NOPASSWD`: `nopasswd` is whether
/// `sudo -n true` succeeded, which the command line asks.
#[must_use]
pub fn sudo_warning(nopasswd: bool) -> Option<String> {
    nopasswd.then(|| {
        "`sudo` runs a command of yours with no password: if the rule is not scoped, any \
         program of yours can replace the administrator's key"
            .to_owned()
    })
}

impl PlaceFacts {
    /// The facts where this process runs.
    #[must_use]
    pub fn read() -> Self {
        #[cfg(windows)]
        {
            Self::Windows(admin_file::windows_token().map_err(|error| error.to_string()))
        }
        #[cfg(not(windows))]
        {
            Self::Linux(LinuxFacts::read())
        }
    }
}

impl LinuxFacts {
    /// The facts where this process runs on Linux.
    #[must_use]
    pub fn read() -> Self {
        let read = |path: &str| std::fs::read_to_string(path);
        let status = read("/proc/self/status").ok();
        let euid = status.as_deref().and_then(effective_uid);
        let user = euid.and_then(|euid| {
            read("/etc/passwd")
                .ok()
                .and_then(|passwd| passwd_user(&passwd, euid))
        });
        Self {
            uid_map: read("/proc/self/uid_map").ok(),
            wsl: WslFacts {
                osrelease: read("/proc/sys/kernel/osrelease").ok(),
                distro_name_set: std::env::var_os("WSL_DISTRO_NAME").is_some(),
                interop_set: std::env::var_os("WSL_INTEROP").is_some(),
            },
            groups: GroupFacts {
                held: status.as_deref().and_then(held_groups),
                user,
                group_file: read("/etc/group").ok(),
            },
            status,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signed::{Cost, KeyFile, Salt, Statement, Unit};
    use crate::store_lock::tests::Scratch;

    fn at() -> Timestamp {
        Timestamp::new("2026-12-05T10:00:00Z")
    }

    fn key(password: &[u8], salt: u8) -> PersonKey {
        let cost = Cost::new(64, 1, 1).unwrap();
        KeyFile::make(password, Salt::from_bytes([salt; Salt::LEN]), cost, at())
            .unwrap()
            .1
    }

    // ------------------------------------------------------------ the file

    #[test]
    fn an_anchors_text_is_read_back_strictly() {
        let person = key(b"correct horse battery", 1);
        let text = anchor_text(&person.verifier(), &at());
        let anchor = anchor_from_text(text.as_bytes()).unwrap();
        assert_eq!(anchor.fingerprint(), person.verifier().fingerprint());
        assert_eq!(anchor.made_at(), &at());
        assert!(format!("{anchor:?}").contains(&person.verifier().fingerprint()));
        // With a byte-order mark, as an editor on Windows writes it.
        assert!(anchor_from_text(format!("\u{feff}{text}").as_bytes()).is_ok());

        for malformed in [
            text.replace("public_key = \"", "public_key = \"0"),
            text.replace("public_key", "key"),
            format!("{text}extra = 1\n"),
            text.replace("2026-12-05T10:00:00Z", "now\\ntype your password"),
            text.lines().next().unwrap().to_owned(),
            to_hex(&person.verifier().0),
            String::new(),
        ] {
            assert!(
                anchor_from_text(malformed.as_bytes()).is_err(),
                "{malformed}"
            );
        }
        assert!(anchor_from_text(&[0xff, 0xfe, 0x00]).is_err());
    }

    /// Where the anchor holds, for the tests of the file: [`holding`]'s
    /// answer where every fact allows it.
    fn holds() -> Holding {
        Holding::default()
    }

    /// A file of the user's at the anchor's place fails the check and is
    /// not used, whatever it holds; nothing there is no anchor on Linux,
    /// and on Windows is refused by the folder of the user's above it.
    #[test]
    fn an_anchor_the_user_could_change_is_refused() {
        let scratch = Scratch::new();
        std::fs::create_dir_all(&scratch.0).unwrap();
        let file = scratch.0.join("1000.pub");
        #[cfg(unix)]
        assert!(matches!(read(&file, &holds()), Ok(None)));
        #[cfg(windows)]
        assert!(matches!(
            read(&file, &holds()),
            Err(AnchorError::NotAdministrators { .. })
        ));
        let person = key(b"correct horse battery", 1);
        std::fs::write(&file, anchor_text(&person.verifier(), &at())).unwrap();
        let owned_by_root = {
            #[cfg(unix)]
            {
                std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&file).unwrap()) == 0
            }
            #[cfg(not(unix))]
            {
                false
            }
        };
        // Run as root, every file the test makes is root's, under the
        // sticky temporary folder: only a user's file is asked to fail.
        if !owned_by_root {
            match read(&file, &holds()) {
                Err(AnchorError::NotAdministrators { path, why }) => {
                    assert_eq!(path, file.display().to_string());
                    assert!(!why.is_empty());
                }
                other => panic!("the user's anchor was not refused: {other:?}"),
            }
        }
    }

    /// A file that passes the check and is no anchor (every Linux system
    /// has `/etc/passwd`, root's in root's folders) is read and refused as
    /// not understood.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_of_an_administrators_that_is_no_anchor_is_not_understood() {
        assert!(matches!(
            read(Path::new("/etc/passwd"), &holds()),
            Err(AnchorError::NotUnderstood { .. })
        ));
    }

    /// Where the anchor does not hold, nothing is read: a file that is not
    /// there, a file of the user's and a file of root's that is no anchor
    /// are each refused as not holding, with the reason, before the check
    /// would have said anything else of them.
    #[test]
    fn where_the_anchor_does_not_hold_nothing_is_read() {
        let scratch = Scratch::new();
        std::fs::create_dir_all(&scratch.0).unwrap();
        let mine = scratch.0.join("1000.pub");
        std::fs::write(&mine, "not an anchor").unwrap();
        let refusing = Holding {
            refusal: Some("Cineris runs in a test that refuses".to_owned()),
            warnings: Vec::new(),
        };
        for path in [
            scratch.0.join("missing.pub"),
            mine,
            PathBuf::from("/etc/passwd"),
        ] {
            match read(&path, &refusing) {
                Err(AnchorError::DoesNotHold { reason }) => {
                    assert_eq!(reason, "Cineris runs in a test that refuses");
                }
                other => panic!("{}: read where it does not hold: {other:?}", path.display()),
            }
        }
        let said = AnchorError::DoesNotHold {
            reason: "why".to_owned(),
        }
        .to_string();
        assert_eq!(said, "the administrator's key is not used here: why");
    }

    /// `Anchor::read` asks where it runs before it reads: where the place
    /// refuses (under WSL, as root, in `docker`, as an administrator on
    /// Windows, which are the machines the tests run on), it refuses with
    /// the same reason; where it holds, a file that is not there is no
    /// anchor.
    #[test]
    fn reading_the_anchor_asks_where_it_runs() {
        let missing = Path::new(LINUX_FOLDER)
            .join("cineris-test-missing")
            .join("x.pub");
        match (Anchor::read(&missing), holds_here().refusal) {
            (Err(AnchorError::DoesNotHold { reason }), Some(refusal)) => {
                assert_eq!(reason, refusal);
            }
            (Ok(None), None) => {}
            other => panic!("read and where it holds disagree: {other:?}"),
        }
    }

    // ------------------------------------------------------------- the place

    #[test]
    fn the_anchors_place_is_the_users_own_under_the_managed_folder() {
        assert_eq!(
            anchor_path_at(Place::Linux { euid: 1000 }),
            Some(PathBuf::from("/etc/cineris/anchors/1000.pub"))
        );
        let program_data = Path::new(r"C:\ProgramData");
        assert_eq!(
            anchor_path_at(Place::Windows {
                program_data,
                sid: "S-1-5-21-1-2-3-1001"
            }),
            Some(
                program_data
                    .join("cineris")
                    .join("anchors")
                    .join("S-1-5-21-1-2-3-1001.pub")
            )
        );
        for sid in ["", "1-5-21", r"S-1-5\..\x", "S-1-5-21-1/../2", "S-1 5"] {
            assert_eq!(
                anchor_path_at(Place::Windows { program_data, sid }),
                None,
                "{sid:?}"
            );
        }
        let status = "Name:\tcineris\nUid:\t1000\t1001\t1000\t1000\nGid:\t100\t100\t100\t100\n";
        assert_eq!(effective_uid(status), Some(1001));
        assert_eq!(effective_uid("Name:\tx\n"), None);
        assert_eq!(effective_uid("Uid:\t1000\n"), None);
    }

    // --------------------------------------------------------- the namespace

    #[test]
    fn only_the_initial_user_map_holds() {
        assert_eq!(
            namespace_refusal(Some("         0          0 4294967295\n")),
            None
        );
        assert_eq!(namespace_refusal(Some("0 0 4294967295")), None);
        for other in [
            "         0       1000          1\n",
            "         0     100000      65536\n",
            "         0          0 4294967295\n      1000 1000 1\n",
            "0 0 4294967294\n",
            "0 0 4294967295 0\n",
            "00 0 4294967295x\n",
            "",
        ] {
            assert!(
                namespace_refusal(Some(other))
                    .unwrap()
                    .contains("user namespace"),
                "{other:?}"
            );
        }
        // Numbers as numbers: padding and leading zeros are the same map.
        assert_eq!(namespace_refusal(Some("000 0000 4294967295\n")), None);
        assert!(
            namespace_refusal(None)
                .unwrap()
                .contains("could not be read")
        );
    }

    // ------------------------------------------------------------------- WSL

    fn wsl(osrelease: &str, distro: bool, interop: bool) -> WslFacts {
        WslFacts {
            osrelease: Some(osrelease.to_owned()),
            distro_name_set: distro,
            interop_set: interop,
        }
    }

    const PLAIN: &str = "6.8.0-45-generic\n";
    const WSL: &str = "6.6.87.2-microsoft-standard-WSL2\n";

    /// WSL is told by its release or either variable, and each refuses
    /// whatever Windows interop's state: with interop off, with
    /// `WSL_INTEROP` set and nothing registered in `binfmt_misc`, nothing
    /// about interop is asked. The reason says why in the person's terms.
    #[test]
    fn wsl_is_refused_whatever_its_interop_by_its_release_or_either_variable() {
        assert_eq!(wsl_refusal(&wsl(PLAIN, false, false)), None);
        for (case, facts) in [
            ("release", wsl(WSL, false, false)),
            ("old release", wsl("4.4.0-19041-Microsoft\n", false, false)),
            ("WSL_DISTRO_NAME", wsl(PLAIN, true, false)),
            ("WSL_INTEROP", wsl(PLAIN, false, true)),
            ("all", wsl(WSL, true, true)),
        ] {
            let said = wsl_refusal(&facts).unwrap_or_else(|| panic!("{case}: held"));
            assert!(said.contains("under WSL"), "{case}: {said}");
            assert!(said.contains("Windows drives"), "{case}: {said}");
            assert!(
                said.contains("`wsl.exe -u root` at your next log-on"),
                "{case}: {said}"
            );
        }
        let mut unread = wsl(PLAIN, false, false);
        unread.osrelease = None;
        assert_eq!(wsl_refusal(&unread), None);
    }

    // ------------------------------------------------- root and capabilities

    const STATUS: &str = "Name:\tcineris\nUid:\t1000\t1000\t1000\t1000\n\
                          Gid:\t1000\t1000\t1000\t1000\nCapInh:\t0000000000000000\n\
                          CapPrm:\t0000000000000000\nCapEff:\t0000000000000000\n\
                          CapBnd:\t000001ffffffffff\nCapAmb:\t0000000000000000\n";

    /// Root, or any of the three capability sets not empty, refuses; the
    /// inherited and bounding sets do not (every process has a bounding
    /// set); what cannot be read refuses.
    #[test]
    fn root_or_a_capability_refuses_the_anchor() {
        assert_eq!(root_refusal(Some(STATUS)), None);
        // Root as the effective user; and as the real or saved one, to
        // which the effective one can go back.
        for uids in [
            "Uid:\t1000\t0\t1000\t1000",
            "Uid:\t0\t0\t0\t0",
            "Uid:\t0\t1000\t1000\t1000",
            "Uid:\t1000\t1000\t0\t1000",
        ] {
            let root = STATUS.replace("Uid:\t1000\t1000\t1000\t1000", uids);
            assert!(
                root_refusal(Some(&root))
                    .unwrap()
                    .contains("a harness run as root"),
                "{uids}"
            );
        }
        for unread in ["Uid:\t1000\t1000", "Uid:\t1000\tx\t1000\t1000"] {
            let status = STATUS.replace("Uid:\t1000\t1000\t1000\t1000", unread);
            assert!(
                root_refusal(Some(&status))
                    .unwrap()
                    .contains("could not be read"),
                "{unread}"
            );
        }
        for set in ["CapEff", "CapPrm", "CapAmb"] {
            let held = STATUS.replace(
                &format!("{set}:\t0000000000000000"),
                &format!("{set}:\t0000000000200000"),
            );
            let said = root_refusal(Some(&held)).unwrap();
            assert!(
                said.contains("a harness holding capabilities"),
                "{set}: {said}"
            );
            assert!(said.contains(set), "{set}: {said}");
            // Unreadable: the line gone, or not a number.
            let gone = STATUS.replace(&format!("{set}:\t0000000000000000\n"), "");
            assert!(
                root_refusal(Some(&gone))
                    .unwrap()
                    .contains("could not be read"),
                "{set}"
            );
            let garbled = STATUS.replace(
                &format!("{set}:\t0000000000000000"),
                &format!("{set}:\tnone"),
            );
            assert!(
                root_refusal(Some(&garbled))
                    .unwrap()
                    .contains("could not be read"),
                "{set}"
            );
        }
        let inherited = STATUS.replace("CapInh:\t0000000000000000", "CapInh:\t00000000ffffffff");
        assert_eq!(root_refusal(Some(&inherited)), None);
        assert!(root_refusal(None).unwrap().contains("could not be read"));
        assert!(
            root_refusal(Some("Name:\tcineris\n"))
                .unwrap()
                .contains("could not be read")
        );
    }

    // ---------------------------------------------------------------- groups

    const GROUPS: &str = "root:x:0:\nwheel:x:10:ann\ndisk:x:6:\nlxd:x:118:\n\
                          libvirt:x:119:\nincus-admin:x:120:\ndocker:x:999:\nann:x:1000:\n\
                          microk8s:x:997:\n";

    fn groups(held: &[u32], members: &str) -> GroupFacts {
        GroupFacts {
            held: Some(held.to_vec()),
            user: Some(("ann".to_owned(), 1000)),
            group_file: Some(members.to_owned()),
        }
    }

    #[test]
    fn a_group_that_gives_root_refuses_held_or_listed() {
        assert_eq!(
            group_refusal(&groups(&[1000, 1000, 1000, 1000, 10], GROUPS)),
            None
        );
        for (name, gid) in [
            ("docker", 999),
            ("lxd", 118),
            ("incus-admin", 120),
            ("libvirt", 119),
            ("disk", 6),
            ("microk8s", 997),
        ] {
            // Held, as the process's groups.
            let said = group_refusal(&groups(&[1000, gid], GROUPS)).unwrap();
            assert!(
                said.contains(&format!("you hold the `{name}` group")),
                "{said}"
            );
            // Listed, and not held: a new login would hold it.
            let listed = GROUPS.replace(
                &format!("{name}:x:{gid}:"),
                &format!("{name}:x:{gid}:bob,ann"),
            );
            let said = group_refusal(&groups(&[1000], &listed)).unwrap();
            assert!(
                said.contains(&format!("you are listed in the `{name}` group")),
                "{said}"
            );
            // Listed as the primary group.
            let mut primary = groups(&[1000], GROUPS);
            primary.user = Some(("ann".to_owned(), gid));
            assert!(group_refusal(&primary).unwrap().contains(name));
        }
        // Another user listed is not this one; a name that only starts
        // the same is not the group.
        let others =
            GROUPS.replace("docker:x:999:", "docker:x:999:annie,bob") + "dockerish:x:2000:ann\n";
        assert_eq!(group_refusal(&groups(&[1000, 2000], &others)), None);
        // What cannot be read refuses.
        for unread in [
            GroupFacts {
                held: None,
                ..groups(&[], GROUPS)
            },
            GroupFacts {
                user: None,
                ..groups(&[], GROUPS)
            },
            GroupFacts {
                group_file: None,
                ..groups(&[], GROUPS)
            },
        ] {
            assert!(
                group_refusal(&unread)
                    .unwrap()
                    .contains("could not be read")
            );
        }
    }

    #[test]
    fn the_held_groups_and_the_user_are_read_from_their_files() {
        let status = "Uid:\t1000\t1000\t1000\t1000\nGid:\t1000\t1000\t1000\t1000\n\
                      Groups:\t4 24 999 \n";
        assert_eq!(
            held_groups(status),
            Some(vec![1000, 1000, 1000, 1000, 4, 24, 999])
        );
        assert_eq!(
            held_groups("Gid:\t5\t5\t5\t5\nGroups:\t\n"),
            Some(vec![5, 5, 5, 5])
        );
        assert_eq!(held_groups("Groups:\t999\n"), None);
        let passwd = "root:x:0:0:root:/root:/bin/sh\nann:x:1000:1000::/nonexistent:/bin/sh\n";
        assert_eq!(passwd_user(passwd, 1000), Some(("ann".to_owned(), 1000)));
        assert_eq!(passwd_user(passwd, 0), Some(("root".to_owned(), 0)));
        assert_eq!(passwd_user(passwd, 1001), None);
    }

    // --------------------------------------------------------------- Windows

    fn token(kind: ElevationType, elevated: bool, enabled: bool, deny_only: bool) -> WindowsToken {
        WindowsToken {
            elevation_type: kind,
            elevated,
            administrators_enabled: enabled,
            administrators_deny_only: deny_only,
            hyper_v_administrators: false,
            privileges: STANDARD_USER
                .iter()
                .map(|&privilege| privilege.to_owned())
                .collect(),
        }
    }

    /// A standard user's privileges, as `whoami /priv` lists them: each of
    /// the allowed ones.
    const STANDARD_USER: [&str; 5] = [
        "SeShutdownPrivilege",
        "SeChangeNotifyPrivilege",
        "SeUndockPrivilege",
        "SeIncreaseWorkingSetPrivilege",
        "SeTimeZonePrivilege",
    ];

    #[test]
    fn on_windows_only_a_standard_user_not_elevated_holds() {
        let standard = token(ElevationType::Default, false, false, false);
        assert_eq!(token_refusal(Ok(&standard)), None);
        for (case, refused) in [
            // A filtered administrator: UAC on, unelevated.
            (
                "filtered",
                token(ElevationType::Limited, false, false, true),
            ),
            // An administrator with UAC off: a full token with no linked
            // one, the group enabled, and not reported as elevated.
            ("uac off", token(ElevationType::Default, false, true, false)),
            // An elevated harness.
            ("elevated", token(ElevationType::Full, true, true, false)),
            // The group for deny only on a token of the default type.
            (
                "deny-only",
                token(ElevationType::Default, false, false, true),
            ),
            (
                "elevated flag",
                token(ElevationType::Default, true, false, false),
            ),
            (
                "unknown type",
                token(ElevationType::Other(7), false, false, false),
            ),
        ] {
            assert!(
                token_refusal(Ok(&refused))
                    .unwrap()
                    .contains("standard user"),
                "{case}"
            );
        }
        // Fewer than a standard user's holds too.
        let mut fewer = standard.clone();
        fewer.privileges.truncate(1);
        assert_eq!(token_refusal(Ok(&fewer)), None);
        // Any privilege outside a standard user's, alone or beside theirs.
        for privilege in [
            "SeBackupPrivilege",
            "SeRestorePrivilege",
            "SeTakeOwnershipPrivilege",
            "SeDebugPrivilege",
            "SeImpersonatePrivilege",
            "SeCreateSymbolicLinkPrivilege",
            "SeLoadDriverPrivilege",
            "SeManageVolumePrivilege",
            "SeSecurityPrivilege",
            "SeIncreaseBasePriorityPrivilege",
            "SeChangeNotifyPrivilegeX",
            "",
        ] {
            let mut beside = standard.clone();
            beside.privileges.push(privilege.to_owned());
            let mut alone = standard.clone();
            alone.privileges = vec![privilege.to_owned()];
            for held in [beside, alone] {
                let said = token_refusal(Ok(&held)).unwrap_or_else(|| panic!("{privilege}"));
                assert!(said.contains(&format!("`{privilege}`")), "{said}");
            }
        }
        // Hyper-V Administrators, enabled or for deny only: the token says
        // either as held.
        let mut hyper_v = standard.clone();
        hyper_v.hyper_v_administrators = true;
        assert!(
            token_refusal(Ok(&hyper_v))
                .unwrap()
                .contains("Hyper-V Administrators")
        );
        assert!(
            token_refusal(Err("denied"))
                .unwrap()
                .contains("could not be read")
        );
    }

    #[test]
    fn the_place_holds_only_when_every_fact_allows_it() {
        let linux = LinuxFacts {
            uid_map: Some("0 0 4294967295\n".to_owned()),
            status: Some(STATUS.to_owned()),
            wsl: wsl(PLAIN, false, false),
            groups: groups(&[1000], GROUPS),
        };
        let held = holding(&PlaceFacts::Linux(linux.clone()));
        assert!(held.holds(), "{held:?}");
        let mut namespaced = linux.clone();
        namespaced.uid_map = Some("0 1000 1\n".to_owned());
        assert!(!holding(&PlaceFacts::Linux(namespaced)).holds());
        let mut root = linux.clone();
        root.status = Some(STATUS.replace("Uid:\t1000\t1000", "Uid:\t1000\t0"));
        assert!(!holding(&PlaceFacts::Linux(root)).holds());
        let mut capable = linux.clone();
        capable.status =
            Some(STATUS.replace("CapEff:\t0000000000000000", "CapEff:\t0000000000000001"));
        assert!(!holding(&PlaceFacts::Linux(capable)).holds());
        let mut unread = linux.clone();
        unread.status = None;
        assert!(!holding(&PlaceFacts::Linux(unread)).holds());
        // WSL with nothing of interop's in sight: `WSL_INTEROP` set alone.
        let mut on_wsl = linux.clone();
        on_wsl.wsl = wsl(PLAIN, false, true);
        assert!(!holding(&PlaceFacts::Linux(on_wsl)).holds());
        let mut microk8s = linux.clone();
        microk8s.groups = groups(&[1000, 997], GROUPS);
        assert!(!holding(&PlaceFacts::Linux(microk8s)).holds());
        let mut docker = linux;
        docker.groups = groups(&[1000, 999], GROUPS);
        assert!(!holding(&PlaceFacts::Linux(docker)).holds());

        let standard = token(ElevationType::Default, false, false, false);
        assert!(holding(&PlaceFacts::Windows(Ok(standard))).holds());
        assert!(!holding(&PlaceFacts::Windows(Err("denied".to_owned()))).holds());

        assert_eq!(sudo_warning(false), None);
        assert!(sudo_warning(true).unwrap().contains("no password"));
    }

    /// The real readers run, and give facts the pure functions take; what
    /// they decide depends on the machine, so only that they ran is
    /// asked.
    #[test]
    fn the_facts_where_this_runs_are_read() {
        let facts = PlaceFacts::read();
        let _ = holding(&facts);
        #[cfg(target_os = "linux")]
        {
            let PlaceFacts::Linux(linux) = facts else {
                panic!("Linux's facts on Linux");
            };
            assert!(linux.uid_map.is_some());
            assert!(linux.status.is_some());
            assert!(linux.groups.held.is_some());
            assert!(anchor_path().unwrap().starts_with(LINUX_FOLDER));
        }
        #[cfg(windows)]
        {
            assert!(matches!(facts, PlaceFacts::Windows(Ok(_))), "{facts:?}");
            assert!(anchor_path().unwrap().to_string_lossy().ends_with(".pub"));
        }
    }

    // ------------------------------------------------------------ the effect

    fn statement(what: &str) -> Statement {
        Statement::build(Unit::UserConfig).text(what).finish()
    }

    /// The anchor of a key made as this crate's tests make one: read from
    /// its text, since no test can install a file of root's.
    fn anchor_of(key: &PersonKey) -> Anchor {
        anchor_from_text(anchor_text(&key.verifier(), &at()).as_bytes()).unwrap()
    }

    /// Stores signed with the anchor's key verify with the verifier the
    /// anchor makes, with no password; another key's signatures do not;
    /// and only a key the password makes that is the anchor's is the
    /// anchor's.
    #[test]
    fn what_the_anchors_key_signed_verifies_with_the_anchor_alone() {
        let person = key(b"correct horse battery", 1);
        let anchor = anchor_of(&person);
        let verifier = Verifier::from_anchor(&anchor);
        assert_eq!(verifier, person.verifier());
        let signed = statement("approved");
        assert!(verifier.verify(&signed, &person.sign(&signed)));
        assert!(!verifier.verify(&statement("other"), &person.sign(&signed)));

        let other = key(b"another password here", 1);
        assert!(!verifier.verify(&signed, &other.sign(&signed)));
        assert!(anchor.is_made_by(&key(b"correct horse battery", 1)));
        assert!(!anchor.is_made_by(&other));
        // The same password with another salt (a reset) is another key.
        assert!(!anchor.is_made_by(&key(b"correct horse battery", 2)));

        assert_eq!(opening_verifier(Some(&anchor), None), Some(verifier));
        assert_eq!(opening_verifier(None, None), None);
        // After a fallback, the typed key alone.
        assert_eq!(
            opening_verifier(Some(&anchor), Some(&other)),
            Some(other.verifier())
        );
        assert_eq!(opening_verifier(None, Some(&other)), Some(other.verifier()));
    }

    /// The model's code rewrites the user's key file to an old anchor's
    /// key: the session still opens with the anchor now installed, and
    /// what the old key signs does not verify. The key file takes no part
    /// in the choice.
    #[test]
    fn a_key_file_rewritten_to_an_old_anchors_key_changes_nothing() {
        let scratch = Scratch::new();
        let path = scratch.0.join(crate::signed::KEY_FILE);
        let old = key(b"an old password, leaked", 3);
        let current = key(b"the password of today", 4);
        let anchor = anchor_of(&current);

        let cost = Cost::new(64, 1, 1).unwrap();
        let (planted, _) = KeyFile::make(
            b"an old password, leaked",
            Salt::from_bytes([3; Salt::LEN]),
            cost,
            at(),
        )
        .unwrap();
        let clock = cineris_base::FakeClock::starting_at("2026-12-05T10:00:00Z").unwrap();
        planted.write(&path, &clock).unwrap();
        let read = KeyFile::read(&path).unwrap().unwrap();
        assert!(read.opens(&old), "the file names the old key");

        let opened = opening_verifier(Some(&anchor), None).unwrap();
        assert_eq!(opened, current.verifier());
        assert_ne!(opened, old.verifier());
        let signed = statement("approved by the old key");
        assert!(!opened.verify(&signed, &old.sign(&signed)));
        assert!(!anchor.is_made_by(&old));
    }

    // ------------------------------------------------------ the constructors

    /// The functions that may make each type, by name: a `Verifier` from a
    /// typed password's key (`PersonKey::verifier`) or, by the owner's
    /// leave, from an `Anchor` (`Verifier::from_anchor`); an `Anchor` only
    /// in `anchor_from_text`, which only `Anchor::read` calls, after the
    /// administrator's check.
    const MAKE_A_VERIFIER: [&str; 2] = ["verifier", "from_anchor"];
    const MAKE_AN_ANCHOR: [&str; 1] = ["anchor_from_text"];
    const CALL_THE_ANCHORS_MAKER: [&str; 1] = ["read"];

    /// The review's finding 10, and the anchor's design: nothing makes a
    /// `Verifier` or an `Anchor` but the functions above. The fields are
    /// private, so no other module can write either; this reads the
    /// workspace's sources and fails on a struct literal or a `Self`
    /// constructor of either in any other function of their own modules,
    /// on a call of the anchor's maker from anywhere but `Anchor::read`, on
    /// a field made public, on a derive that makes one (`Deserialize`,
    /// `Default`), and on a literal of either anywhere else in a crate's
    /// sources. Tests' own modules (`#[cfg(test)] mod tests` at a file's
    /// end) are not read: no other crate can reach them.
    #[test]
    fn nothing_else_makes_an_anchor_or_a_verifier() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut files = Vec::new();
        sources(&crates, &mut files);
        assert!(
            files.len() > 100,
            "the crates' sources were not found: {files:?}"
        );
        let own = |file: &Path| {
            let shown = file.to_string_lossy().replace('\\', "/");
            shown.ends_with("cineris-policy/src/signed.rs")
                || shown.contains("cineris-policy/src/signed/")
        };
        let mut seen_verifier = Vec::new();
        let mut seen_anchor = Vec::new();
        let mut makers_called = Vec::new();
        for file in &files {
            let text = std::fs::read_to_string(file).unwrap();
            let code = without_tests(&text);
            if !own(file) {
                for line in code.lines().map(code_only) {
                    assert!(
                        !constructs(&line, "Verifier(") && !literal(&line, "Anchor"),
                        "{}: makes a Verifier or an Anchor: {line}",
                        file.display()
                    );
                }
                continue;
            }
            let (mut item, mut function) = (String::new(), String::new());
            let mut derives = String::new();
            for line in code.lines().map(code_only) {
                let trimmed = line.trim_start();
                if trimmed.starts_with("impl") {
                    item = trimmed.to_owned();
                }
                if let Some(name) = function_name(trimmed) {
                    function = name;
                }
                if trimmed.starts_with("#[derive(") {
                    derives = trimmed.to_owned();
                }
                for name in ["Verifier", "Anchor"] {
                    if trimmed.starts_with(&format!("pub struct {name}")) {
                        assert!(
                            !derives.contains("Deserialize") && !derives.contains("Default"),
                            "{name} derives a constructor: {derives}"
                        );
                    }
                }
                if trimmed.starts_with("pub struct Verifier(") {
                    assert!(
                        !trimmed.contains("(pub"),
                        "Verifier's key is public: {line}"
                    );
                    continue;
                }
                let in_impl_of = |name: &str| item.ends_with(&format!(" {name} {{"));
                if constructs(&line, "Verifier(")
                    || (in_impl_of("Verifier") && constructs(&line, "Self("))
                {
                    seen_verifier.push(function.clone());
                }
                if literal(&line, "Anchor") || (in_impl_of("Anchor") && literal(&line, "Self")) {
                    seen_anchor.push(function.clone());
                }
                if constructs(&line, "anchor_from_text(") && !trimmed.starts_with("fn ") {
                    makers_called.push(function.clone());
                }
            }
            if file.ends_with("anchor.rs") {
                let fields = code
                    .split("pub struct Anchor {")
                    .nth(1)
                    .and_then(|rest| rest.split('}').next())
                    .unwrap();
                assert!(
                    !fields.contains("pub"),
                    "Anchor's fields are public: {fields}"
                );
            }
        }
        for maker in &seen_verifier {
            assert!(
                MAKE_A_VERIFIER.contains(&maker.as_str()),
                "`{maker}` makes a Verifier"
            );
        }
        assert!(
            seen_verifier.iter().any(|maker| maker == "verifier"),
            "{seen_verifier:?}"
        );
        assert_eq!(seen_anchor, MAKE_AN_ANCHOR, "what makes an Anchor");
        assert_eq!(
            makers_called, CALL_THE_ANCHORS_MAKER,
            "what calls the Anchor's maker"
        );
    }

    /// Every `.rs` file under a crate's `src`.
    fn sources(folder: &Path, files: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if name != "target" && !name.starts_with('.') {
                    sources(&path, files);
                }
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && path.components().any(|part| part.as_os_str() == "src")
            {
                files.push(path);
            }
        }
    }

    /// The text before a file's own tests' module.
    fn without_tests(text: &str) -> &str {
        text.find("#[cfg(test)]\nmod tests {")
            .or_else(|| text.find("#[cfg(test)]\r\nmod tests {"))
            .map_or(text, |at| &text[..at])
    }

    /// A line with its strings emptied and its comment taken off.
    fn code_only(line: &str) -> String {
        let mut code = String::new();
        let mut chars = line.chars().peekable();
        let mut in_string = false;
        while let Some(c) = chars.next() {
            if in_string {
                match c {
                    '\\' => {
                        chars.next();
                    }
                    '"' => {
                        in_string = false;
                        code.push('"');
                    }
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => {
                    in_string = true;
                    code.push('"');
                }
                '/' if chars.peek() == Some(&'/') => break,
                _ => code.push(c),
            }
        }
        code
    }

    /// Whether `line` has `call` (a name and its opening bracket) as a
    /// whole name, not the end of a longer one.
    fn constructs(line: &str, call: &str) -> bool {
        line.match_indices(call).any(|(at, _)| {
            !line[..at]
                .chars()
                .next_back()
                .is_some_and(|before| before.is_alphanumeric() || before == '_')
        })
    }

    /// Whether `line` has a struct literal of `name`: the name, a space and
    /// a brace, where it is not a declaration's or an `impl`'s.
    fn literal(line: &str, name: &str) -> bool {
        let declares = line.trim_start().starts_with("impl")
            || ["struct", "enum", "union", "trait"]
                .iter()
                .any(|kind| line.contains(&format!("{kind} {name} {{")));
        !declares
            && !line.contains(&format!("for {name} {{"))
            && constructs(line, &format!("{name} {{"))
    }

    /// The name a line declares a function of.
    fn function_name(line: &str) -> Option<String> {
        let at = line.find("fn ")?;
        let before = line[..at].trim();
        let qualifiers = [
            "pub",
            "pub(crate)",
            "pub(super)",
            "const",
            "unsafe",
            "async",
        ];
        if !before
            .split_whitespace()
            .all(|word| qualifiers.contains(&word))
        {
            return None;
        }
        let rest = &line[at + 3..];
        let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_')?;
        Some(rest[..end].to_owned())
    }
}
