//! The Windows half of [`super`]: access lists, and (since the signed
//! approvals step) Windows's own check of what the user may do to a file,
//! and (since its fourth pull request) what the process's token says of
//! the account, for the administrator's anchor ([`token_facts`]).
//!
//! **This is the first of the three modules of `cineris-base` that may use
//! `unsafe`** (`docs/decisions/0029-owner-only-files-on-windows.md`; the
//! crate's own documentation names the others). The standard library can
//! create a file and cannot say who may open it, so the access list goes
//! through the Windows API. Every block says why it is sound, and nothing
//! here is generic: each function does one fixed thing.
//!
//! How it is kept small:
//!
//! - **The access list is written as text.** A security descriptor is built
//!   from a string in Windows's own description language, in which
//!   `O:<user>D:P(A;;FA;;;<user>)` reads: owned by the user; an access list
//!   that is protected from inheritance (`P`); one entry that allows (`A`)
//!   full access to files (`FA`) to the user. Windows parses it and
//!   allocates the result. No list is laid out by hand.
//! - **Windows frees what Windows allocated.** Every such pointer goes
//!   straight into a [`LocalMemory`], whose `Drop` gives it back.
//! - **Handles are owned by standard-library types** as soon as they exist,
//!   so they are closed once, on every path.
//! - **The descriptor is given to the call that creates the object.** A file
//!   or a directory never exists without its access list.

#![allow(
    unsafe_code,
    reason = "decision 0029: an access list can only be set or checked through the Windows API"
)]

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{
    ERROR_SUCCESS, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LUID, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AccessCheck, AclSizeInformation,
    CreateRestrictedToken, CreateWellKnownSid, DACL_SECURITY_INFORMATION, DuplicateToken, EqualSid,
    GENERIC_MAPPING, GROUP_SECURITY_INFORMATION, GetAce, GetAclInformation, GetLengthSid,
    GetSecurityDescriptorControl, GetTokenInformation, INHERITED_ACE, IsValidSid,
    LUID_AND_ATTRIBUTES, LookupPrivilegeNameW, OWNER_SECURITY_INFORMATION, PRIVILEGE_SET,
    PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE,
    SID_AND_ATTRIBUTES, SecurityIdentification, TOKEN_DUPLICATE, TOKEN_ELEVATION,
    TOKEN_ELEVATION_TYPE, TOKEN_GROUPS, TOKEN_INFORMATION_CLASS, TOKEN_PRIVILEGES, TOKEN_QUERY,
    TOKEN_USER, TokenElevation, TokenElevationType, TokenElevationTypeDefault,
    TokenElevationTypeFull, TokenElevationTypeLimited, TokenGroups, TokenPrivileges, TokenUser,
    WELL_KNOWN_SID_TYPE, WinBuiltinAdministratorsSid, WinBuiltinHyperVAdminsSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ALL_ACCESS,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_ID_128, FILE_ID_INFO,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileAttributeTagInfo, FileIdInfo,
    GetDriveTypeW, GetFileAttributesW, GetFileInformationByHandle, GetFileInformationByHandleEx,
    INVALID_FILE_ATTRIBUTES, READ_CONTROL,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::admin_file::{ElevationType, STANDARD_USER_PRIVILEGES, WindowsToken};

/// The rights of the one entry this module writes: everything that can be
/// done to a file or a directory.
pub const FULL_CONTROL: u32 = FILE_ALL_ACCESS;

/// The two kinds of entry whose layout this module reads. They are the
/// first two values of the entry-type byte, and have been since Windows NT.
const ACE_TYPE_ALLOW: u8 = 0;
const ACE_TYPE_DENY: u8 = 1;

/// A path at least this long, in UTF-16 units, is given to Windows in its
/// extended-length form. The limit for a directory is 248 and for a file
/// 260; one lower number serves both.
const LONG_PATH: usize = 240;

/// What an entry of an access list does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessKind {
    /// It allows the rights to the trustee.
    Allow,
    /// It denies the rights to the trustee.
    Deny,
    /// Another kind of entry (an audit, a conditional or an object entry).
    /// Its trustee and rights are not read.
    Other,
}

/// One entry of an access list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessEntry {
    /// Whether it allows or denies.
    pub kind: AccessKind,
    /// Who it is about, as a security identifier in text (`S-1-5-…`). Empty
    /// for an entry of a kind that is not read.
    pub trustee: String,
    /// Whether the trustee is the user this process runs as.
    pub current_user: bool,
    /// The rights, as Windows's access mask. [`FULL_CONTROL`] is all of them.
    pub rights: u32,
    /// Whether the entry came down from the folder, as opposed to being set
    /// on the object itself.
    pub inherited: bool,
}

/// Who may do what to a file or a directory, read back from the file system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessList {
    /// The owner, as a security identifier in text.
    pub owner: String,
    /// Whether the owner is the user this process runs as.
    pub owned_by_current_user: bool,
    /// Whether the object takes entries from its folder. Off for everything
    /// this module creates.
    pub inherits: bool,
    /// Whether there is no access list at all, which Windows reads as
    /// "everyone may do everything".
    pub unrestricted: bool,
    /// The entries, in the order Windows applies them.
    pub entries: Vec<AccessEntry>,
}

impl AccessList {
    /// Whether only the current user has access: the user owns the object,
    /// nothing is inherited, and there is at least one entry, every one of
    /// which allows the current user.
    #[must_use]
    pub fn is_owner_only(&self) -> bool {
        self.owned_by_current_user
            && !self.inherits
            && !self.unrestricted
            && !self.entries.is_empty()
            && self.entries.iter().all(|entry| {
                entry.kind == AccessKind::Allow && entry.current_user && !entry.inherited
            })
    }

    /// Whether the object is kept from everyone but the current user, as a
    /// person keeps a file private on Windows (since the step 25 fixes,
    /// for a rewind that makes such a file again): it takes nothing from
    /// its folder, it has an access list, an entry allows the current
    /// user, and no entry allows anyone else but the SYSTEM account and the
    /// Administrators group, which reach any file regardless (the module's
    /// "Who is on the list"). An entry of a kind that is not read counts
    /// against it. An owner-only file is one; so is a file cut off from its
    /// folder (`icacls … /inheritance:r`) and left to its user, the system
    /// and the administrators. Who owns it is not asked: a file made again
    /// is the current user's.
    #[must_use]
    pub fn is_kept_from_others(&self) -> bool {
        /// The SYSTEM account and the Administrators group.
        const ALWAYS_THERE: [&str; 2] = ["S-1-5-18", "S-1-5-32-544"];
        !self.inherits
            && !self.unrestricted
            && self
                .entries
                .iter()
                .any(|entry| entry.kind == AccessKind::Allow && entry.current_user)
            && self.entries.iter().all(|entry| match entry.kind {
                AccessKind::Deny => true,
                AccessKind::Allow => {
                    entry.current_user || ALWAYS_THERE.contains(&entry.trustee.as_str())
                }
                AccessKind::Other => false,
            })
    }
}

