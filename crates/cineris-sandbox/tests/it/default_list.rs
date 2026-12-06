//! The harness's token's default list closed, for real, under a standard
//! user's token (`cineris_sandbox::harden`, `cineris_base::start`; the
//! signed approvals' part "the default list").
//!
//! A hosted runner's user is an administrator, and the closed list gives
//! the Administrators group every right: every failure a closed list causes
//! is hidden there. So each test makes a token shaped like a standard
//! user's (medium integrity, the Administrators group for denying only,
//! every privilege but the one every user holds taken away, the user as
//! its owner and the user's own default list), as the design's probe did,
//! and runs this binary again under it as a harness: it closes itself,
//! does one kind of thing, and writes what came of it, a `key: value` line
//! at a time, to a report this test then judges.

#![allow(
    unsafe_code,
    reason = "a token made for a standard user, a process started under it, and a process's \
              own token, threads and named objects are only reachable through the system's calls"
)]

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;
use std::time::Duration;

use cineris_base::start::{self, Flags};
use cineris_sandbox::tree::{Output, ReadOutcome, Tree};
use cineris_testkit::children::{ChildSpec, Roll};
use windows_sys::Win32::Foundation::{
    CloseHandle, DuplicateHandle, FALSE, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW, GetSecurityInfo,
    SDDL_REVISION_1, SE_WINDOW_OBJECT, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACL, CreateRestrictedToken, CreateWellKnownSid, DACL_SECURITY_INFORMATION,
    GetSecurityDescriptorDacl, GetTokenInformation, InitializeSecurityDescriptor,
    LUID_AND_ATTRIBUTES, PSID, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SID_AND_ATTRIBUTES,
    SetSecurityDescriptorDacl, SetTokenInformation, TOKEN_ALL_ACCESS, TOKEN_DEFAULT_DACL,
    TOKEN_GROUPS, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_OWNER, TOKEN_PRIVILEGES,
    TOKEN_QUERY, TOKEN_USER, TokenDefaultDacl, TokenIntegrityLevel, TokenLogonSid, TokenOwner,
    TokenPrivileges, TokenUser, WinBuiltinAdministratorsSid,
};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::StationsAndDesktops::{OpenDesktopW, OpenWindowStationW};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessAsUserW, CreateSemaphoreW, GetCurrentProcess, OpenProcess,
    OpenProcessToken, OpenSemaphoreW, OpenThread, PROCESS_INFORMATION, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SUSPEND_RESUME, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, PROCESS_VM_READ, PTP_CALLBACK_INSTANCE, SEMAPHORE_MODIFY_STATE,
    STARTUPINFOW, THREAD_GET_CONTEXT, THREAD_SET_CONTEXT, THREAD_SUSPEND_RESUME,
    TrySubmitThreadpoolCallback, WaitForSingleObject,
};

/// The harness, run under the standard user's token: `HARNESS -- <report>
/// <scenario>`.
const HARNESS: &str = "cin-default-list-harness";

/// A process the harness starts: says what it can do, starts a
/// grandchild, and waits for its input to end: `CHILD -- <semaphore>`.
const CHILD: &str = "cin-default-list-child";

/// The child's child: opens the semaphore its parent made, by name, and
/// says so: `GRANDCHILD -- <semaphore>`.
const GRANDCHILD: &str = "cin-default-list-grandchild";

/// How long a test waits for the harness, kept under the tier's stop.
const HARNESS_LIMIT: Duration = Duration::from_secs(45);

/// How long the harness waits for one thing it started.
const LIMIT: Duration = Duration::from_secs(20);

/// `winnt.h`'s `READ_CONTROL`.
const READ_CONTROL: u32 = 0x0002_0000;

/// `winnt.h`'s `WRITE_DAC`.
const WRITE_DAC: u32 = 0x0004_0000;

/// What is asked of a started process by its id, as another program of
/// the user would ask it: the rights the closed list keeps, then the ones
/// it does not.
const BY_ID: [(&str, u32); 5] = [
    ("synchronize", PROCESS_SYNCHRONIZE),
    ("suspend_resume", PROCESS_SUSPEND_RESUME),
    ("query_limited", PROCESS_QUERY_LIMITED_INFORMATION),
    ("terminate", PROCESS_TERMINATE),
    ("vm_read", PROCESS_VM_READ),
];

/// What the harness asks of the handle the start gave it: every right it
/// needs of its own child.
const CREATOR: u32 =
    PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_INFORMATION | PROCESS_VM_READ;

/// Runs a role this binary was started in, if it was: called first by the
/// crate's `child_entry`, and ends the process when it has.
pub(crate) fn role(arguments: &[String]) {
    let after = |role: &str| -> Option<Vec<String>> {
        let at = arguments.iter().position(|argument| argument == role)?;
        Some(arguments[at + 2..].to_vec())
    };
    let code = if let Some(rest) = after(HARNESS) {
        harness(Path::new(&rest[0]), &rest[1])
    } else if let Some(rest) = after(CHILD) {
        child(&rest[0])
    } else if let Some(rest) = after(GRANDCHILD) {
        grandchild(&rest[0])
    } else {
        return;
    };
    #[expect(clippy::exit, reason = "a role ends when it has done its part")]
    std::process::exit(code);
}

/// This binary run again in `role`, with `rest` after it.
fn in_role(role: &str, rest: &[&str]) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", crate::ENTRY, "--nocapture", role, "--"])
        .args(rest);
    command
}

// ---------------------------------------------------------------------
// The tests: each runs one scenario under the standard user's token.
// ---------------------------------------------------------------------

