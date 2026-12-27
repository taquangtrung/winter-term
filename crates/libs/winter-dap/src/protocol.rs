//! What a debug adapter's messages say, read into plain values. An adapter
//! leaves out what it likes, so whatever is missing reads as nothing
//! rather than failing the message.

use std::path::PathBuf;

use serde_json::{Map, Value};

// ========================================================================
// Constants
// ========================================================================

/// What a failure with the calls it came through starts with, in Python.
const TRACEBACK: &str = "Traceback (most recent call last)";

/// What starts the line an adapter tells of its console's mode by.
const CONSOLE_MODE: &str = "Console is in '";

// ========================================================================
// Data Structures
// ========================================================================

/// What an adapter says it can do, by the protocol's own names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capabilities(Map<String, Value>);

/// A kind of exception an adapter can stop at.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExceptionFilter {
    /// Whether it is on unless the user says otherwise.
    pub default: bool,
    /// What the adapter calls it.
    pub id: String,
    /// What people call it.
    pub label: String,
}

/// One call on a thread's stack.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    /// The column it is at, from 1.
    pub column: u32,
    /// What the adapter calls it until the program goes on.
    pub id: i64,
    /// Where its code is in memory, for its instructions.
    pub instruction: Option<String>,
    /// The line it is at, from 1; 0 when the adapter knows none.
    pub line: u32,
    /// The function's name.
    pub name: String,
    /// Whose code it is in.
    pub source: Source,
    /// Whether the adapter thinks little of it: a runtime's own call.
    pub subtle: bool,
}

/// Where a frame's code is written.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Source {
    /// What people call it.
    pub name: String,
    /// The file, where it is one.
    pub path: Option<PathBuf>,
    /// What the adapter gives its text under, where it holds the text
    /// itself; 0 for a file.
    pub reference: i64,
}

/// A group of a frame's variables: its locals, its arguments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scope {
    /// Whether reading it takes long, so it is read only when asked for.
    pub expensive: bool,
    /// Whether it is the frame's own: its locals or its arguments, not
    /// what every frame shares.
    pub local: bool,
    /// What people call it.
    pub name: String,
    /// What its variables are asked for under.
    pub reference: i64,
}

/// A thread of the program.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Thread {
    /// What the adapter calls it.
    pub id: i64,
    /// What people call it.
    pub name: String,
}

/// A variable, or a part of one, and what it holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Variable {
    /// The expression that reads it, where the adapter gives one.
    pub evaluate: Option<String>,
    /// How many numbered parts it has, where the adapter says.
    pub indexed: usize,
    /// Its place in memory, where the adapter gives one.
    pub memory: Option<String>,
    /// Its name.
    pub name: String,
    /// What its parts are asked for under; 0 when it has none.
    pub reference: i64,
    /// Its type's name.
    pub kind: String,
    /// What it holds, as text.
    pub value: String,
}

/// Where the adapter put a breakpoint.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Placed {
    /// What the adapter calls it.
    pub id: Option<i64>,
    /// The line it is really on, from 1, where the adapter says.
    pub line: Option<u32>,
    /// Why it is not placed, or something else to say of it.
    pub message: Option<String>,
    /// Whether the program will stop at it.
    pub verified: bool,
}

/// Why a thread stopped.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Stop {
    /// Whether every thread stopped with it.
    pub all_threads: bool,
    /// What to tell the user, where the adapter words it.
    pub description: Option<String>,
    /// The protocol's word for it (`breakpoint`, `step`, `exception`).
    pub reason: String,
    /// More to say of it: an exception's message.
    pub text: Option<String>,
    /// The thread, where the adapter names one.
    pub thread: Option<i64>,
}

/// Something the program or the adapter wrote.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Output {
    /// Who wrote it.
    pub from: OutputFrom,
    /// What was written, as it was written.
    pub text: String,
}

/// Who wrote a piece of output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputFrom {
    /// The adapter, about its own work.
    Adapter,
    /// The program, on its error stream.
    ProgramError,
    /// The program, on its output.
    Program,
}

/// A program the adapter asks to have run in a terminal.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalRequest {
    /// The program and its arguments.
    pub args: Vec<String>,
    /// Where it runs.
    pub cwd: Option<PathBuf>,
    /// Variables set for it, or unset where they have no value.
    pub env: Vec<(String, Option<String>)>,
    /// What to call the terminal.
    pub title: Option<String>,
}

