//! The interactive application: the transcript, the input and the dialogs
//! wired to a session through a [`Link`] (`docs/architecture/09-tui.md`;
//! `docs/steps/23/answered.md`, "The design, before building").
//!
//! ```text
//! terminal ─► Terminal::next ─► App::terminal ─► Input / Dialog ─► Op ─► Link ─► core
//! core ─► Link::next ─► App::drain ─► Mapper ─► Transcript ─► App::frame ─► Inline
//! ```
//!
//! **Threads.** [`run`] is the interface's loop, on the thread that entered
//! the terminal. It owns the terminal, the presenter, the scheduler and the
//! [`App`], and waits only in `Terminal::next`, which a [`Link`], the
//! highlighter and the history wake through the terminal's waker. It never
//! waits on the core, a disk or the network: a link queues operations and
//! takes what has arrived.
//!
//! **One wake of the loop:** every terminal event already read, each
//! through the input or the open dialog; a key's frame drawn at once; then
//! what arrived from the core, at most [`SLICE`] of it in batches of
//! [`BATCH`], looking for terminal input between batches; then a frame if
//! the scheduler says one is due (at most 60 a second for what streams).
//! Idle, nothing is scheduled and the thread sleeps until something
//! happens: no timer runs.
//!
//! | Module | What it holds |
//! |---|---|
//! | [`link`] | The [`Link`] trait: operations out, events, requests and results in |
//! | `state` | [`App`]: the state, and what each event, key and result does to it |
//! | `items` | The core's items onto the transcript |
//! | `tools` | A tool call's line: verb, target, state, measure and detail |
//! | `dialog` | The dialogs in the input box's place, and their keys |
//! | `ready` | When a dialog or a panel takes keys: the rule they share (step 24) |
//! | `panels` | The panels: the `Panel` kind, their layout in the live region, their focus and readiness (step 24) |
//! | [`setup`] | What the first run asks of the program: the [`Setup`] trait and the worker its calls run on (step 25) |
//! | [`approvals`] | What opens the person's approvals and signs the trust question's yes: the [`Approvals`] trait (the signed approvals step) |
//! | [`reviews`] | What words a self-written extension's review and signs its yes: the [`Reviews`] trait (step 29) |
//! | `wording` | What an error says, and what to do next |

pub mod approvals;
pub(crate) mod dialog;
mod files;
mod items;
pub mod link;
mod panels;
pub(crate) mod ready;
pub mod reviews;
mod scroll;
mod search;
pub mod setup;
mod state;
mod tools;
mod wording;

use std::io;
use std::time::{Duration, Instant};

use cineris_protocol::session::SessionSettings;
use cineris_protocol::{ErrorData, SessionId};
/// What the binary hands the terminal layer, through this crate: the
/// `[terminal]` overrides, the colour depth they name, the waker a link
/// calls, and what the terminal can do.
pub use cineris_term::{Capabilities, ColorDepth, Overrides, Waker, signal_ended, signalled};
use cineris_term::{Device, Event, Frame, Full, Inline, Scheduler, Screen, Terminal, Wake};

pub use approvals::{Approvals, ApprovalsState, Yes};
pub use link::{Inbound, Link, Ticket};
pub use reviews::Reviews;
pub use setup::Setup;
pub use state::{App, Drained, Effect, Restyle, Restyled, SECOND_INTERRUPT};

use crate::glyphs::Glyphs;
use crate::highlight::Highlighter;
use crate::history::HistoryStore;
use crate::keys::KeyMap;
use crate::theme::{Background, Theme};
use crate::view::{Density, Look, Reasoning, ToolOutput};

/// The most time one wake spends on what arrived from the core before it
/// draws: the rest waits in the core's queue, where deltas merge.
pub const SLICE: Duration = Duration::from_millis(1);

/// How many arrivals are taken between two looks for terminal input.
pub const BATCH: usize = 64;

/// How often the spinner turns: its eight frames at 100 ms (09-tui).
pub const SPIN: Duration = Duration::from_millis(100);

