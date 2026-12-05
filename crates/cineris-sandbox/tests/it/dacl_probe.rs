//! A measurement probe on a scratch branch, never merged: what a token's
//! default access list set to the closed list does to the processes a
//! process starts, and to the loader's workers made after it. The tests
//! run this binary again in roles under three tokens (a restricted token
//! with no privileges and the Administrators group for denying only; the
//! same lowered to medium integrity with an ordinary user's owner and
//! lists; and the test's own elevated token), and each fails on purpose
//! with every role's report.

#![allow(
    unsafe_code,
    clippy::undocumented_unsafe_blocks,
    clippy::exit,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::panic,
    clippy::type_complexity,
    clippy::too_many_arguments,
    reason = "a measurement probe on a scratch branch, never merged"
)]

use std::collections::HashSet;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Wdk::System::Threading as NT;
use windows_sys::Win32::Foundation as F;
use windows_sys::Win32::Security as S;
use windows_sys::Win32::Security::Authorization as A;
use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, ReadFile, WriteFile};
use windows_sys::Win32::System::Diagnostics::ToolHelp as H;
use windows_sys::Win32::System::LibraryLoader as L;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::StationsAndDesktops as D;
use windows_sys::Win32::System::Threading as T;

const ENTRY: &str = "dacl_probe::roles";
const HARNESS: &str = "cin-dacl-harness";
const WORKERS: &str = "cin-dacl-workers";
const CHILD: &str = "cin-dacl-child";
const GRANDCHILD: &str = "cin-dacl-grandchild";

const READ_CONTROL: u32 = 0x0002_0000;
const SYNCHRONIZE: u32 = 0x0010_0000;
/// harden's `THREAD_KEPT`: `SYNCHRONIZE | THREAD_QUERY_LIMITED_INFORMATION`.
const THREAD_KEPT: u32 = SYNCHRONIZE | 0x0800;
const CREATE_SUSPENDED: u32 = 0x0000_0004;
const OWNER_DACL_LABEL: u32 =
    S::OWNER_SECURITY_INFORMATION | S::DACL_SECURITY_INFORMATION | S::LABEL_SECURITY_INFORMATION;
const OWNER_DACL: u32 = S::OWNER_SECURITY_INFORMATION | S::DACL_SECURITY_INFORMATION;
const BASH: &str = r"C:\Program Files\Git\bin\bash.exe";
const NOTEPAD: &str = r"C:\Windows\System32\notepad.exe";

/// How long the test waits for one role, kept under the tier's stop.
const ROLE_LIMIT: Duration = Duration::from_secs(50);
/// How long a role waits for a process it started.
const CHILD_LIMIT: Duration = Duration::from_secs(12);

#[repr(C)]
struct ProcessAccessToken {
    token: F::HANDLE,
    thread: F::HANDLE,
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtGetNextThread(
        process: F::HANDLE,
        thread: F::HANDLE,
        access: u32,
        attributes: u32,
        flags: u32,
        next: *mut F::HANDLE,
    ) -> i32;
    fn NtResumeProcess(process: F::HANDLE) -> i32;
    fn NtSetInformationProcess(
        process: F::HANDLE,
        class: i32,
        information: *const c_void,
        length: u32,
    ) -> i32;
}

/// The roles: the test runner runs this as an ordinary test, which passes.
#[test]
fn roles() {
    let arguments: Vec<String> = std::env::args().collect();
    let Some(at) = arguments.iter().position(|a| a == "--") else {
        return;
    };
    if at == 0 {
        return;
    }
    let rest = arguments[at + 1..].to_vec();
    let role = arguments[at - 1].as_str();
    if ![HARNESS, WORKERS, CHILD, GRANDCHILD].contains(&role) {
        return;
    }
    let mut report = Report::open(&rest[0]);
    match role {
        HARNESS => harness(&mut report, &rest[1]),
        WORKERS => workers(&mut report, &rest[1]),
        CHILD => child(&mut report, &rest[1], &rest[2]),
        _ => grandchild(&mut report, &rest[1]),
    }
    report.say("end", "ok");
    std::process::exit(0);
}

/// `key: value` lines, written to the file as each is said.
struct Report {
    file: Option<std::fs::File>,
    path: String,
}

impl Report {
    fn open(path: &str) -> Self {
        Self {
            file: std::fs::File::create(path).ok(),
            path: path.to_owned(),
        }
    }

    fn say(&mut self, key: &str, value: impl std::fmt::Display) {
        let line = format!("{key}: {value}\n");
        if let Some(file) = self.file.as_mut() {
            let _ = file.write_all(line.as_bytes());
            let _ = file.flush();
        } else {
            print!("{line}");
        }
    }

    fn dir(&self) -> std::path::PathBuf {
        std::path::Path::new(&self.path)
            .parent()
            .unwrap()
            .to_path_buf()
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn error() -> String {
    format!(
        "err={}",
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    )
}

fn checked(ok: i32) -> Result<(), String> {
    if ok == 0 { Err(error()) } else { Ok(()) }
}

fn status(status: i32) -> String {
    if status >= 0 {
        "ok".to_owned()
    } else {
        format!("status={:#010x}", status as u32)
    }
}

unsafe fn from_wide(text: *const u16) -> String {
    let mut length = 0;
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
}

/// A descriptor as SDDL.
unsafe fn descriptor_text(descriptor: *mut c_void, information: u32) -> String {
    let mut text: *mut u16 = ptr::null_mut();
    let mut length = 0;
    if unsafe {
        A::ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            A::SDDL_REVISION_1,
            information,
            &raw mut text,
            &raw mut length,
        )
    } == 0
    {
        return format!("unconvertible {}", error());
    }
    let said = unsafe { from_wide(text) };
    unsafe { F::LocalFree(text.cast()) };
    said
}

/// An object's descriptor, read through `handle`, as SDDL.
fn object_text(handle: F::HANDLE, information: u32) -> String {
    let mut needed = 0;
    unsafe { S::GetKernelObjectSecurity(handle, information, ptr::null_mut(), 0, &raw mut needed) };
    if needed == 0 {
        return format!("unreadable {}", error());
    }
    let mut buffer = vec![0_u64; (needed as usize).div_ceil(8)];
    if unsafe {
        S::GetKernelObjectSecurity(
            handle,
            information,
            buffer.as_mut_ptr().cast(),
            needed,
            &raw mut needed,
        )
    } == 0
    {
        return format!("unreadable {}", error());
    }
    unsafe { descriptor_text(buffer.as_mut_ptr().cast(), information) }
}

/// A list as SDDL.
fn list_text(list: *mut S::ACL) -> String {
    if list.is_null() {
        return "no list (null)".to_owned();
    }
    let mut descriptor: S::SECURITY_DESCRIPTOR = unsafe { std::mem::zeroed() };
    let pointer: *mut c_void = (&raw mut descriptor).cast();
    unsafe {
        S::InitializeSecurityDescriptor(pointer, 1);
        S::SetSecurityDescriptorDacl(pointer, 1, list, 0);
        descriptor_text(pointer, S::DACL_SECURITY_INFORMATION)
    }
}

/// A token's information, in a buffer aligned for any of its structures.
fn token_information(
    token: F::HANDLE,
    class: S::TOKEN_INFORMATION_CLASS,
) -> Result<Vec<u64>, String> {
    let mut needed = 0;
    unsafe { S::GetTokenInformation(token, class, ptr::null_mut(), 0, &raw mut needed) };
    if needed == 0 {
        return Err(error());
    }
    let mut buffer = vec![0_u64; (needed as usize).div_ceil(8)];
    checked(unsafe {
        S::GetTokenInformation(
            token,
            class,
            buffer.as_mut_ptr().cast(),
            needed,
            &raw mut needed,
        )
    })?;
    Ok(buffer)
}

/// A token's default list: the buffer that holds it, and the list.
fn default_list(token: F::HANDLE) -> Result<(Vec<u64>, *mut S::ACL), String> {
    let buffer = token_information(token, S::TokenDefaultDacl)?;
    let list = unsafe { (*buffer.as_ptr().cast::<S::TOKEN_DEFAULT_DACL>()).DefaultDacl };
    Ok((buffer, list))
}

fn default_list_text(token: F::HANDLE) -> String {
    match default_list(token) {
        Ok((_buffer, list)) => list_text(list),
        Err(error) => format!("unreadable {error}"),
    }
}

fn set_default_list(token: F::HANDLE, list: *mut S::ACL) -> Result<(), String> {
    let value = S::TOKEN_DEFAULT_DACL { DefaultDacl: list };
    checked(unsafe {
        S::SetTokenInformation(
            token,
            S::TokenDefaultDacl,
            (&raw const value).cast(),
            size_of::<S::TOKEN_DEFAULT_DACL>() as u32,
        )
    })
}

fn sid_text(sid: S::PSID) -> String {
    let mut text: *mut u16 = ptr::null_mut();
    if unsafe { A::ConvertSidToStringSidW(sid, &raw mut text) } == 0 {
        return format!("unconvertible {}", error());
    }
    let said = unsafe { from_wide(text) };
    unsafe { F::LocalFree(text.cast()) };
    said
}

fn user_of(token: F::HANDLE) -> String {
    match token_information(token, S::TokenUser) {
        Ok(buffer) => sid_text(unsafe { (*buffer.as_ptr().cast::<S::TOKEN_USER>()).User.Sid }),
        Err(error) => format!("unreadable {error}"),
    }
}

fn owner_of(token: F::HANDLE) -> String {
    match token_information(token, S::TokenOwner) {
        Ok(buffer) => sid_text(unsafe { (*buffer.as_ptr().cast::<S::TOKEN_OWNER>()).Owner }),
        Err(error) => format!("unreadable {error}"),
    }
}

fn logon_of(token: F::HANDLE) -> String {
    match token_information(token, S::TokenLogonSid) {
        Ok(buffer) => {
            let groups = buffer.as_ptr().cast::<S::TOKEN_GROUPS>();
            if unsafe { (*groups).GroupCount } == 0 {
                return "none".to_owned();
            }
            sid_text(unsafe { (*groups).Groups[0].Sid })
        }
        Err(error) => format!("unreadable {error}"),
    }
}

fn integrity_of(token: F::HANDLE) -> String {
    match token_information(token, S::TokenIntegrityLevel) {
        Ok(buffer) => sid_text(unsafe {
            (*buffer.as_ptr().cast::<S::TOKEN_MANDATORY_LABEL>())
                .Label
                .Sid
        }),
        Err(error) => format!("unreadable {error}"),
    }
}

/// A token's identity in one line.
fn token_line(token: F::HANDLE) -> String {
    format!(
        "user={} owner={} integrity={} logon={}",
        user_of(token),
        owner_of(token),
        integrity_of(token),
        logon_of(token)
    )
}

/// A descriptor made from SDDL, kept for the process's life.
fn descriptor_from(text: &str) -> Result<*mut c_void, String> {
    let mut descriptor: *mut c_void = ptr::null_mut();
    checked(unsafe {
        A::ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(text).as_ptr(),
            A::SDDL_REVISION_1,
            &raw mut descriptor,
            ptr::null_mut(),
        )
    })?;
    Ok(descriptor)
}

fn list_of(descriptor: *mut c_void) -> Result<*mut S::ACL, String> {
    let mut present = 0;
    let mut defaulted = 0;
    let mut list: *mut S::ACL = ptr::null_mut();
    checked(unsafe {
        S::GetSecurityDescriptorDacl(
            descriptor,
            &raw mut present,
            &raw mut list,
            &raw mut defaulted,
        )
    })?;
    Ok(list)
}

/// The closed list, as harden builds it, with `GENERIC_ALL` for SYSTEM and
/// the Administrators group.
fn closed_list(user: &str) -> Result<*mut S::ACL, String> {
    let descriptor = descriptor_from(&format!(
        "D:(A;;{THREAD_KEPT:#x};;;{user})(A;;{THREAD_KEPT:#x};;;OW)(A;;GA;;;SY)(A;;GA;;;BA)"
    ))?;
    list_of(descriptor)
}

