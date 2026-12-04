//! The Windows half of [`super`]: the process lowers its own token to low
//! integrity.
//!
//! A process may lower its own integrity level, never raise it. Once low,
//! the system's mandatory check refuses it every right to write a file, a
//! folder or a key the user's processes made at medium integrity (which is
//! all of them, unless a label says otherwise), and every right to open the
//! user's other processes but the plainest. Reading files is still allowed:
//! the default label of a file refuses writing up, not reading. The handles
//! it already holds (its standard streams) keep the rights they were opened
//! with.

#![allow(
    unsafe_code,
    reason = "decision 0030: a token's integrity level is only reachable through the Windows \
              API; cineris-sandbox is where such calls live"
)]

use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Security::{
    CreateWellKnownSid, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation,
    SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel, WinLowLabelSid,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// `SE_GROUP_INTEGRITY`: the attribute that marks a group as the token's
/// integrity level (named here, so that the module needs no family of the
/// API for one constant).
const SE_GROUP_INTEGRITY: u32 = 0x20;

/// `SECURITY_MANDATORY_LOW_RID`: the last part of the low level's SID.
const LOW: u32 = 0x1000;

/// Lowers this process's token to low integrity, and reads the level back.
pub(super) fn shed() -> Result<(), String> {
    let token = own_token().map_err(|error| format!("its token could not be opened: {error}"))?;
    lower(&token).map_err(|error| format!("its integrity could not be lowered: {error}"))?;
    match level(&token) {
        Ok(LOW) => Ok(()),
        Ok(other) => Err(format!(
            "its integrity level is {other:#x} after it was lowered, not {LOW:#x}"
        )),
        Err(error) => Err(format!("its integrity level could not be read: {error}")),
    }
}

/// This process's token, opened to change its defaults and to be asked.
fn own_token() -> io::Result<OwnedHandle> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle that needs no
    // closing; the call writes one handle to `token`, which lives for the
    // call.
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_DEFAULT | TOKEN_QUERY,
            &raw mut token,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `token` was just opened and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

/// Sets the token's integrity level to low.
fn lower(token: &OwnedHandle) -> io::Result<()> {
    // A SID's buffer, aligned for one (its parts are 32-bit integers).
    let mut sid = [0_u32; SECURITY_MAX_SID_SIZE as usize / 4];
    let mut size = SECURITY_MAX_SID_SIZE;
    // SAFETY: the buffer holds `size` bytes, aligned for a SID; the call
    // writes the low label's SID there and its length to `size`. The
    // domain may be null for this SID.
    if unsafe {
        CreateWellKnownSid(
            WinLowLabelSid,
            ptr::null_mut(),
            sid.as_mut_ptr().cast(),
            &raw mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: sid.as_mut_ptr().cast(),
            Attributes: SE_GROUP_INTEGRITY,
        },
    };
    let length = u32::try_from(size_of::<TOKEN_MANDATORY_LABEL>())
        .map_err(|_| io::Error::other("the label is too large"))?
        .saturating_add(size);
    // SAFETY: `token` is open with `TOKEN_ADJUST_DEFAULT`; the structure
    // and the SID it points to live for the call, and the length covers
    // both, as the class asks.
    if unsafe {
        SetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            (&raw const label).cast(),
            length,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The token's integrity level: the last part of its label's SID.
fn level(token: &OwnedHandle) -> io::Result<u32> {
    // Room for the structure and the SID after it, aligned for both.
    let mut buffer = [0_u64; 16];
    let room = u32::try_from(size_of::<[u64; 16]>())
        .map_err(|_| io::Error::other("the buffer is too large"))?;
    let mut needed = 0_u32;
    // SAFETY: `token` is open with `TOKEN_QUERY`; the buffer holds `room`
    // bytes, aligned for the structure, and the call writes at most that
    // many and the length it needed.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            room,
            &raw mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let label: *const TOKEN_MANDATORY_LABEL = buffer.as_ptr().cast();
    // SAFETY: the call filled the buffer with the structure, whose SID
    // points into the same buffer, which lives until the end of this
    // function. The count is of the SID's parts, and the last one is read.
    unsafe {
        let sid = (*label).Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return Err(io::Error::other("the label's SID has no parts"));
        }
        Ok(*GetSidSubAuthority(sid, u32::from(count) - 1))
    }
}
