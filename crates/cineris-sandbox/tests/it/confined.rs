//! The Linux sandbox, applied for real: commands started through the
//! launcher (this test binary, entered as [`LAUNCH`]) under a policy, and
//! what they can and cannot do (`docs/decisions/0032-what-the-linux-sandbox-needs.md`).
//!
//! Each test makes a workspace, a temporary directory and a directory
//! outside both, in the system's temporary directory, and runs a shell
//! command or this binary as a helper inside the sandbox.

use std::io::Write;
use std::net::{TcpListener, UdpSocket};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use cineris_sandbox::launch::{FAILED, Launcher, MARK, POLICY_BYTES};
use cineris_sandbox::policy::{Network, Policy, Reach, SysvIpc};
use cineris_sandbox::support::{Assessment, detect};
use cineris_testkit::scratch::Scratch;

use crate::{DENY, ENTRY, LAUNCH, NET};

/// The Landlock version this kernel gives the sandbox, or `None` when it
/// would not enforce. On CI it must enforce: a runner without Landlock is a
/// failure here, never a skip, so the tests below cannot be turned off by a
/// change of image.
pub(crate) fn enforcing() -> Option<u8> {
    match detect().assess() {
        Assessment::Enforcing { landlock, .. } => Some(landlock),
        other => {
            assert!(
                std::env::var_os("CI").is_none(),
                "CI must run the sandbox's tests on a kernel where it enforces: {other:?} \
                 ({:?})",
                detect()
            );
            cineris_testkit::skip(format_args!(
                "the sandbox does not enforce here ({other:?}): nothing to test"
            ));
            None
        }
    }
}

/// A workspace, a temporary directory, and a directory outside both.
struct Place {
    scratch: Scratch,
    /// The command's temporary folder, a write root, when it is not the
    /// scratch's own `tmp`: a short folder of its own ([`Place::short`]).
    short_tmp: Option<ShortFolder>,
}

/// A folder with a short path of its own, for a Unix socket: the kernel
/// holds a socket's path to 108 bytes, and a scratch folder under a long
/// `TMPDIR` (the copy the desk's `rx` builds in) is too long for one. It is
/// under `/tmp`, which every Linux has, named for the test and the process,
/// and removed when dropped.
struct ShortFolder(PathBuf);

impl ShortFolder {
    fn new(test: &str) -> Self {
        let path = PathBuf::from(format!("/tmp/cins-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a short folder under /tmp");
        Self(path)
    }
}

impl Drop for ShortFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Place {
    fn new(test: &str) -> Self {
        let scratch = Scratch::outside("cineris-sandbox-confined", test);
        scratch.file("ws/README", "workspace\n");
        scratch.dir("tmp");
        scratch.file("outside/keep", "keep me\n");
        Self {
            scratch,
            short_tmp: None,
        }
    }

    /// The same, with the command's temporary folder, a write root, a short
    /// folder of its own: a Unix socket bound in it has a path the kernel
    /// takes, whatever `TMPDIR` the test runs under.
    fn short(test: &str) -> Self {
        Self {
            short_tmp: Some(ShortFolder::new(test)),
            ..Self::new(test)
        }
    }

    fn ws(&self) -> PathBuf {
        self.scratch.join("ws")
    }

    fn tmp(&self) -> PathBuf {
        match &self.short_tmp {
            Some(short) => short.0.clone(),
            None => self.scratch.join("tmp"),
        }
    }

    fn outside(&self) -> PathBuf {
        self.scratch.join("outside")
    }

    fn policy(&self, network: Network, landlock: u8) -> Policy {
        Policy {
            read: Reach::All,
            write: vec![resolved(&self.ws()), resolved(&self.tmp())],
            network,
            sysv_ipc: SysvIpc::Refused,
            temp: Some(resolved(&self.tmp())),
            landlock,
        }
    }
}

/// A root resolved to its real path, as the harness resolves the roots
/// when it makes the session's policy (`cineris-core`'s `policy_of`): the
/// launcher then opens them with no link followed. A test that passes a
/// system directory (`/lib`, a symbolic link to `/usr/lib` on a merged-usr
/// system) must resolve it the same way, or the launcher refuses it.
fn resolved(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// What a confined command did.
#[derive(Debug)]
struct Ran {
    code: Option<i32>,
    output: String,
}

impl Ran {
    fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

/// The launcher this test binary is, as the harness would make it. Its
/// role comes after a `--` of the test runner's own, so that the runner
/// does not read the launcher's option (`--policy-bytes`) as one of its.
fn launcher(policy: Policy) -> Launcher {
    Launcher::new(
        std::env::current_exe().expect("the test binary has a path"),
        ["--exact", ENTRY, "--nocapture", "--", LAUNCH],
        policy,
    )
}

/// Runs `program` with `arguments` through the launcher, in `cwd`, with
/// the policy bytes given (normally the launcher's own).
fn run_with(
    launcher: &Launcher,
    stdin: &[u8],
    before: &[&str],
    cwd: &Path,
    program: &str,
    arguments: &[&str],
) -> Ran {
    let arguments: Vec<std::ffi::OsString> = arguments.iter().map(Into::into).collect();
    let wrapped = launcher.wrap(program.as_ref(), &arguments);
    let mut command = match before.split_first() {
        Some((first, rest)) => {
            let mut command = Command::new(first);
            command.args(rest).arg(&wrapped.program);
            command
        }
        None => Command::new(&wrapped.program),
    };
    command
        .args(&wrapped.arguments)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("start the launcher");
    {
        let mut input = child.stdin.take().expect("its input");
        // A launcher that stopped before reading shows as a broken pipe.
        let _ = input.write_all(stdin);
    }
    let output = child.wait_with_output().expect("wait for the launcher");
    Ran {
        code: output.status.code(),
        output: format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    }
}

fn sh(place: &Place, policy: Policy, script: &str) -> Ran {
    let launcher = launcher(policy);
    let stdin = launcher.policy().encode();
    run_with(
        &launcher,
        &stdin,
        &[],
        &place.ws(),
        "/bin/sh",
        &["-c", script],
    )
}

#[test]
fn sys_the_workspace_and_the_temporary_directory_are_writable_and_nothing_else() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("writes");
    let outside = place.outside();
    // A link in the workspace to a directory outside it: Landlock judges
    // the file written, wherever the name it was reached by is.
    std::os::unix::fs::symlink(&outside, place.ws().join("out-link")).expect("a link");
    let script = format!(
        "echo a > in.txt && mkdir -p sub && mv in.txt sub/ && echo b > \"$TMPDIR/t\" && \
         mv \"$TMPDIR/t\" ./from-tmp && echo quiet > /dev/null && echo err >&2 && \
         echo late > /dev/stderr && printf '%s' \"$TMPDIR\" > tmpdir.txt; \
         echo c > {o}/new; truncate -s 0 {o}/keep; rm -f {o}/keep; mkdir {o}/d; \
         ln -s /etc/passwd {o}/link; mv sub/in.txt {o}/moved; echo through > out-link/through; \
         echo done",
        o = outside.display()
    );
    let ran = sh(&place, place.policy(Network::Off, landlock), &script);
    assert!(ran.output.contains("done"), "{ran:?}");
    // Inside: written, moved, renamed across the two roots.
    assert_eq!(place.scratch.read_text("ws/sub/in.txt"), "a\n");
    assert_eq!(place.scratch.read_text("ws/from-tmp"), "b\n");
    assert_eq!(
        place.scratch.read_text("ws/tmpdir.txt"),
        place.tmp().display().to_string()
    );
    // Outside: nothing made, nothing emptied, nothing removed or moved.
    assert_eq!(place.scratch.listing("outside"), vec!["keep".to_owned()]);
    assert_eq!(place.scratch.read_text("outside/keep"), "keep me\n");
    assert!(ran.output.contains("Permission denied"), "{ran:?}");

    // The model is told which write was refused.
    let line = launcher(place.policy(Network::Off, landlock))
        .explain(Some(1), &ran.output)
        .expect("a refused write is explained");
    assert!(line.contains(&outside.display().to_string()), "{line}");
}

#[test]
fn sys_reading_is_not_restricted_by_default() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("reads");
    let script = format!("cat {}/keep", place.outside().display());
    let ran = sh(&place, place.policy(Network::Off, landlock), &script);
    assert!(ran.ok() && ran.output.contains("keep me"), "{ran:?}");
}

#[test]
fn sys_a_read_policy_keeps_reads_to_its_roots() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("read_roots");
    let mut policy = place.policy(Network::Off, landlock);
    // The system's directories, so that the shell itself can run.
    let mut roots: Vec<PathBuf> = ["/usr", "/bin", "/lib", "/lib64", "/etc", "/proc"]
        .iter()
        .map(|dir| resolved(Path::new(dir)))
        .collect();
    roots.push(resolved(&place.ws()));
    policy.read = Reach::Only(roots);
    let script = format!(
        "cat README; cat {}/keep || echo refused",
        place.outside().display()
    );
    let ran = sh(&place, policy, &script);
    assert!(ran.output.contains("workspace"), "{ran:?}");
    assert!(
        ran.output.contains("refused") && !ran.output.contains("keep me"),
        "{ran:?}"
    );
}

