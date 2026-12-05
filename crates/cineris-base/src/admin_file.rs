//! Whether a file is an administrator's: one that no one but an
//! administrator can change (`docs/architecture/08-configuration.md`, "The
//! managed file is an administrator's"). The managed configuration file's
//! check, since the signed approvals step; moved here from `cineris-config`
//! in its fourth pull request, so that the administrator's anchor of the
//! approvals (`cineris-policy`'s `signed::Anchor`) is read through the same
//! check, and nothing in the managed file's behaviour changed.
//!
//! A file the model's code could change is no administrator's file, since
//! the model's code runs with the user's rights. [`check`] looks at who
//! could change a file before it is read, and [`read`] gives its bytes only
//! when no one but an administrator could.
//!
//! - **Linux:** the file, and every folder the system looks it up through
//!   (`/`, `/etc`, `/etc/cineris`, and the folders of any link on the way,
//!   whose targets are walked as the system walks them), must be owned by
//!   root and not writable by its group or by others, **whatever the
//!   group** (the item
//!   `docs/outstanding/a-managed-file-writable-by-a-group-the-user-is-not-in-is-not-used.md`).
//!   A folder that others may write and that has the sticky bit (`/tmp`'s
//!   `1777`, the Nix store's `1775`) passes when the name looked up in it is
//!   root's: the sticky bit keeps anyone but root and that name's owner
//!   from removing or renaming it. A link's own mode means nothing and is
//!   not asked; the folder it is in is.
//! - **Windows:** the file and its folder must each be owned by SYSTEM, the
//!   Administrators group or TrustedInstaller, be no link or junction, and
//!   be out of the user's reach, asked of Windows's own access check with
//!   the process's token and the Administrators group set aside
//!   ([`crate::private::standing_without_administrators`]): the user may
//!   not write to the file, append to it, delete it, or change its access
//!   list or its owner; nor delete the folder or a file in it, or change
//!   its access list or owner. **Adding a file to the folder is not
//!   refused:** a folder an administrator makes under `C:\ProgramData` lets
//!   every user add files by default (the folder's inherited entry for
//!   `Users`), and a file the user adds there is the user's, which the
//!   file's own check refuses; the one file read cannot be replaced without
//!   deleting it. The folders above it are the system's own.
//! - **A file that is not there** is [`Verdict::Missing`], whoever could
//!   have put one there.
//!
//! **What this does not close.** An administrator can change the file, and
//! the model's code becomes one where the person's account lets a program
//! of theirs elevate without the person: on Linux under WSL with Windows
//! interop on (the default), `wsl.exe -u root` gives any program of the
//! user's a root shell with no password, and `/etc` is then the model's to
//! write; a `sudo` rule with `NOPASSWD` is the same. So are rootless
//! containers and the `docker` group (the full review of the signed
//! approvals): in a rootless container (podman's, a toolbox, a distrobox)
//! the container's root is the person's own account, mapped, and any
//! program of theirs on the host becomes it with `podman exec -u 0`, as a
//! program inside a toolbox does by reaching the host with
//! `flatpak-spawn --host`, so a file that the container's root owns is the
//! model's to write there; and a member of the `docker` group can start a
//! container that mounts the host's `/` and write `/etc` with no password.
//! On a Windows administrator's account with UAC at its default level,
//! public ways to elevate without a prompt are known, and Microsoft does
//! not treat UAC as a boundary. For the managed file these are residuals of
//! the design, not of this check; the administrator's anchor refuses each
//! of them where it can tell (`cineris-policy`'s `signed::anchor`), from
//! the facts [`WindowsToken`] gives on Windows.
//!
//! The administrator's anchor is read with [`read_below`], which on Windows
//! asks the same of every folder from `<program data>\cineris` down to the
//! anchor's own ([`check_below`]); the managed file's [`check`] and [`read`]
//! are as they were.
//!
//! The facts are read here, and judged by [`unix_refusal`] and
//! [`windows_refusal`], which take them as values, so that each system's
//! rules are tested on every system. Nothing here reads a file unchecked:
//! a test's convenience of that kind is its caller's (`cineris-config`'s
//! `Dirs::check_managed_config`).

#![allow(
    clippy::disallowed_methods,
    reason = "a few `lstat` calls, or on Windows two reads of an access list, at a load, which runs at start-up and on the blocking pool"
)]

use std::io;
use std::path::{Path, PathBuf};

/// What [`check`] found.
#[derive(Debug)]
pub enum Verdict {
    /// There is no file.
    Missing,
    /// Only an administrator can change it.
    Administrators,
    /// The user could change it, or what it is in, or it could not be
    /// looked at where that could be the user's doing. It is not to be
    /// used; the sentence says why.
    NotAdministrators(String),
    /// Every folder on the way is an administrator's, and the file could not
    /// be looked at: the managed file's load reports it as an error, as a
    /// managed file that cannot be read is, since skipping it would drop an
    /// administrator's locks. Linux only: on Windows a file the user made can deny the user the
    /// right to read it, so what cannot be looked at is not used.
    Unreadable(io::Error),
}

/// Whether the file at `file` is an administrator's. It looks at
/// the file system and blocks: a few `lstat` calls on Linux, and on Windows
/// a read of the file's and its folder's owners and access lists.
pub fn check(file: &Path) -> Verdict {
    #[cfg(unix)]
    {
        unix::check(file)
    }
    #[cfg(windows)]
    {
        windows::check(file)
    }
}

