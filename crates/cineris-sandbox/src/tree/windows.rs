//! The Windows half of [`super`]: Job Objects and console events.
//!
//! The standard library can start a process in a group of its own, start it
//! suspended, and kill one process. It cannot make a Job Object, put a
//! process in one, send a console event, or cancel a read another thread is
//! blocked in. Those go through the Windows API here, and every block says
//! why it is sound. A process is started, and let run once it is in its
//! job, by `cineris_base::start`, the harness's one start: a command's own
//! process and first thread keep the harness's closed default list, so its
//! first thread cannot be opened by its id, and the start's own handle
//! lets it run (`Suspended::resume`).
//!
//! **A command has a console of its own, never the harness's**
//! (`CREATE_NO_WINDOW`; the signed approvals' part "commands without the
//! harness's console"). A process on the harness's console could read what
//! the person types there (a password among it), type into a question the
//! harness asks, or draw a prompt of its own. A console program the command
//! is gets a console that has no window, which its own children share; its
//! standard streams are still the pipes the caller gave it. Two things
//! follow from it:
//!
//! - **The console host is one of the tree's processes.** The command
//!   starts it (`conhost.exe`) as it starts, so the job holds it and the
//!   tree's kill takes it; the job's limit on processes does not count it.
//!   It ends by itself once the last process on its console has, about a
//!   millisecond after the command: it is never counted as something the
//!   command left running ([`Inner::others_running`]).
//! - **The interrupt is sent from inside the command's console.** Windows
//!   sends a console event only to processes on the sender's console. One
//!   sent from the harness's reaches nothing of the command's, and still
//!   reports success: the harness's console takes the command's id, which
//!   is no group there, for one, and keeps an entry for it after the
//!   command has gone (microsoft/terminal issue 335). So
//!   [`Inner::interrupt`] starts the harness's own program, the [`Guard`]'s,
//!   with no console of its own; it attaches to the command's console,
//!   sends the event there ([`send_ctrl_break`]), and ends. A tree started
//!   without a guard has no interrupt: it is passed over, and the kill
//!   follows.
//!
//! How it is kept small:
//!
//! - **Handles are owned by standard-library types** from the moment they
//!   exist, so each is closed once, on every path, and none is used after
//!   it is closed.
//! - **The process is started by the standard library**, through
//!   `cineris_base::start`. Its command line,
//!   its environment and its standard streams are built by code that is
//!   not here.
//! - **Every structure handed to Windows is plain data** of a fixed size,
//!   made by zeroing it and setting the fields that are used.

#![allow(
    unsafe_code,
    reason = "decision 0030: Job Objects and console events are only reachable through \
              the Windows API; cineris-sandbox is where such calls live"
)]

use std::ffi::OsString;
use std::io::{self, PipeReader, Read};
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, GetFinalPathNameByHandleW, QueryDosDeviceW, VOLUME_NAME_NT,
};
use windows_sys::Win32::System::Console::{
    AttachConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent, GetConsoleProcessList,
};
use windows_sys::Win32::System::IO::CancelIoEx;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, DETACHED_PROCESS, GetExitCodeProcess, INFINITE,
    OpenProcess, PROCESS_NAME_NATIVE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
};

use cineris_base::CancelToken;
use cineris_base::start::Flags;

use super::guard::{CTRL_BREAK, Guard};
use super::{Exit, Limits, ReadOutcome, ended, others_among, unopened_is_gone};

/// The exit code of a process the harness killed.
const KILLED: u32 = 1;

/// How long [`Inner::end`] waits for the command to be gone after its job
/// was terminated. Termination is asynchronous and takes milliseconds; the
/// bound is there so that a failure cannot hang the harness.
const END_WAIT_MS: u32 = 5000;

/// How long [`Inner::interrupt`] waits for the helper that sends the
/// console event. It starts, attaches, sends and ends in a few
/// milliseconds; the bound is there so that a failure cannot hang the
/// harness.
const HELPER_WAIT_MS: u32 = 5000;