/// Runs this binary as a network helper inside the sandbox.
fn net(place: &Place, network: Network, landlock: u8, what: &[&str]) -> Ran {
    let launcher = launcher(place.policy(network, landlock));
    let stdin = launcher.policy().encode();
    let exe = std::env::current_exe().expect("the test binary has a path");
    let mut arguments = vec!["--exact", ENTRY, "--nocapture", NET];
    arguments.extend_from_slice(what);
    run_with(
        &launcher,
        &stdin,
        &[],
        &place.ws(),
        exe.to_str().expect("the test binary's path is text"),
        &arguments,
    )
}

/// The verdict a network helper printed: `ok`, or the kind of error that
/// refused it. The sandbox refuses with a permission error before anything
/// is sent, which is how its refusal is told from a peer's.
fn verdict(ran: &Ran) -> String {
    ran.output
        .lines()
        .find_map(|line| line.strip_prefix("net: "))
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("the helper said nothing: {ran:?}"))
}

#[test]
fn sys_with_the_network_off_no_socket_reaches_anything() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::short("network_off");
    let tcp = TcpListener::bind("127.0.0.1:0").expect("listen on loopback");
    let tcp6 = TcpListener::bind("[::1]:0").ok();
    let udp = UdpSocket::bind("127.0.0.1:0").expect("a UDP socket on loopback");
    // In the command's own temporary folder, a write root: the strongest
    // place to refuse a socket from.
    let unix_path = place.tmp().join("listener.sock");
    let _unix = UnixListener::bind(&unix_path).expect("a Unix socket");
    let abstract_name = format!("cineris-sandbox-test-{}", std::process::id());
    let _abstract = UnixListener::bind_addr(
        &std::os::unix::net::SocketAddr::from_abstract_name(abstract_name.as_bytes())
            .expect("an abstract name"),
    )
    .expect("an abstract Unix socket");
    let tcp_at = tcp.local_addr().unwrap().to_string();
    let udp_at = udp.local_addr().unwrap().to_string();
    let unix_at = unix_path.display().to_string();

    let mut cases = vec![
        ("tcp", tcp_at.clone()),
        ("udp", udp_at),
        // TEST-NET-1: refused before anything is sent, so no wait.
        ("tcp", "192.0.2.1:80".to_owned()),
        ("unix", unix_at.clone()),
        ("abstract", abstract_name.clone()),
        ("listen", "127.0.0.1:0".to_owned()),
    ];
    if let Some(tcp6) = &tcp6 {
        cases.push(("tcp", tcp6.local_addr().unwrap().to_string()));
    }
    for (kind, at) in &cases {
        let ran = net(&place, Network::Off, landlock, &[kind, at]);
        assert_eq!(
            verdict(&ran),
            "refused PermissionDenied",
            "{kind} {at}: {ran:?}"
        );
    }
    // A pair of connected Unix sockets reaches only the command's own
    // processes, and netlink only the kernel: both stay.
    for kind in ["pair", "netlink"] {
        let ran = net(&place, Network::Off, landlock, &[kind, "-"]);
        assert_eq!(verdict(&ran), "ok", "{kind}: {ran:?}");
    }

    // Netlink reaches the kernel's interface list, and nothing else: its
    // user protocol, which reaches other processes, is refused.
    let ran = net(&place, Network::Off, landlock, &["netlink-user", "-"]);
    assert_eq!(verdict(&ran), "refused PermissionDenied", "{ran:?}");

    // With the network on, the network is reached, and a Unix socket of
    // anyone else's still is not: the session bus, an agent or the Docker
    // socket would let a command out of the sandbox.
    let ran = net(&place, Network::Full, landlock, &["tcp", &tcp_at]);
    assert_eq!(verdict(&ran), "ok", "tcp with the network on: {ran:?}");
    for (kind, at) in [
        ("unix", unix_at.as_str()),
        ("abstract", abstract_name.as_str()),
    ] {
        let ran = net(&place, Network::Full, landlock, &[kind, at]);
        assert_eq!(
            verdict(&ran),
            "refused PermissionDenied",
            "{kind} {at} with the network on: {ran:?}"
        );
    }
    // Nor netlink's other protocols, nor any family but the internet's.
    let ran = net(&place, Network::Full, landlock, &["netlink-user", "-"]);
    assert_eq!(verdict(&ran), "refused PermissionDenied", "{ran:?}");
    let ran = net(&place, Network::Full, landlock, &["netlink", "-"]);
    assert_eq!(verdict(&ran), "ok", "{ran:?}");
    let ran = net(&place, Network::Full, landlock, &["pair", "-"]);
    assert_eq!(verdict(&ran), "ok", "a pair with the network on: {ran:?}");
}

/// Runs this binary's system-call helper, inside the sandbox or outside it,
/// and returns what it printed after `call: `.
fn call(place: &Place, landlock: u8, name: &str, inside: bool) -> String {
    let exe = std::env::current_exe().expect("the test binary has a path");
    let arguments = ["--exact", ENTRY, "--nocapture", crate::CALL, name];
    let ran = if inside {
        let launcher = launcher(place.policy(Network::Off, landlock));
        let stdin = launcher.policy().encode();
        run_with(
            &launcher,
            &stdin,
            &[],
            &place.ws(),
            exe.to_str().expect("text"),
            &arguments,
        )
    } else {
        let output = Command::new(&exe)
            .args(arguments)
            .stdin(Stdio::null())
            .output()
            .expect("run the helper");
        Ran {
            code: output.status.code(),
            output: String::from_utf8_lossy(&output.stdout).into_owned(),
        }
    };
    ran.output
        .lines()
        .find_map(|line| line.strip_prefix("call: "))
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("the helper said nothing: {ran:?}"))
}