/// Each kind of start under the closed list: the harness's start
/// (`start::spawn`: its git, the shell asked its version, the external
/// editor, the guard and the interrupt's helper) and a process tree's
/// (`Tree::spawn`: commands, checks, MCP servers). The child opens its own
/// token, has the user's original default list, makes a semaphore its own
/// child opens by name, starts that child, which another program of the
/// user may open as before, and its output comes through its pipes. The
/// harness can do with it all it did; another program of the user may
/// only wait on it and suspend it. And a pipe made plainly fails, which is
/// why none is.
#[test]
fn sys_each_kind_of_start_is_an_ordinary_process_under_the_closed_list() {
    let report = as_standard_user("starts");
    let said = |key: &str| said(&report, key);
    assert_eq!(said("harden"), "ok");
    assert_ne!(said("original"), said("closed"), "the list was not closed");
    assert!(
        said("plain_pipe").starts_with("denied(5)"),
        "a pipe made plainly under the closed list: {}",
        said("plain_pipe")
    );
    assert_eq!(said("pipe"), "ok");
    for kind in ["spawn", "tree"] {
        let at = |key: &str| said(&format!("{kind}.{key}"));
        assert_eq!(at("started"), "ok", "{kind}");
        assert_eq!(at("token"), "ok", "{kind}: the child opens its own token");
        assert_eq!(
            at("default"),
            said("original"),
            "{kind}: the child's default list"
        );
        assert_eq!(at("semaphore"), "ok", "{kind}: the child makes a semaphore");
        assert_eq!(
            at("grandchild_semaphore"),
            "ok",
            "{kind}: its child opens it by name"
        );
        assert_eq!(
            at("grandchild_by_id"),
            "ok",
            "{kind}: what it starts is open to the user as before"
        );
        assert_eq!(at("exit"), "0", "{kind}");
        // Another program of the user may wait on the command's own
        // process and suspend it, and nothing else.
        assert_eq!(
            at("by_id"),
            "synchronize=ok suspend_resume=ok query_limited=denied(5) terminate=denied(5) \
             vm_read=denied(5)",
            "{kind}"
        );
    }
    assert_eq!(said("spawn.creator"), "ok", "the harness's own handle");
}

/// No thread of the harness is open at any moment while it starts
/// children: a loop of starts, while other threads make the system's pool
/// grow and make threads of their own, judging every thread of the harness
/// after each start, as another program of the user would open it.
#[test]
fn sys_no_thread_of_the_harness_is_open_while_it_starts_children() {
    let report = as_standard_user("window");
    let said = |key: &str| said(&report, key);
    assert_eq!(said("harden"), "ok");
    assert_eq!(said("starts"), "40");
    assert_eq!(said("open"), "none", "threads open after a start");
    let seen: usize = said("threads_seen").parse().unwrap();
    assert!(seen > 4, "the pool and the threads were made: {seen}");
}

/// What the owner listed as possibly broken by the closed list: the
/// harness's own git, a pipeline in Git for Windows's `bash` where the
/// runner has it, `cmd`'s and PowerShell's, and an app execution alias
/// (`winget.exe`) where there is one.
#[test]
fn sys_git_shells_and_aliases_run_under_the_closed_list() {
    let report = as_standard_user("programs");
    let said = |key: &str| said(&report, key);
    assert_eq!(said("harden"), "ok");
    assert!(said("git").starts_with("git version"), "{}", said("git"));
    assert_eq!(said("cmd"), "x", "a pipeline in cmd");
    assert_eq!(said("powershell"), "3", "a pipeline in PowerShell");
    match said("bash").as_str() {
        "not installed" => eprintln!("no Git for Windows bash on this machine"),
        bash => assert_eq!(bash, "b c", "a pipeline in bash"),
    }
    match said("alias").as_str() {
        "not installed" => eprintln!("no winget alias on this machine"),
        alias => assert_eq!(alias, "0", "winget.exe --version"),
    }
}

/// Ctrl-Break through the interrupt's helper reaches a command under the
/// closed list, and the job's member check, which opens the tree's
/// processes by id only to wait on them and ask the limited questions,
/// tells what the command left.
#[test]
fn sys_the_interrupt_and_the_member_check_work_under_the_closed_list() {
    let report = as_standard_user("interrupt");
    let said = |key: &str| said(&report, key);
    assert_eq!(said("harden"), "ok");
    assert_eq!(said("interrupt"), "ok");
    assert_eq!(
        said("parent_gone"),
        "true",
        "the command ignored the interrupt"
    );
    assert_eq!(said("grandchild_alive"), "true");
    assert_eq!(
        said("others_running"),
        "1",
        "the grandchild it left; near the command: {}; the job's members just before: {}; just after: {}",
        said("near"),
        said("before"),
        said("after")
    );
    assert_eq!(said("grandchild_gone"), "true", "the tree's end");
}

/// A file the harness writes takes its folder's inheritable entries, and
/// opens again as before; one in a folder whose list gives nothing to
/// inherit takes the closed default list, and not even the harness opens
/// it again (`docs/security.md`, section 3, which states it).
#[test]
fn sys_a_file_takes_its_folders_list_or_the_closed_one() {
    let report = as_standard_user("files");
    let said = |key: &str| said(&report, key);
    assert_eq!(said("harden"), "ok");
    assert_eq!(said("inherits.write"), "ok");
    assert_eq!(said("inherits.reopen"), "ok");
    assert_eq!(said("nothing.write"), "ok");
    assert_eq!(said("nothing.reopen"), "denied(5)");
}

/// A process a command started, the command's root being closed to its
/// user's limited questions, is still known to be under the session: the
/// line of parents its check walks ends at the root, and the harness is
/// found by its job, which every process of its commands is in (what an
/// approving subcommand run from a command asks).
#[test]
fn sys_a_commands_own_child_is_known_to_be_under_the_session() {
    let report = as_standard_user("standing");
    let said = |key: &str| said(&report, key);
    assert_eq!(said("harden"), "ok");
    assert_eq!(said("mark"), "ok");
    assert!(
        said("under").starts_with("session"),
        "a command's child: {}",
        said("under")
    );
}

/// The member check knows the system's console host in Windows' own form
/// in a closed harness too: a command's console host, ending a moment
/// after the command, answers only to that form, and one it cannot name is
/// counted as something the command left (the diagnosis of the interrupt
/// test's flake, `try` run 47593739354: the volume's device by its letter
/// was refused in such a harness, so the form was not known).
#[test]
fn sys_a_closed_harness_knows_the_console_host_in_windows_own_form() {
    let report = as_standard_user("host");
    let said = |key: &str| said(&report, key);
    assert_eq!(said("harden"), "ok");
    let native = said("native");
    assert!(
        native.starts_with("\\device\\") && native.ends_with("\\windows\\system32\\conhost.exe"),
        "the console host's own form: {native} (the usual form {})",
        said("win32")
    );
}