/// Memory that Windows allocated for its caller and that is given back with
/// `LocalFree`. Holding it here means it is freed once, on every path.
struct LocalMemory(*mut c_void);

impl Drop for LocalMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer was returned by a Windows function that is
            // documented to allocate its result with `LocalAlloc` and to
            // leave freeing it to the caller. It is owned by this value
            // alone, so it is freed exactly once, and no reference into the
            // memory outlives this value.
            unsafe { LocalFree(self.0) };
        }
    }
}

/// The security identifier of the user this process runs as, in text
/// (`S-1-5-21-…`). It is read once: a process's user does not change. It is
/// checked to be `S`, digits and hyphens alone, so that it can go into a
/// descriptor's text with nothing else spliced in.
///
/// For what is the user's own outside a file: the named pipe of `cineris
/// serve --socket` is named for it, owned by it and opened by it alone
/// (`docs/steps/27/answered.md`, "The design, before building", point 1).
///
/// # Errors
///
/// When Windows does not report the process's user.
pub fn current_user_sid() -> io::Result<&'static str> {
    current_user()
}

/// The security identifier of the user this process runs as, in text. It is
/// read once: a process's user does not change. It is the process's user,
/// not the calling thread's: a thread that impersonates another user (the
/// pipe's check of a client does, for a moment) would still get a file for
/// the process's user.
fn current_user() -> io::Result<&'static str> {
    static USER: OnceLock<String> = OnceLock::new();
    if let Some(user) = USER.get() {
        return Ok(user);
    }
    let user = read_current_user()?;
    Ok(USER.get_or_init(|| user))
}

fn read_current_user() -> io::Result<String> {
    /// What `GetTokenInformation` writes for `TokenUser`: the structure, and
    /// directly after it the identifier the structure points to. An
    /// identifier is never longer than `SECURITY_MAX_SID_SIZE`.
    #[repr(C)]
    struct UserBuffer {
        user: TOKEN_USER,
        identifier: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    const BUFFER_BYTES: u32 = size_of::<UserBuffer>() as u32;

    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle that is always
    // valid and is never closed. `token` is a live, writable location for
    // the one handle the call returns.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `token` is an open handle that nothing
    // else knows about. `OwnedHandle` takes sole ownership and closes it.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };

    let mut buffer = UserBuffer {
        user: TOKEN_USER {
            User: SID_AND_ATTRIBUTES {
                Sid: ptr::null_mut(),
                Attributes: 0,
            },
        },
        identifier: [0; SECURITY_MAX_SID_SIZE as usize],
    };
    let mut written = 0_u32;
    // SAFETY: `token` is open with `TOKEN_QUERY`, the right this query
    // needs. `buffer` is writable for `BUFFER_BYTES` bytes, which is its
    // whole size, and is aligned for the `TOKEN_USER` at its start.
    // `written` is a live `u32`.
    let read = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            (&raw mut buffer).cast(),
            BUFFER_BYTES,
            &raw mut written,
        )
    };
    if read == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `buffer.user.User.Sid` points to a
    // valid identifier, which Windows wrote inside `buffer`. `buffer` is a
    // local that has not moved since the call and is alive until this
    // function returns.
    let user = unsafe { identifier_text(buffer.user.User.Sid) }?;
    // The text goes into a descriptor string below. An identifier in text is
    // `S`, digits and hyphens; anything else is refused, so nothing else can
    // ever be spliced into that string.
    if user.starts_with("S-")
        && user
            .bytes()
            .all(|byte| byte == b'S' || byte == b'-' || byte.is_ascii_digit())
    {
        Ok(user)
    } else {
        Err(io::Error::other(
            "the current user's security identifier is not in the expected form",
        ))
    }
}

/// A security identifier as text, such as `S-1-5-18`.
///
/// # Safety
///
/// `identifier` must point to a valid security identifier that stays alive
/// and unchanged for the duration of the call.
unsafe fn identifier_text(identifier: PSID) -> io::Result<String> {
    let mut text: *mut u16 = ptr::null_mut();
    // SAFETY: the caller guarantees `identifier` is valid. `text` is a live,
    // writable location for the pointer the call returns.
    if unsafe { ConvertSidToStringSidW(identifier, &raw mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // From here the string is freed on every path.
    let memory = LocalMemory(text.cast());
    let mut length = 0_usize;
    // SAFETY: the call succeeded, so `text` points to a UTF-16 string that
    // Windows allocated and ended with a zero. Each read is at or before
    // that zero, so inside the allocation, which `memory` keeps alive.
    while unsafe { text.add(length).read() } != 0 {
        length += 1;
    }
    // SAFETY: the `length` units before the zero were just read one by one,
    // so they are initialised and inside the allocation. `u16` has no
    // invalid values, the pointer is aligned for it (Windows allocates
    // strings of `u16`), and `memory` outlives the slice.
    let units = unsafe { std::slice::from_raw_parts(text, length) };
    let converted = String::from_utf16(units)
        .map_err(|_| io::Error::other("a security identifier did not convert to text"));
    drop(memory);
    converted
}

/// A security descriptor that makes the current user the owner and the only
/// one with access. `for_directory` makes the entry one that files and
/// directories created inside later inherit.
fn owner_only_descriptor(for_directory: bool) -> io::Result<LocalMemory> {
    let user = current_user()?;
    // `OI` and `CI`: inherited by the files and by the directories inside.
    let inheritance = if for_directory { "OICI" } else { "" };
    let description = format!("O:{user}D:P(A;{inheritance};FA;;;{user})");
    let wide: Vec<u16> = description.encode_utf16().chain(Some(0)).collect();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `wide` is a zero-terminated UTF-16 string that is alive for
    // the call. `descriptor` is a live, writable location for the pointer
    // the call returns. The last argument is an optional output and may be
    // null.
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide.as_ptr(),
            SDDL_REVISION_1,
            &raw mut descriptor,
            ptr::null_mut(),
        )
    };
    if converted == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(LocalMemory(descriptor))
}

/// The structure through which a creating call takes a descriptor. It
/// borrows the descriptor: `descriptor` must outlive every use of the
/// result.
fn security_attributes(descriptor: &LocalMemory) -> SECURITY_ATTRIBUTES {
    const BYTES: u32 = size_of::<SECURITY_ATTRIBUTES>() as u32;
    SECURITY_ATTRIBUTES {
        nLength: BYTES,
        lpSecurityDescriptor: descriptor.0,
        // The handle is not handed to child processes.
        bInheritHandle: 0,
    }
}