/// Security attributes whose descriptor's list is `list`, kept for the
/// process's life.
fn attributes_with(list: *mut S::ACL) -> S::SECURITY_ATTRIBUTES {
    let descriptor: &'static mut S::SECURITY_DESCRIPTOR =
        Box::leak(Box::new(unsafe { std::mem::zeroed() }));
    let pointer: *mut c_void = ptr::from_mut(descriptor).cast();
    unsafe {
        S::InitializeSecurityDescriptor(pointer, 1);
        S::SetSecurityDescriptorDacl(pointer, 1, list, 0);
    }
    S::SECURITY_ATTRIBUTES {
        nLength: size_of::<S::SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: pointer,
        bInheritHandle: 0,
    }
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

fn own_exe() -> String {
    std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn role_arguments(role: &str, rest: &[String]) -> Vec<String> {
    let mut arguments: Vec<String> = ["--exact", ENTRY, "--nocapture", role, "--"]
        .iter()
        .map(|a| (*a).to_owned())
        .collect();
    arguments.extend_from_slice(rest);
    arguments
}

type Started = Result<(OwnedHandle, u32), String>;

/// Starts `program` under `token` with `CreateProcessAsUserW`: the process
/// and its id.
fn start_as(token: F::HANDLE, program: &str, arguments: &[String]) -> Started {
    let mut line = quote(program);
    for argument in arguments {
        line.push(' ');
        line.push_str(&quote(argument));
    }
    let mut line = wide(&line);
    let program = wide(program);
    let mut startup: T::STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = size_of::<T::STARTUPINFOW>() as u32;
    let mut information: T::PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    checked(unsafe {
        T::CreateProcessAsUserW(
            token,
            program.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            T::CREATE_NO_WINDOW,
            ptr::null(),
            ptr::null(),
            &raw const startup,
            &raw mut information,
        )
    })?;
    unsafe { F::CloseHandle(information.hThread) };
    Ok((
        unsafe { OwnedHandle::from_raw_handle(information.hProcess) },
        information.dwProcessId,
    ))
}

fn start_plain_with(program: &str, arguments: &[String], flags: u32) -> Started {
    let child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(flags)
        .spawn()
        .map_err(|e| format!("spawn failed: {e}"))?;
    let id = child.id();
    Ok((
        unsafe { OwnedHandle::from_raw_handle(child.into_raw_handle()) },
        id,
    ))
}

fn start_plain(program: &str, arguments: &[String]) -> Started {
    start_plain_with(program, arguments, 0)
}

/// Waits up to `limit` for a process: its exit code, or `hung`.
fn wait(process: &OwnedHandle, limit: Duration) -> String {
    let waited =
        unsafe { T::WaitForSingleObject(process.as_raw_handle(), limit.as_millis() as u32) };
    if waited == F::WAIT_TIMEOUT {
        unsafe { T::TerminateProcess(process.as_raw_handle(), 99) };
        return format!("hung past {}s (killed)", limit.as_secs());
    }
    let mut code = 0;
    if unsafe { T::GetExitCodeProcess(process.as_raw_handle(), &raw mut code) } == 0 {
        return format!("no exit code {}", error());
    }
    format!("exit {code} ({code:#x})")
}

/// What `OpenProcess` gets of `pid` for each right.
fn open_process_line(pid: u32) -> String {
    let rights = [
        ("vm_read", T::PROCESS_VM_READ),
        ("query_information", T::PROCESS_QUERY_INFORMATION),
        ("query_limited", T::PROCESS_QUERY_LIMITED_INFORMATION),
        ("terminate", T::PROCESS_TERMINATE),
        ("suspend_resume", T::PROCESS_SUSPEND_RESUME),
        ("synchronize", SYNCHRONIZE),
    ];
    let mut said = Vec::new();
    for (name, right) in rights {
        let handle = unsafe { T::OpenProcess(right, 0, pid) };
        if handle.is_null() {
            said.push(format!("{name}=denied({})", error()));
        } else {
            said.push(format!("{name}=open"));
            unsafe { F::CloseHandle(handle) };
        }
    }
    said.join(" ")
}

fn read_report(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| format!("no report: {e}\n"))
}

/// A process's threads, in the system's order.
fn threads_of(pid: u32) -> Vec<u32> {
    let snapshot = unsafe { H::CreateToolhelp32Snapshot(H::TH32CS_SNAPTHREAD, 0) };
    if snapshot == F::INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let mut entry: H::THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<H::THREADENTRY32>() as u32;
    let mut found = Vec::new();
    let mut more = unsafe { H::Thread32First(snapshot, &raw mut entry) };
    while more != 0 {
        if entry.th32OwnerProcessID == pid {
            found.push(entry.th32ThreadID);
        }
        more = unsafe { H::Thread32Next(snapshot, &raw mut entry) };
    }
    unsafe { F::CloseHandle(snapshot) };
    found
}

fn threads() -> Vec<u32> {
    threads_of(std::process::id())
}

/// Opens this process's token with the rights the harness needs, saying
/// first which of them it is given one at a time.
fn open_own_token(r: &mut Report, prefix: &str) -> Option<OwnedHandle> {
    let rights = [
        ("query", S::TOKEN_QUERY),
        ("duplicate", S::TOKEN_DUPLICATE),
        ("adjust_default", S::TOKEN_ADJUST_DEFAULT),
        ("assign_primary", S::TOKEN_ASSIGN_PRIMARY),
        ("read_control", READ_CONTROL),
    ];
    let mut line = Vec::new();
    let mut all = 0;
    for (name, right) in rights {
        let mut token: F::HANDLE = ptr::null_mut();
        if unsafe { T::OpenProcessToken(T::GetCurrentProcess(), right, &raw mut token) } == 0 {
            line.push(format!("{name}=denied({})", error()));
        } else {
            line.push(format!("{name}=ok"));
            all |= right;
            unsafe { F::CloseHandle(token) };
        }
    }
    r.say(&format!("{prefix}.open_own_token"), line.join(" "));
    let mut token: F::HANDLE = ptr::null_mut();
    if unsafe { T::OpenProcessToken(T::GetCurrentProcess(), all, &raw mut token) } == 0 {
        r.say(&format!("{prefix}.open_own_token_granted"), error());
        return None;
    }
    Some(unsafe { OwnedHandle::from_raw_handle(token) })
}

/// The harness, under the token the test gave it: fact 0 and the closed
/// default list, then `base` (facts 1, 2, 3, 5, a, g) or `more` (b, c, e).
fn harness(r: &mut Report, part: &str) {
    let dir = r.dir();
    let exe = own_exe();
    let me = std::process::id();
    r.say("part", part);
    let Some(own) = open_own_token(r, "0") else {
        let pseudo = -4_isize as F::HANDLE;
        r.say("0.token", token_line(pseudo));
        r.say("0.default_dacl", default_list_text(pseudo));
        r.say(
            "0.process_object",
            object_text(unsafe { T::GetCurrentProcess() }, OWNER_DACL_LABEL),
        );
        return;
    };
    let token = own.as_raw_handle();
    let user = user_of(token);
    r.say("0.token", token_line(token));
    r.say("0.token_object", object_text(token, OWNER_DACL_LABEL));
    r.say(
        "0.process_object",
        object_text(unsafe { T::GetCurrentProcess() }, OWNER_DACL_LABEL),
    );
    r.say(
        "0.thread_object",
        object_text(unsafe { T::GetCurrentThread() }, OWNER_DACL_LABEL),
    );
    r.say("0.desktop", desktop());
    let original = match default_list(token) {
        Ok(original) => original,
        Err(error) => {
            r.say("0.default_dacl", format!("unreadable {error}"));
            return;
        }
    };
    r.say("0.default_dacl", list_text(original.1));
    let closed = match closed_list(&user) {
        Ok(list) => list,
        Err(error) => {
            r.say("1.closed_list", format!("not built {error}"));
            return;
        }
    };
    match set_default_list(token, closed) {
        Ok(()) => r.say("1.set_closed_default", "ok"),
        Err(error) => {
            r.say("1.set_closed_default", error);
            return;
        }
    }
    r.say("1.default_dacl_now", default_list_text(token));
    let original_attributes = attributes_with(original.1);
    let primary = |r: &mut Report, key: &str| -> Option<OwnedHandle> {
        let mut made: F::HANDLE = ptr::null_mut();
        if unsafe {
            S::DuplicateTokenEx(
                token,
                S::TOKEN_ASSIGN_PRIMARY
                    | S::TOKEN_DUPLICATE
                    | S::TOKEN_QUERY
                    | S::TOKEN_ADJUST_DEFAULT
                    | READ_CONTROL,
                &raw const original_attributes,
                S::SecurityAnonymous,
                S::TokenPrimary,
                &raw mut made,
            )
        } == 0
        {
            r.say(&format!("{key}.dup_primary"), error());
            return None;
        }
        let made = unsafe { OwnedHandle::from_raw_handle(made) };
        if let Err(error) = set_default_list(made.as_raw_handle(), original.1) {
            r.say(&format!("{key}.dup_primary_set_default"), error);
        }
        Some(made)
    };

    if part.starts_with("routeb") {
        harness_routeb(
            r,
            &dir,
            &exe,
            me,
            token,
            original.1,
            &original_attributes,
            part,
        );
    } else if part == "base" {
        harness_base(
            r,
            &dir,
            &exe,
            me,
            token,
            original.1,
            &original_attributes,
            &primary,
        );
    } else {
        harness_more(
            r,
            &dir,
            &exe,
            me,
            token,
            original.1,
            &original_attributes,
            &primary,
        );
    }
}

fn harness_base(
    r: &mut Report,
    dir: &std::path::Path,
    exe: &str,
    me: u32,
    token: F::HANDLE,
    original: *mut S::ACL,
    original_attributes: &S::SECURITY_ATTRIBUTES,
    primary: &dyn Fn(&mut Report, &str) -> Option<OwnedHandle>,
) {
    // Fact a: pipes in a process whose default list is closed.
    for (key, value) in pipes() {
        r.say(&format!("a.harness.{key}"), value);
    }
    // Facts 1 and g: a plain start.
    observe_child(r, "1.plain", dir, me, |arguments| {
        start_plain(exe, arguments)
    });

    // Fact 2: through a token of its own, with the original default list.
    let rights = S::TOKEN_ASSIGN_PRIMARY
        | S::TOKEN_DUPLICATE
        | S::TOKEN_QUERY
        | S::TOKEN_ADJUST_DEFAULT
        | READ_CONTROL;
    let mut for_bash: Option<OwnedHandle> = None;
    for variant in ["dup_sa", "restricted", "dup_nosa"] {
        let key = format!("2.{variant}");
        let mut made: F::HANDLE = ptr::null_mut();
        let ok = unsafe {
            match variant {
                "dup_sa" => S::DuplicateTokenEx(
                    token,
                    rights,
                    ptr::from_ref(original_attributes),
                    S::SecurityAnonymous,
                    S::TokenPrimary,
                    &raw mut made,
                ),
                "dup_nosa" => S::DuplicateTokenEx(
                    token,
                    rights,
                    ptr::null(),
                    S::SecurityAnonymous,
                    S::TokenPrimary,
                    &raw mut made,
                ),
                _ => S::CreateRestrictedToken(
                    token,
                    0,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    &raw mut made,
                ),
            }
        };
        if ok == 0 {
            r.say(&format!("{key}.make"), error());
            continue;
        }
        r.say(&format!("{key}.make"), "ok");
        let made = unsafe { OwnedHandle::from_raw_handle(made) };
        r.say(
            &format!("{key}.token_object"),
            object_text(made.as_raw_handle(), OWNER_DACL_LABEL),
        );
        match set_default_list(made.as_raw_handle(), original) {
            Ok(()) => r.say(&format!("{key}.set_default"), "ok"),
            Err(error) => r.say(&format!("{key}.set_default"), error),
        }
        r.say(
            &format!("{key}.default_dacl"),
            default_list_text(made.as_raw_handle()),
        );
        observe_child(r, &key, dir, me, |arguments| {
            start_as(made.as_raw_handle(), exe, arguments)
        });
        if variant == "dup_sa" || (variant == "restricted" && for_bash.is_none()) {
            for_bash = Some(made);
        }
    }

    // Fact 3: Git for Windows's bash, which forks.
    if std::path::Path::new(BASH).exists() {
        let file = dir.join(format!("bash-{me}-plain.txt"));
        bash(r, "3.bash_plain", &file, |arguments| {
            start_plain(BASH, arguments)
        });
        match for_bash.as_ref() {
            Some(made) => {
                let file = dir.join(format!("bash-{me}-token.txt"));
                bash(r, "3.bash_token", &file, |arguments| {
                    start_as(made.as_raw_handle(), BASH, arguments)
                });
            }
            None => r.say("3.bash_token", "no token was made in 2"),
        }
    } else {
        r.say("3.bash", "not installed");
    }

    // Fact 5: the cost of a token of its own per start.
    let mut times = Vec::with_capacity(1000);
    let mut failures = 0;
    for _ in 0..1000 {
        let started = Instant::now();
        let mut made: F::HANDLE = ptr::null_mut();
        let ok = unsafe {
            S::DuplicateTokenEx(
                token,
                S::TOKEN_ASSIGN_PRIMARY
                    | S::TOKEN_DUPLICATE
                    | S::TOKEN_QUERY
                    | S::TOKEN_ADJUST_DEFAULT,
                ptr::from_ref(original_attributes),
                S::SecurityAnonymous,
                S::TokenPrimary,
                &raw mut made,
            )
        };
        if ok == 0 || set_default_list(made, original).is_err() {
            failures += 1;
        }
        if !made.is_null() {
            unsafe { F::CloseHandle(made) };
        }
        times.push(started.elapsed());
    }
    times.sort();
    r.say(
        "5.dup_set_close_us",
        format!(
            "median={:.1} p95={:.1} max={:.1} failures={failures}",
            times[500].as_secs_f64() * 1e6,
            times[950].as_secs_f64() * 1e6,
            times[999].as_secs_f64() * 1e6
        ),
    );
    let _ = primary;
}

fn harness_more(
    r: &mut Report,
    dir: &std::path::Path,
    exe: &str,
    me: u32,
    token: F::HANDLE,
    original: *mut S::ACL,
    original_attributes: &S::SECURITY_ATTRIBUTES,
    primary: &dyn Fn(&mut Report, &str) -> Option<OwnedHandle>,
) {
    // Fact b: the spawning thread impersonates a token with the original
    // default list while it starts a plain, suspended child.
    let mut impersonation: F::HANDLE = ptr::null_mut();
    if unsafe {
        S::DuplicateTokenEx(
            token,
            S::TOKEN_IMPERSONATE | S::TOKEN_QUERY | S::TOKEN_ADJUST_DEFAULT | READ_CONTROL,
            ptr::from_ref(original_attributes),
            S::SecurityImpersonation,
            S::TokenImpersonation,
            &raw mut impersonation,
        )
    } == 0
    {
        r.say("b.dup_impersonation", error());
    } else {
        let impersonation = unsafe { OwnedHandle::from_raw_handle(impersonation) };
        r.say("b.dup_impersonation", "ok");
        r.say(
            "b.set_default",
            match set_default_list(impersonation.as_raw_handle(), original) {
                Ok(()) => "ok".to_owned(),
                Err(error) => error,
            },
        );
        let mut notes: Vec<(String, String)> = Vec::new();
        observe_child(r, "b.impersonated", dir, me, |arguments| {
            let set = unsafe { T::SetThreadToken(ptr::null(), impersonation.as_raw_handle()) };
            notes.push((
                "set_thread_token".into(),
                if set == 0 { error() } else { "ok".into() },
            ));
            let started = start_plain_with(exe, arguments, CREATE_SUSPENDED);
            let reverted = unsafe { S::RevertToSelf() };
            notes.push((
                "revert".into(),
                if reverted == 0 { error() } else { "ok".into() },
            ));
            let (process, pid) = started?;
            fix_and_resume(&mut notes, &process, pid, original);
            Ok((process, pid))
        });
        for (key, value) in notes {
            r.say(&format!("b.impersonated.{key}"), value);
        }
    }

    // Fact c: a suspended plain child's token replaced, with no privilege.
    for variant in ["dup_sa", "restricted"] {
        let key = format!("c.{variant}");
        let made = if variant == "dup_sa" {
            primary(r, &key)
        } else {
            let mut made: F::HANDLE = ptr::null_mut();
            if unsafe {
                S::CreateRestrictedToken(
                    token,
                    0,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    &raw mut made,
                )
            } == 0
            {
                r.say(&format!("{key}.make"), error());
                None
            } else {
                let made = unsafe { OwnedHandle::from_raw_handle(made) };
                if let Err(error) = set_default_list(made.as_raw_handle(), original) {
                    r.say(&format!("{key}.set_default"), error);
                }
                Some(made)
            }
        };
        let Some(made) = made else { continue };
        let mut notes: Vec<(String, String)> = Vec::new();
        observe_child(r, &key, dir, me, |arguments| {
            let (process, pid) = start_plain_with(exe, arguments, CREATE_SUSPENDED)?;
            let value = ProcessAccessToken {
                token: made.as_raw_handle(),
                thread: ptr::null_mut(),
            };
            let set = unsafe {
                NtSetInformationProcess(
                    process.as_raw_handle(),
                    NT::ProcessAccessToken,
                    (&raw const value).cast(),
                    size_of::<ProcessAccessToken>() as u32,
                )
            };
            notes.push(("set_process_access_token".into(), status(set)));
            resume(&mut notes, &process, pid);
            Ok((process, pid))
        });
        for (key2, value) in notes {
            r.say(&format!("{key}.{key2}"), value);
        }
    }

    // Fact e: what the duplicated-token path starts that a plain start
    // does.
    let Some(made) = primary(r, "e") else { return };
    let apps = std::env::var("LOCALAPPDATA")
        .map(|local| std::path::Path::new(&local).join(r"Microsoft\WindowsApps"))
        .ok();
    match apps.as_ref().map(std::fs::read_dir) {
        Some(Ok(entries)) => {
            let names: Vec<String> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            r.say("e.windows_apps", names.join(","));
            let alias = ["winget.exe", "python.exe", "python3.exe"]
                .iter()
                .find(|name| names.iter().any(|n| n.eq_ignore_ascii_case(name)));
            match alias {
                Some(name) => {
                    let path = apps
                        .as_ref()
                        .unwrap()
                        .join(name)
                        .to_string_lossy()
                        .into_owned();
                    let arguments = vec!["--version".to_owned()];
                    for (how, started) in [
                        ("token", start_as(made.as_raw_handle(), &path, &arguments)),
                        ("plain", start_plain(&path, &arguments)),
                    ] {
                        r.say(
                            &format!("e.alias.{name}.{how}"),
                            match started {
                                Ok((process, _)) => wait(&process, CHILD_LIMIT),
                                Err(error) => format!("not started {error}"),
                            },
                        );
                    }
                }
                None => r.say("e.alias", "none of winget.exe, python.exe, python3.exe"),
            }
        }
        Some(Err(error)) => r.say("e.windows_apps", format!("unreadable: {error}")),
        None => r.say("e.windows_apps", "no LOCALAPPDATA"),
    }
    for (how, started) in [
        ("token", start_as(made.as_raw_handle(), NOTEPAD, &[])),
        ("plain", start_plain(NOTEPAD, &[])),
    ] {
        r.say(
            &format!("e.notepad.{how}"),
            match started {
                Ok((process, _)) => {
                    let waited = unsafe { T::WaitForSingleObject(process.as_raw_handle(), 1000) };
                    if waited == F::WAIT_TIMEOUT {
                        unsafe { T::TerminateProcess(process.as_raw_handle(), 1) };
                        "started, running after 1s (killed)".to_owned()
                    } else {
                        format!(
                            "started, ended within 1s: {}",
                            wait(&process, Duration::ZERO)
                        )
                    }
                }
                Err(error) => format!("not started {error}"),
            },
        );
    }
}

/// For a suspended child: its token object's descriptor, then its default
/// list set back to `original` from outside, then a resume.
fn fix_and_resume(
    notes: &mut Vec<(String, String)>,
    process: &OwnedHandle,
    pid: u32,
    original: *mut S::ACL,
) {
    let mut token: F::HANDLE = ptr::null_mut();
    if unsafe { T::OpenProcessToken(process.as_raw_handle(), READ_CONTROL, &raw mut token) } == 0 {
        notes.push(("child_token_read_control".into(), error()));
    } else {
        notes.push((
            "child_token_object".into(),
            object_text(token, OWNER_DACL_LABEL),
        ));
        unsafe { F::CloseHandle(token) };
    }
    let mut token: F::HANDLE = ptr::null_mut();
    if unsafe {
        T::OpenProcessToken(
            process.as_raw_handle(),
            S::TOKEN_ADJUST_DEFAULT | S::TOKEN_QUERY,
            &raw mut token,
        )
    } == 0
    {
        notes.push(("child_token_adjust_default".into(), error()));
    } else {
        notes.push(("child_token_adjust_default".into(), "ok".into()));
        notes.push((
            "child_set_default".into(),
            match set_default_list(token, original) {
                Ok(()) => "ok".into(),
                Err(error) => error,
            },
        ));
        notes.push(("child_default_dacl".into(), default_list_text(token)));
        unsafe { F::CloseHandle(token) };
    }
    resume(notes, process, pid);
}

/// Resumes a suspended child without the first thread's handle, saying
/// first whether a thread opened by id is refused.
fn resume(notes: &mut Vec<(String, String)>, process: &OwnedHandle, pid: u32) {
    notes.push((
        "child_process_object_from_creator".into(),
        object_text(process.as_raw_handle(), OWNER_DACL_LABEL),
    ));
    match threads_of(pid).first() {
        Some(tid) => {
            let handle = unsafe { T::OpenThread(T::THREAD_SUSPEND_RESUME, 0, *tid) };
            if handle.is_null() {
                notes.push(("open_thread_by_id_suspend_resume".into(), error()));
            } else {
                notes.push(("open_thread_by_id_suspend_resume".into(), "open".into()));
                unsafe { F::CloseHandle(handle) };
            }
        }
        None => notes.push((
            "open_thread_by_id_suspend_resume".into(),
            "no thread listed".into(),
        )),
    }
    let mut thread: F::HANDLE = ptr::null_mut();
    let got = unsafe {
        NtGetNextThread(
            process.as_raw_handle(),
            ptr::null_mut(),
            T::THREAD_SUSPEND_RESUME | READ_CONTROL,
            0,
            0,
            &raw mut thread,
        )
    };
    notes.push(("nt_get_next_thread".into(), status(got)));
    if got >= 0 {
        notes.push((
            "first_thread_object_from_creator".into(),
            object_text(thread, OWNER_DACL_LABEL),
        ));
        let resumed = unsafe { T::ResumeThread(thread) };
        unsafe { F::CloseHandle(thread) };
        notes.push((
            "resume_thread".into(),
            if resumed == u32::MAX {
                error()
            } else {
                format!("ok (was suspended {resumed})")
            },
        ));
        if resumed != u32::MAX {
            return;
        }
    }
    let resumed = unsafe { NtResumeProcess(process.as_raw_handle()) };
    notes.push(("nt_resume_process".into(), status(resumed)));
}

/// Pipes as std makes them for `Stdio::piped()`, and as `CreatePipe`
/// makes them.
fn pipes() -> Vec<(String, String)> {
    let mut said = Vec::new();
    let child = Command::new("cmd")
        .args(["/c", "findstr", "x"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    said.push((
        "std_piped".to_owned(),
        match child {
            Err(error) => format!("spawn failed: {error} (os {:?})", error.raw_os_error()),
            Ok(mut child) => {
                let wrote = child.stdin.take().unwrap().write_all(b"x\r\n");
                match child.wait_with_output() {
                    Ok(output) => format!(
                        "write={wrote:?} status={:?} stdout={:?}",
                        output.status.code(),
                        String::from_utf8_lossy(&output.stdout).trim()
                    ),
                    Err(error) => format!("write={wrote:?} wait failed: {error}"),
                }
            }
        },
    ));
    let mut read: F::HANDLE = ptr::null_mut();
    let mut write: F::HANDLE = ptr::null_mut();
    said.push((
        "create_pipe".to_owned(),
        if unsafe { CreatePipe(&raw mut read, &raw mut write, ptr::null(), 0) } == 0 {
            format!("failed {}", error())
        } else {
            let mut count = 0;
            let wrote =
                unsafe { WriteFile(write, b"hi".as_ptr(), 2, &raw mut count, ptr::null_mut()) };
            let wrote = if wrote == 0 {
                error()
            } else {
                format!("ok {count}")
            };
            let mut buffer = [0_u8; 8];
            let got = unsafe {
                ReadFile(
                    read,
                    buffer.as_mut_ptr(),
                    8,
                    &raw mut count,
                    ptr::null_mut(),
                )
            };
            let got = if got == 0 {
                error()
            } else {
                format!(
                    "ok {:?}",
                    String::from_utf8_lossy(&buffer[..count as usize])
                )
            };
            let object = object_text(read, OWNER_DACL);
            unsafe {
                F::CloseHandle(read);
                F::CloseHandle(write);
            }
            format!("write={wrote} read={got} object={object}")
        },
    ));
    // The pipe std makes for a child's output, as `output` uses it.
    said.push((
        "std_output".to_owned(),
        match Command::new("cmd").args(["/c", "echo", "hi"]).output() {
            Ok(output) => format!(
                "status={:?} stdout={:?}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout).trim()
            ),
            Err(error) => format!("failed: {error} (os {:?})", error.raw_os_error()),
        },
    ));
    said
}

/// This thread's desktop and this process's window station, by name.
fn desktop() -> String {
    let name = |handle: F::HANDLE| -> String {
        if handle.is_null() {
            return format!("none {}", error());
        }
        let mut buffer = [0_u16; 256];
        let mut needed = 0;
        if unsafe {
            D::GetUserObjectInformationW(
                handle,
                D::UOI_NAME,
                buffer.as_mut_ptr().cast(),
                512,
                &raw mut needed,
            )
        } == 0
        {
            return format!("unnamed {}", error());
        }
        unsafe { from_wide(buffer.as_ptr()) }
    };
    let desk = unsafe { D::GetThreadDesktop(T::GetCurrentThreadId()) };
    let station = unsafe { D::GetProcessWindowStation() };
    format!("station={} desktop={}", name(station), name(desk))
}

/// Starts a child in role `CHILD` with `start`, opens it as another
/// program of the user would while it waits, and reports what it said.
fn observe_child(
    r: &mut Report,
    key: &str,
    dir: &std::path::Path,
    me: u32,
    start: impl FnOnce(&[String]) -> Started,
) {
    let name = format!("cin-dacl-{me}-{}", key.replace('.', "-"));
    let report = dir.join(format!("{name}-child.txt"));
    // An event the child waits on, open to the user whatever the default.
    let user = user_of(-4_isize as F::HANDLE);
    let attributes = S::SECURITY_ATTRIBUTES {
        nLength: size_of::<S::SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor_from(&format!(
            "D:(A;;GA;;;{user})(A;;GA;;;SY)(A;;GA;;;BA)"
        ))
        .unwrap_or(ptr::null_mut()),
        bInheritHandle: 0,
    };
    let event_name = format!("Local\\{name}-go");
    let event = unsafe { T::CreateEventW(&raw const attributes, 1, 0, wide(&event_name).as_ptr()) };
    if event.is_null() {
        r.say(&format!("{key}.event"), error());
        return;
    }
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    let arguments = role_arguments(
        CHILD,
        &[
            report.to_string_lossy().into_owned(),
            event_name,
            format!("{name}-sem"),
        ],
    );
    match start(&arguments) {
        Err(error) => r.say(&format!("{key}.start"), error),
        Ok((process, pid)) => {
            r.say(&format!("{key}.start"), "ok");
            r.say(&format!("{key}.open_child_as_user"), open_process_line(pid));
            unsafe { T::SetEvent(event.as_raw_handle()) };
            r.say(&format!("{key}.child_wait"), wait(&process, CHILD_LIMIT));
            for line in read_report(&report).lines() {
                let (k, v) = line.split_once(": ").unwrap_or((line, ""));
                r.say(&format!("{key}.child.{k}"), v);
            }
        }
    }
}

fn bash(
    r: &mut Report,
    key: &str,
    file: &std::path::Path,
    start: impl FnOnce(&[String]) -> Started,
) {
    let target = file.to_string_lossy().replace('\\', "/");
    let script = format!("x=$(echo hi | cat); echo \"$x\" > '{target}'");
    match start(&["-c".to_owned(), script]) {
        Err(error) => r.say(&format!("{key}.start"), error),
        Ok((process, _)) => {
            r.say(&format!("{key}.exit"), wait(&process, CHILD_LIMIT));
            r.say(
                &format!("{key}.file"),
                match std::fs::read_to_string(file) {
                    Ok(text) => format!("{text:?} holds_hi={}", text.trim() == "hi"),
                    Err(error) => format!("unreadable: {error}"),
                },
            );
        }
    }
}

/// A process started under the default list being looked at: what it can
/// do with its own token and what its objects are given.
fn child(r: &mut Report, event: &str, semaphore: &str) {
    for (name, right) in [
        ("query", S::TOKEN_QUERY),
        ("adjust_default", S::TOKEN_ADJUST_DEFAULT),
        ("read_control", READ_CONTROL),
    ] {
        let mut token: F::HANDLE = ptr::null_mut();
        if unsafe { T::OpenProcessToken(T::GetCurrentProcess(), right, &raw mut token) } == 0 {
            r.say(&format!("open_own_token_{name}"), error());
        } else {
            r.say(&format!("open_own_token_{name}"), "ok");
            if right == READ_CONTROL {
                r.say("token_object", object_text(token, OWNER_DACL));
            }
            unsafe { F::CloseHandle(token) };
        }
    }
    r.say(
        "process_object",
        object_text(unsafe { T::GetCurrentProcess() }, OWNER_DACL_LABEL),
    );
    let this = unsafe { T::GetCurrentThreadId() };
    let first = threads().first().copied();
    r.say(
        "this_thread_object",
        format!(
            "{} (this thread is the first: {})",
            object_text(unsafe { T::GetCurrentThread() }, OWNER_DACL_LABEL),
            first == Some(this)
        ),
    );
    if let Some(first) = first {
        r.say("own_first_thread_by_id", thread_line(first));
    }
    if let Some(first) = first.filter(|first| *first != this) {
        let handle = unsafe { T::OpenThread(READ_CONTROL, 0, first) };
        if handle.is_null() {
            r.say(
                "first_thread_object",
                format!("OpenThread(READ_CONTROL) {}", error()),
            );
        } else {
            r.say("first_thread_object", object_text(handle, OWNER_DACL_LABEL));
            unsafe { F::CloseHandle(handle) };
        }
    }
    // The pseudo-handle of the process's token, open to query whatever its
    // list says.
    let pseudo = -4_isize as F::HANDLE;
    r.say("token", token_line(pseudo));
    r.say("default_dacl", default_list_text(pseudo));
    r.say("desktop", desktop());
    // A named semaphore made with no descriptor, and a grandchild that
    // tries to signal it.
    let sem_name = format!("Local\\{semaphore}");
    let made = unsafe { T::CreateSemaphoreW(ptr::null(), 0, 10, wide(&sem_name).as_ptr()) };
    if made.is_null() {
        r.say("semaphore", error());
    } else {
        r.say("semaphore_object", object_text(made, OWNER_DACL));
        let report = r.dir().join(format!("{semaphore}-grandchild.txt"));
        let arguments = role_arguments(
            GRANDCHILD,
            &[report.to_string_lossy().into_owned(), sem_name],
        );
        match start_plain(&own_exe(), &arguments) {
            Err(error) => r.say("grandchild_start", error),
            Ok((process, _)) => {
                r.say("grandchild_wait", wait(&process, CHILD_LIMIT));
                for line in read_report(&report).lines() {
                    r.say("grandchild", line);
                }
            }
        }
        unsafe { F::CloseHandle(made) };
    }
    for (key, value) in pipes() {
        r.say(&format!("a.{key}"), value);
    }
    let go = unsafe { T::OpenEventW(SYNCHRONIZE, 0, wide(event).as_ptr()) };
    if go.is_null() {
        r.say("event_open", error());
    } else {
        unsafe { T::WaitForSingleObject(go, 10_000) };
        unsafe { F::CloseHandle(go) };
    }
}

fn grandchild(r: &mut Report, semaphore: &str) {
    let handle =
        unsafe { T::OpenSemaphoreW(T::SEMAPHORE_MODIFY_STATE, 0, wide(semaphore).as_ptr()) };
    if handle.is_null() {
        r.say("open_semaphore_modify_state", error());
    } else {
        let mut previous = 0;
        let released = unsafe { T::ReleaseSemaphore(handle, 1, &raw mut previous) };
        r.say(
            "open_semaphore_modify_state",
            format!(
                "ok, release {}",
                if released == 0 {
                    error()
                } else {
                    "ok".to_owned()
                }
            ),
        );
        unsafe { F::CloseHandle(handle) };
    }
}

fn set_context_verdict(id: u32) -> String {
    let handle = unsafe { T::OpenThread(T::THREAD_SET_CONTEXT, 0, id) };
    if handle.is_null() {
        format!("denied({})", error())
    } else {
        unsafe { F::CloseHandle(handle) };
        "open".to_owned()
    }
}

/// Facts 4 and d: the loader's workers made after the default list:
/// `open` (the control), `closed`, or `imp` (closed, with this thread
/// impersonating a token with the original list while threads are made).
fn workers(r: &mut Report, mode: &str) {
    let pseudo = -4_isize as F::HANDLE;
    r.say("mode", mode);
    r.say("token", token_line(pseudo));
    let mut impersonation: Option<OwnedHandle> = None;
    if mode != "open" {
        let mut token: F::HANDLE = ptr::null_mut();
        if unsafe {
            T::OpenProcessToken(
                T::GetCurrentProcess(),
                S::TOKEN_QUERY | S::TOKEN_ADJUST_DEFAULT | S::TOKEN_DUPLICATE,
                &raw mut token,
            )
        } == 0
        {
            r.say("open_own_token", error());
            return;
        }
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let original = match default_list(token.as_raw_handle()) {
            Ok(original) => original,
            Err(error) => {
                r.say("default_dacl", format!("unreadable {error}"));
                return;
            }
        };
        if mode == "imp" {
            let mut made: F::HANDLE = ptr::null_mut();
            if unsafe {
                S::DuplicateTokenEx(
                    token.as_raw_handle(),
                    S::TOKEN_IMPERSONATE | S::TOKEN_QUERY | S::TOKEN_ADJUST_DEFAULT,
                    ptr::null(),
                    S::SecurityImpersonation,
                    S::TokenImpersonation,
                    &raw mut made,
                )
            } == 0
            {
                r.say("dup_impersonation", error());
                return;
            }
            let made = unsafe { OwnedHandle::from_raw_handle(made) };
            r.say(
                "impersonation_set_default",
                match set_default_list(made.as_raw_handle(), original.1) {
                    Ok(()) => "ok".to_owned(),
                    Err(error) => error,
                },
            );
            r.say(
                "impersonation_default_dacl",
                default_list_text(made.as_raw_handle()),
            );
            impersonation = Some(made);
        }
        let user = user_of(token.as_raw_handle());
        match closed_list(&user).and_then(|list| set_default_list(token.as_raw_handle(), list)) {
            Ok(()) => r.say("set_closed_default", "ok"),
            Err(error) => {
                r.say("set_closed_default", error);
                return;
            }
        }
    }
    r.say("default_dacl", default_list_text(pseudo));
    let mut excluded: HashSet<u32> = threads().into_iter().collect();
    r.say("threads_before", excluded.len());
    let stop = Arc::new(AtomicBool::new(false));
    let (told, ids) = std::sync::mpsc::channel();
    let mut spawned: Vec<std::thread::JoinHandle<()>> = (0..6)
        .map(|_| {
            let stop = Arc::clone(&stop);
            let told = told.clone();
            std::thread::spawn(move || {
                told.send(unsafe { T::GetCurrentThreadId() }).unwrap();
                while !stop.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            })
        })
        .collect();
    for _ in 0..6 {
        excluded.insert(ids.recv().unwrap());
    }
    // A thread that makes a thread when asked, made before any
    // impersonation.
    let (ask, asked) = std::sync::mpsc::channel::<()>();
    let (answer, answered) = std::sync::mpsc::channel::<u32>();
    {
        let stop = Arc::clone(&stop);
        spawned.push(std::thread::spawn(move || {
            while asked.recv().is_ok() {
                let (told, id) = std::sync::mpsc::channel();
                let stop = Arc::clone(&stop);
                std::thread::spawn(move || {
                    told.send(unsafe { T::GetCurrentThreadId() }).unwrap();
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::park_timeout(Duration::from_millis(50));
                    }
                });
                answer.send(id.recv().unwrap()).unwrap();
            }
        }));
    }
    excluded.extend(threads());
    let parked = |stop: &Arc<AtomicBool>| {
        let stop = Arc::clone(stop);
        let (told, id) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            told.send(unsafe { T::GetCurrentThreadId() }).unwrap();
            while !stop.load(Ordering::Relaxed) {
                std::thread::park_timeout(Duration::from_millis(50));
            }
        });
        (handle, id.recv().unwrap())
    };
    if let Some(made) = impersonation.as_ref() {
        let set = unsafe { T::SetThreadToken(ptr::null(), made.as_raw_handle()) };
        r.say(
            "d.set_thread_token",
            if set == 0 { error() } else { "ok".to_owned() },
        );
        let (handle, id) = parked(&stop);
        spawned.push(handle);
        excluded.insert(id);
        r.say(
            "d.thread_made_by_impersonating_thread.set_context",
            set_context_verdict(id),
        );
        ask.send(()).unwrap();
        let id = answered.recv().unwrap();
        excluded.insert(id);
        r.say(
            "d.thread_made_by_other_thread_meanwhile.set_context",
            set_context_verdict(id),
        );
    } else {
        let (handle, id) = parked(&stop);
        spawned.push(handle);
        excluded.insert(id);
        r.say("thread_made_now.set_context", set_context_verdict(id));
    }
    drop(ask);
    // The threads there before, by start: the loader's own pool among them.
    let before_starts: Vec<String> = threads()
        .into_iter()
        .map(|id| format!("{id}:{}", start_of(id)))
        .collect();
    r.say("threads_before_starts", before_starts.join(" "));
    // The process's thread pool made to grow: workers the system makes,
    // as it makes the loader's, through a worker factory.
    let pool: &'static (std::sync::Mutex<Vec<u32>>, std::sync::atomic::AtomicUsize) =
        Box::leak(Box::new((
            std::sync::Mutex::new(Vec::new()),
            std::sync::atomic::AtomicUsize::new(0),
        )));
    unsafe extern "system" fn pooled(_instance: T::PTP_CALLBACK_INSTANCE, context: *mut c_void) {
        let pool = unsafe {
            &*context.cast::<(std::sync::Mutex<Vec<u32>>, std::sync::atomic::AtomicUsize)>()
        };
        pool.0
            .lock()
            .unwrap()
            .push(unsafe { T::GetCurrentThreadId() });
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(150) {
            std::hint::spin_loop();
        }
        pool.1.fetch_add(1, Ordering::SeqCst);
    }
    let mut submitted = 0;
    for _ in 0..8 {
        if unsafe {
            T::TrySubmitThreadpoolCallback(
                Some(pooled),
                ptr::from_ref(pool).cast_mut().cast(),
                ptr::null(),
            )
        } != 0
        {
            submitted += 1;
        }
    }
    let waited = Instant::now();
    while pool.1.load(Ordering::SeqCst) < submitted && waited.elapsed() < Duration::from_secs(5) {
        std::thread::park_timeout(Duration::from_millis(10));
    }
    let mut pool_ids = pool.0.lock().unwrap().clone();
    pool_ids.sort_unstable();
    pool_ids.dedup();
    let mut pool_open = 0;
    let mut pool_said = Vec::new();
    for id in &pool_ids {
        let verdict = set_context_verdict(*id);
        if verdict == "open" {
            pool_open += 1;
        }
        let made_before = excluded.contains(id);
        pool_said.push(format!(
            "{id}:{verdict}{}:{}",
            if made_before { ":existed" } else { "" },
            start_of(*id)
        ));
    }
    r.say(
        "pool",
        format!(
            "submitted={submitted} done={} threads={} open={pool_open} [{}]",
            pool.1.load(Ordering::SeqCst),
            pool_ids.len(),
            pool_said.join(" ")
        ),
    );
    excluded.extend(threads());
    let mut seen: Vec<(u32, u128, String, bool, String)> = Vec::new();
    for (round_name, dlls, rounds) in [
        (
            "loads",
            &[
                "dbghelp.dll",
                "winhttp.dll",
                "wininet.dll",
                "mshtml.dll",
                "d3d11.dll",
                "dxgi.dll",
                "urlmon.dll",
                "windowscodecs.dll",
                "propsys.dll",
                "shell32.dll",
            ][..],
            20,
        ),
        (
            "loads_later",
            &[
                "msi.dll",
                "d2d1.dll",
                "dwrite.dll",
                "mf.dll",
                "xmllite.dll",
                "netapi32.dll",
                "comdlg32.dll",
                "wlanapi.dll",
            ][..],
            10,
        ),
    ] {
        let mut loads = Vec::new();
        for dll in dlls {
            let name = wide(dll);
            let already = !unsafe { L::GetModuleHandleW(name.as_ptr()) }.is_null();
            let started = Instant::now();
            let loaded = unsafe { L::LoadLibraryW(name.as_ptr()) };
            loads.push(format!(
                "{dll}={}{}({}us)",
                if loaded.is_null() {
                    error()
                } else {
                    "ok".to_owned()
                },
                if already { ",already" } else { "" },
                started.elapsed().as_micros()
            ));
        }
        r.say(round_name, loads.join(" "));
        let loaded_at = Instant::now();
        // Each new thread: when first seen, its verdicts, ever open, its
        // start.
        for round in 0..=rounds {
            if round > 0 {
                std::thread::sleep(Duration::from_millis(100));
            }
            for id in threads() {
                if excluded.contains(&id) {
                    continue;
                }
                let verdict = set_context_verdict(id);
                let open = verdict == "open";
                match seen.iter_mut().find(|entry| entry.0 == id) {
                    Some(entry) => {
                        if !entry.2.ends_with(&verdict) {
                            let _ = write!(entry.2, ">{verdict}@{round}");
                        }
                        entry.3 |= open;
                    }
                    None => seen.push((
                        id,
                        loaded_at.elapsed().as_millis(),
                        format!("{round_name}:{verdict}"),
                        open,
                        start_of(id),
                    )),
                }
            }
        }
    }
    if impersonation.is_some() {
        let reverted = unsafe { S::RevertToSelf() };
        r.say(
            "d.revert",
            if reverted == 0 {
                error()
            } else {
                "ok".to_owned()
            },
        );
    }
    stop.store(true, Ordering::Relaxed);
    for thread in spawned {
        let _ = thread.join();
    }
    let open: Vec<_> = seen.iter().filter(|entry| entry.3).collect();
    let in_ntdll = open
        .iter()
        .filter(|entry| entry.4.to_ascii_lowercase().contains("ntdll.dll"))
        .count();
    r.say(
        "counts",
        format!(
            "new={} open={} open_in_ntdll={in_ntdll}",
            seen.len(),
            open.len()
        ),
    );
    for (id, at, verdict, _, start) in &seen {
        r.say(
            "thread",
            format!("id={id} first_seen={at}ms set_context={verdict} start={start}"),
        );
    }
}