/// The report's value for `key`.
fn said(report: &BTreeMap<String, String>, key: &str) -> String {
    report
        .get(key)
        .cloned()
        .unwrap_or_else(|| panic!("no {key} in the report: {report:#?}"))
}

// ---------------------------------------------------------------------
// The harness and its children.
// ---------------------------------------------------------------------

/// The harness: reads its original default list, closes itself, runs
/// `scenario`, and says each thing it found in `report`.
fn harness(report: &Path, scenario: &str) -> i32 {
    let mut out = Report::open(report);
    let original = own_default_list();
    out.say("original", &original);
    out.say(
        "harden",
        &match cineris_sandbox::harden::harden() {
            Ok(()) => "ok".to_owned(),
            Err(error) => format!("{error}"),
        },
    );
    out.say("closed", &own_default_list());
    match scenario {
        "starts" => starts(&mut out),
        "window" => window(&mut out),
        "programs" => programs(&mut out),
        "interrupt" => interrupt(&mut out),
        "files" => files(&mut out, report.parent().unwrap()),
        "standing" => standing(&mut out),
        "host" => host(&mut out),
        _ => out.say("scenario", "unknown"),
    }
    out.say("end", "ok");
    0
}

/// [`sys_each_kind_of_start_is_an_ordinary_process_under_the_closed_list`].
fn starts(out: &mut Report) {
    #[expect(
        clippy::disallowed_methods,
        reason = "the control: a pipe made plainly under the closed list"
    )]
    let plain = std::io::pipe();
    out.say("plain_pipe", &verdict(plain.map(drop)));
    out.say(
        "pipe",
        &verdict(start::pipe().and_then(|(mut reader, mut writer)| {
            writer.write_all(b"p")?;
            drop(writer);
            let mut read = Vec::new();
            reader.read_to_end(&mut read)?;
            if read == b"p" {
                Ok(())
            } else {
                Err(std::io::Error::other("the pipe lost its byte"))
            }
        })),
    );
    let semaphore = format!("Local\\cin-default-list-{}", std::process::id());

    // The harness's own start.
    let mut command = in_role(CHILD, &[&format!("{semaphore}-spawn")]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    match start::spawn(&mut command, Flags::NO_CONSOLE) {
        Ok(mut child) => {
            out.say("spawn.started", "ok");
            let mut lines = BufReader::new(child.stdout.take().unwrap());
            loop {
                let mut line = String::new();
                if lines.read_line(&mut line).unwrap_or(0) == 0 || line.trim() == "done" {
                    break;
                }
                if let Some((key, value)) = line.trim().split_once(": ") {
                    out.say(&format!("spawn.{key}"), value);
                }
            }
            out.say("spawn.by_id", &by_id(child.id()));
            out.say(
                "spawn.creator",
                &verdict(duplicate(child.as_raw_handle(), CREATOR).map(drop)),
            );
            drop(child.stdin.take());
            let exit = child
                .wait()
                .map_or(-1, |status| status.code().unwrap_or(-1));
            out.say("spawn.exit", &exit.to_string());
        }
        Err(error) => out.say("spawn.started", &format!("{error}")),
    }

    // A process tree's start.
    let mut command = in_role(CHILD, &[&format!("{semaphore}-tree")]);
    let (input, writer) = start::pipe().unwrap();
    command.stdin(input);
    let (mut output, _stop) = Output::attach(&mut command).unwrap();
    match Tree::spawn(command, None) {
        Ok(tree) => {
            out.say("tree.started", "ok");
            let mut text = String::new();
            let mut buffer = [0_u8; 4096];
            while !text.contains("done\n") && !text.contains("done\r\n") {
                match output.read(&mut buffer) {
                    Ok(ReadOutcome::Bytes(read)) => {
                        text.push_str(&String::from_utf8_lossy(&buffer[..read]));
                    }
                    _ => break,
                }
            }
            for line in text.lines() {
                if let Some((key, value)) = line.trim().split_once(": ") {
                    out.say(&format!("tree.{key}"), value);
                }
            }
            out.say("tree.by_id", &by_id(tree.id()));
            drop(writer);
            let exit = match tree.wait() {
                Ok(cineris_sandbox::tree::Exit::Code(code)) => code.to_string(),
                other => format!("{other:?}"),
            };
            out.say("tree.exit", &exit);
            tree.end();
        }
        Err(error) => out.say("tree.started", &format!("{error}")),
    }
}

/// A child the harness started: says whether it opens its own token, its
/// default list, whether it makes `semaphore`, and what its own child
/// found; says `done`, and waits for its input to end.
fn child(semaphore: &str) -> i32 {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo-handle is always valid; `token` is a live place.
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) };
    println!(
        "token: {}",
        if opened == 0 { last() } else { "ok".to_owned() }
    );
    if opened != 0 {
        // SAFETY: just opened, owned here.
        drop(unsafe { OwnedHandle::from_raw_handle(token) });
    }
    println!("default: {}", own_default_list());
    let name = wide(semaphore);
    // SAFETY: no attributes (the default list), counts, a name ending in a
    // nul.
    let made = unsafe { CreateSemaphoreW(ptr::null(), 0, 1, name.as_ptr()) };
    println!(
        "semaphore: {}",
        if made.is_null() {
            last()
        } else {
            "ok".to_owned()
        }
    );
    // Its own child, started plainly, as a program the command runs is.
    #[expect(
        clippy::disallowed_methods,
        reason = "a command's own child, started as a command starts one"
    )]
    let grandchild = in_role(GRANDCHILD, &[semaphore])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    match grandchild {
        Ok(mut grandchild) => {
            // Its first lines are the test runner's own.
            let said = BufReader::new(grandchild.stdout.take().unwrap())
                .lines()
                .map_while(Result::ok)
                .find_map(|line| line.trim().strip_prefix("semaphore: ").map(str::to_owned))
                .unwrap_or_else(|| "not said".to_owned());
            println!("grandchild_semaphore: {said}");
            // Opened by its id, as another program of the user would.
            // SAFETY: plain values.
            let handle = unsafe {
                OpenProcess(
                    PROCESS_VM_READ | PROCESS_QUERY_INFORMATION,
                    FALSE,
                    grandchild.id(),
                )
            };
            println!(
                "grandchild_by_id: {}",
                if handle.is_null() {
                    last()
                } else {
                    // SAFETY: just opened, owned here.
                    drop(unsafe { OwnedHandle::from_raw_handle(handle) });
                    "ok".to_owned()
                }
            );
            drop(grandchild.stdin.take());
            let _ = grandchild.wait();
        }
        Err(error) => println!("grandchild_semaphore: not started {error}"),
    }
    println!("done");
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
    if !made.is_null() {
        // SAFETY: made above, closed once.
        unsafe { CloseHandle(made) };
    }
    0
}

