//! Where Landlock's rules go: the policy's roots, with every terminal left
//! out (`docs/decisions/0032-what-the-linux-sandbox-needs.md`, the
//! amendment of the sandbox fixes).
//!
//! Landlock only allows: a rule grants a tree, and nothing inside a granted
//! tree can be taken back out of it. A rule on `/` would grant `/dev/pts`,
//! and with it every terminal of the user's, where a confined command could
//! read what the person types (the signed approvals' password, a `sudo`
//! password in another window). So a root that holds a terminal is not
//! granted whole: it is split into its children, each granted on its own,
//! down to the tree that holds the terminal, which is left out. What a
//! split root itself keeps is the listing of its directories (Landlock's
//! `ReadDir`, which opens no file), so that `ls /` still works.
//!
//! What holds a terminal:
//!
//! - **`/dev`.** Inside it only the devices a build needs are granted, when
//!   a root covers `/dev` ([`BUILD_DEVICES`]); a root named inside `/dev`
//!   (a GPU's device in `sandbox.write`) is granted as named, unless it is a
//!   terminal ([`is_terminal`]). `/dev/fd`, `/dev/stdin` and the like are
//!   links into `/proc/self/fd`, which Landlock follows to what they name.
//! - **Every mount of a terminal's file system elsewhere** ([`closed`]):
//!   each `devpts` mount, and each mount of the file system `/dev` is
//!   (a `/dev` bound into a chroot). Nothing inside one is granted.
//!
//! Not reached, and stated in the decision: a mount made after the plan
//! (a bind of `/dev` while a long-lived command runs), and a terminal's
//! node made with `mknod` outside `/dev` and outside every closed mount.
//!
//! A terminal reached through `/proc/<pid>/fd` is refused twice over:
//! Landlock judges an open by the path the file really has (`/dev/pts/N`),
//! and keeps a confined command from looking into a process outside its
//! sandbox at all, as it keeps it from tracing one.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// Where the system's devices are.
const DEV: &str = "/dev";

/// The devices a build needs, granted inside `/dev` when a root covers it,
/// with that root's rights (`/dev/null` is also always writable). Measured
/// with the build tools the sandbox must not break (the sandbox fixes'
/// record): cargo, npm, bun, git, pytest and make open no other device.
/// `/dev/fd`, `/dev/stdin`, `/dev/stdout` and `/dev/stderr` are links into
/// `/proc`, granted where they lead.
pub(super) const BUILD_DEVICES: [&str; 6] = ["null", "zero", "full", "random", "urandom", "shm"];

/// One line of `/proc/self/mountinfo`, as much of it as the plan needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mount {
    /// Where it is mounted.
    pub(super) point: PathBuf,
    /// The device of its file system, `major:minor` as the kernel writes it.
    pub(super) device: String,
    /// Its file system's type.
    pub(super) kind: String,
}

/// The mounts of `/proc/self/mountinfo`, as its bytes: a mount point is a
/// name of the file system's, which need not be UTF-8 (a FUSE mount on a
/// folder named in Latin-1), and the kernel escapes only a space, a tab, a
/// line break and a backslash in it. A line that is not understood is an
/// error: a mount not read could be a terminal's.
pub(super) fn mounts(table: &[u8]) -> Result<Vec<Mount>, String> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    table
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.trim_ascii().is_empty())
        .map(|line| {
            let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
            // id, parent, major:minor, root, mount point, options, optional
            // fields up to `-`, then the type.
            let dash = fields.iter().position(|field| *field == b"-");
            match (fields.get(2), fields.get(4), dash) {
                (Some(device), Some(point), Some(dash)) if dash >= 6 => Ok(Mount {
                    point: PathBuf::from(unescape(point)),
                    device: text(device),
                    kind: fields
                        .get(dash + 1)
                        .map(|kind| text(kind))
                        .unwrap_or_default(),
                }),
                _ => Err(format!(
                    "a line of the mount table is not understood: {}",
                    text(line)
                )),
            }
        })
        .collect()
}

/// A mount point as `mountinfo` writes it: a space, a tab, a line break
/// and a backslash as three octal digits after a backslash.
fn unescape(bytes: &[u8]) -> OsString {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let octal = bytes.get(at + 1..at + 4).filter(|digits| {
            bytes[at] == b'\\' && digits.iter().all(|d| (b'0'..=b'7').contains(d))
        });
        match octal {
            Some(digits) => {
                let value = digits
                    .iter()
                    .fold(0_u32, |value, digit| value * 8 + u32::from(digit - b'0'));
                out.push(u8::try_from(value).unwrap_or(b'?'));
                at += 4;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    os_string(out)
}

#[cfg(unix)]
fn os_string(bytes: Vec<u8>) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes)
}