/// A thread's start address as module+offset, asked first with the
/// limited right a closed thread keeps.
fn start_of(id: u32) -> String {
    let mut said = String::new();
    for (name, right) in [
        ("limited", T::THREAD_QUERY_LIMITED_INFORMATION),
        ("full", T::THREAD_QUERY_INFORMATION),
    ] {
        let handle = unsafe { T::OpenThread(right, 0, id) };
        if handle.is_null() {
            let _ = write!(said, "[{name}: open {}]", error());
            continue;
        }
        let mut address: usize = 0;
        let asked = unsafe {
            NT::NtQueryInformationThread(
                handle,
                NT::ThreadQuerySetWin32StartAddress,
                (&raw mut address).cast(),
                size_of::<usize>() as u32,
                ptr::null_mut(),
            )
        };
        unsafe { F::CloseHandle(handle) };
        if asked < 0 {
            let _ = write!(said, "[{name}: {}]", status(asked));
            continue;
        }
        let mut module: F::HMODULE = ptr::null_mut();
        if unsafe {
            L::GetModuleHandleExW(
                L::GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | L::GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                address as *const u16,
                &raw mut module,
            )
        } == 0
        {
            return format!("{said}{address:#x} (no module)");
        }
        let mut path = [0_u16; 512];
        let length = unsafe { L::GetModuleFileNameW(module, path.as_mut_ptr(), 512) } as usize;
        let path = String::from_utf16_lossy(&path[..length]);
        let file = path.rsplit('\\').next().unwrap_or(&path).to_owned();
        return format!("{said}{file}+{:#x}", address - module as usize);
    }
    said
}