/// A path as Windows takes it: absolute, UTF-16, ended with a zero, and in
/// the extended-length form when it is long. The standard library does the
/// same for the calls it makes itself.
fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let absolute = std::path::absolute(path)?;
    let wide: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path contains a zero character",
        ));
    }
    let mut wide = extended_length(wide);
    wide.push(0);
    Ok(wide)
}

/// Gives a long absolute path the prefix that lifts Windows's length limit.
/// A short path, and one that already has a prefix of that family, is
/// returned as it is.
fn extended_length(wide: Vec<u16>) -> Vec<u16> {
    let starts_with = |prefix: &str| {
        wide.len() >= prefix.len()
            && prefix
                .encode_utf16()
                .eq(wide[..prefix.len()].iter().copied())
    };
    if wide.len() < LONG_PATH || starts_with(r"\\?\") || starts_with(r"\\.\") {
        return wide;
    }
    let (prefix, rest) = if starts_with(r"\\") {
        // `\\server\share\…` becomes `\\?\UNC\server\share\…`.
        (r"\\?\UNC\", &wide[2..])
    } else {
        (r"\\?\", &wide[..])
    };
    prefix.encode_utf16().chain(rest.iter().copied()).collect()
}

/// Creates a new, empty file with the owner-only access list, open for
/// writing. See [`super::create_new`].
pub(super) fn create_new(path: &Path) -> io::Result<File> {
    let name = wide_path(path)?;
    let descriptor = owner_only_descriptor(false)?;
    let attributes = security_attributes(&descriptor);
    // SAFETY: `name` is a zero-terminated UTF-16 string and `attributes` a
    // fully initialised structure; both are alive for the call, and so is
    // the descriptor `attributes` points to, which `descriptor` owns until
    // this function returns. The template handle is optional and null.
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            // What the standard library shares by default, so that this file
            // behaves like any other the crate opens.
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &raw const attributes,
            // Fails if the name exists.
            CREATE_NEW,
            // With "open the link itself", a link under the name counts as
            // the name existing: it is not followed, and nothing is created
            // where it points.
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // Read before anything else can change the thread's last error.
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `handle` is an open file handle that
    // nothing else knows about. `File` takes sole ownership and closes it.
    Ok(unsafe { File::from_raw_handle(handle) })
}

/// Creates one directory with the owner-only access list, which what is
/// created inside it later inherits. The parent must exist.
pub(super) fn create_dir(path: &Path) -> io::Result<()> {
    let name = wide_path(path)?;
    let descriptor = owner_only_descriptor(true)?;
    let attributes = security_attributes(&descriptor);
    // SAFETY: `name` is a zero-terminated UTF-16 string and `attributes` a
    // fully initialised structure; both are alive for the call, and so is
    // the descriptor `attributes` points to, which `descriptor` owns until
    // this function returns.
    if unsafe { CreateDirectoryW(name.as_ptr(), &raw const attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The reparse tag of an open file: what kind of reparse point it is. 0 for
/// a file that is not one.
///
/// This is the one thing in this module that is not about access lists
/// (`docs/decisions/0029-owner-only-files-on-windows.md`, "Amended in step
/// 10"). [`crate::nofollow`] needs the tag to tell a link, which it
/// refuses, from a placeholder of a cloud or projected file system, which
/// is an ordinary file to its user, and the standard library does not
/// report it.
///
/// # Errors
///
/// When Windows refuses to report the handle's attributes.
pub(crate) fn reparse_tag(file: &File) -> io::Result<u32> {
    let mut info = FILE_ATTRIBUTE_TAG_INFO {
        FileAttributes: 0,
        ReparseTag: 0,
    };
    // The structure is two 32-bit numbers: its size always fits.
    let size = u32::try_from(size_of::<FILE_ATTRIBUTE_TAG_INFO>()).unwrap_or(u32::MAX);
    // SAFETY: `file` is an open handle, alive for the call. `info` is a
    // live, writable `FILE_ATTRIBUTE_TAG_INFO`, which is the structure the
    // class `FileAttributeTagInfo` fills, and `size` is its size, so the
    // call writes inside it and nowhere else.
    let filled = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut info).cast::<c_void>(),
            size,
        )
    };
    if filled == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info.ReparseTag)
}

/// The serial number of the volume an open file is on, and the file's id
/// on that volume: together what tells one file from another, as a device
/// and an inode number do on Linux. For [`crate::nofollow::FileIdentity`],
/// which the standard library cannot give on Windows (its `file_index` is
/// not stable). The id is the 128-bit one (`FileIdInfo`), which ReFS keeps
/// unique where the older 64-bit index is not; a volume that does not give
/// it (some file systems and network shares) gives the older index. Like
/// [`reparse_tag`], a question about a file this module asks for another.
///
/// # Errors
///
/// When Windows refuses to report the handle's information.
pub(crate) fn file_identity(file: &File) -> io::Result<(u64, u128)> {
    let mut info = FILE_ID_INFO {
        VolumeSerialNumber: 0,
        FileId: FILE_ID_128 {
            Identifier: [0; 16],
        },
    };
    // The structure is a number and sixteen bytes: its size always fits.
    let size = u32::try_from(size_of::<FILE_ID_INFO>()).unwrap_or(u32::MAX);
    // SAFETY: `file` is an open handle, alive for the call. `info` is a
    // live, writable `FILE_ID_INFO`, which is the structure the class
    // `FileIdInfo` fills, and `size` is its size, so the call writes inside
    // it and nowhere else.
    let filled = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&raw mut info).cast::<c_void>(),
            size,
        )
    };
    if filled != 0 {
        return Ok((
            info.VolumeSerialNumber,
            u128::from_le_bytes(info.FileId.Identifier),
        ));
    }
    // SAFETY: `BY_HANDLE_FILE_INFORMATION` is plain numbers and two
    // `FILETIME`s of plain numbers, for which all zeros is a valid value.
    let mut older: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `file` is an open handle, alive for the call, and `older` is a
    // live, writable `BY_HANDLE_FILE_INFORMATION`, the structure the call
    // fills and nothing more.
    let filled = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut older) };
    if filled == 0 {
        return Err(io::Error::last_os_error());
    }
    let index = (u64::from(older.nFileIndexHigh) << 32) | u64::from(older.nFileIndexLow);
    Ok((u64::from(older.dwVolumeSerialNumber), u128::from(index)))
}

/// The attributes of what is at `path`, read without opening it
/// (`GetFileAttributesW`), and of a link at its end, not of what the link
/// leads to: a link's own attributes, with the reparse point's bit set.
///
/// For the path resolver's walk ([`crate::path`]), which asks of each name
/// only whether it is there and whether it may be a link, and which asked
/// the standard library's `symlink_metadata`. That opens a handle, reads
/// two of the file's records and closes it: 9.8 µs a name on a hosted
/// runner, against 3.1 µs for this, and a session's open walks about 180
/// names (`docs/steps/ci-budgets-2/answered.md`). Like [`reparse_tag`] and
/// [`file_identity`], a question about a file this module asks for another.
///
/// # Errors
///
/// What Windows reports when it cannot read them: the name is not there,
/// or anything else.
pub(crate) fn attributes(path: &Path) -> io::Result<Attributes> {
    let name = wide_path(path)?;
    // SAFETY: `name` is a zero-terminated UTF-16 string, alive for the
    // call, which only reads it.
    let found = unsafe { GetFileAttributesW(name.as_ptr()) };
    if found == INVALID_FILE_ATTRIBUTES {
        // Read before anything else can change the thread's last error.
        return Err(io::Error::last_os_error());
    }
    Ok(Attributes(found))
}