/// The glyph set to draw with (`tui.glyphs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GlyphSet {
    /// Unicode where the terminal can show it, ASCII otherwise.
    #[default]
    Auto,
    /// The Unicode set.
    Unicode,
    /// The ASCII set.
    Ascii,
}

/// The theme's background (`tui.theme`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    /// Dark or light, from the background the terminal reports.
    #[default]
    Auto,
    /// The dark one.
    Dark,
    /// The light one.
    Light,
}

/// The `[tui]` settings, in this crate's terms. The binary reads them from
/// the configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// `tui.prose_width`.
    pub prose_width: usize,
    /// `tui.tool_detail`.
    pub tool_detail: usize,
    /// `tui.tool_output`.
    pub tool_output: ToolOutput,
    /// `tui.reasoning`.
    pub reasoning: Reasoning,
    /// `tui.density`.
    pub density: Density,
    /// `tui.turn_summary`.
    pub turn_summary: bool,
    /// `tui.reduced_motion`.
    pub reduced_motion: bool,
    /// `tui.glyphs`.
    pub glyphs: GlyphSet,
    /// `tui.theme`.
    pub theme: ThemeChoice,
    /// `tui.presenter`, or `--fullscreen` (since step 25).
    pub presenter: Presenter,
    /// Whether the viewer and the full-screen presenter report the mouse
    /// (`terminal.mouse`, since step 25). Never the inline screen.
    pub mouse: bool,
}

/// Which presenter the application draws with (`tui.presenter`; since step
/// 25).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Presenter {
    /// The transcript in the terminal's scrollback, and a live region.
    #[default]
    Inline,
    /// The whole window, on the alternate screen.
    Fullscreen,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            prose_width: 80,
            tool_detail: 12,
            tool_output: ToolOutput::Auto,
            reasoning: Reasoning::Summary,
            density: Density::Comfortable,
            turn_summary: false,
            reduced_motion: false,
            glyphs: GlyphSet::Auto,
            theme: ThemeChoice::Auto,
            presenter: Presenter::Inline,
            mouse: true,
        }
    }
}

/// Which session the application opens, after its first frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Open {
    /// A new one in this workspace.
    New {
        /// The workspace root.
        workspace: String,
        /// The settings to start with (`--model`, `--speed` and the like
        /// come as configuration, not here).
        settings: SessionSettings,
        /// Kept in memory only (`--no-session`).
        ephemeral: bool,
    },
    /// A stored one (`--resume`).
    Resume(SessionId),
    /// The newest of this workspace (`--continue`), or a new one when there
    /// is none.
    Continue {
        /// The workspace root.
        workspace: String,
        /// The settings of a new one.
        settings: SessionSettings,
        /// Whether a new one is kept in memory only.
        ephemeral: bool,
    },
    /// A copy of a stored one (`--fork`).
    Fork(SessionId),
}

/// What the application is started with.
pub struct Start {
    /// The program's version, for the session's header.
    pub version: String,
    /// The workspace as the person writes it (`~/src/parser`), for the
    /// header.
    pub folder: String,
    /// The workspace's root, where `/new` opens a session.
    pub workspace: String,
    /// Where a new session's commands start when it is not the root: the
    /// directory the person started in, below the root the binary found
    /// (`session/new`'s `cwd`, since the follow-ups of step 23).
    pub cwd: Option<String>,
    /// The session to open.
    pub open: Open,
    /// A prompt given on the command line, sent once the session is open.
    pub prompt: Option<String>,
    /// The `[tui]` settings.
    pub settings: Settings,
    /// The key map, from `[keys]`.
    pub keymap: KeyMap,
    /// Notices to show first: a `[keys]` entry that could not be used, a
    /// theme that is not known.
    pub notices: Vec<String>,
    /// Earlier prompts of this project.
    pub history: Box<dyn HistoryStore + Send>,
    /// The highlighter for the process: one, whose waker wakes the loop.
    pub highlighter: Highlighter,
    /// What reads the look and the key map from the configuration again
    /// while the application runs (step 24's hot reload). `None`: a reload
    /// of them is not taken.
    pub restyle: Option<Restyle>,
    /// What writes `/export`'s files, on a worker (since step 25). `None`:
    /// `/export` says it is not available.
    pub export: Option<crate::export::Writer>,
    /// What the first run asks of the program (since step 25): with one,
    /// the first run's steps come before the session opens. The program
    /// gives one when the user's configuration file does not exist; `cineris
    /// attach` never does.
    pub setup: Option<std::sync::Arc<dyn Setup>>,
    /// The person's approvals (the signed approvals step): what opens them
    /// when a session with approvals to use opens, and signs the trust
    /// question's yes. `cineris attach` gives approvals that build what
    /// they sign on its own side ([`Approvals::builds_its_own`]).
    pub approvals: Option<std::sync::Arc<dyn Approvals>>,
    /// The review of a self-written extension (step 29): what words it and
    /// signs its yes. The program declares the `reviews` capability where
    /// it gives one (`cineris-cli`'s `interactive::app_client`); `cineris
    /// attach` gives none, and the application then answers each review
    /// at once as a failure.
    pub reviews: Option<std::sync::Arc<dyn Reviews>>,
}

