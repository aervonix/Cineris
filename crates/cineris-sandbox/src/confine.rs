//! Landlock and seccomp, applied by the launcher to itself before it
//! becomes the command (`docs/decisions/0032-what-the-linux-sandbox-needs.md`).
//!
//! # Landlock: the file system
//!
//! Every right of the version the harness counted on is handled, except
//! two. `ioctl` on a device file is left to the device's own permissions:
//! a device can be opened for writing only under a write root (`/dev/null`
//! aside), so a program that drives one (a GPU) needs its device among
//! `sandbox.write`. And the resolving of a Unix socket's path, which the
//! seccomp filter below settles on every kernel alike. Then:
//!
//! - reading and running are allowed beneath `/`, or beneath each read
//!   root, and everything beneath each write root, except where a
//!   terminal is: a root that holds one is split into its parts and the
//!   terminal left out, so that no terminal can be opened at any level
//!   ([`reach`]). Inside `/dev` only the devices a build needs are reached;
//! - `/dev/null` may be written and truncated, so that `> /dev/null` works;
//! - from version 6, the command's signals and its connections to abstract
//!   Unix sockets stay inside the sandbox.
//!
//! The rights are asked for as a hard requirement: if the kernel cannot
//! give every one of them, nothing is applied in part and the command does
//! not run. A root that does not exist is skipped: a grant that is not made
//! only narrows.
//!
//! # seccomp: what Landlock does not cover
//!
//! Filters ([`filter`]) refuse, with `EPERM`:
//!
//! - with the network off, `socket` for every family but netlink, and
//!   netlink for every protocol but the route one: no TCP, no UDP,
//!   loopback included, no raw socket, and no Unix socket, so no D-Bus, no
//!   SSH agent and no Docker socket. `socketpair` stays, so a command's own
//!   processes can still talk to each other;
//! - with the network on, `socket` for every family but the internet's
//!   and netlink's route protocol: still no Unix socket (the session bus,
//!   an agent or the Docker socket would let a command out of the sandbox
//!   whatever the network setting), no virtual machine's socket to its
//!   host, no raw or packet socket;
//! - `io_uring`, which can open a socket without the `socket` call;
//! - a new user namespace (`unshare` and `clone` with `CLONE_NEWUSER`);
//! - the kernel's keyrings, `bpf`, `perf_event_open` and `userfaultfd`;
//! - a file's owner and extended attributes, by every call that sets them;
//!   a file's attribute flags, generation and fs-verity through `ioctl`;
//!   a lease on a file;
//! - System V IPC, unless the policy allows it (`sandbox.sysv_ipc`);
//! - the priority, affinity, scheduling, I/O priority and limits of a
//!   process other than the command's own;
//! - pushing characters into a terminal's input (`TIOCSTI`, `TIOCLINUX`);
//! - every call numbered above the highest the list was reviewed against,
//!   so that a newer kernel's calls fail closed.
//!
//! `clone3` is answered with `ENOSYS` and `setsid` as done without doing
//! it. Tracing other processes is left to Landlock, which keeps it inside
//! the sandbox.

#![allow(
    clippy::disallowed_methods,
    reason = "the launcher is a process of its own, with one thread and no runtime: it looks at \
              the roots it is about to grant before it becomes the command"
)]

use std::path::Path;

use landlock::{
    ABI, Access, AccessFs, BitFlags, CompatLevel, Compatible, PathBeneath, Ruleset, RulesetAttr,
    RulesetCreatedAttr, RulesetStatus, Scope,
};

use crate::policy::{Policy, Reach};

mod filter;
mod reach;

use reach::{Grant, Origin};

/// Confines this process, and everything it will start, by `policy`.
///
/// # Errors
///
/// With what could not be applied. Nothing is half-applied that the
/// caller could mistake for a sandbox: on an error the caller does not run
/// the command.
pub(crate) fn apply(policy: &Policy) -> Result<(), String> {
    landlock(policy).map_err(|error| format!("Landlock: {error}"))?;
    filter::apply(policy, std::process::id()).map_err(|error| format!("seccomp: {error}"))?;
    Ok(())
}

