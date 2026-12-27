//! Debugging as the window runs it: the programs being debugged and their
//! adapters, the breakpoints and watched expressions kept for them, and
//! what each adapter says carried to the editors, the Debug sidebar and
//! the Debug Console.
//!
//! Nothing is polled: an adapter, a build, or a search for what to debug
//! runs on threads of its own and wakes the window as it answers.

pub(in crate::window) mod act;
pub(in crate::window) mod console;
pub(in crate::window) mod notice;
pub(in crate::window) mod shown;
pub(in crate::window) mod start;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use serde_json::json;
use winter_base::persist::write_atomic;
use winter_base::wake::Waker;
use winter_dap::adapters::Language;
use winter_dap::breakpoints::{Breakpoint, Breakpoints};
use winter_dap::client::{Adapter, Incoming, Reach, SessionId};
use winter_dap::launch::{Config, Run};
use winter_dap::protocol::{Exception, Frame, Stop, TerminalRequest, Variable};
use winter_dap::session::{Change, Phase, RowKind, Session, Target, VarRow, watch_path};
use winter_model::editor::OpenTarget;
use winter_model::layout::{BottomPanelKind, Region, SidebarKind, TabId};
use winter_text::{BreakpointLook, BreakpointMark, DebugMarks, StoppedAt, TextEditor};

use crate::window::App;
use act::Asked;
use console::{Console, LineKind};
use notice::DebugNotice;
use start::{Building, Work};

// ========================================================================
// Constants
// ========================================================================

/// The files breakpoints and watched expressions are kept in.
const BREAKPOINTS_FILE: &str = "breakpoints.json";
const WATCHES_FILE: &str = "debug-watches.json";

/// What a stop's reason is called where it says no more.
const STOP_REASONS: [(&str, &str); 9] = [
    ("breakpoint", "Stopped at a breakpoint"),
    ("data breakpoint", "Stopped at a change of data"),
    ("entry", "Stopped at the start"),
    ("exception", "Stopped at an exception"),
    ("function breakpoint", "Stopped at a function breakpoint"),
    ("goto", "Stopped"),
    ("instruction breakpoint", "Stopped at an instruction"),
    ("pause", "Paused"),
    ("step", "Stopped after a step"),
];

/// What a stop is called for any other reason.
const STOPPED: &str = "Stopped";

// ========================================================================
// Data Structures
// ========================================================================

/// What the window keeps of debugging.
pub(in crate::window) struct DebugState {
    /// What each question put to a program was for.
    asked: HashMap<(SessionId, u64), Asked>,
    /// What was last begun, with all it starts together.
    begun: Option<Config>,
    pub(in crate::window) breakpoints: Breakpoints,
    building: Option<Building>,
    /// What the open list offers to debug, and the project it is for.
    choices: Option<(PathBuf, Vec<Config>)>,
    pub(in crate::window) console: Console,
    /// The program looked at.
    current: Option<SessionId>,
    /// What the open question is about.
    editing: Option<Editing>,
    /// Whether what there is to debug is being looked for.
    finding: bool,
    inbox: Option<Inbox>,
    /// What was debugged last in each project.
    last: HashMap<PathBuf, Config>,
    /// Whether what was kept has been read.
    loaded: bool,
    /// What the files were last marked by.
    marked: Option<(u64, u64)>,
    next_id: SessionId,
    /// What is still to be started along with what runs.
    queued: VecDeque<Config>,
    /// What to start once what runs has ended.
    restarting: Option<Config>,
    /// Counts the changes to what is shown.
    revision: u64,
    running: Vec<Running>,
    /// Whether the program looked at runs only until a step is over.
    stepping: bool,
    /// Whether what is kept is written to disk: not in a test.
    stored: bool,
    waker: Waker,
    pub(in crate::window) watches: Vec<String>,
    work: Option<(Sender<Work>, Receiver<Work>)>,
}

/// A program being debugged.
struct Running {
    adapter: Adapter,
    /// What it was started from; `None` for one another program started.
    config: Option<Config>,
    /// The program that started it.
    parent: Option<SessionId>,
    session: Session,
    /// Whether the user ended it, so that how it ended says nothing.
    stopped: bool,
}

