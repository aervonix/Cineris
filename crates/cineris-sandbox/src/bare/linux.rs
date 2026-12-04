//! The Linux half of [`super`]: the descriptors and the address space a
//! bare child starts with, and the filter it sheds into.

#![allow(
    unsafe_code,
    reason = "decision 0030: marking descriptors, limits, closing descriptors and the \
              process's own flags are only reachable through system calls; cineris-sandbox \
              is where such calls live"
)]

use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

/// `CLOSE_RANGE_CLOEXEC`: mark, do not close.
const MARK_ONLY: libc::c_uint = 1 << 2;

/// The highest descriptor the fallbacks below go to, on a kernel without
/// `close_range`: past it, a descriptor is not looked for.
const HIGHEST_FD: libc::c_int = 65_536;

/// Sets what `command` is started with beyond what the caller sets: every
/// descriptor above the standard three marked to close as it starts, and
/// its address space held to `address_space` bytes. If either cannot be
/// done, the start fails.
pub(super) fn prepare(command: &mut Command, address_space: u64) {
    // SAFETY: the closure runs in the child between `fork` and `exec`,
    // where the process has one thread and may call only what POSIX lists
    // as async-signal-safe. It makes bare system calls (`close_range`,
    // `fcntl`, `setrlimit`, `getrlimit`) on integers and a local structure,
    // and builds its error from `errno` without allocating. It touches no
    // lock and no memory of the parent's.
    unsafe {
        command.pre_exec(move || {
            mark_descriptors();
            let limit = libc::rlimit {
                rlim_cur: address_space,
                rlim_max: address_space,
            };
            if libc::setrlimit(libc::RLIMIT_AS, &raw const limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Marks every descriptor above the standard three to close when the
/// child starts. It marks and closes nothing: the standard library's
/// descriptor that reports a failed start, and the guard's pipe, are used
/// after this and close at the start anyway.
///
/// # Safety
///
/// Async-signal-safe: bare system calls on integers.
unsafe fn mark_descriptors() {
    // SAFETY: the call takes three integers and touches no memory.
    let marked = unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, MARK_ONLY) };
    if marked == 0 {
        return;
    }
    // A kernel older than 5.11: one at a time.
    for fd in 3..highest() {
        // SAFETY: the call takes integers; on a descriptor that is not
        // open it fails, and nothing changes.
        unsafe {
            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
    }
}

/// The highest descriptor a fallback goes to: this process's limit, or
/// [`HIGHEST_FD`] if that is lower or unknown.
fn highest() -> libc::c_int {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: the call writes the structure, which lives for the call.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) } != 0 {
        return HIGHEST_FD;
    }
    libc::c_int::try_from(limit.rlim_cur)
        .unwrap_or(HIGHEST_FD)
        .min(HIGHEST_FD)
}

/// Sheds everything the module's documentation lists, or says what could
/// not be shed.
pub(super) fn shed() -> Result<(), String> {
    close_descriptors()?;
    for (resource, value, name) in [
        (libc::RLIMIT_NOFILE, super::MAX_FILES, "descriptors"),
        (libc::RLIMIT_CORE, 0, "core files"),
    ] {
        let limit = libc::rlimit {
            rlim_cur: value,
            rlim_max: value,
        };
        // SAFETY: the call reads the structure, which lives for the call.
        if unsafe { libc::setrlimit(resource, &raw const limit) } != 0 {
            return Err(format!(
                "the limit on {name} could not be set: {}",
                io::Error::last_os_error()
            ));
        }
    }
    // SAFETY: the call takes integers and sets a flag on this process.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(format!(
            "the process could not be kept from gaining privileges: {}",
            io::Error::last_os_error()
        ));
    }
    // SAFETY: the call takes integers and reads a flag of this process.
    if unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) } != 1 {
        return Err("the process is not kept from gaining privileges".to_owned());
    }
    filter::apply()?;
    // SAFETY: the call takes integers and reads this process's mode.
    if unsafe { libc::prctl(libc::PR_GET_SECCOMP, 0, 0, 0, 0) } != 2 {
        return Err("the system-call filter is not in force".to_owned());
    }
    Ok(())
}

