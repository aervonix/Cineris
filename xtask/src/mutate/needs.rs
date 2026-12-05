//! What a break needs of the machine it is judged on (`needs:` in a list,
//! `--needs` with `--break`), and the probes that say whether this machine
//! has it.
//!
//! Some breaks cannot be judged everywhere: the code they break never runs
//! on a kernel without Landlock's signal scope, or the one test that
//! catches them skips where no mount namespace can be made. Run there, such
//! a break would be reported NOT CAUGHT, which reads as a hole in the tests
//! when it is the machine. A break whose needs are not met here is not
//! built or run: it is reported as **not judged here**, with the need and
//! why it is not met, counted apart, and neither a pass nor a failure.
//!
//! # The needs
//!
//! - `user-namespaces`: an unprivileged user can make a user namespace.
//!   Probed as the sandbox's test of it decides to run
//!   (`confined::sys_a_new_user_namespace_is_refused`): `unshare --user true`
//!   in a child process, never in xtask's own. No switch of the kernel is
//!   read first: Ubuntu's `unshare` has an AppArmor profile of its own, so
//!   what the program does is the answer. Linux only.
//! - `mount-namespaces`: an unprivileged user can make a user namespace with
//!   a mount namespace in it, as the sandbox's bind test does
//!   (`confined::sys_a_bind_of_dev_elsewhere_is_left_out`): `unshare -Urm
//!   true`, in a child process. Where it fails, the switches that hold such
//!   namespaces back are read to say why:
//!   `kernel.apparmor_restrict_unprivileged_userns` (Ubuntu 24.04's
//!   AppArmor), `kernel.unprivileged_userns_clone` and
//!   `user.max_user_namespaces`. Linux only.
//! - `landlock>=N`: the kernel's Landlock ABI is N or newer. Read as the
//!   sandbox reads it: the `landlock_create_ruleset` system call (444 on
//!   every architecture) with no attributes and the
//!   `LANDLOCK_CREATE_RULESET_VERSION` flag. **xtask has no unsafe code and
//!   no libc** (the workspace denies `unsafe_code` outside the crates that
//!   own the system's interfaces), so the call is made by `python3 -I`
//!   through `ctypes`, in a child process. **Without `python3` the need is
//!   not met**, and a break that has it is not judged here. A failure to ask
//!   (no `python3`, an exit that is not 0, an answer that cannot be read, a
//!   negative answer) is never read as met: `EOPNOTSUPP` is Landlock turned
//!   off, `ENOSYS` a kernel without it. Linux only.
//! - `btrfs`: the file system the tests write their scratch folders on is
//!   btrfs (`stat -f -c %T`): the folder `CINERIS_TEST_TMPDIR` names, alone,
//!   when it is set, as `mutate` passes it on to the tests; otherwise
//!   `mutate`'s own scratch directory, where the jobs' build directories and
//!   their tests' folders are, the temporary directory and the tree. A
//!   folder not made yet is asked of through the nearest one that is. Linux
//!   only.
//! - `windows-admin`: the process is elevated (`net session` exits 0).
//!   Windows only.
//! - `sudo-on-runner`: where the tests take root to make a namespace
//!   (`GITHUB_ACTIONS` is `true`, or `CINERIS_TEST_ROOT_NAMESPACE` is `1`,
//!   as the sandbox's tests read them), `sudo -n true` succeeds and
//!   `setpriv --version` runs, as the bind test asks of both before it takes
//!   root. `sudo -n` can succeed on credentials cached for a while and fail
//!   when the test asks later: the test then skips, and the break is NOT
//!   CAUGHT by a skip the probe could not see.
//!
//! A `needs:` value is the needs separated by commas, all of which must be
//! met. One of them may be alternatives separated by `|`, any of which
//! meets it: `mount-namespaces | sudo-on-runner` is a mount namespace made
//! either way.
//!
//! Each probe runs at most once in a run, and only when a chosen break needs
//! it.
//!
//! # The seam
//!
//! [`OVERRIDE`] (`CINERIS_NEEDS_OVERRIDE`) gives probes' answers in their
//! place: `landlock=4,user-namespaces=no,btrfs=yes`. `landlock=N` is the
//! ABI (0: none); the others are `yes` or `no`. A probe it does not name
//! runs. A value it cannot read stops the run, naming it. The tests use the
//! same text through [`Probes::with_override`], and run no probe.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::Result;

/// The variable that gives probes' answers in their place.
pub(crate) const OVERRIDE: &str = "CINERIS_NEEDS_OVERRIDE";

/// One thing a break may need of the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Need {
    UserNamespaces,
    MountNamespaces,
    /// The kernel's Landlock ABI is this or newer.
    Landlock(u32),
    Btrfs,
    WindowsAdmin,
    SudoOnRunner,
}

