# 0032: What the Linux sandbox needs of the kernel, and what it lets a command reach

- **Status:** Accepted by the owner on 2026-11-13: the partial Landlock and the network with it off, as proposed in step 26. Amended the same day in that step, after its two independent reviews: with the network on a command makes only the internet's sockets and netlink's route one (no Unix socket), netlink is open for its route protocol only, every process stays in the command's session (a process group of its own is allowed, and dies with the tree), and a write root that holds the harness's own files or its program, or lies inside its directories, is not confined. **Amended again on 2026-11-14 after a third review** (the "After the third review" section below): the harness's own git runs inside the sandbox while commands are confined; the launcher opens each root with no symbolic link followed; the owner and extended-attribute system calls are refused while a change of mode or time is a stated limit; the tree's kill sweeps the session and, with a continuity check, never reports a clean end over a change it did not make. **Amended on 2026-12-04 by the sandbox fixes** (the last section below): no terminal is reachable from the sandbox; the filter refuses the newer attribute calls, every call above the highest it was reviewed against, System V IPC unless `sandbox.sysv_ipc` allows it, a change to another process's scheduling or limits, a lease, and the ioctl requests that change a file's attributes.
- **Date:** 2026-11-13

## Context

[Decision 0009](0009-sandboxing.md) chose Landlock and seccomp, applied by a re-executed launcher, and said that a kernel without Landlock leaves commands unconfined and `autonomous` refused. Three questions were left for the step that builds it.

1. **A partial Landlock.** Landlock gains rights version by version. A kernel can have Landlock and lack a right the policy needs. Does it count as enforcing?
2. **The network.** Neither mechanism can filter by host. What exactly may a command with the network off reach?
3. **Failing closed.** Once the harness has said the sandbox enforces, what happens when applying it fails?

The kernels the project runs on, measured on 2026-11-13: the hosted `ubuntu-24.04` runners (x86-64 and arm64) have Linux 7.0 and Landlock 8; `ubuntu-22.04` has Linux 6.8 and Landlock 4; the reference machine's WSL 2 has Linux 6.18 and Landlock 7. Ubuntu 24.04's own kernel is 6.8 (Landlock 4); Debian 12's is 6.1 (Landlock 2).

| Landlock | Linux | What it adds that matters here |
|---|---|---|
| 1 | 5.13 | Reading, writing, making and removing files and directories. A rename or a link from one directory to another is always refused. |
| 2 | 5.19 | `REFER`: such a rename or link, between trees that allow it. |
| 3 | 6.2 | `TRUNCATE`: emptying a file with `truncate()`. Before it, a sandboxed command could empty any file the user can write. |
| 4 | 6.7 | TCP port rules. Not used: seccomp settles the network. |
| 5 | 6.10 | `ioctl` on device files. Not used. |
| 6 | 6.12 | Scopes: a command's signals, and its connections to abstract Unix sockets, stay inside the sandbox. |
| 7 | 6.15 | Logging of denials to the audit log. Not used. |
| 8 | 7.0 | Restricting every thread at once. Not needed: the launcher has one thread. |
| 9 | 7.1 | Connecting to a Unix socket by its path. Not used: seccomp settles it on every kernel alike. |

## Options considered

**A partial Landlock.**

| Option | Assessment |
|---|---|
| Enforcing from version 1 | Version 1 and 2 let a command empty any file the user can write (`truncate -s 0 ~/.bashrc`): writes outside the workspace do not all fail. Version 1 also breaks git, which renames across directories. |
| Enforcing from version 3, with what is missing named | Every write outside the write roots fails. What 3 to 5 lack is scoping of signals: a command can stop or kill the user's other processes, the harness among them. That is disruption, not a way out: it reads nothing and writes nothing new. Ubuntu 24.04's kernel (Landlock 4) is in this band. |
| Enforcing from version 6 only | No gap. But `autonomous` would be refused on Ubuntu 24.04's own kernel and every kernel before 6.12, for a gap that is not a confinement of files or the network. |
| Below the minimum, apply what there is and report "off" | A command the user approved as unconfined would then fail on what the partial sandbox does refuse (the network). Two states a user cannot tell apart from the status line. |

**The network with `sandbox.network = "off"`.**

