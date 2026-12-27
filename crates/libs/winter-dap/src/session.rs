//! One program being debugged: what is asked of its adapter, what the
//! answers come to, and what a stopped program shows.
//!
//! Every answer that belongs to a stop is dropped once the program has gone
//! on: an adapter's ids mean nothing past it. What was open stays open from
//! one stop to the next by its path of names, not by those ids.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::adapters::{self, Language};
use crate::breakpoints::Breakpoints;
use crate::client::{Port, Said, SessionId};
use crate::protocol::{
    self, Capabilities, Exception, ExceptionFilter, Frame, Output, Placed, Scope, TerminalRequest,
    Thread, Variable,
};

// ========================================================================
// Constants
// ========================================================================

/// How many calls of a stack are read at a time.
const FRAMES_PAGE: usize = 50;

/// How many numbered parts of a variable are read and shown at a time.
pub const PARTS_PAGE: usize = 100;

/// How long a program told to end is given before it is made to.
const STOP_GRACE: Duration = Duration::from_secs(3);

/// The first name of a watched expression's path, which no scope has.
const WATCH_ROOT: &str = "\u{1}watch";

/// What starts the names of the exceptions of a language Winter does not
/// debug.
const ADA: &str = "Ada ";

/// The adapter that quits before it has passed on the last of what a
/// program wrote, and the command that has it wait for that.
const GDB: &str = "gdb";
const GDB_LINGER: &str = "python import time; time.sleep(0.2)";

/// What a breakpoint's hit count is asked for as.
const HITS: &str = "hitCondition";

/// The reason of a stop at an exception.
const EXCEPTION: &str = "exception";

// ========================================================================
// Data Structures
// ========================================================================

/// A way to reach a part of a variable: its scope's name, then each name
/// down to it.
pub type VarPath = Vec<String>;

/// How a program is started, or found running.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Begin {
    /// It runs already.
    Attach,
    /// The adapter starts it.
    #[default]
    Launch,
}

/// What a session debugs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    /// Which adapter does (`codelldb`).
    pub adapter: String,
    /// How it begins.
    pub begin: Begin,
    /// Whether the adapter is told what to run only once it has its
    /// breakpoints: GDB runs a program as soon as it is told of it.
    pub begin_last: bool,
    /// What people call it.
    pub name: String,
    /// What the adapter is told, in its own words.
    pub options: Value,
    /// Folders here and what they are called where the program runs.
    pub paths: Vec<(PathBuf, PathBuf)>,
}

/// Where a program is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    /// It has ended.
    Ended,
    /// It runs.
    Running,
    /// It is being started.
    Starting,
    /// It, or a thread of it, is stopped to be looked at.
    Stopped,
    /// It was told to end.
    Stopping,
}

/// A step of a stopped thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    /// Back over a line, where the adapter keeps what went before.
    Back,
    /// Into the call the line makes.
    Into,
    /// To the line's caller.
    Out,
    /// Over the line.
    Over,
}

/// What came of a message, for the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// What was asked with [`Session::ask`] has an answer.
    Answered {
        /// Which asking.
        token: u64,
        /// What it returned, or why it failed.
        result: Result<Value, String>,
    },
    /// What the exception stopped at says of itself.
    Excepted(Exception),
    /// The program has ended, with what it returned where that is known.
    Ended(Option<i64>),
    /// It could not be debugged, and why.
    Failed(String),
    /// Something of what is shown changed.
    Refreshed,
    /// The program goes on.
    Resumed,
    /// Something could not be done, and why.
    Refused(String),
    /// The program is to run in a terminal; answered with
    /// [`Session::terminal_started`].
    RunInTerminal(u64, TerminalRequest),
    /// The frame looked at is this one now.
    Showing(Frame),
    /// The program started another to be debugged too.
    StartedAnother(Box<Target>),
    /// The program stopped, and why.
    Stopped(protocol::Stop),
    /// Something was written.
    Wrote(Output),
}

/// A row of the tree a stopped program's variables make.
#[derive(Clone, Debug, PartialEq)]
pub struct VarRow {
    /// Whether it holds something else than at the last stop.
    pub changed: bool,
    /// How deep it is.
    pub depth: usize,
    /// Whether its parts are shown; `None` where it has none.
    pub open: Option<bool>,
    /// Where it is.
    pub path: VarPath,
    /// What it is.
    pub what: RowKind,
}

/// What a row of the variables is.
#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    /// What it stands under could not be read, and why.
    Failed(String),
    /// Some parts are not shown yet: how many are, and of how many where
    /// that is known.
    More(usize, Option<usize>),
    /// Its parts are being read.
    Reading,
    /// A scope.
    Scope(String),
    /// A variable, and what its parts and it are set under.
    Variable(Variable, i64),
}

/// A thread, and where it is.
#[derive(Clone, Debug, Default)]
pub struct ThreadState {
    /// Its calls, once read; the innermost first.
    pub frames: Vec<Frame>,
    /// Whether more calls are there to be read.
    pub more: bool,
    /// Why it is stopped; `None` while it runs.
    pub stopped: Option<protocol::Stop>,
    /// Which thread.
    pub thread: Thread,
}

/// A variable the program stops at a change of. It lives no longer than
/// the program, whose own name for it this holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DataStop {
    /// What the adapter knows it by.
    id: String,
    /// The variable's name.
    pub name: String,
    /// Where the adapter put it.
    pub placed: Placed,
}

/// A watched expression, and what it came to last.
#[derive(Clone, Debug)]
struct Watch {
    expression: String,
    /// `None` until answered in this stop.
    result: Option<Result<Variable, String>>,
}

/// The parts of a variable or scope, as far as they were read.
#[derive(Clone, Debug, Default)]
struct Parts {
    failed: Option<String>,
    items: Vec<Variable>,
    /// Whether an answer is awaited.
    reading: bool,
    /// How many are shown.
    shown: usize,
}

/// What a request sent was for, and the stop it belongs to.
#[derive(Clone, Debug)]
struct Pending {
    purpose: Purpose,
    stop: Option<u64>,
}

/// What a request sent was for.
#[derive(Clone, Debug)]
enum Purpose {
    Asked(u64),
    Breakpoints(PathBuf, Vec<u32>),
    Configure,
    Continue(i64),
    /// The variables stopped at a change of, by the adapter's names.
    Data(Vec<String>),
    /// What to know the variable of this name by.
    DataId(String),
    Disconnect,
    Exception,
    Frames(i64),
    Functions(Vec<String>),
    Initialize,
    /// Go on from another line.
    Jump,
    /// Where on a line a thread can go on from.
    JumpTargets,
    Parts(i64),
    Quiet,
    Scopes,
    /// The holder of what is set, and its name.
    SetVariable(i64, String),
    Start,
    Step(i64),
    Threads,
    Watch(String),
}

/// One program being debugged.
#[derive(Debug)]
pub struct Session {
    capabilities: Capabilities,
    /// Whether the adapter has been told the breakpoints: those changed
    /// before then are told with the rest.
    configured: bool,
    /// The last values seen, by path, to tell what changed.
    before: HashMap<VarPath, String>,
    /// Breakpoint and exception requests not yet answered before the
    /// program may start; `None` once it was let start.
    configuring: Option<HashSet<u64>>,
    data: Vec<DataStop>,
    /// When a program told to end is made to.
    deadline: Option<Instant>,
    /// What it is stopped at, where that is an exception.
    exception: Option<Exception>,
    /// What the program returned.
    exit: Option<i64>,
    /// The frame looked at, by id.
    frame: Option<i64>,
    /// What this session's messages carry.
    id: SessionId,
    /// The scopes seen, each opened the first time only.
    known_scopes: HashSet<String>,
    next_token: u64,
    /// The paths open in the tree.
    open: HashSet<VarPath>,
    parts: HashMap<i64, Parts>,
    pending: HashMap<u64, Pending>,
    phase: Phase,
    /// Where each breakpoint went, by its file and the line asked for.
    placed: HashMap<(PathBuf, u32), Placed>,
    /// Where each function's breakpoint went.
    placed_functions: HashMap<String, Placed>,
    port: Option<Port>,
    /// Whether the program goes on once its breakpoints are set.
    resuming: bool,
    /// A line to stop at once, put there to run to it.
    run_to: Option<(PathBuf, u32)>,
    scopes: Vec<Scope>,
    /// Counts the stops, and each time the program goes on.
    stop: u64,
    target: Target,
    /// The thread looked at.
    thread: Option<i64>,
    threads: Vec<ThreadState>,
    watches: Vec<Watch>,
}

// ========================================================================
// Session: starting and hearing
// ========================================================================

impl Session {
    /// A session debugging `target` through `port`, which is greeted.
    pub fn begin(id: SessionId, target: Target, port: Port, watches: &[String]) -> Self {
        let mut session = Self {
            capabilities: Capabilities::default(),
            before: HashMap::new(),
            configured: false,
            configuring: None,
            data: Vec::new(),
            deadline: None,
            exception: None,
            exit: None,
            frame: None,
            id,
            known_scopes: HashSet::new(),
            next_token: 1,
            open: HashSet::new(),
            parts: HashMap::new(),
            pending: HashMap::new(),
            phase: Phase::Starting,
            placed: HashMap::new(),
            placed_functions: HashMap::new(),
            port: Some(port),
            resuming: false,
            run_to: None,
            scopes: Vec::new(),
            stop: 0,
            target,
            thread: None,
            threads: Vec::new(),
            watches: Vec::new(),
        };
        for expression in watches {
            session.watches.push(Watch {
                expression: expression.clone(),
                result: None,
            });
        }
        let hello = json!({
            "adapterID": session.target.adapter,
            "clientID": "winter",
            "clientName": "Winter",
            "columnsStartAt1": true,
            "linesStartAt1": true,
            "locale": "en-US",
            "pathFormat": "path",
            "supportsInvalidatedEvent": true,
            "supportsMemoryReferences": true,
            "supportsRunInTerminalRequest": true,
            "supportsStartDebuggingRequest": true,
            "supportsVariablePaging": true,
            "supportsVariableType": true,
        });
        session.send("initialize", hello, Purpose::Initialize);
        session
    }