/// The most bytes [`read`] gives: an administrator's file of this kind is
/// a few lines, and a larger one is refused rather than read whole.
pub const MAX_BYTES: u64 = 64 * 1024;

/// Why [`read`] gave no bytes.
#[derive(Debug, thiserror::Error)]
pub enum AdminFileError {
    /// There is no file.
    #[error("`{path}` is not there")]
    Missing {
        /// The file.
        path: String,
    },
    /// Someone other than an administrator could change it, or what it is
    /// in; `why` is the sentence [`check`] gave.
    #[error("`{path}` is not used: {why}")]
    NotAdministrators {
        /// The file.
        path: String,
        /// What the user could change.
        why: String,
    },
    /// It passed the check, or every folder on the way did, and it could
    /// not be read.
    #[error("`{path}` could not be read: {source}")]
    Unreadable {
        /// The file.
        path: String,
        /// Why.
        source: io::Error,
    },
    /// It is larger than [`MAX_BYTES`].
    #[error("`{path}` is {bytes} bytes, more than {MAX_BYTES}")]
    TooLarge {
        /// The file.
        path: String,
        /// Its size.
        bytes: u64,
    },
}

/// The bytes of the file at `path`, only when no one but an administrator
/// can change it ([`check`]), and at most [`MAX_BYTES`] of them. It blocks.
///
/// There is no other way to the bytes here: a caller that needs a file to
/// be an administrator's reads it with this, and nothing reads one
/// unchecked.
///
/// # Errors
///
/// [`AdminFileError::Missing`] when there is no file;
/// [`AdminFileError::NotAdministrators`] when the user could change it, or
/// what it is in; otherwise when it cannot be read or is too large.
pub fn read(path: &Path) -> Result<Vec<u8>, AdminFileError> {
    read_after(path, check(path))
}

/// The names [`check_below`] asks about on Windows, in order: `root`, each
/// folder below it on the way to `file`, and `file`, with the role each is
/// asked as. `None` when `file` is not below `root`.
#[must_use]
pub fn chain_below(root: &Path, file: &Path) -> Option<Vec<(PathBuf, Role)>> {
    if file == root || !file.starts_with(root) {
        return None;
    }
    let mut chain: Vec<(PathBuf, Role)> = file
        .ancestors()
        .skip(1)
        .take_while(|folder| folder.starts_with(root))
        .map(|folder| (folder.to_path_buf(), Role::Folder))
        .collect();
    chain.reverse();
    chain.push((file.to_path_buf(), Role::File));
    Some(chain)
}

/// Whether the file at `file`, below the folder `root`, is an
/// administrator's: [`check`], and on Windows every folder from `root` down
/// to the file's own as well ([`chain_below`]), each owned by an
/// administrator, no link or junction, and none of them the user's to
/// delete, to delete in, or to change the access list or owner of. On
/// Linux [`check`]'s walk already asks of every folder from `/`. A file
/// not below `root` is refused. It blocks, as [`check`] does.
///
/// For the administrator's anchor, whose folder `<program data>\cineris\anchors`
/// is below the one the managed file is in; the managed file's own check is
/// [`check`], unchanged.
pub fn check_below(root: &Path, file: &Path) -> Verdict {
    let Some(chain) = chain_below(root, file) else {
        return Verdict::NotAdministrators(format!(
            "`{}` is not below `{}`",
            file.display(),
            root.display()
        ));
    };
    #[cfg(unix)]
    {
        // The walk asks of every folder from `/`, the chain's among them.
        let _ = chain;
        unix::check(file)
    }
    #[cfg(windows)]
    {
        windows::check_chain(&chain)
    }
}

/// The bytes of the file at `path`, below the folder `root`, only when
/// [`check_below`] finds no one but an administrator can change it, and at
/// most [`MAX_BYTES`] of them. It blocks.
///
/// # Errors
///
/// As [`read`]'s, and [`AdminFileError::NotAdministrators`] when `path` is
/// not below `root`.
pub fn read_below(root: &Path, path: &Path) -> Result<Vec<u8>, AdminFileError> {
    read_after(path, check_below(root, path))
}

/// The bytes of the file at `path`, after `verdict`, its check.
fn read_after(path: &Path, verdict: Verdict) -> Result<Vec<u8>, AdminFileError> {
    let shown = || path.display().to_string();
    match verdict {
        Verdict::Missing => return Err(AdminFileError::Missing { path: shown() }),
        Verdict::NotAdministrators(why) => {
            return Err(AdminFileError::NotAdministrators { path: shown(), why });
        }
        Verdict::Unreadable(source) => {
            return Err(AdminFileError::Unreadable {
                path: shown(),
                source,
            });
        }
        Verdict::Administrators => {}
    }
    let unreadable = |source| AdminFileError::Unreadable {
        path: shown(),
        source,
    };
    #[expect(
        clippy::disallowed_types,
        reason = "one small file, read where its caller blocks already"
    )]
    let opened = std::fs::File::open(path).map_err(unreadable)?;
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut io::Read::take(opened, MAX_BYTES + 1), &mut bytes)
        .map_err(unreadable)?;
    let read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if read > MAX_BYTES {
        return Err(AdminFileError::TooLarge {
            path: shown(),
            bytes: read,
        });
    }
    Ok(bytes)
}