/// One tree: the command, the job it and its descendants are in, and how
/// far along it is.
#[derive(Debug)]
pub(super) struct Inner {
    pid: u32,
    /// The command itself. Holding the handle keeps its process id from
    /// being given to another process.
    process: OwnedHandle,
    /// The job. It is set to kill its processes when its last handle
    /// closes, and this is the only handle: it is not inheritable, so no
    /// process of the tree has one.
    job: OwnedHandle,
    /// The guard, whose program and hidden subcommand send the console
    /// event from inside the command's console. `None` for a tree started
    /// without one, which then has no interrupt.
    helper: Option<Guard>,
    /// Whether the tree has ended.
    state: Mutex<bool>,
    /// How the command ended, once known. The lock is held by the thread
    /// that is waiting for it.
    exit: Mutex<Option<Exit>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Inner {
    pub(super) fn spawn(
        mut command: Command,
        guard: Option<&Guard>,
        limits: Limits,
    ) -> io::Result<Self> {
        let job = create_job(limits)?;
        // Suspended, so that it cannot start a process of its own before
        // it is in the job: a process started earlier would be outside it.
        // With a console of its own, which has no window, and not the
        // harness's (the module's documentation).
        let suspended = cineris_base::start::spawn_suspended(
            &mut command,
            Flags::windows(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW),
        )?;
        // The command holds the caller's ends of its pipes. Let go of them
        // now, so that the pipes close when the tree's last writer does.
        drop(command);
        // A failure ends the child, which never runs (`Suspended`).
        assign(&job, suspended.child().as_raw_handle())?;
        let child = suspended.resume()?;
        let pid = child.id();
        Ok(Self {
            pid,
            process: OwnedHandle::from(child),
            job,
            helper: guard.cloned(),
            state: Mutex::new(false),
            exit: Mutex::new(None),
        })
    }

    pub(super) fn limits(&self) -> io::Result<Limits> {
        // SAFETY: the structure is plain data, for which all zeroes is a
        // valid value.
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
            .map_err(|_| io::Error::other("the limits structure is too large"))?;
        // SAFETY: `self.job` is open, the class matches the structure, and
        // the pointer and the size describe `info`, which is writable for
        // the length of the call. The last argument may be null.
        let asked = unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw mut info).cast(),
                size,
                ptr::null_mut(),
            )
        };
        if asked == 0 {
            return Err(io::Error::last_os_error());
        }
        let flags = info.BasicLimitInformation.LimitFlags;
        Ok(Limits {
            processes: (flags & JOB_OBJECT_LIMIT_ACTIVE_PROCESS != 0)
                .then_some(info.BasicLimitInformation.ActiveProcessLimit),
            memory: (flags & JOB_OBJECT_LIMIT_JOB_MEMORY != 0)
                .then(|| u64::try_from(info.JobMemoryLimit).unwrap_or(u64::MAX)),
        })
    }

    pub(super) fn id(&self) -> u32 {
        self.pid
    }

    pub(super) fn interrupt(&self) -> io::Result<()> {
        let ended_now = lock(&self.state);
        if *ended_now {
            return Err(ended());
        }
        // The event is addressed to a process group by its leader's id. It
        // is only sent while the leader is alive, so that the id names the
        // group that was started here and nothing else.
        if self.has_exited() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the command has exited",
            ));
        }
        // Never from the harness's own console, which the command is not
        // on (the module's documentation): from inside the command's, by
        // the helper. The handle held on the command keeps its id from
        // being given to another process while the helper runs.
        let Some((program, args)) = self.helper.as_ref().map(Guard::program) else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the command's console event is sent by the harness's own program, \
                 and this tree was started without it",
            ));
        };
        let mut helper = Command::new(program);
        helper
            .args(args)
            .arg(CTRL_BREAK)
            .arg(self.pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cineris_base::hook::started(helper.get_program());
        let described = cineris_base::hook::describe(&helper);
        // No console at all, so that it can attach to the command's; and a
        // group of its own, which the event is not addressed to.
        let mut child = cineris_base::start::spawn(
            &mut helper,
            Flags::windows(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP),
        )?;
        cineris_base::hook::spawned(child.id(), described);
        // SAFETY: the handle is the helper's, owned by `child` for the
        // length of the call.
        if unsafe { WaitForSingleObject(child.as_raw_handle(), HELPER_WAIT_MS) } != WAIT_OBJECT_0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the helper that sends the command's console event did not end",
            ));
        }
        match child.wait()?.code() {
            Some(0) => Ok(()),
            Some(code) => Err(io::Error::other(format!(
                "the helper that sends the command's console event ended with {code}: {}",
                io::Error::from_raw_os_error(code)
            ))),
            None => Err(io::Error::other(
                "the helper that sends the command's console event did not say how it ended",
            )),
        }
    }

    pub(super) fn terminate(&self) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Windows has no stage between the console event and the kill",
        ))
    }

    pub(super) fn kill(&self) -> io::Result<()> {
        let ended_now = lock(&self.state);
        if *ended_now {
            return Err(ended());
        }
        self.terminate_job()
    }

    fn terminate_job(&self) -> io::Result<()> {
        // SAFETY: `self.job` is an open job handle with full access, owned
        // by `self` for the length of the call.
        if unsafe { TerminateJobObject(self.job.as_raw_handle(), KILLED) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn has_exited(&self) -> bool {
        // SAFETY: `self.process` is an open process handle owned by `self`.
        // A wait of zero milliseconds only reads its state.
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }

    pub(super) fn others_running(&self) -> io::Result<usize> {
        let ended_now = lock(&self.state);
        if *ended_now {
            return Err(ended());
        }
        // The members are asked for by id, and not counted
        // (`ActiveProcesses`): a job goes on counting a process for a
        // moment after the process has exited. A count taken in that
        // moment said that a command which had just exited, and left
        // nothing, had left one process running: itself. So the command is
        // left out by its id, and so is any member that has exited.
        // Nor is the console host of the command's console: the command
        // started it, so the job holds it, and it ends by itself a moment
        // after the last process on that console. A process the command
        // left on the console keeps it, and is counted itself.
        let members = self.members()?;
        Ok(others_among(&members, self.pid, |member| {
            is_console_host(member) || has_exited_by_id(member)
        }))
    }

    /// [`Self::others_running`], with what each member said, for a test's
    /// diagnosis: the count, then for each member its id and, as the check
    /// asks them, whether it opened to be waited on (and was signalled),
    /// and whether it opened for the limited questions and what each form
    /// of its program's name was.
    #[cfg(feature = "test-hooks")]
    pub(super) fn members_seen(&self) -> io::Result<(usize, String)> {
        let members = self.members()?;
        let mut said = Vec::new();
        for &member in &members {
            let wait = {
                // SAFETY: three integers.
                let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, member) };
                if process.is_null() {
                    format!(
                        "wait=error({:?})",
                        io::Error::last_os_error().raw_os_error()
                    )
                } else {
                    // SAFETY: just opened, owned here.
                    let process = unsafe { OwnedHandle::from_raw_handle(process) };
                    // SAFETY: an open handle with the right to wait.
                    let signalled =
                        unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_OBJECT_0 };
                    format!("wait=opened signalled={signalled}")
                }
            };
            let host = {
                // SAFETY: three integers.
                let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, member) };
                if process.is_null() {
                    format!("ask=error({:?})", io::Error::last_os_error().raw_os_error())
                } else {
                    // SAFETY: just opened, owned here.
                    let process = unsafe { OwnedHandle::from_raw_handle(process) };
                    let name = |form| {
                        program_of(&process, form).map_or_else(
                            || format!("error({:?})", io::Error::last_os_error().raw_os_error()),
                            |name| name.to_string_lossy().into_owned(),
                        )
                    };
                    format!(
                        "ask=opened native={} win32={}",
                        name(PROCESS_NAME_NATIVE),
                        name(PROCESS_NAME_WIN32)
                    )
                }
            };
            let counted =
                member != self.pid && !(is_console_host(member) || has_exited_by_id(member));
            said.push(format!("[{member} {wait} {host} counted={counted}]"));
        }
        let count = others_among(&members, self.pid, |member| {
            is_console_host(member) || has_exited_by_id(member)
        });
        let host = console_host().map_or_else(
            || "none".to_owned(),
            |host| {
                format!(
                    "{} {:?} dos_device={:?}",
                    host.win32.display(),
                    host.native,
                    dos_device("C")
                )
            },
        );
        Ok((count, format!("host={host} {}", said.join(" "))))
    }

    /// The process ids of the job's members: the command and everything it
    /// started that the job still lists. A process that has just exited
    /// may still be among them.
    fn members(&self) -> io::Result<Vec<u32>> {
        // The list is a header of two counts and then one id for each
        // member. The buffer is made of `u64`s so that it is aligned for
        // the header and for the ids, and is made larger until every
        // member fits.
        let header = size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() - size_of::<usize>();
        let mut room = 32usize;
        loop {
            let bytes = header + room * size_of::<usize>();
            let mut buffer = vec![0u64; bytes.div_ceil(size_of::<u64>())];
            let size = u32::try_from(buffer.len() * size_of::<u64>())
                .map_err(|_| io::Error::other("the list of a job's members is too large"))?;
            // SAFETY: `self.job` is open, the class matches the structure
            // the buffer is read as, and the pointer and the size describe
            // `buffer`, which is writable and aligned for the structure
            // for the length of the call. The last argument may be null.
            let asked = unsafe {
                QueryInformationJobObject(
                    self.job.as_raw_handle(),
                    JobObjectBasicProcessIdList,
                    buffer.as_mut_ptr().cast(),
                    size,
                    ptr::null_mut(),
                )
            };
            let list: *const JOBOBJECT_BASIC_PROCESS_ID_LIST = buffer.as_ptr().cast();
            // SAFETY: the buffer is at least as large as the structure,
            // aligned for it, and initialised (zeroes, or what the call
            // wrote); the two counts are plain integers.
            let (assigned, listed) = unsafe {
                (
                    (*list).NumberOfAssignedProcesses as usize,
                    (*list).NumberOfProcessIdsInList as usize,
                )
            };
            if asked == 0 {
                let error = io::Error::last_os_error();
                // "More data": the job has more members than there was
                // room for, and says how many.
                if error.raw_os_error() == Some(ERROR_MORE_DATA.cast_signed()) && assigned > room {
                    room = assigned + 16;
                    continue;
                }
                return Err(error);
            }
            let listed = listed.min(room);
            // SAFETY: the ids begin at the structure's last field and the
            // buffer has room for `room` of them, of which the call wrote
            // `listed`; they are plain integers, and the buffer outlives
            // the slice.
            let ids = unsafe {
                std::slice::from_raw_parts(
                    (&raw const (*list).ProcessIdList).cast::<usize>(),
                    listed,
                )
            };
            return Ok(ids
                .iter()
                .filter_map(|id| u32::try_from(*id).ok())
                .collect());
        }
    }

    pub(super) fn wait(&self) -> io::Result<Exit> {
        let mut exit = lock(&self.exit);
        if let Some(exit) = *exit {
            return Ok(exit);
        }
        let found = self.wait_for(INFINITE)?;
        *exit = Some(found);
        Ok(found)
    }

    fn wait_for(&self, milliseconds: u32) -> io::Result<Exit> {
        let process = self.process.as_raw_handle();
        // SAFETY: `process` is an open process handle owned by `self` for
        // the length of the call.
        match unsafe { WaitForSingleObject(process, milliseconds) } {
            WAIT_OBJECT_0 => {}
            windows_sys::Win32::Foundation::WAIT_TIMEOUT => {
                return Err(io::ErrorKind::TimedOut.into());
            }
            _ => return Err(io::Error::last_os_error()),
        }
        let mut code: u32 = 0;
        // SAFETY: `process` is as above, and `code` is a valid place for
        // the one `u32` the call writes.
        if unsafe { GetExitCodeProcess(process, &raw mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // Windows gives the code as 32 unsigned bits. A crash's code has
        // the top bit set, and is shown as the negative number it is.
        Ok(Exit::Code(i32::from_ne_bytes(code.to_ne_bytes())))
    }

    pub(super) fn escaped(&self) -> bool {
        // A Job Object is killed as one, and a process cannot leave it, so
        // nothing of the tree outruns the kill.
        false
    }

    pub(super) fn end(&self, _cancel: &CancelToken) {
        // The whole Job Object is killed at once, so there is no sweep for an
        // interrupt to cut short; the token is taken for a common signature.
        {
            let ended_now = lock(&self.state);
            if *ended_now {
                return;
            }
            let _ = self.terminate_job();
        }
        // A thread in `wait` returns now, and gives up the lock.
        let mut exit = lock(&self.exit);
        if exit.is_none() {
            *exit = Some(
                self.wait_for(END_WAIT_MS)
                    .unwrap_or(Exit::Code(i32::from_ne_bytes(KILLED.to_ne_bytes()))),
            );
        }
        *lock(&self.state) = true;
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.end(&CancelToken::new());
        // The job's handle closes after this, which would kill the tree if
        // anything of it were left.
    }
}

/// Whether the process with this id has exited, or is gone altogether.
fn has_exited_by_id(pid: u32) -> bool {
    // SAFETY: the call takes three integers: the one right that is needed,
    // no inheritance, and a process id.
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        // Windows says "invalid parameter" for an id that no process has.
        // Any other refusal is of a process that is there and may not be
        // asked (one that runs as another user, or closed itself off): it
        // is counted as running, so that what a command left is never
        // missed because it could not be opened.
        return unopened_is_gone(io::Error::last_os_error().raw_os_error());
    }
    // SAFETY: `process` is a handle that was just opened and that nothing
    // else owns.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    // SAFETY: `process` is an open process handle with the right to wait.
    // A wait of zero milliseconds only reads its state.
    unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
}

