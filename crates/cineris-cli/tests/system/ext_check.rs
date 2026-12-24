//! The hidden subcommand `__ext-check`: the real binary run as the checks'
//! child of an extension nobody has approved yet (step 29's design,
//! section 2). It is given a proposal on its standard input and writes its
//! report, having shed what it can first: on Linux the test reads the
//! child's own flags from `/proc` once it has answered (it is a zombie the
//! test has not reaped, so its status is still there); on Windows it reads
//! the integrity level of the child's token through the handle the test
//! holds.
//!
//! The proposal runs the whole check path inside the shed process: its
//! evaluation, a test whose host call the stub answers, a script that asks
//! for the date (with no time zone file to read) and a random number, and
//! a test that fails. A syntax error comes back with its line.

#![cfg_attr(
    windows,
    allow(
        unsafe_code,
        reason = "the child's integrity level is read from its token, which only the Windows API \
                  reaches"
    )
)]

use std::io::{Read, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::CINERIS;

fn workspace() -> &'static str {
    if cfg!(windows) {
        r"C:\work\app"
    } else {
        "/work/app"
    }
}

/// The checks' input of a proposal whose `main.js` is `script`, with
/// `tests`: one line of JSON, as the core writes it.
fn input(script: &str, tests: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&json!({
        "name": "probe",
        "kind": "proposal",
        "files": {
            "extension.toml": "api = 1\nname = \"probe\"\nversion = \"0.1.0\"\nmain = \"main.js\"\n\n[capabilities]\nexec = [\"gh\"]\n",
            "main.js": script,
        },
        "tests": tests,
        "workspace": workspace(),
    }))
    .unwrap();
    bytes.push(b'\n');
    bytes
}

/// What the child did: its report, its exit, its errors, and what the test
/// saw of how it shed, read while it was still there.
struct Answered {
    report: Value,
    success: bool,
    errors: String,
    shed: Shed,
}

/// Runs `cineris __ext-check` bare of environment, gives it `input`, reads
/// its report to its end, looks at how it shed, and only then reaps it.
fn check(input: &[u8]) -> Answered {
    let mut child = Command::new(CINERIS)
        .arg("__ext-check")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start cineris __ext-check");
    let mut stdin = child.stdin.take().unwrap();
    let bytes = input.to_vec();
    let sender = std::thread::spawn(move || {
        let _ = stdin.write_all(&bytes);
    });
    let mut errors = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = errors.read_to_string(&mut text);
        text
    });
    let mut out = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut out)
        .expect("read the report");
    // Its report is written whole: it has shed, and has not been reaped.
    let shed = shed_of(&child);
    let status = child.wait().expect("wait for the child");
    sender.join().unwrap();
    let errors = errors.join().unwrap();
    Answered {
        report: serde_json::from_slice(&out).unwrap_or(Value::Null),
        success: status.success(),
        errors,
        shed,
    }
}

/// The proposal's whole check path runs in the child that shed: the
/// evaluation, a test whose `exec` the stub answers, the date and a random
/// number, and a test that fails; and a syntax error is said with its
/// line.
#[test]
fn sys_ext_check_runs_a_proposal_in_a_child_that_has_shed() {
    let script = "cineris.tool({ name: 't', description: 'views an issue', run: async (args) => {\n\
        const out = await cineris.exec('gh', ['issue', 'view', args.n]);\n\
        const now = new Date();\n\
        return { text: out.stdout, dated: now.getTime() > 0 && now.toString().length > 0, \
                 random: Math.random() < 1 };\n\
        } });\n";
    let answer = json!([{
        "function": "exec",
        "result": {"code": 0, "stdout": "issue 7", "stderr": "", "stdoutCut": false,
                   "stderrCut": false, "timedOut": false}
    }]);
    let answered = check(&input(
        script,
        &json!([
            {
                "name": "views issue 7",
                "target": {"tool": "t"},
                "input": {"n": "7"},
                "answers": answer,
                "expect": {"result": {"text": "issue 7", "dated": true, "random": true}}
            },
            {
                "name": "expects another",
                "target": {"tool": "t"},
                "input": {"n": "7"},
                "answers": answer,
                "expect": {"result": 2}
            }
        ]),
    ));
    assert!(answered.success, "{}", answered.errors);
    let report = &answered.report;
    assert_eq!(report["evaluation"]["outcome"], "registered", "{report:#}");
    assert_eq!(
        report["registration"]["tools"][0]["name"], "t",
        "{report:#}"
    );
    let tests = report["tests"].as_array().unwrap();
    assert_eq!(tests[0]["passed"], true, "{report:#}");
    assert_eq!(tests[0]["calls"][0]["function"], "exec", "{report:#}");
    assert_eq!(tests[1]["passed"], false, "{report:#}");
    answered.shed.assert_shed();

    let broken = check(&input(
        "cineris.tool({ name: 't',\n  run: ( => 1 });",
        &json!([]),
    ));
    assert!(broken.success, "{}", broken.errors);
    let evaluation = &broken.report["evaluation"];
    assert_eq!(evaluation["outcome"], "syntax", "{evaluation:#}");
    assert_eq!(evaluation["file"], "main.js");
    assert_eq!(evaluation["line"], 2, "{evaluation:#}");
    assert!(evaluation["column"].as_u64().unwrap() > 0);
}