/// A Windows token's elevation type (`TOKEN_ELEVATION_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevationType {
    /// `TokenElevationTypeDefault`: no linked token. A standard user's, and
    /// also an administrator's with UAC turned off, whose token is full.
    Default,
    /// `TokenElevationTypeFull`: the elevated half of a split token.
    Full,
    /// `TokenElevationTypeLimited`: the filtered half of a split token, an
    /// administrator's unelevated programs.
    Limited,
    /// A value this build does not know.
    Other(i32),
}

/// What the process's token says about the account on Windows: what the
/// administrator's anchor asks before it is used (`cineris-policy`'s
/// `signed::anchor`). Plain values, so that the rule is tested on every
/// system; `windows_token` reads them on Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsToken {
    /// Its elevation type.
    pub elevation_type: ElevationType,
    /// `TokenIsElevated`.
    pub elevated: bool,
    /// Whether it holds the Administrators group enabled.
    pub administrators_enabled: bool,
    /// Whether it holds the Administrators group for deny only, as a
    /// filtered administrator's token does.
    pub administrators_deny_only: bool,
    /// Whether it holds the Hyper-V Administrators group (`S-1-5-32-578`),
    /// enabled or for deny only: a member can attach the system's disk to
    /// a virtual machine of theirs and write it.
    pub hyper_v_administrators: bool,
    /// The name of every privilege it holds, enabled or not: a token may
    /// enable one it holds disabled at will.
    pub privileges: Vec<String>,
}

/// The privileges a standard user's token holds, and the only ones the
/// administrator's anchor allows: passing through folders, shutting down,
/// undocking, growing the working set and changing the time zone. Any
/// other (backing up, restoring, taking ownership and debugging another's
/// process among them, which write past a folder's access list) refuses
/// it.
pub const STANDARD_USER_PRIVILEGES: [&str; 5] = [
    "SeChangeNotifyPrivilege",
    "SeShutdownPrivilege",
    "SeUndockPrivilege",
    "SeIncreaseWorkingSetPrivilege",
    "SeTimeZonePrivilege",
];

/// The process's token, as [`WindowsToken`] gives it. It blocks for a few
/// calls to the system.
///
/// # Errors
///
/// When Windows does not report the token.
#[cfg(windows)]
pub fn windows_token() -> io::Result<WindowsToken> {
    crate::private::token_facts()
}

/// What a name on the way to the file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A folder the walk goes through.
    Folder,
    /// A link, whose target is walked next.
    Link,
    /// The file itself (or whatever is at its name).
    File,
}

/// One name the system looks up on the way to the file on Linux,
/// as `lstat` found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnixEntry {
    /// Where it is.
    pub path: PathBuf,
    /// What it is.
    pub kind: Kind,
    /// Its owner's user id.
    pub owner: u32,
    /// Its mode: the permission bits and the sticky bit.
    pub mode: u32,
}

/// The first name on the way that the user could change, and why; `None`
/// when only root can change any. `entries` are in the order the system
/// looks them up, the file last.
pub fn unix_refusal(entries: &[UnixEntry]) -> Option<String> {
    /// Written by the group, by others.
    const GROUP_WRITES: u32 = 0o020;
    const OTHERS_WRITE: u32 = 0o002;
    /// The sticky bit: in a folder, only a name's owner (and root, and the
    /// folder's owner) may remove or rename it.
    const STICKY: u32 = 0o1000;

    for (index, entry) in entries.iter().enumerate() {
        let shown = entry.path.display();
        if entry.kind == Kind::Link {
            continue;
        }
        if entry.owner != 0 {
            return Some(format!(
                "`{shown}` is owned by user {}, not by root",
                entry.owner
            ));
        }
        let (group, others) = (
            entry.mode & GROUP_WRITES != 0,
            entry.mode & OTHERS_WRITE != 0,
        );
        if !group && !others {
            continue;
        }
        let guarded = entry.kind == Kind::Folder
            && entry.mode & STICKY != 0
            && entries.get(index + 1).is_some_and(|next| next.owner == 0);
        if !guarded {
            let who = match (group, others) {
                (true, true) => "its group and by others",
                (true, false) => "its group",
                _ => "others",
            };
            return Some(format!("`{shown}` can be written by {who}"));
        }
    }
    None
}

/// Whether a Windows entry is the file or its folder: they are
/// asked different rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The folder the file is in.
    Folder,
    /// The file.
    File,
}

/// The file or its folder on Windows, as Windows reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsEntry {
    /// Where it is.
    pub path: PathBuf,
    /// Whether it is a link or a junction.
    pub link: bool,
    /// Its owner, a security identifier in text.
    pub owner: String,
    /// What the user may do to it with the Administrators group set aside,
    /// an access mask.
    pub granted: u32,
}

/// The rights of Windows's access masks this check asks about. They are
/// the system's own values, written out so that the rule is tested on
/// every system.
pub mod rights {
    /// Write to a file; add a file to a folder.
    pub const WRITE_DATA: u32 = 0x0002;
    /// Append to a file; add a folder to a folder.
    pub const APPEND_DATA: u32 = 0x0004;
    /// Delete anything in a folder, whatever its own access list says.
    pub const DELETE_CHILD: u32 = 0x0040;
    /// Delete the object, or rename it.
    pub const DELETE: u32 = 0x0001_0000;
    /// Change the object's access list.
    pub const WRITE_DAC: u32 = 0x0004_0000;
    /// Change the object's owner.
    pub const WRITE_OWNER: u32 = 0x0008_0000;
}

