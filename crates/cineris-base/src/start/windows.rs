//! The Windows half of [`super`]: the harness's token kept, its default
//! list closed, and each start and pipe made under an impersonation of a
//! duplicate of it whose default list is the original.
//!
//! The fourth of the modules of this crate that may use `unsafe`: a
//! token's default list, an impersonation and a suspended process's resume
//! are only reachable through the Windows API.

#![allow(
    clippy::disallowed_types,
    reason = "the harness's one start: it takes the command its caller built, and starts it"
)]
#![allow(
    unsafe_code,
    reason = "a token's default list, an impersonation and a process's resume are only \
              reachable through the Windows API"
)]

use std::ffi::c_void;
use std::io::{self, PipeReader, PipeWriter};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::ptr;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{ERROR_NO_TOKEN, HANDLE};
use windows_sys::Win32::Security::{
    ACL, DuplicateTokenEx, GetTokenInformation, InitializeSecurityDescriptor, IsValidAcl,
    RevertToSelf, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SecurityImpersonation,
    SetSecurityDescriptorDacl, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_DEFAULT_DACL,
    TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_QUERY, TokenDefaultDacl, TokenImpersonation,
};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken,
    SetThreadToken,
};

use super::Flags;

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    /// Lets every thread of `process` run that was suspended: in ntdll
    /// since Windows XP, and what the standard library's start cannot do,
    /// as it keeps the first thread's handle to itself (its
    /// `main_thread_handle` is not stable) and the first thread of a start
    /// under the closed list cannot be opened by its id.
    fn NtResumeProcess(process: HANDLE) -> i32;
}

/// `winnt.h`'s `SECURITY_DESCRIPTOR_REVISION`.
const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

/// The harness's own token, opened once before its default list was
/// closed, and that list as it was.
struct Kept {
    token: OwnedHandle,
    /// The token's default list as it was: a `TOKEN_DEFAULT_DACL` at the
    /// buffer's start, whose list points into the same buffer.
    original: Vec<u64>,
    /// A descriptor whose list is the original, for each duplicate's own
    /// object; `None` when the token had no default list.
    descriptor: Option<Box<SECURITY_DESCRIPTOR>>,
}

// SAFETY: the descriptor points into `original`'s buffer, which is on the
// heap, never moves and is never written after `Kept` is made; the handle
// is a token's, which any thread may use.
unsafe impl Send for Kept {}
// SAFETY: as above: nothing of it is written after it is made.
unsafe impl Sync for Kept {}

/// The kept token, once [`close_default_list`] has run.
static KEPT: OnceLock<Kept> = OnceLock::new();

impl Kept {
    /// The original default list (null when there was none).
    fn list(&self) -> *mut ACL {
        // SAFETY: `original` holds a `TOKEN_DEFAULT_DACL` at its start,
        // as `GetTokenInformation` wrote it, aligned for it.
        unsafe { (*self.original.as_ptr().cast::<TOKEN_DEFAULT_DACL>()).DefaultDacl }
    }

    /// A duplicate of the token for this thread to impersonate, its
    /// default list and its own object's list the original.
    fn impersonation(&self) -> io::Result<OwnedHandle> {
        let attributes = self
            .descriptor
            .as_ref()
            .map(|descriptor| SECURITY_ATTRIBUTES {
                nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
                lpSecurityDescriptor: ptr::from_ref(&**descriptor).cast_mut().cast(),
                bInheritHandle: 0,
            });
        let mut made: HANDLE = ptr::null_mut();
        // SAFETY: `self.token` is open to duplicate; the attributes, when
        // given, point at a descriptor that lives as long as `self`;
        // `made` is a live handle's place.
        let duplicated = unsafe {
            DuplicateTokenEx(
                self.token.as_raw_handle(),
                TOKEN_IMPERSONATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
                attributes.as_ref().map_or(ptr::null(), ptr::from_ref),
                SecurityImpersonation,
                TokenImpersonation,
                &raw mut made,
            )
        };
        if duplicated == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: just made, and nothing else owns it.
        let made = unsafe { OwnedHandle::from_raw_handle(made) };
        set_default_list(made.as_raw_handle(), self.list())?;
        Ok(made)
    }

    /// Runs `make` with this thread impersonating a duplicate of the token
    /// with the original default list, then stops: what `make` gave, and
    /// whether this thread was given back its own token.
    fn as_original<T>(&self, make: impl FnOnce() -> T) -> io::Result<(T, io::Result<()>)> {
        let token = self.impersonation()?;
        let impersonating = Impersonating::begin(&token)?;
        let made = make();
        Ok((made, impersonating.end()))
    }