/// The child's child: opens `semaphore` by name, says whether it could,
/// and waits for its input to end.
fn grandchild(semaphore: &str) -> i32 {
    let name = wide(semaphore);
    // SAFETY: plain values, and a name ending in a nul.
    let opened = unsafe { OpenSemaphoreW(SEMAPHORE_MODIFY_STATE, FALSE, name.as_ptr()) };
    if opened.is_null() {
        println!("semaphore: {}", last());
    } else {
        println!("semaphore: ok");
        // SAFETY: just opened, closed once.
        unsafe { CloseHandle(opened) };
    }
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
    0
}

/// [`sys_no_thread_of_the_harness_is_open_while_it_starts_children`].
fn window(out: &mut Report) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A piece of the pool's work: long enough that the pool makes more
    /// workers while it runs.
    unsafe extern "system" fn work(_instance: PTP_CALLBACK_INSTANCE, _context: *mut c_void) {
        let mut sum = 0_u64;
        for step in 0..200_000_u64 {
            sum = std::hint::black_box(sum.wrapping_add(step));
        }
        std::hint::black_box(sum);
    }

    let stop = Arc::new(AtomicBool::new(false));
    let busy = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                for _ in 0..16 {
                    // SAFETY: a callback that touches nothing it is given,
                    // and the process's own pool.
                    unsafe {
                        TrySubmitThreadpoolCallback(Some(work), ptr::null_mut(), ptr::null())
                    };
                }
                let _ = std::thread::spawn(|| std::hint::black_box(1)).join();
                std::thread::yield_now();
            }
        })
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut open = Vec::new();
    let mut starts = 0;
    for _ in 0..40 {
        let mut command = Command::new("cmd.exe");
        command
            .args(["/d", "/c", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Ok(child) = start::spawn(&mut command, Flags::NO_CONSOLE) {
            starts += 1;
            let _ = child.wait_with_output();
        }
        for thread in threads_of(std::process::id()) {
            seen.insert(thread);
            for (name, right) in [
                ("set_context", THREAD_SET_CONTEXT),
                ("get_context", THREAD_GET_CONTEXT),
                ("suspend_resume", THREAD_SUSPEND_RESUME),
                ("write_dac", WRITE_DAC),
            ] {
                // SAFETY: plain values.
                let handle = unsafe { OpenThread(right, FALSE, thread) };
                if !handle.is_null() {
                    // SAFETY: just opened, owned here.
                    drop(unsafe { OwnedHandle::from_raw_handle(handle) });
                    open.push(format!("{thread}:{name}"));
                }
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    let _ = busy.join();
    out.say("starts", &starts.to_string());
    out.say("threads_seen", &seen.len().to_string());
    out.say(
        "open",
        &if open.is_empty() {
            "none".to_owned()
        } else {
            open.join(" ")
        },
    );
}

/// [`sys_git_shells_and_aliases_run_under_the_closed_list`].
fn programs(out: &mut Report) {
    let here = std::env::temp_dir();
    let git = cineris_base::git::start(&cineris_base::git::AsItIs, &here, &["--version"]);
    out.say(
        "git",
        &match git {
            Ok(child) => match child.wait_with_output() {
                Ok(output) => String::from_utf8_lossy(&output.stdout).trim().to_owned(),
                Err(error) => format!("{error}"),
            },
            Err(error) => format!("{error}"),
        },
    );
    let mut cmd = Command::new("cmd.exe");
    cmd.args(["/d", "/c", "echo x| findstr x"]);
    out.say("cmd", &ran(cmd));
    let mut powershell = Command::new("powershell.exe");
    powershell.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "@(1,2,3) | Measure-Object | ForEach-Object Count",
    ]);
    out.say("powershell", &ran(powershell));
    let bash = Path::new(r"C:\Program Files\Git\bin\bash.exe");
    out.say(
        "bash",
        &if bash.exists() {
            let mut command = Command::new(bash);
            command.args(["-c", "echo a | tr a b; sh -c 'echo c' | cat"]);
            ran(command)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            "not installed".to_owned()
        },
    );
    let alias = std::env::var_os("LOCALAPPDATA")
        .map(|local| PathBuf::from(local).join(r"Microsoft\WindowsApps\winget.exe"));
    out.say(
        "alias",
        &match alias.filter(|alias| alias.symlink_metadata().is_ok()) {
            Some(alias) => {
                let mut command = Command::new(alias);
                command
                    .arg("--version")
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
                match start::spawn(&mut command, Flags::NO_CONSOLE) {
                    Ok(child) => child.wait_with_output().map_or_else(
                        |error| format!("{error}"),
                        |output| output.status.code().unwrap_or(-1).to_string(),
                    ),
                    Err(error) => format!("not started {error}"),
                }
            }
            None => "not installed".to_owned(),
        },
    );
}

/// What `command`, started by the harness's start, wrote, trimmed, or why
/// it did not run.
fn ran(mut command: Command) -> String {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match start::spawn(&mut command, Flags::NO_CONSOLE) {
        Ok(child) => match child.wait_with_output() {
            Ok(output) if output.status.success() => {
                String::from_utf8_lossy(&output.stdout).trim().to_owned()
            }
            Ok(output) => format!(
                "exit {:?}: {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(error) => format!("{error}"),
        },
        Err(error) => format!("not started {error}"),
    }
}

/// [`sys_the_interrupt_and_the_member_check_work_under_the_closed_list`]:
/// the tree tests' interrupt, in a harness that closed itself.
fn interrupt(out: &mut Report) {
    let roll = Roll::new();
    let command = ChildSpec::new(&roll, "parent")
        .with_child(ChildSpec::new(&roll, "grandchild").stubborn())
        .command(crate::ENTRY);
    let guard = crate::guard();
    let tree = match Tree::spawn(command, Some(&guard)) {
        Ok(tree) => tree,
        Err(error) => {
            out.say("interrupt", &format!("not started {error}"));
            return;
        }
    };
    let both = roll.all(&["parent", "grandchild"], LIMIT);
    out.say("interrupt", &verdict(tree.interrupt()));
    out.say("parent_gone", &both[0].gone_within(LIMIT).to_string());
    out.say("grandchild_alive", &both[1].is_alive().to_string());
    let _ = tree.wait();
    let before = tree.members_seen();
    let others = tree.others_running();
    let after = tree.members_seen();
    // What was near the command at that moment, and what each process
    // gives the harness by its id: the diagnosis of a count that is not
    // the one the command left.
    let near = near(&[std::process::id(), tree.id(), both[1].pid()]);
    out.say(
        "others_running",
        &others.map_or_else(|error| format!("{error}"), |count| count.to_string()),
    );
    out.say("near", &near);
    for (key, seen) in [("before", before), ("after", after)] {
        out.say(
            key,
            &seen.map_or_else(
                |error| format!("{error}"),
                |(count, said)| format!("{count} {said}"),
            ),
        );
    }
    tree.end();
    out.say("grandchild_gone", &both[1].gone_within(LIMIT).to_string());
}

/// [`sys_a_commands_own_child_is_known_to_be_under_the_session`]: the
/// harness gives its word, and runs as a command `cmd.exe`, which runs
/// this binary saying where it stands.
fn standing(out: &mut Report) {
    use std::os::windows::process::CommandExt as _;
    out.say("mark", &verdict(cineris_sandbox::session::mark()));
    let exe = std::env::current_exe().unwrap();
    let mut command = Command::new("cmd.exe");
    command.raw_arg(format!(
        "/d /s /c \"\"{}\" --exact {} --nocapture {}\"",
        exe.display(),
        crate::ENTRY,
        crate::harden::STANDING
    ));
    command.stdin(Stdio::null());
    let (mut output, _stop) = Output::attach(&mut command).unwrap();
    let tree = match Tree::spawn(command, None) {
        Ok(tree) => tree,
        Err(error) => {
            out.say("under", &format!("not started {error}"));
            return;
        }
    };
    let mut text = String::new();
    let mut buffer = [0_u8; 4096];
    while let Ok(ReadOutcome::Bytes(read)) = output.read(&mut buffer) {
        text.push_str(&String::from_utf8_lossy(&buffer[..read]));
    }
    let _ = tree.wait();
    tree.end();
    let under = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("under: "))
        .unwrap_or("not said");
    out.say("under", &format!("{under} ({})", text.trim()));
}

/// [`sys_a_closed_harness_knows_the_console_host_in_windows_own_form`]:
/// the forms the member check learns, after the harness closed itself.
fn host(out: &mut Report) {
    match Tree::console_host_forms() {
        Some((win32, native)) => {
            out.say("win32", &win32.display().to_string());
            out.say("native", native.as_deref().unwrap_or("not known"));
        }
        None => out.say("native", "no system folder"),
    }
}

/// [`sys_a_file_takes_its_folders_list_or_the_closed_one`]: the folders
/// are made before by the test's own folder's rules, with lists of their
/// own; the files are made by the closed harness, as `std::fs` makes one.
fn files(out: &mut Report, folder: &Path) {
    for name in ["inherits", "nothing"] {
        let file = folder.join(name).join("written.txt");
        #[expect(
            clippy::disallowed_methods,
            reason = "a file written as the harness's tools write one"
        )]
        let written = std::fs::write(&file, b"x");
        out.say(&format!("{name}.write"), &verdict(written));
        #[expect(
            clippy::disallowed_methods,
            reason = "the file opened again by its name, as an editor would"
        )]
        let reopened = std::fs::read(&file);
        out.say(&format!("{name}.reopen"), &verdict(reopened.map(drop)));
    }
}

