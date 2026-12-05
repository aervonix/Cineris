//! The administrator's anchor at the command line (the signed approvals'
//! fourth pull request; `docs/steps/signed-approvals/parts/admin-anchor.md`,
//! C2 and C5): what `approvals status` says of it, what `approvals setup`
//! offers once the password is chosen, and what `approvals reset` says
//! where one is set.
//!
//! The harness never runs `sudo` to install it. It prints one command for
//! the person to run in their own shell, waits for `Enter`, and reads the
//! anchor back through the administrator's check.
//!
//! Two programs are started here, each found in the system's own folders
//! (never the user's `PATH`, where a program of the model's could stand in
//! for it) and started by its absolute path, with nothing of the user's
//! environment: `sudo -n true`, whose success is the `NOPASSWD` warning,
//! and `id -Gn`, which names the groups the user's account is in where
//! they come from a directory service (NSS) the anchor's own check does not
//! read (`docs/security.md`, section 12).

use std::path::Path;

use cineris_core::signed::Verifier;
use cineris_core::signed::anchor::{Anchor, AnchorError, Holding, ROOT_GROUPS};
use cineris_protocol::ids::Timestamp;

/// What `approvals status` says of the anchor, from what was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AnchorStatus {
    /// The anchor's file, as shown: `None` when its place could not be told.
    pub(crate) file: Option<String>,
    /// What the file holds: `None` when there is none, its fingerprint and
    /// when it was made, or why it is not used.
    pub(crate) read: Result<Option<(String, Timestamp)>, String>,
    /// Whether it holds where this runs.
    pub(crate) holding: Holding,
    /// Whether `sudo -n true` succeeded.
    pub(crate) nopasswd: bool,
    /// What the core this status started did with the anchor: opened the
    /// approvals with it, or asked for the password and why; `None` where
    /// it did neither (C4).
    pub(crate) opens: Option<String>,
}

impl AnchorStatus {
    /// What this machine says of the anchor at `file`.
    pub(crate) fn read(file: Option<&Path>) -> Self {
        let read = match file {
            None => Err("its place could not be told".to_owned()),
            Some(file) => match Anchor::read(file) {
                Ok(None) => Ok(None),
                Ok(Some(anchor)) => Ok(Some((anchor.fingerprint(), anchor.made_at().clone()))),
                Err(why) => Err(why.to_string()),
            },
        };
        Self {
            file: file.map(|file| file.display().to_string()),
            read,
            holding: cineris_core::signed::anchor::holds_here(),
            nopasswd: nopasswd(),
            opens: None,
        }
    }

    /// What `core`, started for the status, did with the anchor (C4): its
    /// approvals open from its start can only be the anchor's, since a
    /// status types no password.
    pub(crate) fn of_core(mut self, core: &cineris_core::Core) -> Self {
        self.opens = if core.approvals_open() {
            Some(
                "A session opens your approvals with it as it starts, without your password: it \
                 checked every store that carries a signature just now."
                    .to_owned(),
            )
        } else {
            core.anchor_fallback()
                .map(|why| format!("A session asks for your password as it opens, since {why}."))
        };
        self
    }
}

/// The lines `approvals status` says of the anchor.
pub(crate) fn status_lines(status: &AnchorStatus) -> String {
    let at = status
        .file
        .as_deref()
        .map(|file| format!(" (`{}`)", cineris_base::in_code(file)))
        .unwrap_or_default();
    let mut text = match &status.read {
        Ok(None) => format!("Administrator's anchor: none is set{at}.\n"),
        Ok(Some((fingerprint, made_at))) => format!(
            "Administrator's anchor: set{at}, key {fingerprint}, made {made_at}. Whether your \
             password makes its key is checked at your next approval: a yes signed with another \
             key is refused.\n"
        ),
        Err(why) => format!("Administrator's anchor: not used{at}: {why}\n"),
    };
    if let Some(opens) = &status.opens {
        text.push_str(&format!("{opens}\n"));
    }
    match &status.holding.refusal {
        None => text.push_str("An anchor holds here.\n"),
        Some(why) => text.push_str(&format!("An anchor does not hold here: {why}.\n")),
    }
    for warning in &status.holding.warnings {
        text.push_str(&format!("Warning: {warning}.\n"));
    }
    if let Some(warning) = cineris_core::signed::anchor::sudo_warning(status.nopasswd) {
        text.push_str(&format!("Warning: {warning}.\n"));
    }
    text
}

/// What `id -Gn` gave, for set-up's offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Groups {
    /// Not asked: Windows, which has no such groups.
    NotAsked,
    /// Its output.
    Read(String),
    /// It could not be run, or failed.
    Unread,
}

/// `microk8s`, whose members run `kubectl` against the cluster and so a
/// privileged pod, which is root: set-up asks for it beside the groups the
/// anchor's holding refuses, which do not name it.
pub(crate) const MICROK8S: &str = "microk8s";