/// One machine instruction.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Instruction {
    /// Its address.
    pub address: String,
    /// Its bytes, as the adapter writes them.
    pub bytes: String,
    /// The line of code it belongs to, where it starts one.
    pub line: Option<u32>,
    /// The function it starts, where it starts one.
    pub symbol: Option<String>,
    /// What it says.
    pub text: String,
}

/// What a program stopped at an exception says of it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Exception {
    /// What kind it is (`ValueError`).
    pub kind: String,
    /// What it says.
    pub message: String,
    /// The calls it came through, as its language writes them.
    pub trace: Option<String>,
}

/// A place a thread can be sent to: a line to go on from, or one of the
/// calls a line makes.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Destination {
    /// What it is asked for by.
    pub id: i64,
    /// What it is called.
    pub label: String,
}

/// A way to go on with what is typed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Completion {
    /// How many characters it takes the place of.
    pub length: usize,
    /// The character it starts at, from 0, where the adapter says so.
    pub start: Option<usize>,
    /// What is put there.
    pub text: String,
}

// ========================================================================
// Exception Implementations
// ========================================================================

impl Exception {
    /// It in one phrase: its kind, and what it says.
    pub fn said(&self) -> String {
        let Self { kind, message, .. } = self;
        let message = message.trim();
        let repeats = message.to_lowercase().starts_with(&kind.to_lowercase());
        match (message.is_empty(), repeats) {
            (true, _) => kind.clone(),
            (false, true) => message.to_string(),
            (false, false) => format!("{kind}: {message}"),
        }
    }
}

// ========================================================================
// Capabilities Implementations
// ========================================================================

impl Capabilities {
    /// What `body` says the adapter can do.
    pub fn read(body: &Value) -> Self {
        Self(body.as_object().cloned().unwrap_or_default())
    }

    /// Add what `body` says to what is known: an adapter may say more once
    /// the program is known.
    pub fn extend(&mut self, body: &Value) {
        for (name, value) in body.as_object().into_iter().flatten() {
            self.0.insert(name.clone(), value.clone());
        }
    }

    /// Whether the adapter says it `name`s (`supportsSetVariable`).
    pub fn has(&self, name: &str) -> bool {
        self.0.get(name).and_then(Value::as_bool).unwrap_or(false)
    }

    /// The kinds of exception it can stop at.
    pub fn exception_filters(&self) -> Vec<ExceptionFilter> {
        list(self.0.get("exceptionBreakpointFilters"))
            .map(|filter| ExceptionFilter {
                default: flag(filter, "default"),
                id: text(filter, "filter"),
                label: text(filter, "label"),
            })
            .filter(|filter| !filter.id.is_empty())
            .collect()
    }
}

// ========================================================================
// Reading
// ========================================================================

/// The stack `body` holds, and how many calls there are in all where the
/// adapter says.
pub fn frames(body: &Value) -> (Vec<Frame>, Option<usize>) {
    let frames = list(body.get("stackFrames"))
        .map(|frame| Frame {
            column: number(frame, "column"),
            id: id(frame, "id"),
            instruction: some_text(frame, "instructionPointerReference"),
            line: number(frame, "line"),
            name: text(frame, "name"),
            source: frame.get("source").map(source).unwrap_or_default(),
            subtle: matches!(
                frame.get("presentationHint").and_then(Value::as_str),
                Some("subtle" | "label")
            ),
        })
        .collect();
    let total = body.get("totalFrames").and_then(Value::as_u64);
    (frames, total.and_then(|total| usize::try_from(total).ok()))
}

/// The source `value` names.
fn source(value: &Value) -> Source {
    let reference = id(value, "sourceReference");
    let path = some_text(value, "path").map(PathBuf::from);
    let name = some_text(value, "name").or_else(|| {
        let file = path.as_ref()?.file_name()?;
        Some(file.to_string_lossy().into_owned())
    });
    Source {
        name: name.unwrap_or_default(),
        // Text the adapter holds itself may still carry a made-up path.
        path: path.filter(|_| reference == 0),
        reference,
    }
}

/// The scopes `body` holds.
pub fn scopes(body: &Value) -> Vec<Scope> {
    list(body.get("scopes"))
        .map(|scope| Scope {
            expensive: flag(scope, "expensive"),
            local: match scope.get("presentationHint").and_then(Value::as_str) {
                Some(hint) => matches!(hint, "arguments" | "locals"),
                // Local, Locals, Arguments; Node's inner blocks as well.
                None => ["Local", "Argument", "Block"]
                    .iter()
                    .any(|start| text(scope, "name").starts_with(start)),
            },
            name: text(scope, "name"),
            reference: id(scope, "variablesReference"),
        })
        .collect()
}