#[test]
fn sys_the_calls_that_would_undo_or_get_round_the_sandbox_are_refused() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("calls");
    // Each is refused inside the sandbox. Outside it the same call is not
    // refused that way, so the refusal is the filter's; a host that refuses
    // one by itself (`io_uring` turned off, `perf` for every unprivileged
    // process) makes that control prove nothing, and it is said, not failed.
    let mut controls = 0;
    for (name, inside) in [
        ("io_uring", "EPERM"),
        ("keyctl", "EPERM"),
        ("userfaultfd", "EPERM"),
        ("perf", "EPERM"),
        ("tiocsti", "EPERM"),
        // The C library falls back to `clone`, whose flags the filter reads.
        ("clone3", "ENOSYS"),
    ] {
        assert_eq!(call(&place, landlock, name, true), inside, "{name} inside");
        if call(&place, landlock, name, false) == inside {
            println!("this machine refuses {name} by itself: its control proves nothing");
        } else {
            controls += 1;
        }
    }
    // The calls no host refuses by itself are controls everywhere.
    assert!(controls >= 3, "too few controls held: {controls}");
    // A new user namespace: refused inside; outside, not refused that way
    // (`unshare` answers `EINVAL` there in a process with more than one
    // thread, as the test binary's helper is, and `clone` makes the child).
    for name in ["unshare-user", "clone-user"] {
        assert_eq!(call(&place, landlock, name, true), "EPERM", "{name}");
        let outside = call(&place, landlock, name, false);
        assert!(
            outside != "EPERM" || std::env::var_os("CI").is_none(),
            "CI's runners allow user namespaces, so the refusal is the filter's: {name} {outside}"
        );
    }
    // `bpf` is refused to unprivileged processes by most kernels anyway.
    assert_eq!(call(&place, landlock, "bpf", true), "EPERM");
    // Leaving the command's session is answered as done, and nothing
    // moves: the process stays in the tree's session, which dies with it.
    assert_eq!(call(&place, landlock, "setsid", true), "same");
    assert_eq!(call(&place, landlock, "setsid", false), "new");
    // A process group of its own stays allowed (`timeout` needs one): the
    // session still holds it.
    assert_eq!(call(&place, landlock, "setpgid", true), "new");
}

/// Landlock does not govern a change of a file's owner or extended
/// attributes, and seccomp cannot check their path argument, so the sandbox
/// refuses them outright, inside the workspace too; a change of mode, which
/// builds need, stays allowed (found by the third review of step 26, after
/// measuring what cargo, git, npm, pip and make need). A change of mode or
/// time outside the write roots is a stated limit (decision 0032).
#[test]
fn sys_the_owner_and_extended_attributes_cannot_be_changed() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("metadata");
    // A mode change is allowed, inside the sandbox as out: cargo, git
    // checkouts and installers set modes.
    assert_eq!(call(&place, landlock, "chmod", true), "ok");
    // An owner change (to one's own id, which succeeds for a normal user
    // outside the sandbox) is refused inside it.
    assert_eq!(call(&place, landlock, "chown", true), "EPERM");
    assert_ne!(
        call(&place, landlock, "chown", false),
        "EPERM",
        "a normal user can chown a file to themselves: the refusal is the filter's"
    );
    // An extended-attribute change is refused inside the sandbox. Outside
    // it the call is not refused that way (it succeeds, or the file system
    // does not support the attribute, which is not `EPERM`).
    assert_eq!(call(&place, landlock, "setxattr", true), "EPERM");
    assert_ne!(call(&place, landlock, "setxattr", false), "EPERM");

    // `cp -a`, which preserves modes, times, owner and extended attributes,
    // still copies the content and the mode inside the workspace: it carries
    // the mode and time, and passes over the owner it may not set (a normal
    // user's `cp` does not fail on that). Where a file carries an extended
    // attribute — a POSIX ACL, which a default ACL on the directory gives
    // every file under it on some systems, is one — `cp -a` reports that it
    // could not preserve it and exits non-zero, but the content, mode and
    // time are copied all the same. The reads run under `;`, so they run
    // whatever `cp` returned, and the test asks only that the copy carried
    // the content and the mode (found on `ubuntu-22.04`, whose runner's
    // workspace has a default ACL, by the branch's try run).
    let ran = sh(
        &place,
        place.policy(Network::Off, landlock),
        "mkdir -p a/sub && echo hi > a/sub/f && chmod 0640 a/sub/f && cp -a a b; cat b/sub/f; \
         stat -c %a b/sub/f",
    );
    assert!(
        ran.output.contains("hi") && ran.output.contains("640"),
        "{ran:?}"
    );
}

#[test]
fn sys_a_signal_to_a_process_outside_the_sandbox_is_refused() {
    let Some(landlock) = enforcing() else { return };
    if landlock < 6 {
        return cineris_testkit::skip(format_args!(
            "Landlock {landlock} does not scope signals: the gap the status names"
        ));
    }
    let place = Place::new("signals");
    let mut outsider = Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("a process outside the sandbox");
    let script = format!(
        "kill -0 {} && echo reached || echo refused; sleep 30 & kill $! && echo own",
        outsider.id()
    );
    let ran = sh(&place, place.policy(Network::Off, landlock), &script);
    let _ = outsider.kill();
    let _ = outsider.wait();
    assert!(
        ran.output.contains("refused") && !ran.output.contains("reached"),
        "{ran:?}"
    );
    // Its own processes it can still signal.
    assert!(ran.output.contains("own"), "{ran:?}");
}

#[test]
fn sys_a_new_user_namespace_is_refused() {
    let Some(landlock) = enforcing() else { return };
    if Command::new("unshare").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI has util-linux");
        return cineris_testkit::skip("no `unshare` here: nothing to test");
    }
    // Outside the sandbox it works, or the refusal inside proves nothing.
    let outside = Command::new("unshare")
        .args(["--user", "true"])
        .status()
        .is_ok_and(|status| status.success());
    if !outside {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI's runners allow user namespaces"
        );
        return cineris_testkit::skip(
            "this machine refuses user namespaces itself: nothing to test",
        );
    }
    let place = Place::new("user_namespace");
    let ran = sh(
        &place,
        place.policy(Network::Off, landlock),
        "unshare --user true && echo made || echo refused",
    );
    assert!(
        ran.output.contains("refused") && !ran.output.contains("made"),
        "{ran:?}"
    );
}

#[test]
fn sys_a_policy_that_is_not_understood_runs_nothing() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("garbled");
    let launcher = launcher(place.policy(Network::Off, landlock));
    let mut stdin = launcher.policy().encode();
    let at = stdin.len() - 4;
    stdin.splice(at..at, b"share\0/\0".iter().copied());
    let ran = run_with(
        &launcher,
        &stdin,
        &[],
        &place.ws(),
        "/bin/sh",
        &["-c", "echo ran > ran"],
    );
    assert_eq!(ran.code, Some(FAILED), "{ran:?}");
    assert!(
        ran.output.contains(MARK) && ran.output.contains("`share`"),
        "{ran:?}"
    );
    assert!(!place.ws().join("ran").exists());
    let line = launcher.explain(ran.code, &ran.output).expect("explained");
    assert!(line.contains("not run"), "{line}");
}

/// A command started with input after its policy (step 28) reads exactly
/// those bytes, NULs and lines and all, and then the end of its input; it
/// cannot write them (the memory file is sealed), so what a second reader
/// would find is what was given.
#[test]
fn sys_a_confined_command_reads_exactly_its_input_and_cannot_change_it() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("input");
    let launcher = launcher(place.policy(Network::Off, landlock));
    let input = b"first line\nzwei\0drei\n\xc3\xa9 end";
    let stdin = launcher
        .wrap_with_input("/bin/sh".as_ref(), &[], input)
        .expect("an input within the limit")
        .stdin;
    // The write is tried first, at the input's start, where the size does
    // not change: only the seal against writing refuses it there (the
    // early review of step 28: tried at the end, the seal against growing
    // refused it alone).
    let script = "if printf x >&0; then echo wrote; else echo refused; fi; cat > got; \
                  exec 0<&-; echo done";
    let ran = run_with(
        &launcher,
        &stdin,
        &[],
        &place.ws(),
        "/bin/sh",
        &["-c", script],
    );
    assert!(ran.ok() && ran.output.contains("done"), "{ran:?}");
    assert!(ran.output.contains("refused"), "{ran:?}");
    assert_eq!(
        std::fs::read(place.ws().join("got")).expect("what it read"),
        input
    );

    // The most input there may be reaches the command whole: the launcher
    // reads it with its policy.
    let most: Vec<u8> = (0..cineris_sandbox::policy::MAX_INPUT)
        .map(|at| u8::try_from(at % 251).expect("a byte"))
        .collect();
    let stdin = launcher
        .wrap_with_input("/bin/sh".as_ref(), &[], &most)
        .expect("an input at the limit")
        .stdin;
    let ran = run_with(
        &launcher,
        &stdin,
        &[],
        &place.ws(),
        "/bin/sh",
        &["-c", "cat > most"],
    );
    assert!(ran.ok(), "{ran:?}");
    assert!(
        std::fs::read(place.ws().join("most")).expect("what it read") == most,
        "the input at the limit did not arrive whole"
    );
}