impl std::fmt::Debug for Start {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Start")
            .field("version", &self.version)
            .field("open", &self.open)
            .field("settings", &self.settings)
            .field("setup", &self.setup.is_some())
            .field("approvals", &self.approvals.is_some())
            .field("reviews", &self.reviews.is_some())
            .finish_non_exhaustive()
    }
}

/// Why the application ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Exit {
    /// The person quit.
    Quit,
    /// The core went away: its thread ended, or the connection closed.
    Gone(ErrorData),
    /// A signal that ends the program came (SIGTERM, SIGHUP, SIGINT,
    /// SIGQUIT, or Windows's console events): the program ends with this
    /// exit code, the terminal already put back (since step 23).
    Signal(u8),
}

/// The look for `settings` on a terminal with `caps`.
#[must_use]
pub fn look(settings: &Settings, caps: &Capabilities) -> Look {
    let theme = match settings.theme {
        ThemeChoice::Auto => Theme::for_terminal(caps),
        ThemeChoice::Dark | ThemeChoice::Light => {
            let wanted = if settings.theme == ThemeChoice::Dark {
                Background::Dark
            } else {
                Background::Light
            };
            let auto = Theme::for_terminal(caps);
            if auto.background() == wanted {
                auto
            } else {
                // The palette of the background asked for; the tints are
                // worked out against that background's sample colour.
                let sample = if wanted == Background::Dark {
                    crate::theme::ASSUMED_BACKGROUND
                } else {
                    (0xfa, 0xfa, 0xfa)
                };
                Theme::with_palette(
                    &crate::theme::Palette::for_background(wanted),
                    auto.depth(),
                    Some(sample),
                )
            }
        }
    };
    let glyphs: &'static Glyphs = match settings.glyphs {
        GlyphSet::Auto => Glyphs::for_terminal(caps),
        GlyphSet::Unicode => &Glyphs::UNICODE,
        GlyphSet::Ascii => &Glyphs::ASCII,
    };
    let mut look = Look::new(theme, glyphs);
    look.prose_width = settings.prose_width.max(20);
    look.tool_detail = settings.tool_detail.max(1);
    look.tool_output = settings.tool_output;
    look.reasoning = settings.reasoning;
    look.density = settings.density;
    look.turn_summary = settings.turn_summary;
    look.reduced_motion = settings.reduced_motion;
    look.hyperlinks = caps.hyperlinks;
    look
}

/// The interactive mode's whole life on the interface's thread: enters the
/// terminal with `overrides`, makes the link and what the application is
/// started with (`make`, given the terminal's waker and what it can do),
/// runs it, and puts the terminal back whatever happened.
///
/// # Errors
///
/// When the terminal cannot be entered (standard input or output is not a
/// terminal, `TERM=dumb`, a console that cannot process escape sequences),
/// or read or written.
pub fn interactive(
    overrides: Overrides,
    make: impl FnOnce(&Waker, &Capabilities) -> (Box<dyn Link>, Start),
) -> io::Result<Exit> {
    interactive_taken(None, overrides, make)
}

