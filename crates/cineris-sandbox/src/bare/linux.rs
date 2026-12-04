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
    //! The filter itself, with `seccompiler`: a list of what the child may
    //! still call, and `EPERM` for everything else. What is on it is what
    //! the standard library, the C library (glibc or musl) and a
    //! current-thread runtime need to run code on threads of the process,
    //! read the standard input and write the standard output: nothing that
    //! names a file, makes a descriptor or reaches another process.

    use std::collections::BTreeMap;

    use seccompiler::{
        BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
        SeccompRule, TargetArch, sock_filter,
    };

    /// What x32 system calls add to a number on x86-64.
    #[cfg(target_arch = "x86_64")]
    const X32: u32 = 0x4000_0000;

    type Rules = BTreeMap<i64, Vec<SeccompRule>>;

    fn text(error: impl std::fmt::Display) -> String {
        error.to_string()
    }

    /// Allowed whatever their arguments: none names a file or a process,
    /// and the only descriptors they take are the three it has.
    fn always() -> Vec<libc::c_long> {
        vec![
            // Its own memory.
            libc::SYS_brk,
            libc::SYS_mmap,
            libc::SYS_munmap,
            libc::SYS_mprotect,
            libc::SYS_mremap,
            libc::SYS_madvise,
            // Waiting, and a thread's start and end.
            libc::SYS_futex,
            libc::SYS_set_robust_list,
            libc::SYS_rseq,
            libc::SYS_sigaltstack,
            libc::SYS_sched_yield,
            // Its own signal handlers and mask.
            libc::SYS_rt_sigaction,
            libc::SYS_rt_sigprocmask,
            libc::SYS_rt_sigreturn,
            libc::SYS_restart_syscall,
            // Randomness, the time, and waiting for it.
            libc::SYS_getrandom,
            libc::SYS_clock_gettime,
            libc::SYS_clock_getres,
            libc::SYS_clock_nanosleep,
            libc::SYS_nanosleep,
            libc::SYS_gettimeofday,
            libc::SYS_gettid,
            libc::SYS_getpid,
            // The descriptors it has: its three standard streams.
            libc::SYS_read,
            libc::SYS_readv,
            libc::SYS_write,
            libc::SYS_writev,
            // No `fstat`: the C libraries ask with `newfstatat` or `statx`
            // (an empty path and `AT_EMPTY_PATH`), which take a path a
            // filter cannot read, and are refused; nothing the child runs
            // needs a descriptor's metadata.
            libc::SYS_close,
            libc::SYS_lseek,
            libc::SYS_exit,
            libc::SYS_exit_group,
            // Allowed here only so that the filter loaded before this one
            // decides it: that one answers it as missing (`ENOSYS`), and
            // the C library then makes its threads with `clone`, whose
            // flags this one reads. An `EPERM` from here would win over
            // that answer and fail every new thread.
            libc::SYS_clone3,
        ]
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

    fn number(value: impl TryInto<u64, Error: std::fmt::Display>) -> Result<u64, String> {
        value.try_into().map_err(text)
    }

    /// Allowed when the 32-bit argument `arg` is one of `values`, with
    /// `also` holding as well.
    fn one_of(
        arg: u8,
        values: &[u64],
        also: &[SeccompCondition],
    ) -> Result<Vec<SeccompRule>, String> {
        values
            .iter()
            .map(|value| {
                let mut conditions = vec![condition(
                    arg,
                    SeccompCmpArgLen::Dword,
                    SeccompCmpOp::Eq,
                    *value,
                )?];
                conditions.extend(also.iter().cloned());
                rule(conditions)
            })
            .collect()
    }

    fn allowed() -> Result<Rules, String> {
        let mut rules = Rules::new();
        for call in always() {
            rules.insert(call, Vec::new());
        }
        // A thread: `clone` with `CLONE_THREAD`. A thread shares the
        // process, and this filter with it; a new process is refused.
        let thread = number(libc::CLONE_THREAD)?;
        rules.insert(
            libc::SYS_clone,
            vec![rule(vec![condition(
                0,
                SeccompCmpArgLen::Qword,
                SeccompCmpOp::MaskedEq(thread),
                thread,
            )?])?],
        );
        // A signal to itself alone: the C library's `abort` sends one.
        // `kill`'s 0 would be its process group, and `tkill`'s first
        // argument is a thread's id, which is the process's own only for
        // its first thread.
        // SAFETY: `getpid` takes no argument and cannot fail.
        let own = number(unsafe { libc::getpid() })?;
        for call in [libc::SYS_kill, libc::SYS_tgkill, libc::SYS_tkill] {
            rules.insert(call, one_of(0, &[own], &[])?);
        }
        // Its own processors, which the standard library asks for; 0 is
        // itself.
        rules.insert(libc::SYS_sched_getaffinity, one_of(0, &[0, own], &[])?);
        // Its own limits, read and never set: no new limit (argument 2).
        let read_only = condition(2, SeccompCmpArgLen::Qword, SeccompCmpOp::Eq, 0)?;
        rules.insert(libc::SYS_prlimit64, one_of(0, &[0, own], &[read_only])?);
        // A thread's name, and the read-backs `shed` checks with.
        let options = [
            libc::PR_SET_NAME,
            libc::PR_GET_NAME,
            libc::PR_GET_NO_NEW_PRIVS,
            libc::PR_GET_SECCOMP,
        ]
        .map(number)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
        rules.insert(libc::SYS_prctl, one_of(0, &options, &[])?);
        // A descriptor's close-on-exec mark and its status, read. Never an
        // owner for its signals (`F_SETOWN`, `F_SETOWN_EX`), the signal
        // (`F_SETSIG`), `O_ASYNC` (`F_SETFL`), a lease or a lock: each of
        // those either signals another process or reaches past this one.
        let commands = [libc::F_GETFD, libc::F_SETFD, libc::F_GETFL]
            .map(number)
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        rules.insert(libc::SYS_fcntl, one_of(1, &commands, &[])?);
        // Whether a stream is a terminal (glibc asks with `TCGETS`, musl
        // with `TIOCGWINSZ`), and a descriptor's own flags. Never
        // `FIOSETOWN`, `SIOCSPGRP` or `FIOASYNC`, which signal another
        // process as `F_SETOWN` does, nor a file's flags or a terminal's
        // input. The request is 32 bits wide in the kernel.
        let requests = [
            libc::TCGETS,
            libc::TIOCGWINSZ,
            libc::FIOCLEX,
            libc::FIONCLEX,
            libc::FIONBIO,
        ]
        .map(|request| u32::try_from(request).map(u64::from).map_err(text))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
        rules.insert(libc::SYS_ioctl, one_of(1, &requests, &[])?);
        Ok(rules)
    }

    /// The program that answers `matched` to each of `rules` and
    /// `otherwise` to every other call, for this build's architecture. A
    /// call of another architecture's table kills the process.
    fn program(
        rules: Rules,
        otherwise: SeccompAction,
        matched: SeccompAction,
    ) -> Result<BpfProgram, String> {
        let arch = TargetArch::try_from(std::env::consts::ARCH).map_err(text)?;
        SeccompFilter::new(rules, otherwise, matched, arch)
            .map_err(text)?
            .try_into()
            .map_err(|error: seccompiler::BackendError| error.to_string())
    }

    fn refuse(errno: libc::c_int) -> Result<SeccompAction, String> {
        Ok(SeccompAction::Errno(u32::try_from(errno).map_err(text)?))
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

    /// Loads every filter, on every thread of the process. The list of
    /// what it may call goes last, because it refuses `seccomp` itself:
    /// nothing can be loaded after it. Where two filters answer one call
    /// with an error, the kernel gives the error of the one loaded last.
    pub(super) fn apply() -> Result<(), String> {
        let mut programs = Vec::new();
        #[cfg(target_arch = "x86_64")]
        programs.push(no_x32());
        // `clone3`'s flags are in memory a filter cannot read: answered as
        // missing, so that the C library falls back to `clone`.
        let mut missing = Rules::new();
        missing.insert(libc::SYS_clone3, Vec::new());
        programs.push(program(
            missing,
            SeccompAction::Allow,
            refuse(libc::ENOSYS)?,
        )?);
        programs.push(program(
            allowed()?,
            refuse(libc::EPERM)?,
            SeccompAction::Allow,
        )?);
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
