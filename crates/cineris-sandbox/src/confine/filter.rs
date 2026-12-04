//! The seccomp filters: what Landlock does not cover
//! (`docs/decisions/0032-what-the-linux-sandbox-needs.md`).
//!
//! Four filters, each loaded on top of the last:
//!
//! - **The main filter** refuses, with `EPERM`, the calls and the uses of a
//!   call listed in [`main`]: a deny-list of the calls whose numbers are at
//!   most [`CEILING`].
//! - **The ceiling** answers every call whose number is above [`CEILING`],
//!   the highest the list was reviewed against, unless [`ABOVE_CEILING`]
//!   names it, with `ENOSYS`, as a kernel without the call would: a call a
//!   newer kernel adds fails closed until it is reviewed, where a deny-list
//!   alone would let it through (the sandbox fixes, finding 2: `setxattrat`
//!   and its kin went round the refusal of the older calls). `ENOSYS`, not
//!   `EPERM`, because a C library or a runtime falls back to an older call
//!   only on `ENOSYS`, and that call the main filter judges: Docker's
//!   profile answered `EPERM` for `clone3` and `faccessat2`, and images
//!   with glibc 2.33 and 2.34 broke under it (the full review of the
//!   sandbox fixes).
//! - **`clone3`** is answered with `ENOSYS`, because its flags are in memory
//!   a filter cannot read: the C library then falls back to `clone`, whose
//!   flags the main filter can.
//! - **`setsid`** is answered as done without doing it: every process the
//!   command starts stays in its session, which the tree kills whole
//!   (`tree::unix::kill_session`), so nothing it started writes the
//!   workspace after the look at protected paths that follows the command.
//!   `setpgid` stays: `timeout` and every tool that signals its child's
//!   group need it.
//!
//! A 32-bit system call kills the process (the filters are for the build's
//! own architecture), and on x86-64 the x32 form of each refused call is
//! refused too.

use std::collections::BTreeMap;

use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch, sock_filter,
};

use crate::policy::{Network, Policy, SysvIpc};

/// The highest system call number the main filter's list was reviewed
/// against: `rseq_slice_yield`, the last of Linux 7.0's table (its UAPI
/// header, `asm/unistd_64.h`; since 424 every architecture numbers a new
/// call alike). Every call from 424 up was looked at in the sandbox fixes
/// (2026-12): those that change what is outside the sandbox are refused
/// in [`main`] (`setxattrat`, `removexattrat`, `file_setattr`), the rest
/// need a capability the command does not have (the mount calls, `listns`
/// for another namespace), act on the caller alone (`futex_*`, `rseq_*`,
/// `mseal`, `map_shadow_stack`, the Landlock calls), or reach another
/// process only as tracing would, which Landlock keeps inside the sandbox
/// (`pidfd_getfd`, `process_madvise`). When a kernel adds calls, review
/// them, refuse what must be, and raise this.
pub(super) const CEILING: u32 = 471;

/// Calls above [`CEILING`] that are allowed all the same: none yet.
const ABOVE_CEILING: &[u32] = &[];

/// `setxattrat` (Linux 6.13): an extended attribute set through a
/// directory's descriptor, a POSIX access-control list among them.
const SYS_SETXATTRAT: i64 = 463;
/// `removexattrat` (Linux 6.13).
const SYS_REMOVEXATTRAT: i64 = 466;
/// `file_setattr` (Linux 6.17): a file's attribute flags and project, as
/// `FS_IOC_FSSETXATTR` sets them.
const SYS_FILE_SETATTR: i64 = 469;

/// What x32 system calls add to a number on x86-64.
const X32: i64 = 0x4000_0000;

/// `ioctl`'s number in the x32 table, which is not the x86-64 one.
const X32_IOCTL: i64 = 514;

/// The x32 table's own calls, which are numbered past the shared ones:
/// they are x32's forms of calls that take pointers, below the ceiling in
/// x86-64's table, and allowed as those are.
const X32_OWN: std::ops::RangeInclusive<u32> = 512..=547;

/// The flag of `clone` and `unshare` that makes a user namespace.
const NEW_USER: u64 = libc::CLONE_NEWUSER as u64;