    /// What `said` comes to, `breakpoints` being the ones to set where it
    /// is time to.
    pub fn hear(&mut self, said: Said, breakpoints: &Breakpoints) -> Vec<Change> {
        // The program's last words may come after its end.
        let is_output = matches!(&said, Said::Happened { event, .. } if event == "output");
        if self.phase == Phase::Ended && !is_output {
            return Vec::new();
        }
        match said {
            Said::Answered { request, result } => self.answered(request, result),
            Said::Asked {
                command,
                arguments,
                seq,
            } => self.asked(&command, &arguments, seq),
            Said::Closed(why) => match self.phase {
                Phase::Starting => self.fail(why),
                Phase::Stopping => self.end(),
                Phase::Running | Phase::Stopped | Phase::Ended => {
                    let mut changes = vec![Change::Refused(why)];
                    changes.extend(self.end());
                    changes
                }
            },
            Said::Happened { event, body } => self.happened(&event, &body, breakpoints),
        }
    }

    /// Something happened.
    fn happened(&mut self, event: &str, body: &Value, breakpoints: &Breakpoints) -> Vec<Change> {
        match event {
            "initialized" => {
                self.configure(breakpoints);
                Vec::new()
            }
            "capabilities" => {
                if let Some(more) = body.get("capabilities") {
                    self.capabilities.extend(more);
                }
                vec![Change::Refreshed]
            }
            "stopped" => self.stopped(protocol::stop(body), breakpoints),
            "continued" => {
                let thread = body.get("threadId").and_then(Value::as_i64);
                let all = body.get("allThreadsContinued").and_then(Value::as_bool);
                self.resumed(thread.filter(|_| all == Some(false)))
            }
            "thread" => {
                let id = body.get("threadId").and_then(Value::as_i64);
                if body.get("reason").and_then(Value::as_str) == Some("exited") {
                    self.threads.retain(|known| Some(known.thread.id) != id);
                } else if self.phase == Phase::Stopped {
                    self.read_threads();
                }
                vec![Change::Refreshed]
            }
            "output" => protocol::output(body)
                .map(|output| vec![Change::Wrote(output)])
                .unwrap_or_default(),
            "breakpoint" => {
                self.moved_breakpoint(body.get("breakpoint").unwrap_or(&Value::Null));
                vec![Change::Refreshed]
            }
            "invalidated" => {
                self.read_again();
                Vec::new()
            }
            "exited" => {
                self.exit = body.get("exitCode").and_then(Value::as_i64);
                Vec::new()
            }
            "terminated" => {
                if self.target.adapter == GDB {
                    let wait = json!({ "expression": GDB_LINGER, "context": "repl" });
                    self.send("evaluate", wait, Purpose::Quiet);
                }
                self.disconnect(false);
                self.end()
            }
            _ => Vec::new(),
        }
    }

    /// The adapter asks something.
    fn asked(&mut self, command: &str, arguments: &Value, seq: u64) -> Vec<Change> {
        match command {
            "runInTerminal" => {
                let request = protocol::terminal_request(arguments);
                vec![Change::RunInTerminal(seq, request)]
            }
            "startDebugging" => {
                self.answer(seq, command, Ok(json!({})));
                let options = arguments.get("configuration").cloned().unwrap_or_default();
                let attach = arguments.get("request").and_then(Value::as_str) == Some("attach");
                let name = options.get("name").and_then(Value::as_str);
                vec![Change::StartedAnother(Box::new(Target {
                    adapter: self.target.adapter.clone(),
                    begin: match attach {
                        true => Begin::Attach,
                        false => Begin::Launch,
                    },
                    begin_last: false,
                    name: name.unwrap_or(&self.target.name).to_string(),
                    options,
                    paths: self.target.paths.clone(),
                }))]
            }
            _ => {
                let why = format!("Winter does not do {command}");
                self.answer(seq, command, Err(why));
                Vec::new()
            }
        }
    }

    /// The program a `runInTerminal` asked for runs as `pid`, or did not
    /// start, and why.
    pub fn terminal_started(&mut self, seq: u64, pid: Result<Option<u32>, String>) {
        let answer = pid.map(|pid| match pid {
            Some(pid) => json!({ "processId": pid }),
            None => json!({}),
        });
        self.answer(seq, "runInTerminal", answer);
    }

    /// The request `request` has its answer.
    fn answered(&mut self, request: u64, result: Result<Value, String>) -> Vec<Change> {
        let Some(Pending { purpose, stop }) = self.pending.remove(&request) else {
            return Vec::new();
        };
        let mut changes = Vec::new();
        // Asked in a stop now over: its ids and values mean nothing here.
        let stale = stop.is_some_and(|stop| stop != self.stop);
        match (purpose, result) {
            (Purpose::Asked(token), result) => {
                changes.push(Change::Answered { token, result });
            }
            (Purpose::Initialize, Ok(body)) => {
                self.capabilities = Capabilities::read(&body);
                if !self.target.begin_last {
                    self.send_start();
                }
            }
            (Purpose::Initialize | Purpose::Start, Err(why)) => {
                changes.extend(self.fail(why));
            }
            (Purpose::Start, Ok(_)) => {
                if self.phase == Phase::Starting {
                    self.phase = Phase::Running;
                }
                changes.push(Change::Refreshed);
            }
            (Purpose::Breakpoints(path, lines), result) => {
                self.take_placed(&path, &lines, result);
                changes.push(Change::Refreshed);
            }
            (Purpose::Functions(names), result) => {
                let placed = placed_or_why(result, names.len());
                self.placed_functions = names.into_iter().zip(placed).collect();
                changes.push(Change::Refreshed);
            }
            (Purpose::Continue(thread), Ok(body)) if !stale => {
                let one = body.get("allThreadsContinued").and_then(Value::as_bool) == Some(false);
                changes.extend(self.resumed(one.then_some(thread)));
            }
            (Purpose::Step(thread), Ok(_)) if !stale => {
                changes.extend(self.resumed(Some(thread)));
            }
            (
                Purpose::Continue(_)
                | Purpose::DataId(_)
                | Purpose::Jump
                | Purpose::JumpTargets
                | Purpose::SetVariable(..)
                | Purpose::Step(_),
                Err(why),
            ) => {
                changes.push(Change::Refused(why));
            }
            (Purpose::DataId(name), Ok(body)) if !stale => match protocol::data_id(&body) {
                Ok(id) => self.stop_at_data(id, name),
                Err(why) => changes.push(Change::Refused(format!("{name}: {why}"))),
            },
            (Purpose::Data(ids), result) => {
                let failed = result.as_ref().err().cloned();
                let placed = placed_or_why(result, ids.len());
                for (id, placed) in ids.iter().zip(placed) {
                    let known = self.data.iter_mut().find(|data| data.id == *id);
                    if let Some(data) = known {
                        data.placed = placed;
                    }
                }
                changes.extend(failed.map(Change::Refused));
                changes.push(Change::Refreshed);
            }
            (Purpose::Exception, Ok(body)) if !stale => {
                let exception = protocol::exception(&body);
                self.exception = Some(exception.clone());
                changes.push(Change::Excepted(exception));
            }
            (Purpose::JumpTargets, Ok(body)) if !stale => {
                match protocol::destinations(&body).first() {
                    Some(target) => self.jump(target.id),
                    None => {
                        let why = "the program cannot go on from this line".to_string();
                        changes.push(Change::Refused(why));
                    }
                }
            }
            (Purpose::Jump, Ok(_)) if !stale => {
                // An adapter that says no more of it is asked where that is.
                self.stop += 1;
                self.forget_frame();
                if let Some(thread) = self.thread {
                    self.thread_mut(thread).frames.clear();
                    self.read_frames(thread, 0);
                }
            }
            (Purpose::SetVariable(holder, name), Ok(body)) if !stale => {
                self.take_set(holder, &name, &body);
                changes.push(Change::Refreshed);
            }
            (Purpose::Threads, Ok(body)) if !stale => {
                self.take_threads(protocol::threads(&body));
                changes.push(Change::Refreshed);
            }
            (Purpose::Frames(thread), Ok(body)) if !stale => {
                changes.extend(self.take_frames(thread, &body));
            }
            (Purpose::Scopes, Ok(body)) if !stale => {
                self.take_scopes(protocol::scopes(&body));
                changes.push(Change::Refreshed);
            }
            (Purpose::Parts(reference), result) if !stale => {
                self.take_parts(reference, result.map(|body| protocol::variables(&body)));
                changes.push(Change::Refreshed);
            }
            (Purpose::Watch(expression), result) if !stale => {
                self.take_watch(&expression, result);
                changes.push(Change::Refreshed);
            }
            (Purpose::Configure, Err(why)) => changes.push(Change::Refused(why)),
            _ => {}
        }
        if let Some(waiting) = &mut self.configuring {
            waiting.remove(&request);
            if waiting.is_empty() {
                self.configuring = None;
                self.send_configured();
            }
        }
        if std::mem::take(&mut self.resuming) {
            self.resume();
        }
        changes
    }