/// The terminal taken for the application before anything slow is done
/// (the program's core's start): from [`enter`](Self::enter) on, the
/// terminal echoes nothing, so a password typed early, before the
/// application asks for it, is not echoed by the terminal's own line mode
/// (the full review of the signed approvals). What is typed meanwhile
/// waits for the application, whose dialogs drop what was typed before
/// they were shown. Dropped, the terminal is put back, and a signal while
/// it is held puts it back and ends the program as the signal's own end
/// does; [`interactive_taken`] hands the signals over to the application.
pub struct TakenTerminal(Terminal);

impl std::fmt::Debug for TakenTerminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TakenTerminal").finish_non_exhaustive()
    }
}

impl TakenTerminal {
    /// Takes the terminal on standard input and output, with `overrides`.
    ///
    /// # Errors
    ///
    /// As [`interactive`]'s, when the terminal cannot be entered.
    pub fn enter(overrides: Overrides) -> io::Result<Self> {
        Terminal::enter(overrides).map(Self)
    }
}

/// [`interactive`], on the terminal `taken` before anything slow, when it
/// was; otherwise the terminal is entered here.
///
/// # Errors
///
/// As [`interactive`].
pub fn interactive_taken(
    taken: Option<TakenTerminal>,
    overrides: Overrides,
    make: impl FnOnce(&Waker, &Capabilities) -> (Box<dyn Link>, Start),
) -> io::Result<Exit> {
    let mut terminal = Some(match taken {
        Some(TakenTerminal(terminal)) => terminal,
        None => Terminal::enter(overrides)?,
    });
    // A signal that ends the program is the application's to end: the
    // terminal is put back at once, then the loop is woken.
    if let Some(entered) = terminal.as_mut() {
        entered.hand_signals_over();
    }
    let (waker, caps, (cols, rows)) = match terminal.as_ref() {
        Some(entered) => (entered.waker(), *entered.caps(), entered.size()?),
        None => return Ok(Exit::Quit),
    };
    let (link, start) = make(&waker, &caps);
    let mut app = App::new(
        link,
        start,
        &caps,
        usize::from(cols).saturating_sub(1),
        usize::from(rows),
        Instant::now(),
    );
    app.set_waker(waker.clone());
    let mut presenter = Inline::new(cols, rows);
    let mut full = Full::new(cols, rows);
    let ran = loop {
        let Some(entered) = terminal.as_mut() else {
            break Ok(());
        };
        match run_with(entered, &mut presenter, &mut full, &mut app) {
            Ok(Ran::Ended) => break Ok(()),
            Err(error) => break Err(error),
            // `Ctrl+G`: the terminal is handed to the editor, and taken
            // back whatever it did (`external`).
            Ok(Ran::Editor) => {
                let mut env = crate::external::Env::current();
                env.avoid = app.write_roots();
                let result = crate::external::find(&env).and_then(|program| {
                    let mut handoff = crate::external::TerminalHandoff {
                        terminal: &mut terminal,
                        inline: &mut presenter,
                        overrides,
                    };
                    crate::external::edit(
                        &app.editor_text(),
                        &program,
                        &mut handoff,
                        &std::env::temp_dir(),
                    )
                });
                if let Err(crate::external::EditorError::Terminal(error)) = result {
                    break Err(error);
                }
                app.edited(result);
            }
        }
    };
    let left = terminal.map_or(Ok(()), Terminal::leave);
    // A signal ends the application as that signal, whenever it came: in
    // the loop's own check, or while the loop took a key or drew a frame
    // (whose write then failed, the terminal put back), or after the loop
    // ended for another reason and before the terminal was left. The
    // terminal was put back already, and what the loop and leaving said
    // after it is not news (the review of step 23).
    if let Some(code) = cineris_term::signalled() {
        if !matches!(app.exit(), Some(Exit::Signal(_))) {
            app.signalled(code);
        }
        return Ok(Exit::Signal(code));
    }
    ran?;
    left?;
    Ok(app.exit().cloned().unwrap_or(Exit::Quit))
}

/// Why [`run_with`] gave the terminal back.
enum Ran {
    /// The application ended.
    Ended,
    /// The person asked for the external editor.
    Editor,
}