| Option | Assessment |
|---|---|
| Refuse internet sockets only (`AF_INET`, `AF_INET6`) | Leaves Unix sockets: the user's D-Bus session bus (`systemd-run --user` starts a process outside every sandbox), the SSH agent (signs with the user's keys), gpg-agent, the Docker socket (root on the machine). That is a way out, not a network setting. |
| **Refuse every socket family but netlink, and keep `socketpair`** | No TCP, no UDP, no loopback, no Unix socket of anyone else's. A command's own processes still talk through pipes and socket pairs. Netlink reaches only the kernel: the C library lists interfaces through it. |
| Network namespaces with a loopback of their own | Needs unprivileged user namespaces, which Ubuntu restricts by default ([0009](0009-sandboxing.md)). |
| Landlock's TCP port rules | Ports, not hosts or addresses, and from version 4 only. |

**Failing closed.** There was no real alternative: [decision 0028](0028-enforced-values-fail-closed.md) says a restriction that is dropped is worse than a request that is refused.

## Decision

**Landlock 3 or newer enforces.** Version 1 or 2 is reported as not enforcing, with the version and what it lacks named (`NoSandbox::LandlockTooOld`), and commands then run unconfined, exactly as on a kernel without Landlock: the status line says so, and `autonomous` is refused. On versions 3 to 5 the sandbox enforces, and the session is told, in one line at its start, that a command can still signal a process outside the sandbox. From version 6 there is no gap.

**The launcher applies the version the harness counted on, and nothing less.** The policy carries the version detection found. The launcher asks the kernel for every right of that version as a hard requirement; if one is missing, nothing is applied in part and the command does not run. The rights handled are all of that version's except two, `ioctl` on devices (so that a program driving a GPU or a terminal it opened is not stopped) and the resolving of a Unix socket's path (seccomp settles that on every kernel).

**With the network off, a command can reach:**

| | Reached? |
|---|---|
| TCP and UDP, to another machine or to this one (`127.0.0.1`, `::1`) | No. The socket cannot be made. |
| Listening on a port, loopback included | No. |
| A Unix socket by its path (D-Bus, the SSH agent, Docker), or an abstract one | No. The socket cannot be made. |
| A raw or packet socket | No. |
| A connected pair of Unix sockets (`socketpair`), pipes | Yes: they reach the command's own processes. A pair of datagram sockets can also send to a datagram socket of the machine's by its path (journald's): left open ([outstanding/datagrams-from-a-socket-pair.md](../outstanding/datagrams-from-a-socket-pair.md)). |
| Netlink's route protocol (the kernel's interface list) | Yes: it reaches no other machine and no other process. Netlink's other protocols, one of which reaches other processes, are refused. |

With `sandbox.network = "full"` a command may make the internet's sockets (TCP and UDP, loopback included) and netlink's route one, **and nothing else**: a Unix socket still is not made, because the user's session bus starts processes outside every sandbox on request (`systemd-run --user`) and the Docker socket is root, so reaching them would void the confinement of files while the session still reported it enforcing (found by the first review of step 26). Nor is a virtual machine's socket to its host (`AF_VSOCK`), a raw or packet socket, or a netlink protocol but the route one (found by the second review): the filter is a list of what is allowed, not of what is refused. Network on means the network, not the machine's local services. Only `socketpair` makes Unix sockets then too.

**What else the filter refuses,** with `EPERM`: `io_uring`, which can make a socket without the `socket` call; a new user namespace (`unshare` and `clone` with `CLONE_NEWUSER`, and `clone3`, answered `ENOSYS` so the C library falls back to `clone`); the kernel's keyrings; `bpf`; `perf_event_open`; `userfaultfd`; and pushing characters into a terminal (`TIOCSTI`, `TIOCLINUX`). A 32-bit system call kills the process: the filter is for the build's own architecture. On x86-64 the x32 form of each refused call is refused too (`ioctl` by its own x32 number). **`setsid` is answered as done, and not done:** every process a command starts stays in its session. A process group of its own is allowed (`setpgid`): `timeout`, test runners and every tool that signals its child's group need one, and faking it too broke them (found by the second review of step 26). When the command ends the tree sweeps its session — stopping every member it finds and killing the stopped ones, each held by a process descriptor first so that an id the system gave to another process meanwhile is never signalled — until a long run of empty passes or a bound (`tree::unix::kill_session`), and the guard does the same for a harness that died. That clears an ordinary command's leftovers and, more often than not, a process that forks in a loop; against a fork storm it cannot be sure, and the continuity check catches what it misses (the "After the third review" section, and [the-last-writes-of-a-killed-command.md](../outstanding/the-last-writes-of-a-killed-command.md)).