// ---------------------------------------------------------------------
// The standard user's token, and a start under it.
// ---------------------------------------------------------------------

/// Runs this binary as a harness under a standard user's token, in
/// `scenario`, and gives back its report.
fn as_standard_user(scenario: &str) -> BTreeMap<String, String> {
    let own = own_token();
    let user = user_of(own.as_raw_handle());
    let folder = std::env::temp_dir().join(format!(
        "cin-default-list-{}-{scenario}",
        std::process::id()
    ));
    // A folder the standard user may write in, whatever the temporary
    // folder's own list, and the scenario's two folders in it.
    make_folder(
        &folder,
        &format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"),
    );
    make_folder(
        &folder.join("inherits"),
        &format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)"),
    );
    make_folder(
        &folder.join("nothing"),
        &format!("D:P(A;;FA;;;{user})(A;;FA;;;SY)"),
    );
    let token = standard_user(&own, &user);
    grant_station(&user);
    let report = folder.join("report.txt");
    let report_text = report.to_string_lossy().into_owned();
    let (process, pid) = start_as(
        token.as_raw_handle(),
        &std::env::current_exe().unwrap(),
        &[
            "--exact",
            crate::ENTRY,
            "--nocapture",
            HARNESS,
            "--",
            &report_text,
            scenario,
        ],
    );
    let limit = u32::try_from(HARNESS_LIMIT.as_millis()).unwrap();
    // SAFETY: the harness's handle, owned here.
    let waited = unsafe { WaitForSingleObject(process.as_raw_handle(), limit) };
    #[expect(
        clippy::disallowed_methods,
        reason = "the report the harness wrote, read once it has ended"
    )]
    let text = std::fs::read_to_string(&report).unwrap_or_default();
    #[expect(clippy::disallowed_methods, reason = "the test's own folder")]
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(
        waited, WAIT_OBJECT_0,
        "the harness {pid} did not end within {HARNESS_LIMIT:?}: {text}"
    );
    let report: BTreeMap<String, String> = text
        .lines()
        .filter_map(|line| line.split_once(": "))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    assert_eq!(
        report.get("end").map(String::as_str),
        Some("ok"),
        "the harness did not finish: {text}"
    );
    report
}