/// What every adapter says, and where it is heard.
struct Inbox {
    from: Receiver<Incoming>,
    to: Sender<Incoming>,
}

/// What a question typed into the picker is about.
#[derive(Clone, Debug, PartialEq)]
enum Editing {
    Breakpoint(PathBuf, u32),
    Value(i64, Box<Variable>),
    /// The watched expression that is to be another.
    Watch(String),
}

// ========================================================================
// DebugState Implementations
// ========================================================================

impl DebugState {
    /// Nothing being debugged, `waker` waking the window as something is
    /// heard.
    pub(in crate::window) fn new(waker: &Waker) -> Self {
        Self {
            asked: HashMap::new(),
            begun: None,
            breakpoints: Breakpoints::default(),
            building: None,
            choices: None,
            console: Console::default(),
            current: None,
            editing: None,
            finding: false,
            inbox: None,
            last: HashMap::new(),
            loaded: false,
            marked: None,
            next_id: 1,
            queued: VecDeque::new(),
            restarting: None,
            revision: 0,
            running: Vec::new(),
            stepping: false,
            stored: !cfg!(test),
            waker: waker.clone(),
            watches: Vec::new(),
            work: None,
        }
    }

    /// The program looked at, while it is debugged.
    pub(in crate::window) fn session(&self) -> Option<&Session> {
        let current = self.current?;
        self.alive()
            .find(|running| running.session.id() == current)
            .map(|running| &running.session)
    }

    /// The same, to act on.
    fn session_mut(&mut self) -> Option<&mut Session> {
        let current = self.current?;
        self.running
            .iter_mut()
            .map(|running| &mut running.session)
            .find(|session| session.id() == current && session.phase() != Phase::Ended)
    }

    /// The programs debugged, each with whether it is the one looked at.
    pub(in crate::window) fn sessions(&self) -> Vec<(&Session, bool)> {
        self.alive()
            .map(|running| &running.session)
            .map(|session| (session, Some(session.id()) == self.current))
            .collect()
    }

    /// Whether a program is debugged, or about to be.
    pub(in crate::window) fn is_on(&self) -> bool {
        self.building.is_some() || self.alive().next().is_some()
    }

    /// Whether a program is being built to be debugged.
    pub(in crate::window) fn is_building(&self) -> bool {
        self.building.is_some()
    }

    /// Whether the program looked at is stopped, to be stepped.
    pub(in crate::window) fn is_stopped(&self) -> bool {
        self.session()
            .is_some_and(|session| session.phase() == Phase::Stopped)
    }

    /// Counts the changes to what is shown of the programs, and to the
    /// breakpoints.
    pub(in crate::window) fn revision(&self) -> (u64, u64) {
        (self.revision, self.breakpoints.generation())
    }

    /// When a program told to end is next looked at.
    pub(in crate::window) fn deadline(&self) -> Option<Instant> {
        self.running
            .iter()
            .filter_map(|running| running.session.deadline())
            .min()
    }

    fn alive(&self) -> impl Iterator<Item = &Running> {
        self.running
            .iter()
            .filter(|running| running.session.phase() != Phase::Ended)
    }

    /// Look at the program that most wants it: one stopped, else the
    /// newest, one that only started others last.
    fn look_at_another(&mut self) {
        let rank = |running: &&Running| {
            let session = &running.session;
            let id = session.id();
            let parent = self.running.iter().any(|it| it.parent == Some(id));
            (session.phase() == Phase::Stopped, !parent, id)
        };
        self.current = self.alive().max_by_key(rank).map(|it| it.session.id());
    }

    /// Where every adapter is heard, made on first use.
    fn heard_at(&mut self) -> Sender<Incoming> {
        let waker = &self.waker;
        let inbox = self.inbox.get_or_insert_with(|| {
            let (to, from) = mpsc::channel();
            Inbox {
                from: waker.relay(from),
                to,
            }
        });
        inbox.to.clone()
    }