/// The privileges a token holds, by LUID.
fn privileges_of(token: F::HANDLE) -> String {
    match token_information(token, S::TokenPrivileges) {
        Ok(buffer) => {
            let privileges = buffer.as_ptr().cast::<S::TOKEN_PRIVILEGES>();
            let count = unsafe { (*privileges).PrivilegeCount } as usize;
            let first =
                unsafe { (&raw const (*privileges).Privileges).cast::<S::LUID_AND_ATTRIBUTES>() };
            (0..count)
                .map(|at| {
                    let privilege = unsafe { *first.add(at) };
                    format!("{}:{:#x}", privilege.Luid.LowPart, privilege.Attributes)
                })
                .collect::<Vec<_>>()
                .join(",")
        }
        Err(error) => format!("unreadable {error}"),
    }
}

/// Says the window station's and desktop's lists, then grants the user
/// every right on both, so that a process of a token without the
/// Administrators group can start its user32 (a runner's station may grant
/// only the Administrators group and SYSTEM).
fn grant_station(user: &str, notes: &mut String) {
    for (name, all, is_station) in [
        ("WinSta0", 0x000F_037F_u32, true),
        ("Default", 0x000F_01FF, false),
    ] {
        let access = READ_CONTROL | 0x0004_0000;
        let handle = unsafe {
            if is_station {
                D::OpenWindowStationW(wide(name).as_ptr(), 0, access)
            } else {
                D::OpenDesktopW(wide(name).as_ptr(), 0, 0, access)
            }
        };
        if handle.is_null() {
            let _ = writeln!(notes, "test.{name}: unopened {}", error());
            continue;
        }
        let before = object_text(handle, S::DACL_SECURITY_INFORMATION);
        let _ = writeln!(notes, "test.{name}.before: {before}");
        let after = format!("{before}(A;;{all:#x};;;{user})");
        let set = descriptor_from(&after).and_then(|descriptor| {
            checked(unsafe {
                S::SetKernelObjectSecurity(handle, S::DACL_SECURITY_INFORMATION, descriptor)
            })
        });
        let _ = writeln!(notes, "test.{name}.grant_user: {set:?}");
        unsafe { F::CloseHandle(handle) };
    }
}