/// `ioctl` requests that change a file's attributes through a descriptor
/// opened only to read it, which Landlock does not govern (its ioctl right
/// covers devices only): the attribute flags, the extended attribute flags
/// and project, the generation number, and fs-verity, which leaves a file
/// unwritable for good. Each in its 64-bit and 32-bit size: an x32 process
/// reaches the 32-bit one.
const FILE_ATTRIBUTE_IOCTLS: [u32; 9] = [
    0x4008_6602, // FS_IOC_SETFLAGS
    0x4004_6602, // FS_IOC32_SETFLAGS
    0x401c_5820, // FS_IOC_FSSETXATTR
    0x4080_6685, // FS_IOC_ENABLE_VERITY
    0x4008_7602, // FS_IOC_SETVERSION
    0x4004_7602, // FS_IOC32_SETVERSION
    0x4008_6604, // EXT4_IOC_SETVERSION, which ext4 takes as FS_IOC_SETVERSION
    0x4004_6604, // EXT4_IOC32_SETVERSION
    0x0000_6609, // EXT4_IOC_MIGRATE, a file's mapping changed to extents for good
];

/// `ioctl` requests that make or remove a directory entry, change a
/// subvolume, a directory's encryption or the file system's keys, or
/// rewrite a file's extents, through a descriptor opened only to read,
/// outside the hooks Landlock judges by: btrfs makes a subvolume or a
/// snapshot with a check of the user's rights alone (`btrfs_mksubvol`), so
/// a confined command could put one outside the write roots on btrfs;
/// removing an fscrypt key the user alone added locks their encrypted
/// directories; a defragmentation unshares a snapshot's extents, which can
/// fill the disk. Reasoned from the kernel's source in the full review of
/// the sandbox fixes and its round, not yet seen on a btrfs volume
/// (`docs/outstanding/btrfs-subvolumes-made-from-the-sandbox.md`). Each
/// argument is the same size in 32 and 64 bits but set-received's.
const ENTRY_IOCTLS: [u32; 14] = [
    0x5000_9401, // BTRFS_IOC_SNAP_CREATE
    0x5000_940e, // BTRFS_IOC_SUBVOL_CREATE
    0x5000_940f, // BTRFS_IOC_SNAP_DESTROY
    0x5000_9417, // BTRFS_IOC_SNAP_CREATE_V2
    0x5000_9418, // BTRFS_IOC_SUBVOL_CREATE_V2
    0x5000_943f, // BTRFS_IOC_SNAP_DESTROY_V2
    0x4008_941a, // BTRFS_IOC_SUBVOL_SETFLAGS
    0xc0c8_9425, // BTRFS_IOC_SET_RECEIVED_SUBVOL
    0xc0c0_9425, // BTRFS_IOC_SET_RECEIVED_SUBVOL_32
    0x800c_6613, // FS_IOC_SET_ENCRYPTION_POLICY
    0xc050_6617, // FS_IOC_ADD_ENCRYPTION_KEY
    0xc040_6618, // FS_IOC_REMOVE_ENCRYPTION_KEY
    0x5000_9402, // BTRFS_IOC_DEFRAG
    0x4030_9410, // BTRFS_IOC_DEFRAG_RANGE
];

/// `setpriority`'s and `ioprio_set`'s ways of naming whom they change.
const PRIO_PROCESS: u64 = 0;
const PRIO_PGRP: u64 = 1;
const PRIO_USER: u64 = 2;
const IOPRIO_WHO_PROCESS: u64 = 1;
const IOPRIO_WHO_PGRP: u64 = 2;
const IOPRIO_WHO_USER: u64 = 3;

/// System V shared memory, message queues and semaphores. No architecture
/// the filter is built for has the `ipc` call that multiplexes them
/// (32-bit x86 does, and its calls kill the process).
const SYSV_IPC: [libc::c_long; 11] = [
    libc::SYS_shmget,
    libc::SYS_shmat,
    libc::SYS_shmctl,
    libc::SYS_shmdt,
    libc::SYS_msgget,
    libc::SYS_msgsnd,
    libc::SYS_msgrcv,
    libc::SYS_msgctl,
    libc::SYS_semget,
    libc::SYS_semop,
    libc::SYS_semctl,
];