/// Runs the application on `terminal` until it ends: the interface's
/// loop. See the [module documentation](self).
///
/// # Errors
///
/// When the terminal cannot be read or written: after an emergency (a
/// signal, a panic on this thread) every write fails, and the loop ends.
pub fn run<D: Device>(terminal: &mut Terminal<D>, app: &mut App) -> io::Result<()> {
    let (cols, rows) = terminal.size()?;
    let mut presenter = Inline::new(cols, rows);
    let mut full = Full::new(cols, rows);
    // A terminal of the caller's own has no editor to hand over to: the
    // prompt stays as it was.
    while let Ran::Editor = run_with(terminal, &mut presenter, &mut full, app)? {
        app.edited(Err(crate::external::EditorError::File(io::Error::other(
            "this terminal cannot be handed to an editor",
        ))));
    }
    Ok(())
}

/// The loop, on `terminal` and `presenter`, until the application ends or
/// asks for the external editor.
fn run_with<D: Device>(
    terminal: &mut Terminal<D>,
    presenter: &mut Inline,
    full: &mut Full,
    app: &mut App,
) -> io::Result<Ran> {
    let (cols, rows) = terminal.size()?;
    presenter.resize(cols, rows);
    full.resize(cols, rows);
    // The terminal may be a new one (after the external editor). It needs
    // no word of the mouse here: it starts on the main screen, where the
    // mouse is never reported, and the first frame, drawn before anything
    // is read, asks for the mouse the application wants before it takes
    // the alternate screen.
    full.redraw();
    app.resize(usize::from(presenter.width()), usize::from(rows));
    let mut scheduler = Scheduler::new();
    scheduler.input();
    // What had arrived when the first frame was written, read before the
    // approvals are decided, and taken before anything read after it.
    let mut early = Early::default();
    loop {
        // A signal handed over: the terminal is put back already, so
        // nothing is drawn; the application ends what it was doing.
        if let Some(code) = terminal.ending() {
            app.signalled(code);
            return Ok(Ran::Ended);
        }
        let now = terminal.now();
        if scheduler.wake(now) == Wake::Now {
            // The approvals are decided after the first frame, by a call
            // into the program that reads the person's key and pins, and
            // what was typed while the program started is then thrown away.
            // That is what had arrived before the frame was written, read
            // here, before it: what is typed at the frame, once it is on
            // screen, is the person's, and is kept, however long the call
            // takes (the review of step 29's third pull request: a
            // terminal test's first keys, typed as the frame showed, were
            // lost to it).
            let deciding = app.decides_typed_ahead();
            let mut fence = None;
            if deciding {
                let arrived = crate::secret::password::arrived_on(terminal)?;
                early.0.extend(
                    arrived
                        .events
                        .into_iter()
                        .map(|(event, at, queued)| (event, Came { at, queued })),
                );
                fence = Some(arrived.fence);
            }
            draw(terminal, presenter, full, app, now)?;
            scheduler.drawn(now);
            app.drawn(terminal.now());
            // The approvals decided with no password asked: what was typed
            // while the program started goes nowhere (the second review of
            // the signed approvals, finding 5). That is the typing of the
            // batch, what was not whole by its fence (a paste still open),
            // and a run of typing that began before the frame, up to a
            // quiet gap: a password typed ahead is never half kept (the
            // review of the third small fixes).
            if app.take_typed_ahead() {
                match fence {
                    Some(fence) => {
                        let typed = early.drop_typed();
                        app.typed_ahead_from(fence, typed, terminal.now());
                    }
                    None => crate::secret::password::drain_on(terminal)?,
                }
            }
        }
        if app.exit().is_some() {
            break;
        }
        // What had arrived before the first frame and was kept: taken
        // before anything read after it, its frame at once.
        let mut kept = false;
        while let Some((event, came)) = early.0.pop_front() {
            kept |= take(terminal, presenter, full, &mut scheduler, app, &event, came)?;
            forget(event);
            if app.exit().is_some() {
                break;
            }
        }
        if app.exit().is_some() {
            break;
        }
        if kept {
            scheduler.input();
        }
        scheduler.animate(app.animating().then_some(SPIN), now);
        let mut timeout = match scheduler.wake(now) {
            Wake::Now => Some(Duration::ZERO),
            Wake::At(at) => Some(at.saturating_duration_since(now)),
            Wake::Idle => None,
        };
        // Something the application must draw at a time of its own: a
        // dialog's answers, at the end of its grace.
        let due = app.deadline();
        if let Some(due) = due {
            let wait = due.saturating_duration_since(now);
            timeout = Some(timeout.map_or(wait, |timeout| timeout.min(wait)));
        }

        // Every terminal event already read; a key's frame at once.
        let mut next = terminal.next(timeout)?;
        if let Some(code) = terminal.ending() {
            app.signalled(code);
            return Ok(Ran::Ended);
        }
        let mut input = false;
        while let Some(event) = next.take() {
            let came = Came::now(terminal);
            input |= take(terminal, presenter, full, &mut scheduler, app, &event, came)?;
            forget(event);
            // After the last key the application takes, what is typed is
            // the shell's: nothing more is read.
            if app.exit().is_some() {
                break;
            }
            next = terminal.next(Some(Duration::ZERO))?;
        }
        if due.is_some_and(|due| terminal.now() >= due) {
            scheduler.input();
        }
        // `Ctrl+G`: the caller hands the terminal to the editor, and runs
        // this loop again after.
        if app.take_editor() {
            return Ok(Ran::Editor);
        }
        if input {
            let now = terminal.now();
            draw(terminal, presenter, full, app, now)?;
            scheduler.drawn(now);
            app.drawn(terminal.now());
            if app.exit().is_some() {
                break;
            }
        }

        // What arrived from the core, a slice of it.
        let began = terminal.now();
        loop {
            let drained = app.drain(terminal.now(), BATCH);
            if drained.request {
                scheduler.input();
            } else if drained.changed {
                scheduler.stream();
            }
            if app.exit().is_some() || !drained.more {
                break;
            }
            if terminal.now().saturating_duration_since(began) >= SLICE {
                // The rest waits in the core's queue, for the next frame.
                scheduler.stream();
                break;
            }
            // Keys first, between batches.
            if let Some(event) = terminal.next(Some(Duration::ZERO))? {
                let came = Came::now(terminal);
                let taken = take(terminal, presenter, full, &mut scheduler, app, &event, came)?;
                forget(event);
                if taken {
                    scheduler.input();
                    scheduler.stream();
                    break;
                }
            }
        }
        if app.exit().is_some() {
            let now = terminal.now();
            draw(terminal, presenter, full, app, now)?;
            break;
        }
    }
    // The main screen first, if the viewer or the full-screen presenter has
    // the screen (the mouse off with it): the live region is erased there,
    // so that the shell finds the screen as a plain quit leaves it (the
    // review of step 23).
    terminal.alternate(false)?;
    let caps = *terminal.caps();
    presenter.finish(&caps, terminal)?;
    Ok(Ran::Ended)
}