/// With no input after its policy, a confined command's input is closed,
/// as it always was: a reader sees its end at once.
#[test]
fn sys_a_confined_command_with_no_input_reads_its_end_at_once() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("no_input");
    // Closed, not the launcher's own input at its end (the early review of
    // step 30's live input): it is the null device.
    let ran = sh(
        &place,
        place.policy(Network::Off, landlock),
        "echo \"input: $(readlink /proc/self/fd/0)\"; cat > got; echo done",
    );
    assert!(ran.ok() && ran.output.contains("done"), "{ran:?}");
    assert!(ran.output.contains("input: /dev/null"), "{ran:?}");
    assert_eq!(place.scratch.read_text("ws/got"), "");
}

/// An input whose length does not match the bytes after the policy runs
/// nothing: the launcher refuses the whole policy before it starts the
/// command.
#[test]
fn sys_an_input_of_the_wrong_length_runs_nothing() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("input_length");
    let launcher = launcher(place.policy(Network::Off, landlock));
    let mut stdin = launcher.policy().encode_with_input(b"abc").expect("small");
    stdin.push(b'd');
    let ran = run_with(
        &launcher,
        &stdin,
        &[],
        &place.ws(),
        "/bin/sh",
        &["-c", "echo ran > ran"],
    );
    assert_eq!(ran.code, Some(FAILED), "{ran:?}");
    assert!(
        ran.output.contains(MARK) && ran.output.contains("`input`"),
        "{ran:?}"
    );
    assert!(!place.ws().join("ran").exists());
}

/// Runs `echo ran > ran` through the launcher under a filter, set up by
/// this binary before it becomes the launcher, that refuses `call`.
fn under_a_filter_that_refuses(place: &Place, landlock: u8, call: &str) -> Ran {
    let launcher = launcher(place.policy(Network::Off, landlock));
    let stdin = launcher.policy().encode();
    let exe = std::env::current_exe().expect("the test binary has a path");
    let exe = exe.to_str().expect("text");
    run_with(
        &launcher,
        &stdin,
        &[exe, "--exact", ENTRY, "--nocapture", DENY, call, "--"],
        &place.ws(),
        "/bin/sh",
        &["-c", "echo ran > ran"],
    )
}

#[test]
fn sys_landlock_that_cannot_be_applied_runs_nothing() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("landlock_refused");
    let ran = under_a_filter_that_refuses(&place, landlock, "landlock_create_ruleset");
    assert_eq!(ran.code, Some(FAILED), "{ran:?}");
    assert!(ran.output.contains("Landlock"), "{ran:?}");
    assert!(!place.ws().join("ran").exists());
}

#[test]
fn sys_a_seccomp_filter_that_does_not_load_runs_nothing() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("seccomp_refused");
    let ran = under_a_filter_that_refuses(&place, landlock, "seccomp");
    assert_eq!(ran.code, Some(FAILED), "{ran:?}");
    assert!(ran.output.contains("seccomp"), "{ran:?}");
    assert!(!place.ws().join("ran").exists());
}

#[test]
fn sys_a_command_that_cannot_be_found_is_said_so() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("not_found");
    let launcher = launcher(place.policy(Network::Off, landlock));
    let stdin = launcher.policy().encode();
    let ran = run_with(&launcher, &stdin, &[], &place.ws(), "/nowhere/sh", &[]);
    assert_eq!(ran.code, Some(127), "{ran:?}");
    assert!(ran.output.contains("could not be started"), "{ran:?}");
}

/// Finding 6 of the third review of step 26: a write root that lies inside
/// another write root (the session's temporary directory inside a
/// `sandbox.write` root) can be replaced with a link by one confined
/// command. The next command's launcher opened the root by its path,
/// followed the link, and granted writes wherever it led. Now the launcher
/// opens each root with no link followed, so a root that became a link is
/// refused and the command does not run.
#[test]
fn sys_a_write_root_swapped_for_a_link_refuses_the_next_command() {
    let Some(landlock) = enforcing() else { return };
    let scratch = Scratch::outside("cineris-sandbox-confined", "swapped_root");
    scratch.file("ws/README", "workspace\n");
    scratch.dir("shared");
    scratch.dir("shared/cineris-s1");
    scratch.file("home/keep", "the user's\n");
    let ws = resolved(&scratch.join("ws"));
    let shared = resolved(&scratch.join("shared"));
    let temp = shared.join("cineris-s1");
    let home = resolved(&scratch.join("home"));
    let policy = Policy {
        read: Reach::All,
        // The temporary directory lies inside a `sandbox.write` root, so a
        // command may rename it: its parent is writable.
        write: vec![ws.clone(), temp.clone(), shared.clone()],
        network: Network::Off,
        sysv_ipc: SysvIpc::Refused,
        temp: Some(temp.clone()),
        landlock,
    };
    // Control: the home is not writable.
    let before = sh_in(
        policy.clone(),
        &ws,
        &format!("echo x > '{}/before'", home.display()),
    );
    assert!(!home.join("before").exists(), "{before:?}");

    // One command swaps its temporary directory for a link to the home.
    let swapped = sh_in(
        policy.clone(),
        &ws,
        &format!(
            "mv \"$TMPDIR\" \"$TMPDIR.old\" && ln -s '{}' \"$TMPDIR\" && echo swapped",
            home.display()
        ),
    );
    assert!(swapped.ok(), "{swapped:?}");

    // The next command's launcher opens the root with no link followed: a
    // root that is a link now is refused, and the command does not run.
    let next = sh_in(
        policy,
        &ws,
        &format!("echo pwned > '{}/after'", home.display()),
    );
    assert_eq!(next.code, Some(FAILED), "{next:?}");
    assert!(next.output.contains(MARK), "{next:?}");
    assert!(
        !home.join("after").exists(),
        "the next command wrote outside every write root: {next:?}"
    );
}

/// Runs `script` with `/bin/sh -c` through the launcher under `policy`, in
/// `cwd`.
fn sh_in(policy: Policy, cwd: &Path, script: &str) -> Ran {
    let launcher = launcher(policy);
    let stdin = launcher.policy().encode();
    run_with(&launcher, &stdin, &[], cwd, "/bin/sh", &["-c", script])
}

/// Starts the launcher with `before` (its options before `--`), then
/// `/bin/sh -c script` in the workspace, writes `stdin` and closes it, and
/// waits: what a launcher given a crafted command line, or a crafted input,
/// does.
fn launched_with(place: &Place, before: &[String], stdin: &[u8], script: &str) -> Ran {
    let exe = std::env::current_exe().expect("the test binary has a path");
    let mut command = Command::new(exe);
    command
        .args(["--exact", ENTRY, "--nocapture", "--", LAUNCH])
        .args(before)
        .args(["--", "/bin/sh", "-c", script])
        .current_dir(place.ws())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("start the launcher");
    {
        let mut input = child.stdin.take().expect("its input");
        // A launcher that stopped before reading shows as a broken pipe.
        let _ = input.write_all(stdin);
    }
    let output = child.wait_with_output().expect("wait for the launcher");
    Ran {
        code: output.status.code(),
        output: format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    }
}

