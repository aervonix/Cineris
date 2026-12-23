//! Small shared primitives that every other crate leans on
//! (`docs/architecture/01-workspace.md`).
//!
//! | Module | What it gives |
//! |---|---|
//! | [`error`] | [`ErrorKind`], the closed set that drives retries, exit codes and the protocol's error kind, and [`Classified`], by which an error says which kind it is. |
//! | [`secret`] | [`Secret`], a credential that cannot be printed or serialised. |
//! | [`secret_buf`] | [`SecretBuf`], a key being typed: fixed capacity, written over with zeros when dropped, as a best effort (since step 25); [`Password`], the approvals password, which is one (since the signed approvals). |
//! | [`time`], [`clock`] | [`UtcTime`] and its RFC 3339 form; the [`Clock`] trait, the system clock and the [`FakeClock`]. |
//! | [`rng`] | The [`Rng`] trait, the system generator and the [`SeededRng`]. |
//! | [`id`] | [`IdGenerator`] for unique, time-ordered ids and [`IdCounter`] for counted ones. |
//! | [`cancel`] | [`CancelToken`], the tree of cancellation tokens. |
//! | [`path`] | [`AbsPath`], [`RelPath`] and [`PathResolver`]: paths read, checked and resolved by one set of rules, with the Windows rules. |
//! | [`text`] | Width in terminal columns, wrapping and truncation, by grapheme cluster. |
//! | [`visible`](mod@visible) | [`visible()`]: text from the workspace as the model and a client are shown it, every character that would act unseen (a line break, a bidirectional control, a tag character) written as an escape. |
//! | [`atomic`] | [`write_atomic`]: replace a file's content in one step. |
//! | [`mode`] | [`FileMode`]: a file's permission bits, as a rewind that makes the file again puts them back (since the step 25 fixes). |
//! | [`nofollow`] | [`open_regular`]: open a regular file without following a link and without waiting on a FIFO. |
//! | [`hash`] | [`ContentHash`]: the hash a piece of content is known by. |
//! | [`hook`] | [`hook::point`]: a place in library code where a test can make the thread stop, and with the `test-hooks` feature the `Hold` that does it. Nothing at all without the feature. |
//! | [`private`] | Files and directories that only the current user can open, on Linux and on Windows. |
//! | [`framing`] | The newline-delimited JSON reader and writer of the RPC protocol. |
//! | [`json`] | Which JSON values from outside the harness keeps, and how it reads them back. |
//! | [`watch`] | [`WatchList`]: the modification-time check behind hot-reload. |
//! | [`zone`] | [`Zone`] and [`LocalDate`]: the local date at a moment, for the usage view's days. |
//! | [`admin_file`] | [`admin_file::read`]: a file's bytes only when no one but an administrator can change it, the managed configuration's check (moved here in the signed approvals step's fourth pull request); on Windows, the facts of the process's token the administrator's anchor asks. |
//! | [`start`] | [`start::spawn`] and [`start::pipe`]: the harness's one way to start a process and make a pipe, which on Windows starts it with the user's own default list while the harness's is closed (since the signed approvals' part "the default list"). |
//! | [`program_data`] | Windows only: the folder of every user's program data (`C:\ProgramData`), as the system records it and not as a variable says (since the signed approvals step). |
//!
//! # Blocking and async
//!
//! This crate has no async runtime. The modules that touch the file system
//! ([`path`]'s resolver, [`atomic`], [`nofollow`], [`private`], [`watch`]) block, and async callers
//! run them on the blocking pool. [`CancelToken`] is built on the standard
//! library's wakers and works under any runtime. [`framing`] has a decoder
//! that does no I/O at all, so one implementation serves pipes, sockets and
//! tests.
//!
//! # Fakes
//!
//! [`FakeClock`] and [`SeededRng`] live here, beside the traits they
//! implement, as ordinary public types: this crate's own tests need them,
//! and it cannot depend on the test kit, which depends on it. Other crates'
//! tests reach them through `cineris-testkit`.
//!
//! # Unsafe code
//!
//! Four modules of this crate may use `unsafe`, all on Windows only:
//! `private::windows`, which sets access lists through the Windows API,
//! reads the reparse tag and the identity of an open file for [`nofollow`],
//! and a name's attributes and whether its drive is a fixed disk for the
//! path resolver's walk
//! (`docs/decisions/0029-owner-only-files-on-windows.md`), and asks
//! Windows's own access check what the user may do to a file (since the
//! signed approvals step), and reads the process's token's elevation,
//! groups and privileges for the administrator's anchor
//! (`admin_file::windows_token`, since that step's fourth pull request;
//! the check of an administrator's file, [`admin_file`], moved from
//! `cineris-config` then, uses no `unsafe` of its own); `zone::windows`, which reads the system's time
//! zone, which only that API can give; and, since the signed approvals
//! step, `program_data::windows`, which reads the program data folder as
//! the system records it; and, since the signed approvals' part "the
//! default list", `start::windows`, which closes the token's default list,
//! impersonates a duplicate of the token around a start and lets a
//! suspended process run. Everywhere else in the crate the workspace's
//! `unsafe_code = "deny"` holds.

pub mod address;
pub mod admin_file;
pub mod atomic;
pub mod cancel;
pub mod child_env;
pub mod clock;
pub mod error;
pub mod framing;
pub mod git;
pub mod hash;
pub mod hook;
pub mod id;
pub mod json;
pub mod log;
pub mod mode;
pub mod nofollow;
pub mod path;
pub mod private;
pub mod program;
pub mod program_data;
pub mod redact;
pub mod rng;
pub mod secret;
pub mod secret_buf;
pub mod start;
pub mod text;
pub mod time;
pub mod timer;
pub mod visible;
pub mod watch;
pub mod zone;

#[cfg(test)]
mod cases;
mod sync;

pub use atomic::{AtomicWriteError, AtomicWriteOptions, write_atomic};
pub use cancel::CancelToken;
pub use clock::{Clock, FakeClock, SharedClock, SystemClock};
pub use error::{Classified, ErrorKind, Retry};
pub use framing::{FrameDecoder, FrameError, FrameReader, FrameWriter, StreamError};
pub use git::{GIT_ENV, GIT_HARDENING};
pub use hash::{ContentHash, ContentHasher};
pub use id::{IdCounter, IdGenerator};
pub use mode::FileMode;
pub use nofollow::{FileIdentity, OpenError, open_regular};
pub use path::{
    AbsPath, PathError, PathOptions, PathResolver, PathStyle, RelPath, ResolvedPath,
    location_within, same_location, strip_location_prefix,
};
pub use redact::SecretFilter;
pub use rng::{Rng, SeededRng, SystemRng};
pub use secret::Secret;
pub use secret_buf::{Password, SecretBuf};
pub use time::{TimeError, UtcTime};
pub use timer::{SharedTimer, Sleep, Timer};
pub use visible::{
    acts_unseen, in_code, one_line, selectors_escaped, unescape, visible, visible_counted,
    visible_keeping, visible_keeping_after, visible_to_the_model,
};
pub use watch::{FileStamp, TimedStamp, UNSETTLED_WINDOW, WatchList, is_unsettled};
pub use zone::{LocalDate, Zone};
