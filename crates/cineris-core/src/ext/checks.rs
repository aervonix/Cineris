//! The checks of an extension nobody has approved yet, run in a process of
//! their own (step 29's design, section 2, "How the model's code runs").
//!
//! - **The child** is the harness's own program under the internal
//!   subcommand [`EXT_CHECK`], whose body is [`child_main`]. It sheds what
//!   the system lets it shed ([`cineris_sandbox::bare::shed`]) before it
//!   reads anything or starts a thread; then it reads an
//!   [`Input`](cineris_ext::checks::Input) from its standard input, runs
//!   [`cineris_ext::checks::run`] with the real timer and clock, and writes
//!   the [`Report`] to its standard output.
//! - **The parent** ([`Checks`]) is what `cineris ext add` and the
//!   `propose_extension` tool both call. It starts the child bare
//!   ([`cineris_sandbox::bare::Bare`]), through the bare launcher where the
//!   sandbox enforces and under the tree guard, gives it the input on a
//!   thread of its own, reads at most [`MAX_BYTES`] of its output, ends it
//!   at [`DEADLINE`] on the core's timer, and reads the report as a claim:
//!   strictly ([`Report::read`]), and checked again against its own
//!   manifest and snapshot ([`Report::checked`]). A report that fails that
//!   is a refusal ([`Refused::Untrusted`]).
//!
//! **In the harness's own tests** a core built with `cineris-core`'s
//! `test-hooks` feature (a dev-dependency only) and given no program to
//! start runs the checks in this process, so that its tests start no
//! process and can pause the timer. No shipped build has the feature.

use std::io::{Read as _, Write as _};

/// The internal subcommand whose body is [`child_main`]: the core starts
/// the harness's own program with it. It is not in the help, and a
/// session's commands are refused it.
pub const EXT_CHECK: &str = "__ext-check";

/// The exit code of a child that could not shed what it must: it ran
/// nothing.
pub const COULD_NOT_SHED: u8 = 3;

/// The exit code of a child whose input was not one, or that could not
/// run the checks: it ran nothing.
pub const NOT_RUN: u8 = 2;

/// The body of `cineris __ext-check`: sheds, reads the checks' input from
/// standard input within [`MAX_INPUT_BYTES`](cineris_ext::checks::MAX_INPUT_BYTES),
/// runs the checks on a current-thread runtime with the real timer and
/// clock, and writes the report to standard output. Its exit code: 0 when
/// a report was written, whatever it says; [`COULD_NOT_SHED`] when it
/// could not shed, and ran nothing; [`NOT_RUN`] when its input was not one
/// or the checks could not run.
///
/// It sheds first, before it reads its input, starts a thread or builds a
/// runtime, so that nothing it later runs has what it shed. After that it
/// opens no file at all (the Linux filter refuses opens): no log, no
/// configuration, nothing of `/etc` or `/proc` (a script's `Date` has no
/// time zone file, and is in UTC). It reads its input with plain reads and
/// writes its report with plain writes, and its runtime has a timer and no
/// I/O driver, so it makes no epoll or eventfd.
///
/// In a build without the script engine it sheds and then says so, and
/// runs nothing. A build without the sandbox's backends cannot shed on
/// Linux, so the parent never starts it there (`Checks`).
#[must_use]
pub fn child_main() -> u8 {
    if let Err(error) = cineris_sandbox::bare::shed() {
        said(&format!("{error}; nothing was run"));
        return COULD_NOT_SHED;
    }
    let mut bytes = Vec::new();
    let cap = cineris_ext::checks::MAX_INPUT_BYTES;
    if let Err(error) = std::io::stdin()
        .lock()
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)
    {
        said(&format!("its input could not be read: {error}"));
        return NOT_RUN;
    }
    if bytes.len() > cap {
        said("its input is longer than the checks' input may be");
        return NOT_RUN;
    }
    run_checks(&bytes)
}

/// The checks of the input `bytes`, the report written to standard output.
#[cfg(feature = "scripts")]
fn run_checks(bytes: &[u8]) -> u8 {
    let input = match cineris_ext::checks::Input::read(bytes) {
        Ok(input) => input,
        Err(error) => {
            said(&error);
            return NOT_RUN;
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            said(&format!("its runtime could not be made: {error}"));
            return NOT_RUN;
        }
    };
    let clock = cineris_base::SystemClock::new();
    let report = runtime.block_on(cineris_ext::checks::run(
        &input,
        &cineris_llm::TokioTimer,
        &clock,
    ));
    let mut out = std::io::stdout().lock();
    if let Err(error) = out.write_all(&report.to_bytes()).and_then(|()| out.flush()) {
        said(&format!("its report could not be written: {error}"));
        return NOT_RUN;
    }
    0
}