/// Whether the process with this id runs the system's console host
/// (`conhost.exe` in the system's folder, which only an administrator can
/// write). One that cannot be asked is not.
///
/// Windows names a process's program in two forms: its own
/// (`\Device\HarddiskVolume3\Windows\System32\conhost.exe`), which it still
/// gives while the process is ending, and the usual one
/// (`C:\Windows\System32\conhost.exe`), which it may no longer give then.
/// Either will do: the console host is asked about at the moment the
/// command has exited, which is when it is ending too.
fn is_console_host(pid: u32) -> bool {
    let Some(host) = console_host() else {
        return false;
    };
    // SAFETY: the call takes three integers: the one right that is needed,
    // no inheritance, and a process id.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return false;
    }
    // SAFETY: `process` is a handle that was just opened and that nothing
    // else owns.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let native = host.native.as_deref().is_some_and(|native| {
        program_of(&process, PROCESS_NAME_NATIVE)
            .is_some_and(|program| program.to_string_lossy().to_lowercase() == native)
    });
    native
        || program_of(&process, PROCESS_NAME_WIN32)
            .is_some_and(|program| cineris_base::same_location(Path::new(&program), &host.win32))
}

/// The path of the program the process `process` names runs, in the form
/// `form` asks for, if Windows gives it.
fn program_of(process: &OwnedHandle, form: u32) -> Option<OsString> {
    let mut path = [0_u16; 1024];
    let mut length = u32::try_from(path.len()).ok()?;
    // SAFETY: `process` is open with the limited right to ask, which the
    // call needs; the buffer holds `length` characters, and the call writes
    // at most that many and says how many it wrote.
    let asked = unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle(),
            form,
            path.as_mut_ptr(),
            &raw mut length,
        )
    };
    (asked != 0).then(|| OsString::from_wide(path.get(..length as usize).unwrap_or_default()))
}