    /// Starts `command`, suspended, under [`Self::as_original`], and gives
    /// the child's own token the original default list.
    fn start(&self, command: &mut Command) -> io::Result<Suspended> {
        #[allow(
            clippy::disallowed_methods,
            reason = "the one start of the harness's, under the impersonation"
        )]
        let (spawned, reverted) = self.as_original(|| command.spawn())?;
        let suspended = Suspended {
            child: Some(spawned?),
        };
        // From here a failure ends the child (`Suspended`'s drop).
        reverted?;
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: the child's handle is the one the start gave, with every
        // right the closed list leaves its creator; `token` is a live
        // handle's place.
        let opened = unsafe {
            OpenProcessToken(
                suspended.child().as_raw_handle(),
                TOKEN_ADJUST_DEFAULT,
                &raw mut token,
            )
        };
        if opened == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: just opened, and nothing else owns it.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        set_default_list(token.as_raw_handle(), self.list())?;
        Ok(suspended)
    }
}

/// Sets `token`'s default list to `list` (none, when null).
fn set_default_list(token: HANDLE, list: *mut ACL) -> io::Result<()> {
    let value = TOKEN_DEFAULT_DACL { DefaultDacl: list };
    // SAFETY: `token` is open with the right to change its default list;
    // `value` lives through the call, which copies the list it names.
    let set = unsafe {
        SetTokenInformation(
            token,
            TokenDefaultDacl,
            (&raw const value).cast(),
            u32::try_from(size_of::<TOKEN_DEFAULT_DACL>()).unwrap_or(0),
        )
    };
    if set == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// This thread impersonating a token until [`Impersonating::end`], or
/// its drop, gives it back what it had: its own token, or the
/// impersonation it was in.
struct Impersonating {
    previous: Option<OwnedHandle>,
    ended: bool,
}

impl Impersonating {
    fn begin(token: &OwnedHandle) -> io::Result<Self> {
        let previous = current_impersonation()?;
        // SAFETY: a null thread is this thread; `token` is an
        // impersonation token open to impersonate, which lives through
        // the call (the system keeps its own reference).
        if unsafe { SetThreadToken(ptr::null(), token.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            previous,
            ended: false,
        })
    }

    fn end(mut self) -> io::Result<()> {
        self.ended = true;
        restore(self.previous.as_ref())
    }
}

impl Drop for Impersonating {
    fn drop(&mut self) {
        if !self.ended {
            let _ = restore(self.previous.as_ref());
        }
    }
}

/// The impersonation this thread is in, if any.
fn current_impersonation() -> io::Result<Option<OwnedHandle>> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo-handle is always this thread's; the access is
    // checked as the process (`TRUE`); `token` is a live handle's place.
    if unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_IMPERSONATE, 1, &raw mut token) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == i32::try_from(ERROR_NO_TOKEN).ok() {
            return Ok(None);
        }
        return Err(error);
    }
    // SAFETY: just opened, and nothing else owns it.
    Ok(Some(unsafe { OwnedHandle::from_raw_handle(token) }))
}

/// Gives this thread back `previous`, or its own token.
fn restore(previous: Option<&OwnedHandle>) -> io::Result<()> {
    let restored = match previous {
        // SAFETY: a null thread is this thread; the token is open to
        // impersonate.
        Some(token) => unsafe { SetThreadToken(ptr::null(), token.as_raw_handle()) },
        // SAFETY: takes nothing.
        None => unsafe { RevertToSelf() },
    };
    if restored == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Keeps a handle to this process's token and its default list as it is,
/// then sets the token's default list to `closed`: every object this
/// process makes afterwards without a list of its own takes it, the
/// threads the system makes in it among them. Called by
/// `cineris_sandbox::harden`, once; a second call sets the list again and
/// keeps what the first kept.
///
/// `closed` is an access list (`ACL`) as the system lays it out, in a
/// buffer of 32-bit words.
///
/// # Errors
///
/// When `closed` is not a whole access list, the token could not be
/// opened or read, or the system refused the list.
pub fn close_default_list(closed: &[u32]) -> io::Result<()> {
    let list: *const ACL = closed.as_ptr().cast();
    let bytes = closed.len().saturating_mul(4);
    // SAFETY: the buffer is at least an `ACL`'s header, checked first,
    // and aligned for it; `IsValidAcl` reads the list within the size its
    // header gives, which is checked against the buffer before.
    let valid = bytes >= size_of::<ACL>()
        && usize::from(unsafe { (*list).AclSize }) <= bytes
        && unsafe { IsValidAcl(list) } != 0;
    if !valid {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the closed default list is not a whole access list",
        ));
    }
    let kept = match KEPT.get() {
        Some(kept) => kept,
        None => {
            let made = keep()?;
            // Another thread may have kept it first: what it kept is used.
            let _ = KEPT.set(made);
            KEPT.get()
                .ok_or_else(|| io::Error::other("the kept token was not kept"))?
        }
    };
    set_default_list(kept.token.as_raw_handle(), list.cast_mut())
}