/// The token a probe runs its roles under: `restricted` (no privileges,
/// the Administrators group for denying only, nothing else changed),
/// `medium` (the same at medium integrity, with an ordinary user's owner,
/// default list and token object list), or none for `elevated`.
fn probe_token(kind: &str, notes: &mut String) -> Option<OwnedHandle> {
    let mut own: F::HANDLE = ptr::null_mut();
    checked(unsafe {
        T::OpenProcessToken(T::GetCurrentProcess(), S::TOKEN_ALL_ACCESS, &raw mut own)
    })
    .unwrap();
    let own = unsafe { OwnedHandle::from_raw_handle(own) };
    let _ = writeln!(notes, "test.token: {}", token_line(own.as_raw_handle()));
    let _ = writeln!(
        notes,
        "test.default_dacl: {}",
        default_list_text(own.as_raw_handle())
    );
    let _ = writeln!(
        notes,
        "test.token_object: {}",
        object_text(own.as_raw_handle(), OWNER_DACL_LABEL)
    );
    if kind == "elevated" {
        return None;
    }
    let mut administrators = [0_u32; 17];
    let mut size = size_of_val(&administrators) as u32;
    checked(unsafe {
        S::CreateWellKnownSid(
            S::WinBuiltinAdministratorsSid,
            ptr::null_mut(),
            administrators.as_mut_ptr().cast(),
            &raw mut size,
        )
    })
    .unwrap();
    let disabled = S::SID_AND_ATTRIBUTES {
        Sid: administrators.as_mut_ptr().cast(),
        Attributes: 0,
    };
    // `restricted`: every privilege gone, as `DISABLE_MAX_PRIVILEGE` does;
    // `medium`: every privilege but `SeChangeNotifyPrivilege` (LUID 23),
    // which an ordinary user holds.
    let deleted: Vec<S::LUID_AND_ATTRIBUTES> =
        match token_information(own.as_raw_handle(), S::TokenPrivileges) {
            Ok(buffer) => {
                let privileges = buffer.as_ptr().cast::<S::TOKEN_PRIVILEGES>();
                let count = unsafe { (*privileges).PrivilegeCount } as usize;
                let first = unsafe {
                    (&raw const (*privileges).Privileges).cast::<S::LUID_AND_ATTRIBUTES>()
                };
                (0..count)
                    .map(|at| unsafe { *first.add(at) })
                    .filter(|privilege| {
                        privilege.Luid.LowPart != 23 || privilege.Luid.HighPart != 0
                    })
                    .collect()
            }
            Err(error) => panic!("privileges unreadable {error}"),
        };
    let mut made: F::HANDLE = ptr::null_mut();
    let restricted = kind == "restricted";
    checked(unsafe {
        S::CreateRestrictedToken(
            own.as_raw_handle(),
            if restricted {
                S::DISABLE_MAX_PRIVILEGE
            } else {
                0
            },
            1,
            &raw const disabled,
            if restricted { 0 } else { deleted.len() as u32 },
            if restricted {
                ptr::null()
            } else {
                deleted.as_ptr()
            },
            0,
            ptr::null(),
            &raw mut made,
        )
    })
    .unwrap();
    let made = unsafe { OwnedHandle::from_raw_handle(made) };
    let token = made.as_raw_handle();
    let _ = writeln!(notes, "probe.privileges: {}", privileges_of(token));
    if kind == "medium" {
        let user = user_of(token);
        let logon = logon_of(token);
        let mut medium: S::PSID = ptr::null_mut();
        checked(unsafe {
            A::ConvertStringSidToSidW(wide("S-1-16-8192").as_ptr(), &raw mut medium)
        })
        .unwrap();
        let label = S::TOKEN_MANDATORY_LABEL {
            Label: S::SID_AND_ATTRIBUTES {
                Sid: medium,
                Attributes: 0x20,
            },
        };
        let set = checked(unsafe {
            S::SetTokenInformation(
                token,
                S::TokenIntegrityLevel,
                (&raw const label).cast(),
                size_of::<S::TOKEN_MANDATORY_LABEL>() as u32 + S::GetLengthSid(medium),
            )
        });
        let _ = writeln!(notes, "probe.set_integrity_medium: {set:?}");
        let mut user_sid: S::PSID = ptr::null_mut();
        checked(unsafe { A::ConvertStringSidToSidW(wide(&user).as_ptr(), &raw mut user_sid) })
            .unwrap();
        let owner = S::TOKEN_OWNER { Owner: user_sid };
        let set = checked(unsafe {
            S::SetTokenInformation(
                token,
                S::TokenOwner,
                (&raw const owner).cast(),
                size_of::<S::TOKEN_OWNER>() as u32,
            )
        });
        let _ = writeln!(notes, "probe.set_owner_user: {set:?}");
        let set = descriptor_from(&format!(
            "D:(A;;GA;;;{user})(A;;GA;;;SY)(A;;GRGX;;;{logon})"
        ))
        .and_then(list_of)
        .and_then(|list| set_default_list(token, list));
        let _ = writeln!(notes, "probe.set_default_dacl: {set:?}");
        let set = descriptor_from(&format!("O:{user}D:(A;;GA;;;{user})(A;;GA;;;SY)")).and_then(
            |descriptor| {
                checked(unsafe { S::SetKernelObjectSecurity(token, OWNER_DACL, descriptor) })
            },
        );
        let _ = writeln!(notes, "probe.set_token_object: {set:?}");
    }
    let _ = writeln!(notes, "probe.token: {}", token_line(token));
    let _ = writeln!(notes, "probe.default_dacl: {}", default_list_text(token));
    let _ = writeln!(
        notes,
        "probe.token_object: {}",
        object_text(token, OWNER_DACL_LABEL)
    );
    Some(made)
}