/// The words a list writes, for an error. `landlock>=N` stands for every N.
pub(crate) const WORDS: &str = "`user-namespaces`, `mount-namespaces`, `landlock>=N` (N a number), \
                                 `btrfs`, `windows-admin`, `sudo-on-runner`";

impl Need {
    /// Reads one word of a `needs:` value.
    pub(crate) fn parse(word: &str) -> Option<Self> {
        match word {
            "user-namespaces" => Some(Self::UserNamespaces),
            "mount-namespaces" => Some(Self::MountNamespaces),
            "btrfs" => Some(Self::Btrfs),
            "windows-admin" => Some(Self::WindowsAdmin),
            "sudo-on-runner" => Some(Self::SudoOnRunner),
            _ => {
                let number = word.strip_prefix("landlock>=")?;
                if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                number
                    .parse()
                    .ok()
                    .filter(|abi| *abi > 0)
                    .map(Self::Landlock)
            }
        }
    }

    /// The word a list writes.
    pub(crate) fn word(self) -> String {
        match self {
            Self::UserNamespaces => "user-namespaces".to_owned(),
            Self::MountNamespaces => "mount-namespaces".to_owned(),
            Self::Landlock(abi) => format!("landlock>={abi}"),
            Self::Btrfs => "btrfs".to_owned(),
            Self::WindowsAdmin => "windows-admin".to_owned(),
            Self::SudoOnRunner => "sudo-on-runner".to_owned(),
        }
    }
}

/// One entry of `needs:`: met when any of its needs is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AnyOf(pub(crate) Vec<Need>);

impl AnyOf {
    /// As a list writes it: `user-namespaces | sudo-on-runner`.
    pub(crate) fn word(&self) -> String {
        self.0
            .iter()
            .map(|need| need.word())
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

/// Reads a `needs:` value: entries separated by commas or lines, each one
/// or more needs separated by `|`. An error says what is wrong, without the
/// place, which the caller adds.
pub(crate) fn parse(value: &str) -> std::result::Result<Vec<AnyOf>, String> {
    let mut entries = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for entry in value.split([',', '\n']) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let mut any = Vec::new();
        for word in entry.split('|') {
            let word = word.trim();
            let Some(need) = Need::parse(word) else {
                return Err(format!(
                    "`{word}` is not a need. The needs are: {WORDS}; alternatives are separated \
                     by `|`"
                ));
            };
            let word = need.word();
            let kind = kind(need);
            if seen.contains(&kind) {
                return Err(format!("`{word}` is given twice"));
            }
            seen.push(kind);
            any.push(need);
        }
        entries.push(AnyOf(any));
    }
    if entries.is_empty() {
        return Err(format!("`needs:` is empty. The needs are: {WORDS}"));
    }
    Ok(entries)
}

/// A need's kind, so that `landlock>=4` and `landlock>=6` count as one.
fn kind(need: Need) -> String {
    match need {
        Need::Landlock(_) => "landlock".to_owned(),
        other => other.word(),
    }
}

/// `needs` as a list writes it, for a break's definition and a share's
/// record: `landlock>=6, user-namespaces | sudo-on-runner`.
pub(crate) fn words(needs: &[AnyOf]) -> String {
    needs.iter().map(AnyOf::word).collect::<Vec<_>>().join(", ")
}

/// What a probe found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Met,
    /// Not met, and why.
    NotMet(String),
}

/// The probes of one run: each asked at most once, and an override's
/// answers in place of those it names.
#[derive(Debug, Default)]
pub(crate) struct Probes {
    /// The kernel's Landlock ABI, or why it is not known: the override's,
    /// or the probe's once it has run.
    landlock: Option<std::result::Result<u32, String>>,
    /// The other probes' answers, by the need's word.
    answers: BTreeMap<String, Answer>,
    /// Whether the probes may be run: false in a test, where a probe the
    /// override does not name is not met.
    live: bool,
}

impl Probes {
    /// The probes of a run, with [`OVERRIDE`]'s answers when it is set.
    pub(crate) fn from_environment() -> Result<Self> {
        let given = std::env::var(OVERRIDE).ok();
        let mut probes = Self::with_override(given.as_deref().unwrap_or(""))
            .map_err(|why| format!("{OVERRIDE}: {why}"))?;
        probes.live = true;
        Ok(probes)
    }