/// Whether `path` names a place on one of this machine's own fixed disks:
/// a drive letter, plain (`C:\…`) or in the extended-length form
/// (`\\?\C:\…`), whose root Windows reports as a fixed disk
/// (`GetDriveTypeW`). A share, a mapped network drive, a drive Windows
/// reports as anything else, and a path that names no drive, are not.
///
/// [`attributes`] is asked only there: on a share a name's attributes may
/// be what the system's network client kept from an earlier look (an SMB
/// client keeps them up to ten seconds), where opening the name asks the
/// server (found by the early review of CI budgets II). A letter found to be
/// a fixed disk is remembered for the life of the process: a fixed disk's
/// letter is not given to a network drive while the disk is there.
pub(crate) fn on_a_fixed_disk(path: &Path) -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    /// What `GetDriveTypeW` returns for a fixed disk, `DRIVE_FIXED`.
    const DRIVE_FIXED: u32 = 3;
    static FIXED: [AtomicBool; 26] = [const { AtomicBool::new(false) }; 26];
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let verbatim: Vec<u16> = r"\\?\".encode_utf16().collect();
    let rest = wide.strip_prefix(verbatim.as_slice()).unwrap_or(&wide);
    let [letter, colon, separator, ..] = rest else {
        return false;
    };
    let letter = match u8::try_from(*letter) {
        Ok(letter) if letter.is_ascii_alphabetic() => letter.to_ascii_uppercase(),
        _ => return false,
    };
    if *colon != u16::from(b':') || ![u16::from(b'\\'), u16::from(b'/')].contains(separator) {
        return false;
    }
    let index = usize::from(letter - b'A');
    if FIXED[index].load(Ordering::Relaxed) {
        return true;
    }
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: `root` is a zero-terminated UTF-16 string, alive for the
    // call, which only reads it.
    let fixed = unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_FIXED;
    if fixed {
        FIXED[index].store(true, Ordering::Relaxed);
    }
    fixed
}

/// What [`attributes`] read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Attributes(u32);