    /// The marks of every file: its breakpoints, and where the program
    /// looked at is stopped.
    fn marks(&self) -> HashMap<PathBuf, DebugMarks> {
        let mut marks: HashMap<PathBuf, DebugMarks> = HashMap::new();
        for (path, breakpoints) in self.breakpoints.files() {
            let shown = breakpoints
                .iter()
                .map(|breakpoint| BreakpointMark {
                    line: breakpoint.line,
                    look: self.look_of(path, breakpoint),
                    note: self.note_of(path, breakpoint),
                })
                .collect();
            marks.entry(path.to_path_buf()).or_default().breakpoints = shown;
        }
        let stopped = self.session().filter(|_| self.is_stopped());
        if let Some(session) = stopped
            && let Some(frame) = session.frame()
            && let Some(path) = frame.source.path.clone()
        {
            let first = session.thread().and_then(|thread| thread.frames.first());
            let values = session
                .locals()
                .into_iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect();
            marks.entry(path).or_default().stopped = Some(StoppedAt {
                line: frame.line,
                top: first.is_some_and(|first| first.id == frame.id),
                values,
                why: session.exception().map(Exception::said),
            });
        }
        marks
    }

    /// How `breakpoint` of `path` is drawn: off where no program running
    /// will stop at it.
    pub(in crate::window) fn look_of(
        &self,
        path: &Path,
        breakpoint: &Breakpoint,
    ) -> BreakpointLook {
        let mut placed = self
            .alive()
            .filter_map(|running| running.session.placed(path, breakpoint.line))
            .peekable();
        let missed = placed.peek().is_some() && placed.all(|placed| !placed.verified);
        match (breakpoint.disabled || missed, breakpoint.is_plain()) {
            (true, _) => BreakpointLook::Off,
            (false, true) => BreakpointLook::On,
            (false, false) => BreakpointLook::Conditional,
        }
    }

    /// What `breakpoint` of `path` says of itself.
    pub(in crate::window) fn note_of(&self, path: &Path, breakpoint: &Breakpoint) -> String {
        if breakpoint.disabled {
            return "Breakpoint, turned off".to_string();
        }
        let mut said = vec![
            breakpoint
                .note()
                .unwrap_or_else(|| "Breakpoint".to_string()),
        ];
        let missed = self
            .alive()
            .filter_map(|running| running.session.placed(path, breakpoint.line))
            .find(|placed| !placed.verified);
        if self.look_of(path, breakpoint) == BreakpointLook::Off {
            let why = missed.and_then(|placed| placed.message.clone());
            said.push(why.unwrap_or_else(|| "The program has no code here to stop at".to_string()));
        }
        said.join("\n")
    }

    /// The watched expressions while nothing is debugged: names, with
    /// nothing to come to yet.
    fn idle_watch_rows(&self) -> Vec<VarRow> {
        let watches = self.watches.iter();
        watches
            .map(|expression| VarRow {
                changed: false,
                depth: 0,
                open: None,
                path: watch_path(expression),
                what: RowKind::Variable(
                    Variable {
                        name: expression.clone(),
                        ..Variable::default()
                    },
                    0,
                ),
            })
            .collect()
    }