    /// Set every breakpoint, then let the program start.
    fn configure(&mut self, breakpoints: &Breakpoints) {
        self.configured = true;
        let mut sent = HashSet::new();
        let paths: Vec<PathBuf> = breakpoints
            .files()
            .map(|(path, _)| path.to_path_buf())
            .collect();
        for path in paths {
            sent.extend(self.send_lines(&path, breakpoints));
        }
        sent.extend(self.send_functions(breakpoints));
        sent.extend(self.send_exceptions(breakpoints));
        if sent.is_empty() {
            self.send_configured();
        } else {
            self.configuring = Some(sent);
        }
    }

    /// Say what to run.
    fn send_start(&mut self) {
        let command = match self.target.begin {
            Begin::Attach => "attach",
            Begin::Launch => "launch",
        };
        self.send(command, self.target.options.clone(), Purpose::Start);
    }

    /// Say every breakpoint is set, which lets the program start.
    fn send_configured(&mut self) {
        let mut purpose = Purpose::Configure;
        if self.target.begin_last {
            self.send_start();
            // Told to run it already, GDB may complain that it does.
            purpose = Purpose::Quiet;
        }
        if self.capabilities.has("supportsConfigurationDoneRequest") {
            self.send("configurationDone", json!({}), purpose);
        }
    }

    /// The program could not be debugged.
    fn fail(&mut self, why: String) -> Vec<Change> {
        self.disconnect(true);
        self.phase = Phase::Ended;
        self.port = None;
        self.forget_stop();
        self.threads.clear();
        vec![Change::Failed(why)]
    }

    /// The program is over.
    fn end(&mut self) -> Vec<Change> {
        self.phase = Phase::Ended;
        self.port = None;
        self.forget_stop();
        self.threads.clear();
        vec![Change::Ended(self.exit)]
    }

    /// Send `command`, remembering what its answer is for. An answer that
    /// says nothing past this stop is marked with it.
    fn send(&mut self, command: &str, arguments: Value, purpose: Purpose) -> Option<u64> {
        let request = self.port.as_ref()?.request(command, arguments)?;
        let stop = match purpose {
            Purpose::Asked(_)
            | Purpose::Breakpoints(..)
            | Purpose::Configure
            | Purpose::Data(_)
            | Purpose::Disconnect
            | Purpose::Functions(_)
            | Purpose::Initialize
            | Purpose::Quiet
            | Purpose::Start => None,
            Purpose::Continue(_)
            | Purpose::DataId(_)
            | Purpose::Exception
            | Purpose::Frames(_)
            | Purpose::Jump
            | Purpose::JumpTargets
            | Purpose::Parts(_)
            | Purpose::Scopes
            | Purpose::SetVariable(..)
            | Purpose::Step(_)
            | Purpose::Threads
            | Purpose::Watch(_) => Some(self.stop),
        };
        self.pending.insert(request, Pending { purpose, stop });
        Some(request)
    }

    /// Answer what the adapter asked.
    fn answer(&self, seq: u64, command: &str, result: Result<Value, String>) {
        if let Some(port) = &self.port {
            port.answer(seq, command, result);
        }
    }
}

// ========================================================================
// Session: what the window reads
// ========================================================================

impl Session {
    /// What this session's messages carry.
    pub fn id(&self) -> SessionId {
        self.id
    }

    /// What it debugs.
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// Where the program is.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Whether the adapter says it does `name`.
    pub fn can(&self, name: &str) -> bool {
        self.capabilities.has(name)
    }

    /// The kinds of exception it can stop at.
    ///
    /// Those of Ada are left out: gdb offers them whatever it debugs.
    pub fn exception_filters(&self) -> Vec<ExceptionFilter> {
        let mut filters = self.capabilities.exception_filters();
        filters.retain(|filter| !filter.label.starts_with(ADA));
        filters
    }

    /// The threads, and where each is.
    pub fn threads(&self) -> &[ThreadState] {
        &self.threads
    }

    /// The thread looked at.
    pub fn thread(&self) -> Option<&ThreadState> {
        let id = self.thread?;
        self.threads.iter().find(|known| known.thread.id == id)
    }

    /// The frame looked at.
    pub fn frame(&self) -> Option<&Frame> {
        let id = self.frame?;
        self.thread()?.frames.iter().find(|frame| frame.id == id)
    }

    /// Where the breakpoint asked for at `line` of `path` went.
    pub fn placed(&self, path: &Path, line: u32) -> Option<&Placed> {
        self.placed.get(&(path.to_path_buf(), line))
    }

    /// Where the breakpoint on the function `name` went.
    pub fn placed_function(&self, name: &str) -> Option<&Placed> {
        self.placed_functions.get(name)
    }

    /// The variables the program stops at a change of.
    pub fn data_stops(&self) -> &[DataStop] {
        &self.data
    }

    /// The exception the program is stopped at, once it is known.
    pub fn exception(&self) -> Option<&Exception> {
        self.exception.as_ref()
    }

    /// The variables directly in the frame's scopes, read so far, with
    /// what each holds: what the editor writes beside the code.
    pub fn locals(&self) -> Vec<(&str, &str)> {
        self.scopes
            .iter()
            .filter(|scope| scope.local)
            .filter_map(|scope| self.parts.get(&scope.reference))
            .flat_map(|parts| &parts.items)
            .map(|variable| (variable.name.as_str(), variable.value.as_str()))
            .collect()
    }

    /// The variables of the frame looked at, as the tree shows them.
    pub fn variable_rows(&self) -> Vec<VarRow> {
        let mut rows = Vec::new();
        for scope in &self.scopes {
            let path = vec![scope.name.clone()];
            let open = self.open.contains(&path);
            rows.push(VarRow {
                changed: false,
                depth: 0,
                open: Some(open),
                path: path.clone(),
                what: RowKind::Scope(scope.name.clone()),
            });
            if open {
                self.push_parts(scope.reference, &path, &mut rows);
            }
        }
        rows
    }

    /// The watched expressions, as the tree shows them.
    pub fn watch_rows(&self) -> Vec<VarRow> {
        let mut rows = Vec::new();
        for watch in &self.watches {
            let path = watch_path(&watch.expression);
            let (variable, failed) = match &watch.result {
                Some(Ok(variable)) => (variable.clone(), None),
                Some(Err(why)) => (Variable::default(), Some(why.clone())),
                None => (Variable::default(), None),
            };
            let named = Variable {
                name: watch.expression.clone(),
                value: failed.unwrap_or_else(|| variable.value.clone()),
                ..variable
            };
            self.push_variable(&named, 0, &path, &mut rows);
        }
        rows
    }

    /// Add the parts under `reference` to `rows`, below `path`.
    fn push_parts(&self, reference: i64, path: &VarPath, rows: &mut Vec<VarRow>) {
        let more = |what| VarRow {
            changed: false,
            depth: path.len(),
            open: None,
            path: path.clone(),
            what,
        };
        let Some(parts) = self.parts.get(&reference) else {
            rows.push(more(RowKind::Reading));
            return;
        };
        for variable in parts.items.iter().take(parts.shown) {
            let mut below = path.clone();
            below.push(variable.name.clone());
            self.push_variable(variable, reference, &below, rows);
        }
        if let Some(why) = &parts.failed {
            rows.push(more(RowKind::Failed(why.clone())));
        } else if parts.reading {
            rows.push(more(RowKind::Reading));
        } else {
            let total = self.total_of(reference);
            if parts.items.len() > parts.shown || total.is_some_and(|total| total > parts.shown) {
                let total = total.unwrap_or(parts.items.len());
                rows.push(more(RowKind::More(parts.shown, Some(total))));
            }
        }
    }

    /// Add `variable`, a part of `holder`, to `rows`, with its parts where
    /// they are open.
    fn push_variable(
        &self,
        variable: &Variable,
        holder: i64,
        path: &VarPath,
        rows: &mut Vec<VarRow>,
    ) {
        let open = (variable.reference != 0).then(|| self.open.contains(path));
        rows.push(VarRow {
            changed: self
                .before
                .get(path)
                .is_some_and(|before| *before != variable.value),
            depth: path.len() - 1,
            open,
            path: path.clone(),
            what: RowKind::Variable(variable.clone(), holder),
        });
        // A cycle an adapter gives one reference to is no deeper than the
        // paths the user opened, as each is opened by hand.
        if open == Some(true) {
            self.push_parts(variable.reference, path, rows);
        }
    }

    /// How many numbered parts are under `reference`, where the adapter
    /// said so.
    fn total_of(&self, reference: i64) -> Option<usize> {
        let watched = self.watches.iter().filter_map(|watch| match &watch.result {
            Some(Ok(variable)) => Some(variable),
            _ => None,
        });
        self.parts
            .values()
            .flat_map(|parts| &parts.items)
            .chain(watched)
            .find(|variable| variable.reference == reference)
            .map(|variable| variable.indexed)
            .filter(|count| *count > 0)
    }
}

// ========================================================================
// Session: stopped
// ========================================================================