**A write root that holds the harness's own files is not confined.** Landlock cannot keep a directory inside a write root from being written, so where the workspace, the temporary directory or a `sandbox.write` entry holds the harness's configuration, state or data directory (a workspace that is the home directory), or lies inside one of them, or holds the user's configuration file, as named or where a link leads (a dotfiles repository), or holds the program the harness starts as the launcher (`~/.cargo` among `sandbox.write`, with `cineris` installed in `~/.cargo/bin`; a workspace that holds the build that is running), the session reports the sandbox off (`NoSandbox::HarnessFilesWritable`) and `autonomous` is refused: a confined command could otherwise change what it is allowed, or put a program that confines nothing where the next command's launcher is started from (the program found by the second review of step 26).

**Every failure to apply the sandbox fails the call,** and says why: a policy the launcher does not understand, a Landlock right the kernel refuses, a filter that does not load, a build without the backends. The launcher writes one line that begins `cineris-sandbox:` and exits with 125; the command does not run.

## Why

- **Version 3 is where "writes outside the workspace fail" becomes true.** That is the done criterion of decision 0009's sandbox, and the line between confining and not.
- **Signals are disruption, not escape.** A command that signals a process outside the sandbox reads nothing it could not read, writes nothing outside the workspace, and sends nothing anywhere. Refusing `autonomous` on every kernel before 6.12 for it would cost the most common LTS kernels the level, for a gap the status line can state.
- **A Unix socket is a door, not a network.** The session bus starts processes on request; the agent signs; the Docker socket is root. Off must mean that none of them answers.
- **One rule on every kernel.** Unix sockets are refused by seccomp whatever Landlock version is there, so what a command can reach does not depend on the kernel.

## What is given up

