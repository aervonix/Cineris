# Signed approvals, part: the administrator's anchor, its check, its type and where it holds

The first part of the fourth pull request, which builds the administrator's anchor designed in [admin-anchor.md](admin-anchor.md) (the calls C1 to C5 in [third-pr-calls.md](third-pr-calls.md), "C"). This part builds C1, C3 and the type-level part of C4; a second part wires them into the core and the command line (set-up, status, the open, the fallback and the yes), and writes the rest of the docs.

## What was built

- **The managed file's check moved to `cineris-base`** (C1): `cineris_base::admin_file`. It is the check of [08-configuration.md](../../../architecture/08-configuration.md), "The managed file is an administrator's", moved whole: the walk and `unix_refusal` on Linux, the owners and Windows's own access check on Windows, the old rule that any group's write refuses ([a-managed-file-writable-by-a-group-the-user-is-not-in-is-not-used](../../../outstanding/a-managed-file-writable-by-a-group-the-user-is-not-in-is-not-used.md)). `cineris-config`'s load calls `admin_file::check` where it called `managed::check`, and nothing in its behaviour changed; its test convenience (a test's own managed file read unchecked, `Dirs::check_managed_config`) stays in `cineris-config`. New beside it: `admin_file::read`, which gives a file's bytes only when the check passes, at most 64 KiB. No crate edge was added.
- **What a Windows token says of the account** (C3): `private::windows` reads the process's token's elevation type, `TokenIsElevated`, whether it holds the Administrators group enabled or for deny only, and which of `SeBackupPrivilege`, `SeRestorePrivilege`, `SeTakeOwnershipPrivilege` and `SeDebugPrivilege` it holds, enabled or not, as plain values (`admin_file::WindowsToken`). It is the module of `cineris-base` that already reads tokens and access lists; no module was added to those that may use `unsafe`, and no feature of `windows-sys` and no dependency.
- **`cineris_policy::signed::Anchor`** (C1): `Anchor::read(path)` is its only constructor, built on `admin_file::read`. The file is the public key in hexadecimal and a `made_at` line, read strictly (unknown keys, a key that is not 64 hexadecimal digits, a `made_at` that is not a time in UTC, a file that is not text: each refuses). `anchor_text` gives the text set-up prints, never an `Anchor`. `anchor_path()` finds the user's file: `/etc/cineris/anchors/<euid>.pub` on Linux (the effective user id from `/proc/self/status`), `<program data>\cineris\anchors\<SID>.pub` on Windows (the folder the system records, the SID from the token); `anchor_path_at` builds it from its facts.
- **Where it holds** (C3): `holds_here()` reads the facts and `holding(&PlaceFacts)` judges them; each condition is a pure function of its own, with a real reader:
  - `namespace_refusal`: `/proc/self/uid_map` must be one line of the numbers 0, 0 and 4294967295, read as numbers; unreadable refuses.
  - `wsl_refusal`: on WSL (`osrelease` naming Microsoft, or `WSL_DISTRO_NAME` or `WSL_INTEROP` set), `WSLInterop` or `WSLInterop-late` reading `enabled` refuses, and so does either that cannot be read or reads something else, and `binfmt_misc`'s own `status` that cannot be read.
  - `group_refusal`: a user holding (the `Gid:` and `Groups:` lines of `/proc/self/status`) or listed in (`/etc/group`'s members, or the primary group of `/etc/passwd`) `docker`, `lxd`, `incus-admin`, `libvirt` or `disk` is refused; any of the three that cannot be read refuses.
  - `token_refusal`: only a standard user, not elevated: `TokenElevationTypeDefault`, not elevated, the Administrators group neither enabled nor deny-only, and none of the four privileges.
  - `sudo_warning(nopasswd)`: the warning for `sudo -n true` succeeding. Asking it starts a process, so it is for the command line, never the open.
- **C4, in a commit of its own that can be dropped** ("C4 is the owner's: …"): `Verifier::from_anchor(&Anchor)`, documented as the one exception to the review's finding 10, safe only because an `Anchor` is made only by the check; `opening_verifier(anchor, typed)`, which takes no key file; and `Anchor::is_made_by(&PersonKey)`, for the core to refuse a yes with another key.

## The interfaces the second part uses

```rust
// cineris-base
pub mod admin_file {
    pub enum Verdict { Missing, Administrators, NotAdministrators(String), Unreadable(io::Error) }
    pub fn check(file: &Path) -> Verdict;
    pub const MAX_BYTES: u64; // 64 KiB
    pub enum AdminFileError { Missing { path }, NotAdministrators { path, why }, Unreadable { path, source }, TooLarge { path, bytes } }
    pub fn read(path: &Path) -> Result<Vec<u8>, AdminFileError>;
    pub enum ElevationType { Default, Full, Limited, Other(i32) }
    pub struct WindowsToken { elevation_type, elevated, administrators_enabled, administrators_deny_only, privileges: Vec<&'static str> }
    pub const WRITE_PAST_A_LIST: [&str; 4];
    #[cfg(windows)] pub fn windows_token() -> io::Result<WindowsToken>;
    // and, as before in cineris-config: Kind, UnixEntry, unix_refusal, Role, WindowsEntry, rights, windows_refusal
}

// cineris-policy, signed (Anchor and AnchorError re-exported there)
pub mod anchor {
    pub struct Anchor; // no public constructor but read
    impl Anchor {
        pub fn read(path: &Path) -> Result<Option<Anchor>, AnchorError>; // None: no file
        pub fn fingerprint(&self) -> String;
        pub fn made_at(&self) -> &Timestamp;
        pub fn is_made_by(&self, key: &PersonKey) -> bool;              // C4
    }
    pub enum AnchorError { NotAdministrators { path, why }, Unreadable { path, problem }, NotUnderstood { path, problem } }
    pub fn anchor_text(key: &Verifier, made_at: &Timestamp) -> String;
    pub const LINUX_FOLDER: &str; // "/etc/cineris/anchors"
    pub enum Place<'a> { Linux { euid: u32 }, Windows { program_data: &'a Path, sid: &'a str } }
    pub fn anchor_path_at(place: Place<'_>) -> Option<PathBuf>;
    pub fn anchor_path() -> io::Result<PathBuf>;
    pub fn effective_uid(status: &str) -> Option<u32>;
    pub struct Holding { pub refusal: Option<String>, pub warnings: Vec<String> } // holds()
    pub enum PlaceFacts { Linux(LinuxFacts), Windows(Result<WindowsToken, String>) } // read()
    pub fn holding(facts: &PlaceFacts) -> Holding;
    pub fn holds_here() -> Holding;
    pub fn sudo_warning(nopasswd: bool) -> Option<String>;
    pub fn opening_verifier(anchor: Option<&Anchor>, typed: Option<&PersonKey>) -> Option<Verifier>; // C4
    // the pure parts: namespace_refusal, wsl_refusal, group_refusal, token_refusal,
    // held_groups, passwd_user, Interop::from_read, LinuxFacts, WslFacts, GroupFacts
}
impl Verifier { pub fn from_anchor(anchor: &Anchor) -> Verifier; } // C4
```

`AnchorError::NotAdministrators`'s `why` is the managed file's sentence; its message ends "It must be a file only an administrator can change", for the warning the session gives once.

## The constructor rule

**Moved into `cargo xtask rules` after the review** (`xtask/src/rules/makers.rs`, read by token; the blind spots below are closed there, and this test is gone). **After the second review** (of the second part), which found five more ways past it (a kept type's name or `Self` passed as a function, a maker nested in another function or in a trait's `impl`, a field written), each kept type moved into a module of its own with no module below it, `signed/verifier.rs` and `signed/anchor/made.rs`, so that the compiler keeps the rest of the crate from its fields and its constructor; the one way from bytes to a `Verifier` is `Verifier::from_key_bytes`, `pub(super)`, which only `PersonKey::verifier` and `Verifier::from_anchor` may call, and the rule holds the two modules and those callers ([testing-and-ci.md](../../../testing-and-ci.md), the repository's rules). What follows is what the first test was. The design asks that the rules check fail on any other constructor of `Anchor` or `Verifier`. It was a test in `cineris-policy` rather than a rule of `xtask`, which this part did not touch: `signed::anchor::tests::nothing_else_makes_an_anchor_or_a_verifier` reads every `.rs` file under a crate's `src` and fails on a struct literal or a `Self` constructor of either in any function of their modules but `PersonKey::verifier`, `Verifier::from_anchor` and `anchor_from_text`; on a call of `anchor_from_text` from anywhere but `Anchor::read`; on a field of either made public; on a `Deserialize` or `Default` derive on either; and on a literal of either in any other crate's sources. The fields' privacy already keeps every other module from writing one; the test holds the two modules themselves. It is line-based, not a parser: a constructor written across lines in a shape it does not read (a macro that expands to one) would pass it, and moving it to `cargo xtask rules`, which reads by token, would close that.

## Tests

| Test | What it shows |
|---|---|
| `cineris-base admin_file::tests::on_linux_*`, `on_windows_*` (seven, moved from `cineris-config`'s `managed::tests`) | Each system's rule from its facts, on every system; the Linux walk on the real file system |
| `cineris-base admin_file::tests::on_linux_a_file_of_the_users_is_refused_and_one_of_roots_passes` | A file of the test user's is refused by `check` and by `read`; `/etc/passwd` passes and is read; a missing file is `Missing` |
| `cineris-policy signed::anchor::tests::an_anchors_text_is_read_back_strictly` | The format, and each malformed variant refused |
| `…::an_anchor_the_user_could_change_is_refused` | A file of the user's at the anchor's place is refused by the check; none is no anchor |
| `…::a_file_of_an_administrators_that_is_no_anchor_is_not_understood` (Linux) | A file passing the check that is no anchor (`/etc/passwd`) is refused as not understood |
| `…::the_anchors_place_is_the_users_own_under_the_managed_folder` | Both systems' paths from their facts; a SID that is not `S`, digits and hyphens has none; the effective uid from `/proc/self/status` |
| `…::only_the_initial_user_map_holds` | The initial map, padded or not; another map, two lines, other numbers; none |
| `…::wsl_is_told_by_its_release_or_either_variable`, `…::wsl_refuses_interop_on_under_either_name_or_unknown`, `…::an_interop_files_first_line_is_its_state` | WSL told three ways; both interop names, enabled, disabled, missing and unreadable; `binfmt_misc` unreadable |
| `…::a_group_that_gives_root_refuses_held_or_listed`, `…::the_held_groups_and_the_user_are_read_from_their_files` | Each of the five groups held, listed as a member and as the primary group; another user, a longer name; what cannot be read |
| `…::on_windows_only_a_standard_user_not_elevated_holds` | A standard user; a filtered administrator (deny-only); an administrator with UAC off (enabled, not elevated); an elevated harness; each privilege alone; a token not read |
| `…::the_place_holds_only_when_every_fact_allows_it`, `…::the_facts_where_this_runs_are_read` | The conditions together; the real readers run |
| `…::what_the_anchors_key_signed_verifies_with_the_anchor_alone` (C4) | What the anchor's key signed verifies with `from_anchor`; another key's does not; `is_made_by`; `opening_verifier`'s three cases |
| `…::a_key_file_rewritten_to_an_old_anchors_key_changes_nothing` (C4) | The key file names an old key: the session opens with the anchor installed, and the old key's signatures do not verify |
| `…::nothing_else_makes_an_anchor_or_a_verifier` | The constructor rule, above |

A test cannot make a file of root's, so `Anchor::read` of a real anchor that passes the check is the second part's `sys_` test with `sudo` on the Linux runners ([admin-anchor.md](admin-anchor.md), "Tests").

## Breaks

`mutations/signed-approvals-admin-anchor-base.breaks`, a part list, now merged into `mutations/signed-approvals-admin-anchor.breaks`: the administrator's file read unchecked; the anchor read unchecked; the namespace not checked; the initial map not required; one interop name dropped; an unknown interop state taken as off; the UAC-style linked-token test put back in place of the standard-user test; the privileges not asked; one group (`disk`) dropped; a listed group not asked; another `Verifier` constructor; and, in the C4 commit, the anchor not used at the open and another key taken for the anchor's. The managed file's own breaks (`signed-approvals-managed-config`) were repointed to `cineris-base`'s file and tests.

**"The key file compared" is not a break here:** `opening_verifier` takes no key file, so there is no comparison in this part's code to put back. The guarantee is in its signature; the break belongs to the second part, where the core holds the key file beside the anchor.

## Left open

- **Root.** Settled by the review fixes, below.
- **Groups from other sources.** Membership is read from `/etc/group`, `/etc/passwd` and the process's own groups; a group an NSS source (sssd, LDAP) gives that is not held now is not seen. The process's held groups are seen whatever their source.
- **WSL's interop socket.** Settled by the review fixes: the anchor does not hold anywhere on WSL.

## Review fixes

The maintainers settled these findings of the review of this part on 2026-12-05; the constructor rule's move to `cargo xtask rules` is the session's, apart. They change C1 and C3, in commits after the C4 commit that are not part of it.

- **Root and capabilities (Linux).** `root_refusal(status)` refuses a harness whose effective user is root, and also one whose real, saved or file system user is (a process may set its effective user back to its real or saved one with no capability); and one whose `CapEff`, `CapPrm` or `CapAmb` in `/proc/self/status` is not empty. What cannot be read refuses. `LinuxFacts` holds the text of `/proc/self/status` beside `uid_map`, as `status`, and `holding` asks it after the namespace.
- **WSL: no anchor anywhere on WSL.** WSL is told as before (`osrelease` naming Microsoft, or `WSL_DISTRO_NAME` or `WSL_INTEROP` set), and refuses whatever interop's state: through the Windows drives, a program here can make Windows run `wsl.exe -u root` at the next log-on. `Interop`, `INTEROP_NAMES` and the reads of `binfmt_misc` are gone; `WslFacts` keeps the three facts that tell WSL.
- **The Windows folder chain.** `admin_file::check_below(root, file)` and `read_below(root, path)` ask of every folder from `root` down to the file's own, as `check` asks of the managed file's folder: owned by SYSTEM, the Administrators group or TrustedInstaller, no link or junction, and none of `DELETE`, `DELETE_CHILD`, `WRITE_DAC` and `WRITE_OWNER` the user's, each folder judged before anything below it is looked at. `chain_below(root, file)` gives the names asked and their roles, a pure function tested on every system; a file not below `root` is refused. On Linux the walk from `/` already asks of every folder. The anchor is read with `read_below` from the folder that holds `anchors` (`<program data>\cineris`); the managed file's `check` and `read` are as they were.
- **Windows privileges as an allow-list.** `WRITE_PAST_A_LIST` is replaced by `STANDARD_USER_PRIVILEGES`: `SeChangeNotifyPrivilege`, `SeShutdownPrivilege`, `SeUndockPrivilege`, `SeIncreaseWorkingSetPrivilege` and `SeTimeZonePrivilege`. Any other privilege the token holds, enabled or not, refuses. `WindowsToken::privileges` is now every privilege's name (`Vec<String>`), read with `LookupPrivilegeNameW`; one that cannot be named fails the read, which refuses.
- **`Anchor::read` asks `holds_here()` itself**, before any file is looked at, and refuses with `AnchorError::DoesNotHold { reason }`. Its tests reach it through a private function of the module, `read(path, &Holding)`, which takes a path, never bytes, and reads only through the administrator's check; nothing outside the module can call it in any build.
- **Groups.** `microk8s` joins the Linux groups. On Windows a token holding Hyper-V Administrators (`S-1-5-32-578`), enabled or for deny only, is refused (`WindowsToken::hyper_v_administrators`). `docker-users` is a residual that `security.md` states.
- **WSL told by its marks too** (a narrowing, after the second review). A WSL 2 with a custom kernel, run from a systemd unit or with a cleared environment, said nothing by its release or variables. `WslFacts` also holds whether `/proc/sys/fs/binfmt_misc/WSLInterop`, `/proc/sys/fs/binfmt_misc/WSLInterop-late` or `/run/WSL` exists (existence only, never their content; one that cannot be looked at counts as there), and any of them refuses.

### The interfaces that changed

```rust
// cineris-base, admin_file
pub fn chain_below(root: &Path, file: &Path) -> Option<Vec<(PathBuf, Role)>>;
pub fn check_below(root: &Path, file: &Path) -> Verdict;
pub fn read_below(root: &Path, path: &Path) -> Result<Vec<u8>, AdminFileError>;
pub const STANDARD_USER_PRIVILEGES: [&str; 5];   // in place of WRITE_PAST_A_LIST
pub struct WindowsToken { elevation_type, elevated, administrators_enabled, administrators_deny_only,
                          hyper_v_administrators: bool, privileges: Vec<String> }

// cineris-policy, signed::anchor
pub enum AnchorError { DoesNotHold { reason: String }, NotAdministrators { .. }, Unreadable { .. }, NotUnderstood { .. } }
pub struct LinuxFacts { pub uid_map: Option<String>, pub status: Option<String>, pub wsl: WslFacts, pub groups: GroupFacts }
pub struct WslFacts { pub osrelease: Option<String>, pub distro_name_set: bool, pub interop_set: bool }
pub fn root_refusal(status: Option<&str>) -> Option<String>;
pub const ROOT_GROUPS: [&str; 6];                 // microk8s added
// gone: Interop, INTEROP_NAMES
```

### Tests added or changed

| Test | What it shows |
|---|---|
| `cineris-base admin_file::tests::below_a_root_every_folder_from_the_root_down_is_asked` | The chain from `<program data>\cineris` to the anchor: the root, `anchors`, the file; the managed file's; none for a file not below the root, which `check_below` refuses |
| `…::on_windows_a_cineris_folder_of_the_users_or_a_link_refuses_the_chain` | The chain's top, a `cineris` folder the user owns or that is a link, refused; each of the four rights over it refused |
| `…::on_linux_a_file_of_the_users_is_refused_and_one_of_roots_passes` | Also `read_below` |
| `cineris-policy signed::anchor::tests::root_or_a_capability_refuses_the_anchor` | Root as the effective, real or saved user; each of the three capability sets; the inherited and bounding sets do not refuse; unreadable, a line gone and a garbled one refuse |
| `…::wsl_is_refused_whatever_its_interop_by_its_release_or_either_variable` | Each sign of WSL refuses with nothing of interop's asked, and says why in the person's terms |
| `…::on_windows_only_a_standard_user_not_elevated_holds` | A standard user's five privileges hold, and fewer; each of twelve others, alone or beside them, refuses; Hyper-V Administrators refuses |
| `…::a_group_that_gives_root_refuses_held_or_listed` | `microk8s` held, listed and primary |
| `…::where_the_anchor_does_not_hold_nothing_is_read` | Through the seam: a file not there, the user's and root's are each refused as not holding, with the reason |
| `…::reading_the_anchor_asks_where_it_runs` | `Anchor::read` refuses as `holds_here` does where it runs, and reads where it holds |
| `…::the_place_holds_only_when_every_fact_allows_it` | Root, a capability, an unreadable status, `WSL_INTEROP` alone and `microk8s` each refuse together with the other facts |

The reviewer's probes are turned: root no longer passes `holding`; WSL with interop off, and WSL with `WSL_INTEROP` set and nothing registered, refuse; `microk8s` refuses.

### Breaks

Added to the base part list (now in `mutations/signed-approvals-admin-anchor.breaks`): the chain's grandparent not checked; `Anchor::read` not asking `holds_here`; the refusal not heeded before reading; root passed; the capabilities not read; WSL taken as holding; the privilege allow-list widened; Hyper-V Administrators not asked; `microk8s` dropped. The two interop breaks are gone with the interop reading, `privileges-not-asked` became `privilege-allow-list-widened`, and `admin-file-read-unchecked` and `anchor-read-unchecked` follow their code. Every break is of code every system builds.

**`read-not-asking-holds-here` is caught only where the anchor does not hold.** No test can make `holds_here` refuse on every machine, so its test compares `Anchor::read` with `holds_here` where it runs: it bites on WSL, as root, in `docker` (the hosted Linux runners' user is) and on an administrator's Windows account (the hosted Windows runners'), and on a native Linux machine where the anchor holds the break survives.