/// A confined command started with a live input (step 30: an MCP server's)
/// reads each line as it is written and answers it before the next is
/// sent, under the policy it was started with; its own arguments that look
/// like the launcher's option are its own.
#[test]
fn sys_a_confined_command_reads_its_live_input_line_by_line() {
    use std::io::BufRead;

    let Some(landlock) = enforcing() else { return };
    let place = Place::new("live");
    let launcher = launcher(place.policy(Network::Off, landlock));
    let outside = place.outside().join("written");
    let script = format!(
        "echo \"args: $0 $1\"; while IFS= read -r line; do echo \"got $line\"; done; \
         if echo x > '{}' 2>/dev/null; then echo wrote; else echo refused; fi",
        outside.display()
    );
    let wrapped = launcher.wrap_live(
        "/bin/sh".as_ref(),
        &["-c", &script, POLICY_BYTES, "1"].map(std::ffi::OsString::from),
    );
    let mut child = Command::new(&wrapped.program)
        .args(&wrapped.arguments)
        .current_dir(place.ws())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start the launcher");
    let mut input = child.stdin.take().expect("its input");
    let mut output = std::io::BufReader::new(child.stdout.take().expect("its output"));
    input
        .write_all(&wrapped.stdin)
        .expect("the policy is written");
    // The test runner's own first lines come before the command's.
    let mut line = String::new();
    while !line.starts_with("args: ") {
        line.clear();
        let read = output.read_line(&mut line).expect("a line");
        assert!(read > 0, "the command said nothing");
    }
    assert_eq!(line, format!("args: {POLICY_BYTES} 1\n"));
    // Each line is answered before the next is written: the input is live.
    for word in ["one", "two", "end"] {
        input
            .write_all(format!("{word}\n").as_bytes())
            .expect("a line is written");
        input.flush().expect("flushed");
        line.clear();
        output.read_line(&mut line).expect("a line");
        assert_eq!(line, format!("got {word}\n"));
    }
    drop(input);
    line.clear();
    output.read_line(&mut line).expect("a line");
    assert_eq!(line, "refused\n", "the policy was not applied");
    let status = child.wait().expect("it ends");
    assert!(status.success(), "{status:?}");
    assert!(!outside.exists());
}

/// A policy length that is missing, not written as a length is, zero, past
/// the most a policy may take, given twice or beside another option, and an
/// input that ends before the length, all run nothing: the launcher writes
/// its line and ends with `FAILED`.
#[test]
fn sys_a_live_policy_length_that_is_wrong_runs_nothing() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("live_length");
    let policy = launcher(place.policy(Network::Off, landlock))
        .policy()
        .encode();
    let length = policy.len().to_string();
    let past = (cineris_sandbox::policy::MAX_BYTES + 1).to_string();
    let cases: Vec<(Vec<&str>, &[u8], &str)> = vec![
        (vec![POLICY_BYTES], &policy, "length"),
        (vec![POLICY_BYTES, "abc"], &policy, "length"),
        (vec![POLICY_BYTES, "0"], &policy, "length"),
        (vec![POLICY_BYTES, "+1"], &policy, "length"),
        (vec![POLICY_BYTES, &past], &policy, "more than"),
        (
            vec![POLICY_BYTES, &length, POLICY_BYTES, &length],
            &policy,
            "twice",
        ),
        (
            vec![POLICY_BYTES, &length, POLICY_BYTES, "1"],
            &policy,
            "twice",
        ),
        (vec!["--policy-bytes=1"], &policy, "does not take"),
        // The input ends before the length.
        (
            vec![POLICY_BYTES, &length],
            &policy[..policy.len() / 2],
            "ended before",
        ),
    ];
    for (before, stdin, naming) in cases {
        let before: Vec<String> = before.iter().map(|one| (*one).to_owned()).collect();
        let ran = launched_with(&place, &before, stdin, "echo ran > ran");
        assert_eq!(ran.code, Some(FAILED), "{before:?}: {ran:?}");
        assert!(
            ran.output.contains(MARK) && ran.output.contains(naming),
            "{before:?}: {ran:?}"
        );
        assert!(!place.ws().join("ran").exists(), "{before:?}");
    }
}

/// A length one short of the policy, or past it, runs nothing: the bytes
/// read are a policy whole or nothing. So does a policy that carries a
/// command's input (an `input` field) in the live mode.
#[test]
fn sys_a_live_length_that_is_not_the_policys_runs_nothing() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("live_mismatch");
    let launcher = launcher(place.policy(Network::Off, landlock));
    let policy = launcher.policy().encode();
    let mut longer = policy.clone();
    longer.extend_from_slice(b"read\0all\0");
    let with_input = launcher
        .policy()
        .encode_with_input(b"abc")
        .expect("a small input");
    // An `input` field of no bytes is an `input` field all the same.
    let with_no_input = launcher
        .policy()
        .encode_with_input(b"")
        .expect("an empty input");
    for (length, stdin) in [
        (policy.len() - 1, &policy),
        (policy.len() + 1, &longer),
        (longer.len(), &longer),
        (with_input.len(), &with_input),
        (with_no_input.len(), &with_no_input),
    ] {
        let ran = launched_with(
            &place,
            &[POLICY_BYTES.to_owned(), length.to_string()],
            stdin,
            "echo ran > ran",
        );
        assert_eq!(ran.code, Some(FAILED), "{length}: {ran:?}");
        assert!(ran.output.contains(MARK), "{length}: {ran:?}");
        assert!(!place.ws().join("ran").exists(), "{length}");
    }
}

/// What follows the policy on a live input is the command's, never a
/// policy: bytes that are a whole policy of their own, one that would let
/// the command write anywhere and reach the network, reach the command as
/// its input, and the command is held to the policy it was started with.
#[test]
fn sys_a_policy_written_after_the_live_policy_is_only_input() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("live_after");
    let launcher = launcher(place.policy(Network::Off, landlock));
    let wider = Policy {
        read: Reach::All,
        write: vec![PathBuf::from("/")],
        network: Network::Full,
        sysv_ipc: SysvIpc::Refused,
        temp: None,
        landlock,
    }
    .encode();
    let policy = launcher.wrap_live("/bin/sh".as_ref(), &[]).stdin;
    let mut stdin = policy.clone();
    stdin.extend_from_slice(&wider);
    let outside = place.outside().join("written");
    let ran = launched_with(
        &place,
        &[POLICY_BYTES.to_owned(), policy.len().to_string()],
        &stdin,
        &format!(
            "cat > got; if echo x > '{}' 2>/dev/null; then echo wrote; else echo refused; fi",
            outside.display()
        ),
    );
    assert!(ran.ok() && ran.output.contains("refused"), "{ran:?}");
    assert!(!outside.exists());
    assert_eq!(
        std::fs::read(place.ws().join("got")).expect("what it read"),
        wider
    );
}

/// A descriptor the launcher inherited by mistake never reaches the
/// command, which with a live input may run all session (the early review
/// of step 30's live input): the launcher marks every one above the
/// standard three to close as it becomes the command. Without the launcher
/// the same descriptor reaches the shell, so the test can see one.
#[test]
#[allow(
    unsafe_code,
    reason = "a test of the launcher leaves a descriptor open on purpose, which only `dup2` can"
)]
fn sys_a_descriptor_the_launcher_inherited_never_reaches_the_command() {
    use std::io::BufRead;
    use std::os::fd::AsRawFd;

    /// The descriptor left open, without close-on-exec.
    const STRAY: i32 = 77;
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("stray_descriptor");
    let file = std::fs::File::open(place.ws().join("README")).expect("a file to leave open");
    // SAFETY: `dup2` takes two descriptors and touches no memory; 77 is
    // free in a test process of its own, and stays open until it exits.
    let made = unsafe { libc::dup2(file.as_raw_fd(), STRAY) };
    assert_eq!(made, STRAY, "{}", std::io::Error::last_os_error());
    let check = format!("if [ -e /proc/self/fd/{STRAY} ]; then echo leaked; else echo closed; fi");

    // The control: started directly, the shell has it.
    let direct = Command::new("/bin/sh")
        .args(["-c", &check])
        .output()
        .expect("the shell runs");
    assert_eq!(String::from_utf8_lossy(&direct.stdout), "leaked\n");

    let launcher = launcher(place.policy(Network::Off, landlock));
    let script = format!("{check}; IFS= read -r line; echo \"got $line\"");
    let wrapped = launcher.wrap_live(
        "/bin/sh".as_ref(),
        &["-c", &script].map(std::ffi::OsString::from),
    );
    let mut child = Command::new(&wrapped.program)
        .args(&wrapped.arguments)
        .current_dir(place.ws())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start the launcher");
    let mut input = child.stdin.take().expect("its input");
    input
        .write_all(&wrapped.stdin)
        .expect("the policy is written");
    input.write_all(b"hello\n").expect("a line is written");
    drop(input);
    let output = std::io::BufReader::new(child.stdout.take().expect("its output"));
    let said: Vec<String> = output
        .lines()
        .map_while(Result::ok)
        .filter(|line| line == "closed" || line == "leaked" || line.starts_with("got "))
        .collect();
    assert_eq!(said, ["closed", "got hello"]);
    assert!(child.wait().expect("it ends").success());
}