/// The Landlock version the harness counted on, as the library names it.
fn abi(version: u8) -> Result<ABI, String> {
    Ok(match version {
        3 => ABI::V3,
        4 => ABI::V4,
        5 => ABI::V5,
        6 => ABI::V6,
        7 => ABI::V7,
        8 => ABI::V8,
        9 => ABI::V9,
        other => {
            return Err(format!(
                "version {other} is not one the sandbox enforces with"
            ));
        }
    })
}

fn landlock(policy: &Policy) -> Result<(), String> {
    let abi = abi(policy.landlock)?;
    let mut handled = AccessFs::from_all(abi);
    handled.remove(AccessFs::IoctlDev);
    handled.remove(AccessFs::ResolveUnix);
    let read = AccessFs::from_read(abi) & handled;

    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(handled)
        .map_err(|error| error.to_string())?;
    if abi >= ABI::V6 {
        ruleset = ruleset
            .scope(Scope::from_all(abi))
            .map_err(|error| error.to_string())?;
    }
    let mut created = ruleset.create().map_err(|error| error.to_string())?;

    // Read before anything is granted: a terminal's file system mounted
    // anywhere is left out, and a table not read could hide one.
    let table = std::fs::read("/proc/self/mountinfo")
        .map_err(|error| format!("the mount table could not be read: {error}"))?;
    let closed = reach::closed(&reach::mounts(&table)?);
    let all = [std::path::PathBuf::from("/")];
    let read_roots: &[std::path::PathBuf] = match &policy.read {
        Reach::All => &all,
        Reach::Only(roots) => roots,
    };
    let roots = read_roots
        .iter()
        .map(|root| (root, read))
        .chain(policy.write.iter().map(|root| (root, handled)));
    for (root, access) in roots {
        for (planned, origin) in reach::plan(root, &closed, &mut listing, &is_terminal_device) {
            let (path, access) = match &planned {
                Grant::Whole(path) => (path, access),
                Grant::ListOnly(path) => (path, access & AccessFs::ReadDir),
            };
            created = grant(created, path, access, abi, origin)?;
        }
    }
    let null = (AccessFs::ReadFile | AccessFs::WriteFile | AccessFs::Truncate) & handled;
    created = grant(created, Path::new("/dev/null"), null, abi, Origin::Found)?;

    let status = created.restrict_self().map_err(|error| error.to_string())?;
    if status.ruleset != RulesetStatus::FullyEnforced {
        return Err(format!(
            "the kernel enforced the rules only as {:?}",
            status.ruleset
        ));
    }
    if !status.no_new_privs {
        return Err("the process could not be kept from gaining privileges".to_owned());
    }
    Ok(())
}

/// Adds a rule that allows `access` beneath `root`. A root that is not
/// there is skipped; a file is given the rights that apply to a file.
///
/// The root is opened with no symbolic link resolved on the way to it, so
/// that a root, or any directory on the way to it, that a confined command
/// replaced with a link since the harness resolved the roots is refused,
/// not followed to wherever it leads (finding 6 of the third review of
/// step 26). The harness resolves the roots once, when the session's
/// policy is made (`cineris-core`'s `policy_of`), so a link the user set up
/// on purpose is already followed then and its real path is what is
/// granted here; only a link that appeared since is refused.
///
/// A path the plan found rather than the policy named (a child of a split
/// root, a build device) that is a link is skipped: Landlock judges an open
/// by where a link leads, which the plan grants or not on its own.
fn grant(
    created: landlock::RulesetCreated,
    root: &Path,
    access: BitFlags<AccessFs>,
    abi: ABI,
    origin: Origin,
) -> Result<landlock::RulesetCreated, String> {
    let Ok(metadata) = std::fs::symlink_metadata(root) else {
        // Not there at all: nothing to grant. A grant not made only
        // narrows.
        return Ok(created);
    };
    if access.is_empty() || (origin == Origin::Found && metadata.is_symlink()) {
        return Ok(created);
    }
    // A symbolic link, on the way to the root or as the root itself, is for
    // the open to refuse, not for this to judge: a file gets the rights a
    // file may have.
    let access = if metadata.is_dir() {
        access
    } else {
        access & AccessFs::from_file(abi)
    };
    let fd = match open_no_symlinks(root) {
        Ok(fd) => fd,
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) && origin == Origin::Found => {
            return Ok(created);
        }
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            // The root, or a directory on the way to it, is a link:
            // `openat2` refused to follow it. Either it was a real
            // directory, or was not there, when the harness resolved the
            // roots, and something replaced it since; or the root was
            // never resolved (an extension's write root, handed over as
            // named) and names a link. Fail closed.
            return Err(format!(
                "{}: a root, or a directory on the way to it, is a symbolic link, which the \
                 launcher never follows: it was made a link after the root was resolved, or the \
                 root was named through one",
                root.display()
            ));
        }
        // Gone between the look and the open: nothing to grant.
        Err(_) if std::fs::symlink_metadata(root).is_err() => return Ok(created),
        Err(error) => return Err(format!("{}: {error}", root.display())),
    };
    created
        .add_rule(PathBeneath::new(fd, access))
        .map_err(|error| format!("{}: {error}", root.display()))
}