/// Runs `roles` under the token `kind` names, then fails on purpose with
/// every report.
fn probe(kind: &str, roles: &[(&str, &str)]) {
    let dir = std::env::temp_dir().join(format!("cin-dacl-probe-{}-{kind}", std::process::id()));
    let mut out = String::new();
    let _ = writeln!(out, "probe: {kind}");
    // A folder the probe's user may write in, whatever the temporary
    // folder's own list.
    let user = user_of(-4_isize as F::HANDLE);
    let descriptor = descriptor_from(&format!(
        "D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
    ))
    .unwrap();
    let attributes = S::SECURITY_ATTRIBUTES {
        nLength: size_of::<S::SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let made =
        unsafe { CreateDirectoryW(wide(&dir.to_string_lossy()).as_ptr(), &raw const attributes) };
    let _ = writeln!(
        out,
        "test.dir: {} made={}",
        dir.display(),
        if made == 0 { error() } else { "ok".to_owned() }
    );
    let token = probe_token(kind, &mut out);
    if token.is_some() {
        grant_station(&user, &mut out);
    }
    let exe = own_exe();
    for (role, mode) in roles {
        let report = dir.join(format!("{role}-{mode}.txt"));
        let arguments = role_arguments(
            role,
            &[report.to_string_lossy().into_owned(), (*mode).to_owned()],
        );
        let started = match token.as_ref() {
            Some(token) => start_as(token.as_raw_handle(), &exe, &arguments),
            None => start_plain(&exe, &arguments),
        };
        let ended = match started {
            Ok((process, _)) => wait(&process, ROLE_LIMIT),
            Err(error) => format!("not started {error}"),
        };
        let _ = writeln!(
            out,
            "\n=== {kind} {role} {mode}: {ended} ===\n{}",
            read_report(&report)
        );
    }
    println!("{out}");
    panic!("the probe fails on purpose, to carry its reports:\n{out}");
}

const BASE: &[(&str, &str)] = &[(HARNESS, "base")];
const MORE: &[(&str, &str)] = &[(HARNESS, "more")];
const WORKERS_ALL: &[(&str, &str)] = &[(WORKERS, "open"), (WORKERS, "closed"), (WORKERS, "imp")];

#[test]
fn sys_dacl_probe_restricted_base() {
    probe("restricted", BASE);
}

#[test]
fn sys_dacl_probe_restricted_more() {
    probe("restricted", MORE);
}

#[test]
fn sys_dacl_probe_restricted_workers() {
    probe("restricted", WORKERS_ALL);
}

#[test]
fn sys_dacl_probe_medium_base() {
    probe("medium", BASE);
}

#[test]
fn sys_dacl_probe_medium_more() {
    probe("medium", MORE);
}

#[test]
fn sys_dacl_probe_medium_workers() {
    probe("medium", WORKERS_ALL);
}

#[test]
fn sys_dacl_probe_elevated_base() {
    probe("elevated", BASE);
}

#[test]
fn sys_dacl_probe_elevated_more() {
    probe("elevated", MORE);
}

#[test]
fn sys_dacl_probe_elevated_workers() {
    probe("elevated", WORKERS_ALL);
}

/// Route (B): what each step of a start through std's `Command`, with the
/// starting thread impersonating a token with the original default list,
/// gives, and how long each step took.
struct RouteB {
    notes: Vec<(String, String)>,
    /// Steps 1, 2, 3 (the spawn), 4, 5, 6 and 7.
    times: [Duration; 7],
}

/// A token, the original default list and the process's list a plain
/// start gives, for route (B).
#[derive(Clone, Copy)]
struct RouteBInputs {
    token: F::HANDLE,
    original: *mut S::ACL,
    attributes: *const S::SECURITY_ATTRIBUTES,
    process_list: *mut S::ACL,
}

unsafe impl Send for RouteBInputs {}
unsafe impl Sync for RouteBInputs {}

fn said(ok: i32) -> String {
    if ok == 0 { error() } else { "ok".to_owned() }
}

/// The impersonation token of step 1: a duplicate of `token` with the
/// original default list (`dup`), or that duplicate restricted with
/// nothing taken away (`restricted`).
fn route_b_token(
    inputs: RouteBInputs,
    variant: &str,
    notes: &mut Vec<(String, String)>,
) -> Option<OwnedHandle> {
    let mut made: F::HANDLE = ptr::null_mut();
    if unsafe {
        S::DuplicateTokenEx(
            inputs.token,
            S::TOKEN_IMPERSONATE | S::TOKEN_QUERY | S::TOKEN_ADJUST_DEFAULT | S::TOKEN_DUPLICATE,
            inputs.attributes,
            S::SecurityImpersonation,
            S::TokenImpersonation,
            &raw mut made,
        )
    } == 0
    {
        notes.push(("1.duplicate".into(), error()));
        return None;
    }
    let mut made = unsafe { OwnedHandle::from_raw_handle(made) };
    if variant == "restricted" {
        let mut restricted: F::HANDLE = ptr::null_mut();
        if unsafe {
            S::CreateRestrictedToken(
                made.as_raw_handle(),
                0,
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                &raw mut restricted,
            )
        } == 0
        {
            notes.push(("1.restricted".into(), error()));
            return None;
        }
        made = unsafe { OwnedHandle::from_raw_handle(restricted) };
    }
    if let Err(error) = set_default_list(made.as_raw_handle(), inputs.original) {
        notes.push(("1.set_default".into(), error));
        return None;
    }
    Some(made)
}

/// Starts `command` by route (B), with `CREATE_SUSPENDED`, and resumes it.
fn route_b(
    inputs: RouteBInputs,
    variant: &str,
    command: &mut Command,
    detail: bool,
) -> (Result<std::process::Child, String>, RouteB) {
    let mut notes = Vec::new();
    let mut times = [Duration::ZERO; 7];
    let started = Instant::now();
    let Some(impersonation) = route_b_token(inputs, variant, &mut notes) else {
        return (Err("step 1 refused".into()), RouteB { notes, times });
    };
    times[0] = started.elapsed();
    let started = Instant::now();
    let set = unsafe { T::SetThreadToken(ptr::null(), impersonation.as_raw_handle()) };
    times[1] = started.elapsed();
    if set == 0 {
        notes.push(("2.set_thread_token".into(), error()));
        return (Err("step 2 refused".into()), RouteB { notes, times });
    }
    let started = Instant::now();
    let spawned = command.creation_flags(CREATE_SUSPENDED).spawn();
    times[2] = started.elapsed();
    let started = Instant::now();
    let reverted = unsafe { S::RevertToSelf() };
    times[3] = started.elapsed();
    if reverted == 0 {
        notes.push(("4.revert".into(), error()));
    }
    let child = match spawned {
        Ok(child) => child,
        Err(error) => {
            notes.push((
                "3.spawn".into(),
                format!("{error} (os {:?})", error.raw_os_error()),
            ));
            return (Err("step 3 refused".into()), RouteB { notes, times });
        }
    };
    let process = child.as_raw_handle();
    let pid = child.id();
    if detail {
        notes.push(("3.spawn".into(), "ok".into()));
        let mut token: F::HANDLE = ptr::null_mut();
        if unsafe { T::OpenProcessToken(process, READ_CONTROL, &raw mut token) } == 0 {
            notes.push(("3.child_token_object".into(), error()));
        } else {
            notes.push((
                "3.child_token_object".into(),
                object_text(token, OWNER_DACL_LABEL),
            ));
            unsafe { F::CloseHandle(token) };
        }
        notes.push((
            "3.child_process_object".into(),
            object_text(process, OWNER_DACL_LABEL),
        ));
        notes.push(("3.open_child_as_user".into(), open_process_line(pid)));
    }
    let started = Instant::now();
    let mut token: F::HANDLE = ptr::null_mut();
    let opened = unsafe {
        T::OpenProcessToken(
            process,
            S::TOKEN_ADJUST_DEFAULT | S::TOKEN_QUERY,
            &raw mut token,
        )
    };
    let fixed = if opened == 0 {
        Err(format!("open {}", error()))
    } else {
        let before = if detail {
            default_list_text(token)
        } else {
            String::new()
        };
        let set = set_default_list(token, inputs.original);
        let after = if detail {
            default_list_text(token)
        } else {
            String::new()
        };
        unsafe { F::CloseHandle(token) };
        set.map(|()| (before, after))
    };
    times[4] = started.elapsed();
    match fixed {
        Ok((before, after)) => {
            if detail {
                notes.push(("5.child_default_before".into(), before));
                notes.push(("5.child_default_after".into(), after));
            }
        }
        Err(error) => notes.push(("5.fix_child_default".into(), error)),
    }
    let started = Instant::now();
    let set = unsafe {
        A::SetSecurityInfo(
            process,
            A::SE_KERNEL_OBJECT,
            S::DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            inputs.process_list,
            ptr::null(),
        )
    };
    times[5] = started.elapsed();
    if set != 0 {
        notes.push(("6.set_security_info".into(), format!("err={set}")));
    }
    if detail {
        // Why step 6 may be refused: the access the creator's handle holds,
        // and the nearest variants.
        let mut basic = [0_u32; 14];
        let asked = unsafe {
            windows_sys::Wdk::Foundation::NtQueryObject(
                process,
                windows_sys::Wdk::Foundation::ObjectBasicInformation,
                basic.as_mut_ptr().cast(),
                size_of_val(&basic) as u32,
                ptr::null_mut(),
            )
        };
        notes.push((
            "6.creator_handle_granted_access".into(),
            if asked < 0 {
                status(asked)
            } else {
                format!("{:#x}", basic[1])
            },
        ));
        let set = descriptor_from(&list_text(inputs.process_list)).and_then(|descriptor| {
            checked(unsafe {
                S::SetKernelObjectSecurity(process, S::DACL_SECURITY_INFORMATION, descriptor)
            })
        });
        notes.push((
            "6.variant_set_kernel_object_security".into(),
            format!("{set:?}"),
        ));
        let mut duplicate: F::HANDLE = ptr::null_mut();
        let duplicated = unsafe {
            F::DuplicateHandle(
                T::GetCurrentProcess(),
                process,
                T::GetCurrentProcess(),
                &raw mut duplicate,
                0x0004_0000,
                0,
                0,
            )
        };
        notes.push((
            "6.variant_duplicate_handle_write_dac".into(),
            said(duplicated),
        ));
        if duplicated != 0 {
            unsafe { F::CloseHandle(duplicate) };
        }
        let opened = unsafe { T::OpenProcess(0x0004_0000, 0, pid) };
        notes.push((
            "6.variant_open_process_write_dac".into(),
            if opened.is_null() {
                error()
            } else {
                "ok".into()
            },
        ));
        if !opened.is_null() {
            unsafe { F::CloseHandle(opened) };
        }
        notes.push((
            "6.child_process_object".into(),
            object_text(process, OWNER_DACL_LABEL),
        ));
        notes.push(("6.open_child_as_user".into(), open_process_line(pid)));
        match threads_of(pid).first() {
            Some(tid) => {
                let handle = unsafe { T::OpenThread(READ_CONTROL, 0, *tid) };
                if handle.is_null() {
                    notes.push((
                        "6.first_thread_object".into(),
                        format!("OpenThread(READ_CONTROL) {}", error()),
                    ));
                } else {
                    notes.push((
                        "6.first_thread_object".into(),
                        object_text(handle, OWNER_DACL_LABEL),
                    ));
                    unsafe { F::CloseHandle(handle) };
                }
                notes.push(("6.first_thread_as_user".into(), thread_line(*tid)));
            }
            None => notes.push(("6.first_thread_object".into(), "no thread listed".into())),
        }
    }
    let started = Instant::now();
    let resumed = unsafe { NtResumeProcess(process) };
    times[6] = started.elapsed();
    if resumed < 0 {
        notes.push(("7.resume".into(), status(resumed)));
    }
    (Ok(child), RouteB { notes, times })
}

/// What `OpenThread` gets of a thread for each right.
fn thread_line(tid: u32) -> String {
    let rights = [
        ("set_context", T::THREAD_SET_CONTEXT),
        ("suspend_resume", T::THREAD_SUSPEND_RESUME),
        ("query_information", T::THREAD_QUERY_INFORMATION),
        ("query_limited", T::THREAD_QUERY_LIMITED_INFORMATION),
        ("synchronize", SYNCHRONIZE),
    ];
    let mut said = Vec::new();
    for (name, right) in rights {
        let handle = unsafe { T::OpenThread(right, 0, tid) };
        if handle.is_null() {
            said.push(format!("{name}=denied({})", error()));
        } else {
            said.push(format!("{name}=open"));
            unsafe { F::CloseHandle(handle) };
        }
    }
    said.join(" ")
}

fn piped(program: &str, arguments: &[&str]) -> Command {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn short(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    let cut: String = text.chars().take(160).collect();
    format!("{cut:?}")
}

/// Closes a child's input, waits up to `limit`, and says how it ended and
/// what it wrote.
fn finish(mut child: std::process::Child, limit: Duration) -> String {
    drop(child.stdin.take());
    let waited = unsafe { T::WaitForSingleObject(child.as_raw_handle(), limit.as_millis() as u32) };
    if waited == F::WAIT_TIMEOUT {
        let _ = child.kill();
        return format!("hung past {}s (killed)", limit.as_secs());
    }
    match child.wait_with_output() {
        Ok(output) => format!(
            "status={:?} stdout={} stderr={}",
            output.status.code(),
            short(&output.stdout),
            short(&output.stderr)
        ),
        Err(error) => format!("wait failed: {error}"),
    }
}

fn say_notes(r: &mut Report, key: &str, notes: &[(String, String)]) {
    for (name, value) in notes {
        r.say(&format!("{key}.{name}"), value);
    }
}

fn harness_routeb(
    r: &mut Report,
    dir: &std::path::Path,
    exe: &str,
    me: u32,
    token: F::HANDLE,
    original: *mut S::ACL,
    original_attributes: &S::SECURITY_ATTRIBUTES,
    part: &str,
) {
    // The list a plain start gives a process today: the original default
    // list, its generic rights as a process's.
    let shaped = list_text(original)
        .replace(";;GA;;;", ";;0x1fffff;;;")
        .replace(";;GXGR;;;", ";;0x121411;;;")
        .replace(";;GRGX;;;", ";;0x121411;;;");
    r.say("b.process_list", &shaped);
    let process_list = match descriptor_from(&shaped).and_then(list_of) {
        Ok(list) => list,
        Err(error) => {
            r.say("b.process_list_built", error);
            return;
        }
    };
    let inputs = RouteBInputs {
        token,
        original,
        attributes: ptr::from_ref(original_attributes),
        process_list,
    };
    match part {
        "routeb" => routeb_facts(r, dir, exe, me, inputs),
        "routeb_cost" => routeb_cost(r, inputs),
        _ => routeb_concurrent(r, inputs),
    }
}

fn routeb_facts(r: &mut Report, dir: &std::path::Path, exe: &str, me: u32, inputs: RouteBInputs) {
    // B1: pipes made while impersonating.
    match route_b_token(inputs, "dup", &mut Vec::new()) {
        Some(impersonation) => {
            let set = unsafe { T::SetThreadToken(ptr::null(), impersonation.as_raw_handle()) };
            r.say("b1.set_thread_token", said(set));
            for (key, value) in pipes() {
                r.say(&format!("b1.while_impersonating.{key}"), value);
            }
            r.say("b1.revert", said(unsafe { S::RevertToSelf() }));
        }
        None => r.say("b1.token", "not made"),
    }
    for (key, value) in pipes() {
        r.say(&format!("b1.after_revert.{key}"), value);
    }
    let (child, route) = route_b(
        inputs,
        "dup",
        &mut piped("cmd", &["/c", "echo", "hi"]),
        true,
    );
    say_notes(r, "b1.route_b_cmd_echo", &route.notes);
    r.say(
        "b1.route_b_cmd_echo.output",
        match child {
            Ok(child) => finish(child, CHILD_LIMIT),
            Err(error) => error,
        },
    );

    // B2 and B8: CHILD's reports after route (B), both variants.
    for variant in ["dup", "restricted"] {
        let key = format!("b2.{variant}");
        let mut notes = Vec::new();
        let drained: Arc<std::sync::Mutex<String>> = Arc::default();
        observe_child(r, &key, dir, me, |arguments| {
            let mut command = Command::new(exe);
            command
                .args(arguments)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let (child, route) = route_b(inputs, variant, &mut command, true);
            notes = route.notes;
            let mut child = child?;
            for mut stream in [
                Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>,
                Box::new(child.stderr.take().unwrap()),
            ] {
                let drained = Arc::clone(&drained);
                std::thread::spawn(move || {
                    let mut text = String::new();
                    let _ = stream.read_to_string(&mut text);
                    drained.lock().unwrap().push_str(&text);
                });
            }
            drop(child.stdin.take());
            let pid = child.id();
            Ok((
                unsafe { OwnedHandle::from_raw_handle(child.into_raw_handle()) },
                pid,
            ))
        });
        say_notes(r, &key, &notes);
        let text = drained.lock().unwrap().clone();
        r.say(&format!("{key}.child_piped_output"), short(text.as_bytes()));
    }

    // B3: bash, which forks, with its output piped, and a grandchild.
    if std::path::Path::new(BASH).exists() {
        let script = "x=$(echo hi | cat); echo \"$x\"; sh -c 'echo grand'";
        let (child, route) = route_b(inputs, "dup", &mut piped(BASH, &["-c", script]), false);
        say_notes(r, "b3.bash", &route.notes);
        r.say(
            "b3.bash.output",
            match child {
                Ok(child) => finish(child, CHILD_LIMIT),
                Err(error) => error,
            },
        );
    } else {
        r.say("b3.bash", "not installed");
    }

    // B4: .NET programs and a cmd pipeline.
    let programs: [(&str, &str, &[&str]); 4] = [
        (
            "powershell",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::Out.Write('ps-ok'); exit 0",
            ],
        ),
        (
            "pwsh",
            r"C:\Program Files\PowerShell\7\pwsh.exe",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::Out.Write('pwsh-ok'); exit 0",
            ],
        ),
        ("cmd_pipeline", "cmd", &["/c", "echo hi| findstr hi | sort"]),
        (
            "dotnet",
            r"C:\Program Files\dotnet\dotnet.exe",
            &["--version"],
        ),
    ];
    for (name, program, arguments) in programs {
        if program.contains('\\') && !std::path::Path::new(program).exists() {
            r.say(&format!("b4.{name}"), "not installed");
            continue;
        }
        let (child, route) = route_b(inputs, "dup", &mut piped(program, arguments), false);
        say_notes(r, &format!("b4.{name}"), &route.notes);
        r.say(
            &format!("b4.{name}.output"),
            match child {
                Ok(child) => finish(child, Duration::from_secs(20)),
                Err(error) => error,
            },
        );
    }

    // B5: app execution aliases.
    let apps = std::env::var("LOCALAPPDATA")
        .map(|local| std::path::Path::new(&local).join(r"Microsoft\WindowsApps"))
        .ok();
    for name in ["winget.exe", "python.exe"] {
        let Some(path) = apps.as_ref().map(|apps| apps.join(name)) else {
            r.say("b5", "no LOCALAPPDATA");
            break;
        };
        if std::fs::symlink_metadata(&path).is_err() {
            r.say(&format!("b5.{name}"), "no alias");
            continue;
        }
        let path = path.to_string_lossy().into_owned();
        let (child, route) = route_b(inputs, "dup", &mut piped(&path, &["--version"]), false);
        say_notes(r, &format!("b5.{name}"), &route.notes);
        r.say(
            &format!("b5.{name}.route_b"),
            match child {
                Ok(child) => finish(child, CHILD_LIMIT),
                Err(error) => error,
            },
        );
        r.say(
            &format!("b5.{name}.plain"),
            match piped(&path, &["--version"]).spawn() {
                Ok(child) => finish(child, CHILD_LIMIT),
                Err(error) => format!("spawn failed: {error}"),
            },
        );
    }
}