    /// Probes whose answers are `text`'s (the override's format), which run
    /// nothing: a need `text` does not name is not met.
    pub(crate) fn with_override(text: &str) -> Result<Self> {
        let mut probes = Self::default();
        for item in text.split(',') {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            let Some((key, value)) = item.split_once('=') else {
                return Err(format!(
                    "`{item}` is not `name=value` (`landlock=4`, `user-namespaces=no`)"
                ));
            };
            let (key, value) = (key.trim(), value.trim());
            let said = || format!("set by {OVERRIDE}");
            if key == "landlock" {
                let abi: u32 = value.parse().map_err(|_| {
                    format!("`landlock={value}`: the ABI is a number (0: no Landlock)")
                })?;
                probes.landlock = Some(if abi == 0 {
                    Err(format!("no Landlock ({})", said()))
                } else {
                    Ok(abi)
                });
                continue;
            }
            if !matches!(
                key,
                "user-namespaces"
                    | "mount-namespaces"
                    | "btrfs"
                    | "windows-admin"
                    | "sudo-on-runner"
            ) {
                return Err(format!(
                    "`{key}` is not a probe: say `landlock`, `user-namespaces`, `mount-namespaces`, `btrfs`, \
                     `windows-admin` or `sudo-on-runner`"
                ));
            }
            let answer = match value {
                "yes" => Answer::Met,
                "no" => Answer::NotMet(format!("no ({})", said())),
                other => {
                    return Err(format!("`{key}={other}`: say `yes` or `no`"));
                }
            };
            probes.answers.insert(key.to_owned(), answer);
        }
        Ok(probes)
    }

    /// Whether `need` is met here, asking its probe the first time.
    pub(crate) fn answer(&mut self, need: Need) -> Answer {
        if let Need::Landlock(wanted) = need {
            let live = self.live;
            let abi = self.landlock.get_or_insert_with(|| {
                if live {
                    landlock_abi()
                } else {
                    Err("not probed in a test".to_owned())
                }
            });
            return match abi {
                Ok(abi) if *abi >= wanted => Answer::Met,
                Ok(abi) => Answer::NotMet(format!("the kernel has Landlock ABI {abi}")),
                Err(why) => Answer::NotMet(why.clone()),
            };
        }
        let key = need.word();
        if let Some(answer) = self.answers.get(&key) {
            return answer.clone();
        }
        let answer = if self.live {
            probe(need)
        } else {
            Answer::NotMet("not probed in a test".to_owned())
        };
        self.answers.insert(key, answer.clone());
        answer
    }

    /// What `needs` lacks here: each entry none of whose needs is met, with
    /// why. Empty: every need is met.
    pub(crate) fn unmet(&mut self, needs: &[AnyOf]) -> Vec<(String, String)> {
        let mut unmet = Vec::new();
        for entry in needs {
            let mut whys = Vec::new();
            for need in &entry.0 {
                match self.answer(*need) {
                    Answer::Met => {
                        whys.clear();
                        break;
                    }
                    Answer::NotMet(why) => whys.push(why),
                }
            }
            if !whys.is_empty() {
                unmet.push((entry.word(), whys.join("; ")));
            }
        }
        unmet
    }
}