impl Session {
    /// A thread stopped.
    fn stopped(&mut self, stop: protocol::Stop, breakpoints: &Breakpoints) -> Vec<Change> {
        if self.phase == Phase::Stopping {
            return Vec::new();
        }
        let looking = self.phase == Phase::Stopped
            && !stop.all_threads
            && self.thread().is_some_and(|known| known.stopped.is_some());
        self.phase = Phase::Stopped;
        if let Some((path, _)) = self.run_to.take() {
            self.send_lines(&path, breakpoints);
        }
        for known in &mut self.threads {
            if stop.all_threads && known.stopped.is_none() {
                known.stopped = Some(protocol::Stop::default());
            }
        }
        let thread = stop.thread.or(self.thread);
        if let Some(id) = thread {
            self.thread_mut(id).stopped = Some(stop.clone());
        }
        // Another thread stopping does not take the user from the one they
        // are looking at.
        if !looking {
            self.stop += 1;
            self.forget_frame();
            self.thread = thread;
            for known in &mut self.threads {
                known.frames.clear();
                known.more = false;
            }
            if let Some(id) = thread {
                self.read_frames(id, 0);
                if stop.reason == EXCEPTION && self.can("supportsExceptionInfoRequest") {
                    let arguments = json!({ "threadId": id });
                    self.send("exceptionInfo", arguments, Purpose::Exception);
                }
            }
        }
        self.read_threads();
        vec![Change::Stopped(stop), Change::Refreshed]
    }

    /// The program goes on: `thread` alone, or all of it.
    fn resumed(&mut self, thread: Option<i64>) -> Vec<Change> {
        if self.phase != Phase::Stopped {
            if self.phase == Phase::Starting {
                self.phase = Phase::Running;
            }
            return Vec::new();
        }
        for known in &mut self.threads {
            if thread.is_none_or(|id| id == known.thread.id) {
                known.stopped = None;
                known.frames.clear();
                known.more = false;
            }
        }
        if thread.is_some() && thread != self.thread {
            return vec![Change::Refreshed];
        }
        self.forget_stop();
        // Of a program whose threads stop one by one, others may still be.
        let other = self.threads.iter().find(|known| known.stopped.is_some());
        match other.map(|known| known.thread.id) {
            Some(id) if thread.is_some() && !self.steps_all() => {
                self.thread = Some(id);
                self.read_frames(id, 0);
                vec![Change::Refreshed]
            }
            _ => {
                self.phase = Phase::Running;
                vec![Change::Resumed]
            }
        }
    }

    /// Whether a step moves every thread: all do under an adapter that
    /// cannot run one alone.
    fn steps_all(&self) -> bool {
        self.threads
            .iter()
            .filter_map(|known| known.stopped.as_ref())
            .all(|stop| stop.all_threads || stop.reason.is_empty())
    }

    /// Drop what a stop gave ids to.
    fn forget_stop(&mut self) {
        self.resuming = false;
        self.stop += 1;
        self.forget_frame();
    }

    /// Drop what the frame looked at gave ids to, keeping what each path
    /// held to tell what changes.
    fn forget_frame(&mut self) {
        for row in self.variable_rows().into_iter().chain(self.watch_rows()) {
            if let RowKind::Variable(variable, _) = row.what {
                self.before.insert(row.path, variable.value);
            }
        }
        self.exception = None;
        self.frame = None;
        self.scopes.clear();
        self.parts.clear();
        for watch in &mut self.watches {
            watch.result = None;
        }
    }

    /// The thread `id`, made known where it was not.
    fn thread_mut(&mut self, id: i64) -> &mut ThreadState {
        let at = self.threads.iter().position(|known| known.thread.id == id);
        let at = at.unwrap_or_else(|| {
            self.threads.push(ThreadState {
                thread: Thread {
                    id,
                    name: String::new(),
                },
                ..ThreadState::default()
            });
            self.threads.len() - 1
        });
        &mut self.threads[at]
    }

    /// Ask which threads there are, unless that is asked already.
    fn read_threads(&mut self) {
        let asked = self.pending.values().any(|pending| {
            matches!(pending.purpose, Purpose::Threads) && pending.stop == Some(self.stop)
        });
        if !asked {
            self.send("threads", json!({}), Purpose::Threads);
        }
    }

    /// Take the threads there are, keeping what is known of each.
    fn take_threads(&mut self, threads: Vec<Thread>) {
        let all_stopped = self
            .threads
            .iter()
            .filter_map(|known| known.stopped.as_ref())
            .any(|stop| stop.all_threads);
        let mut known: HashMap<i64, ThreadState> = self
            .threads
            .drain(..)
            .map(|known| (known.thread.id, known))
            .collect();
        self.threads = threads
            .into_iter()
            .map(|thread| {
                let mut state = known.remove(&thread.id).unwrap_or_else(|| ThreadState {
                    stopped: all_stopped.then(protocol::Stop::default),
                    ..ThreadState::default()
                });
                state.thread = thread;
                state
            })
            .collect();
    }

    /// Ask for the calls of `thread` past the first `from`.
    fn read_frames(&mut self, thread: i64, from: usize) {
        let arguments = json!({
            "threadId": thread, "startFrame": from, "levels": FRAMES_PAGE,
        });
        self.send("stackTrace", arguments, Purpose::Frames(thread));
    }

    /// Take some calls of `thread`, and look at one where none is looked at.
    fn take_frames(&mut self, thread: i64, body: &Value) -> Vec<Change> {
        let (mut frames, total) = protocol::frames(body);
        for frame in &mut frames {
            if let Some(path) = &mut frame.source.path {
                *path = self.here(path);
            }
        }
        let read = frames.len();
        let state = self.thread_mut(thread);
        // An adapter that does not page gives the same calls again.
        frames.retain(|frame| state.frames.iter().all(|known| known.id != frame.id));
        let fresh = !frames.is_empty();
        state.frames.extend(frames);
        state.more = fresh
            && match total {
                Some(total) => state.frames.len() < total,
                None => read >= FRAMES_PAGE,
            };
        if self.thread != Some(thread) || self.frame.is_some() {
            return vec![Change::Refreshed];
        }
        // The innermost call with code to show: one deep in a library with
        // no source would show nothing.
        let frames = &self.thread_mut(thread).frames;
        let has_code = |frame: &&Frame| {
            let path = frame.source.path.as_ref();
            !frame.subtle && frame.line > 0 && path.is_some_and(|path| path.is_file())
        };
        let shown = frames.iter().find(has_code).or(frames.first()).cloned();
        match shown {
            Some(frame) => self.look_at(frame),
            None => vec![Change::Refreshed],
        }
    }

    /// Look at `frame`, reading what it holds.
    fn look_at(&mut self, frame: Frame) -> Vec<Change> {
        self.frame = Some(frame.id);
        self.read_scopes();
        self.read_watches();
        vec![Change::Showing(frame), Change::Refreshed]
    }

    /// Ask for the scopes of the frame looked at.
    fn read_scopes(&mut self) {
        if let Some(frame) = self.frame {
            self.send("scopes", json!({ "frameId": frame }), Purpose::Scopes);
        }
    }

    /// Take the scopes, reading those that are cheap or open.
    fn take_scopes(&mut self, scopes: Vec<Scope>) {
        // A frame's own variables are shown until the user hides them.
        for scope in scopes.iter().filter(|scope| scope.local) {
            let path = vec![scope.name.clone()];
            if self.known_scopes.insert(scope.name.clone()) {
                self.open.insert(path);
            }
        }
        self.parts.clear();
        self.scopes = scopes;
        for scope in self.scopes.clone() {
            let open = self.open.contains(&vec![scope.name.clone()]);
            if open || scope.local {
                self.read_parts(scope.reference, 0);
            }
        }
        self.read_open_watches();
    }

    /// Ask for the parts under `reference`, from the numbered one `from`.
    fn read_parts(&mut self, reference: i64, from: usize) {
        if reference == 0 {
            return;
        }
        let parts = self.parts.entry(reference).or_default();
        if parts.reading {
            return;
        }
        parts.reading = true;
        parts.shown = parts.shown.max(PARTS_PAGE);
        let mut arguments = json!({ "variablesReference": reference });
        // Only a long list is read a page at a time: asked of anything
        // else, some adapters leave out the parts that have names.
        if self
            .total_of(reference)
            .is_some_and(|total| total > PARTS_PAGE)
        {
            arguments["filter"] = "indexed".into();
            arguments["start"] = from.into();
            arguments["count"] = PARTS_PAGE.into();
        }
        self.send("variables", arguments, Purpose::Parts(reference));
    }

    /// Take the parts under `reference`, reading on into those open.
    fn take_parts(&mut self, reference: i64, read: Result<Vec<Variable>, String>) {
        let parts = self.parts.entry(reference).or_default();
        parts.reading = false;
        match read {
            Ok(items) => {
                parts.failed = None;
                let known: HashSet<String> =
                    parts.items.iter().map(|item| item.name.clone()).collect();
                let fresh = match known.is_empty() {
                    true => items,
                    false => items
                        .into_iter()
                        .filter(|item| !known.contains(&item.name))
                        .collect(),
                };
                parts.items.extend(fresh);
            }
            Err(why) => parts.failed = Some(why),
        }
        self.read_open_parts();
    }

    /// Ask for the parts of every open row not yet read.
    fn read_open_parts(&mut self) {
        let unread: Vec<i64> = self
            .variable_rows()
            .into_iter()
            .chain(self.watch_rows())
            .filter(|row| row.open == Some(true))
            .filter_map(|row| match row.what {
                RowKind::Variable(variable, _) => Some(variable.reference),
                _ => None,
            })
            .filter(|reference| !self.parts.contains_key(reference))
            .collect();
        for reference in unread {
            self.read_parts(reference, 0);
        }
    }