fn spread(times: &mut [Duration]) -> String {
    times.sort();
    let at = |q: usize| times[(times.len() - 1) * q / 100].as_secs_f64() * 1e6;
    format!("median={:.1} p95={:.1} max={:.1}", at(50), at(95), at(100))
}

/// B6: each step's cost over 200 starts, against a plain spawn.
fn routeb_cost(r: &mut Report, inputs: RouteBInputs) {
    const STARTS: usize = 200;
    let mut steps: Vec<Vec<Duration>> = vec![Vec::new(); 7];
    let mut totals = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let begun = Instant::now();
    for _ in 0..STARTS {
        if begun.elapsed() > Duration::from_secs(20) {
            break;
        }
        let (child, route) = route_b(
            inputs,
            "dup",
            &mut piped("cmd", &["/c", "exit", "0"]),
            false,
        );
        for (at, time) in route.times.iter().enumerate() {
            steps[at].push(*time);
        }
        totals.push(route.times.iter().sum());
        if !route.notes.is_empty() {
            failures.push(format!("{:?}", route.notes));
        }
        if let Ok(child) = child {
            let _ = finish(child, CHILD_LIMIT);
        }
    }
    let names = [
        "1.duplicate",
        "2.impersonate",
        "3.spawn",
        "4.revert",
        "5.child_default",
        "6.set_security_info",
        "7.resume",
    ];
    for (name, times) in names.iter().zip(steps.iter_mut()) {
        r.say(&format!("b6.{name}_us"), spread(times));
    }
    r.say("b6.route_b_starts", totals.len());
    r.say("b6.route_b_total_us", spread(&mut totals));
    r.say(
        "b6.route_b_wall_s",
        format!("{:.1}", begun.elapsed().as_secs_f64()),
    );
    r.say(
        "b6.failures",
        format!("{} {:?}", failures.len(), failures.first()),
    );
    // A plain spawn as today: with the original default list back for the
    // measurement, since under the closed one a piped spawn is refused.
    let reopened = set_default_list(inputs.token, inputs.original);
    r.say("b6.plain_with_original_list", format!("{reopened:?}"));
    let mut plain = Vec::new();
    let mut plain_failures = 0;
    let begun = Instant::now();
    for _ in 0..STARTS {
        if begun.elapsed() > Duration::from_secs(20) {
            break;
        }
        let started = Instant::now();
        let child = piped("cmd", &["/c", "exit", "0"]).spawn();
        plain.push(started.elapsed());
        match child {
            Ok(child) => {
                let _ = finish(child, CHILD_LIMIT);
            }
            Err(_) => plain_failures += 1,
        }
    }
    r.say("b6.plain_failures", plain_failures);
    r.say("b6.plain_starts", plain.len());
    r.say("b6.plain_spawn_us", spread(&mut plain));
    r.say(
        "b6.plain_wall_s",
        format!("{:.1}", begun.elapsed().as_secs_f64()),
    );
}