/// The system's console host, in the two forms a process's program is
/// named by.
pub(super) struct ConsoleHost {
    /// `C:\Windows\System32\conhost.exe`, or wherever the system is.
    win32: PathBuf,
    /// The same in Windows' own form, in lower case: the system's volume
    /// by its device's name (`\Device\HarddiskVolume3`), then the rest.
    /// `None` when neither way of asking gave it.
    native: Option<String>,
}

impl ConsoleHost {
    /// Its two forms: the usual one, and Windows' own, as the member check
    /// compares them.
    #[cfg(feature = "test-hooks")]
    pub(super) fn forms() -> Option<(PathBuf, Option<String>)> {
        console_host().map(|host| (host.win32.clone(), host.native.clone()))
    }
}

/// The program `win32` names in Windows' own form, in lower case, from a
/// handle to the file itself: its volume's device, then the rest. Asked of
/// the file, the volume stays part of what is compared, so a program of the
/// same name on another volume is never taken for it. A harness whose
/// default list is closed asks the volume's device by its letter in vain
/// (`QueryDosDeviceW`, refused there), so this is asked first.
fn native_of_file(win32: &Path) -> Option<String> {
    use std::os::windows::fs::OpenOptionsExt as _;
    // Its attributes alone, sharing everything: it is the system's own
    // program, in use.
    #[allow(
        clippy::disallowed_methods,
        reason = "one handle to a file's attributes, once for the process's life"
    )]
    let file = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(win32)
        .ok()?;
    let mut path = [0_u16; 1024];
    let room = u32::try_from(path.len()).ok()?;
    // SAFETY: `file` is an open handle; the buffer holds `room`
    // characters, and the call writes at most that many, or none and says
    // how many it needs.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            path.as_mut_ptr(),
            room,
            FILE_NAME_NORMALIZED | VOLUME_NAME_NT,
        )
    };
    let written = path
        .get(..length as usize)
        .filter(|_| length != 0 && length < room)?;
    Some(String::from_utf16_lossy(written).to_lowercase())
}