/// Why the user may not have the file or its folder on Windows;
/// `None` when it is an administrator's.
pub fn windows_refusal(entry: &WindowsEntry, role: Role) -> Option<String> {
    /// SYSTEM, the Administrators group, and TrustedInstaller, which owns
    /// the system's own files.
    const ADMINISTRATORS: [&str; 3] = [
        "S-1-5-18",
        "S-1-5-32-544",
        "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
    ];
    let shown = entry.path.display();
    if entry.link {
        return Some(format!(
            "`{shown}` is a link or a junction, which is not followed"
        ));
    }
    if !ADMINISTRATORS
        .iter()
        .any(|owner| owner.eq_ignore_ascii_case(&entry.owner))
    {
        let owner = if entry.owner.is_empty() {
            "no one"
        } else {
            &entry.owner
        };
        return Some(format!(
            "`{shown}` is owned by {owner}, not by SYSTEM, the Administrators group or \
             TrustedInstaller"
        ));
    }
    let asked: &[(u32, &str)] = match role {
        Role::File => &[
            (rights::WRITE_DATA, "write to"),
            (rights::APPEND_DATA, "append to"),
            (rights::DELETE, "delete"),
            (rights::WRITE_DAC, "change the access list of"),
            (rights::WRITE_OWNER, "change the owner of"),
        ],
        Role::Folder => &[
            (rights::DELETE_CHILD, "delete files in"),
            (rights::DELETE, "delete or rename"),
            (rights::WRITE_DAC, "change the access list of"),
            (rights::WRITE_OWNER, "change the owner of"),
        ],
    };
    asked
        .iter()
        .find(|(right, _)| entry.granted & right != 0)
        .map(|(_, what)| format!("you may {what} `{shown}` without an administrator's rights"))
}

#[cfg(unix)]
mod unix {
    use std::ffi::OsString;
    use std::io;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Component, Path, PathBuf};

    use super::{Kind, UnixEntry, Verdict, unix_refusal};

    /// The most links one walk follows, as Linux's own limit.
    const MOST_LINKS: usize = 40;

    pub(super) fn check(file: &Path) -> Verdict {
        let (entries, stopped) = walk(file);
        match stopped {
            Some(error) if error.kind() == io::ErrorKind::NotFound => Verdict::Missing,
            Some(error) => match unix_refusal(&entries) {
                Some(why) => Verdict::NotAdministrators(why),
                None => Verdict::Unreadable(error),
            },
            None => match unix_refusal(&entries) {
                Some(why) => Verdict::NotAdministrators(why),
                None => Verdict::Administrators,
            },
        }
    }

    /// The names the system looks up on the way to `file`, in order: `/`,
    /// each folder, each link (whose target is walked next, from `/` or
    /// from the link's folder), and the file. It stops at the first name
    /// that cannot be looked at, and gives what it found before it with the
    /// error.
    pub(super) fn walk(file: &Path) -> (Vec<UnixEntry>, Option<io::Error>) {
        let mut entries = Vec::new();
        if !file.is_absolute() {
            return (
                entries,
                Some(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the file's path is not absolute",
                )),
            );
        }
        let mut at = PathBuf::from("/");
        match std::fs::symlink_metadata(&at) {
            Ok(found) => entries.push(entry(&at, &found, Kind::Folder)),
            Err(error) => return (entries, Some(error)),
        }
        let mut pending = Vec::new();
        push_names(&mut pending, file);
        let mut links = 0;
        while let Some(name) = pending.pop() {
            if name == ".." {
                // `at` holds no link, so its parent is the folder above.
                at.pop();
                continue;
            }
            let next = at.join(&name);
            let found = match std::fs::symlink_metadata(&next) {
                Ok(found) => found,
                Err(error) => return (entries, Some(error)),
            };
            if found.file_type().is_symlink() {
                entries.push(entry(&next, &found, Kind::Link));
                links += 1;
                if links > MOST_LINKS {
                    return (
                        entries,
                        Some(io::Error::other(format!(
                            "more than {MOST_LINKS} links on the way"
                        ))),
                    );
                }
                let target = match std::fs::read_link(&next) {
                    Ok(target) => target,
                    Err(error) => return (entries, Some(error)),
                };
                if target.is_absolute() {
                    at = PathBuf::from("/");
                }
                push_names(&mut pending, &target);
                continue;
            }
            let kind = if found.is_dir() {
                Kind::Folder
            } else {
                Kind::File
            };
            entries.push(entry(&next, &found, kind));
            if !pending.is_empty() && kind != Kind::Folder {
                return (
                    entries,
                    Some(io::Error::new(
                        io::ErrorKind::NotADirectory,
                        format!("`{}` is not a folder", next.display()),
                    )),
                );
            }
            at = next;
        }
        (entries, None)
    }

    fn entry(path: &Path, found: &std::fs::Metadata, kind: Kind) -> UnixEntry {
        UnixEntry {
            path: path.to_path_buf(),
            kind,
            owner: found.uid(),
            mode: found.mode() & 0o7777,
        }
    }

    /// Puts the names of `path` on the stack, its first name on top.
    fn push_names(pending: &mut Vec<OsString>, path: &Path) {
        let names: Vec<OsString> = path
            .components()
            .filter_map(|component| match component {
                Component::Normal(name) => Some(name.to_os_string()),
                Component::ParentDir => Some(OsString::from("..")),
                Component::RootDir | Component::CurDir | Component::Prefix(_) => None,
            })
            .collect();
        pending.extend(names.into_iter().rev());
    }
}