/// The entries of a directory the plan splits, each with whether it is a
/// symbolic link. One that cannot be listed has nothing granted in it.
fn listing(path: &Path) -> reach::Listing {
    let Ok(entries) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| {
            let link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
            (entry.file_name(), link)
        })
        .collect()
}

/// Whether `path` is a character device that is a terminal: by its major
/// number, or by the class the kernel files it under (`/sys/dev/char/
/// MAJOR:MINOR/subsystem` leads to `tty`), which also knows a terminal
/// driver given a number of its own (Bluetooth's `rfcomm`, a USB gadget's
/// serial port).
fn is_terminal_device(path: &Path) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    std::fs::symlink_metadata(path).is_ok_and(|metadata| {
        let device = metadata.rdev();
        // The major and minor numbers, as glibc's `gnu_dev_major` and
        // `gnu_dev_minor` take them apart.
        let major = ((device >> 8) & 0xfff) | ((device >> 32) & !0xfff);
        let minor = (device & 0xff) | ((device >> 12) & !0xff);
        let class = std::fs::read_link(format!("/sys/dev/char/{major}:{minor}/subsystem"));
        metadata.file_type().is_char_device()
            && (reach::terminal_major(major)
                || class.is_ok_and(|class| class.file_name().is_some_and(|name| name == "tty")))
    })
}

/// Opens `path` as an `O_PATH` descriptor, refusing to follow a symbolic
/// link anywhere on the way to it or as its last component
/// (`RESOLVE_NO_SYMLINKS`), through `openat2` (Linux 5.6; every kernel the
/// sandbox enforces on has it). The descriptor is for Landlock to name the
/// tree by, never read or written.
#[allow(
    unsafe_code,
    reason = "decision 0030: the no-link open is only reachable through a system call; \
              cineris-sandbox is where such calls live"
)]
fn open_no_symlinks(path: &Path) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;

    let mut raw: Vec<u8> = path.as_os_str().as_bytes().to_vec();
    raw.push(0);
    // SAFETY: `open_how` is a plain C struct of integers; all-zero is its
    // documented empty form, which the fields below then fill.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    // `O_PATH` opens the node itself, for naming only; `O_CLOEXEC` so the
    // command does not inherit it. `O_DIRECTORY` is not set, so that a file
    // root (`/dev/null`) opens too.
    how.flags = (libc::O_PATH | libc::O_CLOEXEC) as u64;
    how.resolve = libc::RESOLVE_NO_SYMLINKS;
    // SAFETY: `openat2` takes a directory fd (`AT_FDCWD`, since the path is
    // absolute), a NUL-terminated path, a pointer to `open_how` and its
    // size. It returns a new descriptor or -1; the descriptor is owned at
    // once.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            libc::AT_FDCWD,
            raw.as_ptr(),
            std::ptr::addr_of!(how),
            std::mem::size_of::<libc::open_how>(),
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let fd = i32::try_from(fd).map_err(|_| std::io::Error::from(std::io::ErrorKind::Other))?;
    // SAFETY: `fd` was just returned by `openat2` and nothing else owns it.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