/// The device of the volume whose letter is `letter` (`C`), from the
/// system's names of devices: the first, or the error Windows gave.
fn dos_device(letter: &str) -> Result<String, Option<i32>> {
    let drive: Vec<u16> = format!("{letter}:").encode_utf16().chain([0]).collect();
    let mut device = [0_u16; 512];
    let room = u32::try_from(device.len()).map_err(|_| None)?;
    // SAFETY: `drive` ends with a NUL; the buffer holds `room` characters,
    // and the call writes at most that many: the device's names, each ended
    // by a NUL.
    let written = unsafe { QueryDosDeviceW(drive.as_ptr(), device.as_mut_ptr(), room) };
    if written == 0 {
        return Err(io::Error::last_os_error().raw_os_error());
    }
    device
        .get(..written as usize)
        .and_then(|names| names.split(|unit| *unit == 0).next())
        .filter(|name| !name.is_empty())
        .map(String::from_utf16_lossy)
        .ok_or(None)
}

/// The system's console host: `conhost.exe` in the system's folder.
fn console_host() -> Option<&'static ConsoleHost> {
    static HOST: OnceLock<Option<ConsoleHost>> = OnceLock::new();
    HOST.get_or_init(|| {
        let mut folder = [0_u16; 512];
        let room = u32::try_from(folder.len()).ok()?;
        // SAFETY: the buffer holds `room` characters, and the call writes
        // at most that many, or none and says how many it needs.
        let length = unsafe { GetSystemDirectoryW(folder.as_mut_ptr(), room) };
        let written = folder
            .get(..length as usize)
            .filter(|_| length != 0 && length < room)?;
        let win32 = PathBuf::from(OsString::from_wide(written)).join("conhost.exe");
        let text = win32.to_string_lossy().into_owned();
        let native = native_of_file(&win32).or_else(|| {
            let (letter, rest) = text.split_once(':')?;
            let device = dos_device(letter).ok()?;
            Some(format!("{device}{rest}").to_lowercase())
        });
        Some(ConsoleHost { win32, native })
    })
    .as_ref()
}