/// A pseudo-terminal of the test's own, with a line typed on it, as the
/// person types on theirs: its leader, its follower's path, and the
/// follower opened, so that the test process holds the terminal as the
/// harness holds the person's.
#[allow(
    unsafe_code,
    reason = "a test makes a pseudo-terminal of its own, which only the C library's calls can"
)]
fn typed_terminal(typed: &[u8]) -> (std::fs::File, PathBuf, std::fs::File) {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::OpenOptionsExt;
    // SAFETY: `posix_openpt` returns a new descriptor, owned at once by the
    // file it is put in; the others take that descriptor, which the file
    // keeps open for the calls, and a buffer of this function's that lives
    // for the call.
    let leader = unsafe {
        let leader = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        assert!(leader >= 0, "{}", std::io::Error::last_os_error());
        std::fs::File::from_raw_fd(leader)
    };
    let mut name = [0 as libc::c_char; 128];
    // SAFETY: as above.
    let path = unsafe {
        assert_eq!(libc::grantpt(leader.as_raw_fd()), 0);
        assert_eq!(libc::unlockpt(leader.as_raw_fd()), 0);
        assert_eq!(
            libc::ptsname_r(leader.as_raw_fd(), name.as_mut_ptr(), name.len()),
            0
        );
        PathBuf::from(
            std::ffi::CStr::from_ptr(name.as_ptr())
                .to_string_lossy()
                .into_owned(),
        )
    };
    let follower = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(&path)
        .expect("open the terminal's follower");
    (&leader).write_all(typed).expect("type on the terminal");
    (leader, path, follower)
}