    /// Where `path`, as the program's side names it, is on this one.
    fn here(&self, path: &Path) -> PathBuf {
        for (here, there) in &self.target.paths {
            if let Ok(rest) = path.strip_prefix(there) {
                return here.join(rest);
            }
        }
        path.to_path_buf()
    }

    /// What the program's side calls `path`.
    fn there(&self, path: &Path) -> PathBuf {
        for (here, there) in &self.target.paths {
            if let Ok(rest) = path.strip_prefix(here) {
                return there.join(rest);
            }
        }
        path.to_path_buf()
    }
}

// ========================================================================
// Session: breakpoints
// ========================================================================

impl Session {
    /// Set the breakpoints of `path` anew, as they are now.
    pub fn set_lines(&mut self, path: &Path, breakpoints: &Breakpoints) {
        if self.is_configured() {
            self.send_lines(path, breakpoints);
        }
    }

    /// Set the breakpoints on functions anew, as they are now.
    pub fn set_functions(&mut self, breakpoints: &Breakpoints) {
        if self.is_configured() {
            self.send_functions(breakpoints);
        }
    }

    /// Stop at the exceptions chosen now.
    pub fn set_exceptions(&mut self, breakpoints: &Breakpoints) {
        if self.is_configured() {
            self.send_exceptions(breakpoints);
        }
    }

    /// Whether the adapter takes breakpoints: before it says so they wait
    /// to be set all together.
    fn is_configured(&self) -> bool {
        self.configured && !matches!(self.phase, Phase::Ended | Phase::Stopping)
    }

    /// Send the breakpoints of `path`, and the line run to, if in it.
    fn send_lines(&mut self, path: &Path, breakpoints: &Breakpoints) -> Option<u64> {
        // A file of another language is none of this program's: told of
        // it, GDB says of each of its lines that it knows no such file.
        if !self.may_run(path) {
            self.placed.retain(|(kept, _), _| kept != path);
            let lines = breakpoints.of(path).iter().filter(|one| !one.disabled);
            for one in lines {
                self.placed
                    .insert((path.to_path_buf(), one.line), Placed::default());
            }
            return None;
        }
        let adapter = adapters::named(&self.target.adapter);
        let mut lines = Vec::new();
        let mut asked = Vec::new();
        for one in breakpoints.of(path).iter().filter(|one| !one.disabled) {
            let parts = [
                (
                    "condition",
                    &one.condition,
                    "supportsConditionalBreakpoints",
                ),
                (HITS, &one.hits, "supportsHitConditionalBreakpoints"),
                ("logMessage", &one.log, "supportsLogPoints"),
            ];
            let mut line = json!({ "line": one.line });
            let mut lacking = None;
            // The line run to stops whatever its breakpoint waits for.
            let is_run_to = self.run_to == Some((path.to_path_buf(), one.line));
            for (name, value, capability) in parts {
                let Some(value) = value.as_ref().filter(|_| !is_run_to) else {
                    continue;
                };
                let taken = match (self.capabilities.has(capability), adapter) {
                    (false, _) => Err(format!("{} has no {name}", self.target.adapter)),
                    (true, Some(adapter)) if name == HITS => adapter.hit_condition(value),
                    (true, _) => Ok(value.clone()),
                };
                match taken {
                    Ok(value) => line[name] = value.into(),
                    Err(why) => lacking = Some(why),
                }
            }
            // Stopping every time where it was to stop now and then would
            // be worse than not at all, and saying so.
            if let Some(why) = lacking {
                let placed = Placed {
                    message: Some(why),
                    ..Placed::default()
                };
                self.placed.insert((path.to_path_buf(), one.line), placed);
                continue;
            }
            lines.push(line);
            asked.push(one.line);
        }
        if let Some((to, line)) = &self.run_to
            && to == path
            && !asked.contains(line)
        {
            lines.push(json!({ "line": line }));
            asked.push(*line);
        }
        self.placed.retain(|(kept, line), placed| {
            kept != path
                || asked.contains(line)
                || breakpoints.at(path, *line).is_some_and(|one| {
                    // Refused above, and not for being off.
                    !one.disabled && placed.id.is_none() && !placed.verified
                })
        });
        let there = self.there(path);
        let name = there.file_name().unwrap_or_default().to_string_lossy();
        let arguments = json!({
            "source": { "name": name, "path": there },
            "breakpoints": lines,
            "sourceModified": false,
        });
        let purpose = Purpose::Breakpoints(path.to_path_buf(), asked);
        self.send("setBreakpoints", arguments, purpose)
    }

    /// Whether the program may be made of the file `path`: not where its
    /// adapter debugs other languages than the one it is in.
    fn may_run(&self, path: &Path) -> bool {
        let adapter = adapters::named(&self.target.adapter);
        match (adapter, Language::of(path)) {
            (Some(adapter), Some(language)) => adapter.debugs(language),
            _ => true,
        }
    }

    /// Send the breakpoints on functions, where the adapter takes any.
    fn send_functions(&mut self, breakpoints: &Breakpoints) -> Option<u64> {
        if !self.capabilities.has("supportsFunctionBreakpoints") {
            return None;
        }
        let names: Vec<String> = breakpoints
            .functions()
            .iter()
            .filter(|one| !one.disabled)
            .map(|one| one.name.clone())
            .collect();
        if names.is_empty() && self.placed_functions.is_empty() {
            return None;
        }
        let asked: Vec<Value> = names.iter().map(|name| json!({ "name": name })).collect();
        self.send(
            "setFunctionBreakpoints",
            json!({ "breakpoints": asked }),
            Purpose::Functions(names),
        )
    }

    /// Send the exceptions to stop at, where the adapter names any.
    fn send_exceptions(&mut self, breakpoints: &Breakpoints) -> Option<u64> {
        let filters = self.capabilities.exception_filters();
        if filters.is_empty() {
            return None;
        }
        let chosen = breakpoints.exceptions(&self.target.adapter);
        let on: Vec<String> = filters
            .into_iter()
            .filter(|filter| match chosen {
                Some(chosen) => chosen.contains(&filter.id),
                None => filter.default,
            })
            .map(|filter| filter.id)
            .collect();
        self.send(
            "setExceptionBreakpoints",
            json!({ "filters": on }),
            Purpose::Quiet,
        )
    }

    /// Take where the breakpoints asked for at `lines` of `path` went. One
    /// the answer leaves out is where it was: Node's adapter, asked again
    /// for what it has set, answers nothing.
    fn take_placed(&mut self, path: &Path, lines: &[u32], result: Result<Value, String>) {
        let placed = placed_or_why(result, lines.len());
        for (line, placed) in lines.iter().zip(placed) {
            self.placed.insert((path.to_path_buf(), *line), placed);
        }
    }

    /// The adapter says where a breakpoint is now.
    fn moved_breakpoint(&mut self, value: &Value) {
        let now = protocol::placed(value);
        if now.id.is_none() {
            return;
        }
        let known = self
            .placed
            .values_mut()
            .chain(self.placed_functions.values_mut())
            .chain(self.data.iter_mut().map(|data| &mut data.placed))
            .find(|placed| placed.id == now.id);
        if let Some(placed) = known {
            // One it says less of now keeps the line it had.
            let line = now.line.or(placed.line);
            *placed = Placed { line, ..now };
        }
    }
}

// ========================================================================
// Session: what the user does
// ========================================================================

impl Session {
    /// Let the program go on, once the breakpoints being set are: Node's
    /// adapter lets it run past one it is still setting. Asked twice, it
    /// does not wait.
    pub fn resume(&mut self) {
        let setting = self.pending.values().any(|pending| {
            matches!(
                pending.purpose,
                Purpose::Breakpoints(..) | Purpose::Data(_) | Purpose::Functions(_)
            )
        });
        if setting && !self.resuming {
            self.resuming = true;
            return;
        }
        self.resuming = false;
        if let Some(thread) = self.stopped_thread() {
            let arguments = json!({ "threadId": thread });
            self.send("continue", arguments, Purpose::Continue(thread));
        }
    }

    /// Stop the program where it is.
    pub fn pause(&mut self) {
        // Any thread will do, and one is always there.
        let thread = self
            .thread
            .or_else(|| self.threads.first().map(|known| known.thread.id))
            .unwrap_or(1);
        if self.phase == Phase::Running {
            let arguments = json!({ "threadId": thread });
            self.send("pause", arguments, Purpose::Configure);
        }
    }

    /// Step the thread looked at.
    pub fn step(&mut self, step: Step) {
        let command = match step {
            Step::Back => "stepBack",
            Step::Into => "stepIn",
            Step::Out => "stepOut",
            Step::Over => "next",
        };
        if let Some(thread) = self.stopped_thread() {
            let arguments = json!({ "threadId": thread });
            self.send(command, arguments, Purpose::Step(thread));
        }
    }

    /// Step into the call `target` of those the line makes.
    pub fn step_into(&mut self, target: i64) {
        if let Some(thread) = self.stopped_thread() {
            let arguments = json!({ "threadId": thread, "targetId": target });
            self.send("stepIn", arguments, Purpose::Step(thread));
        }
    }