/// The groups of `id -Gn`'s `output` that give root with no password
/// ([`ROOT_GROUPS`], and [`MICROK8S`]), in its order.
pub(crate) fn root_groups_in(output: &str) -> Vec<&str> {
    output
        .split_whitespace()
        .filter(|group| ROOT_GROUPS.contains(group) || *group == MICROK8S)
        .collect()
}

/// Whether set-up offers the anchor: where it holds (`holding`), and on
/// Linux where `id -Gn` names none of the groups that give root. Why not,
/// a sentence, otherwise.
pub(crate) fn offer(holding: &Holding, groups: &Groups) -> Result<(), String> {
    if let Some(why) = &holding.refusal {
        return Err(why.clone());
    }
    match groups {
        Groups::NotAsked => Ok(()),
        Groups::Unread => Err(
            "`id -Gn` could not be run, so a group that gives root with no password cannot be \
             ruled out"
                .to_owned(),
        ),
        Groups::Read(output) => match root_groups_in(output).first() {
            None => Ok(()),
            Some(group) => Err(format!(
                "`id -Gn` says your account is in the `{group}` group, which gives root with no \
                 password"
            )),
        },
    }
}

/// `text` in single quotes, for a POSIX shell.
fn sh_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `text` in single quotes, for PowerShell.
fn ps_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The SID of the Administrators group, which owns the folders and the file.
const ADMINISTRATORS: &str = "S-1-5-32-544";

/// The SID of the system's own account.
const SYSTEM: &str = "S-1-5-18";

/// The command that installs the anchor `text` at `file`, for the person to
/// run in their own shell: on Linux one `sudo install`, ending with `sudo
/// -k` so that the terminal it ran in keeps no credential for another
/// program to use; on Windows an elevated PowerShell script. `None` on
/// Windows when `file` is not where an anchor is (`<program
/// data>\cineris\anchors\<SID>.pub`).
pub(crate) fn install_command(file: &Path, text: &str, windows: bool) -> Option<String> {
    if !windows {
        let mut text = text.to_owned();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        return Some(format!(
            "sudo install -D -m 0644 -o root -g root /dev/stdin {} <<'END'\n{text}END\nsudo -k\n",
            sh_quoted(&file.to_string_lossy())
        ));
    }
    let anchors = file.parent()?;
    let cineris = anchors.parent()?;
    let sid = file.file_stem()?.to_str()?;
    let well_formed =
        sid.starts_with("S-") && sid[2..].chars().all(|c| c.is_ascii_digit() || c == '-');
    if !well_formed {
        return None;
    }
    let (cineris, anchors) = (
        ps_quoted(&cineris.to_string_lossy()),
        ps_quoted(&anchors.to_string_lossy()),
    );
    let file = ps_quoted(&file.to_string_lossy());
    // Each folder is made, or taken from whoever made it (a user may have
    // made `cineris` first): its owner the Administrators group, its list
    // the Administrators' and the system's full control and the user's
    // read, with nothing inherited. Then the file is written afresh, and
    // inherits that list.
    Some(format!(
        "$ErrorActionPreference = 'Stop'\n\
         $tools = Join-Path $env:SystemRoot 'System32'\n\
         foreach ($folder in @({cineris}, {anchors})) {{\n\
         \x20 if (Test-Path -LiteralPath $folder) {{\n\
         \x20   if ((Get-Item -LiteralPath $folder -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {{ throw \"$folder is a link: remove it, then run this again\" }}\n\
         \x20 }} else {{ New-Item -ItemType Directory -Path $folder | Out-Null }}\n\
         \x20 & \"$tools\\takeown.exe\" /F $folder /A | Out-Null; if ($LASTEXITCODE) {{ throw \"$folder could not be taken\" }}\n\
         \x20 & \"$tools\\icacls.exe\" $folder /reset | Out-Null; if ($LASTEXITCODE) {{ throw \"$folder's list could not be reset\" }}\n\
         \x20 & \"$tools\\icacls.exe\" $folder /inheritance:r /grant:r '*{ADMINISTRATORS}:(OI)(CI)F' '*{SYSTEM}:(OI)(CI)F' '*{sid}:(OI)(CI)RX' | Out-Null; if ($LASTEXITCODE) {{ throw \"$folder's list could not be set\" }}\n\
         }}\n\
         if (Test-Path -LiteralPath {file}) {{ Remove-Item -LiteralPath {file} -Force }}\n\
         Set-Content -LiteralPath {file} -Encoding ascii -Value @'\n\
         {text}\n\
         '@\n",
        text = text.trim_end()
    ))
}

/// The command that removes the anchor at `file`: on Linux with `sudo`,
/// ending with `sudo -k`; on Windows in an elevated PowerShell.
pub(crate) fn remove_command(file: &Path, windows: bool) -> String {
    if windows {
        format!(
            "Remove-Item -LiteralPath {} -Force\n",
            ps_quoted(&file.to_string_lossy())
        )
    } else {
        format!(
            "sudo rm -f {}\nsudo -k\n",
            sh_quoted(&file.to_string_lossy())
        )
    }
}