/// Without the script engine there are no checks to run.
#[cfg(not(feature = "scripts"))]
fn run_checks(_bytes: &[u8]) -> u8 {
    said("this build of Cineris has no script engine, so it cannot run an extension's checks");
    NOT_RUN
}

/// Says `what` on standard error, as the child's own line.
fn said(what: &str) {
    let _ = writeln!(std::io::stderr(), "cineris {EXT_CHECK}: {what}");
}

#[cfg(all(test, feature = "scripts"))]
use parent::read_report;
#[cfg(feature = "scripts")]
pub use parent::{CHILD_MEMORY, Checks, DEADLINE, Passed, Refused};

/// The parent's side: what starts the child and reads its report.
#[cfg(feature = "scripts")]
mod parent {
    #![allow(
        clippy::disallowed_types,
        clippy::disallowed_methods,
        reason = "the child is started, given its input and read on threads of its own, which \
                  live as long as it does"
    )]

    use std::ffi::OsString;
    use std::future::{Future, poll_fn};
    use std::path::PathBuf;
    use std::pin::pin;
    use std::task::Poll;
    use std::time::Duration;

    use cineris_base::{ContentHash, SharedTimer, Timer};
    use cineris_ext::cache::Entry;
    use cineris_ext::checks::{
        Evaluation, Input, MAX_BYTES, Report, TOTAL_TIME, shown_to_the_model,
    };
    use cineris_ext::folder::Snapshot;
    use cineris_ext::manifest::Manifest;
    use cineris_sandbox::bare::{Bare, Started};
    use cineris_sandbox::launch::{FAILED, Launcher};
    use cineris_sandbox::tree::{Exit, Guard, ReadOutcome, Tree};
    use tokio::sync::oneshot;

    use super::EXT_CHECK;
    use crate::core::Inner;

    /// What the child's processes may commit together (on Linux, its
    /// address space and the bare child's slack): the engine's cap of 64
    /// MiB for the script, and the harness's own program, its threads and
    /// its input beside it.
    pub const CHILD_MEMORY: u64 = 256 << 20;

    /// How long the parent waits for the child's report before it ends
    /// its process: the checks' own [`TOTAL_TIME`], and the time to start
    /// the process and read and write what it is given and gives back. A
    /// script stuck in a native function that ignores the engine's
    /// interrupt ends with its process here.
    pub const DEADLINE: Duration = TOTAL_TIME.saturating_add(Duration::from_secs(5));

    /// The most of the child's standard error kept, to say why it failed.
    const ERRORS_KEPT: usize = 4096;

    /// Checks that passed: what the person may be asked to approve.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Passed {
        /// The registration cache's entry, built in the core from its own
        /// manifest and snapshot and what the report registered, checked
        /// again ([`Report::checked`]).
        pub entry: Entry,
        /// The entry's hash ([`Entry::hash`]): what a signed pin carries
        /// beside the folder's.
        pub registration: ContentHash,
        /// The report, for display: the tests' outcomes are the child's
        /// claim, and are shown as such.
        pub report: Report,
    }

    /// Checks that did not pass.
    #[derive(Debug, Clone, PartialEq)]
    pub enum Refused {
        /// The checks ran and found a fault: the report says what
        /// ([`Report::words`]).
        Failed(Box<Report>),
        /// The report could not be trusted: it is not one this build reads,
        /// it was longer than [`MAX_BYTES`], or what it registered was
        /// refused when the core checked it again. Why, in words.
        Untrusted(String),
        /// The checks did not run, or did not end by [`DEADLINE`]: why, in
        /// words.
        NotRun(String),
    }

    impl Refused {
        /// What went wrong, in words for the model or the person: a failed
        /// check's report, or the reason.
        ///
        /// Each reason is shown as the report's own texts are: what acts
        /// unseen escaped, and cut ([`shown_to_the_model`]). A reason may
        /// carry the child's words (its standard error). The words are
        /// shown as they are, and never made visible again.
        #[must_use]
        pub fn words(&self) -> String {
            match self {
                Self::Failed(report) => report.words(),
                Self::Untrusted(why) => format!(
                    "the checks' report could not be trusted: {}",
                    shown_to_the_model(why)
                ),
                Self::NotRun(why) => format!(
                    "the checks did not run to their end: {}",
                    shown_to_the_model(why)
                ),
            }
        }
    }

    /// A bare child the checks run in.
    #[derive(Debug, Clone)]
    struct Child {
        /// The harness's own program.
        program: PathBuf,
        /// Its arguments: the checks' subcommand, [`EXT_CHECK`].
        arguments: Vec<OsString>,
        /// The launcher it is started through, where the sandbox enforces.
        launcher: Option<Launcher>,
        /// The guard of process trees.
        guard: Option<(PathBuf, Vec<OsString>)>,
        /// Where its folder is made, when not in the system's temporary
        /// directory.
        within: Option<PathBuf>,
        /// Told when its thread is done: its tree ended and reaped, and its
        /// folder removed.
        #[cfg(test)]
        done: Option<std::sync::mpsc::Sender<bool>>,
    }

    impl Child {
        /// The checks' child of `program`.
        fn of(
            program: PathBuf,
            launcher: Option<Launcher>,
            guard: Option<(PathBuf, Vec<OsString>)>,
        ) -> Self {
            Self {
                program,
                arguments: vec![EXT_CHECK.into()],
                launcher,
                guard,
                within: None,
                #[cfg(test)]
                done: None,
            }
        }
    }

    /// How the checks are run.
    #[derive(Debug)]
    enum How {
        /// In a bare child.
        Child(Box<Child>),
        /// In this process: the seam of the harness's own tests, built only
        /// with the test hooks.
        #[cfg(any(test, feature = "test-hooks"))]
        InProcess(cineris_base::SharedClock),
        /// A child that answers these bytes: a forged report.
        #[cfg(test)]
        Answers(Vec<u8>),
        /// A child that never answers.
        #[cfg(test)]
        Never,
        /// Nowhere: the child cannot be started as it must be, and why.
        Nowhere(&'static str),
    }

    /// The checks of a core: where they run, and the timer their deadline
    /// is held on.
    #[derive(Debug)]
    pub struct Checks {
        how: How,
        timer: SharedTimer,
    }

    impl Checks {
        /// The checks as `inner` runs them: in a bare child of the program
        /// the binary gave the core ([`CoreOptions::launcher`](crate::CoreOptions::launcher)),
        /// started through `launcher` where the sandbox enforces (a
        /// session's [`bare_launcher`](crate::sandbox::SessionSandbox::bare_launcher),
        /// or `ext add`'s), under the core's tree guard; on the core's
        /// timer.
        pub(crate) fn new(inner: &Inner, launcher: Option<Launcher>) -> Self {
            Self {
                how: chosen(
                    inner.sandbox.program().map(std::path::Path::to_path_buf),
                    launcher,
                    inner.options.guard.clone(),
                    &inner.options.clock,
                    // Only a build with the test hooks, which no shipped
                    // build has, may run them in this process.
                    cfg!(any(test, feature = "test-hooks")),
                ),
                timer: std::sync::Arc::clone(&inner.options.timer),
            }
        }

        /// Checks chosen as [`new`](Self::new) chooses them, from these
        /// parts, `in_process` saying whether the build may run them in
        /// this process.
        #[cfg(test)]
        pub(crate) fn chosen_from(
            program: Option<PathBuf>,
            guard: Option<(PathBuf, Vec<OsString>)>,
            in_process: bool,
            timer: SharedTimer,
            clock: &cineris_base::SharedClock,
        ) -> Self {
            Self {
                how: chosen(program, None, guard, clock, in_process),
                timer,
            }
        }

        /// Runs the checks of `input`, whose files are `snapshot` with the
        /// manifest `manifest` as the core read them, and reads the report
        /// as a claim: strictly, and checked again against `manifest` and
        /// `snapshot` ([`Report::checked`]).
        ///
        /// # Errors
        ///
        /// [`Refused`]: the checks failed, their report could not be
        /// trusted, or they did not run to their end.
        pub async fn run(
            &self,
            input: &Input,
            manifest: &Manifest,
            snapshot: &Snapshot,
        ) -> Result<Passed, Refused> {
            let bytes = input.to_bytes().map_err(Refused::NotRun)?;
            let answered = self.answered(bytes).await?;
            let report = Report::read(&answered).map_err(Refused::Untrusted)?;
            // A registration is followed by every test given, each run or
            // counted as left out.
            let counted = report.tests.len().saturating_add(report.tests_left_out);
            if report.evaluation == Evaluation::Registered && counted != input.tests.len() {
                return Err(Refused::Untrusted(format!(
                    "the checks' report counts {counted} tests, and {} were given",
                    input.tests.len()
                )));
            }
            if !report.passed() {
                return Err(Refused::Failed(Box::new(report)));
            }
            // The core trusts nothing the child says: what it registered is
            // checked again, and the entry built here.
            let checked = report.checked(manifest, snapshot);
            let entry = checked.map_err(Refused::Untrusted)?;
            Ok(Passed {
                registration: entry.hash(),
                entry,
                report,
            })
        }

        /// What the checks answered to `bytes`, by [`DEADLINE`].
        async fn answered(&self, bytes: Vec<u8>) -> Result<Vec<u8>, Refused> {
            match &self.how {
                How::Child(child) => {
                    in_child(self.timer.as_ref(), Child::clone(child), bytes).await
                }
                #[cfg(any(test, feature = "test-hooks"))]
                How::InProcess(clock) => {
                    // The mark is in this arm's words, so that every build
                    // that can run them here holds it, and no shipped one
                    // may.
                    let input = Input::read(&bytes).map_err(|why| {
                        Refused::NotRun(format!(
                            "{why} ({})",
                            cineris_base::hook::CHECKS_IN_PROCESS
                        ))
                    })?;
                    let run = async {
                        cineris_ext::checks::run(&input, self.timer.as_ref(), clock.as_ref())
                            .await
                            .to_bytes()
                    };
                    within(self.timer.as_ref(), run)
                        .await
                        .ok_or_else(out_of_time)
                }
                #[cfg(test)]
                How::Answers(answer) => within(self.timer.as_ref(), async { answer.clone() })
                    .await
                    .ok_or_else(out_of_time),
                #[cfg(test)]
                How::Never => within(self.timer.as_ref(), std::future::pending::<Vec<u8>>())
                    .await
                    .ok_or_else(out_of_time),
                How::Nowhere(why) => Err(Refused::NotRun((*why).to_owned())),
            }
        }

        /// Checks whose child answers `bytes`, whatever it is given.
        #[cfg(test)]
        pub(crate) fn answering(bytes: Vec<u8>, timer: SharedTimer) -> Self {
            Self {
                how: How::Answers(bytes),
                timer,
            }
        }

        /// Checks whose child never answers.
        #[cfg(test)]
        pub(crate) fn never(timer: SharedTimer) -> Self {
            Self {
                how: How::Never,
                timer,
            }
        }

        /// Checks whose child is `program` with `arguments` (in place of
        /// the checks' subcommand), its folder made in `within`, which
        /// tells `done` when its thread is done.
        #[cfg(test)]
        pub(crate) fn child_running(
            program: PathBuf,
            arguments: Vec<OsString>,
            within: PathBuf,
            done: std::sync::mpsc::Sender<bool>,
            timer: SharedTimer,
        ) -> Self {
            let mut child = Child::of(program, None, None);
            child.arguments = arguments;
            child.within = Some(within);
            child.done = Some(done);
            Self {
                how: How::Child(Box::new(child)),
                timer,
            }
        }

        /// Checks run in this process.
        #[cfg(test)]
        pub(crate) fn in_process(timer: SharedTimer, clock: cineris_base::SharedClock) -> Self {
            Self {
                how: How::InProcess(clock),
                timer,
            }
        }
    }

    /// How the checks run with `program` (the harness's own, as the binary
    /// gave it), `launcher` and `guard`: in a bare child, or nowhere, with
    /// why. With no program they run in this process only where
    /// `in_process` says the build may (the test hooks); everywhere else
    /// they are refused, never run here.
    fn chosen(
        program: Option<PathBuf>,
        launcher: Option<Launcher>,
        guard: Option<(PathBuf, Vec<OsString>)>,
        clock: &cineris_base::SharedClock,
        in_process: bool,
    ) -> How {
        match program {
            // Without the sandbox's backends the child cannot shed on
            // Linux, and would refuse: it is not started.
            Some(_) if cfg!(all(target_os = "linux", not(feature = "sandbox"))) => How::Nowhere(
                "this build has no sandbox backends, so their process could not shed what it \
                 must",
            ),
            // On Linux the guard is what kills the child if the harness
            // dies before its thread does.
            Some(_) if cfg!(target_os = "linux") && guard.is_none() => How::Nowhere(
                "the guard of process trees is not known, so their process could not be \
                 started under it",
            ),
            Some(program) => How::Child(Box::new(Child::of(program, launcher, guard))),
            #[cfg(any(test, feature = "test-hooks"))]
            None if in_process => How::InProcess(std::sync::Arc::clone(clock)),
            None => {
                let _ = (clock, in_process);
                How::Nowhere(
                    "the harness's own program is not known, so no process could be started to \
                     run them in, and they are never run in the harness's own",
                )
            }
        }
    }

    /// Why checks that passed their deadline did not end.
    fn out_of_time() -> Refused {
        Refused::NotRun(format!(
            "they did not end within {} s, and their process was ended",
            DEADLINE.as_secs()
        ))
    }

    /// `work`, or `None` when [`DEADLINE`] passes on `timer` first.
    async fn within<T>(timer: &dyn Timer, work: impl Future<Output = T>) -> Option<T> {
        let mut deadline = timer.sleep(DEADLINE);
        let mut work = pin!(work);
        poll_fn(|context| {
            if let Poll::Ready(done) = work.as_mut().poll(context) {
                return Poll::Ready(Some(done));
            }
            if deadline.as_mut().poll(context).is_ready() {
                return Poll::Ready(None);
            }
            Poll::Pending
        })
        .await
    }

    /// What the child did, as its thread saw it.
    struct Ran {
        exit: std::io::Result<Exit>,
        stdout: Vec<u8>,
        /// It wrote more than [`MAX_BYTES`]: what it wrote was not read
        /// whole.
        over: bool,
        errors: String,
    }

    /// Ends the child's tree when dropped, unless it was let go: at the
    /// deadline, whatever its input's sender or its reader is doing, and
    /// when a caller stops waiting (an interrupt), so that nothing is left
    /// running. Its thread then sees the pipes close, and removes its
    /// folder after the tree is gone.
    ///
    /// It is what the child's thread hands the caller once the child is
    /// started, so that a caller that stopped waiting during the start
    /// ends it too: one the caller never took is dropped, unsent or in the
    /// channel, and ends the tree.
    struct EndOnDrop(Option<Tree>);

    impl Drop for EndOnDrop {
        fn drop(&mut self) {
            if let Some(tree) = self.0.take() {
                tree.end();
            }
        }
    }

    /// Starts `child` (through its launcher, under its guard), gives it
    /// `bytes`, and reads its report, by [`DEADLINE`] on `timer`.
    async fn in_child(timer: &dyn Timer, child: Child, bytes: Vec<u8>) -> Result<Vec<u8>, Refused> {
        let confined = child.launcher.is_some();
        let mut bare = Bare::new(child.program, child.arguments, CHILD_MEMORY);
        if let Some(launcher) = child.launcher {
            bare = bare.through(launcher);
        }
        if let Some(within) = child.within {
            bare = bare.within(within);
        }
        let guard = child
            .guard
            .map(|(program, arguments)| Guard::new(program, arguments));
        #[cfg(test)]
        let done = child.done;
        let (started_sender, started) = oneshot::channel();
        let (ran_sender, ran) = oneshot::channel();
        // The child is started on a thread that lives as long as it does:
        // on Linux its death signal follows the thread that started it.
        std::thread::Builder::new()
            .name("cineris-ext-check".to_owned())
            .spawn(move || {
                let started = run_child(&bare, &bytes, guard.as_ref(), started_sender, ran_sender);
                #[cfg(test)]
                if let Some(done) = done {
                    let _ = done.send(started);
                }
                #[cfg(not(test))]
                let _ = started;
            })
            .map_err(|error| {
                Refused::NotRun(format!(
                    "a thread for their process could not be made: {error}"
                ))
            })?;
        let mut end = match started.await {
            Ok(Ok(end)) => end,
            Ok(Err(error)) => {
                return Err(Refused::NotRun(format!(
                    "their process could not be started: {error}"
                )));
            }
            Err(_) => {
                return Err(Refused::NotRun(
                    "their process's thread ended before it was started".to_owned(),
                ));
            }
        };
        let Some(ran) = within(timer, ran).await else {
            // Dropped, it ends the tree.
            drop(end);
            return Err(out_of_time());
        };
        end.0 = None;
        let ran = ran.map_err(|_| {
            Refused::NotRun("their process's thread ended before it said how it ended".to_owned())
        })?;
        let errors = ran.errors.trim();
        let because = if errors.is_empty() {
            String::new()
        } else {
            format!(": {errors}")
        };
        match ran.exit {
            _ if ran.over => Err(Refused::Untrusted(format!(
                "it is longer than the {} KiB a report may be, and was not read",
                MAX_BYTES / 1024
            ))),
            Ok(Exit::Code(0)) => Ok(ran.stdout),
            Ok(Exit::Code(FAILED)) if confined => Err(Refused::NotRun(format!(
                "their process could not be confined, so it was not run{because}"
            ))),
            Ok(Exit::Code(code)) => Err(Refused::NotRun(format!(
                "their process exited with code {code}{because}"
            ))),
            Ok(Exit::Signal(signal)) => Err(Refused::NotRun(format!(
                "their process was ended by signal {signal}{because}"
            ))),
            Err(error) => Err(Refused::NotRun(format!(
                "how their process ended could not be seen: {error}"
            ))),
        }
    }

    /// The child's own thread: starts it, sends its tree back, gives it its
    /// input and reads its output on threads of their own, waits for it,
    /// ends its tree, and only then removes its folder (on Windows a
    /// folder a process works in cannot be removed). Whether the child was
    /// started.
    fn run_child(
        bare: &Bare,
        bytes: &[u8],
        guard: Option<&Guard>,
        started: oneshot::Sender<std::io::Result<EndOnDrop>>,
        ran: oneshot::Sender<Ran>,
    ) -> bool {
        let Started {
            tree,
            input,
            stdout,
            stderr,
            folder,
        } = match bare.start(bytes, guard) {
            Ok(started) => started,
            Err(error) => {
                let _ = started.send(Err(error));
                return false;
            }
        };
        // A caller that stopped waiting (an interrupt) takes nothing: what
        // it would have held is dropped here and ends the tree, and the rest
        // of this thread reaps it and removes its folder.
        let unsent = started.send(Ok(EndOnDrop(Some(tree.clone()))));
        drop(unsent);
        // A thread that cannot be made leaves the child waiting on its input,
        // or on a full pipe: it is killed, and says so by its exit.
        let sender = std::thread::Builder::new()
            .name("cineris-ext-check-input".to_owned())
            .spawn(move || input.send());
        let (mut errors_out, _) = stderr;
        let errors = std::thread::Builder::new()
            .name("cineris-ext-check-errors".to_owned())
            .spawn(move || read_capped(|buffer| errors_out.read(buffer), ERRORS_KEPT, true).0);
        if sender.is_err() || errors.is_err() {
            tree.end();
        }
        let (mut out, _) = stdout;
        let (stdout, over) = read_report(|buffer| out.read(buffer));
        if over {
            // It wrote more than a report may be: it is not read further.
            tree.end();
        }
        let exit = tree.wait();
        tree.end();
        if let Ok(sender) = sender {
            let _ = sender.join();
        }
        let errors = errors
            .ok()
            .and_then(|errors| errors.join().ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        drop(folder);
        let _ = ran.send(Ran {
            exit,
            stdout,
            over,
            errors,
        });
        true
    }

    /// Reads the child's report with `read` (its standard output's), at
    /// most [`MAX_BYTES`]: what was read, and whether it wrote more, which
    /// is then not read.
    pub(super) fn read_report(
        read: impl FnMut(&mut [u8]) -> std::io::Result<ReadOutcome>,
    ) -> (Vec<u8>, bool) {
        read_capped(read, MAX_BYTES, false)
    }

    /// Reads with `read` until its pipe closes, keeping at most `most`
    /// bytes: what was kept, and whether more came. Past `most` it stops
    /// reading, or, with `drain`, reads on and keeps nothing more, so that
    /// the child is not held on a full pipe.
    fn read_capped(
        mut read: impl FnMut(&mut [u8]) -> std::io::Result<ReadOutcome>,
        most: usize,
        drain: bool,
    ) -> (Vec<u8>, bool) {
        let mut kept = Vec::new();
        let mut over = false;
        let mut buffer = [0_u8; 16 * 1024];
        loop {
            match read(&mut buffer) {
                Ok(ReadOutcome::Bytes(count)) => {
                    if over {
                        continue;
                    }
                    if kept.len() + count > most {
                        let room = most - kept.len();
                        kept.extend_from_slice(&buffer[..room]);
                        over = true;
                        if !drain {
                            return (kept, true);
                        }
                        continue;
                    }
                    kept.extend_from_slice(&buffer[..count]);
                }
                Ok(ReadOutcome::Closed | ReadOutcome::Stopped) | Err(_) => {
                    return (kept, over);
                }
            }
        }
    }
}

#[cfg(test)]
#[cfg(feature = "scripts")]
mod tests;