/// Loads the filters into this process, which keeps them across `exec`.
/// `command` is this process's id, which the command will have: the calls
/// that change a process's scheduling may name it.
pub(super) fn apply(policy: &Policy, command: u32) -> Result<(), String> {
    let arch = TargetArch::try_from(std::env::consts::ARCH).map_err(|error| error.to_string())?;
    let eperm = u32::try_from(libc::EPERM).map_err(|error| error.to_string())?;
    let main = SeccompFilter::new(
        main(policy, command, arch)?,
        SeccompAction::Allow,
        SeccompAction::Errno(eperm),
        arch,
    )
    .map_err(|error| error.to_string())?;
    let enosys = u32::try_from(libc::ENOSYS).map_err(|error| error.to_string())?;
    let clone3 = SeccompFilter::new(
        each_form(&[libc::SYS_clone3], arch),
        SeccompAction::Allow,
        SeccompAction::Errno(enosys),
        arch,
    )
    .map_err(|error| error.to_string())?;
    // Making a session of its own is answered as done and not done: every
    // process stays in the command's session, which the tree kills whole
    // when the command ends, so nothing the command started can write the
    // workspace after the look that follows the command. A process group
    // of its own stays allowed: `timeout` and every tool that signals its
    // child's group need one, and the session still holds it.
    let stay = SeccompFilter::new(
        each_form(&[libc::SYS_setsid], arch),
        SeccompAction::Allow,
        SeccompAction::Errno(0),
        arch,
    )
    .map_err(|error| error.to_string())?;
    let mut programs = Vec::new();
    for filter in [main, clone3, stay] {
        let program: BpfProgram = filter
            .try_into()
            .map_err(|error: seccompiler::BackendError| error.to_string())?;
        programs.push(program);
    }
    programs.push(ceiling(arch, enosys)?);
    for program in &programs {
        seccompiler::apply_filter(program).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Each call in `calls`, refused whatever its arguments, in its x32 form
/// too on x86-64.
fn each_form(calls: &[libc::c_long], arch: TargetArch) -> BTreeMap<i64, Vec<SeccompRule>> {
    let mut map = BTreeMap::new();
    for call in calls {
        map.insert(*call, Vec::new());
        if arch == TargetArch::x86_64 {
            map.insert(*call | X32, Vec::new());
        }
    }
    map
}

fn condition(
    arg: u8,
    len: SeccompCmpArgLen,
    op: SeccompCmpOp,
    value: u64,
) -> Result<SeccompCondition, String> {
    SeccompCondition::new(arg, len, op, value).map_err(|error| error.to_string())
}

fn when(conditions: Vec<SeccompCondition>) -> Result<SeccompRule, String> {
    SeccompRule::new(conditions).map_err(|error| error.to_string())
}

fn number(value: libc::c_int) -> Result<u64, String> {
    u64::try_from(value).map_err(|error| error.to_string())
}

/// The main filter's list: each call, and the rules under which it is
/// refused (none: always).
fn main(
    policy: &Policy,
    command: u32,
    arch: TargetArch,
) -> Result<BTreeMap<i64, Vec<SeccompRule>>, String> {
    use SeccompCmpArgLen::{Dword, Qword};
    use SeccompCmpOp::{Eq, MaskedEq, Ne};

    let mut refused: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    let mut always = vec![
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        libc::SYS_keyctl,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_bpf,
        libc::SYS_perf_event_open,
        libc::SYS_userfaultfd,
        // Metadata outside the write roots that Landlock does not govern:
        // seccomp cannot check their path argument, so they are refused
        // outright (found by the third review of step 26, after measuring
        // what common builds need: cargo, git, npm, pip and make do not
        // change an owner, and set no extended attributes on what they
        // write). Changing a mode or a time stays allowed: builds need it,
        // and it is a stated limit (decision 0032).
        //
        // The owner of a file: `chown`/`lchown` are the legacy calls, on
        // x86-64 only; everywhere, `fchown` and `fchownat` (`chown` and
        // `lchown` route through `fchownat` where there is no legacy call).
        libc::SYS_fchown,
        libc::SYS_fchownat,
        // Extended attributes, which carry a file's access-control list: a
        // confined command could otherwise open a file outside the write
        // roots to another local user. The calls that take a directory's
        // descriptor and the file attributes' setter are Linux 6.13's and
        // 6.17's (the sandbox fixes, finding 2).
        libc::SYS_setxattr,
        libc::SYS_lsetxattr,
        libc::SYS_fsetxattr,
        libc::SYS_removexattr,
        libc::SYS_lremovexattr,
        libc::SYS_fremovexattr,
        SYS_SETXATTRAT,
        SYS_REMOVEXATTRAT,
        SYS_FILE_SETATTR,
    ];
    #[cfg(target_arch = "x86_64")]
    always.extend([libc::SYS_chown, libc::SYS_lchown]);
    // System V IPC, which Landlock does not scope: a segment, a queue or a
    // set of semaphores is the user's whoever made it, and found by a
    // small number (the sandbox fixes, finding 3; `sandbox.sysv_ipc`).
    if policy.sysv_ipc == SysvIpc::Refused {
        always.extend(SYSV_IPC);
        always.push(libc::SYS_semtimedop);
    }
    for call in always {
        refused.insert(call, Vec::new());
    }

    let new_user = condition(0, Qword, MaskedEq(NEW_USER), NEW_USER)?;
    refused.insert(libc::SYS_unshare, vec![when(vec![new_user.clone()])?]);
    refused.insert(libc::SYS_clone, vec![when(vec![new_user])?]);

    // `ioctl`: pushing characters into a terminal's input, and the
    // requests that change a file's attributes through a descriptor opened
    // only to read it (the sandbox fixes, finding 6).
    let mut requests: Vec<u64> = [libc::TIOCSTI, libc::TIOCLINUX]
        .iter()
        .map(|request| u32::try_from(*request).map(u64::from))
        .collect::<Result<_, _>>()
        .map_err(|error| error.to_string())?;
    requests.extend(
        FILE_ATTRIBUTE_IOCTLS
            .iter()
            .map(|request| u64::from(*request)),
    );
    requests.extend(ENTRY_IOCTLS.iter().map(|request| u64::from(*request)));
    refused.insert(
        libc::SYS_ioctl,
        requests
            .into_iter()
            .map(|request| when(vec![condition(1, Dword, Eq, request)?]))
            .collect::<Result<_, _>>()?,
    );

    // A lease on a file: whoever opens it next waits on the command
    // (the sandbox fixes, finding 5).
    refused.insert(
        libc::SYS_fcntl,
        vec![when(vec![condition(
            1,
            Dword,
            Eq,
            number(libc::F_SETLEASE)?,
        )?])?],
    );

    // The priority, I/O priority and scheduling policy of a process outside
    // the command's own: `who` must be 0 (the caller, or its group) or the
    // command's own id; a whole user's processes are never named (the
    // sandbox fixes, finding 4). `sched_setattr` and `sched_setscheduler`
    // set a niceness or `SCHED_IDLE` as well as `setpriority` does. The CPUs
    // (`sched_setaffinity`) stay allowed: glibc names a thread by its own id
    // for them (`pthread_setaffinity_np`, a thread made with an affinity,
    // as OpenMP's are), which a filter cannot tell from another process's;
    // that a command can change another of the user's processes' CPUs is a
    // stated limit (the full review of the sandbox fixes, and its round).
    let own = u64::from(command);
    let not_self = |arg: u8| -> Result<Vec<SeccompCondition>, String> {
        Ok(vec![
            condition(arg, Dword, Ne, 0)?,
            condition(arg, Dword, Ne, own)?,
        ])
    };
    let by_whom = |process: u64, group: u64, user: u64| -> Result<Vec<SeccompRule>, String> {
        let mut process_rule = vec![condition(0, Dword, Eq, process)?];
        process_rule.extend(not_self(1)?);
        Ok(vec![
            when(vec![condition(0, Dword, Eq, user)?])?,
            when(vec![
                condition(0, Dword, Eq, group)?,
                condition(1, Dword, Ne, 0)?,
            ])?,
            when(process_rule)?,
        ])
    };
    refused.insert(
        libc::SYS_setpriority,
        by_whom(PRIO_PROCESS, PRIO_PGRP, PRIO_USER)?,
    );
    refused.insert(
        libc::SYS_ioprio_set,
        by_whom(IOPRIO_WHO_PROCESS, IOPRIO_WHO_PGRP, IOPRIO_WHO_USER)?,
    );
    for call in [
        libc::SYS_sched_setattr,
        libc::SYS_sched_setparam,
        libc::SYS_sched_setscheduler,
    ] {
        refused.insert(call, vec![when(not_self(0)?)?]);
    }
    // A limit set on another process (its CPU time to nothing kills it):
    // reading one stays allowed.
    let mut prlimit = not_self(0)?;
    prlimit.push(condition(2, Qword, Ne, 0)?);
    refused.insert(libc::SYS_prlimit64, vec![when(prlimit)?]);

    refused.insert(libc::SYS_socket, socket_rules(policy.network)?);

    if arch == TargetArch::x86_64 {
        let x32: Vec<(i64, Vec<SeccompRule>)> = refused
            .iter()
            .filter(|(call, _)| **call != libc::SYS_ioctl)
            .map(|(call, rules)| (call | X32, rules.clone()))
            .collect();
        refused.extend(x32);
        // `ioctl` has a number of its own in the x32 table.
        if let Some(rules) = refused.get(&libc::SYS_ioctl).cloned() {
            refused.insert(X32_IOCTL | X32, rules);
        }
    }
    Ok(refused)
}

/// When `socket` is refused.
fn socket_rules(network: Network) -> Result<Vec<SeccompRule>, String> {
    use SeccompCmpArgLen::Dword;
    use SeccompCmpOp::{Eq, Ne};
    let netlink_not_route = when(vec![
        condition(0, Dword, Eq, number(libc::AF_NETLINK)?)?,
        condition(2, Dword, Ne, number(libc::NETLINK_ROUTE)?)?,
    ])?;
    Ok(match network {
        // Only the kernel's own interface list: no family that reaches
        // another machine, or another process (netlink's other protocols
        // include one that does).
        Network::Off => vec![
            when(vec![condition(0, Dword, Ne, number(libc::AF_NETLINK)?)?])?,
            netlink_not_route,
        ],
        // The network, and nothing else: the internet's families and
        // netlink's route protocol. No Unix socket (the session bus, an
        // agent, the Docker socket would let a command out), no virtual
        // machine's socket to its host, no raw or packet socket (found by
        // the reviews of step 26).
        Network::Full => vec![
            when(vec![
                condition(0, Dword, Ne, number(libc::AF_INET)?)?,
                condition(0, Dword, Ne, number(libc::AF_INET6)?)?,
                condition(0, Dword, Ne, number(libc::AF_NETLINK)?)?,
            ])?,
            netlink_not_route,
        ],
    })
}

/// The audit architecture the kernel reports for the build's own calls.
fn audit_arch(arch: TargetArch) -> u32 {
    match arch {
        TargetArch::x86_64 => 0xc000_003e,
        TargetArch::aarch64 => 0xc000_00b7,
        TargetArch::riscv64 => 0xc000_00f3,
    }
}

const BPF_LD_W_ABS: u16 = 0x20;
const BPF_JEQ_K: u16 = 0x15;
const BPF_JGT_K: u16 = 0x25;
const BPF_JGE_K: u16 = 0x35;
const BPF_AND_K: u16 = 0x54;
const BPF_RET_K: u16 = 0x06;
const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
/// Where `seccomp_data` holds the call's number and its architecture.
const DATA_NR: u32 = 0;
const DATA_ARCH: u32 = 4;

fn statement(code: u16, k: u32) -> sock_filter {
    sock_filter {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

/// Where a test of the ceiling's program goes.
#[derive(Clone, Copy)]
enum To {
    Next,
    Deny,
    Allow,
}

/// A run of statements, then tests, each of the accumulator against a
/// value, ending in a refusal and an allowance that the tests jump to.
fn block(
    first: Vec<sock_filter>,
    tests: &[(u16, u32, To, To)],
    deny: u32,
) -> Result<Vec<sock_filter>, String> {
    let mut out = first;
    let end = out.len() + tests.len();
    let (deny_at, allow_at) = (end, end + 1);
    for (code, k, yes, no) in tests {
        let at = out.len();
        let offset = |to: To| -> Result<u8, String> {
            let target = match to {
                To::Next => return Ok(0),
                To::Deny => deny_at,
                To::Allow => allow_at,
            };
            jump(target - at - 1)
        };
        out.push(sock_filter {
            code: *code,
            jt: offset(*yes)?,
            jf: offset(*no)?,
            k: *k,
        });
    }
    out.push(statement(BPF_RET_K, deny));
    out.push(statement(BPF_RET_K, SECCOMP_RET_ALLOW));
    Ok(out)
}

/// A jump of `over` statements, which classic BPF holds in a byte: a
/// longer one is an error, so that a list grown past it fails to load
/// rather than jump somewhere else.
fn jump(over: usize) -> Result<u8, String> {
    u8::try_from(over)
        .map_err(|_| format!("a jump of {over} statements does not fit the ceiling's program"))
}

/// The tests of a call's number in the shared table against the ceiling:
/// a name above it allowed, then at most the ceiling allowed, and then
/// `above` (refused, or the next test).
fn against_ceiling(above: To) -> Vec<(u16, u32, To, To)> {
    let mut tests: Vec<(u16, u32, To, To)> = ABOVE_CEILING
        .iter()
        .map(|allowed| (BPF_JEQ_K, *allowed, To::Allow, To::Next))
        .collect();
    tests.push((BPF_JGT_K, CEILING, above, To::Allow));
    tests
}

/// The ceiling's program: a call of another architecture is let through
/// (the main filter kills it); one numbered at most [`CEILING`], or named
/// in [`ABOVE_CEILING`], is allowed; any other is answered `errno`. On
/// x86-64 an x32 call is judged by its number without the x32 bit, and
/// x32's own calls ([`X32_OWN`]) are allowed.
pub(super) fn ceiling(arch: TargetArch, errno: u32) -> Result<BpfProgram, String> {
    let deny = SECCOMP_RET_ERRNO | (errno & 0xffff);
    let native = block(Vec::new(), &against_ceiling(To::Deny), deny)?;
    let x32 = (arch == TargetArch::x86_64).then(|| {
        let mut tests = against_ceiling(To::Next);
        tests.push((BPF_JGE_K, *X32_OWN.start(), To::Next, To::Deny));
        tests.push((BPF_JGT_K, *X32_OWN.end(), To::Deny, To::Allow));
        let bit = u32::try_from(X32).unwrap_or(0);
        block(vec![statement(BPF_AND_K, !bit)], &tests, deny)
    });
    let x32 = x32.transpose()?;
    let rest = native.len() + x32.as_ref().map_or(0, Vec::len);
    let mut program = vec![
        statement(BPF_LD_W_ABS, DATA_ARCH),
        // Another architecture: past everything, to the allowance at the
        // end (past the statement that sends x32 calls on, too, when there
        // is one).
        sock_filter {
            code: BPF_JEQ_K,
            jt: 0,
            jf: jump(rest + 1 + usize::from(x32.is_some()))?,
            k: audit_arch(arch),
        },
        statement(BPF_LD_W_ABS, DATA_NR),
    ];
    if x32.is_some() {
        program.push(sock_filter {
            code: BPF_JGE_K,
            jt: jump(native.len())?,
            jf: 0,
            k: u32::try_from(X32).unwrap_or(u32::MAX),
        });
    }
    program.extend(native);
    program.extend(x32.unwrap_or_default());
    program.push(statement(BPF_RET_K, SECCOMP_RET_ALLOW));
    Ok(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the ceiling's program returns for a call: a classic BPF
    /// machine of the few statements it uses.
    fn run(program: &[sock_filter], arch: u32, nr: u32) -> u32 {
        let (mut at, mut accumulator) = (0_usize, 0_u32);
        loop {
            let statement = &program[at];
            let jump =
                |taken: bool| at + 1 + usize::from(if taken { statement.jt } else { statement.jf });
            at = match statement.code {
                BPF_LD_W_ABS => {
                    accumulator = if statement.k == DATA_ARCH { arch } else { nr };
                    at + 1
                }
                BPF_AND_K => {
                    accumulator &= statement.k;
                    at + 1
                }
                BPF_JEQ_K => jump(accumulator == statement.k),
                BPF_JGT_K => jump(accumulator > statement.k),
                BPF_JGE_K => jump(accumulator >= statement.k),
                BPF_RET_K => return statement.k,
                other => panic!("a statement the ceiling does not use: {other:#x}"),
            };
        }
    }

    const DENIED: u32 = SECCOMP_RET_ERRNO | 1;

    #[test]
    fn above_the_ceiling_is_refused_and_at_it_allowed_on_x86_64() {
        let program = ceiling(TargetArch::x86_64, 1).unwrap();
        let arch = audit_arch(TargetArch::x86_64);
        let x32 = u32::try_from(X32).unwrap();
        for (nr, expected) in [
            (0, SECCOMP_RET_ALLOW),
            (257, SECCOMP_RET_ALLOW),
            (CEILING, SECCOMP_RET_ALLOW),
            (CEILING + 1, DENIED),
            (1000, DENIED),
            (x32 - 1, DENIED),
            (x32 | 3, SECCOMP_RET_ALLOW),
            (x32 | CEILING, SECCOMP_RET_ALLOW),
            (x32 | (CEILING + 1), DENIED),
            (x32 | 511, DENIED),
            (x32 | 512, SECCOMP_RET_ALLOW),
            (x32 | 547, SECCOMP_RET_ALLOW),
            (x32 | 548, DENIED),
            (u32::MAX, DENIED),
        ] {
            assert_eq!(run(&program, arch, nr), expected, "call {nr:#x}");
        }
        // Another architecture's calls are the main filter's to kill.
        assert_eq!(run(&program, 0x4000_0003, 1000), SECCOMP_RET_ALLOW);
    }

    #[test]
    fn above_the_ceiling_is_refused_on_the_other_architectures() {
        for arch in [TargetArch::aarch64, TargetArch::riscv64] {
            let program = ceiling(arch, 1).unwrap();
            let own = audit_arch(arch);
            assert_eq!(run(&program, own, CEILING), SECCOMP_RET_ALLOW);
            assert_eq!(run(&program, own, CEILING + 1), DENIED);
            assert_eq!(run(&program, own, 0x4000_0003), DENIED);
            assert_eq!(run(&program, 0xc000_003e, CEILING + 1), SECCOMP_RET_ALLOW);
        }
    }

    fn policy(sysv_ipc: SysvIpc) -> Policy {
        Policy {
            read: crate::policy::Reach::All,
            write: Vec::new(),
            network: Network::Off,
            sysv_ipc,
            temp: None,
            landlock: 7,
        }
    }

    #[test]
    fn the_newer_calls_that_change_a_file_outside_are_below_the_ceiling_and_refused() {
        let refused = main(&policy(SysvIpc::Refused), 1, TargetArch::x86_64).unwrap();
        for call in [SYS_SETXATTRAT, SYS_REMOVEXATTRAT, SYS_FILE_SETATTR] {
            assert!(call <= i64::from(CEILING));
            assert_eq!(refused.get(&call).map(Vec::len), Some(0), "{call}");
            assert_eq!(
                refused.get(&(call | X32)).map(Vec::len),
                Some(0),
                "x32 {call}"
            );
        }
    }

    #[test]
    fn the_attribute_ioctls_are_libcs_numbers_and_refused_in_x32_too() {
        let from_libc = |request: libc::Ioctl| u32::try_from(request).unwrap();
        for (number, name) in [
            (from_libc(libc::FS_IOC_SETFLAGS), "FS_IOC_SETFLAGS"),
            (from_libc(libc::FS_IOC32_SETFLAGS), "FS_IOC32_SETFLAGS"),
            (from_libc(libc::FS_IOC_SETVERSION), "FS_IOC_SETVERSION"),
            (from_libc(libc::FS_IOC32_SETVERSION), "FS_IOC32_SETVERSION"),
        ] {
            assert!(FILE_ATTRIBUTE_IOCTLS.contains(&number), "{name}");
        }
        // `_IOW('X', 32, struct fsxattr)`, 28 bytes, which libc does not
        // name; `_IOW('f', 133, struct fsverity_enable_arg)`, 128 bytes;
        // and ext4's own `_IOW('f', 4, long)`.
        assert_eq!(
            FILE_ATTRIBUTE_IOCTLS[2],
            (1 << 30) | (28 << 16) | (0x58 << 8) | 32
        );
        assert_eq!(
            FILE_ATTRIBUTE_IOCTLS[3],
            (1 << 30) | (128 << 16) | (0x66 << 8) | 133
        );
        assert_eq!(
            FILE_ATTRIBUTE_IOCTLS[7],
            (1 << 30) | (4 << 16) | (0x66 << 8) | 4
        );
        assert_eq!(FILE_ATTRIBUTE_IOCTLS[8], (0x66 << 8) | 9);
        assert_eq!(
            FILE_ATTRIBUTE_IOCTLS[6],
            (1 << 30) | (8 << 16) | (0x66 << 8) | 4
        );
        let refused = main(&policy(SysvIpc::Refused), 1, TargetArch::x86_64).unwrap();
        let native = refused.get(&libc::SYS_ioctl).unwrap();
        assert_eq!(
            native.len(),
            2 + FILE_ATTRIBUTE_IOCTLS.len() + ENTRY_IOCTLS.len()
        );
        assert_eq!(refused.get(&(X32_IOCTL | X32)), Some(native));
        assert_eq!(libc::SYS_ioctl, 16);
    }

    /// `_IOC(direction, type, number, size)` as the kernel builds it.
    fn ioc(direction: u32, kind: u32, number: u32, size: u32) -> u32 {
        (direction << 30) | (size << 16) | (kind << 8) | number
    }

    #[test]
    fn the_entry_ioctls_are_the_kernels_numbers() {
        const WRITE: u32 = 1;
        const READ: u32 = 2;
        const BTRFS: u32 = 0x94;
        // `struct btrfs_ioctl_vol_args` and `_v2`: 4096 bytes each.
        // `struct btrfs_ioctl_received_subvol_args`: 200 bytes, 192 in 32
        // bits. `struct fscrypt_policy_v1`: 12 bytes, under `_IOR`.
        // `struct fscrypt_add_key_arg`: 80; `fscrypt_remove_key_arg`: 64.
        // `struct btrfs_ioctl_defrag_range_args`: 48.
        let expected = [
            ioc(WRITE, BTRFS, 1, 4096),
            ioc(WRITE, BTRFS, 14, 4096),
            ioc(WRITE, BTRFS, 15, 4096),
            ioc(WRITE, BTRFS, 23, 4096),
            ioc(WRITE, BTRFS, 24, 4096),
            ioc(WRITE, BTRFS, 63, 4096),
            ioc(WRITE, BTRFS, 26, 8),
            ioc(READ | WRITE, BTRFS, 37, 200),
            ioc(READ | WRITE, BTRFS, 37, 192),
            ioc(READ, 0x66, 19, 12),
            ioc(READ | WRITE, 0x66, 23, 80),
            ioc(READ | WRITE, 0x66, 24, 64),
            ioc(WRITE, BTRFS, 2, 4096),
            ioc(WRITE, BTRFS, 16, 48),
        ];
        assert_eq!(ENTRY_IOCTLS, expected);
        let refused = main(&policy(SysvIpc::Refused), 1, TargetArch::x86_64).unwrap();
        assert_eq!(
            refused.get(&libc::SYS_ioctl).map(Vec::len),
            Some(2 + FILE_ATTRIBUTE_IOCTLS.len() + ENTRY_IOCTLS.len())
        );
    }

    #[test]
    fn a_jump_too_long_for_a_byte_is_an_error() {
        assert_eq!(jump(255), Ok(255));
        assert!(jump(256).is_err());
    }

    #[test]
    fn system_v_ipc_is_refused_unless_the_policy_allows_it() {
        let refused = main(&policy(SysvIpc::Refused), 1, TargetArch::x86_64).unwrap();
        for call in SYSV_IPC.iter().chain([&libc::SYS_semtimedop]) {
            assert_eq!(refused.get(call).map(Vec::len), Some(0), "{call}");
            assert_eq!(
                refused.get(&(call | X32)).map(Vec::len),
                Some(0),
                "x32 {call}"
            );
        }
        let refused = main(&policy(SysvIpc::Allowed), 1, TargetArch::x86_64).unwrap();
        for call in SYSV_IPC.iter().chain([&libc::SYS_semtimedop]) {
            assert!(!refused.contains_key(call), "{call}");
            assert!(!refused.contains_key(&(call | X32)), "x32 {call}");
        }
    }
}