/// Closes every descriptor above the standard three. Nothing of this
/// process holds one yet: it is the first thing the child does.
fn close_descriptors() -> Result<(), String> {
    // SAFETY: the call takes three integers and touches no memory.
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } == 0 {
        return Ok(());
    }
    // A kernel older than 5.9: one at a time.
    for fd in 3..highest() {
        // SAFETY: the call takes an integer; on a descriptor that is not
        // open it fails, and nothing changes.
        unsafe {
            libc::close(fd);
        }
    }
    Ok(())
}

#[cfg(feature = "backends")]
mod filter {
    //! The filter itself, with `seccompiler`.

    use std::collections::BTreeMap;

    use seccompiler::{
        BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
        SeccompRule, TargetArch, sock_filter,
    };

    /// `fchmodat2` (Linux 6.6), which not every target of the C library's
    /// declarations names. Calls added since 5.1 have one number on every
    /// architecture.
    const FCHMODAT2: libc::c_long = 452;

    /// `renameat` on arm64.
    #[cfg(target_arch = "aarch64")]
    const RENAMEAT_ARM64: libc::c_long = 38;

    /// What x32 system calls add to a number on x86-64.
    #[cfg(target_arch = "x86_64")]
    const X32: u32 = 0x4000_0000;

    type Rules = BTreeMap<i64, Vec<SeccompRule>>;

    fn text(error: impl std::fmt::Display) -> String {
        error.to_string()
    }

    /// Refused whatever their arguments.
    fn always() -> Vec<libc::c_long> {
        let mut calls = vec![
            // Running a program.
            libc::SYS_execve,
            libc::SYS_execveat,
            // Every socket call.
            libc::SYS_socket,
            libc::SYS_socketpair,
            libc::SYS_connect,
            libc::SYS_bind,
            libc::SYS_listen,
            libc::SYS_accept,
            libc::SYS_accept4,
            libc::SYS_sendto,
            libc::SYS_sendmsg,
            libc::SYS_sendmmsg,
            libc::SYS_recvfrom,
            libc::SYS_recvmsg,
            libc::SYS_recvmmsg,
            libc::SYS_setsockopt,
            libc::SYS_getsockopt,
            libc::SYS_getsockname,
            libc::SYS_getpeername,
            libc::SYS_shutdown,
            // Another process.
            libc::SYS_ptrace,
            libc::SYS_process_vm_readv,
            libc::SYS_process_vm_writev,
            libc::SYS_kcmp,
            libc::SYS_pidfd_open,
            libc::SYS_pidfd_getfd,
            libc::SYS_pidfd_send_signal,
            libc::SYS_tkill,
            // A namespace, and what reaches past the filter or the kernel's
            // own state.
            libc::SYS_unshare,
            libc::SYS_setns,
            libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter,
            libc::SYS_io_uring_register,
            libc::SYS_keyctl,
            libc::SYS_add_key,
            libc::SYS_request_key,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_userfaultfd,
            // Writing a file, or its name, mode, owner, times or attributes.
            libc::SYS_mkdirat,
            libc::SYS_unlinkat,
            libc::SYS_renameat2,
            libc::SYS_linkat,
            libc::SYS_symlinkat,
            libc::SYS_mknodat,
            libc::SYS_fchmod,
            libc::SYS_fchmodat,
            FCHMODAT2,
            libc::SYS_fchown,
            libc::SYS_fchownat,
            libc::SYS_utimensat,
            libc::SYS_truncate,
            libc::SYS_setxattr,
            libc::SYS_lsetxattr,
            libc::SYS_fsetxattr,
            libc::SYS_removexattr,
            libc::SYS_lremovexattr,
            libc::SYS_fremovexattr,
            libc::SYS_name_to_handle_at,
            libc::SYS_open_by_handle_at,
        ];
        // The calls only x86-64 still has, which the others make through
        // the ones above.
        #[cfg(target_arch = "x86_64")]
        calls.extend([
            libc::SYS_renameat,
            libc::SYS_fork,
            libc::SYS_vfork,
            libc::SYS_creat,
            libc::SYS_mkdir,
            libc::SYS_rmdir,
            libc::SYS_unlink,
            libc::SYS_rename,
            libc::SYS_link,
            libc::SYS_symlink,
            libc::SYS_mknod,
            libc::SYS_chmod,
            libc::SYS_chown,
            libc::SYS_lchown,
            libc::SYS_utime,
            libc::SYS_utimes,
            libc::SYS_futimesat,
        ]);
        // `renameat`, which arm64 keeps and the C library's declarations
        // for it do not all name.
        #[cfg(target_arch = "aarch64")]
        calls.push(RENAMEAT_ARM64);
        calls
    }