/// What set-up's offer says, on Linux, before it asks: the anchor holds
/// only while root is out of the reach of the person's programs, and a
/// `sudo` password typed in a shell they can change is not
/// (`docs/security.md`, §3, the residuals). Windows refuses an
/// administrator's account outright, so there is nothing to say.
pub(crate) fn sudo_caution(windows: bool) -> Option<&'static str> {
    (!windows).then_some(
        "The anchor is only as strong as root is out of the reach of the programs you run. A \
         program of yours can change the shell you type `sudo` in (put its own `sudo` first on \
         your `PATH`, or add an alias to the shell's start-up file) and so learn your `sudo` \
         password. If you use `sudo` from the shell you run Cineris in, install the anchor from \
         another account or a root console.",
    )
}

/// Where each command is run, after a colon.
pub(crate) fn where_to_run(windows: bool) -> &'static str {
    if windows {
        "in a PowerShell window opened with \"Run as administrator\""
    } else {
        "in another terminal, as a user who may use `sudo` (it ends with `sudo -k`, so that the \
         terminal keeps no `sudo` credential for another program of yours to use)"
    }
}

/// What set-up says once the person ran the command: the anchor read back
/// through the administrator's check, and whether it is of the key just
/// set up (`verifier`, made at `made_at`).
pub(crate) fn installed(
    read: Result<Option<Anchor>, AnchorError>,
    verifier: &Verifier,
    made_at: &Timestamp,
) -> String {
    match read {
        Ok(Some(anchor))
            if anchor.fingerprint() == verifier.fingerprint() && anchor.made_at() == made_at =>
        {
            "The administrator's anchor is installed, and it is of your key: a session opens your \
             approvals with it, without your password. Each approval you give still asks for \
             your password.\n"
                .to_owned()
        }
        Ok(Some(anchor)) => format!(
            "The administrator's anchor there names another key (key {}, made {}), not the one \
             your password makes: each approval you give is refused until it is replaced. Run \
             the command again.\n",
            anchor.fingerprint(),
            anchor.made_at()
        ),
        Ok(None) => "No administrator's anchor was found: nothing was installed. Your approvals \
                     work with your password alone, and a session that has approvals to use asks \
                     for it when it opens.\n"
            .to_owned(),
        Err(why) => format!("The administrator's anchor is not used: {why}\n"),
    }
}

/// What a reset says where an anchor is set at `file`: that it does not
/// revoke what the old key signed, and the two commands, one to remove the
/// anchor and one to install the new key's (`install`, the command
/// [`install_command`] gives).
pub(crate) fn after_reset(file: &Path, install: Option<&str>, windows: bool) -> String {
    let mut text = format!(
        "An administrator's anchor is set (`{}`), and it still names your old key. A reset does \
         not revoke what the old key signed: that still checks with the anchor, without your \
         password, until an administrator replaces or removes it. Until then each approval you \
         give is refused.\nTo remove it, run this {}:\n\n{}\n",
        cineris_base::in_code(&file.display().to_string()),
        where_to_run(windows),
        remove_command(file, windows)
    );
    if let Some(install) = install {
        text.push_str(&format!(
            "To install your new key's anchor in its place, run this {}:\n\n{install}\n",
            where_to_run(windows)
        ));
    }
    text
}

/// Whether `sudo -n true` succeeds: a `sudo` rule with `NOPASSWD`. Never
/// on Windows, or where there is no `sudo` in the system's folders.
pub(crate) fn nopasswd() -> bool {
    system_program("sudo", &["-n", "true"]).is_some_and(|(ok, _)| ok)
}

/// The groups `id -Gn` names, on Linux.
pub(crate) fn id_groups() -> Groups {
    if cfg!(windows) {
        return Groups::NotAsked;
    }
    match system_program("id", &["-Gn"]) {
        Some((true, output)) => Groups::Read(output),
        _ => Groups::Unread,
    }
}

/// The system's own folders, where `sudo` and `id` are looked for: never
/// the user's `PATH`.
const SYSTEM_FOLDERS: [&str; 4] = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"];

/// `name` from the system's own folders, started by its absolute path with
/// `arguments`, no input, an environment of `PATH` alone and its errors
/// dropped: whether it succeeded, and what it wrote. `None` on Windows,
/// where there is none, or when it could not be started.
#[allow(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "one short system program, at a subcommand the person ran, before anything else"
)]
fn system_program(name: &str, arguments: &[&str]) -> Option<(bool, String)> {
    if cfg!(windows) {
        return None;
    }
    let folders: Vec<std::path::PathBuf> = SYSTEM_FOLDERS.iter().map(Into::into).collect();
    let program = cineris_base::program::find(&folders, name, false)?;
    let output = std::process::Command::new(&program)
        .args(arguments)
        .env_clear()
        .env("PATH", SYSTEM_FOLDERS.join(":"))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    Some((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    ))
}

#[cfg(test)]
mod tests;