    /// Have the thread looked at go on from `line` of `path`, what is
    /// between left out or run again.
    ///
    /// Only within the file it is stopped in, seen from the innermost call:
    /// sent into another function's code, a native program is as good as
    /// crashed. Refused otherwise, and why.
    pub fn jump_to(&mut self, path: &Path, line: u32) -> Result<(), String> {
        let Some(thread) = self.thread().filter(|_| self.stopped_thread().is_some()) else {
            return Err("the program is not stopped".to_string());
        };
        let top = thread.frames.first();
        let is_inner = top.is_some_and(|top| {
            Some(top.id) == self.frame && top.source.path.as_deref() == Some(path)
        });
        if !is_inner {
            return Err("it can go on only from a line of the function it is stopped in".into());
        }
        let there = self.there(path);
        let name = there.file_name().unwrap_or_default().to_string_lossy();
        let arguments = json!({
            "source": { "name": name, "path": there }, "line": line,
        });
        self.send("gotoTargets", arguments, Purpose::JumpTargets);
        Ok(())
    }

    fn jump(&mut self, target: i64) {
        if let Some(thread) = self.stopped_thread() {
            let arguments = json!({ "threadId": thread, "targetId": target });
            self.send("goto", arguments, Purpose::Jump);
        }
    }

    /// Stop whenever `variable`, a part of `holder`, changes.
    pub fn stop_at_change(&mut self, holder: i64, variable: &Variable) {
        let mut arguments = json!({ "name": variable.name });
        if holder != 0 {
            arguments["variablesReference"] = holder.into();
        }
        if let Some(frame) = self.frame {
            arguments["frameId"] = frame.into();
        }
        let purpose = Purpose::DataId(variable.name.clone());
        self.send("dataBreakpointInfo", arguments, purpose);
    }

    /// Stop no more at a change of the variable `name`.
    pub fn forget_change(&mut self, name: &str) {
        self.data.retain(|data| data.name != name);
        self.send_data();
    }

    /// Stop at a change of the variable `name`, which the adapter calls
    /// `id`.
    fn stop_at_data(&mut self, id: String, name: String) {
        self.data.retain(|data| data.id != id);
        self.data.push(DataStop {
            id,
            name,
            placed: Placed::default(),
        });
        self.send_data();
    }

    fn send_data(&mut self) {
        let ids: Vec<String> = self.data.iter().map(|data| data.id.clone()).collect();
        let asked: Vec<Value> = ids
            .iter()
            .map(|id| json!({ "dataId": id, "accessType": "write" }))
            .collect();
        self.send(
            "setDataBreakpoints",
            json!({ "breakpoints": asked }),
            Purpose::Data(ids),
        );
    }

    /// Read again what the frame looked at holds, something having changed
    /// it.
    pub fn read_again(&mut self) {
        if self.phase != Phase::Stopped {
            return;
        }
        self.read_scopes();
        let watched: Vec<String> = self
            .watches
            .iter()
            .map(|watch| watch.expression.clone())
            .collect();
        for expression in watched {
            self.read_watch(expression);
        }
    }

    /// Look at the call that made the one looked at, or with `inner` the
    /// one it made. Nothing at either end.
    pub fn select_beside(&mut self, inner: bool) -> Vec<Change> {
        let frames = self.thread().map_or(&[][..], |thread| &thread.frames);
        let at = frames.iter().position(|frame| Some(frame.id) == self.frame);
        let beside = at.and_then(|at| match inner {
            true => at.checked_sub(1),
            false => Some(at + 1),
        });
        match beside.and_then(|at| frames.get(at)).map(|frame| frame.id) {
            Some(id) => self.select_frame(id),
            None => Vec::new(),
        }
    }

    /// Run back to the breakpoint before, where the adapter keeps what
    /// went before.
    pub fn reverse(&mut self) {
        if let Some(thread) = self.stopped_thread() {
            let arguments = json!({ "threadId": thread });
            self.send("reverseContinue", arguments, Purpose::Continue(thread));
        }
    }

    /// Run on until `line` of `path`, or a breakpoint before it.
    pub fn run_to(&mut self, path: &Path, line: u32, breakpoints: &Breakpoints) {
        if self.stopped_thread().is_some() {
            self.run_to = Some((path.to_path_buf(), line));
            self.send_lines(path, breakpoints);
            self.resume();
        }
    }

    /// Run the call looked at again from its start.
    pub fn restart_frame(&mut self) {
        if let (Some(frame), Some(thread)) = (self.frame, self.stopped_thread()) {
            let arguments = json!({ "frameId": frame });
            self.send("restartFrame", arguments, Purpose::Step(thread));
        }
    }

    /// Look at the thread `id`.
    pub fn select_thread(&mut self, id: i64) {
        let stopped = self
            .threads
            .iter()
            .any(|known| known.thread.id == id && known.stopped.is_some());
        if !stopped || self.thread == Some(id) {
            return;
        }
        self.forget_frame();
        self.stop += 1;
        self.thread = Some(id);
        self.thread_mut(id).frames.clear();
        self.read_frames(id, 0);
    }

    /// Look at the frame `id` of the thread looked at.
    pub fn select_frame(&mut self, id: i64) -> Vec<Change> {
        let found = self
            .thread()
            .and_then(|known| known.frames.iter().find(|frame| frame.id == id).cloned());
        let Some(frame) = found else {
            return Vec::new();
        };
        self.forget_frame();
        // Another call's variables of the same name are no change.
        self.before.clear();
        self.stop += 1;
        self.look_at(frame)
    }

    /// Read more calls of the thread looked at.
    pub fn more_frames(&mut self) {
        let from = self
            .thread()
            .filter(|known| known.more)
            .map(|known| (known.thread.id, known.frames.len()));
        if let Some((thread, read)) = from {
            self.read_frames(thread, read);
        }
    }

    /// Show the parts of the row at `path`, or hide them.
    pub fn toggle(&mut self, path: &VarPath) {
        if !self.open.remove(path) {
            self.open.insert(path.clone());
            let scope = self
                .scopes
                .iter()
                .find(|scope| path.len() == 1 && scope.name == path[0])
                .map(|scope| scope.reference);
            match scope {
                Some(reference) if !self.parts.contains_key(&reference) => {
                    self.read_parts(reference, 0);
                }
                _ => self.read_open_parts(),
            }
        }
    }

    /// Show more of the parts at `path`.
    pub fn more_parts(&mut self, path: &VarPath) {
        let rows = self.variable_rows().into_iter().chain(self.watch_rows());
        let reference = rows
            .filter(|row| row.path == *path)
            .find_map(|row| match row.what {
                RowKind::Variable(variable, _) => Some(variable.reference),
                RowKind::Scope(name) => {
                    let scope = self.scopes.iter().find(|scope| scope.name == name)?;
                    Some(scope.reference)
                }
                _ => None,
            });
        let Some(reference) = reference else { return };
        let Some(parts) = self.parts.get_mut(&reference) else {
            return;
        };
        parts.shown += PARTS_PAGE;
        let read = parts.items.len();
        if read < parts.shown && self.total_of(reference).is_some_and(|total| total > read) {
            self.read_parts(reference, read);
        }
    }

    /// Have `variable`, a part of `holder`, hold what `value` says.
    pub fn set_variable(&mut self, holder: i64, variable: &Variable, value: &str) -> bool {
        if self.phase != Phase::Stopped {
            return false;
        }
        if holder != 0 && self.can("supportsSetVariable") {
            let arguments = json!({
                "variablesReference": holder, "name": variable.name, "value": value,
            });
            let purpose = Purpose::SetVariable(holder, variable.name.clone());
            self.send("setVariable", arguments, purpose);
            return true;
        }
        let Some(expression) = &variable.evaluate else {
            return false;
        };
        if !self.can("supportsSetExpression") {
            return false;
        }
        let arguments = json!({
            "expression": expression, "value": value, "frameId": self.frame,
        });
        let purpose = Purpose::SetVariable(holder, variable.name.clone());
        self.send("setExpression", arguments, purpose);
        true
    }

    /// Take what the part `name` of `holder` holds now that it was set, and
    /// ask the watches again. The answer is what is shown: read again,
    /// Node's variables still say what they held before.
    fn take_set(&mut self, holder: i64, name: &str, body: &Value) {
        let set = protocol::set(body);
        let item = self
            .parts
            .get_mut(&holder)
            .and_then(|parts| parts.items.iter_mut().find(|item| item.name == name));
        if let Some(item) = item {
            item.value = set.value;
            item.reference = set.reference;
            item.indexed = set.indexed;
        }
        for watch in &mut self.watches {
            watch.result = None;
        }
        self.read_watches();
        self.read_open_parts();
    }

    /// Watch `expressions`, reading those not watched before.
    pub fn watch(&mut self, expressions: &[String]) {
        let mut known: HashMap<String, Watch> = self
            .watches
            .drain(..)
            .map(|watch| (watch.expression.clone(), watch))
            .collect();
        self.watches = expressions
            .iter()
            .map(|expression| {
                known.remove(expression).unwrap_or_else(|| Watch {
                    expression: expression.clone(),
                    result: None,
                })
            })
            .collect();
        if self.phase == Phase::Stopped {
            self.read_watches();
        }
    }

    /// Ask what each expression not yet answered comes to.
    fn read_watches(&mut self) {
        let unread: Vec<String> = self
            .watches
            .iter()
            .filter(|watch| watch.result.is_none())
            .map(|watch| watch.expression.clone())
            .collect();
        for expression in unread {
            self.read_watch(expression);
        }
    }