/// The threads `body` holds.
pub fn threads(body: &Value) -> Vec<Thread> {
    list(body.get("threads"))
        .map(|thread| Thread {
            id: id(thread, "id"),
            name: text(thread, "name"),
        })
        .collect()
}

/// The variables `body` holds.
pub fn variables(body: &Value) -> Vec<Variable> {
    list(body.get("variables"))
        .map(|variable| Variable {
            name: text(variable, "name"),
            value: text(variable, "value"),
            ..held(variable)
        })
        .collect()
}

/// What the expression `name` came to, as `body` says.
pub fn evaluated(name: &str, body: &Value) -> Variable {
    Variable {
        evaluate: Some(name.to_string()),
        name: name.to_string(),
        value: text(body, "result"),
        ..held(body)
    }
}

/// What a variable holds now that it was set, as `body` says.
pub fn set(body: &Value) -> Variable {
    Variable {
        value: text(body, "value"),
        ..held(body)
    }
}

/// What a variable and an expression's result say alike.
fn held(value: &Value) -> Variable {
    Variable {
        evaluate: some_text(value, "evaluateName"),
        indexed: value
            .get("indexedVariables")
            .and_then(Value::as_u64)
            .and_then(|count| usize::try_from(count).ok())
            .unwrap_or(0),
        kind: text(value, "type"),
        memory: some_text(value, "memoryReference"),
        reference: id(value, "variablesReference"),
        ..Variable::default()
    }
}

/// What `body` says of the exception stopped at.
pub fn exception(body: &Value) -> Exception {
    let details = body.get("details").unwrap_or(&Value::Null);
    let said = |value: &Value, name: &str| some_text(value, name);
    Exception {
        kind: said(details, "typeName")
            .or_else(|| said(body, "exceptionId"))
            .unwrap_or_default(),
        message: said(details, "message")
            .or_else(|| said(body, "description"))
            .unwrap_or_default(),
        trace: said(details, "stackTrace"),
    }
}

/// What to ask to stop at a change of a variable by, or why it cannot be.
pub fn data_id(body: &Value) -> Result<String, String> {
    let why = || some_text(body, "description").unwrap_or_else(|| "it cannot be".to_string());
    some_text(body, "dataId").ok_or_else(why)
}

/// The places `body` offers to send a thread to.
pub fn destinations(body: &Value) -> Vec<Destination> {
    list(body.get("targets"))
        .map(|target| Destination {
            id: id(target, "id"),
            label: text(target, "label"),
        })
        .collect()
}

/// The ways `body` offers to go on with what is typed.
pub fn completions(body: &Value) -> Vec<Completion> {
    list(body.get("targets"))
        .map(|target| Completion {
            length: number(target, "length") as usize,
            start: target
                .get("start")
                .and_then(Value::as_u64)
                .and_then(|start| usize::try_from(start).ok()),
            text: some_text(target, "text").unwrap_or_else(|| text(target, "label")),
        })
        .filter(|completion| !completion.text.is_empty())
        .collect()
}

/// Where the breakpoints asked for went, in the order asked.
pub fn placed_all(body: &Value) -> Vec<Placed> {
    list(body.get("breakpoints")).map(placed).collect()
}

/// Where the one breakpoint `value` describes is.
pub fn placed(value: &Value) -> Placed {
    Placed {
        id: value.get("id").and_then(Value::as_i64),
        line: Some(number(value, "line")).filter(|line| *line > 0),
        message: some_text(value, "message"),
        verified: flag(value, "verified"),
    }
}

/// Why a thread stopped, as a `stopped` event's `body` says.
pub fn stop(body: &Value) -> Stop {
    Stop {
        all_threads: flag(body, "allThreadsStopped"),
        description: some_text(body, "description"),
        reason: text(body, "reason"),
        text: some_text(body, "text"),
        thread: body.get("threadId").and_then(Value::as_i64),
    }
}