/// The ids of the processes attached to this process's console, this one
/// among them.
pub(super) fn console_processes() -> io::Result<Vec<u32>> {
    let mut room = 16_usize;
    loop {
        let mut ids = vec![0_u32; room];
        let length = u32::try_from(ids.len())
            .map_err(|_| io::Error::other("a console has too many processes to list"))?;
        // SAFETY: the buffer holds `length` ids, and the call writes at
        // most that many; it returns how many there are.
        let count = unsafe { GetConsoleProcessList(ids.as_mut_ptr(), length) } as usize;
        if count == 0 {
            return Err(io::Error::last_os_error());
        }
        if count <= room {
            ids.truncate(count);
            return Ok(ids);
        }
        room = count + 4;
    }
}

/// Sends a Ctrl-Break event to the process group `pid` leads, from inside
/// the console `pid` is on: the body of the guard's program when it is
/// asked to ([`super::run_guard`]), in a process started with no console.
pub(super) fn send_ctrl_break(pid: u32) -> io::Result<()> {
    // SAFETY: the call takes no arguments. A process with no console is
    // left as it was.
    unsafe { FreeConsole() };
    // SAFETY: the call takes one integer, a process id.
    if unsafe { AttachConsole(pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call takes two integers. The group is the one `pid`
    // leads, on the console this process has just attached to; this
    // process is in a group of its own, which the event is not sent to.
    let sent = if unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    };
    // SAFETY: the call takes no arguments.
    unsafe { FreeConsole() };
    sent
}

/// How much physical memory the machine has.
pub(super) fn installed_memory() -> Option<u64> {
    // SAFETY: the structure is plain data, for which all zeroes is a valid
    // value; its length field is set as the call requires.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = u32::try_from(size_of::<MEMORYSTATUSEX>()).ok()?;
    // SAFETY: `status` is a valid, writable structure of the length its
    // first field gives, for the length of the call.
    if unsafe { GlobalMemoryStatusEx(&raw mut status) } == 0 {
        return None;
    }
    Some(status.ullTotalPhys)
}

/// A job that kills its processes when its last handle is closed, and
/// holds them to `limits`.
fn create_job(limits: Limits) -> io::Result<OwnedHandle> {
    // SAFETY: both arguments may be null: default security, which makes
    // the handle not inheritable, and no name.
    let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `handle` is a job handle that was just created and that
    // nothing else owns.
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    // SAFETY: the structure is plain data (integers and sizes), for which
    // all zeroes is a valid value meaning "no limit".
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if let Some(processes) = limits.processes {
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit = processes;
    }
    if let Some(memory) = limits.memory {
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
        info.JobMemoryLimit = usize::try_from(memory).unwrap_or(usize::MAX);
    }
    let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
        .map_err(|_| io::Error::other("the limits structure is too large"))?;
    // SAFETY: `job` is open, the class matches the structure, and the
    // pointer and the size describe `info`, which lives for the length
    // of the call. The call reads the structure and keeps no pointer.
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size,
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

/// Puts a process in a job. Everything it starts from then on is in the
/// job too, and cannot leave it.
fn assign(job: &OwnedHandle, process: HANDLE) -> io::Result<()> {
    // SAFETY: `job` is an open job handle. `process` is the handle of a
    // child the caller owns, with the full access a creator gets.
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The reading end of a command's output.
#[derive(Debug)]
pub(super) struct OutputPipe {
    pipe: Arc<PipeReader>,
    stopped: Arc<AtomicBool>,
}

/// What stops a read: a flag, and the pipe itself, kept open so that the
/// handle it cancels on is the pipe's and no other.
#[derive(Debug, Clone)]
pub(super) struct StopHandle {
    pipe: Arc<PipeReader>,
    stopped: Arc<AtomicBool>,
}

impl OutputPipe {
    pub(super) fn new(pipe: PipeReader) -> io::Result<(Self, StopHandle)> {
        let pipe = Arc::new(pipe);
        let stopped = Arc::new(AtomicBool::new(false));
        Ok((
            Self {
                pipe: Arc::clone(&pipe),
                stopped: Arc::clone(&stopped),
            },
            StopHandle { pipe, stopped },
        ))
    }

    pub(super) fn read(&mut self, buffer: &mut [u8]) -> io::Result<ReadOutcome> {
        if self.stopped.load(Ordering::SeqCst) {
            return Ok(ReadOutcome::Stopped);
        }
        match (&*self.pipe).read(buffer) {
            Ok(0) => Ok(ReadOutcome::Closed),
            Ok(bytes) => Ok(ReadOutcome::Bytes(bytes)),
            Err(_) if self.stopped.load(Ordering::SeqCst) => Ok(ReadOutcome::Stopped),
            // Windows reports the last writer's going as a broken pipe.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(ReadOutcome::Closed),
            Err(error) => Err(error),
        }
    }
}

impl StopHandle {
    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        // SAFETY: the handle is the pipe's, open for as long as `self`
        // holds the pipe. A null second argument cancels every read
        // pending on it, from any thread; with none pending the call fails
        // and changes nothing.
        unsafe {
            CancelIoEx(self.pipe.as_raw_handle(), ptr::null());
        }
    }
}

/// A bare child's start ([`crate::bare`]), kept apart from
/// [`Inner::spawn`] so that the two change apart.
impl Inner {
    /// As [`Inner::spawn`], with a console of its own that has no window
    /// (`CREATE_NO_WINDOW`), never the harness's: a process on the
    /// harness's console could read what the person types there. Its job
    /// also holds it to its own windows and atoms ([`BARE_UI`]).
    ///
    /// The handles it inherits are its three standard streams alone, by
    /// how they are made, not by a list given at the start: the standard
    /// library cannot pass `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` on stable
    /// Rust (`CommandExt::raw_attribute` is unstable). It makes every
    /// handle it opens not inheritable, and makes the three streams
    /// inheritable only for the start, under its own lock; nothing in the
    /// harness's code makes a handle inheritable (no `bInheritHandle` and no
    /// `HANDLE_FLAG_INHERIT` in the workspace). A library of the harness's
    /// that made one would have it inherited.
    pub(super) fn spawn_bare(
        mut command: Command,
        _guard: Option<&Guard>,
        limits: Limits,
    ) -> io::Result<Self> {
        let job = create_job(limits)?;
        limit_ui(&job, BARE_UI)?;
        // Suspended, so that it cannot start a process of its own before
        // it is in the job, as in `spawn`.
        let suspended = cineris_base::start::spawn_suspended(
            &mut command,
            Flags::windows(
                CREATE_NEW_PROCESS_GROUP | windows_sys::Win32::System::Threading::CREATE_NO_WINDOW,
            ),
        )?;
        drop(command);
        assign(&job, suspended.child().as_raw_handle())?;
        let child = suspended.resume()?;
        let pid = child.id();
        Ok(Self {
            pid,
            process: OwnedHandle::from(child),
            job,
            // A bare child is ended, never interrupted: no program of the
            // harness's attaches to the console of code nobody approved.
            helper: None,
            state: Mutex::new(false),
            exit: Mutex::new(None),
        })
    }
}

/// The UI limits of a bare child's job: no handle to a window or other
/// user object of a process outside the job, no clipboard either way, no
/// change to the system's parameters or the display's settings, an atom
/// table of its own, no other desktop, and no logging off or shutting
/// down. The screen it can still draw on and read is the person's
/// desktop's: a desktop of its own is not made.
const BARE_UI: u32 = windows_sys::Win32::System::JobObjects::JOB_OBJECT_UILIMIT_HANDLES
    | windows_sys::Win32::System::JobObjects::JOB_OBJECT_UILIMIT_READCLIPBOARD
    | windows_sys::Win32::System::JobObjects::JOB_OBJECT_UILIMIT_WRITECLIPBOARD
    | windows_sys::Win32::System::JobObjects::JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
    | windows_sys::Win32::System::JobObjects::JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
    | windows_sys::Win32::System::JobObjects::JOB_OBJECT_UILIMIT_GLOBALATOMS
    | windows_sys::Win32::System::JobObjects::JOB_OBJECT_UILIMIT_DESKTOP
    | windows_sys::Win32::System::JobObjects::JOB_OBJECT_UILIMIT_EXITWINDOWS;

/// Sets `limits`, the job's UI limits, before anything is in it.
fn limit_ui(job: &OwnedHandle, limits: u32) -> io::Result<()> {
    use windows_sys::Win32::System::JobObjects::{
        JOBOBJECT_BASIC_UI_RESTRICTIONS, JobObjectBasicUIRestrictions,
    };

    let info = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: limits,
    };
    let size = u32::try_from(size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>())
        .map_err(|_| io::Error::other("the UI limits' structure is too large"))?;
    // SAFETY: `job` is open, the class matches the structure, and the
    // pointer and the size describe `info`, which lives for the length of
    // the call. The call reads the structure and keeps no pointer.
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicUIRestrictions,
            (&raw const info).cast(),
            size,
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
