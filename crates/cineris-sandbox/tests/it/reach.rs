//! A helper for the sandbox fixes' tests: one system call that reaches
//! beyond what a confined command owns, made with arguments that are
//! harmless outside the sandbox, so that a test can run it inside and, as
//! its control, outside. It prints `reach: <result>` (`ok`, `EPERM`,
//! `ENOSYS`, or `errno N`) and exits.
//!
//! | Call | Argument | What it asks for |
//! |---|---|---|
//! | `setxattrat`, `removexattrat`, `file_setattr` | | an extended attribute, or the attribute flags as they are, of a file made in the temporary directory, by Linux 6.13's and 6.17's calls |
//! | `number` | `N` | the system call numbered `N`, with no arguments |
//! | `shmget`, `semget`, `msgget` | | a private System V segment, set or queue, removed at once |
//! | `shmat` | `ID` | segment `ID` attached to read |
//! | `nice-process`, `nice-group`, `nice-user` | `ID` | the niceness of process, group or user `ID` set to 19 |
//! | `nice-self` | | this process's niceness set to what it is, by 0 and by its own id |
//! | `thread-affinity` | | a new thread's CPUs set to what they are, by the thread's own id |
//! | `filters` | | the number of seccomp filters this process has (`Seccomp_filters`), printed in place of a result |
//! | `affinity`, `setparam`, `setscheduler`, `setattr` | `PID` | process `PID`'s CPUs, priority, policy and attributes set to the ordinary ones |
//! | `ioprio` | `PID` | process `PID`'s I/O priority set to best effort |
//! | `prlimit-set`, `prlimit-get` | `PID` | process `PID`'s limit on open files set to what it is, or read |
//! | `lease`, `setflags`, `fssetxattr`, `verity` | | a lease on, the attribute flags of, the extended attribute flags of, and fs-verity on a file made in the temporary directory, opened only to read |

use std::io::Write;

/// `FS_IOC_GETFLAGS`, `FS_IOC_SETFLAGS`, `FS_IOC_FSGETXATTR`,
/// `FS_IOC_FSSETXATTR` and `FS_IOC_ENABLE_VERITY`.
const GETFLAGS: libc::c_ulong = 0x8008_6601;
const SETFLAGS: libc::c_ulong = 0x4008_6602;
const FSGETXATTR: libc::c_ulong = 0x801c_581f;
const FSSETXATTR: libc::c_ulong = 0x401c_5820;
const ENABLE_VERITY: libc::c_ulong = 0x4080_6685;

/// Makes a file in the temporary directory, the command's own inside the
/// sandbox, and gives its path as a C string.
fn made_file() -> std::ffi::CString {
    let path = std::env::temp_dir().join(format!("cineris-reach-{}", std::process::id()));
    std::fs::write(&path, b"content\n").expect("a file in the temporary directory");
    std::ffi::CString::new(path.into_os_string().into_encoded_bytes()).expect("a path")
}