impl Attributes {
    /// Whether the name is a reparse point: a link, a junction, or a
    /// placeholder of a cloud or projected file system, which only its tag
    /// tells apart ([`reparse_tag`]).
    pub(crate) fn is_reparse_point(self) -> bool {
        self.0 & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    /// Whether the name is a directory (a junction is one too).
    pub(crate) fn is_directory(self) -> bool {
        self.0 & FILE_ATTRIBUTE_DIRECTORY != 0
    }
}

/// Reads the owner and the access list of the file or directory at `path`.
/// A link is followed.
///
/// For the tests of this module's own work, and for diagnostics: `cineris`
/// can say why it does not consider a file private.
///
/// # Errors
///
/// When the path cannot be opened to read its permissions, or Windows
/// refuses to report them.
pub fn access_list(path: &Path) -> io::Result<AccessList> {
    // The standard library opens it, so that long paths and odd names are
    // handled as everywhere else. The one right asked for is the right to
    // read permissions. "Backup semantics" is how Windows spells "this may
    // be a directory".
    let object = std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    access_list_of(&object)
}

/// Reads the owner and the access list of an open file or directory,
/// through its handle and never its name (since the step 25 fixes: the
/// mode a checkpoint keeps of a file the editing tools opened,
/// [`crate::FileMode::of`]). The handle must have the right to read
/// permissions, which one opened for reading has.
///
/// # Errors
///
/// When the handle lacks that right, or Windows refuses to report them.
pub fn access_list_of(object: &File) -> io::Result<AccessList> {
    let user = current_user()?;

    let mut owner: PSID = ptr::null_mut();
    let mut list: *mut ACL = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `object` is an open handle, borrowed, so alive for the call;
    // one without the right to read permissions makes the call fail with
    // an error, which is returned below. `owner`, `list` and `descriptor` are live,
    // writable locations for the pointers the call returns. The group and
    // the audit list are not asked for, and their outputs are null.
    let status = unsafe {
        GetSecurityInfo(
            object.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &raw mut owner,
            ptr::null_mut(),
            &raw mut list,
            ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        // This call returns its error; it does not set the thread's.
        return Err(io::Error::from_raw_os_error(status.cast_signed()));
    }
    // `owner` and `list` point into this allocation. It is alive until the
    // end of the function, after their last use.
    let descriptor = LocalMemory(descriptor);

    let mut control = 0_u16;
    let mut revision = 0_u32;
    // SAFETY: the call above succeeded, so `descriptor` holds a valid
    // security descriptor. `control` and `revision` are live locations of
    // the types the call writes.
    if unsafe { GetSecurityDescriptorControl(descriptor.0, &raw mut control, &raw mut revision) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }

    let owner = if owner.is_null() {
        String::new()
    } else {
        // SAFETY: a non-null owner from a successful `GetSecurityInfo` is a
        // valid identifier inside `descriptor`, which is alive.
        unsafe { identifier_text(owner) }?
    };

    let mut entries = Vec::new();
    if !list.is_null() {
        let mut size = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        const SIZE_BYTES: u32 = size_of::<ACL_SIZE_INFORMATION>() as u32;
        // SAFETY: a non-null list from a successful `GetSecurityInfo` is a
        // valid access list inside `descriptor`, which is alive. `size` is
        // writable for `SIZE_BYTES` bytes, its whole size, and is the
        // structure this information class fills.
        if unsafe {
            GetAclInformation(list, (&raw mut size).cast(), SIZE_BYTES, AclSizeInformation)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        for index in 0..size.AceCount {
            let mut entry: *mut c_void = ptr::null_mut();
            // SAFETY: `list` is valid, as above, and `entry` is a live
            // location for the pointer the call returns.
            if unsafe { GetAce(list, index, &raw mut entry) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `entry` is the entry at `index`, inside the list.
            entries.push(unsafe { read_entry(entry, user) }?);
        }
    }

    let read = AccessList {
        owned_by_current_user: !owner.is_empty() && owner == user,
        owner,
        inherits: control & SE_DACL_PROTECTED == 0,
        unrestricted: list.is_null(),
        entries,
    };
    drop(descriptor);
    Ok(read)
}

/// Who owns a file or a directory, and what the user this process runs as
/// may do to it with the Administrators group set aside: what
/// [`standing_without_administrators`] reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    /// The owner, as a security identifier in text.
    pub owner: String,
    /// The rights Windows would grant the user, as an access mask: 0 when
    /// it grants none.
    pub granted: u32,
}

/// What [`AccessCheck`] is asked for: every right the object's access list
/// gives the token.
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;

/// Who owns the file or the directory at `path`, and what the user this
/// process runs as may do to it, asked of Windows's own access check
/// (`AccessCheck`) with the process's token and the Administrators group
/// set aside (since the signed approvals step, for the managed
/// configuration: `docs/architecture/08-configuration.md`, "The managed
/// file is an administrator's").
///
/// **The group is set aside** (made deny-only, as the token a user's
/// unelevated programs run with has it), so that the answer is the same
/// for an administrator's elevated run as for their ordinary one: what the
/// person can change without elevating. Every other group of the token
/// counts, `Users`, `Authenticated Users` and `Everyone` among them, and so
/// does an object's owner's implicit right to change its access list when
/// the owner is the user.
///
/// A link or a junction at `path` is not followed: its own entry is asked
/// about.
///
/// # Errors
///
/// When the object cannot be opened to read its permissions, or Windows
/// refuses to report them or to check them.
pub fn standing_without_administrators(path: &Path) -> io::Result<Standing> {
    let object = std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;

    let mut owner: PSID = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `object` is an open handle with the right to read
    // permissions, alive for the call. `owner` and `descriptor` are live,
    // writable locations for the pointers the call returns. The group and
    // the access list are asked for, since the access check needs them in
    // the descriptor, and their own outputs are null: they are read from
    // the descriptor. The audit list is not asked for.
    let status = unsafe {
        GetSecurityInfo(
            object.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &raw mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        // This call returns its error; it does not set the thread's.
        return Err(io::Error::from_raw_os_error(status.cast_signed()));
    }
    // `owner` points into this allocation, which is alive until the end of
    // the function, after its last use.
    let descriptor = LocalMemory(descriptor);
    let owner = if owner.is_null() {
        String::new()
    } else {
        // SAFETY: a non-null owner from a successful `GetSecurityInfo` is a
        // valid identifier inside `descriptor`, which is alive.
        unsafe { identifier_text(owner) }?
    };

    let token = token_without_administrators()?;
    let mapping = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ,
        GenericWrite: FILE_GENERIC_WRITE,
        GenericExecute: FILE_GENERIC_EXECUTE,
        GenericAll: FILE_ALL_ACCESS,
    };
    /// Room for the privileges the check reports using. It uses none for
    /// the rights asked here, and a set too small for what it would report
    /// is an error, not a wrong answer.
    #[repr(C)]
    struct Privileges {
        set: PRIVILEGE_SET,
        more: [LUID_AND_ATTRIBUTES; 8],
    }
    // SAFETY: the structure is plain numbers, for which all zeroes is a
    // valid value.
    let mut privileges: Privileges = unsafe { std::mem::zeroed() };
    let mut length = u32::try_from(size_of::<Privileges>()).unwrap_or(u32::MAX);
    let mut granted = 0_u32;
    let mut allowed = 0;
    // SAFETY: `descriptor` holds a valid, self-relative security descriptor
    // with an owner, a group and an access list, which the check requires.
    // `token` is an identification token open with `TOKEN_QUERY`, the
    // right the check needs. `mapping` is alive for the call. `privileges`
    // is writable for `length` bytes, its whole size, and begins with the
    // set the call fills. `granted` and `allowed` are live locations of the
    // types the call writes.
    let checked = unsafe {
        AccessCheck(
            descriptor.0,
            token.as_raw_handle(),
            MAXIMUM_ALLOWED,
            &raw const mapping,
            (&raw mut privileges).cast(),
            &raw mut length,
            &raw mut granted,
            &raw mut allowed,
        )
    };
    if checked == 0 {
        return Err(io::Error::last_os_error());
    }
    drop(descriptor);
    Ok(Standing {
        owner,
        granted: if allowed == 0 { 0 } else { granted },
    })
}

/// The process's token with the Administrators group made deny-only, as an
/// identification token, which is what the access check takes.
fn token_without_administrators() -> io::Result<OwnedHandle> {
    let mut process: HANDLE = ptr::null_mut();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle that is always
    // valid and is never closed. `process` is a live, writable location
    // for the one handle the call returns.
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY,
            &raw mut process,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `process` is an open handle that
    // nothing else knows about. `OwnedHandle` takes sole ownership.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };

    let mut administrators = [0_u8; SECURITY_MAX_SID_SIZE as usize];
    let mut size = SECURITY_MAX_SID_SIZE;
    // SAFETY: `administrators` is writable for `size` bytes, its whole
    // length, which is enough for any identifier. The domain is optional
    // and null: the group is the machine's own.
    if unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            ptr::null_mut(),
            administrators.as_mut_ptr().cast(),
            &raw mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let disable = SID_AND_ATTRIBUTES {
        Sid: administrators.as_mut_ptr().cast(),
        Attributes: 0,
    };
    let mut restricted: HANDLE = ptr::null_mut();
    // SAFETY: `process` is open with `TOKEN_DUPLICATE`, which the call
    // needs. `disable` is one valid entry, whose identifier `administrators`
    // holds, alive for the call; a group the token does not hold is passed
    // over. No privilege is deleted and no identifier restricts: their
    // lists are empty and null. `restricted` is a live location for the
    // handle the call returns, which has the access `process` has.
    if unsafe {
        CreateRestrictedToken(
            process.as_raw_handle(),
            0,
            1,
            &raw const disable,
            0,
            ptr::null(),
            0,
            ptr::null(),
            &raw mut restricted,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as for `process` above.
    let restricted = unsafe { OwnedHandle::from_raw_handle(restricted) };

    let mut identification: HANDLE = ptr::null_mut();
    // SAFETY: `restricted` is open with `TOKEN_DUPLICATE`. `identification`
    // is a live location for the handle the call returns.
    if unsafe {
        DuplicateToken(
            restricted.as_raw_handle(),
            SecurityIdentification,
            &raw mut identification,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as for `process` above.
    Ok(unsafe { OwnedHandle::from_raw_handle(identification) })
}

/// The process's token as the administrator's anchor asks about it (since
/// the signed approvals step's fourth pull request; `crate::admin_file`):
/// its elevation type, whether it is elevated, whether it holds the
/// Administrators group enabled or for deny only, whether it holds the
/// Hyper-V Administrators group either way, and the name of every
/// privilege it holds, enabled or not.
pub(crate) fn token_facts() -> io::Result<WindowsToken> {
    /// A group's attributes: enabled, and for deny only
    /// (`SE_GROUP_ENABLED`, `SE_GROUP_USE_FOR_DENY_ONLY`, the system's own
    /// values, in a part of the API this crate does not otherwise use).
    const GROUP_ENABLED: u32 = 0x0000_0004;
    const GROUP_DENY_ONLY: u32 = 0x0000_0010;

    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle that is always
    // valid and is never closed. `token` is a live, writable location for
    // the one handle the call returns.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `token` is an open handle that nothing
    // else knows about. `OwnedHandle` takes sole ownership and closes it.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };

    let mut kind: TOKEN_ELEVATION_TYPE = 0;
    query_token(
        &token,
        TokenElevationType,
        (&raw mut kind).cast(),
        size_of::<TOKEN_ELEVATION_TYPE>(),
    )?;
    let elevation_type = match kind {
        kind if kind == TokenElevationTypeDefault => ElevationType::Default,
        kind if kind == TokenElevationTypeFull => ElevationType::Full,
        kind if kind == TokenElevationTypeLimited => ElevationType::Limited,
        other => ElevationType::Other(other),
    };
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    query_token(
        &token,
        TokenElevation,
        (&raw mut elevation).cast(),
        size_of::<TOKEN_ELEVATION>(),
    )?;

    let mut administrators = well_known_sid(WinBuiltinAdministratorsSid)?;
    let mut hyper_v = well_known_sid(WinBuiltinHyperVAdminsSid)?;
    let (mut administrators_enabled, mut administrators_deny_only) = (false, false);
    let mut hyper_v_administrators = false;
    let groups = query_token_variable(&token, TokenGroups)?;
    // SAFETY: the buffer holds what a successful `TokenGroups` query wrote:
    // a `TOKEN_GROUPS` at its start, aligned (the buffer is of `u64`s),
    // whose count and entries `token_entries` checks against the bytes written.
    let entries = unsafe {
        token_entries::<SID_AND_ATTRIBUTES>(
            &groups,
            offset_of!(TOKEN_GROUPS, GroupCount),
            offset_of!(TOKEN_GROUPS, Groups),
        )
    }?;
    for group in entries {
        // SAFETY: each identifier a successful query wrote points into the
        // same buffer, which is alive; `administrators` and `hyper_v` are
        // valid identifiers made above.
        if unsafe { EqualSid(group.Sid, administrators.as_mut_ptr().cast()) } != 0 {
            administrators_enabled |= group.Attributes & GROUP_ENABLED != 0;
            administrators_deny_only |= group.Attributes & GROUP_DENY_ONLY != 0;
        }
        // SAFETY: as above.
        if unsafe { EqualSid(group.Sid, hyper_v.as_mut_ptr().cast()) } != 0 {
            hyper_v_administrators |= group.Attributes & (GROUP_ENABLED | GROUP_DENY_ONLY) != 0;
        }
    }

    let held = query_token_variable(&token, TokenPrivileges)?;
    // SAFETY: as for the groups above, of a `TokenPrivileges` query.
    let held = unsafe {
        token_entries::<LUID_AND_ATTRIBUTES>(
            &held,
            offset_of!(TOKEN_PRIVILEGES, PrivilegeCount),
            offset_of!(TOKEN_PRIVILEGES, Privileges),
        )
    }?;
    let privileges = held
        .iter()
        .map(|entry| privilege_name(&entry.Luid))
        .collect::<io::Result<Vec<String>>>()?;
    Ok(WindowsToken {
        elevation_type,
        elevated: elevation.TokenIsElevated != 0,
        administrators_enabled,
        administrators_deny_only,
        hyper_v_administrators,
        privileges,
    })
}

/// A well-known group of this machine's, as an identifier in a buffer large
/// enough for any.
fn well_known_sid(kind: WELL_KNOWN_SID_TYPE) -> io::Result<[u8; SECURITY_MAX_SID_SIZE as usize]> {
    let mut sid = [0_u8; SECURITY_MAX_SID_SIZE as usize];
    let mut size = SECURITY_MAX_SID_SIZE;
    // SAFETY: `sid` is writable for `size` bytes, its whole length, which
    // is enough for any identifier. The domain is optional and null: the
    // group is the machine's own.
    if unsafe {
        CreateWellKnownSid(
            kind,
            ptr::null_mut(),
            sid.as_mut_ptr().cast(),
            &raw mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(sid)
}

/// The identifiers of a standard user's privileges, in the order of
/// [`STANDARD_USER_PRIVILEGES`]: `winnt.h`'s `SE_CHANGE_NOTIFY_PRIVILEGE`
/// (23), `SE_SHUTDOWN_PRIVILEGE` (19), `SE_UNDOCK_PRIVILEGE` (25),
/// `SE_INC_WORKING_SET_PRIVILEGE` (33) and `SE_TIME_ZONE_PRIVILEGE` (34),
/// each a `LUID` with a high part of 0, fixed on every Windows. Named from
/// here, they cost no call: asking the system for a name goes to its
/// security service, about 2 ms for a token's privileges at every start.
/// A test checks each against the system's own answer.
const STANDARD_USER_PRIVILEGE_IDS: [u32; 5] = [23, 19, 25, 33, 34];

/// The name of the privilege `luid` stands for on this machine, such as
/// `SeChangeNotifyPrivilege`: a standard user's from
/// [`STANDARD_USER_PRIVILEGE_IDS`], any other asked of the system. One
/// that cannot be named is an error, so that the anchor refuses rather than
/// pass what it cannot name.
fn privilege_name(luid: &LUID) -> io::Result<String> {
    let standard = STANDARD_USER_PRIVILEGE_IDS
        .iter()
        .zip(STANDARD_USER_PRIVILEGES)
        .find(|(id, _)| luid.HighPart == 0 && **id == luid.LowPart);
    if let Some((_, name)) = standard {
        return Ok(name.to_owned());
    }
    /// Longer than any privilege's name, in UTF-16 units with its zero.
    const ROOM: u32 = 128;
    let mut name = [0_u16; ROOM as usize];
    let mut length = ROOM;
    // SAFETY: the system's name is null, for this machine; `luid` is a live
    // value; `name` is writable for `length` units, its whole length; and
    // `length` is a live `u32`, which the call sets to the name's length
    // without its zero when it succeeds.
    if unsafe { LookupPrivilegeNameW(ptr::null(), luid, name.as_mut_ptr(), &raw mut length) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let length = usize::try_from(length.min(ROOM)).map_err(io::Error::other)?;
    String::from_utf16(&name[..length])
        .map_err(|_| io::Error::other("a privilege's name did not convert to text"))
}

/// One fixed-size answer about `token` into `out`, which is writable for
/// `bytes` bytes and aligned for what `class` writes.
fn query_token(
    token: &OwnedHandle,
    class: TOKEN_INFORMATION_CLASS,
    out: *mut c_void,
    bytes: usize,
) -> io::Result<()> {
    let bytes = u32::try_from(bytes).map_err(io::Error::other)?;
    let mut written = 0_u32;
    // SAFETY: `token` is open with `TOKEN_QUERY`, the right these queries
    // need. The caller gives `out` writable for `bytes` bytes and aligned
    // for the answer, which for the classes asked is that size. `written`
    // is a live `u32`.
    if unsafe { GetTokenInformation(token.as_raw_handle(), class, out, bytes, &raw mut written) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// An answer of variable size about `token`, in a buffer of `u64`s, so
/// that it is aligned for the pointers it holds, and its length in bytes.
fn query_token_variable(
    token: &OwnedHandle,
    class: TOKEN_INFORMATION_CLASS,
) -> io::Result<(Vec<u64>, usize)> {
    let mut needed = 0_u32;
    // SAFETY: a query with no buffer, which only writes the size it needs
    // into `needed`, a live `u32`; it fails, as it must, for want of room.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            ptr::null_mut(),
            0,
            &raw mut needed,
        )
    };
    let bytes = usize::try_from(needed).map_err(io::Error::other)?;
    if bytes == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0_u64; bytes.div_ceil(size_of::<u64>())];
    let mut written = 0_u32;
    // SAFETY: `buffer` is writable for at least `needed` bytes, and aligned
    // for the structures the classes asked write. `written` is a live
    // `u32`.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            buffer.as_mut_ptr().cast(),
            needed,
            &raw mut written,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let written = usize::try_from(written).map_err(io::Error::other)?;
    Ok((buffer, written.min(bytes)))
}

/// The entries of a counted list a token query wrote: a `u32` count at
/// `count_at` and the entries from `entries_at`, checked to lie within the
/// bytes written.
///
/// # Safety
///
/// `answer` must be what a successful query of a class whose answer has
/// that layout wrote, with entries of type `T`.
unsafe fn token_entries<T>(
    answer: &(Vec<u64>, usize),
    count_at: usize,
    entries_at: usize,
) -> io::Result<&[T]> {
    let (buffer, written) = answer;
    let start = buffer.as_ptr().cast::<u8>();
    if count_at + size_of::<u32>() > *written {
        return Err(io::Error::other(
            "a token's answer is shorter than its count",
        ));
    }
    // SAFETY: the count lies within the bytes written, and the buffer of
    // `u64`s is aligned for a `u32`.
    let count = unsafe { start.add(count_at).cast::<u32>().read() };
    let count = usize::try_from(count).map_err(io::Error::other)?;
    let end = count
        .checked_mul(size_of::<T>())
        .and_then(|bytes| bytes.checked_add(entries_at));
    if end.is_none_or(|end| end > *written) {
        return Err(io::Error::other(
            "a token's answer is shorter than its entries",
        ));
    }
    // SAFETY: the `count` entries lie within the bytes the query wrote,
    // checked above; the buffer is aligned for `T` (at most 8), and the
    // caller guarantees they are entries of type `T`. The slice borrows
    // `answer`, which outlives it.
    Ok(unsafe { std::slice::from_raw_parts(start.add(entries_at).cast::<T>(), count) })
}

/// Reads one entry of an access list.
///
/// # Safety
///
/// `entry` must point to an entry inside a valid access list that stays
/// alive and unchanged for the duration of the call, as `GetAce` returns.
unsafe fn read_entry(entry: *mut c_void, user: &str) -> io::Result<AccessEntry> {
    /// Where the trustee's identifier begins in an allow or a deny entry.
    const IDENTIFIER_AT: usize = offset_of!(ACCESS_ALLOWED_ACE, SidStart);

    // SAFETY: every entry begins with this header, and the caller guarantees
    // the entry is inside a valid list. The read is unaligned because an
    // access list is a byte layout, not a Rust value.
    let header = unsafe { entry.cast::<ACE_HEADER>().read_unaligned() };
    let inherited = u32::from(header.AceFlags) & INHERITED_ACE != 0;
    let kind = match header.AceType {
        ACE_TYPE_ALLOW => AccessKind::Allow,
        ACE_TYPE_DENY => AccessKind::Deny,
        _ => AccessKind::Other,
    };
    let unread = AccessEntry {
        kind: AccessKind::Other,
        trustee: String::new(),
        current_user: false,
        rights: 0,
        inherited,
    };
    let length = usize::from(header.AceSize);
    // An identifier is at least eight bytes. An entry too short to hold one
    // is not read as one.
    if kind == AccessKind::Other || length < IDENTIFIER_AT + 8 {
        return Ok(unread);
    }
    // SAFETY: an allow and a deny entry share this layout, and the entry is
    // `length` bytes, which was just checked to cover the whole structure.
    let body = unsafe { entry.cast::<ACCESS_ALLOWED_ACE>().read_unaligned() };
    // SAFETY: `IDENTIFIER_AT` is inside the entry's `length` bytes, so the
    // result points into the same allocation.
    let identifier: PSID = unsafe { entry.cast::<u8>().add(IDENTIFIER_AT) }.cast();
    // SAFETY: `identifier` points to at least eight readable bytes inside
    // the entry, which is all `IsValidSid` reads before it has checked the
    // identifier's own length field; `GetLengthSid` is called only once the
    // identifier is known to be valid.
    let fits = unsafe {
        IsValidSid(identifier) != 0
            && usize::try_from(GetLengthSid(identifier))
                .is_ok_and(|bytes| bytes <= length - IDENTIFIER_AT)
    };
    if !fits {
        return Ok(unread);
    }
    // SAFETY: `identifier` was just checked to be a valid identifier that
    // lies wholly inside the entry, which the caller keeps alive.
    let trustee = unsafe { identifier_text(identifier) }?;
    Ok(AccessEntry {
        kind,
        current_user: trustee == user,
        trustee,
        rights: body.Mask,
        inherited,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::LookupPrivilegeValueW;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn a_short_path_is_passed_as_it_is() {
        let short = wide(r"C:\work\project\notes.txt");
        assert_eq!(extended_length(short.clone()), short);
    }

    #[test]
    fn a_long_path_gets_the_extended_length_prefix() {
        let long = format!(r"C:\{}\file.txt", "d".repeat(LONG_PATH));
        assert_eq!(extended_length(wide(&long)), wide(&format!(r"\\?\{long}")),);

        let share = format!(r"\\server\share\{}\file.txt", "d".repeat(LONG_PATH));
        assert_eq!(
            extended_length(wide(&share)),
            wide(&format!(r"\\?\UNC\{}", &share[2..])),
        );
    }

    #[test]
    fn a_path_that_has_a_prefix_keeps_it() {
        for prefix in [r"\\?\C:\", r"\\.\pipe\"] {
            let already = format!("{prefix}{}", "d".repeat(LONG_PATH));
            assert_eq!(extended_length(wide(&already)), wide(&already));
        }
    }

    /// What the path resolver's walk reads of each name: a directory, a
    /// file, a name that is not there, and a link, whose own attributes are
    /// read and not those of what it leads to.
    #[test]
    fn a_names_attributes_say_whether_it_is_a_directory_or_a_reparse_point() {
        let dir = std::env::temp_dir().join(format!("cineris-attributes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        std::fs::write(dir.join("file.txt"), "x").unwrap();

        let folder = attributes(&dir.join("folder")).unwrap();
        assert!(folder.is_directory() && !folder.is_reparse_point());
        let file = attributes(&dir.join("file.txt")).unwrap();
        assert!(!file.is_directory() && !file.is_reparse_point());
        let missing = attributes(&dir.join("missing").join("file.txt")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound, "{missing}");
        let missing = attributes(&dir.join("missing.txt")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound, "{missing}");

        // A link to the folder: its own attributes, a reparse point. CI's
        // runners may make one; a machine without the right is not asked
        // to.
        let link = dir.join("link");
        match std::os::windows::fs::symlink_dir(dir.join("folder"), &link) {
            Ok(()) => {
                let link = attributes(&link).unwrap();
                assert!(link.is_reparse_point() && link.is_directory());
            }
            Err(error) => assert!(
                std::env::var_os("CI").is_none(),
                "a link could not be made on CI: {error}"
            ),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The attributes are asked only on one of the machine's own fixed
    /// disks: never of a share, a device or a path with no drive, where a
    /// network client may answer from what it kept.
    #[test]
    fn only_a_path_on_a_fixed_disk_has_its_attributes_read() {
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
        for fixed in [format!("{system}\\"), format!("\\\\?\\{system}\\Windows")] {
            assert!(on_a_fixed_disk(Path::new(&fixed)), "{fixed}");
        }
        for not in [
            r"\\server\share\file.txt",
            r"\\?\UNC\server\share\file.txt",
            r"\\.\NUL",
            r"\\?\Volume{00000000-0000-0000-0000-000000000000}\file.txt",
            r"relative\file.txt",
            r"C:relative.txt",
            "",
        ] {
            assert!(!on_a_fixed_disk(Path::new(not)), "{not}");
        }
    }

    #[test]
    fn the_current_user_is_an_identifier_and_is_read_once() {
        let first = current_user().unwrap();
        assert!(first.starts_with("S-1-"), "{first}");
        assert!(std::ptr::eq(first, current_user().unwrap()));
    }

    #[test]
    fn owner_only_means_one_owner_no_inheritance_and_only_allow_entries_for_the_user() {
        let user = |kind, current_user, inherited| AccessEntry {
            kind,
            trustee: "S-1-5-21-1-2-3-1001".to_owned(),
            current_user,
            rights: FULL_CONTROL,
            inherited,
        };
        let private = AccessList {
            owner: "S-1-5-21-1-2-3-1001".to_owned(),
            owned_by_current_user: true,
            inherits: false,
            unrestricted: false,
            entries: vec![user(AccessKind::Allow, true, false)],
        };
        assert!(private.is_owner_only());

        let not_private = [
            AccessList {
                owned_by_current_user: false,
                ..private.clone()
            },
            AccessList {
                inherits: true,
                ..private.clone()
            },
            AccessList {
                unrestricted: true,
                entries: Vec::new(),
                ..private.clone()
            },
            AccessList {
                entries: Vec::new(),
                ..private.clone()
            },
            AccessList {
                entries: vec![
                    user(AccessKind::Allow, true, false),
                    user(AccessKind::Allow, false, false),
                ],
                ..private.clone()
            },
            AccessList {
                entries: vec![
                    user(AccessKind::Allow, true, false),
                    user(AccessKind::Deny, true, false),
                ],
                ..private.clone()
            },
            AccessList {
                entries: vec![user(AccessKind::Allow, true, true)],
                ..private.clone()
            },
            AccessList {
                entries: vec![user(AccessKind::Other, false, false)],
                ..private.clone()
            },
        ];
        for list in not_private {
            assert!(!list.is_owner_only(), "{list:?}");
        }
    }

    /// Each standard user's privilege is named from the identifier this
    /// system gives its name, so that a wrong constant can never name
    /// another privilege (debugging another's process, say) as one of a
    /// standard user's; and any other is still asked of the system.
    #[test]
    fn a_standard_users_privileges_are_named_by_the_systems_own_identifiers() {
        for (id, name) in STANDARD_USER_PRIVILEGE_IDS
            .iter()
            .zip(STANDARD_USER_PRIVILEGES)
        {
            let named: Vec<u16> = name.encode_utf16().chain([0]).collect();
            let mut luid = LUID {
                LowPart: 0,
                HighPart: 0,
            };
            // SAFETY: the system's name is null, for this machine; `named`
            // ends with a zero; `luid` is a live value the call writes.
            let found =
                unsafe { LookupPrivilegeValueW(ptr::null(), named.as_ptr(), &raw mut luid) };
            assert_ne!(found, 0, "{name}: {}", io::Error::last_os_error());
            assert_eq!((luid.LowPart, luid.HighPart), (*id, 0), "{name}");
            assert_eq!(privilege_name(&luid).unwrap(), name);
        }
        let debugging = LUID {
            LowPart: 20,
            HighPart: 0,
        };
        assert_eq!(privilege_name(&debugging).unwrap(), "SeDebugPrivilege");
    }

    /// A file of the user's is refused by the administrator's check as it
    /// is read (`admin_file::read`), as on Linux. The test gives the file
    /// it made to the user it runs as, since on a hosted runner, which runs
    /// as an administrator, the files it makes are the administrators'.
    #[test]
    fn a_file_of_the_users_is_refused_by_the_administrators_check() {
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSidToSidW, SetNamedSecurityInfoW,
        };
        let dir = std::env::temp_dir().join(format!(
            "cineris-users-file-{}-{:016x}",
            std::process::id(),
            std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), 0u8,),
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        std::fs::write(&file, "mine").unwrap();
        let user: Vec<u16> = current_user().unwrap().encode_utf16().chain([0]).collect();
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: `user` ends with a zero; `sid` is a live pointer the call
        // sets to an identifier it allocates, held below to be freed.
        let converted = unsafe { ConvertStringSidToSidW(user.as_ptr(), &raw mut sid) };
        assert_ne!(converted, 0, "{}", io::Error::last_os_error());
        let sid = LocalMemory(sid);
        let name: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `name` ends with a zero; `sid` is the valid identifier
        // made above, alive for the call; no group or list is given.
        let status = unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                sid.0,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
            )
        };
        assert_eq!(status, ERROR_SUCCESS, "the file's owner was not set");
        let read = crate::admin_file::read(&file);
        let _ = std::fs::remove_dir_all(&dir);
        match read {
            Err(crate::admin_file::AdminFileError::NotAdministrators { why, .. }) => {
                assert!(!why.is_empty());
            }
            other => panic!("the user's file was not refused: {other:?}"),
        }
    }
}