/// B7: two threads starting by route (B) at once, while the harness makes
/// threads and grows its pool.
fn routeb_concurrent(r: &mut Report, inputs: RouteBInputs) {
    const EACH: usize = 15;
    let stop = Arc::new(AtomicBool::new(false));
    let starters: Vec<_> = (0..2)
        .map(|which| {
            std::thread::spawn(move || {
                let mut said = Vec::new();
                for round in 0..EACH {
                    let mut command = piped("cmd", &["/c", "echo", "hi"]);
                    let (child, route) = route_b(inputs, "dup", &mut command, false);
                    let child_default = match child.as_ref() {
                        Ok(child) => {
                            let mut token: F::HANDLE = ptr::null_mut();
                            if unsafe {
                                T::OpenProcessToken(
                                    child.as_raw_handle(),
                                    S::TOKEN_QUERY,
                                    &raw mut token,
                                )
                            } == 0
                            {
                                format!("unreadable {}", error())
                            } else {
                                let text = default_list_text(token);
                                unsafe { F::CloseHandle(token) };
                                text
                            }
                        }
                        Err(error) => error.clone(),
                    };
                    let output = match child {
                        Ok(child) => finish(child, CHILD_LIMIT),
                        Err(error) => error,
                    };
                    said.push((which, round, child_default, output, route.notes));
                }
                said
            })
        })
        .collect();
    // Meanwhile: threads made by this thread, and pool workers.
    let mut made = Vec::new();
    let mut verdicts = Vec::new();
    for _ in 0..10 {
        let stop = Arc::clone(&stop);
        let (told, id) = std::sync::mpsc::channel();
        made.push(std::thread::spawn(move || {
            told.send(unsafe { T::GetCurrentThreadId() }).unwrap();
            while !stop.load(Ordering::Relaxed) {
                std::thread::park_timeout(Duration::from_millis(20));
            }
        }));
        verdicts.push(set_context_verdict(id.recv().unwrap()));
    }
    let pool: &'static (std::sync::Mutex<Vec<u32>>, std::sync::atomic::AtomicUsize) =
        Box::leak(Box::new((
            std::sync::Mutex::new(Vec::new()),
            std::sync::atomic::AtomicUsize::new(0),
        )));
    unsafe extern "system" fn pooled(_instance: T::PTP_CALLBACK_INSTANCE, context: *mut c_void) {
        let pool = unsafe {
            &*context.cast::<(std::sync::Mutex<Vec<u32>>, std::sync::atomic::AtomicUsize)>()
        };
        pool.0
            .lock()
            .unwrap()
            .push(unsafe { T::GetCurrentThreadId() });
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(150) {
            std::hint::spin_loop();
        }
        pool.1.fetch_add(1, Ordering::SeqCst);
    }
    let mut submitted = 0;
    for _ in 0..8 {
        if unsafe {
            T::TrySubmitThreadpoolCallback(
                Some(pooled),
                ptr::from_ref(pool).cast_mut().cast(),
                ptr::null(),
            )
        } != 0
        {
            submitted += 1;
        }
    }
    let waited = Instant::now();
    while pool.1.load(Ordering::SeqCst) < submitted && waited.elapsed() < Duration::from_secs(5) {
        std::thread::park_timeout(Duration::from_millis(10));
    }
    let mut pool_ids = pool.0.lock().unwrap().clone();
    pool_ids.sort_unstable();
    pool_ids.dedup();
    let pool_verdicts: Vec<String> = pool_ids
        .iter()
        .map(|id| format!("{id}:{}", set_context_verdict(*id)))
        .collect();
    let mut results = Vec::new();
    for starter in starters {
        results.extend(starter.join().unwrap());
    }
    stop.store(true, Ordering::Relaxed);
    for thread in made {
        let _ = thread.join();
    }
    let original = list_text(inputs.original);
    let defaults_original = results.iter().filter(|entry| entry.2 == original).count();
    let outputs_hi = results
        .iter()
        .filter(|entry| entry.3.contains("stdout=\"hi\""))
        .count();
    let failed = results.iter().filter(|entry| !entry.4.is_empty()).count();
    r.say(
        "b7.starts",
        format!(
            "total={} child_default_original={defaults_original} output_hi={outputs_hi} with_failed_step={failed}",
            results.len()
        ),
    );
    for entry in results.iter().filter(|entry| {
        entry.2 != original || !entry.3.contains("stdout=\"hi\"") || !entry.4.is_empty()
    }) {
        r.say(
            "b7.odd",
            format!(
                "thread={} round={} default={} output={} notes={:?}",
                entry.0, entry.1, entry.2, entry.3, entry.4
            ),
        );
    }
    let threads_open = verdicts.iter().filter(|verdict| *verdict == "open").count();
    r.say(
        "b7.threads_made_meanwhile",
        format!(
            "made={} open={threads_open} [{}]",
            verdicts.len(),
            verdicts.join(" ")
        ),
    );
    r.say(
        "b7.pool",
        format!(
            "submitted={submitted} threads={} open={} [{}]",
            pool_ids.len(),
            pool_verdicts
                .iter()
                .filter(|verdict| verdict.ends_with(":open"))
                .count(),
            pool_verdicts.join(" ")
        ),
    );
}

const ROUTEB: &[(&str, &str)] = &[(HARNESS, "routeb")];
const ROUTEB_COST: &[(&str, &str)] = &[(HARNESS, "routeb_cost")];
const ROUTEB_CONCURRENT: &[(&str, &str)] = &[(HARNESS, "routeb_concurrent")];

#[test]
fn sys_dacl_probe_medium_routeb() {
    probe("medium", ROUTEB);
}

#[test]
fn sys_dacl_probe_medium_routeb_cost() {
    probe("medium", ROUTEB_COST);
}

#[test]
fn sys_dacl_probe_medium_routeb_concurrent() {
    probe("medium", ROUTEB_CONCURRENT);
}

#[test]
fn sys_dacl_probe_elevated_routeb() {
    probe("elevated", ROUTEB);
}

#[test]
fn sys_dacl_probe_elevated_routeb_cost() {
    probe("elevated", ROUTEB_COST);
}

#[test]
fn sys_dacl_probe_elevated_routeb_concurrent() {
    probe("elevated", ROUTEB_CONCURRENT);
}