#[cfg(not(unix))]
fn os_string(bytes: Vec<u8>) -> OsString {
    OsString::from(String::from_utf8_lossy(&bytes).into_owned())
}

/// The trees nothing is granted in: every `devpts` mount, and every mount
/// of `/dev`'s own file system other than `/dev` (when `/dev` is a mount of
/// its own: where it is a plain directory of `/`, its file system is `/`'s).
pub(super) fn closed(mounts: &[Mount]) -> Vec<PathBuf> {
    let dev = mounts
        .iter()
        .rev()
        .find(|mount| mount.point == Path::new(DEV))
        .map(|mount| mount.device.as_str());
    let mut closed: Vec<PathBuf> = mounts
        .iter()
        .filter(|mount| {
            mount.kind == "devpts"
                || (Some(mount.device.as_str()) == dev && mount.point != Path::new(DEV))
        })
        .map(|mount| normal(&mount.point))
        .collect();
    closed.sort();
    closed.dedup();
    closed
}

/// What one directory holds, for the split: each entry's name, and whether
/// it is a symbolic link.
pub(super) type Listing = Vec<(OsString, bool)>;

/// One grant of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Grant {
    /// The root's rights, beneath this path.
    Whole(PathBuf),
    /// Only the listing of directories, beneath this path: a root that was
    /// split.
    ListOnly(PathBuf),
}

/// Whether a path in the plan was named by the policy, or found by the
/// plan (a child of a split root, a build device). A named root that is a
/// link refuses the command; a found one is skipped, since Landlock follows
/// a link to where it leads and judges that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    Named,
    Found,
}

/// The grants that stand for `root`: itself, or, when it holds a terminal,
/// its parts without the terminals. `list` reads a directory; `terminal`
/// says whether a path inside `/dev` is a terminal's device.
pub(super) fn plan(
    root: &Path,
    closed: &[PathBuf],
    list: &mut dyn FnMut(&Path) -> Listing,
    terminal: &dyn Fn(&Path) -> bool,
) -> Vec<(Grant, Origin)> {
    let root = normal(root);
    let mut out = Vec::new();
    split(&root, Origin::Named, closed, list, terminal, &mut out);
    out
}

fn split(
    path: &Path,
    origin: Origin,
    closed: &[PathBuf],
    list: &mut dyn FnMut(&Path) -> Listing,
    terminal: &dyn Fn(&Path) -> bool,
    out: &mut Vec<(Grant, Origin)>,
) {
    let dev = Path::new(DEV);
    if closed.iter().any(|tree| path.starts_with(tree)) {
        return;
    }
    if path == dev {
        out.push((Grant::ListOnly(path.to_path_buf()), origin));
        for device in BUILD_DEVICES {
            out.push((Grant::Whole(dev.join(device)), Origin::Found));
        }
        return;
    }
    if path.starts_with(dev) {
        if !is_terminal(path, terminal) {
            out.push((Grant::Whole(path.to_path_buf()), origin));
        }
        return;
    }
    let holds = |tree: &Path| tree.starts_with(path) && tree != path;
    if !holds(dev) && !closed.iter().any(|tree| holds(tree)) {
        out.push((Grant::Whole(path.to_path_buf()), origin));
        return;
    }
    out.push((Grant::ListOnly(path.to_path_buf()), origin));
    for (name, link) in list(path) {
        if !link {
            split(&path.join(name), Origin::Found, closed, list, terminal, out);
        }
    }
}

/// Whether a path inside `/dev` is a terminal: anything under `pts`, a
/// name the kernel gives terminals (`tty…`, `ptmx`, `console`, `vcs…`,
/// `hvc…`), or a device `terminal` says is one.
fn is_terminal(path: &Path, terminal: &dyn Fn(&Path) -> bool) -> bool {
    let Ok(inside) = path.strip_prefix(DEV) else {
        return false;
    };
    let first = inside
        .components()
        .next()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .unwrap_or_default();
    first == "pts"
        || first == "ptmx"
        || first == "console"
        || ["tty", "vcs", "hvc"]
            .iter()
            .any(|start| first.starts_with(start))
        || terminal(path)
}