/// This process's token, open to read and make others from.
fn own_token() -> OwnedHandle {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo-handle is always valid; `token` is a live place.
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &raw mut token) };
    assert_ne!(opened, 0, "{}", last());
    // SAFETY: just opened, owned here.
    unsafe { OwnedHandle::from_raw_handle(token) }
}

/// A token shaped like a standard user's, made from `own`: the
/// Administrators group for denying only, every privilege but
/// `SeChangeNotifyPrivilege` (which every user holds) taken away, medium
/// integrity, `user` as its owner, and the default list an ordinary
/// user's token has (the user and SYSTEM every right, the logon session
/// reading and running). As the design's probe made it: a token kept at
/// high integrity could start no process at all.
fn standard_user(own: &OwnedHandle, user: &str) -> OwnedHandle {
    let mut administrators = [0_u32; 17];
    let mut size = u32::try_from(size_of_val(&administrators)).unwrap();
    // SAFETY: a buffer as large as said.
    let made = unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            ptr::null_mut(),
            administrators.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    assert_ne!(made, 0, "{}", last());
    let disabled = SID_AND_ATTRIBUTES {
        Sid: administrators.as_mut_ptr().cast(),
        Attributes: 0,
    };
    let privileges = token_information(own.as_raw_handle(), TokenPrivileges);
    let held = privileges.as_ptr().cast::<TOKEN_PRIVILEGES>();
    // SAFETY: the buffer holds a `TOKEN_PRIVILEGES` and its entries, as
    // the system wrote them.
    let count = usize::try_from(unsafe { (*held).PrivilegeCount }).unwrap();
    // SAFETY: as above: `count` entries from the first.
    let first = unsafe { (&raw const (*held).Privileges).cast::<LUID_AND_ATTRIBUTES>() };
    let deleted: Vec<LUID_AND_ATTRIBUTES> = (0..count)
        // SAFETY: within the `count` entries the system wrote.
        .map(|at| unsafe { *first.add(at) })
        .filter(|privilege| privilege.Luid.LowPart != 23 || privilege.Luid.HighPart != 0)
        .collect();
    let mut restricted: HANDLE = ptr::null_mut();
    // SAFETY: `own` may be duplicated; the arrays live through the call.
    let made = unsafe {
        CreateRestrictedToken(
            own.as_raw_handle(),
            0,
            1,
            &raw const disabled,
            u32::try_from(deleted.len()).unwrap(),
            deleted.as_ptr(),
            0,
            ptr::null(),
            &raw mut restricted,
        )
    };
    assert_ne!(made, 0, "{}", last());
    // SAFETY: just made, owned here.
    let token = unsafe { OwnedHandle::from_raw_handle(restricted) };
    let medium = sid("S-1-16-8192");
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: medium.0,
            Attributes: 0x20,
        },
    };
    // SAFETY: the label and its SID live through the call.
    let set = unsafe {
        SetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            (&raw const label).cast(),
            u32::try_from(size_of::<TOKEN_MANDATORY_LABEL>()).unwrap()
                + windows_sys::Win32::Security::GetLengthSid(medium.0),
        )
    };
    assert_ne!(set, 0, "medium integrity: {}", last());
    let owner_sid = sid(user);
    let owner = TOKEN_OWNER { Owner: owner_sid.0 };
    // SAFETY: the owner's SID lives through the call.
    let set = unsafe {
        SetTokenInformation(
            token.as_raw_handle(),
            TokenOwner,
            (&raw const owner).cast(),
            u32::try_from(size_of::<TOKEN_OWNER>()).unwrap(),
        )
    };
    assert_ne!(set, 0, "the user as owner: {}", last());
    let logon = logon_of(own.as_raw_handle());
    let list = Descriptor::from_text(&format!(
        "D:(A;;GA;;;{user})(A;;GA;;;SY)(A;;GRGX;;;{logon})"
    ));
    let value = TOKEN_DEFAULT_DACL {
        DefaultDacl: list.list(),
    };
    // SAFETY: the list lives through the call, which copies it.
    let set = unsafe {
        SetTokenInformation(
            token.as_raw_handle(),
            TokenDefaultDacl,
            (&raw const value).cast(),
            u32::try_from(size_of::<TOKEN_DEFAULT_DACL>()).unwrap(),
        )
    };
    assert_ne!(set, 0, "an ordinary default list: {}", last());
    token
}

/// Grants `user` every right on the window station and the desktop, so
/// that a process of a token without the Administrators group can start
/// its user32: a runner's station may grant only that group and SYSTEM. On
/// a machine whose user is the station's, it adds what is there already.
fn grant_station(user: &str) {
    for (is_station, all) in [(true, 0x000F_037F_u32), (false, 0x000F_01FF)] {
        let access = READ_CONTROL | WRITE_DAC;
        let name = wide(if is_station { "WinSta0" } else { "Default" });
        // SAFETY: a name ending in a nul, and plain values.
        let handle: HANDLE = unsafe {
            if is_station {
                OpenWindowStationW(name.as_ptr(), FALSE, access).cast()
            } else {
                OpenDesktopW(name.as_ptr(), 0, FALSE, access).cast()
            }
        };
        if handle.is_null() {
            continue;
        }
        let mut list: *mut ACL = ptr::null_mut();
        let mut descriptor: *mut c_void = ptr::null_mut();
        // SAFETY: `handle` is open to read its list; the places are live.
        let read = unsafe {
            GetSecurityInfo(
                handle,
                SE_WINDOW_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &raw mut list,
                ptr::null_mut(),
                &raw mut descriptor,
            )
        };
        if read == 0 {
            let before = descriptor_text(descriptor);
            // SAFETY: allocated by the call above.
            unsafe { LocalFree(descriptor) };
            let after = Descriptor::from_text(&format!("{before}(A;;{all:#x};;;{user})"));
            // SAFETY: `handle` is open to change its list, which lives
            // through the call.
            unsafe {
                SetSecurityInfo(
                    handle,
                    SE_WINDOW_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    after.list(),
                    ptr::null(),
                )
            };
        }
        // SAFETY: opened above, closed once (a station's and a desktop's
        // handles are kernel handles).
        unsafe { CloseHandle(handle) };
    }
}