/// When an event's first byte came, and whether more were read with it.
#[derive(Debug, Clone, Copy)]
struct Came {
    at: Instant,
    queued: bool,
}

impl Came {
    /// The event the terminal read last.
    fn now<D: Device>(terminal: &Terminal<D>) -> Self {
        Self {
            at: terminal.came(),
            queued: terminal.queued(),
        }
    }
}

/// What had arrived when the first frame was written, each with its own
/// [`Came`]. Whatever way the loop ends, what is left of it is forgotten,
/// a paste written over.
#[derive(Default)]
struct Early(std::collections::VecDeque<(Event, Came)>);

impl Early {
    /// Throws away what was typed or pasted in it, a paste written over,
    /// and keeps the rest (a resize, a terminal's reply). When the last of
    /// what was typed came, if any was.
    fn drop_typed(&mut self) -> Option<Instant> {
        let mut typed: Option<Instant> = None;
        for (event, came) in std::mem::take(&mut self.0) {
            if matches!(event, Event::Key(_) | Event::Repeat(_) | Event::Paste(_)) {
                typed = Some(typed.map_or(came.at, |last| last.max(came.at)));
                forget(event);
            } else {
                self.0.push_back((event, came));
            }
        }
        typed
    }
}

impl Drop for Early {
    fn drop(&mut self) {
        for (event, _) in self.0.drain(..) {
            forget(event);
        }
    }
}