#[cfg(windows)]
mod windows {
    use std::io;
    use std::path::{Path, PathBuf};

    use super::{Role, Verdict, WindowsEntry, windows_refusal};

    pub(super) fn check(file: &Path) -> Verdict {
        let Some(folder) = file.parent() else {
            return Verdict::NotAdministrators(format!("`{}` is in no folder", file.display()));
        };
        // The folder first, and its own entry: a link there could lead to
        // a network share, and following it would send the account's
        // credentials (`docs/security.md`, section 7).
        let folder = match entry(folder) {
            Ok(Some(folder)) => folder,
            Ok(None) => return Verdict::Missing,
            Err(why) => return Verdict::NotAdministrators(why),
        };
        if let Some(why) = windows_refusal(&folder, Role::Folder) {
            return Verdict::NotAdministrators(why);
        }
        let file = match entry(file) {
            Ok(Some(file)) => file,
            Ok(None) => return Verdict::Missing,
            Err(why) => return Verdict::NotAdministrators(why),
        };
        match windows_refusal(&file, Role::File) {
            Some(why) => Verdict::NotAdministrators(why),
            None => Verdict::Administrators,
        }
    }

    /// Each name of `chain` in turn, from the top: the first that is not
    /// there makes the file missing, and the first the user could change
    /// refuses it. A folder is judged before anything below it is looked
    /// at, so that a link or a junction is never gone through.
    pub(super) fn check_chain(chain: &[(PathBuf, Role)]) -> Verdict {
        for (path, role) in chain {
            let found = match entry(path) {
                Ok(Some(found)) => found,
                Ok(None) => return Verdict::Missing,
                Err(why) => return Verdict::NotAdministrators(why),
            };
            if let Some(why) = windows_refusal(&found, *role) {
                return Verdict::NotAdministrators(why);
            }
        }
        Verdict::Administrators
    }