    fn read_watch(&mut self, expression: String) {
        let arguments = json!({
            "expression": expression, "frameId": self.frame, "context": "watch",
        });
        self.send("evaluate", arguments, Purpose::Watch(expression));
    }

    /// Take what the watched `expression` came to.
    fn take_watch(&mut self, expression: &str, result: Result<Value, String>) {
        let result = result.map(|body| protocol::evaluated(expression, &body));
        for watch in &mut self.watches {
            if watch.expression == expression {
                watch.result = Some(result.clone());
            }
        }
        self.read_open_watches();
    }

    /// Read on into the watched expressions that are open.
    fn read_open_watches(&mut self) {
        if self.watches.iter().any(|watch| watch.result.is_some()) {
            self.read_open_parts();
        }
    }

    /// Ask the adapter `command` for something of the window's own: what
    /// its answer comes back under.
    pub fn ask(&mut self, command: &str, arguments: Value) -> Option<u64> {
        let token = self.next_token;
        self.next_token += 1;
        self.send(command, arguments, Purpose::Asked(token))?;
        Some(token)
    }

    /// Ask what `expression` comes to in the frame looked at, for `context`
    /// (`repl`, `hover`).
    pub fn evaluate(&mut self, expression: &str, context: &str) -> Option<u64> {
        let mut arguments = json!({ "expression": expression, "context": context });
        if let Some(frame) = self.frame {
            arguments["frameId"] = frame.into();
        }
        self.ask("evaluate", arguments)
    }

    /// Ask how `typed`, the start of an expression, may go on.
    pub fn complete(&mut self, typed: &str) -> Option<u64> {
        let mut arguments = json!({ "text": typed, "column": typed.chars().count() + 1 });
        if let Some(frame) = self.frame {
            arguments["frameId"] = frame.into();
        }
        self.ask("completions", arguments)
    }

    /// End the program, or let go of one found running. Asked again, or
    /// when it takes too long, it is no longer waited for.
    pub fn stop(&mut self, now: Instant) -> Vec<Change> {
        match self.phase {
            Phase::Ended => return Vec::new(),
            Phase::Stopping => {
                self.disconnect(true);
                return self.end();
            }
            Phase::Running | Phase::Starting | Phase::Stopped => {}
        }
        let gently = self.target.begin == Begin::Launch
            && self.phase != Phase::Starting
            && self.capabilities.has("supportsTerminateRequest");
        self.phase = Phase::Stopping;
        self.forget_stop();
        match gently {
            true => {
                self.send("terminate", json!({}), Purpose::Quiet);
            }
            false => self.disconnect(true),
        }
        self.deadline = Some(now + STOP_GRACE);
        vec![Change::Refreshed]
    }