    fn condition(
        arg: u8,
        len: SeccompCmpArgLen,
        op: SeccompCmpOp,
        value: u64,
    ) -> Result<SeccompCondition, String> {
        SeccompCondition::new(arg, len, op, value).map_err(text)
    }

    fn rule(conditions: Vec<SeccompCondition>) -> Result<SeccompRule, String> {
        SeccompRule::new(conditions).map_err(text)
    }

    fn flag(value: libc::c_int) -> Result<u64, String> {
        u64::try_from(value).map_err(text)
    }

    /// An open, by its flags in argument `arg`, that writes: for writing
    /// or for both, an access mode that is neither (3), for creating, or
    /// for truncating. An anonymous file (`O_TMPFILE`) needs one of the
    /// first two.
    fn opens_to_write(arg: u8) -> Result<Vec<SeccompRule>, String> {
        let mode = SeccompCmpOp::MaskedEq(flag(libc::O_ACCMODE)?);
        let mut rules = Vec::new();
        for access in [libc::O_WRONLY, libc::O_RDWR, libc::O_ACCMODE] {
            rules.push(rule(vec![condition(
                arg,
                SeccompCmpArgLen::Dword,
                mode.clone(),
                flag(access)?,
            )?])?);
        }
        for bit in [libc::O_CREAT, libc::O_TRUNC] {
            rules.push(rule(vec![condition(
                arg,
                SeccompCmpArgLen::Dword,
                SeccompCmpOp::MaskedEq(flag(bit)?),
                flag(bit)?,
            )?])?);
        }
        Ok(rules)
    }

    /// Refused unless argument 0, a process id, is this process's, or one
    /// of `also`.
    fn not_this_process(own: u64, also: &[u64]) -> Result<Vec<SeccompRule>, String> {
        let mut conditions = vec![condition(
            0,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::Ne,
            own,
        )?];
        for other in also {
            conditions.push(condition(
                0,
                SeccompCmpArgLen::Dword,
                SeccompCmpOp::Ne,
                *other,
            )?);
        }
        Ok(vec![rule(conditions)?])
    }

    fn refused() -> Result<Rules, String> {
        let mut rules = Rules::new();
        for call in always() {
            rules.insert(call, Vec::new());
        }
        rules.insert(libc::SYS_openat, opens_to_write(2)?);
        #[cfg(target_arch = "x86_64")]
        rules.insert(libc::SYS_open, opens_to_write(1)?);
        // A new process: `clone` without `CLONE_THREAD`. A thread shares
        // the process, and this filter with it.
        let thread = u64::try_from(libc::CLONE_THREAD).map_err(text)?;
        rules.insert(
            libc::SYS_clone,
            vec![rule(vec![condition(
                0,
                SeccompCmpArgLen::Qword,
                SeccompCmpOp::MaskedEq(thread),
                0,
            )?])?],
        );
        // A signal, or a limit, for any process but this one. `kill`'s 0
        // is this process's own group, which is its tree; `prlimit64`'s 0
        // is this process.
        // SAFETY: `getpid` takes no argument and cannot fail.
        let own = u64::try_from(unsafe { libc::getpid() }).map_err(text)?;
        rules.insert(libc::SYS_kill, not_this_process(own, &[0])?);
        rules.insert(libc::SYS_tgkill, not_this_process(own, &[])?);
        rules.insert(libc::SYS_rt_sigqueueinfo, not_this_process(own, &[])?);
        rules.insert(libc::SYS_rt_tgsigqueueinfo, not_this_process(own, &[])?);
        rules.insert(libc::SYS_prlimit64, not_this_process(own, &[0])?);
        // Pushing characters into a terminal's input.
        let mut terminal = Vec::new();
        for request in [libc::TIOCSTI, libc::TIOCLINUX] {
            terminal.push(rule(vec![condition(
                1,
                SeccompCmpArgLen::Dword,
                SeccompCmpOp::Eq,
                u64::from(u32::try_from(request).map_err(text)?),
            )?])?);
        }
        rules.insert(libc::SYS_ioctl, terminal);
        Ok(rules)
    }