/// Whether a character device's major number is a terminal's, by the
/// kernel's list of devices (`Documentation/admin-guide/devices.txt`):
/// pseudo-terminals old and new (2, 3, 128 to 143), the virtual consoles,
/// serial ports and `/dev/tty`, `/dev/console` and `/dev/ptmx` (4, 5),
/// the consoles' memory (7), USB and other serial ports (166, 188, 204) and
/// hypervisor consoles (229).
pub(super) fn terminal_major(major: u64) -> bool {
    matches!(major, 2..=5 | 7 | 128..=143 | 166 | 188 | 204 | 229)
}

/// `path` with `.` and `..` taken out by their names alone. The launcher
/// opens every root with no link followed, so the names are the path: a
/// `..` cannot lead anywhere but its parent.
pub(super) fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn p(path: &str) -> PathBuf {
        PathBuf::from(path)
    }

    /// A file system of directories and links, for the plan to list.
    fn tree(dirs: &[(&str, &[&str])], links: &[&str]) -> BTreeMap<PathBuf, Listing> {
        dirs.iter()
            .map(|(dir, names)| {
                let listing = names
                    .iter()
                    .map(|name| {
                        let full = Path::new(dir).join(name);
                        (
                            OsString::from(*name),
                            links.iter().any(|link| Path::new(link) == full),
                        )
                    })
                    .collect();
                (p(dir), listing)
            })
            .collect()
    }

    fn planned(
        root: &str,
        closed: &[PathBuf],
        fs: &BTreeMap<PathBuf, Listing>,
        terminal: &dyn Fn(&Path) -> bool,
    ) -> Vec<(Grant, Origin)> {
        let mut list = |path: &Path| fs.get(path).cloned().unwrap_or_default();
        plan(Path::new(root), closed, &mut list, terminal)
    }

    fn whole(path: &str, origin: Origin) -> (Grant, Origin) {
        (Grant::Whole(p(path)), origin)
    }

    fn list_only(path: &str, origin: Origin) -> (Grant, Origin) {
        (Grant::ListOnly(p(path)), origin)
    }

    fn devices() -> Vec<(Grant, Origin)> {
        BUILD_DEVICES
            .iter()
            .map(|device| whole(&format!("/dev/{device}"), Origin::Found))
            .collect()
    }

    const NONE: &dyn Fn(&Path) -> bool = &|_| false;

    #[test]
    fn the_root_is_split_around_dev_and_its_links_are_left_to_where_they_lead() {
        let fs = tree(&[("/", &["bin", "dev", "home", "usr"])], &["/bin"]);
        let mut expected = vec![
            list_only("/", Origin::Named),
            list_only("/dev", Origin::Found),
        ];
        expected.extend(devices());
        expected.push(whole("/home", Origin::Found));
        expected.push(whole("/usr", Origin::Found));
        assert_eq!(planned("/", &[], &fs, NONE), expected);
    }

    #[test]
    fn a_root_that_holds_no_terminal_is_granted_as_it_is() {
        let fs = tree(&[("/", &["dev", "home"])], &[]);
        assert_eq!(
            planned("/srv/work", &[], &fs, NONE),
            vec![whole("/srv/work", Origin::Named)]
        );
        assert_eq!(
            planned("/home", &[], &fs, NONE),
            vec![whole("/home", Origin::Named)]
        );
    }

    #[test]
    fn a_root_inside_dev_is_granted_unless_it_is_a_terminal() {
        let fs = tree(&[], &[]);
        assert_eq!(
            planned("/dev/dri", &[], &fs, NONE),
            vec![whole("/dev/dri", Origin::Named)]
        );
        assert_eq!(
            planned("/dev/shm", &[], &fs, NONE),
            vec![whole("/dev/shm", Origin::Named)]
        );
        for terminal in [
            "/dev/pts",
            "/dev/pts/0",
            "/dev/pts/ptmx",
            "/dev/ptmx",
            "/dev/tty",
            "/dev/tty3",
            "/dev/ttyS0",
            "/dev/ttyUSB0",
            "/dev/console",
            "/dev/vcs1",
            "/dev/vcsa",
            "/dev/hvc0",
            "/dev/./pts/1",
            "/dev/dri/../pts/2",
        ] {
            assert_eq!(planned(terminal, &[], &fs, NONE), Vec::new(), "{terminal}");
        }
        // A device the caller knows to be a terminal by its number, under
        // a name of its own.
        let serial = |path: &Path| path == Path::new("/dev/modem");
        assert_eq!(planned("/dev/modem", &[], &fs, &serial), Vec::new());
    }

    #[test]
    fn dev_named_whole_gives_only_the_build_devices() {
        let fs = tree(&[("/dev", &["null", "pts", "tty", "dri"])], &[]);
        let mut expected = vec![list_only("/dev", Origin::Named)];
        expected.extend(devices());
        assert_eq!(planned("/dev", &[], &fs, NONE), expected);
        assert_eq!(planned("/dev/", &[], &fs, NONE), expected);
    }

    #[test]
    fn a_terminals_file_system_mounted_elsewhere_is_left_out_at_any_depth() {
        let fs = tree(
            &[
                ("/", &["dev", "srv"]),
                ("/srv", &["chroot", "data"]),
                ("/srv/chroot", &["dev", "etc"]),
                ("/srv/chroot/dev", &["pts", "null"]),
            ],
            &[],
        );
        let closed = [p("/srv/chroot/dev")];
        let mut expected = vec![
            list_only("/", Origin::Named),
            list_only("/dev", Origin::Found),
        ];
        expected.extend(devices());
        expected.extend([
            list_only("/srv", Origin::Found),
            list_only("/srv/chroot", Origin::Found),
            whole("/srv/chroot/etc", Origin::Found),
            whole("/srv/data", Origin::Found),
        ]);
        assert_eq!(planned("/", &closed, &fs, NONE), expected);
        // A root inside one is not granted at all.
        assert_eq!(
            planned("/srv/chroot/dev/pts", &closed, &fs, NONE),
            Vec::new()
        );
        assert_eq!(
            planned("/srv/chroot/dev/null", &closed, &fs, NONE),
            Vec::new()
        );
    }

    #[test]
    fn the_closed_trees_are_each_devpts_and_each_other_mount_of_devs_file_system() {
        let table = "\
24 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
25 24 0:7 / /dev rw,nosuid shared:2 - devtmpfs devtmpfs rw,mode=755
26 25 0:28 / /dev/pts rw,nosuid,noexec,relatime shared:4 - devpts devpts rw,gid=5,mode=600
27 25 0:27 / /dev/shm rw,nosuid,nodev shared:3 - tmpfs tmpfs rw
28 24 0:7 / /srv/jail\\040one/dev rw,nosuid master:2 - devtmpfs devtmpfs rw,mode=755
29 24 0:44 / /srv/other/pts rw shared:9 - devpts devpts rw,newinstance
30 24 0:45 / /tmp rw shared:10 - tmpfs tmpfs rw
";
        let mounts = mounts(table.as_bytes()).unwrap();
        assert_eq!(mounts[4].point, p("/srv/jail one/dev"));
        assert_eq!(
            closed(&mounts),
            vec![p("/dev/pts"), p("/srv/jail one/dev"), p("/srv/other/pts")]
        );
    }

    #[test]
    fn where_dev_is_no_mount_of_its_own_the_roots_file_system_is_not_closed() {
        let table = "\
24 1 259:2 / / rw,relatime shared:1 - ext4 /dev/sda1 rw
26 24 0:28 / /dev/pts rw - devpts devpts rw
";
        assert_eq!(
            closed(&mounts(table.as_bytes()).unwrap()),
            vec![p("/dev/pts")]
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_mount_point_not_in_utf8_is_read_as_its_bytes() {
        use std::os::unix::ffi::OsStrExt;
        let table = b"24 1 259:2 / / rw shared:1 - ext4 /dev/sda1 rw\n\
31 24 0:50 / /media/caf\xe9\\040key rw shared:11 - fuse.sshfs host: rw\n\
32 24 0:51 / /mnt/x\xff/dev rw shared:12 - devpts devpts rw\n";
        let mounts = mounts(table).unwrap();
        assert_eq!(
            mounts[1].point.as_os_str().as_bytes(),
            b"/media/caf\xe9 key"
        );
        assert_eq!(
            closed(&mounts)
                .iter()
                .map(|path| path.as_os_str().as_bytes().to_vec())
                .collect::<Vec<_>>(),
            vec![b"/mnt/x\xff/dev".to_vec()]
        );
    }

    #[test]
    fn a_mount_table_line_not_understood_is_an_error() {
        assert!(mounts(b"24 1 259:2 / /\n").is_err());
        assert!(mounts(b"").unwrap().is_empty());
    }

    #[test]
    fn the_terminals_majors_are_known_and_the_build_devices_are_not_among_them() {
        // /dev/null, /dev/zero, /dev/full, /dev/random, /dev/urandom are
        // major 1; a GPU's render node 226.
        assert!(!terminal_major(1));
        assert!(!terminal_major(226));
        for major in [4, 5, 136, 143, 188] {
            assert!(terminal_major(major), "{major}");
        }
    }
}