#[allow(
    unsafe_code,
    reason = "a test of the sandbox makes the raw system calls its filter refuses"
)]
pub(crate) fn reach(name: &str, rest: &[String]) -> ! {
    let said = |result: libc::c_long| -> String {
        if result < 0 {
            match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::EPERM) => "EPERM".to_owned(),
                Some(libc::ENOSYS) => "ENOSYS".to_owned(),
                Some(code) => format!("errno {code}"),
                None => "error".to_owned(),
            }
        } else {
            "ok".to_owned()
        }
    };
    let id = || -> libc::c_long {
        rest.first()
            .and_then(|value| value.parse().ok())
            .expect("a number after the call's name")
    };
    let pid = || libc::pid_t::try_from(id()).expect("a process id");
    // SAFETY: each call takes integers, or pointers to locals of this
    // function that live for the length of the call, of the sizes the
    // kernel reads for these arguments.
    let verdict = unsafe {
        match name {
            "setxattrat" | "removexattrat" | "file_setattr" => {
                let path = made_file();
                let value = b"x";
                let args: [u64; 2] = [value.as_ptr() as u64, value.len() as u64];
                let result = match name {
                    "setxattrat" => libc::syscall(
                        463,
                        libc::AT_FDCWD,
                        path.as_ptr(),
                        0u32,
                        c"user.cineris".as_ptr(),
                        args.as_ptr(),
                        16usize,
                    ),
                    "removexattrat" => libc::syscall(
                        466,
                        libc::AT_FDCWD,
                        path.as_ptr(),
                        0u32,
                        c"user.cineris".as_ptr(),
                    ),
                    _ => {
                        // `struct file_attr`, read first by `file_getattr`
                        // and set back as it was.
                        let mut attr = [0u64; 3];
                        let size = std::mem::size_of_val(&attr);
                        libc::syscall(
                            468,
                            libc::AT_FDCWD,
                            path.as_ptr(),
                            attr.as_mut_ptr(),
                            size,
                            0u32,
                        );
                        libc::syscall(
                            469,
                            libc::AT_FDCWD,
                            path.as_ptr(),
                            attr.as_ptr(),
                            size,
                            0u32,
                        )
                    }
                };
                let verdict = said(result);
                libc::unlink(path.as_ptr());
                verdict
            }
            "number" => said(libc::syscall(id())),
            "filters" => std::fs::read_to_string("/proc/self/status")
                .expect("this process's status")
                .lines()
                .find_map(|line| line.strip_prefix("Seccomp_filters:"))
                .map_or_else(|| "none".to_owned(), |count| count.trim().to_owned()),
            "thread-affinity" => std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        let mut set: libc::cpu_set_t = std::mem::zeroed();
                        let size = std::mem::size_of::<libc::cpu_set_t>();
                        let thread = libc::gettid();
                        libc::sched_getaffinity(thread, size, &raw mut set);
                        said(libc::c_long::from(libc::sched_setaffinity(
                            thread,
                            size,
                            &raw const set,
                        )))
                    })
                    .join()
                    .expect("the thread ends")
            }),
            "shmget" | "semget" | "msgget" => {
                let made = match name {
                    "shmget" => libc::shmget(libc::IPC_PRIVATE, 4096, libc::IPC_CREAT | 0o600),
                    "semget" => libc::semget(libc::IPC_PRIVATE, 1, libc::IPC_CREAT | 0o600),
                    _ => libc::msgget(libc::IPC_PRIVATE, libc::IPC_CREAT | 0o600),
                };
                let verdict = said(libc::c_long::from(made));
                if made >= 0 {
                    match name {
                        "shmget" => libc::shmctl(made, libc::IPC_RMID, std::ptr::null_mut()),
                        "semget" => libc::semctl(made, 0, libc::IPC_RMID),
                        _ => libc::msgctl(made, libc::IPC_RMID, std::ptr::null_mut()),
                    };
                }
                verdict
            }
            "shmat" => {
                let id = libc::c_int::try_from(id()).expect("a segment's id");
                let at = libc::shmat(id, std::ptr::null(), libc::SHM_RDONLY);
                if at as isize == -1 {
                    said(-1)
                } else {
                    libc::shmdt(at);
                    "ok".to_owned()
                }
            }
            "nice-process" | "nice-group" | "nice-user" => {
                let which = match name {
                    "nice-process" => libc::PRIO_PROCESS,
                    "nice-group" => libc::PRIO_PGRP,
                    _ => libc::PRIO_USER,
                };
                let who = libc::id_t::try_from(id()).expect("an id");
                said(libc::c_long::from(libc::setpriority(which, who, 19)))
            }
            "nice-self" => {
                let now = libc::getpriority(libc::PRIO_PROCESS, 0);
                let by_zero = libc::setpriority(libc::PRIO_PROCESS, 0, now);
                let own = libc::id_t::try_from(libc::getpid()).expect("an id");
                let by_id = libc::setpriority(libc::PRIO_PROCESS, own, now);
                said(libc::c_long::from(by_zero.min(by_id)))
            }
            "affinity" => {
                let mut set: libc::cpu_set_t = std::mem::zeroed();
                let size = std::mem::size_of::<libc::cpu_set_t>();
                libc::sched_getaffinity(0, size, &raw mut set);
                said(libc::c_long::from(libc::sched_setaffinity(
                    pid(),
                    size,
                    &raw const set,
                )))
            }
            "setparam" => {
                let param = libc::sched_param { sched_priority: 0 };
                said(libc::c_long::from(libc::sched_setparam(
                    pid(),
                    &raw const param,
                )))
            }
            "setscheduler" => {
                let param = libc::sched_param { sched_priority: 0 };
                said(libc::c_long::from(libc::sched_setscheduler(
                    pid(),
                    libc::SCHED_OTHER,
                    &raw const param,
                )))
            }
            "setattr" => {
                // `struct sched_attr`, version 0: size, policy, flags, nice,
                // priority, runtime, deadline, period.
                let mut attr = [0u32; 12];
                attr[0] = 48;
                // After the 64-bit flags (words 2 and 3): the niceness.
                attr[4] = 19;
                said(libc::syscall(
                    libc::SYS_sched_setattr,
                    pid(),
                    attr.as_ptr(),
                    0u32,
                ))
            }
            "ioprio" => said(libc::syscall(
                libc::SYS_ioprio_set,
                1, /* IOPRIO_WHO_PROCESS */
                pid(),
                (2 << 13) | 4, /* best effort, level 4 */
            )),
            "prlimit-set" | "prlimit-get" => {
                let mut limit = libc::rlimit64 {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                libc::prlimit64(pid(), libc::RLIMIT_NOFILE, std::ptr::null(), &raw mut limit);
                let result = if name == "prlimit-set" {
                    libc::prlimit64(
                        pid(),
                        libc::RLIMIT_NOFILE,
                        &raw const limit,
                        std::ptr::null_mut(),
                    )
                } else {
                    libc::prlimit64(pid(), libc::RLIMIT_NOFILE, std::ptr::null(), &raw mut limit)
                };
                said(libc::c_long::from(result))
            }
            "lease" | "setflags" | "fssetxattr" | "verity" => {
                let path = made_file();
                let fd = libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
                assert!(fd >= 0, "{}", std::io::Error::last_os_error());
                let result = match name {
                    "lease" => libc::c_long::from(libc::fcntl(fd, libc::F_SETLEASE, libc::F_RDLCK)),
                    "setflags" => {
                        let mut flags: libc::c_long = 0;
                        libc::ioctl(fd, GETFLAGS, &raw mut flags);
                        libc::c_long::from(libc::ioctl(fd, SETFLAGS, &raw const flags))
                    }
                    "fssetxattr" => {
                        let mut attr = [0u8; 28];
                        libc::ioctl(fd, FSGETXATTR, attr.as_mut_ptr());
                        libc::c_long::from(libc::ioctl(fd, FSSETXATTR, attr.as_ptr()))
                    }
                    _ => {
                        // `struct fsverity_enable_arg`: version 1, SHA-256,
                        // 4 KiB blocks, no salt, no signature.
                        let mut arg = [0u32; 32];
                        arg[0] = 1;
                        arg[1] = 1;
                        arg[2] = 4096;
                        libc::c_long::from(libc::ioctl(fd, ENABLE_VERITY, arg.as_ptr()))
                    }
                };
                let verdict = said(result);
                libc::close(fd);
                libc::unlink(path.as_ptr());
                verdict
            }
            other => panic!("no such call: {other}"),
        }
    };
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "\nreach: {verdict}");
    let _ = out.flush();
    #[expect(clippy::exit, reason = "a helper ends with its verdict")]
    std::process::exit(0);
}