    /// The program that refuses each of `rules` with `errno`, and allows
    /// everything else, for this build's architecture. A call of another
    /// architecture's table kills the process.
    fn program(rules: Rules, errno: libc::c_int) -> Result<BpfProgram, String> {
        let arch = TargetArch::try_from(std::env::consts::ARCH).map_err(text)?;
        let errno = u32::try_from(errno).map_err(text)?;
        SeccompFilter::new(
            rules,
            SeccompAction::Allow,
            SeccompAction::Errno(errno),
            arch,
        )
        .map_err(text)?
        .try_into()
        .map_err(|error: seccompiler::BackendError| error.to_string())
    }

    /// The program that kills the process at any call of the x32 table.
    /// The x32 table is the x86-64 architecture's too, so the filters above
    /// would see its calls under numbers of their own; a build for x86-64
    /// never makes one.
    #[cfg(target_arch = "x86_64")]
    fn no_x32() -> BpfProgram {
        /// `BPF_LD | BPF_W | BPF_ABS`: load the word at an offset.
        const LOAD: u16 = 0x20;
        /// `BPF_JMP | BPF_JGE | BPF_K`: jump if at least a constant.
        const AT_LEAST: u16 = 0x35;
        /// `BPF_RET | BPF_K`: return a constant.
        const RETURN: u16 = 0x06;
        /// The system call's number: the first word of `seccomp_data`.
        const NUMBER: u32 = 0;
        vec![
            sock_filter {
                code: LOAD,
                jt: 0,
                jf: 0,
                k: NUMBER,
            },
            // At least the x32 bit: skip the next instruction, to the kill.
            sock_filter {
                code: AT_LEAST,
                jt: 1,
                jf: 0,
                k: X32,
            },
            sock_filter {
                code: RETURN,
                jt: 0,
                jf: 0,
                k: libc::SECCOMP_RET_ALLOW,
            },
            sock_filter {
                code: RETURN,
                jt: 0,
                jf: 0,
                k: libc::SECCOMP_RET_KILL_PROCESS,
            },
        ]
    }

    /// Loads every filter, on every thread of the process.
    pub(super) fn apply() -> Result<(), String> {
        let mut programs = vec![program(refused()?, libc::EPERM)?];
        // Their flags are in memory a filter cannot read: answered as
        // missing, so that the C library falls back to `clone` and `openat`.
        let mut missing = Rules::new();
        missing.insert(libc::SYS_clone3, Vec::new());
        missing.insert(libc::SYS_openat2, Vec::new());
        programs.push(program(missing, libc::ENOSYS)?);
        #[cfg(target_arch = "x86_64")]
        programs.push(no_x32());
        for program in &programs {
            seccompiler::apply_filter_all_threads(program)
                .map_err(|error| format!("seccomp: {error}"))?;
        }
        Ok(())
    }
}

#[cfg(not(feature = "backends"))]
mod filter {
    /// A build without the sandbox's backends has no filter to shed into,
    /// so a bare child never runs in it.
    pub(super) fn apply() -> Result<(), String> {
        Err("this build of Cineris has no system-call filter".to_owned())
    }
}