/// Starts `program` with `arguments` under `token`, with a console of its
/// own that has no window: its process and its id.
fn start_as(token: HANDLE, program: &Path, arguments: &[&str]) -> (OwnedHandle, u32) {
    let mut line = quote(&program.to_string_lossy());
    for argument in arguments {
        line.push(' ');
        line.push_str(&quote(argument));
    }
    let mut line = wide(&line);
    let program = wide(&program.to_string_lossy());
    // SAFETY: plain data, for which all zeroes is valid.
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = u32::try_from(size_of::<STARTUPINFOW>()).unwrap();
    // SAFETY: plain data, for which all zeroes is valid.
    let mut information: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `token` is a primary token made from this process's own;
    // the program's name ends in a nul, the line is writable and ends in
    // one; nothing is inherited; the structures are live.
    let started = unsafe {
        CreateProcessAsUserW(
            token,
            program.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            FALSE,
            CREATE_NO_WINDOW,
            ptr::null(),
            ptr::null(),
            &raw const startup,
            &raw mut information,
        )
    };
    assert_ne!(
        started,
        0,
        "the harness under a standard user's token: {}",
        last()
    );
    // SAFETY: the start's thread handle, not used.
    unsafe { CloseHandle(information.hThread) };
    // SAFETY: the start's process handle, owned here.
    let process = unsafe { OwnedHandle::from_raw_handle(information.hProcess) };
    (process, information.dwProcessId)
}

/// One argument quoted as the C runtime reads a command line.
fn quote(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '"']) {
        return argument.to_owned();
    }
    let mut out = String::from('"');
    let mut backslashes = 0;
    for c in argument.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                out.push(c);
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

// ---------------------------------------------------------------------
// Small helpers.
// ---------------------------------------------------------------------

/// The report a harness writes, a line at a time as each is said, so that
/// a harness that fails part way still says what it found.
struct Report {
    file: std::fs::File,
}

impl Report {
    fn open(path: &Path) -> Self {
        let file = std::fs::File::create(path).unwrap();
        Self { file }
    }

    fn say(&mut self, key: &str, value: &str) {
        let _ = writeln!(self.file, "{key}: {}", value.replace('\n', " "));
        let _ = self.file.flush();
    }
}

/// `ok`, or `denied(<code>)` for a refusal of the system's.
fn verdict<T>(result: std::io::Result<T>) -> String {
    match result {
        Ok(_) => "ok".to_owned(),
        Err(error) => match error.raw_os_error() {
            Some(code) => format!("denied({code})"),
            None => format!("{error}"),
        },
    }
}

/// The last error of the system's, as [`verdict`] says it.
fn last() -> String {
    verdict::<()>(Err(std::io::Error::last_os_error()))
}

/// Each right of [`BY_ID`] asked of process `pid` by its id, as another
/// program of the user would ask it.
fn by_id(pid: u32) -> String {
    BY_ID
        .iter()
        .map(|(name, right)| {
            // SAFETY: plain values.
            let handle = unsafe { OpenProcess(*right, FALSE, pid) };
            if handle.is_null() {
                format!("{name}={}", last())
            } else {
                // SAFETY: just opened, owned here.
                drop(unsafe { OwnedHandle::from_raw_handle(handle) });
                format!("{name}=ok")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A copy of `handle` with `access`, which the system grants only where
/// `handle` holds it.
fn duplicate(handle: std::os::windows::io::RawHandle, access: u32) -> std::io::Result<OwnedHandle> {
    let mut copied: HANDLE = ptr::null_mut();
    // SAFETY: both processes are this one's pseudo-handle; `handle` is
    // open for the call; `copied` is a live place.
    let done = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            handle,
            GetCurrentProcess(),
            &raw mut copied,
            access,
            FALSE,
            0,
        )
    };
    if done == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: just made, owned here.
    Ok(unsafe { OwnedHandle::from_raw_handle(copied) })
}

/// The ids of process `pid`'s threads, from the system's list of threads.
fn threads_of(pid: u32) -> Vec<u32> {
    // SAFETY: two integers; for a list of threads the second is not used.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    assert_ne!(snapshot, INVALID_HANDLE_VALUE, "{}", last());
    // SAFETY: just made, owned here.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    // SAFETY: plain data, for which all zeroes is valid.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = u32::try_from(size_of::<THREADENTRY32>()).unwrap();
    let mut threads = Vec::new();
    // SAFETY: `snapshot` is open, `entry` writable and sized.
    let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            threads.push(entry.th32ThreadID);
        }
        // SAFETY: as for `Thread32First`.
        more = unsafe { Thread32Next(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    }
    threads
}

/// Each process that is one of `pids` or was started by one of them, at
/// this moment: its id, its parent's, its program's name (from the
/// system's list, which opens nothing) and what [`by_id`] gives.
fn near(pids: &[u32]) -> String {
    // SAFETY: two integers; for a list of processes the second is not used.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return format!("no list {}", last());
    }
    // SAFETY: just made, owned here.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    // SAFETY: plain data, for which all zeroes is valid.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = u32::try_from(size_of::<PROCESSENTRY32W>()).unwrap();
    let mut found = Vec::new();
    // SAFETY: `snapshot` is open, `entry` writable and sized.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    while more {
        let (pid, parent) = (entry.th32ProcessID, entry.th32ParentProcessID);
        if pid != std::process::id() && (pids.contains(&pid) || pids.contains(&parent)) {
            let units = &entry.szExeFile;
            let name = String::from_utf16_lossy(
                &units[..units
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(units.len())],
            );
            found.push(format!("[{pid} from {parent}: {name}, {}]", by_id(pid)));
        }
        // SAFETY: as for `Process32FirstW`.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &raw mut entry) } != 0;
    }
    found.join(" ")
}