- **Test suites that start a server on loopback,** or a Unix-socket server, fail inside the sandbox with the network off. Their way out is `sandbox.network = "full"` for the project, or running the command outside the sandbox with approval.
- **Tools that talk to a local daemon** fail in the sandbox, with the network on or off: `docker`, `git commit -S` through gpg-agent, `ssh` through its agent, `systemd-run`. Their way out is running the command outside the sandbox with approval.
- **A program that makes a session of its own** stays in the command's. One that then signals the group it believes it leads finds none (Node's `process.kill(-pid)` after `detached: true`), or reaches the whole command (Python's `os.killpg(os.getpgid(pid))` after `start_new_session=True`). **A program that makes a terminal fails:** without a session of its own it cannot take one as its controlling terminal, so the child of `forkpty` exits (Python's `pty.spawn`, pexpect, node-pty), and `script` runs without one. The way out is a run outside the sandbox with approval ([outstanding/a-session-of-its-own-in-the-sandbox.md](../outstanding/a-session-of-its-own-in-the-sandbox.md)).
- **Python's `multiprocessing` with the `forkserver` start method,** the default on Linux from Python 3.14, talks to its server through a Unix socket, and fails in the sandbox with the network on or off; the `fork` start method works (by the second review's reading, not run here).
- **On Landlock 3 to 5** a command can signal the user's other processes. The status says so.
- **A 32-bit program** is killed in the sandbox.
- **System V IPC** (a PostgreSQL server a test suite starts, `fakeroot`) fails unless the user or a trusted project sets `sandbox.sysv_ipc = true` (since the sandbox fixes).
- **No terminal can be opened,** `/dev/tty` included: a program that asks for a password on the terminal (`ssh`, `sudo`, `gpg`'s pinentry in curses) fails, as it already did without a controlling terminal. Its way out is a run outside the sandbox with approval.
- **A file lock** (`flock`, a POSIX record lock) can be taken on any file the command may read, and can make a program outside wait for it.
- **The CPUs** of the user's other processes can be changed by a command (`sched_setaffinity`), so that a thread can set its own.
- **A command cannot change a file's owner or its extended attributes,** inside the workspace or out, because the sandbox refuses those system calls whole (seccomp cannot check their path). A tool that preserves them in a copy (`cp -a`, `rsync -aX`, `tar --xattrs`) still copies the content, the mode and the times, but drops the owner and the attributes it may not set, and exits non-zero where it was asked to preserve one it could not — `cp -a` of a file that carries an extended attribute (a POSIX ACL among them, which a default ACL on a directory gives every file under it) reports `preserving permissions … Operation not permitted` and returns non-zero, the copy itself made all the same. A build that copies ACL-bearing files under `set -e` would stop there; the way out is a run outside the sandbox with approval.
- **A command can change a file's mode and times anywhere the user owns, outside the write roots too,** though not its content there: the sandbox cannot refuse those calls without breaking builds that set modes and times. It is tampering, not a content write or exfiltration ([outstanding/modes-and-times-outside-the-write-roots.md](../outstanding/modes-and-times-outside-the-write-roots.md)).
- **A repository that uses git-lfs** loses change detection and undo for a command while an LFS file is modified: the harness's confined git cannot run the `clean` filter, which must write ([outstanding/confined-git-and-lfs-filters.md](../outstanding/confined-git-and-lfs-filters.md)). It is reported, not silent.
- **Reads are not restricted** ([0009](0009-sandboxing.md)). The launcher can keep reads to a list of roots, and no setting asks for that yet ([outstanding/a-setting-that-restricts-reads.md](../outstanding/a-setting-that-restricts-reads.md)).

## Revisit when

- Landlock 9 (Linux 7.1) is common: its Unix-socket rule could let a command reach a socket in the workspace while still refusing the user's agents.
- Unprivileged network namespaces become reliable: a loopback of the command's own would let local test servers run with the network off.
- Users find loopback-only test suites common enough that a third network setting is wanted.

## After the third review of step 26

A third independent review, on 2026-11-14, found six defects. The owner chose to fix all six in that step. What changed here:

**The harness's own git runs inside the sandbox.** A repository's configuration can name a program for git to run (a clean filter on `git status` or `git diff`, a partial clone's fetch transport, and more). A confined command may write that configuration — it lies in the workspace — after the user trusted the project. So every git the harness starts (change detection, the base state, a file's earlier content) goes through one entry point, `cineris_base::git::start`, which while commands are confined runs git under a second launcher: the session's reads, no write root, no network, no temporary directory. A program the configuration names then runs confined, as the command did, and can change nothing. Git is still asked only about a trusted project. A git that fails or is refused inside the sandbox (a filter that must write, as git-lfs's) leaves the change list incomplete, with the reason, never a list that looks complete ([outstanding/confined-git-and-lfs-filters.md](../outstanding/confined-git-and-lfs-filters.md)). On Windows, where the sandbox is off, git runs as before. The shell the harness starts, and the git program itself, are passed over when their real path lies inside a write root, where a confined command could have planted them; the search goes on down `PATH`.

**The write roots are opened with no symbolic link followed.** A confined command could replace a write root — or its own temporary directory, when it lies inside a `sandbox.write` root — with a symbolic link, and the next command's launcher would follow it and grant writes wherever it led. The harness resolves each root once, when the session's policy is made, and the launcher opens it with `openat2(RESOLVE_NO_SYMLINKS)`: a root, or any directory on the way to it, that became a link since is refused and the command does not run. A link the user set up on purpose is resolved at the start and still works.

**The owner and extended attributes are refused; the mode and the times are a stated limit.** Landlock does not govern a change of a file's owner, mode, times or extended attributes, and seccomp cannot check their path argument. After measuring what common builds need — `cargo build`, `git checkout`, `npm install`, `pip install` and `make install` — the filter refuses the `chown` family and the extended-attribute setters outright (`EPERM`), inside the workspace too: builds do not change an owner and set no extended attributes on what they write, so `cp -a` and the rest still copy what a build produces — they pass over the owner and the attributes they may not set, though a copy asked to preserve an extended attribute it then cannot (a file with a POSIX ACL) exits non-zero, the content and mode copied all the same ("What is given up"). Refusing the extended-attribute setters also stops a confined command adding an access-control list, which is an extended attribute, that would open a file to another local user. A change of **mode** or **time** stays allowed, because cargo, git checkouts and installers set them; that a confined command can change the mode and times of any file the user owns, outside the write roots too — though not its content there — is a stated limit ([outstanding/modes-and-times-outside-the-write-roots.md](../outstanding/modes-and-times-outside-the-write-roots.md)). The newest per-directory-fd attribute calls (Linux 6.13) are not yet filtered.