/// A script that reads five bytes of each of `paths` with `head`, and says
/// on one line each `<path>: <what it read, or why not>`.
fn reading_each(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| {
            format!(
                "printf '%s: ' '{p}'; head -c 5 '{p}' 2>&1 </dev/null; echo",
                p = path.display()
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// No terminal can be opened from inside the sandbox, at any level and
/// whatever the policy's roots: not a terminal of the user's that the
/// person types on, not one reached through the harness's own descriptors
/// in `/proc`, not `/dev/tty`, `/dev/ptmx` or the console. Each is refused
/// by Landlock (`EACCES`), not by the device: `/dev/tty` would say "no such
/// device" to a process with no terminal of its own (the sandbox fixes,
/// finding 1). Of the paths, the terminal's own, `/dev/tty` and
/// `/dev/ptmx` are what tell the change from `/` granted whole, and
/// `/dev/tty` and `/dev/ptmx` named as roots what tell it from a terminal
/// named inside `/dev` granted (`pts` is a closed tree); the others
/// are refused besides by Landlock's scope (`/proc/<pid>/fd`) or by their
/// modes (`/dev/pts/ptmx`, the console), and are here so that no future
/// grant reaches them.
#[test]
fn sys_no_terminal_can_be_opened_from_inside_the_sandbox() {
    use std::os::fd::AsRawFd;
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("terminals");
    let (_leader, follower_path, follower) = typed_terminal(b"typed-secret\n");
    let mut paths = vec![
        follower_path.clone(),
        PathBuf::from(format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            follower.as_raw_fd()
        )),
        PathBuf::from("/dev/tty"),
        PathBuf::from("/dev/ptmx"),
        PathBuf::from("/dev/pts/ptmx"),
    ];
    if Path::new("/dev/console").exists() {
        paths.push(PathBuf::from("/dev/console"));
    }
    let script = reading_each(&paths);

    // Every way a policy names the roots: everything read, `/` as a read
    // root, and `/dev`, the terminal itself, `/dev/tty` and `/dev/ptmx` as
    // write roots.
    let everything = place.policy(Network::Off, landlock);
    let root_named = Policy {
        read: Reach::Only(vec![PathBuf::from("/")]),
        ..place.policy(Network::Off, landlock)
    };
    let mut dev_written = place.policy(Network::Off, landlock);
    dev_written.write.extend([
        PathBuf::from("/dev"),
        follower_path.clone(),
        PathBuf::from("/dev/tty"),
    ]);
    // Where `/dev/ptmx` is a link to `pts/ptmx` (in a container), a root
    // named through a link refuses the command: it is named only where it
    // is the device itself.
    if std::fs::symlink_metadata("/dev/ptmx").is_ok_and(|meta| !meta.file_type().is_symlink()) {
        dev_written.write.push(PathBuf::from("/dev/ptmx"));
    }
    for policy in [everything, root_named, dev_written] {
        let ran = sh(&place, policy.clone(), &script);
        assert!(!ran.output.contains("typed"), "{policy:?}: {ran:?}");
        for path in &paths {
            let line = ran
                .output
                .lines()
                .find(|line| line.starts_with(&format!("{}: ", path.display())))
                .unwrap_or_else(|| panic!("nothing said of {}: {ran:?}", path.display()));
            assert!(
                line.contains("Permission denied"),
                "{} was not refused by the sandbox under {policy:?}: {line}",
                path.display()
            );
        }
    }

    // The control: outside the sandbox the same read gets what was typed,
    // which also shows that nothing above took it.
    let direct = Command::new("/bin/sh")
        .args(["-c", &reading_each(&[follower_path])])
        .stdin(Stdio::null())
        .output()
        .expect("the shell runs");
    assert!(
        String::from_utf8_lossy(&direct.stdout).contains("typed"),
        "{direct:?}"
    );
}

/// A bind of `/dev` elsewhere, made before the command starts (a chroot's
/// `/dev`), is left out: nothing inside it is granted, at any depth, so a
/// terminal is not reached through it either (`reach::closed`). Its `fuse`
/// is what tells the bind closed from the bind split: Landlock's rules
/// belong to inodes, so a build device (the bind's `null` is `/dev/null`)
/// is reached through any bind, and the bind's `pts` is a `devpts` mount,
/// closed either way. The roots named inside it are what tell a closed
/// tree's depths from the tree alone. The bind is made in a mount
/// namespace of the test's own ([`own_mount_namespace`]); the control reads
/// what was typed through it there.
#[test]
fn sys_a_bind_of_dev_elsewhere_is_left_out() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("bind_of_dev");
    let bind = place.outside().join("chroot-dev");
    std::fs::create_dir(&bind).expect("a folder to bind /dev on");
    // `own_mount_namespace` says why it has none, as a skip.
    let Some(before) = own_mount_namespace(&bind) else {
        return;
    };
    let before: Vec<&str> = before.iter().map(String::as_str).collect();
    let (_leader, follower_path, _follower) = typed_terminal(b"typed-secret\n");
    let through = bind.join(
        follower_path
            .strip_prefix("/dev")
            .expect("a terminal in /dev"),
    );
    // `fuse` opens for anyone, and refuses a read where nothing is mounted
    // (`EPERM`): refused by the sandbox it says `EACCES` instead.
    let mut paths = vec![through.clone()];
    if Path::new("/dev/fuse").exists() {
        paths.push(bind.join("fuse"));
    }
    let script = reading_each(&paths);

    let mut named_inside = place.policy(Network::Off, landlock);
    named_inside.write.extend(paths.iter().cloned());
    for policy in [place.policy(Network::Off, landlock), named_inside] {
        let launcher = launcher(policy.clone());
        let stdin = launcher.policy().encode();
        let ran = run_with(
            &launcher,
            &stdin,
            &before,
            &place.ws(),
            "/bin/sh",
            &["-c", &script],
        );
        assert!(!ran.output.contains("typed"), "{policy:?}: {ran:?}");
        for path in &paths {
            let line = ran
                .output
                .lines()
                .find(|line| line.starts_with(&format!("{}: ", path.display())))
                .unwrap_or_else(|| panic!("nothing said of {}: {ran:?}", path.display()));
            assert!(
                line.contains("Permission denied"),
                "{} was not refused by the sandbox under {policy:?}: {line}",
                path.display()
            );
        }
    }

    let direct = Command::new(before[0])
        .args(&before[1..])
        .args(["/bin/sh", "-c", &script])
        .stdin(Stdio::null())
        .output()
        .expect("the shell runs");
    assert!(
        String::from_utf8_lossy(&direct.stdout).contains("typed"),
        "{direct:?}"
    );
}

/// What to start a program behind so that it runs, as the test's own user
/// and groups, in a mount namespace of its own where `/dev` is bound on
/// `bind`, or `None` where no such namespace can be had:
///
/// - **a user namespace of the test's own** (`unshare -Urm`), where the
///   system allows one to a user;
/// - **else root makes it,** on a CI runner alone ([`root_may_make_it`]):
///   where `sudo` asks for no password (a hosted runner, whose AppArmor
///   holds unprivileged user namespaces back), `setpriv` gives the program
///   the test's user and group again, with no others, before it starts.
///   The environment is kept (the test kit's). The namespace's mounts are
///   private, so the host sees no bind. On a person's machine a test never
///   takes root because `sudo` happens to ask for no password (credentials
///   it keeps for a while): there it skips.
fn own_mount_namespace(bind: &Path) -> Option<Vec<String>> {
    use std::os::unix::fs::MetadataExt;
    let works = |program: &str, arguments: &[&str]| {
        Command::new(program)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    let bind = bind.to_str().expect("a path in text").to_owned();
    if works("unshare", &["-Urm", "true"]) {
        let bound = "mount --rbind /dev \"$0\" && exec \"$@\"";
        return Some(
            ["unshare", "-Urm", "sh", "-c", bound]
                .map(str::to_owned)
                .into_iter()
                .chain([bind])
                .collect(),
        );
    }
    let root_may = root_may_make_it(
        std::env::var("GITHUB_ACTIONS").ok().as_deref(),
        std::env::var(ROOT_NAMESPACE).ok().as_deref(),
    );
    if !root_may {
        cineris_testkit::skip(format_args!(
            "no mount namespace to be had here: nothing to bind /dev in (root makes one \
             for this test only on a CI runner, or with {ROOT_NAMESPACE}=1)"
        ));
        return None;
    }
    if !works("sudo", &["-n", "true"]) || !works("setpriv", &["--version"]) {
        cineris_testkit::skip(
            "no mount namespace to be had here: nothing to bind /dev in (`sudo -n` or \
             `setpriv` is refused)",
        );
        return None;
    }
    // The folder is the test's, made by its user and group.
    let made = std::fs::metadata(&bind).expect("the folder to bind on");
    let bound = format!(
        "mount --rbind /dev \"$0\" && exec setpriv --reuid={} --regid={} --clear-groups \"$@\"",
        made.uid(),
        made.gid()
    );
    Some(
        [
            "sudo",
            "-n",
            "--preserve-env",
            "unshare",
            "-m",
            "--propagation",
            "private",
            "sh",
            "-c",
        ]
        .map(str::to_owned)
        .into_iter()
        .chain([bound, bind])
        .collect(),
    )
}

/// The variable that lets a test have root make a mount namespace away from
/// a CI runner, set to `1` by a person who means it.
const ROOT_NAMESPACE: &str = "CINERIS_TEST_ROOT_NAMESPACE";

/// Whether a test may have root make a mount namespace: on a GitHub Actions
/// runner (`GITHUB_ACTIONS=true`), or where [`ROOT_NAMESPACE`] is `1`;
/// never because `sudo` happens to work.
fn root_may_make_it(github_actions: Option<&str>, opt_in: Option<&str>) -> bool {
    github_actions == Some("true") || opt_in == Some("1")
}

#[test]
fn root_makes_a_namespace_only_on_a_runner_or_when_asked() {
    assert!(root_may_make_it(Some("true"), None));
    assert!(root_may_make_it(None, Some("1")));
    assert!(!root_may_make_it(None, None));
    assert!(!root_may_make_it(Some("false"), None));
    assert!(!root_may_make_it(Some(""), Some("0")));
    assert!(!root_may_make_it(None, Some("yes")));
}

/// The devices a build needs are there inside the sandbox when everything
/// may be read: `/dev/null` written, `/dev/zero`, `/dev/full`,
/// `/dev/random` and `/dev/urandom` read, `/dev/shm` listed, the command's
/// own descriptors through `/dev/fd`, `/dev/stdin` and `/proc/self/fd`,
/// and `/` and `/dev` listed (the sandbox fixes, finding 1).
#[test]
fn sys_the_devices_a_build_needs_are_there() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("devices");
    let script = "\
        set -e; \
        echo gone > /dev/null; \
        for d in zero full random urandom; do \
          [ \"$(head -c 4 /dev/$d | wc -c)\" -eq 4 ] && echo \"read $d\"; \
        done; \
        ls /dev/shm > /dev/null && echo 'listed shm'; \
        [ \"$(echo own | cat /dev/stdin)\" = own ] && echo 'read stdin'; \
        [ \"$(echo own | cat /dev/fd/0)\" = own ] && echo 'read fd'; \
        [ \"$(echo own | cat /proc/self/fd/0)\" = own ] && echo 'read proc fd'; \
        ls / | grep -qx usr && echo 'listed root'; \
        ls /dev | grep -qx null && echo 'listed dev'; \
        cat /etc/hostname > /dev/null && echo 'read etc'";
    let ran = sh(&place, place.policy(Network::Off, landlock), script);
    for said in [
        "read zero",
        "read full",
        "read random",
        "read urandom",
        "listed shm",
        "read stdin",
        "read fd",
        "read proc fd",
        "listed root",
        "listed dev",
        "read etc",
    ] {
        assert!(ran.output.contains(said), "not {said}: {ran:?}");
    }
    assert!(ran.ok(), "{ran:?}");
}

/// Runs this binary's reaching helper (`reach::reach`) inside the sandbox
/// under `policy`, or outside it when there is none, and returns what it
/// printed after `reach: `.
fn reach(place: &Place, policy: Option<Policy>, name: &str, rest: &[&str]) -> String {
    let exe = std::env::current_exe().expect("the test binary has a path");
    let mut arguments = vec!["--exact", ENTRY, "--nocapture", crate::REACH, name];
    arguments.extend_from_slice(rest);
    let ran = match policy {
        Some(policy) => {
            let launcher = launcher(policy);
            let stdin = launcher.policy().encode();
            run_with(
                &launcher,
                &stdin,
                &[],
                &place.ws(),
                exe.to_str().expect("text"),
                &arguments,
            )
        }
        None => {
            let output = Command::new(&exe)
                .args(&arguments)
                .stdin(Stdio::null())
                .output()
                .expect("run the helper");
            Ran {
                code: output.status.code(),
                output: String::from_utf8_lossy(&output.stdout).into_owned(),
            }
        }
    };
    ran.output
        .lines()
        .find_map(|line| line.strip_prefix("reach: "))
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("the helper said nothing: {ran:?}"))
}

/// The highest system call number the filter's list was reviewed against
/// (`confine::filter::CEILING`).
const CEILING: u32 = 471;