/// The text said of a break whose needs `unmet` are not met here:
/// `needs landlock>=6 (the kernel has Landlock ABI 4)`.
pub(crate) fn said(unmet: &[(String, String)]) -> String {
    unmet
        .iter()
        .map(|(need, why)| format!("needs {need} ({why})"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A hosted runner of the `try` workflow, by its `os` input, and what it
/// has, as measured (`docs/steps/sandbox-fixes/answered.md`): `ubuntu-24.04`
/// (Linux 7.0, Landlock 8; a user namespace may be made, as the sandbox's
/// tests assert on CI, but AppArmor holds a mount namespace in it back;
/// `sudo` with no password, and `setpriv`); `ubuntu-22.04` (Linux 6.8,
/// Landlock 4, user and mount namespaces allowed, `sudo` with no password);
/// the Windows runner, whose user is an administrator.
const RUNNERS: [(&str, &str); 3] = [
    ("linux", "ubuntu-24.04"),
    ("linux-22.04", "ubuntu-22.04"),
    ("windows", "the hosted Windows runner"),
];

/// Whether the runner whose `os` input is `os` has `need`.
fn runner_has(os: &str, need: Need) -> bool {
    match (os, need) {
        ("linux", Need::Landlock(abi)) => abi <= 8,
        ("linux-22.04", Need::Landlock(abi)) => abi <= 4,
        ("linux-22.04", Need::MountNamespaces)
        | ("linux" | "linux-22.04", Need::UserNamespaces | Need::SudoOnRunner)
        | ("windows", Need::WindowsAdmin) => true,
        _ => false,
    }
}

/// Where a break that needs `needs` can be judged: the `try` command that
/// runs it (`id`) on the first hosted runner that has every need, or what
/// machine it needs when none has.
pub(crate) fn where_to_judge(id: &str, needs: &[AnyOf]) -> String {
    let runner = RUNNERS.iter().find(|(os, _)| {
        needs
            .iter()
            .all(|entry| entry.0.iter().any(|need| runner_has(os, *need)))
    });
    match runner {
        Some((os, name)) => format!(
            "on {name}: `gh workflow run try --ref <branch> -f os={os} -f command=\"mutate {id}\"`"
        ),
        None => format!(
            "on a machine that has {}: no hosted runner does",
            words(needs)
        ),
    }
}

/// The probe of every need but Landlock's, run.
fn probe(need: Need) -> Answer {
    match need {
        Need::UserNamespaces => user_namespaces(&mut run),
        Need::MountNamespaces => mount_namespaces(&mut run),
        Need::Btrfs => btrfs(&mut run),
        Need::WindowsAdmin => windows_admin(),
        Need::SudoOnRunner => sudo_on_runner(|name| std::env::var(name).ok(), &mut run),
        Need::Landlock(_) => Answer::NotMet("asked of the wrong probe".to_owned()),
    }
}

/// What a command printed and how it ended (whether it succeeded, its
/// output and its error output), or why it could not be run.
type Ran = std::result::Result<(bool, String, String), String>;

/// What a command printed and how it ended, or why it could not be run.
fn run(program: &str, arguments: &[&str]) -> Ran {
    let output = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                format!("`{program}` is not installed")
            } else {
                format!("could not run `{program}`: {error}")
            }
        })?;
    Ok((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

/// The first line of what a command said on its error output, for a reason.
fn first_line(text: &str) -> &str {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
}

/// The script `python3` runs to ask the kernel its Landlock ABI: the call's
/// answer and `errno`, on one line.
const LANDLOCK_SCRIPT: &str = "\
import ctypes
libc = ctypes.CDLL(None, use_errno=True)
libc.syscall.restype = ctypes.c_long
answer = libc.syscall(ctypes.c_long(444), None, ctypes.c_size_t(0), ctypes.c_uint(1))
print(answer, ctypes.get_errno())
";

/// The kernel's Landlock ABI, asked through `python3` (see the module's
/// description), or why it is not known. Linux only.
fn landlock_abi() -> std::result::Result<u32, String> {
    if !cfg!(target_os = "linux") {
        return Err("Landlock is Linux's".to_owned());
    }
    let (ok, out, err) = run("python3", &["-I", "-c", LANDLOCK_SCRIPT])
        .map_err(|why| format!("could not ask the kernel: {why}"))?;
    if !ok {
        return Err(format!(
            "could not ask the kernel: python3 failed: {}",
            first_line(&err)
        ));
    }
    read_landlock_answer(&out)
}

/// `ENOSYS` and `EOPNOTSUPP`, as Linux numbers them.
const ENOSYS: i64 = 38;
const EOPNOTSUPP: i64 = 95;

/// Reads the Landlock script's line: `<answer> <errno>`.
pub(crate) fn read_landlock_answer(text: &str) -> std::result::Result<u32, String> {
    let unreadable = || {
        format!(
            "could not read the kernel's answer from python3: `{}`",
            text.trim()
        )
    };
    let mut words = text.split_whitespace();
    let (Some(answer), Some(errno), None) = (words.next(), words.next(), words.next()) else {
        return Err(unreadable());
    };
    let answer: i64 = answer.parse().map_err(|_| unreadable())?;
    let errno: i64 = errno.parse().map_err(|_| unreadable())?;
    if answer > 0 {
        return u32::try_from(answer).map_err(|_| unreadable());
    }
    Err(match (answer, errno) {
        (-1, ENOSYS) => "the kernel has no Landlock (ENOSYS)".to_owned(),
        (-1, EOPNOTSUPP) => "Landlock is turned off in this kernel (EOPNOTSUPP)".to_owned(),
        (-1, errno) => format!("the kernel refused to say its Landlock ABI (errno {errno})"),
        _ => unreadable(),
    })
}

/// Whether an unprivileged user may make a user namespace: whether
/// `unshare --user true` succeeds, as the sandbox's test of it asks before
/// it runs (`run` runs a command).
pub(crate) fn user_namespaces(run: &mut dyn FnMut(&str, &[&str]) -> Ran) -> Answer {
    if !cfg!(target_os = "linux") {
        return Answer::NotMet("user namespaces are Linux's".to_owned());
    }
    match run("unshare", &["--user", "true"]) {
        Ok((true, _, _)) => Answer::Met,
        Ok((false, _, err)) => Answer::NotMet(format!(
            "`unshare --user true` failed: {}",
            first_line(&err)
        )),
        Err(why) => Answer::NotMet(format!("cannot try one: {why}")),
    }
}

/// Whether an unprivileged user may make a user namespace with a mount
/// namespace in it: whether `unshare -Urm true` succeeds, as the sandbox's
/// bind test asks. Where it does not, the kernel's switches say why, when
/// one of them is the reason.
pub(crate) fn mount_namespaces(run: &mut dyn FnMut(&str, &[&str]) -> Ran) -> Answer {
    if !cfg!(target_os = "linux") {
        return Answer::NotMet("mount namespaces are Linux's".to_owned());
    }
    let failed = match run("unshare", &["-Urm", "true"]) {
        Ok((true, _, _)) => return Answer::Met,
        Ok((false, _, err)) => format!("`unshare -Urm true` failed: {}", first_line(&err)),
        Err(why) => return Answer::NotMet(format!("cannot try one: {why}")),
    };
    let read = |path: &str| {
        std::fs::read_to_string(path)
            .ok()
            .map(|text| text.trim().to_owned())
    };
    match held_back(
        read("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").as_deref(),
        read("/proc/sys/kernel/unprivileged_userns_clone").as_deref(),
        read("/proc/sys/user/max_user_namespaces").as_deref(),
    ) {
        Some(why) => Answer::NotMet(format!("{failed}; {why}")),
        None => Answer::NotMet(failed),
    }
}

/// Why the kernel's switches hold unprivileged user namespaces back, from
/// their values (none where the file is not there).
pub(crate) fn held_back(
    apparmor: Option<&str>,
    clone: Option<&str>,
    most: Option<&str>,
) -> Option<String> {
    if apparmor == Some("1") {
        return Some(
            "AppArmor holds unprivileged user namespaces back \
             (kernel.apparmor_restrict_unprivileged_userns = 1)"
                .to_owned(),
        );
    }
    if clone == Some("0") {
        return Some("kernel.unprivileged_userns_clone is 0".to_owned());
    }
    if most == Some("0") {
        return Some("user.max_user_namespaces is 0".to_owned());
    }
    None
}

/// The folders whose file system decides `btrfs`: the one the tests'
/// `CINERIS_TEST_TMPDIR` names, alone, when it is set (not empty), as
/// `mutate` passes it on to them; otherwise `scratch` (`mutate`'s scratch
/// directory, where the jobs' build directories, and in them their tests'
/// folders, are, when it is known), the temporary directory and the tree.
pub(crate) fn btrfs_places(
    tests_base: Option<&std::ffi::OsStr>,
    scratch: Option<&Path>,
    temporary: &Path,
    tree: &Path,
) -> Vec<PathBuf> {
    if let Some(base) = tests_base.filter(|base| !base.is_empty()) {
        return vec![std::path::absolute(base).unwrap_or_else(|_| PathBuf::from(base))];
    }
    scratch
        .into_iter()
        .chain([temporary, tree])
        .map(Path::to_path_buf)
        .collect()
}

/// `place`, or the nearest folder above it that is there: what a file
/// system is asked of for a folder not made yet.
fn nearest_there(place: &Path) -> PathBuf {
    place
        .ancestors()
        .find(|folder| folder.exists())
        .unwrap_or(place)
        .to_path_buf()
}

/// Whether the tests write their scratch folders on btrfs
/// ([`btrfs_places`]).
fn btrfs(run: &mut dyn FnMut(&str, &[&str]) -> Ran) -> Answer {
    if !cfg!(target_os = "linux") {
        return Answer::NotMet("btrfs is probed on Linux only".to_owned());
    }
    let tree = crate::workspace::root();
    let scratch = crate::workspace::metadata(&tree)
        .ok()
        .map(|metadata| metadata.target_directory.join("mutate"));
    let places = btrfs_places(
        std::env::var_os("CINERIS_TEST_TMPDIR").as_deref(),
        scratch.as_deref(),
        &std::env::temp_dir(),
        &tree,
    );
    let mut found = Vec::new();
    for place in places {
        let shown = nearest_there(&place).display().to_string();
        match run("stat", &["-f", "-c", "%T", &shown]) {
            Ok((true, out, _)) if is_btrfs(&out) => return Answer::Met,
            Ok((true, out, _)) => found.push(format!("{shown} is on {}", out.trim())),
            Ok((false, _, err)) => {
                found.push(format!("`stat -f {shown}` failed: {}", first_line(&err)))
            }
            Err(why) => return Answer::NotMet(format!("cannot tell: {why}")),
        }
    }
    Answer::NotMet(found.join("; "))
}

/// Whether `stat -f -c %T`'s answer is btrfs.
pub(crate) fn is_btrfs(answer: &str) -> bool {
    answer.trim() == "btrfs"
}

/// Whether the process is elevated: `net session` exits 0 only then.
fn windows_admin() -> Answer {
    if !cfg!(windows) {
        return Answer::NotMet("not Windows".to_owned());
    }
    match run("net", &["session"]) {
        Ok((true, _, _)) => Answer::Met,
        Ok((false, _, _)) => Answer::NotMet("the process is not elevated".to_owned()),
        Err(why) => Answer::NotMet(format!("cannot tell: {why}")),
    }
}

/// Whether the tests take root here to make a namespace, as the bind test
/// does: where `variable` says so, `sudo` asks for no password, and
/// `setpriv` is there (`run` runs a command).
pub(crate) fn sudo_on_runner(
    variable: impl Fn(&str) -> Option<String>,
    run: &mut dyn FnMut(&str, &[&str]) -> Ran,
) -> Answer {
    let is = |name: &str, wanted: &str| variable(name).is_some_and(|value| value == wanted);
    if !is("GITHUB_ACTIONS", "true") && !is("CINERIS_TEST_ROOT_NAMESPACE", "1") {
        return Answer::NotMet(
            "the tests take no root here (`GITHUB_ACTIONS` is not `true`, and \
             `CINERIS_TEST_ROOT_NAMESPACE` not `1`)"
                .to_owned(),
        );
    }
    match run("sudo", &["-n", "true"]) {
        Ok((true, _, _)) => {}
        Ok((false, _, err)) => {
            return Answer::NotMet(format!("`sudo -n true` failed: {}", first_line(&err)));
        }
        Err(why) => return Answer::NotMet(why),
    }
    match run("setpriv", &["--version"]) {
        Ok((true, _, _)) => Answer::Met,
        Ok((false, _, err)) => {
            Answer::NotMet(format!("`setpriv --version` failed: {}", first_line(&err)))
        }
        Err(why) => Answer::NotMet(why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_needs_value_is_read_with_its_alternatives_and_refuses_what_it_does_not_know() {
        assert_eq!(
            parse("landlock>=6, user-namespaces | sudo-on-runner").unwrap(),
            [
                AnyOf(vec![Need::Landlock(6)]),
                AnyOf(vec![Need::UserNamespaces, Need::SudoOnRunner]),
            ]
        );
        assert_eq!(
            parse("btrfs\nwindows-admin").unwrap(),
            [AnyOf(vec![Need::Btrfs]), AnyOf(vec![Need::WindowsAdmin])]
        );
        for wrong in [
            "landlock>=",
            "landlock>=x",
            "landlock>=0",
            "landlock>=+6",
            "Btrfs",
            "root",
        ] {
            let error = parse(wrong).unwrap_err();
            assert!(
                error.contains(&format!("`{wrong}` is not a need")),
                "{error}"
            );
            assert!(error.contains("`sudo-on-runner`"), "{error}");
        }
        for twice in ["btrfs, btrfs", "landlock>=4, landlock>=6", "btrfs | btrfs"] {
            assert!(parse(twice).unwrap_err().contains("given twice"), "{twice}");
        }
        assert!(parse(" , ").unwrap_err().contains("empty"));
        assert_eq!(
            words(&parse("landlock>=6,user-namespaces|sudo-on-runner").unwrap()),
            "landlock>=6, user-namespaces | sudo-on-runner"
        );
    }

    #[test]
    fn the_override_answers_in_the_probes_place_and_a_wrong_one_is_refused() {
        let mut probes =
            Probes::with_override("landlock=4, user-namespaces=no, sudo-on-runner=yes").unwrap();
        assert_eq!(probes.answer(Need::Landlock(4)), Answer::Met);
        assert_eq!(
            probes.answer(Need::Landlock(6)),
            Answer::NotMet("the kernel has Landlock ABI 4".to_owned())
        );
        assert_eq!(probes.answer(Need::SudoOnRunner), Answer::Met);
        assert!(
            matches!(probes.answer(Need::UserNamespaces), Answer::NotMet(why) if why.contains("CINERIS_NEEDS_OVERRIDE"))
        );
        // Not named, and not probed in a test: never met.
        assert!(matches!(probes.answer(Need::Btrfs), Answer::NotMet(_)));
        // Any of an entry meets it.
        let needs = parse("user-namespaces | sudo-on-runner, landlock>=6").unwrap();
        assert_eq!(
            probes.unmet(&needs),
            [(
                "landlock>=6".to_owned(),
                "the kernel has Landlock ABI 4".to_owned()
            )]
        );
        assert_eq!(
            said(&probes.unmet(&needs)),
            "needs landlock>=6 (the kernel has Landlock ABI 4)"
        );
        let mut none = Probes::with_override("landlock=0").unwrap();
        assert!(
            matches!(none.answer(Need::Landlock(1)), Answer::NotMet(why) if why.contains("no Landlock"))
        );
        for wrong in ["landlock", "landlock=six", "btrfs=maybe", "root=yes"] {
            assert!(Probes::with_override(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_kernels_landlock_answer_is_read_and_a_failure_is_never_a_version() {
        assert_eq!(read_landlock_answer("8 0\n"), Ok(8));
        assert_eq!(read_landlock_answer("4 2"), Ok(4));
        assert!(
            read_landlock_answer("-1 38\n")
                .unwrap_err()
                .contains("no Landlock")
        );
        assert!(
            read_landlock_answer("-1 95\n")
                .unwrap_err()
                .contains("turned off")
        );
        assert!(
            read_landlock_answer("-1 1\n")
                .unwrap_err()
                .contains("errno 1")
        );
        for garbage in ["", "8", "eight 0", "8 0 1", "0 0", "-2 0", "Traceback"] {
            assert!(
                read_landlock_answer(garbage)
                    .unwrap_err()
                    .contains("could not read"),
                "{garbage}"
            );
        }
    }

    #[test]
    fn the_switches_that_hold_user_namespaces_back_are_read() {
        assert!(
            held_back(Some("1"), None, None)
                .unwrap()
                .contains("AppArmor")
        );
        assert!(
            held_back(Some("0"), Some("0"), None)
                .unwrap()
                .contains("clone")
        );
        assert!(
            held_back(None, None, Some("0"))
                .unwrap()
                .contains("max_user")
        );
        assert_eq!(held_back(Some("0"), Some("1"), Some("63000")), None);
        assert_eq!(held_back(None, None, None), None);
        assert!(is_btrfs("btrfs\n"));
        assert!(!is_btrfs("ext2/ext3\n"));
    }

    /// A runner of commands that answers from `answers` (a command's words
    /// and whether it succeeds; a command not there is not installed).
    fn answering(answers: &[(&str, bool)]) -> impl FnMut(&str, &[&str]) -> Ran {
        let answers: Vec<(String, bool)> = answers
            .iter()
            .map(|(words, ok)| ((*words).to_owned(), *ok))
            .collect();
        move |program: &str, arguments: &[&str]| {
            let words = std::iter::once(program)
                .chain(arguments.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
            match answers.iter().find(|(said, _)| *said == words) {
                Some((_, ok)) => Ok((*ok, String::new(), "refused\n".to_owned())),
                None => Err(format!("`{program}` is not installed")),
            }
        }
    }

    #[test]
    fn each_namespace_need_asks_what_its_test_asks() {
        if cfg!(target_os = "linux") {
            // A user namespace is `unshare --user true`, and nothing else.
            let mut run = answering(&[("unshare --user true", true)]);
            assert_eq!(user_namespaces(&mut run), Answer::Met);
            let mut run = answering(&[("unshare --user true", false), ("unshare -Urm true", true)]);
            assert!(
                matches!(user_namespaces(&mut run), Answer::NotMet(why) if why.contains("`unshare --user true` failed"))
            );
            // A mount namespace is `unshare -Urm true`.
            let mut run = answering(&[("unshare -Urm true", true)]);
            assert_eq!(mount_namespaces(&mut run), Answer::Met);
            let mut run = answering(&[("unshare --user true", true), ("unshare -Urm true", false)]);
            assert!(
                matches!(mount_namespaces(&mut run), Answer::NotMet(why) if why.contains("`unshare -Urm true` failed"))
            );
            let mut run = answering(&[]);
            assert!(
                matches!(mount_namespaces(&mut run), Answer::NotMet(why) if why.contains("not installed"))
            );
        } else {
            let mut run = answering(&[("unshare --user true", true), ("unshare -Urm true", true)]);
            assert!(matches!(user_namespaces(&mut run), Answer::NotMet(_)));
            assert!(matches!(mount_namespaces(&mut run), Answer::NotMet(_)));
        }
    }

    #[test]
    fn root_on_a_runner_needs_the_variable_sudo_and_setpriv() {
        let on_runner = |name: &str| (name == "GITHUB_ACTIONS").then(|| "true".to_owned());
        let asked_for =
            |name: &str| (name == "CINERIS_TEST_ROOT_NAMESPACE").then(|| "1".to_owned());
        let all = [("sudo -n true", true), ("setpriv --version", true)];
        let mut run = answering(&all);
        assert_eq!(sudo_on_runner(on_runner, &mut run), Answer::Met);
        assert_eq!(sudo_on_runner(asked_for, &mut run), Answer::Met);
        // Neither variable: root is not the tests' here, whatever sudo says.
        assert!(
            matches!(sudo_on_runner(|_| None, &mut run), Answer::NotMet(why) if why.contains("GITHUB_ACTIONS"))
        );
        assert!(matches!(
            sudo_on_runner(
                |name: &str| (name == "GITHUB_ACTIONS").then(|| "1".to_owned()),
                &mut run
            ),
            Answer::NotMet(_)
        ));
        let mut run = answering(&[("sudo -n true", false), ("setpriv --version", true)]);
        assert!(
            matches!(sudo_on_runner(on_runner, &mut run), Answer::NotMet(why) if why.contains("`sudo -n true` failed"))
        );
        // No setpriv: the test cannot give its user back, and skips.
        let mut run = answering(&[("sudo -n true", true)]);
        assert!(
            matches!(sudo_on_runner(on_runner, &mut run), Answer::NotMet(why) if why.contains("`setpriv` is not installed"))
        );
        let mut run = answering(&[("sudo -n true", true), ("setpriv --version", false)]);
        assert!(
            matches!(sudo_on_runner(on_runner, &mut run), Answer::NotMet(why) if why.contains("`setpriv --version` failed"))
        );
    }

    #[test]
    fn btrfs_is_asked_of_the_tests_folder_alone_when_it_is_given() {
        use std::ffi::OsStr;
        let (scratch, temporary, tree) = (
            Path::new("/work/target/mutate"),
            Path::new("/tmp"),
            Path::new("/work"),
        );
        assert_eq!(
            btrfs_places(
                Some(OsStr::new("/fast/tests")),
                Some(scratch),
                temporary,
                tree
            ),
            [PathBuf::from("/fast/tests")]
        );
        for unset in [None, Some(OsStr::new(""))] {
            assert_eq!(
                btrfs_places(unset, Some(scratch), temporary, tree),
                [scratch, temporary, tree].map(Path::to_path_buf)
            );
        }
        assert_eq!(
            btrfs_places(None, None, temporary, tree),
            [temporary, tree].map(Path::to_path_buf)
        );
        // A folder not made yet is asked of through the one above it.
        let here = std::env::temp_dir();
        assert_eq!(nearest_there(&here.join("not-made-yet/deeper")), here);
    }

    /// The tests that return at once where the sandbox does not enforce
    /// (below Landlock 3), named as a `caught-by` entry ends: every test of
    /// `cineris-sandbox`'s `confined` module that a break may name, and the
    /// bare child's test through its launcher.
    const SKIP_BELOW_LANDLOCK_3: [&str; 2] = [
        "confined::sys_",
        "launched::sys_a_bare_child_through_its_launcher_reads_only_what_it_needs_to_start",
    ];

    #[test]
    fn every_break_of_the_lists_that_a_confined_test_catches_needs_what_the_test_needs() {
        let all = super::super::list::load_all(&crate::workspace::root()).unwrap();
        let names = |one: &super::super::list::Break, part: &str| {
            one.caught_by.iter().any(|entry| entry.contains(part))
        };
        let has = |one: &super::super::list::Break, wanted: &dyn Fn(Need) -> bool| {
            one.needs
                .iter()
                .any(|entry| entry.0.len() == 1 && wanted(entry.0[0]))
        };
        let mut confined = 0;
        for one in &all {
            if SKIP_BELOW_LANDLOCK_3.iter().any(|part| names(one, part)) {
                confined += 1;
                assert!(
                    has(one, &|need| matches!(need, Need::Landlock(abi) if abi >= 3)),
                    "{} ({}) is caught by a test that skips below Landlock 3, and does not \
                     need `landlock>=3`",
                    one.id,
                    one.place()
                );
            }
            if names(one, "confined::sys_a_new_user_namespace_is_refused") {
                assert!(
                    has(one, &|need| need == Need::UserNamespaces),
                    "{} needs `user-namespaces`",
                    one.id
                );
            }
            if names(one, "confined::sys_a_bind_of_dev_elsewhere_is_left_out") {
                assert!(
                    one.needs
                        .iter()
                        .any(|entry| entry.0.contains(&Need::MountNamespaces)
                            && entry.0.contains(&Need::SudoOnRunner)),
                    "{} needs `mount-namespaces | sudo-on-runner`",
                    one.id
                );
            }
        }
        // The lists had 91 such breaks when this was written: far fewer is
        // a test that no longer finds them.
        assert!(confined >= 80, "{confined} breaks of the confined tests");
    }

    #[test]
    fn a_break_not_judged_here_is_sent_to_a_runner_that_has_its_needs() {
        let at = |text: &str| where_to_judge("step-26/x", &parse(text).unwrap());
        assert!(at("landlock>=6").contains("-f os=linux -f command=\"mutate step-26/x\""));
        assert!(at("mount-namespaces").contains("-f os=linux-22.04 "));
        assert!(at("user-namespaces").contains("-f os=linux "));
        assert!(at("landlock>=3, user-namespaces").contains("-f os=linux "));
        assert!(at("landlock>=3, mount-namespaces | sudo-on-runner").contains("-f os=linux "));
        assert!(at("landlock>=6, mount-namespaces").contains("no hosted runner"));
        assert!(at("windows-admin").contains("-f os=windows "));
        assert!(at("landlock>=6, user-namespaces").contains("-f os=linux "));
        assert!(at("btrfs").contains("no hosted runner"));
        assert!(at("landlock>=9").contains("no hosted runner"));
    }
}