    /// Read what was kept, once.
    fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) || !self.stored {
            return;
        }
        if let Some(path) = crate::paths::state_file(BREAKPOINTS_FILE) {
            self.breakpoints = Breakpoints::load(&path);
        }
        self.watches = crate::paths::state_file(WATCHES_FILE)
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
    }

    /// Keep the breakpoints for the next window.
    fn keep_breakpoints(&self) -> Result<(), String> {
        match crate::paths::state_file(BREAKPOINTS_FILE).filter(|_| self.stored) {
            Some(path) => self.breakpoints.save(&path).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    /// Watch `watches`, in every program and the next window.
    fn set_watches(&mut self, watches: Vec<String>) {
        for running in &mut self.running {
            running.session.watch(&watches);
        }
        if let Some(path) = crate::paths::state_file(WATCHES_FILE).filter(|_| self.stored) {
            // Kept for convenience: not worth a word where it fails.
            let _ = write_atomic(&path, json!(watches).to_string());
        }
        self.watches = watches;
        self.revision += 1;
    }
}

// ========================================================================
// App: what the programs say
// ========================================================================

impl App {
    /// Take what the adapters, the builds and the searches have said, and
    /// mark the files by it. Whether anything needs drawing again.
    pub(in crate::window) fn deliver_debug(&mut self) -> bool {
        self.host.debug.load();
        let mut any = false;
        while let Some(work) = self.host.debug.next_work() {
            self.take_debug_work(work);
            any = true;
        }
        let next = |debug: &DebugState| debug.inbox.as_ref()?.from.try_recv().ok();
        while let Some(Incoming { said, session }) = next(&self.host.debug) {
            let debug = &mut self.host.debug;
            let mut running = debug.running.iter_mut();
            let heard = running
                .find(|running| running.session.id() == session)
                .map(|running| running.session.hear(said, &debug.breakpoints));
            if let Some(changes) = heard {
                self.apply_debug(session, changes);
                any = true;
            }
        }
        let now = Instant::now();
        let due: Vec<SessionId> = self
            .host
            .debug
            .running
            .iter()
            .filter(|running| running.session.deadline().is_some_and(|due| due <= now))
            .map(|running| running.session.id())
            .collect();
        for session in due {
            let changes = self
                .host
                .debug
                .running_mut(session)
                .map(|running| running.session.expire(now))
                .unwrap_or_default();
            self.apply_debug(session, changes);
            any = true;
        }
        any | self.follow_moved_breakpoints() | self.mark_debugged_files()
    }

    /// Keep the breakpoints on the lines that edits have moved.
    fn follow_moved_breakpoints(&mut self) -> bool {
        let moved = winter_text::take_moved_breakpoints();
        for (path, lines) in &moved {
            self.host.debug.breakpoints.moved(path, lines);
        }
        if !moved.is_empty() {
            self.keep_breakpoints();
        }
        !moved.is_empty()
    }

    /// Show the breakpoints and where the program is in the files, where
    /// either has changed.
    fn mark_debugged_files(&mut self) -> bool {
        let debug = &mut self.host.debug;
        let now = debug.revision();
        if debug.marked == Some(now) {
            return false;
        }
        debug.marked = Some(now);
        winter_text::mark_debugging(debug.marks());
        true
    }

    /// Keep the breakpoints for the next window, saying so where that
    /// fails.
    fn keep_breakpoints(&mut self) {
        if let Err(why) = self.host.debug.keep_breakpoints() {
            self.notify(DebugNotice::BreakpointsNotKept(why));
        }
    }

    /// Do what came of something the program `id` or its user did.
    fn apply_debug(&mut self, id: SessionId, changes: Vec<Change>) {
        for change in changes {
            self.host.debug.revision += 1;
            match change {
                Change::Answered { token, result } => {
                    if let Some(asked) = self.host.debug.asked.remove(&(id, token)) {
                        self.take_debug_answer(asked, result);
                    }
                }
                Change::Ended(exit) => self.debugged_ended(id, exit),
                Change::Excepted(exception) => {
                    let console = &mut self.host.debug.console;
                    console.say(LineKind::Error, &exception.said());
                }
                Change::Failed(why) => {
                    let why = notice::explain(&why);
                    self.host.debug.console.say(LineKind::Error, &why);
                    self.notify(DebugNotice::Failed(why));
                    self.let_debugged_go(id);
                }
                Change::Refreshed | Change::Resumed => {}
                Change::Refused(why) => {
                    self.host.debug.console.say(LineKind::Error, &why);
                    self.notify(DebugNotice::Refused(why));
                }
                Change::RunInTerminal(seq, request) => {
                    let started = self.run_debugged_in_terminal(&request);
                    if let Some(running) = self.host.debug.running_mut(id) {
                        running.session.terminal_started(seq, started);
                    }
                }
                Change::Showing(frame) => self.show_debugged_frame(id, &frame),
                Change::StartedAnother(target) => self.debug_another(id, *target),
                Change::Stopped(_) => {
                    let debug = &mut self.host.debug;
                    debug.stepping = false;
                    if !debug.is_stopped() {
                        debug.current = Some(id);
                    }
                    self.show_debug_sidebar();
                }
                Change::Wrote(output) => self.host.debug.console.write(&output),
            }
        }
    }

    /// The program `id` has ended, returning `exit` where that is known.
    fn debugged_ended(&mut self, id: SessionId, exit: Option<i64>) {
        let debug = &mut self.host.debug;
        let ended = debug.running_mut(id).map(|running| {
            let name = running.session.target().name.clone();
            let attached = matches!(
                running.config.as_ref().map(|config| &config.run),
                Some(Run::Connect(_) | Run::Process(_))
            );
            (name, running.parent.is_none(), running.stopped, attached)
        });
        if let Some((name, true, stopped, attached)) = ended {
            let said = match exit.filter(|_| !stopped) {
                None if stopped && attached => format!("{name} goes on without the debugger"),
                Some(code) => format!("{name} ended with {code}"),
                None => format!("{name} ended"),
            };
            debug.console.say(LineKind::Aside, &said);
        }
        self.let_debugged_go(id);
    }

    /// Let the adapter of the program `id` go, and those of the programs it
    /// started; look at another, or start what is to be started again.
    fn let_debugged_go(&mut self, id: SessionId) {
        let debug = &mut self.host.debug;
        if let Some(running) = debug.running_mut(id) {
            running.adapter.close();
        }
        debug.asked.retain(|(session, _), _| *session != id);
        // Kept until all are over, for what they say last.
        if debug.alive().next().is_none() {
            debug.current = None;
        } else if debug.current == Some(id) {
            debug.look_at_another();
        }
        if !debug.is_on()
            && let Some(config) = debug.restarting.take()
        {
            self.begin_debugging(config);
        }
    }

    /// Debug `target` as well, which the program `parent` started and its
    /// adapter waits for.
    fn debug_another(&mut self, parent: SessionId, target: Target) {
        let address = self
            .host
            .debug
            .running_mut(parent)
            .and_then(|running| running.adapter.address());
        match address {
            Some(address) => {
                self.open_debug_session(&Reach::Listening(address), target, None, Some(parent));
            }
            None => {
                let why = format!("{} cannot be debugged along with this", target.name);
                self.host.debug.console.say(LineKind::Error, &why);
            }
        }
    }

    /// Reach an adapter and have it debug `target`.
    fn open_debug_session(
        &mut self,
        reach: &Reach,
        target: Target,
        config: Option<Config>,
        parent: Option<SessionId>,
    ) {
        let debug = &mut self.host.debug;
        let id = debug.next_id;
        debug.next_id += 1;
        let to = debug.heard_at();
        let started = Adapter::start(reach, id, to).and_then(|adapter| {
            let port = adapter.port().ok_or("the debugger ended at once")?;
            Ok((adapter, port))
        });
        match started {
            Ok((adapter, port)) => {
                // Those all over are let go of now, their last words said.
                if parent.is_none() {
                    debug
                        .running
                        .retain(|running| running.session.phase() != Phase::Ended);
                }
                let session = Session::begin(id, target, port, &debug.watches);
                debug.running.push(Running {
                    adapter,
                    config,
                    parent,
                    session,
                    stopped: false,
                });
                // One stopped already goes on being looked at.
                if !debug.is_stopped() {
                    debug.current = Some(id);
                }
                debug.stepping = false;
                debug.revision += 1;
            }
            Err(why) => self.notify(DebugNotice::Failed(why)),
        }
        self.dirty = true;
    }

    /// Run what `request` asks for in a terminal tab: its process, or why
    /// it did not start.
    fn run_debugged_in_terminal(
        &mut self,
        request: &TerminalRequest,
    ) -> Result<Option<u32>, String> {
        let (program, args) = request
            .args
            .split_first()
            .ok_or("nothing to run in a terminal")?;
        let mut builder = winter_pty::CommandBuilder::new(program);
        builder.args(args);
        let dir = request.cwd.clone().unwrap_or_else(|| self.working_dir());
        builder.cwd(dir);
        for (name, value) in &request.env {
            match value {
                Some(value) => builder.env(name, value),
                None => builder.env_remove(name),
            }
        }
        self.focus_main_area();
        let before = self.layout().focused();
        self.spawn_command_tab(builder, request.title.as_deref().unwrap_or(program));
        let tab = self.layout().focused();
        let terminal = self.open_tabs.terminal(&tab).filter(|_| tab != before);
        match terminal {
            Some(terminal) => Ok(terminal.child_pid()),
            None => Err(format!("{program} did not start")),
        }
    }

    /// Show where `frame` of the program `id` is, where that is the one
    /// looked at, leaving the keyboard in a panel that has it.
    fn show_debugged_frame(&mut self, id: SessionId, frame: &Frame) {
        if self.host.debug.current != Some(id) {
            return;
        }
        let path = frame.source.path.as_ref().filter(|path| path.is_file());
        let Some(path) = path.filter(|_| frame.line > 0) else {
            if frame.source.reference > 0 {
                self.read_debugged_source(frame);
            } else {
                self.notify(DebugNotice::NoSource(frame.name.clone()));
            }
            return;
        };
        let target = OpenTarget::at(
            path.clone(),
            frame.line as usize,
            Some(frame.column.max(1) as usize),
        );
        let focused = self.layout().focused();
        let in_panel = self.layout().region_of(focused) != Some(Region::Main);
        self.focus_main_area();
        // A pane showing the file already is where to look.
        if let Some(shown) = self.tab_showing_text(path) {
            self.set_focus(shown);
        }
        self.open_file_editor(target);
        if in_panel {
            self.set_focus(focused);
        }
    }

    /// The front tab of a pane that is a text editor on `path`.
    fn tab_showing_text(&self, path: &Path) -> Option<TabId> {
        let mut shown = self.shown_text_editors().into_iter().map(|(tab, _)| tab);
        shown.find(|tab| {
            let slot = self.open_tabs.page(tab);
            slot.and_then(|slot| slot.page.with_kind(TextEditor::debug_place))
                .is_some_and(|(open, _)| open == path)
        })
    }

    /// Show the Debug sidebar, leaving the keyboard where it is.
    pub(in crate::window) fn show_debug_sidebar(&mut self) {
        let focused = self.layout().focused();
        self.show_sidebar_view(SidebarKind::Debug);
        if self.layout().focused() != focused {
            self.set_focus(focused);
        }
    }

    /// Show the Debug Console, leaving the keyboard where it is.
    fn show_debug_console(&mut self) {
        self.open_bottom_view(BottomPanelKind::DebugConsole, false);
    }
}

impl DebugState {
    fn running_mut(&mut self, id: SessionId) -> Option<&mut Running> {
        self.running
            .iter_mut()
            .find(|running| running.session.id() == id)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Why the program is stopped, in words.
pub(in crate::window) fn why_stopped(stop: &Stop) -> String {
    let reason = STOP_REASONS
        .iter()
        .find(|(reason, _)| *reason == stop.reason)
        .map_or(STOPPED, |(_, said)| *said);
    let said = stop.description.as_deref().unwrap_or(reason);
    match stop.text.as_deref().filter(|text| *text != said) {
        Some(text) if !text.is_empty() => format!("{said}: {text}"),
        _ => said.to_string(),
    }
}

/// Whether the file at `path` is one a debugger reads.
pub(in crate::window) fn is_debuggable(path: &Path) -> bool {
    Language::of(path).is_some() && winter_base::remote::parse(path).is_none()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(all(test, unix))]
mod tests {
    use std::fs;

    use serde_json::Value;
    use winter_dap::client::{AdapterCommand, Said};
    use winter_dap::launch::Together;

    use super::*;
    use crate::window::editor::EditorKind;
    use crate::window::test_support::app_with_tabs;

    /// Debug a program called `name` under an adapter that says nothing.
    fn debug(app: &mut App, name: &str) -> SessionId {
        let quiet = ["sh", "-c", "cat > /dev/null"].map(str::to_string);
        let reach = Reach::Start(AdapterCommand {
            argv: quiet.to_vec(),
            cwd: std::env::temp_dir(),
            env: Vec::new(),
        });
        let target = Target {
            name: name.to_string(),
            ..Target::default()
        };
        app.open_debug_session(&reach, target, None, None);
        app.host.debug.current.expect("a program is looked at")
    }

    /// The adapter of the program `id` says `event` happened.
    fn happens(app: &mut App, id: SessionId, event: &str, body: Value) {
        let said = Said::Happened {
            event: event.to_string(),
            body,
        };
        let debug = &mut app.host.debug;
        let mut running = debug.running.iter_mut();
        let running = running.find(|it| it.session.id() == id).expect("running");
        let changes = running.session.hear(said, &debug.breakpoints);
        app.apply_debug(id, changes);
    }

    fn stops(app: &mut App, id: SessionId) {
        let body = json!({"reason": "step", "threadId": 1, "allThreadsStopped": true});
        happens(app, id, "stopped", body);
    }

    #[test]
    fn test_a_stop_brings_the_sidebar_up_and_leaves_the_keyboard_where_it_is() {
        let mut app = app_with_tabs(2);
        let focused = app.layout().focused();
        let id = debug(&mut app, "demo");
        assert!(app.key_context(focused).debugging);
        assert!(!app.key_context(focused).paused);
        stops(&mut app, id);
        assert!(app.key_context(focused).paused);
        let sidebar = app.sidebar_view(SidebarKind::Debug).expect("the sidebar");
        assert!(app.layout().shown_tabs().contains(&sidebar));
        assert_eq!(app.layout().focused(), focused);
    }

    #[test]
    fn test_an_exception_says_what_it_is_in_the_status_bar_and_at_the_line() {
        let mut app = app_with_tabs(1);
        assert_eq!(app.debug_standing(), None);
        let id = debug(&mut app, "demo");
        assert!(!app.debug_standing().expect("debugged").stopped);
        let exception = Exception {
            kind: "ValueError".to_string(),
            message: "no such port".to_string(),
            trace: None,
        };
        app.apply_debug(id, vec![Change::Excepted(exception)]);
        let last = app.host.debug.console.lines().last().expect("a line");
        assert_eq!(last.text, "ValueError: no such port");
        stops(&mut app, id);
        let standing = app.debug_standing().expect("debugged");
        assert!(standing.stopped);
        assert!(standing.tooltip().starts_with("Debugging demo: Stopped"));
    }

    #[test]
    fn test_a_group_that_cannot_start_its_first_starts_none_and_is_begun_again_whole() {
        let mut app = app_with_tabs(1);
        let one = |name: &str| {
            let run = Run::Program(PathBuf::from("/none/such"));
            let mut config = Config::new(name, Language::Native, run, Path::new("/"));
            config.adapter = Some("no such debugger".to_string());
            config
        };
        let mut group = one("server");
        group.together = Some(Together {
            name: "all".to_string(),
            others: vec![one("client")],
        });
        app.begin_debugging(group.clone());
        assert!(app.host.debug.queued.is_empty());
        assert!(!app.host.debug.is_on());
        assert_eq!(app.host.debug.begun, Some(group));
    }

    #[test]
    fn test_a_program_that_ends_says_so_and_leaves_nothing_to_wait_for() {
        let mut app = app_with_tabs(1);
        let id = debug(&mut app, "demo");
        happens(&mut app, id, "exited", json!({"exitCode": 3}));
        happens(&mut app, id, "terminated", json!({}));
        let debug = &app.host.debug;
        assert!(!debug.is_on());
        assert_eq!(debug.deadline(), None, "an idle window is not woken");
        let lines = debug.console.lines();
        let last = &lines.last().expect("a line").text;
        assert_eq!(last, "demo ended with 3");
    }

    #[test]
    fn test_a_program_running_on_does_not_hide_the_one_that_stopped() {
        let mut app = app_with_tabs(1);
        let server = debug(&mut app, "server");
        let client = debug(&mut app, "client");
        stops(&mut app, server);
        assert_eq!(app.host.debug.current, Some(server));
        // One stopping next does not take what is being looked at away.
        stops(&mut app, client);
        assert_eq!(app.host.debug.current, Some(server));
        happens(&mut app, server, "terminated", json!({}));
        assert_eq!(app.host.debug.current, Some(client));
    }

    #[test]
    fn test_the_breakpoint_key_marks_the_line_of_the_file_in_front() {
        let dir = std::env::temp_dir().join(format!("winter-debug-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a folder");
        let file = dir.join("main.rs");
        fs::write(&file, "fn main() {\n}\n").expect("written");
        let mut app = app_with_tabs(1);
        let editor = TextEditor::new(file.clone(), None).expect("opens");
        app.show_editor(EditorKind::Text, Box::new(editor));
        app.toggle_breakpoint();
        let (path, marks) = app.host.debug.marks().into_iter().next().expect("marked");
        assert!(path.ends_with("main.rs"));
        assert_eq!(marks.breakpoints[0].line, 1);
        assert_eq!(marks.breakpoints[0].look, BreakpointLook::On);
        app.toggle_breakpoint();
        assert!(app.host.debug.marks().is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