    /// The entry at `path`, its own and not a link's target. `None` when
    /// nothing is there. An error is a sentence: what could not be checked
    /// is not used, since a file the user made can deny the user the right
    /// to read its owner.
    fn entry(path: &Path) -> Result<Option<WindowsEntry>, String> {
        let not_checked =
            |error: io::Error| format!("`{}` could not be checked: {error}", path.display());
        let found = match std::fs::symlink_metadata(path) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(not_checked(error)),
        };
        let link = found.file_type().is_symlink();
        let standing =
            crate::private::standing_without_administrators(path).map_err(not_checked)?;
        Ok(Some(WindowsEntry {
            path: path.to_path_buf(),
            link,
            owner: standing.owner,
            granted: standing.granted,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unix(path: &str, kind: Kind, owner: u32, mode: u32) -> UnixEntry {
        UnixEntry {
            path: PathBuf::from(path),
            kind,
            owner,
            mode,
        }
    }

    /// `/`, `/etc`, `/etc/cineris` and the file, as a distribution leaves
    /// them and an administrator writes the file.
    fn usual() -> Vec<UnixEntry> {
        vec![
            unix("/", Kind::Folder, 0, 0o755),
            unix("/etc", Kind::Folder, 0, 0o755),
            unix("/etc/cineris", Kind::Folder, 0, 0o755),
            unix("/etc/cineris/config.toml", Kind::File, 0, 0o644),
        ]
    }

    #[test]
    fn on_linux_root_owns_the_file_and_every_folder_and_no_one_else_writes_them() {
        assert_eq!(unix_refusal(&usual()), None);
        // Read-only for everyone is fine too, and so is a file of root's
        // that root alone may read: reading it is not the check's business.
        let mut strict = usual();
        strict[3].mode = 0o400;
        strict[2].mode = 0o700;
        assert_eq!(unix_refusal(&strict), None);

        // Anyone else's file or folder, at any place on the way.
        for index in 0..4 {
            let mut theirs = usual();
            theirs[index].owner = 1000;
            let why = unix_refusal(&theirs).unwrap();
            assert!(
                why.contains(&format!(
                    "`{}` is owned by user 1000",
                    theirs[index].path.display()
                )),
                "{why}"
            );
        }
        // Written by the group or by others, at any place on the way.
        for index in 0..4 {
            for (mode, who) in [
                (0o775, "its group"),
                (0o757, "others"),
                (0o777, "its group and by others"),
                (0o664, "its group"),
            ] {
                let mut open = usual();
                open[index].mode = mode;
                let why = unix_refusal(&open).unwrap();
                assert!(why.ends_with(&format!("can be written by {who}")), "{why}");
                assert!(
                    why.contains(&open[index].path.display().to_string()),
                    "{why}"
                );
            }
        }
    }

    /// The user's own file is refused even where everything above it is
    /// root's, and root's own file passes when root runs: the rule is
    /// about the owner, not about who runs.
    #[test]
    fn on_linux_the_users_own_file_is_refused_and_roots_passes() {
        let mut mine = usual();
        mine[3].owner = 1000;
        mine[3].mode = 0o600;
        assert!(unix_refusal(&mine).unwrap().contains("config.toml"));
        // A folder of the user's that holds root's file: the user may
        // replace the file.
        let mut folder = usual();
        folder[2].owner = 1000;
        assert!(unix_refusal(&folder).unwrap().contains("`/etc/cineris`"));
    }

    /// A sticky folder that others may write (`/tmp`, the Nix store) keeps
    /// a name of root's in place, and so passes when the name looked up in
    /// it is root's; not when the name is someone else's, and not without
    /// the bit.
    #[test]
    fn on_linux_a_sticky_folder_passes_only_over_a_name_of_roots() {
        let store = vec![
            unix("/", Kind::Folder, 0, 0o755),
            unix("/etc", Kind::Folder, 0, 0o755),
            unix("/etc/cineris", Kind::Link, 0, 0o777),
            unix("/nix", Kind::Folder, 0, 0o755),
            unix("/nix/store", Kind::Folder, 0, 0o1775),
            unix("/nix/store/abc-cineris", Kind::Folder, 0, 0o555),
            unix("/nix/store/abc-cineris/config.toml", Kind::File, 0, 0o444),
        ];
        assert_eq!(unix_refusal(&store), None);

        let mut planted = store.clone();
        planted[5].owner = 1000;
        // The sticky folder no longer guards it, and is named first.
        assert!(
            unix_refusal(&planted)
                .unwrap()
                .contains("`/nix/store` can be written by its group")
        );
        planted[4].mode = 0o755;
        assert!(
            unix_refusal(&planted)
                .unwrap()
                .contains("`/nix/store/abc-cineris` is owned by user 1000")
        );

        let mut not_sticky = store.clone();
        not_sticky[4].mode = 0o775;
        assert!(
            unix_refusal(&not_sticky)
                .unwrap()
                .contains("`/nix/store` can be written by its group")
        );

        // The bit guards names in the folder, and a file with it is still
        // written by others.
        let mut sticky_file = usual();
        sticky_file[3].mode = 0o1666;
        assert!(unix_refusal(&sticky_file).is_some());
        // Nor does it guard what is not there to look up.
        let mut last = usual();
        last.truncate(3);
        last[2].mode = 0o1777;
        assert!(unix_refusal(&last).is_some());
    }

    /// A link's own mode (always `0777` on Linux) and owner mean nothing:
    /// its folder, and where it leads, are what is asked.
    #[test]
    fn on_linux_a_links_own_mode_is_not_asked() {
        let linked = vec![
            unix("/", Kind::Folder, 0, 0o755),
            unix("/etc", Kind::Folder, 0, 0o755),
            unix("/etc/cineris", Kind::Link, 1000, 0o777),
            unix("/opt", Kind::Folder, 0, 0o755),
            unix("/opt/cineris", Kind::Folder, 0, 0o755),
            unix("/opt/cineris/config.toml", Kind::File, 0, 0o644),
        ];
        assert_eq!(unix_refusal(&linked), None);
        // Where it leads is the user's.
        let mut theirs = linked.clone();
        theirs[4].owner = 1000;
        assert!(unix_refusal(&theirs).unwrap().contains("`/opt/cineris`"));
    }

    fn windows(path: &str, owner: &str, granted: u32) -> WindowsEntry {
        WindowsEntry {
            path: PathBuf::from(path),
            link: false,
            owner: owner.to_owned(),
            granted,
        }
    }

    /// What a user who is not an administrator may do to a folder and a
    /// file an administrator made under `C:\ProgramData`, as Windows
    /// leaves them: read and run, and in the folder add files and folders
    /// (the inherited entry for `Users`). Synchronising and reading the
    /// access list are in both.
    const READ: u32 = 0x0012_00A9;
    const FOLDER_DEFAULT: u32 = READ | rights::WRITE_DATA | rights::APPEND_DATA;

    #[test]
    fn on_windows_an_administrators_file_in_an_administrators_folder_passes() {
        for owner in [
            "S-1-5-18",
            "S-1-5-32-544",
            "s-1-5-32-544",
            "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
        ] {
            let folder = windows(r"C:\ProgramData\cineris", owner, FOLDER_DEFAULT);
            let file = windows(r"C:\ProgramData\cineris\config.toml", owner, READ);
            assert_eq!(windows_refusal(&folder, Role::Folder), None, "{owner}");
            assert_eq!(windows_refusal(&file, Role::File), None, "{owner}");
        }
        // Nothing granted at all passes as well.
        let file = windows(r"C:\ProgramData\cineris\config.toml", "S-1-5-18", 0);
        assert_eq!(windows_refusal(&file, Role::File), None);
    }

    /// A folder the user made under `C:\ProgramData` (its default access
    /// list lets them) is the user's: refused by its owner, whatever it
    /// grants. So is any owner but the three.
    #[test]
    fn on_windows_a_folder_or_file_of_anyone_else_is_refused() {
        for owner in [
            "S-1-5-21-1-2-3-1001",
            "S-1-5-32-545",
            "S-1-1-0",
            "S-1-5-32-5440",
            "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478465",
            "",
        ] {
            for role in [Role::Folder, Role::File] {
                let entry = windows(r"C:\ProgramData\cineris", owner, READ);
                let why = windows_refusal(&entry, role).unwrap();
                assert!(why.contains("is owned by"), "{owner}: {why}");
            }
        }
        let mut link = windows(r"C:\ProgramData\cineris", "S-1-5-18", READ);
        link.link = true;
        assert!(
            windows_refusal(&link, Role::Folder)
                .unwrap()
                .contains("is a link or a junction")
        );
    }

    /// Each right that lets the user change the file, or remove it from its
    /// folder, refuses it, alone.
    #[test]
    fn on_windows_each_right_to_change_the_file_or_its_folder_is_refused() {
        for (right, what) in [
            (rights::WRITE_DATA, "write to"),
            (rights::APPEND_DATA, "append to"),
            (rights::DELETE, "delete"),
            (rights::WRITE_DAC, "change the access list of"),
            (rights::WRITE_OWNER, "change the owner of"),
        ] {
            let file = windows(
                r"C:\ProgramData\cineris\config.toml",
                "S-1-5-32-544",
                READ | right,
            );
            let why = windows_refusal(&file, Role::File).unwrap();
            assert!(why.starts_with(&format!("you may {what} `")), "{why}");
        }
        for (right, what) in [
            (rights::DELETE_CHILD, "delete files in"),
            (rights::DELETE, "delete or rename"),
            (rights::WRITE_DAC, "change the access list of"),
            (rights::WRITE_OWNER, "change the owner of"),
        ] {
            let folder = windows(
                r"C:\ProgramData\cineris",
                "S-1-5-32-544",
                FOLDER_DEFAULT | right,
            );
            let why = windows_refusal(&folder, Role::Folder).unwrap();
            assert!(why.starts_with(&format!("you may {what} `")), "{why}");
        }
        // Full control is refused for either.
        let all = windows(r"C:\ProgramData\cineris", "S-1-5-18", 0x001F_01FF);
        assert!(windows_refusal(&all, Role::Folder).is_some());
        assert!(windows_refusal(&all, Role::File).is_some());
    }

    /// Below a root, every folder from the root down to the file's own is
    /// asked as a folder, in order, and the file last; a file not below
    /// the root has no chain.
    #[test]
    fn below_a_root_every_folder_from_the_root_down_is_asked() {
        let root = PathBuf::from(r"C:\ProgramData").join("cineris");
        let anchors = root.join("anchors");
        let file = anchors.join("S-1-5-21-1-2-3-1001.pub");
        assert_eq!(
            chain_below(&root, &file),
            Some(vec![
                (root.clone(), Role::Folder),
                (anchors.clone(), Role::Folder),
                (file.clone(), Role::File),
            ])
        );
        // The managed file, directly in the root: the root and the file.
        let managed = root.join("config.toml");
        assert_eq!(
            chain_below(&root, &managed),
            Some(vec![(root.clone(), Role::Folder), (managed, Role::File)])
        );
        // Not below it, or the root itself.
        let elsewhere = PathBuf::from(r"C:\Users").join("ann").join("x.pub");
        assert_eq!(chain_below(&root, &elsewhere), None);
        assert_eq!(chain_below(&root, &root), None);
        assert_eq!(
            chain_below(&anchors, &root.join("anchors-not").join("x.pub")),
            None
        );
        match check_below(&anchors, &elsewhere) {
            Verdict::NotAdministrators(why) => assert!(why.contains("is not below"), "{why}"),
            other => panic!("a file not below the root was not refused: {other:?}"),
        }
    }

    /// The `cineris` folder at the top of the anchor's chain is asked as
    /// every folder is: one the user made (its default access list lets
    /// them) is refused by its owner, and one that is a link or a junction
    /// is refused, whatever the folders below it are.
    #[test]
    fn on_windows_a_cineris_folder_of_the_users_or_a_link_refuses_the_chain() {
        let root = PathBuf::from(r"C:\ProgramData").join("cineris");
        let file = root.join("anchors").join("S-1-5-21-1-2-3-1001.pub");
        let chain = chain_below(&root, &file).unwrap();
        let (top, role) = &chain[0];
        assert_eq!((top, *role), (&root, Role::Folder));

        let mut theirs = windows(r"C:\ProgramData\cineris", "S-1-5-21-1-2-3-1001", READ);
        theirs.path.clone_from(top);
        assert!(
            windows_refusal(&theirs, *role)
                .unwrap()
                .contains("is owned by S-1-5-21-1-2-3-1001")
        );
        let mut link = windows(r"C:\ProgramData\cineris", "S-1-5-32-544", READ);
        link.path.clone_from(top);
        link.link = true;
        assert!(
            windows_refusal(&link, *role)
                .unwrap()
                .contains("is a link or a junction")
        );
        // Each right over the folder the chain refuses.
        for right in [
            rights::DELETE,
            rights::DELETE_CHILD,
            rights::WRITE_DAC,
            rights::WRITE_OWNER,
        ] {
            let mut open = windows(
                r"C:\ProgramData\cineris",
                "S-1-5-18",
                FOLDER_DEFAULT | right,
            );
            open.path.clone_from(top);
            assert!(windows_refusal(&open, *role).is_some(), "{right:#x}");
        }
    }

    /// The walk follows each link as the system does, and lists every
    /// folder it goes through and every link, so that a folder only a
    /// link leads to is asked about too.
    #[cfg(target_os = "linux")]
    #[test]
    fn on_linux_the_walk_lists_every_folder_and_link_on_the_way() {
        #![allow(
            clippy::disallowed_methods,
            reason = "a test of the file system; a folder of its own"
        )]
        let scratch = Scratch::new("walk");
        let base = scratch.0.clone();
        std::fs::create_dir_all(base.join("real").join("inner")).unwrap();
        std::fs::write(base.join("real").join("inner").join("config.toml"), "").unwrap();
        // A relative link to a folder, and an absolute link to the file.
        std::os::unix::fs::symlink("real", base.join("near")).unwrap();
        std::os::unix::fs::symlink(
            base.join("near").join("inner").join("config.toml"),
            base.join("far.toml"),
        )
        .unwrap();

        let (entries, stopped) = unix::walk(&base.join("far.toml"));
        assert!(stopped.is_none(), "{stopped:?}");
        let tail: Vec<(PathBuf, Kind)> = entries
            .iter()
            .filter(|entry| entry.path.starts_with(&base) && entry.path != base)
            .map(|entry| (entry.path.clone(), entry.kind))
            .collect();
        assert_eq!(
            tail,
            [
                (base.join("far.toml"), Kind::Link),
                (base.join("near"), Kind::Link),
                (base.join("real"), Kind::Folder),
                (base.join("real").join("inner"), Kind::Folder),
                (
                    base.join("real").join("inner").join("config.toml"),
                    Kind::File
                ),
            ]
        );
        assert_eq!(entries[0].path, Path::new("/"));
        // The folders above the scratch folder are walked twice, once for
        // the path and once for the absolute link.
        assert_eq!(entries.iter().filter(|entry| entry.path == base).count(), 2);

        // Not there: the walk stops, and says so.
        let (_, stopped) = unix::walk(&base.join("real").join("missing.toml"));
        assert_eq!(stopped.unwrap().kind(), io::ErrorKind::NotFound);
        assert!(matches!(
            check(&base.join("real").join("missing.toml")),
            Verdict::Missing
        ));
        // Through a file: not a folder.
        let (_, stopped) = unix::walk(
            &base
                .join("real")
                .join("inner")
                .join("config.toml")
                .join("x"),
        );
        assert_eq!(stopped.unwrap().kind(), io::ErrorKind::NotADirectory);
        // A loop of links.
        std::os::unix::fs::symlink("loop-b", base.join("loop-a")).unwrap();
        std::os::unix::fs::symlink("loop-a", base.join("loop-b")).unwrap();
        let (_, stopped) = unix::walk(&base.join("loop-a"));
        assert!(stopped.unwrap().to_string().contains("links on the way"));
        // A relative path is not walked.
        let (_, stopped) = unix::walk(Path::new("etc/cineris/config.toml"));
        assert_eq!(stopped.unwrap().kind(), io::ErrorKind::InvalidInput);
    }

    /// The file the test made is the test user's, and is refused, by
    /// [`check`] and by [`read`]; a file of root's that every Linux system
    /// has, in root's folders, passes, and is read; a file that is not
    /// there is said to be missing.
    #[cfg(target_os = "linux")]
    #[test]
    fn on_linux_a_file_of_the_users_is_refused_and_one_of_roots_passes() {
        #![allow(
            clippy::disallowed_methods,
            reason = "a test of the file system; a folder of its own"
        )]
        let scratch = Scratch::new("users");
        let file = scratch.0.join("config.toml");
        std::fs::write(&file, "mine").unwrap();
        // Run as root, every file the test makes is root's, in a folder of
        // root's under the sticky `/tmp`, and passes: only a user's file is
        // asked to be refused.
        if std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&file).unwrap()) != 0 {
            match check(&file) {
                // Named by the first name on the way the user could change:
                // a folder of theirs, or a shared temporary folder whose
                // sticky bit guards nothing of root's below it.
                Verdict::NotAdministrators(why) => {
                    assert!(
                        why.contains(", not by root") || why.contains("can be written by"),
                        "{why}"
                    );
                }
                other => panic!("the user's file was not refused: {other:?}"),
            }
            match read(&file) {
                Err(AdminFileError::NotAdministrators { path, why }) => {
                    assert_eq!(path, file.display().to_string());
                    assert!(!why.is_empty());
                }
                other => panic!("the user's file was read: {other:?}"),
            }
        }
        assert!(matches!(
            check(Path::new("/etc/passwd")),
            Verdict::Administrators
        ));
        let passwd = read(Path::new("/etc/passwd")).unwrap();
        assert!(passwd.starts_with(b"root:"), "{passwd:?}");
        assert_eq!(
            read_below(Path::new("/etc"), Path::new("/etc/passwd")).unwrap(),
            passwd
        );
        if std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&file).unwrap()) != 0 {
            assert!(matches!(
                read_below(&scratch.0, &file),
                Err(AdminFileError::NotAdministrators { .. })
            ));
        }
        assert!(matches!(
            read(&scratch.0.join("missing")),
            Err(AdminFileError::Missing { .. })
        ));
    }

    /// A folder of the test's own under the system's temporary folder,
    /// removed when dropped.
    #[cfg(target_os = "linux")]
    struct Scratch(PathBuf);

    #[cfg(target_os = "linux")]
    impl Scratch {
        fn new(name: &str) -> Self {
            #![allow(clippy::disallowed_methods, reason = "a test's own folder")]
            let folder = std::env::temp_dir().join(format!(
                "cineris-base-admin-file-{name}-{:016x}",
                crate::Rng::next_u64(&mut crate::SystemRng::new())
            ));
            std::fs::create_dir(&folder).unwrap();
            Self(folder)
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for Scratch {
        fn drop(&mut self) {
            #![allow(clippy::disallowed_methods, reason = "a test's own folder")]
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