    /// When [`Session::expire`] is next to be asked.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline.filter(|_| self.phase == Phase::Stopping)
    }

    /// End a program that was told to and has not by `now`.
    pub fn expire(&mut self, now: Instant) -> Vec<Change> {
        match self.deadline() {
            Some(deadline) if deadline <= now => self.stop(now),
            _ => Vec::new(),
        }
    }

    /// Let the adapter go. `end` also ends a program it started.
    fn disconnect(&mut self, end: bool) {
        let end = end && self.target.begin == Begin::Launch;
        self.send(
            "disconnect",
            json!({ "restart": false, "terminateDebuggee": end }),
            Purpose::Disconnect,
        );
    }

    /// The thread looked at, while it is stopped.
    fn stopped_thread(&self) -> Option<i64> {
        self.thread
            .filter(|_| self.phase == Phase::Stopped && self.port.is_some())
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The path of the watched `expression`.
pub fn watch_path(expression: &str) -> VarPath {
    vec![format!("{WATCH_ROOT}{expression}")]
}

/// Where each of `count` breakpoints went, or why none did.
fn placed_or_why(result: Result<Value, String>, count: usize) -> Vec<Placed> {
    match result {
        Ok(body) => protocol::placed_all(&body),
        Err(why) => vec![
            Placed {
                message: Some(why),
                ..Placed::default()
            };
            count
        ],
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::sync::mpsc::Receiver;

    use super::*;
    use crate::breakpoints::Breakpoint;

    /// A session, and what it sends.
    struct Played {
        breakpoints: Breakpoints,
        sent: Receiver<Value>,
        session: Session,
    }

    impl Played {
        /// A session just begun, with an adapter that can do `can`.
        fn begun(can: Value, breakpoints: Breakpoints) -> Self {
            let (port, sent) = Port::fake();
            let target = Target {
                adapter: "fake".to_string(),
                ..Target::default()
            };
            let session = Session::begin(1, target, port, &[]);
            let mut played = Self {
                breakpoints,
                sent,
                session,
            };
            played.answer("initialize", can);
            played
        }

        /// One stopped at line 3 of `/a.rs`, in one call.
        fn stopped() -> Self {
            let mut played = Self::begun(json!({}), Breakpoints::default());
            played.happens("initialized", json!({}));
            played.answer("launch", json!({}));
            played.stops();
            played
        }

        /// The program stops in thread 1, and the frame's scopes are read.
        fn stops(&mut self) {
            self.happens(
                "stopped",
                json!({"reason": "step", "threadId": 1, "allThreadsStopped": true}),
            );
            self.answer(
                "stackTrace",
                json!({"stackFrames": [
                    {"id": 10, "name": "f", "line": 3, "source": {"path": "/a.rs"}},
                    {"id": 11, "name": "main", "line": 9, "source": {"path": "/a.rs"}},
                ]}),
            );
            self.answer(
                "scopes",
                json!({"scopes": [{"name": "Local", "variablesReference": 100}]}),
            );
        }

        fn happens(&mut self, event: &str, body: Value) -> Vec<Change> {
            let said = Said::Happened {
                event: event.to_string(),
                body,
            };
            self.session.hear(said, &self.breakpoints)
        }

        /// The next request for `command` sent, others passed over.
        fn request(&self, command: &str) -> Value {
            self.sent
                .try_iter()
                .find(|sent| sent["command"] == command)
                .unwrap_or_else(|| panic!("{command} was not asked"))
        }

        /// Answer the next request for `command`.
        fn answer(&mut self, command: &str, body: Value) -> Vec<Change> {
            let request = self.request(command);
            self.answer_to(&request, body)
        }

        fn answer_to(&mut self, request: &Value, body: Value) -> Vec<Change> {
            let said = Said::Answered {
                request: request["seq"].as_u64().expect("numbered"),
                result: Ok(body),
            };
            self.session.hear(said, &self.breakpoints)
        }

        /// The variables' rows as `depth name=value`, `*` where it changed.
        fn rows(&self) -> Vec<String> {
            let row = |row: VarRow| {
                let what = match row.what {
                    RowKind::Failed(why) => why,
                    RowKind::More(shown, total) => format!("{shown} of {total:?}"),
                    RowKind::Reading => "...".to_string(),
                    RowKind::Scope(name) => name,
                    RowKind::Variable(variable, _) => {
                        format!("{}={}", variable.name, variable.value)
                    }
                };
                format!("{} {what}{}", row.depth, if row.changed { "*" } else { "" })
            };
            self.session.variable_rows().into_iter().map(row).collect()
        }
    }

    #[test]
    fn test_a_breakpoint_in_another_language_s_file_is_not_sent_and_shows_as_missed() {
        let mut breakpoints = Breakpoints::default();
        breakpoints.toggle(Path::new("/a.rs"), 3);
        breakpoints.toggle(Path::new("/b.py"), 4);
        let mut played = Played::begun(json!({}), breakpoints);
        played.session.target.adapter = "gdb".to_string();
        played.happens("initialized", json!({}));
        let sent: Vec<Value> = played.sent.try_iter().collect();
        let files: Vec<&Value> = sent
            .iter()
            .filter(|sent| sent["command"] == "setBreakpoints")
            .map(|sent| &sent["arguments"]["source"]["path"])
            .collect();
        assert_eq!(files, ["/a.rs"]);
        let missed = played.session.placed(Path::new("/b.py"), 4);
        assert!(missed.is_some_and(|placed| !placed.verified));
    }

    #[test]
    fn test_the_program_starts_only_once_its_breakpoints_are_set() {
        let mut breakpoints = Breakpoints::default();
        breakpoints.toggle(Path::new("/a.rs"), 3);
        let can = json!({"supportsConfigurationDoneRequest": true});
        let mut played = Played::begun(can, breakpoints);
        played.happens("initialized", json!({}));
        let asked = played.request("setBreakpoints");
        assert_eq!(asked["arguments"]["breakpoints"], json!([{"line": 3}]));
        assert!(played.sent.try_recv().is_err(), "nothing more until then");
        let placed = json!({"breakpoints": [{"id": 4, "verified": false, "line": 3}]});
        played.answer_to(&asked, placed);
        played.request("configurationDone");
        let moved = json!({"breakpoint": {"id": 4, "verified": true, "line": 5}});
        played.happens("breakpoint", moved);
        let placed = played.session.placed(Path::new("/a.rs"), 3);
        assert_eq!(
            placed.map(|it| (it.verified, it.line)),
            Some((true, Some(5)))
        );
    }

    #[test]
    fn test_a_breakpoint_with_a_condition_the_adapter_ignores_is_not_set() {
        let mut breakpoints = Breakpoints::default();
        let conditional = Breakpoint {
            condition: Some("n > 2".to_string()),
            ..Breakpoint::at(3)
        };
        breakpoints.set(Path::new("/a.rs"), conditional);
        let mut played = Played::begun(json!({}), breakpoints);
        played.happens("initialized", json!({}));
        let asked = played.request("setBreakpoints");
        assert_eq!(asked["arguments"]["breakpoints"], json!([]));
        let placed = played.session.placed(Path::new("/a.rs"), 3);
        assert!(placed.is_some_and(|it| !it.verified && it.message.is_some()));
    }

    #[test]
    fn test_what_is_open_stays_open_and_what_changed_is_marked() {
        let mut played = Played::stopped();
        let locals = |n: &str, reference: i64| {
            json!({"variables": [
                {"name": "n", "value": n, "variablesReference": 0},
                {"name": "p", "value": "{..}", "variablesReference": reference},
            ]})
        };
        played.answer("variables", locals("1", 200));
        assert_eq!(played.rows(), ["0 Local", "1 n=1", "1 p={..}"]);
        played
            .session
            .toggle(&vec!["Local".to_string(), "p".to_string()]);
        assert_eq!(played.rows()[3], "2 ...");
        let x = json!({"variables": [{"name": "x", "value": "7"}]});
        played.answer("variables", x.clone());
        assert_eq!(played.rows()[3], "2 x=7");

        played.session.step(Step::Over);
        let changes = played.answer("next", json!({}));
        assert!(changes.contains(&Change::Resumed));
        assert_eq!(played.rows(), [""; 0]);
        played.stops();
        played.answer("variables", locals("2", 300));
        let parts = played.request("variables");
        assert_eq!(
            parts["arguments"]["variablesReference"], 300,
            "by its new id"
        );
        played.answer_to(&parts, x);
        assert_eq!(played.rows(), ["0 Local", "1 n=2*", "1 p={..}", "2 x=7"]);
    }

    #[test]
    fn test_an_answer_from_before_the_program_went_on_is_dropped() {
        let mut played = Played::stopped();
        let late = played.request("variables");
        played.happens(
            "continued",
            json!({"threadId": 1, "allThreadsContinued": true}),
        );
        assert_eq!(played.session.phase(), Phase::Running);
        played.stops();
        played.answer_to(&late, json!({"variables": [{"name": "old", "value": "1"}]}));
        assert_eq!(played.rows(), ["0 Local", "1 ..."]);
    }

    #[test]
    fn test_a_breakpoint_changed_while_the_program_starts_is_told() {
        let path = Path::new("/a.rs");
        let mut played = Played::begun(json!({}), Breakpoints::default());
        played.breakpoints.toggle(path, 3);
        played.session.set_lines(path, &played.breakpoints);
        let early = played
            .sent
            .try_iter()
            .any(|it| it["command"] == "setBreakpoints");
        assert!(!early, "the adapter takes none yet");
        played.happens("initialized", json!({}));
        played.request("setBreakpoints");
        // Nothing has answered the launch: the program is still starting.
        played.breakpoints.toggle(path, 5);
        played.session.set_lines(path, &played.breakpoints);
        let asked = played.request("setBreakpoints");
        let lines = json!([{"line": 3}, {"line": 5}]);
        assert_eq!(asked["arguments"]["breakpoints"], lines);
    }

    #[test]
    fn test_running_to_a_line_leaves_no_breakpoint_there() {
        let mut played = Played::stopped();
        let path = Path::new("/a.rs");
        let none = Breakpoints::default();
        played.session.run_to(path, 7, &none);
        let asked = played.request("setBreakpoints");
        assert_eq!(asked["arguments"]["breakpoints"], json!([{"line": 7}]));
        let sent: Vec<Value> = played.sent.try_iter().collect();
        assert_eq!(sent, [Value::Null; 0], "not until the line is set");
        played.answer_to(&asked, json!({"breakpoints": [{"verified": true}]}));
        played.answer("continue", json!({}));
        played.happens("stopped", json!({"reason": "breakpoint", "threadId": 1}));
        let asked = played.request("setBreakpoints");
        assert_eq!(asked["arguments"]["breakpoints"], json!([]));
    }

    #[test]
    fn test_a_long_list_is_read_a_page_at_a_time() {
        let mut played = Played::stopped();
        let list = json!({"variables": [
            {"name": "v", "value": "[..]", "variablesReference": 200, "indexedVariables": 150},
        ]});
        played.answer("variables", list);
        let path = vec!["Local".to_string(), "v".to_string()];
        played.session.toggle(&path);
        let page = |from: usize, to: usize| {
            let items: Vec<Value> = (from..to)
                .map(|at| json!({"name": format!("[{at}]"), "value": "0"}))
                .collect();
            json!({ "variables": items })
        };
        let asked = played.request("variables");
        assert_eq!(asked["arguments"]["count"], PARTS_PAGE);
        played.answer_to(&asked, page(0, 100));
        assert_eq!(
            played.rows().last().map(String::as_str),
            Some("2 100 of Some(150)")
        );
        played.session.more_parts(&path);
        let asked = played.request("variables");
        assert_eq!(asked["arguments"]["start"], 100);
        played.answer_to(&asked, page(100, 150));
        assert_eq!(played.rows().last().map(String::as_str), Some("2 [149]=0"));
    }

    #[test]
    fn test_a_program_that_will_not_end_is_given_up_on() {
        let mut played = Played::begun(
            json!({"supportsTerminateRequest": true}),
            Breakpoints::default(),
        );
        played.happens("initialized", json!({}));
        played.answer("launch", json!({}));
        let now = Instant::now();
        played.session.stop(now);
        played.request("terminate");
        assert_eq!(played.session.expire(now), []);
        assert_eq!(
            played.session.expire(now + STOP_GRACE),
            [Change::Ended(None)]
        );
        let asked = played.request("disconnect");
        assert_eq!(asked["arguments"]["terminateDebuggee"], true);
        assert_eq!(played.session.deadline(), None);
    }

    #[test]
    fn test_another_thread_stopping_leaves_the_one_looked_at() {
        let mut played = Played::stopped();
        if let Some(stop) = &mut played.session.threads[0].stopped {
            stop.all_threads = false;
        }
        played.happens("stopped", json!({"reason": "breakpoint", "threadId": 2}));
        assert_eq!(played.session.thread().map(|it| it.thread.id), Some(1));
        assert_eq!(played.session.frame().map(|frame| frame.id), Some(10));
        played.session.step(Step::Over);
        played.answer("next", json!({}));
        assert_eq!(
            played.session.thread().map(|it| it.thread.id),
            Some(2),
            "the one still stopped is shown while the other runs"
        );
    }

    #[test]
    fn test_an_exception_says_what_it_is_until_the_program_goes_on() {
        let can = json!({"supportsExceptionInfoRequest": true});
        let mut played = Played::begun(can, Breakpoints::default());
        played.happens("initialized", json!({}));
        let why = json!({"reason": "exception", "threadId": 1, "allThreadsStopped": true});
        played.happens("stopped", why);
        let body = json!({
            "exceptionId": "ValueError", "description": "no such number",
            "details": {"typeName": "builtins.ValueError"},
        });
        let changes = played.answer("exceptionInfo", body);
        let exception = played.session.exception().cloned().expect("known");
        assert_eq!(exception.kind, "builtins.ValueError");
        assert_eq!(exception.message, "no such number");
        assert_eq!(changes, [Change::Excepted(exception)]);
        played.happens("continued", json!({"threadId": 1}));
        assert_eq!(played.session.exception(), None);
    }

    #[test]
    fn test_a_variable_is_stopped_at_by_the_adapters_name_until_forgotten() {
        let mut played = Played::stopped();
        let total = Variable {
            name: "total".to_string(),
            ..Variable::default()
        };
        played.session.stop_at_change(100, &total);
        let changes = played.answer(
            "dataBreakpointInfo",
            json!({"dataId": null, "description": "in a register"}),
        );
        assert_eq!(
            changes,
            [Change::Refused("total: in a register".to_string())]
        );
        assert!(played.session.data_stops().is_empty());
        played.session.stop_at_change(100, &total);
        played.answer("dataBreakpointInfo", json!({"dataId": "0x10/4"}));
        let asked = played.request("setDataBreakpoints");
        assert_eq!(asked["arguments"]["breakpoints"][0]["dataId"], "0x10/4");
        played.answer_to(&asked, json!({"breakpoints": [{"verified": true}]}));
        assert!(played.session.data_stops()[0].placed.verified);
        played.session.forget_change("total");
        let asked = played.request("setDataBreakpoints");
        assert_eq!(asked["arguments"]["breakpoints"], json!([]));
    }

    #[test]
    fn test_a_jump_goes_to_the_line_or_says_it_cannot() {
        let mut played = Played::stopped();
        let path = Path::new("/a.rs");
        assert!(played.session.jump_to(Path::new("/b.rs"), 9).is_err());
        assert!(played.session.jump_to(path, 9).is_ok());
        let changes = played.answer("gotoTargets", json!({"targets": []}));
        assert!(matches!(changes[..], [Change::Refused(_)]));
        assert!(played.session.jump_to(path, 5).is_ok());
        played.answer("gotoTargets", json!({"targets": [{"id": 4, "label": "5"}]}));
        let asked = played.request("goto");
        assert_eq!(asked["arguments"], json!({"threadId": 1, "targetId": 4}));
        played.answer_to(&asked, json!({}));
        played.request("stackTrace");
        // Seen from its caller, a call is not where to jump from.
        played.stops();
        played.session.select_frame(11);
        assert!(played.session.jump_to(path, 5).is_err());
    }
}