/// This process's token's default list, as text.
fn own_default_list() -> String {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo-handle is always valid; `token` is a live place.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return format!("unread {}", last());
    }
    // SAFETY: just opened, owned here.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let buffer = token_information(token.as_raw_handle(), TokenDefaultDacl);
    // SAFETY: the buffer holds a `TOKEN_DEFAULT_DACL`, as the system wrote
    // it, whose list points into the same buffer.
    let list = unsafe { (*buffer.as_ptr().cast::<TOKEN_DEFAULT_DACL>()).DefaultDacl };
    list_text(list)
}

/// A list as text (SDDL).
fn list_text(list: *mut ACL) -> String {
    // SAFETY: plain data, for which all zeroes is valid.
    let mut descriptor: SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
    let pointer: *mut c_void = (&raw mut descriptor).cast();
    // SAFETY: a live descriptor pointing at `list`, which outlives it.
    unsafe {
        InitializeSecurityDescriptor(pointer, 1);
        SetSecurityDescriptorDacl(pointer, 1, list, 0);
    }
    descriptor_text(pointer)
}

/// A descriptor's list as text (SDDL).
fn descriptor_text(descriptor: *mut c_void) -> String {
    let mut text: *mut u16 = ptr::null_mut();
    // SAFETY: a valid descriptor; the call allocates the text.
    let made = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &raw mut text,
            ptr::null_mut(),
        )
    };
    if made == 0 {
        return format!("unconverted {}", last());
    }
    // SAFETY: the text the call allocated, ending in a nul.
    let said = unsafe { from_wide(text) };
    // SAFETY: allocated by the call above.
    unsafe { LocalFree(text.cast()) };
    said
}

/// A descriptor made from its text, freed when dropped.
struct Descriptor(*mut c_void);

impl Descriptor {
    fn from_text(text: &str) -> Self {
        let mut descriptor: *mut c_void = ptr::null_mut();
        // SAFETY: a text ending in a nul; the call allocates the
        // descriptor.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide(text).as_ptr(),
                SDDL_REVISION_1,
                &raw mut descriptor,
                ptr::null_mut(),
            )
        };
        assert_ne!(made, 0, "{text}: {}", last());
        Self(descriptor)
    }

    fn list(&self) -> *mut ACL {
        let mut present = 0;
        let mut defaulted = 0;
        let mut list: *mut ACL = ptr::null_mut();
        // SAFETY: a valid descriptor; the places are live.
        unsafe {
            GetSecurityDescriptorDacl(self.0, &raw mut present, &raw mut list, &raw mut defaulted)
        };
        list
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap(),
            lpSecurityDescriptor: self.0,
            bInheritHandle: FALSE,
        }
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by the conversion, freed once.
        unsafe { LocalFree(self.0) };
    }
}

/// Makes `folder` with the list `text` gives.
fn make_folder(folder: &Path, text: &str) {
    let descriptor = Descriptor::from_text(text);
    let attributes = descriptor.attributes();
    let name = wide(&folder.to_string_lossy());
    // SAFETY: a name ending in a nul, and attributes whose descriptor
    // lives through the call.
    let made = unsafe { CreateDirectoryW(name.as_ptr(), &raw const attributes) };
    assert_ne!(made, 0, "{}: {}", folder.display(), last());
}

/// A SID from its text, freed when dropped.
struct Sid(PSID);

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: allocated by the conversion, freed once.
        unsafe { LocalFree(self.0) };
    }
}

fn sid(text: &str) -> Sid {
    let mut made: PSID = ptr::null_mut();
    // SAFETY: a text ending in a nul; the call allocates the SID.
    let converted = unsafe { ConvertStringSidToSidW(wide(text).as_ptr(), &raw mut made) };
    assert_ne!(converted, 0, "{text}: {}", last());
    Sid(made)
}

/// A SID as text.
fn sid_text(sid: PSID) -> String {
    let mut text: *mut u16 = ptr::null_mut();
    // SAFETY: a valid SID; the call allocates the text.
    let converted = unsafe { ConvertSidToStringSidW(sid, &raw mut text) };
    assert_ne!(converted, 0, "{}", last());
    // SAFETY: the text the call allocated, ending in a nul.
    let said = unsafe { from_wide(text) };
    // SAFETY: allocated by the call above.
    unsafe { LocalFree(text.cast()) };
    said
}

/// A token's information, in a buffer aligned for any of its structures.
fn token_information(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Vec<u64> {
    let mut needed = 0;
    // SAFETY: a size query: no buffer.
    unsafe { GetTokenInformation(token, class, ptr::null_mut(), 0, &raw mut needed) };
    assert_ne!(needed, 0, "{}", last());
    let mut buffer = vec![0_u64; usize::try_from(needed).unwrap().div_ceil(8)];
    // SAFETY: a buffer as large as asked, aligned for the structures.
    let read = unsafe {
        GetTokenInformation(
            token,
            class,
            buffer.as_mut_ptr().cast(),
            needed,
            &raw mut needed,
        )
    };
    assert_ne!(read, 0, "{}", last());
    buffer
}

/// A token's user, as text.
fn user_of(token: HANDLE) -> String {
    let buffer = token_information(token, TokenUser);
    // SAFETY: the buffer holds a `TOKEN_USER`, whose SID points into it.
    sid_text(unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid })
}

/// A token's logon session's SID, as text.
fn logon_of(token: HANDLE) -> String {
    let buffer = token_information(token, TokenLogonSid);
    let groups = buffer.as_ptr().cast::<TOKEN_GROUPS>();
    // SAFETY: the buffer holds a `TOKEN_GROUPS` with at least one group,
    // as the system wrote it.
    sid_text(unsafe { (*groups).Groups[0].Sid })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// A text the system wrote, ending in a nul.
///
/// # Safety
///
/// `text` points at units ending in a nul.
unsafe fn from_wide(text: *const u16) -> String {
    let mut length = 0;
    // SAFETY: the caller's: the units end in a nul.
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: `length` units, read above.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
}