/// One terminal event, whose first byte came as `came` says: what it does
/// to the presenter and the scheduler, then to the application. Says
/// whether it was input. Typing still thrown away after the first frame
/// ([`App::typed_ahead_drops`]) does nothing.
fn take<D: Device>(
    terminal: &mut Terminal<D>,
    presenter: &mut Inline,
    full: &mut Full,
    scheduler: &mut Scheduler,
    app: &mut App,
    event: &Event,
    came: Came,
) -> io::Result<bool> {
    if app.typed_ahead_drops(event, came.at, terminal.now()) {
        return Ok(false);
    }
    match event {
        Event::Resize { cols, rows } => {
            presenter.resize(*cols, *rows);
            full.resize(*cols, *rows);
            app.resize(usize::from(presenter.width()), usize::from(*rows));
            scheduler.input();
        }
        Event::Resumed => {
            presenter.restart();
            full.redraw();
            scheduler.input();
        }
        Event::Reply(_) => {
            app.set_caps(terminal.caps());
            scheduler.input();
        }
        _ => {}
    }
    // Keys read together were typed together: the first of them does not
    // answer a dialog however long the read before them took.
    if matches!(event, Event::Key(_)) && came.queued {
        app.burst(terminal.now());
    }
    // Judged for readiness when its first byte came, which a key the
    // terminal held for what might follow it (an ESC while the replies to
    // the queries are due) did well before it was read; counted as input
    // when it was read.
    let input = app.terminal_pressed(event, came.at, terminal.now());
    for effect in app.take_effects() {
        match effect {
            Effect::Redraw => {
                presenter.redraw();
                full.redraw();
            }
            Effect::Copy(text) => terminal.copy(&text)?,
            Effect::Suspend => {
                // As at the end: the live region is on the main screen. The
                // next frame takes the viewer's screen again.
                terminal.alternate(false)?;
                let caps = *terminal.caps();
                presenter.finish(&caps, terminal)?;
                terminal.suspend();
                // On Unix the program stops here; on resuming, the terminal
                // gives `Event::Resumed`, and the presenter starts again.
                presenter.restart();
                scheduler.input();
            }
        }
    }
    Ok(input)
}

/// A terminal event the application has taken: a paste's text, which may
/// have been a password (since the signed approvals), is written over
/// before it is freed.
fn forget(event: Event) {
    crate::secret::password::forget(event);
}

fn draw<D: Device>(
    terminal: &mut Terminal<D>,
    presenter: &mut Inline,
    full: &mut Full,
    app: &mut App,
    now: Instant,
) -> io::Result<()> {
    // While the approvals password is asked, the terminal opens to no other
    // program (since the signed approvals). Tried again at the next frame
    // when the system refuses: the password is asked either way.
    let _ = terminal.set_exclusive(app.asking_password());
    // The viewer and the full-screen presenter own the alternate screen:
    // the main screen, its scrollback and the live region wait as they
    // were. A screen entered again is drawn whole.
    if app.viewing() || app.full_screen() {
        if !terminal.is_alternate() {
            full.redraw();
        }
        // The mouse as the application wants it now: not while text is
        // shown to copy by hand.
        terminal.set_mouse(app.mouse())?;
        terminal.alternate(true)?;
        let caps = *terminal.caps();
        let (lines, cursor) = if app.viewing() {
            let width = usize::from(full.width());
            (app.viewer_frame(usize::from(full.rows()), width, now), None)
        } else {
            app.screen_frame(now)
        };
        full.draw(
            &Screen {
                lines: &lines,
                cursor,
            },
            &caps,
            terminal,
        )?;
        return Ok(());
    }
    if terminal.is_alternate() {
        terminal.alternate(false)?;
        presenter.redraw();
    }
    let (commit, live, cursor) = app.frame(now);
    let caps = *terminal.caps();
    presenter.draw(
        &Frame {
            commit: &commit,
            live: &live,
            cursor: Some(cursor),
        },
        &caps,
        terminal,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