/// Two memory errors of the script engine before `rquickjs` 0.15
/// (RUSTSEC-2026-0709), in the child that runs code nobody has approved: a
/// map cleared with a walker of its own held by a record, and a registry
/// that forgets a chain of entries, each freed once. On the engine before
/// they ended the child, or worse.
#[test]
fn sys_ext_check_frees_what_a_script_drops_once() {
    let script = "const seats = new Map([['front', null], ['back', null]]);\n\
        let walker = seats.entries(); walker.next(); walker.next();\n\
        seats.delete('back'); seats.set('front', { walker }); walker = null;\n\
        seats.clear();\n\
        const registry = new FinalizationRegistry(() => {});\n\
        const ticket = {}, anchor = {}; let link = anchor;\n\
        for (let i = 0; i < 4; i++) {\n\
          const next = { i }; registry.register(link, next, ticket); link = next;\n\
        }\n\
        link = null;\n\
        const forgot = registry.unregister(ticket);\n\
        cineris.tool({ name: 't', description: 'what is left', run: () => [seats.size, forgot] });\n";
    let answered = check(&input(
        script,
        &json!([{
            "name": "what is left",
            "target": {"tool": "t"},
            "input": {},
            "answers": [],
            "expect": {"result": [0, true]}
        }]),
    ));
    assert!(answered.success, "{}", answered.errors);
    let report = &answered.report;
    assert_eq!(report["evaluation"]["outcome"], "registered", "{report:#}");
    assert_eq!(report["tests"][0]["passed"], true, "{report:#}");
    answered.shed.assert_shed();
}

/// `cineris ext add` evaluates the folder it is given in the checks' child,
/// never in its own process: the script reads its time zone, which the
/// command's own process has from `TZ` and the child, with no environment
/// and no file it may open once it has shed, does not have, and names its
/// tool by what it read.
#[cfg(target_os = "linux")]
#[test]
fn sys_ext_add_evaluates_a_folder_in_the_checks_child() {
    let machine = crate::Machine::new("ext_add_child");
    let folder = machine.workspace.join("zoned");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"zoned\"\nversion = \"0.1.0\"\nmain = \"main.js\"\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("main.js"),
        "const offset = new Date().getTimezoneOffset();\n\
         cineris.tool({ name: offset === 0 ? 'in_utc' : 'in_local_time', \
         description: 'where it was evaluated', run: () => offset });\n",
    )
    .unwrap();
    let path = folder.to_string_lossy().into_owned();
    let output = machine
        .command(&["ext", "add", &path])
        .env("TZ", "XYZ-9")
        .output()
        .expect("the binary runs");
    let run = crate::Run::of(output);
    // No terminal and no hash: shown, and nothing done.
    run.expect_code(2);
    assert!(run.stdout.contains("`in_utc`"), "{}", crate::shown(&run));
    assert!(
        !machine
            .dirs()
            .config
            .unwrap()
            .join("extensions/zoned")
            .exists()
    );
}

/// How the child shed, as the test saw it.
#[cfg(target_os = "linux")]
struct Shed(String);

#[cfg(target_os = "linux")]
fn shed_of(child: &std::process::Child) -> Shed {
    Shed(std::fs::read_to_string(format!("/proc/{}/status", child.id())).unwrap_or_default())
}

#[cfg(target_os = "linux")]
impl Shed {
    /// Its seccomp filter is on, and it cannot gain privileges.
    fn assert_shed(&self) {
        let flag = |name: &str| {
            self.0
                .lines()
                .find_map(|line| line.strip_prefix(name))
                .map(str::trim)
                .unwrap_or_else(|| panic!("no {name} in its status:\n{}", self.0))
                .to_owned()
        };
        assert_eq!(flag("Seccomp:"), "2", "{}", self.0);
        assert_eq!(flag("NoNewPrivs:"), "1", "{}", self.0);
    }
}

/// How the child shed, as the test saw it: its token's integrity level.
#[cfg(windows)]
struct Shed(Result<u32, String>);

#[cfg(windows)]
fn shed_of(child: &std::process::Child) -> Shed {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, SECURITY_MAX_SID_SIZE,
        SID_AND_ATTRIBUTES, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
    };
    use windows_sys::Win32::System::Threading::OpenProcessToken;

    #[repr(C)]
    struct LabelBuffer {
        label: TOKEN_MANDATORY_LABEL,
        identifier: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the child's handle is the test's own and open; the call
    // writes one handle to `token`, which lives for the call.
    if unsafe { OpenProcessToken(child.as_raw_handle(), TOKEN_QUERY, &raw mut token) } == 0 {
        return Shed(Err(format!(
            "its token could not be opened: {}",
            std::io::Error::last_os_error()
        )));
    }
    // SAFETY: `token` was just opened and nothing else owns it.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut buffer = LabelBuffer {
        label: TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: std::ptr::null_mut(),
                Attributes: 0,
            },
        },
        identifier: [0; SECURITY_MAX_SID_SIZE as usize],
    };
    let mut written = 0;
    // SAFETY: `token` is open to query; `buffer` is the structure this class
    // writes with room for its identifier after it, writable for its whole
    // size.
    let read = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            (&raw mut buffer).cast(),
            u32::try_from(size_of::<LabelBuffer>()).unwrap(),
            &raw mut written,
        )
    };
    if read == 0 {
        return Shed(Err(format!(
            "its integrity could not be read: {}",
            std::io::Error::last_os_error()
        )));
    }
    let sid = buffer.label.Label.Sid;
    // SAFETY: `sid` is the label's identifier, valid and inside `buffer`,
    // which is alive; its last part is within its count of parts.
    let level = unsafe {
        let count = *GetSidSubAuthorityCount(sid);
        *GetSidSubAuthority(sid, u32::from(count) - 1)
    };
    Shed(Ok(level))
}

#[cfg(windows)]
impl Shed {
    /// Its token is at low integrity (`SECURITY_MANDATORY_LOW_RID`).
    fn assert_shed(&self) {
        assert_eq!(self.0, Ok(0x1000), "the child's integrity level");
    }
}
