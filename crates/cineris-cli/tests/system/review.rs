//! The review of an extension the model wrote, at a terminal, end to end
//! (step 29's third pull request): the scripted model proposes a small
//! extension with `propose_extension`, the application shows its review in
//! the viewer and then in its dialog, and the person approves it with the
//! approvals' password, or rejects it with a note. Under a pseudo-terminal
//! of its own, through the shell role of `tui`, keys sent with `send_key`.

use cineris_testkit::Phases;
use cineris_testkit::pty::Session;
use serde_json::{Value, json};

use super::approvals::{PASSWORD, type_password};
use super::tui::{LIMIT, quit, shows_ever, unlocked_at_the_start};
use crate::Machine;

/// The extension the model proposes: one tool.
const NAME: &str = "probe";

const MANIFEST: &str = "api = 1\nname = \"probe\"\nversion = \"0.1.0\"\nmain = \"main.js\"\n";

const ONE_TOOL: &str = "cineris.tool({ name: 't', description: 'a tool', run: () => 1 });";

/// What the review asks, once it is drawn.
const QUESTION: &str = "Approve the extension";

/// The dialog's approving, which it offers once the review was seen whole.
const APPROVE: &str = "Approve and sign";

/// The prompt of the password that signs a yes.
const SIGN: &str = "Type your approvals password to approve:";

/// What the model says once its proposal is answered.
const DONE: &str = "Done with the probe.";

fn proposal() -> Value {
    json!({
        "name": NAME,
        "files": [
            { "path": "extension.toml", "text": MANIFEST },
            { "path": "main.js", "text": ONE_TOOL },
        ],
        "tests": [
            { "name": "it answers", "target": { "tool": "t" }, "expect": { "result": 1 } },
        ],
    })
}

/// A machine whose person has approvals set up and their own file
/// approved, whose model proposes the extension and then says [`DONE`];
/// the approvals' password typed at the session's start, which asks it
/// first (the signed approvals' third pull request); the application asked
/// to write it, its review read whole in the viewer it opens in, and its
/// dialog's answers drawn. A yes asks the password again, to sign.
fn reviewed(test: &str, phases: &Phases) -> (Machine, Session) {
    let mut machine = Machine::new(test);
    // The dialog's and the prompt's rule is not what is tested here.
    machine.quick_dialogs();
    machine.person();
    machine.reply_tool("toolu_1", "propose_extension", &proposal());
    machine.reply_text(DONE);
    let mut session = machine.tui(&[]);
    unlocked_at_the_start(&mut session, phases);
    session.wait_for(LIMIT, "the input box", |t| t.shows("Describe a task"));
    phases.mark("the proposal");
    session.send(b"write me a probe");
    session.wait_for(LIMIT, "the request typed", |t| t.shows("write me a probe"));
    session.send(b"\r");
    // It opens in the viewer: every row of it is on screen there, the
    // last pages too.
    session.wait_for(LIMIT, "the review in the viewer", |t| t.shows(QUESTION));
    // Its last row is the manifest's last line: the main module comes
    // first.
    let last = "main = \"main.js\"";
    for _ in 0..10 {
        if session.screen().shows(last) {
            break;
        }
        let shown = session.screen().history().join("\n");
        session.send_key("pagedown");
        session.wait_for(LIMIT, "the next page", |t| t.history().join("\n") != shown);
    }
    session.wait_for(LIMIT, "the review's last row", |t| t.shows(last));
    session.send_key("escape");
    session.wait_for(LIMIT, "the dialog's answers", |t| t.shows(APPROVE));
    (machine, session)
}

fn body(request: &cineris_testkit::server::ReceivedRequest) -> String {
    String::from_utf8_lossy(&request.body).into_owned()
}

/// The person reads the review whole, approves it and types the password:
/// the extension is written to the user's folder as it was shown, and the
/// turn goes on, the model told it was written.
#[test]
fn sys_an_extension_the_model_wrote_is_approved_with_the_password() {
    let phases = Phases::new("sys_an_extension_the_model_wrote_is_approved_with_the_password");
    let (machine, mut session) = reviewed("review_approved", &phases);
    phases.mark("the yes");
    session.answer_dialog(LIMIT, APPROVE, b"y", |t| t.shows(SIGN));
    type_password(&mut session, PASSWORD);
    session.wait_for(LIMIT, "the turn going on", |t| shows_ever(t, DONE));
    let folder = machine.dirs().config.unwrap().join("extensions").join(NAME);
    assert_eq!(
        std::fs::read_to_string(folder.join("main.js")).unwrap(),
        ONE_TOOL
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("extension.toml")).unwrap(),
        MANIFEST
    );
    let requests = machine.server.requests();
    assert_eq!(requests.len(), 2, "{requests:#?}");
    let told = body(&requests[1]);
    assert!(!told.contains("The person rejected"), "{told}");
    quit(&mut session, &phases);
}

/// The person rejects the review with a note: nothing is written, and the
/// note reaches the model as their words.
#[test]
fn sys_an_extension_the_model_wrote_is_rejected_with_a_note_it_is_told() {
    let phases = Phases::new("sys_an_extension_the_model_wrote_is_rejected_with_a_note_it_is_told");
    let (machine, mut session) = reviewed("review_rejected", &phases);
    phases.mark("the note");
    session.answer_dialog(LIMIT, APPROVE, b"e", |t| t.shows("Your note"));
    session.send(b"no tools that compute, please");
    session.wait_for(LIMIT, "the note typed", |t| {
        t.shows("no tools that compute, please")
    });
    session.send(b"\r");
    session.wait_for(LIMIT, "the turn going on", |t| shows_ever(t, DONE));
    let folder = machine.dirs().config.unwrap().join("extensions").join(NAME);
    assert!(!folder.exists(), "written on a rejection");
    let requests = machine.server.requests();
    assert_eq!(requests.len(), 2, "{requests:#?}");
    let told = body(&requests[1]);
    assert!(told.contains("The person rejected"), "{told}");
    assert!(told.contains("no tools that compute, please"), "{told}");
    quit(&mut session, &phases);
}