/// Opens this process's token, and reads its default list.
fn keep() -> io::Result<Kept> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo-handle is always valid; `token` is a live
    // handle's place.
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT,
            &raw mut token,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just opened, and nothing else owns it.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut needed = 0_u32;
    // SAFETY: a size query: no buffer, `needed` a live place.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenDefaultDacl,
            ptr::null_mut(),
            0,
            &raw mut needed,
        )
    };
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut original = vec![0_u64; usize::try_from(needed).unwrap_or(0).div_ceil(8)];
    // SAFETY: the buffer is as large as asked and aligned for a
    // `TOKEN_DEFAULT_DACL`; it stays where it is (on the heap) for as long
    // as the list in it is read.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenDefaultDacl,
            original.as_mut_ptr().cast(),
            needed,
            &raw mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut kept = Kept {
        token,
        original,
        descriptor: None,
    };
    let list = kept.list();
    if !list.is_null() {
        // SAFETY: plain data, for which all zeroes is valid.
        let mut descriptor: Box<SECURITY_DESCRIPTOR> = Box::new(unsafe { std::mem::zeroed() });
        let pointer: *mut c_void = (&raw mut *descriptor).cast();
        // SAFETY: `pointer` is a live descriptor on the heap; the list it
        // is given lives in `kept.original`, beside it, as long.
        unsafe {
            if InitializeSecurityDescriptor(pointer, SECURITY_DESCRIPTOR_REVISION) == 0
                || SetSecurityDescriptorDacl(pointer, 1, list, 0) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        kept.descriptor = Some(descriptor);
    }
    Ok(kept)
}

/// Whether this process's default list was closed by
/// [`close_default_list`].
#[must_use]
pub fn default_list_closed() -> bool {
    KEPT.get().is_some()
}

/// A process started suspended by [`spawn_suspended`]: ended and waited
/// for if dropped before [`Suspended::resume`].
#[derive(Debug)]
pub struct Suspended {
    child: Option<Child>,
}

impl Suspended {
    /// The child, not yet running: its handle, with every right the start
    /// gave, and its id, to wait for it or to put it in a job.
    #[must_use]
    pub fn child(&self) -> &Child {
        match &self.child {
            Some(child) => child,
            None => unreachable!("a suspended start holds its child until it is resumed"),
        }
    }

    /// Lets the child run, through the handle the start gave
    /// (`NtResumeProcess`): never through its first thread opened by id,
    /// which the closed list refuses.
    ///
    /// # Errors
    ///
    /// When the system did not resume it: it is ended and waited for.
    pub fn resume(mut self) -> io::Result<Child> {
        // SAFETY: the handle is the child's, open with the right to
        // suspend and resume, for the length of the call.
        let status = unsafe { NtResumeProcess(self.child().as_raw_handle()) };
        if status < 0 {
            return Err(io::Error::other(format!(
                "the system did not let the started process run (status {status:#010x})"
            )));
        }
        self.child
            .take()
            .ok_or_else(|| io::Error::other("the started process was already let go"))
    }
}

impl Drop for Suspended {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Starts `command` suspended, with `flags`: the module's start, for a
/// caller that puts the child in a job before it runs. Where the default
/// list is closed the child's own token is given the original list before
/// this returns; it runs from [`Suspended::resume`].
///
/// # Errors
///
/// As [`super::spawn`]'s.
pub fn spawn_suspended(command: &mut Command, flags: Flags) -> io::Result<Suspended> {
    command.creation_flags(flags.raw() | CREATE_SUSPENDED);
    let started = match KEPT.get() {
        Some(kept) => kept.start(command),
        None => {
            #[allow(
                clippy::disallowed_methods,
                reason = "the one start of the harness's, where nothing is closed"
            )]
            let spawned = command.spawn();
            spawned.map(|child| Suspended { child: Some(child) })
        }
    };
    // The command is left with the caller's own flags.
    command.creation_flags(flags.raw());
    started
}

/// [`super::pipe`] on Windows.
pub(super) fn pipe() -> io::Result<(PipeReader, PipeWriter)> {
    let Some(kept) = KEPT.get() else {
        return super::plain_pipe();
    };
    let (made, reverted) = kept.as_original(super::plain_pipe)?;
    let made = made?;
    reverted?;
    Ok(made)
}