/// What an `output` event's `body` says was written; `None` for what is
/// not for people.
pub fn output(body: &Value) -> Option<Output> {
    let from = match body.get("category").and_then(Value::as_str) {
        Some("telemetry") => return None,
        Some("stdout") => OutputFrom::Program,
        Some("stderr") => OutputFrom::ProgramError,
        _ => OutputFrom::Adapter,
    };
    let text = some_text(body, "output")?;
    // CodeLLDB on how its own console is typed in, which this is not.
    (!text.starts_with(CONSOLE_MODE)).then_some(Output { from, text })
}

/// The program a `runInTerminal` request's `arguments` ask for.
pub fn terminal_request(arguments: &Value) -> TerminalRequest {
    let env = arguments
        .get("env")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(name, value)| (name.clone(), value.as_str().map(str::to_string)))
        .collect();
    TerminalRequest {
        args: list(arguments.get("args"))
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        cwd: some_text(arguments, "cwd").map(PathBuf::from),
        env,
        title: some_text(arguments, "title"),
    }
}

/// The instructions `body` holds.
pub fn instructions(body: &Value) -> Vec<Instruction> {
    list(body.get("instructions"))
        .map(|instruction| Instruction {
            address: text(instruction, "address"),
            bytes: text(instruction, "instructionBytes"),
            line: Some(number(instruction, "line")).filter(|line| *line > 0),
            symbol: some_text(instruction, "symbol"),
            text: text(instruction, "instruction"),
        })
        .collect()
}

/// Why a request failed, from the whole of its response `message`: the
/// words meant for people where there are any, their blanks filled in.
pub fn failure(message: &Value) -> String {
    let error = message.pointer("/body/error");
    let worded = error.and_then(|error| {
        let mut words = some_text(error, "format")?;
        let blanks = error.get("variables").and_then(Value::as_object);
        for (name, value) in blanks.into_iter().flatten() {
            words = words.replace(&format!("{{{name}}}"), value.as_str().unwrap_or_default());
        }
        Some(words)
    });
    let why = worded
        .or_else(|| some_text(message, "message"))
        .unwrap_or_else(|| "it gave no reason".to_string());
    if !why.starts_with(TRACEBACK) {
        return why;
    }
    // Of the debugger's own Python failing, what failed comes after the
    // calls, which are set in; it may go on over more lines.
    let mut lines = why.lines().skip(1);
    match lines.find(|line| !line.starts_with(' ') && !line.is_empty()) {
        Some(failed) => failed.to_string(),
        None => why,
    }
}

/// The members of the list `value`, if it is one.
fn list(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

/// The words at `name` in `value`, empty where there are none.
fn text(value: &Value, name: &str) -> String {
    some_text(value, name).unwrap_or_default()
}

/// The words at `name` in `value`, where there are any.
fn some_text(value: &Value, name: &str) -> Option<String> {
    let text = value.get(name)?.as_str()?;
    (!text.is_empty()).then(|| text.to_string())
}

/// Whether `name` is set in `value`.
fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

/// The id at `name` in `value`, 0 where there is none.
fn id(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
}

/// The count at `name` in `value`, 0 where there is none that fits.
fn number(value: &Value, name: &str) -> u32 {
    let number = value.get(name).and_then(Value::as_u64).unwrap_or(0);
    u32::try_from(number).unwrap_or(0)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn test_a_failure_is_worded_for_people_with_its_blanks_filled() {
        let message = json!({
            "message": "cancelled",
            "body": {"error": {"format": "no such file: {path}", "variables": {"path": "/a"}}},
        });
        assert_eq!(failure(&message), "no such file: /a");
        assert_eq!(failure(&json!({"message": "cancelled"})), "cancelled");
        assert_eq!(failure(&json!({})), "it gave no reason");
        let traced = "Traceback (most recent call last):\n  File x\nNameError: no 'a'\n";
        assert_eq!(failure(&json!({"message": traced})), "NameError: no 'a'");
    }

    #[test]
    fn test_text_an_adapter_holds_itself_is_no_file() {
        let body = json!({"stackFrames": [
            {"id": 1, "name": "f", "line": 3, "source": {"path": "/a/b.js", "sourceReference": 7}},
            {"id": 2, "name": "g", "line": 4, "source": {"path": "/a/b.js"}},
            {"id": 3, "name": "h", "line": -1},
        ]});
        let (frames, total) = frames(&body);
        assert_eq!(total, None);
        assert_eq!(frames[0].source.path, None);
        assert_eq!(frames[0].source.name, "b.js");
        assert_eq!(frames[1].source.path, Some(PathBuf::from("/a/b.js")));
        assert_eq!(frames[2].line, 0, "a line out of range is none");
    }
}