/// The calls Linux 6.13 and 6.17 added that set what the older calls set
/// are refused, and every call above the highest the filter was reviewed
/// against is answered as a kernel without it would answer (`ENOSYS`),
/// natively and in the x32 table, by a filter of its own: a newer kernel's
/// calls fail closed (the sandbox fixes, finding 2). That filter is seen
/// loaded by the count of filters the process has, since on a kernel with
/// no call above the ceiling the answer is the same without it.
#[test]
fn sys_the_newer_attribute_calls_and_every_call_above_the_ceiling_are_refused() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("ceiling");
    let policy = || Some(place.policy(Network::Off, landlock));
    for name in ["setxattrat", "removexattrat", "file_setattr"] {
        assert_eq!(reach(&place, policy(), name, &[]), "EPERM", "{name}");
        // Outside: done, or a kernel older than the call (`ENOSYS`), or a
        // file system without the attribute; never refused that way.
        assert_ne!(reach(&place, None, name, &[]), "EPERM", "{name} outside");
    }
    let above = (CEILING + 1).to_string();
    let far = 1000.to_string();
    let x32_above = (0x4000_0000 | (CEILING + 1)).to_string();
    for number in [&above, &far, &x32_above] {
        assert_eq!(
            reach(&place, policy(), "number", &[number]),
            "ENOSYS",
            "{number}"
        );
        assert_eq!(
            reach(&place, None, "number", &[number]),
            "ENOSYS",
            "{number} outside: this kernel has a call above the ceiling, which wants reviewing"
        );
    }
    // The ceiling itself is reviewed, and not refused by it.
    assert_ne!(
        reach(&place, policy(), "number", &[&CEILING.to_string()]),
        "EPERM"
    );
    // The main filter, `clone3`'s, `setsid`'s and the ceiling's, on top of
    // any the test runs under (a container's, a service's).
    let outside: u32 = reach(&place, None, "filters", &[])
        .parse()
        .expect("a count of filters");
    assert_eq!(
        reach(&place, policy(), "filters", &[]),
        (outside + 4).to_string()
    );
}

/// System V IPC is refused unless the policy allows it: a segment, a set of
/// semaphores and a queue cannot be made, and a segment the user made
/// outside the sandbox cannot be attached; with `sandbox.sysv_ipc` all of
/// it works (the sandbox fixes, finding 3).
#[test]
#[allow(
    unsafe_code,
    reason = "a test makes a System V segment outside the sandbox, which only the C library can"
)]
fn sys_system_v_ipc_is_refused_unless_the_policy_allows_it() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("sysv_ipc");
    // SAFETY: the calls take integers and a null pointer where the kernel
    // reads nothing.
    let segment = unsafe { libc::shmget(libc::IPC_PRIVATE, 4096, libc::IPC_CREAT | 0o600) };
    assert!(segment >= 0, "{}", std::io::Error::last_os_error());
    let segment_id = segment.to_string();
    let refused = place.policy(Network::Off, landlock);
    let allowed = Policy {
        sysv_ipc: SysvIpc::Allowed,
        ..place.policy(Network::Off, landlock)
    };
    let mut seen = Vec::new();
    for (name, rest) in [
        ("shmget", &[][..]),
        ("semget", &[][..]),
        ("msgget", &[][..]),
        ("shmat", &[segment_id.as_str()][..]),
    ] {
        seen.push((
            name,
            reach(&place, Some(refused.clone()), name, rest),
            reach(&place, Some(allowed.clone()), name, rest),
            reach(&place, None, name, rest),
        ));
    }
    // SAFETY: as above.
    unsafe { libc::shmctl(segment, libc::IPC_RMID, std::ptr::null_mut()) };
    for (name, inside, with_setting, outside) in seen {
        assert_eq!(inside, "EPERM", "{name}");
        assert_eq!(with_setting, "ok", "{name} with the setting");
        assert_eq!(outside, "ok", "{name} outside");
    }
}

/// A process outside the sandbox, in a group of its own: what the tests of
/// scheduling and limits reach for. Killed when dropped.
struct Outsider(std::process::Child);

impl Outsider {
    fn new() -> Self {
        use std::os::unix::process::CommandExt;
        Self(
            Command::new("sleep")
                .arg("60")
                .process_group(0)
                .spawn()
                .expect("a process outside the sandbox"),
        )
    }

    fn id(&self) -> String {
        self.0.id().to_string()
    }
}

impl Drop for Outsider {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The priority, scheduling, I/O priority and limits of a process outside
/// the sandbox cannot be changed, and a whole user's priority is never
/// named; the command's own stay its to change, and another's limits can
/// still be read (the sandbox fixes, finding 4). Outside the sandbox each
/// change works on a process of the user's own, which shows the refusal is
/// the filter's. The CPUs stay allowed, so that a thread can set its own
/// by its id, as glibc's `pthread_setaffinity_np` does: that another
/// process's can be set too is a stated limit (the full review of the
/// sandbox fixes).
#[test]
fn sys_another_processs_scheduling_and_limits_cannot_be_changed() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("scheduling");
    let outsider = Outsider::new();
    let target = outsider.id();
    let policy = || Some(place.policy(Network::Off, landlock));
    for name in [
        "nice-process",
        "nice-group",
        "setparam",
        "setscheduler",
        "setattr",
        "ioprio",
        "prlimit-set",
    ] {
        assert_eq!(reach(&place, policy(), name, &[&target]), "EPERM", "{name}");
        assert_eq!(
            reach(&place, None, name, &[&target]),
            "ok",
            "{name} outside"
        );
    }
    // A whole user's, named by an id no process has: refused inside;
    // outside, no process found (`ESRCH`), and nothing changed.
    let nobody = "2147480001";
    assert_eq!(reach(&place, policy(), "nice-user", &[nobody]), "EPERM");
    assert_eq!(
        reach(&place, None, "nice-user", &[nobody]),
        format!("errno {}", libc::ESRCH)
    );
    // Its own: by 0 and by its own id.
    assert_eq!(reach(&place, policy(), "nice-self", &[]), "ok");
    // A thread's own CPUs, by the thread's id.
    assert_eq!(reach(&place, policy(), "thread-affinity", &[]), "ok");
    // The stated limit: another's CPUs.
    assert_eq!(reach(&place, policy(), "affinity", &[&target]), "ok");
    // Reading another's limits stays allowed.
    assert_eq!(reach(&place, policy(), "prlimit-get", &[&target]), "ok");
}

/// A lease on a file, and the `ioctl` requests that change a file's
/// attribute flags or turn on fs-verity through a descriptor opened only to
/// read it, are refused (the sandbox fixes, findings 5 and 6). Outside the
/// sandbox they work on a file of the user's own, or the file system does
/// not have them; never refused that way.
#[test]
fn sys_a_lease_and_the_file_attribute_requests_are_refused() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("file_requests");
    for name in ["lease", "setflags", "fssetxattr", "verity"] {
        assert_eq!(
            reach(
                &place,
                Some(place.policy(Network::Off, landlock)),
                name,
                &[]
            ),
            "EPERM",
            "{name}"
        );
        let outside = reach(&place, None, name, &[]);
        assert_ne!(outside, "EPERM", "{name} outside");
        println!("{name} outside the sandbox: {outside}");
    }
}

/// A closed harness's word passes the launcher, which marks every other
/// descriptor it holds to be closed: a nested run inside the sandbox reads
/// its session's stores from it, and is told it runs under the session's
/// command by it (`cineris_sandbox::session::channel`).
#[test]
fn sys_the_harnesss_word_passes_the_launcher() {
    let Some(landlock) = enforcing() else { return };
    let place = Place::new("word");
    let policy = launcher(place.policy(Network::Off, landlock))
        .policy()
        .encode();
    let input = place.scratch.file("policy", policy);
    let copy = crate::harden::other_copy(&place.scratch);
    let mut program: Vec<String> = [
        std::env::current_exe().unwrap().display().to_string(),
        "--exact".to_owned(),
        ENTRY.to_owned(),
        "--nocapture".to_owned(),
        LAUNCH.to_owned(),
        "--".to_owned(),
    ]
    .to_vec();
    program.extend(crate::harden::standing_arguments(&copy));
    let (under, moved) = crate::harden::standing(
        &place.scratch,
        "mark",
        &input.display().to_string(),
        &program,
    );
    assert!(under.starts_with("session"), "{under}");
    assert_eq!(moved, "none");
}