**The tree's kill, and never a clean end over a change from outside.** The kill of a process tree now sweeps the command's session — stopping every member it finds and killing the stopped ones — until a long run of empty passes or a bound ([the-last-writes-of-a-killed-command.md](../outstanding/the-last-writes-of-a-killed-command.md)). That clears an ordinary command's leftovers and, more often than not, a process that forks in a loop. It cannot promise to against a fork storm, which would need to freeze the whole tree at once (a control group, `cgroup.kill`, left for step 32), and under load a pass can call the session clear while a child is being born. The sweep stops at once when the user has already raised a "kill now", rather than running out the full bound (about 29 s at 1,600 processes, measured); it then reports an escape, and the continuity check covers it. Taking the sweep off the core thread, so a fresh interrupt lands while it is already running, is left to step 32 with the control-group kill. So detection does not rest on the kill winning: when the kill reaches its bound with the session alive it reports an escape and the turn stops with a warning; and, whether or not an escape is reported, the look before every confined command is compared with the look after the last one, and at the session's close against the last look — a protected path that changed in between, and that none of the harness's own tools changed, stops the turn, is recorded for undo, and is reported in neutral words (a process a command left running, or a change made by hand). A change the harness's own tools made is told apart by the paths they recorded since the last after-look, which spans rounds.

**The look's blind spots.** A main repository's `.git/commondir`, which points git's configuration and hooks elsewhere, is watched now and followed without following a link; a `.cargo` made as a link to a directory with a `config.toml` is recorded, with its configuration by name through the link; and a protected file too large to keep is compared by a hash, so a same-length change with its times put back is found on a file system whose change time the harness cannot trust. A file too large to hash marks the look incomplete.

## After the sandbox fixes (2026-12-04)

A survey of what a confined command could still reach, made by the maintainers on 2026-12-03 on Linux 6.18 (Landlock 7), found six holes. All six are closed here, in `cineris_sandbox::confine` (its `reach` and `filter` modules), and each is tested by a system test that also shows the same call working outside the sandbox.

**No terminal is reachable.** Before this, `Reach::All` granted read on `/`. Landlock grants a tree whole, so that let a confined command open `/dev/pts/N`, a terminal the person types on, and read what they type. The survey read, from inside the sandbox, what was typed on a terminal outside it. A root that holds a terminal is no longer granted whole:

- **The root is split.** It is divided into its children, each granted on its own, down to the tree that holds the terminal, which is left out. A split directory itself keeps only the listing of its entries (Landlock's `ReadDir`, which opens no file), so `ls /` still works.
- **Inside `/dev`,** a root that covers it is granted only the devices a build needs: `null`, `zero`, `full`, `random`, `urandom` and `shm`. `/dev/fd` and `/dev/stdin` are links into `/proc/self/fd`, and Landlock follows them to the descriptors a command already holds.
- **A root named inside `/dev`** (a GPU's `/dev/dri` among `sandbox.write`) is granted as named, unless it is a terminal. A terminal is known by its name (`pts`, `ptmx`, `console`, `tty*`, `vcs*`, `hvc*`) and by its device's major number.
- **Mounts elsewhere.** Every `devpts` mount, and every other mount of `/dev`'s own file system (a `/dev` bound into a chroot), is left out at any depth. A build device is still reached through such a mount (its `null` is `/dev/null`): Landlock's rules belong to inodes, not to names, and the build devices are granted.
- **The mount table must be read.** It comes from `/proc/self/mountinfo`, and a launcher that cannot read it refuses to run the command.
- **Write roots too.** The same plan applies to them, so a write root of `/` or `/dev` reaches no terminal either.
- **Reopening through `/proc`.** A terminal reached through `/proc/<pid>/fd` is refused twice over. Landlock judges an open by the path the file really has, and it keeps a confined command from looking into a process outside its sandbox at all.
- **A command's own stdio.** A command's standard streams are pipes or null in a session of its own, so no command holds the person's terminal and it has no controlling terminal: `/dev/tty` gave `ENXIO` before and gives `EACCES` now.
- **Opening `/dev/ptmx`** needs write access, which was never granted. So a program that makes a terminal failed in the sandbox before this change, and still does.

**What the plan does not reach, stated** (the early review of this change):

- **A mount made after a command started.** The plan is made from the mount table at each start, so a command already running when the user or root binds `/dev` under a tree it was granted (`mount --rbind /dev /mnt/chroot/dev`, as a chroot's set-up does) can reach the terminals through the bind until it ends. A command started after the bind is planned around it. What runs long is an MCP server, which runs for as long as its session (started through the launcher like a command), or an extension's program. Landlock cannot take back a grant.
- **A terminal's device node outside `/dev` and outside any mount of `devpts` or of `/dev`'s file system.** A node made with `mknod` on an ordinary file system (`debootstrap` makes `dev/tty`, `dev/console` and `dev/ptmx` in each chroot) is known by where it is, which the plan cannot see. A user cannot make one; of those `debootstrap` makes, `tty` gives a command with no terminal nothing, the console is root's alone, and `ptmx` gives a new terminal, not the person's.
- **A command's own terminal.** A command handed a terminal on a descriptor could not reopen it through `/dev/stdin` or `/proc/self/fd`, which are judged by the terminal's path. No command is handed one: the harness gives every command pipes or nothing.

**A newer kernel's calls fail closed.** Linux 6.13's `setxattrat` and `removexattrat` and 6.17's `file_setattr` set what the refused older calls set, and the deny-list let them through. They are refused now, in their x32 forms too. A filter of its own answers every call numbered above the highest the list was reviewed against, unless the filter names it, with `ENOSYS`, as a kernel without the call would. That number is **471** (`rseq_slice_yield`), the last call in Linux 7.0's table. Every call from 424 to 471 was looked at:

- the three above, which change what is outside the sandbox, are refused;
- the rest need a capability a command does not have, act only on the caller, or reach another process only as tracing would, which Landlock keeps inside the sandbox.

On x86-64, an x32 call is judged by its number without the x32 bit, and x32's own calls (512 to 547) are allowed, as their x86-64 forms are. When a kernel adds calls, they are reviewed, refused where they must be, and the number raised (`confine::filter::CEILING`). **`ENOSYS`, not `EPERM`** (the maintainers, after the full review; the brief asked for `EPERM`): a C library or a runtime falls back to an older call only on `ENOSYS`, and the older call is judged by the main filter, so the call above the ceiling still never runs. Docker's profile once answered `EPERM` for `clone3` and `faccessat2`, and images with glibc 2.33 and 2.34 broke under it. The three attribute calls, below the ceiling, are refused with `EPERM`.

**System V IPC is refused unless the configuration allows it.** Landlock does not scope shared memory, semaphores or message queues, so a command could attach and read any segment of the user's, those of programs outside the harness included; the survey made and reached them. The calls now fail with `EPERM`. **`sandbox.sysv_ipc = true` allows them:**

- **Why the setting exists.** A test suite that starts a PostgreSQL server needs them, and so does a Debian package build under `fakeroot`, which keeps its state in System V queues and semaphores.
- **A project's `true` waits for trust.** It widens access, so it is held until the project is trusted. A `false` is a preference.
- **Who follows it.** Only the session's own commands and hooks follow the setting. The harness's git, extensions' programs and MCP servers stay refused.
- **The lease's `SandboxPolicy` carries it as `sysv_ipc`.** It is written only when true, so every lease that refuses it is written as before. A reader that does not know the field refuses only a lease that allows it, which fails closed ([11-rpc-protocol.md](../architecture/11-rpc-protocol.md), "What is a breaking change").
- **What the model is told.** A refused call's message names the setting ([06-permissions-and-sandbox.md](../architecture/06-permissions-and-sandbox.md)).

**Another process's priority, scheduling and limits cannot be changed.** These calls now change only the command's own process:

- **Covered:** `setpriority`, `sched_setparam`, `sched_setscheduler`, `sched_setattr`, `ioprio_set`, and `prlimit64` with a new limit. `sched_setattr` and `sched_setscheduler` set a niceness, or `SCHED_IDLE`, as well as `setpriority` does. A same-user `prlimit` could kill a process outside through its CPU limit.
- **Allowed:** `0`, or the command's own process id, which is the launcher's, since the launcher becomes the command.
- **Refused:** a whole user's (`PRIO_USER`), and a process group other than the caller's own (`0`).
- **Still allowed:** reading another's limits.
- **Cost:** a process or thread that names its own id, other than the command's first, is refused, where `0` works. `nice` uses `0`; Chromium, Electron and libuv name a thread by its id to set its niceness, and carry on when refused. `pthread_setschedparam`, or a thread made with a policy of its own, fails with `EPERM` on any thread but the first: realtime audio and some JVM options, rare in a build.
- **The CPUs stay allowed** (the maintainers, after the full review and its round): `sched_setaffinity`. glibc names a thread by its own id for it (`pthread_setaffinity_np`, and `pthread_create` with an affinity, which OpenMP's `OMP_PROC_BIND` and `OMP_PLACES` use), and a filter cannot tell a thread of the command's from another process. **A stated limit:** a command can change which CPUs the user's other processes run on. It is disruption, not escape.

**A lease, and the attribute ioctls, are refused.** `fcntl(F_SETLEASE)` would let a command learn when a process outside opens a file, and hold that open back. The `ioctl` requests that change a file's attributes through a descriptor opened only to read it are refused by number, in their 32-bit forms too:

- `FS_IOC_SETFLAGS`: immutable, append-only;
- `FS_IOC_FSSETXATTR`: the extended flags and project;
- `FS_IOC_SETVERSION`, and ext4's own `EXT4_IOC_SETVERSION`, which ext4 takes as the same;
- `FS_IOC_ENABLE_VERITY`: this leaves a file unwritable for good.

Landlock's `ioctl` right covers devices only. On the survey's file system the flags were set from outside; fs-verity was not supported there. **So are the requests that make a directory entry or change a directory's encryption through a descriptor opened only to read it** (found by the full review, reasoned from the kernel's source and not yet seen on a btrfs volume, [outstanding/btrfs-subvolumes-made-from-the-sandbox.md](../outstanding/btrfs-subvolumes-made-from-the-sandbox.md)):

- btrfs's subvolume and snapshot requests: create, snapshot, destroy (each in both forms), set the flags, and set as received (in its 64-bit and 32-bit sizes). btrfs makes a subvolume with a check of the user's rights alone, outside the hook Landlock judges a new entry by, so a confined command could put one outside the write roots: a package in `~/.local/lib/python3/site-packages` that runs later, outside the sandbox.
- `FS_IOC_SET_ENCRYPTION_POLICY`, which encrypts an empty directory of the user's.
- `FS_IOC_ADD_ENCRYPTION_KEY` and `FS_IOC_REMOVE_ENCRYPTION_KEY`, the file system's own `add_key`, which the filter refuses besides: removing a key the user alone added (as fscrypt's PAM module adds it) locks their encrypted directories for every process.
- btrfs's `BTRFS_IOC_DEFRAG` and `BTRFS_IOC_DEFRAG_RANGE`, which leave a file's content as it was but unshare the extents a snapshot or a reflink shares, which can fill the disk.
- `EXT4_IOC_MIGRATE`, which changes a file's mapping to extents for good.

Other requests of the generic, ext4, XFS, btrfs, f2fs and fscrypt sets were looked at in the kernel's source, after the full review and its round. Most that change a file go through a descriptor opened for writing, which Landlock judged when it was opened, or need a capability the command does not have (`FS_IOC_REMOVE_ENCRYPTION_KEY_ALL_USERS` among them). **Looked at and allowed**, since each leaves every file's content as it was and makes no entry, or acts only on a file of the user's own: `FIDEDUPERANGE` (its destination may be read-only where the user owns it; the content is the same by its definition), `EXT4_IOC_ALLOC_DA_BLKS`, `XFS_IOC_FREE_EOFBLOCKS`, and f2fs's pinning and atomic-write requests. bcachefs's subvolume requests may make an entry outside Landlock's hooks, as btrfs's do; bcachefs is no longer in the mainline kernel, and they are left to the hardening pass with btrfs's.

**Locks are a stated limit.** `flock` and POSIX record locks on a file the command may read are not refused. Seccomp cannot see a path, and cargo, git and npm lock files inside the workspace. A lock is advisory: it stops nothing that does not ask for it. At worst it makes a program outside wait.

**What it costs.** A command's start reads the mount table and lists the directories on the way to each tree it leaves out (`/` alone, where `/dev` is the only one). Both were measured, with the build tools above confined, in [steps/sandbox-fixes/answered.md](../steps/sandbox-fixes/answered.md).
