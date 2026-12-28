//! What the user does while debugging: stepping, breakpoints, watched
//! expressions, values looked at and changed, and what the program is made
//! of underneath.

use std::path::Path;
use std::time::Instant;

use misty::picker::{Resume, Row, RowKey};
use serde_json::{Value, json};
use winter_dap::breakpoints::{Breakpoint, Breakpoints};
use winter_dap::client::SessionId;
use winter_dap::protocol::{self, Completion, Destination, Frame, Instruction, Variable};
use winter_dap::session::{RowKind, Session, Step};
use winter_model::editor::OpenTarget;
use winter_model::layout::TabId;
use winter_text::TextEditor;

use super::Editing;
use super::console::LineKind;
use super::notice::DebugNotice;
use super::start::{BreakpointEdit, BreakpointPart, DebugChoice};
use crate::editors::list::ListEditor;
use crate::window::App;
use crate::window::editor::EditorKind;
use crate::window::panels::views::debug::DebugRequest;
use crate::window::picker::WindowOutcome;
use crate::window::picker::sources::{Entry, Listing, Typed};

// ========================================================================
// Constants
// ========================================================================

/// The adapters whose consoles take commands of their own, so that what is
/// typed is asked as an expression unless it says otherwise.
const COMMAND_CONSOLES: [&str; 3] = ["codelldb", "gdb", "lldb-dap"];

/// The adapter that finishes only its own commands, and no expression.
const COMMAND_COMPLETER: &str = "codelldb";

/// What starts a line typed for the debugger itself.
const COMMAND_MARK: char = '>';

/// The most parts of a value shown under it.
const MAX_SHOWN_PARTS: usize = 24;

/// How many instructions are shown, and how many of them before the one
/// the program is at.
const INSTRUCTIONS: i64 = 160;
const INSTRUCTIONS_BEFORE: i64 = 32;

/// How much memory is shown, and how much on a line.
const MEMORY_BYTES: usize = 512;
const MEMORY_LINE_BYTES: usize = 16;

/// What the exceptions stopped at are marked by in their list.
const CHOSEN: &str = "\u{2713} stops here";

// ========================================================================
// Data Structures
// ========================================================================

/// What a question put to a program was for.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Asked {
    /// Where in memory a variable of this name is.
    Address(String),
    /// The calls the line stopped at makes, to step into one.
    Calls,
    /// How what is typed in the Debug Console, this, may go on.
    Completions(String),
    /// The instructions around an address, for the call of this name;
    /// asked again from the address alone where the debugger cannot look
    /// before it.
    Instructions(String, String, bool),
    /// The memory a variable of this name is at.
    Memory(String),
    /// The parts of what an expression comes to, to be shown under what is
    /// said of it.
    Parts(ShownIn, String, String),
    /// The text of a source of this name.
    Source(String, u32),
    /// What an expression comes to.
    Value(ShownIn, String),
}

/// Where a value asked for is shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ShownIn {
    /// A card in the text editor of this tab.
    Card(TabId),
    Console,
    /// A card at the pointer, in the text editor of this tab.
    Pointer(TabId),
}

// ========================================================================
// App: going on
// ========================================================================

impl App {
    /// Run `act` on the program looked at, saying so where there is none.
    pub(super) fn on_debugged(&mut self, act: impl FnOnce(&mut Session, &Breakpoints)) {
        let debug = &mut self.host.debug;
        // Lent out, for the session to be acted on with them.
        let breakpoints = std::mem::take(&mut debug.breakpoints);
        let acted = debug.session_mut().map(|it| act(it, &breakpoints));
        debug.breakpoints = breakpoints;
        debug.revision += 1;
        if acted.is_none() {
            self.notify(DebugNotice::NotDebugging);
        }
        self.dirty = true;
    }

    /// The same, of a program stopped.
    fn on_stopped(&mut self, act: impl FnOnce(&mut Session, &Breakpoints)) {
        if self.host.debug.session().is_some() && !self.host.debug.is_stopped() {
            self.notify(DebugNotice::NotStopped);
            return;
        }
        self.on_debugged(act);
    }

    /// Whether the program's debugger can do `able`, called `what`, saying
    /// so where it cannot.
    fn debugger_can(&mut self, able: &str, what: &'static str) -> bool {
        let can = self.host.debug.session().map(|session| session.can(able));
        if can == Some(false) {
            self.notify(DebugNotice::NotAble(what));
        }
        can != Some(false)
    }

    /// Step the program.
    pub(in crate::window) fn step_debugged(&mut self, step: Step) {
        let able = step != Step::Back || self.debugger_can("supportsStepBack", "step back");
        // A key held down steps again once the step before is over.
        if !able || (self.host.debug.stepping && !self.host.debug.is_stopped()) {
            return;
        }
        self.host.debug.stepping = self.host.debug.is_stopped();
        self.on_stopped(|session, _| session.step(step));
    }

    /// Step into one of the calls the line makes, chosen where there are
    /// several.
    pub(in crate::window) fn step_into_target(&mut self) {
        if !self.host.debug.is_stopped() {
            self.step_debugged(Step::Into);
            return;
        }
        if !self.debugger_can(
            "supportsStepInTargetsRequest",
            "say which calls a line makes",
        ) {
            return;
        }
        let frame = self.host.debug.session().and_then(Session::frame);
        let frame = frame.map(|frame| frame.id);
        self.ask_debugged(Asked::Calls, |session| {
            session.ask("stepInTargets", json!({ "frameId": frame? }))
        });
    }

    /// Step into the only one of `calls`, or offer them all.
    fn offer_calls(&mut self, calls: Vec<Destination>) {
        match calls.as_slice() {
            [] => self.step_debugged(Step::Into),
            [only] => self.on_stopped(|session, _| session.step_into(only.id)),
            _ => {
                let title = "Step into";
                let mut listing = Listing::new("step-into", title).resume(Resume::Never);
                for call in calls {
                    let row = Row::new(RowKey(0), call.label);
                    let choice = DebugChoice::StepInto(call.id);
                    listing.push(Entry::new(row, WindowOutcome::Debug(choice)));
                }
                self.open_picker(Box::new(listing));
            }
        }
    }

    /// Go on from the cursor's line, leaving out what is between.
    pub(in crate::window) fn jump_to_cursor(&mut self) {
        let Some((path, line, _)) = self.debug_subject() else {
            self.notify(DebugNotice::NotDebuggable);
            return;
        };
        if !self.debugger_can("supportsGotoTargetsRequest", "go on from another line") {
            return;
        }
        let mut sent = Ok(());
        self.on_stopped(|session, _| sent = session.jump_to(&path, line));
        if let Err(why) = sent {
            self.notify(DebugNotice::Refused(why));
        }
    }

    /// Look at the call that made the one looked at, or with `inner` the
    /// one it made.
    pub(in crate::window) fn select_debugged_call(&mut self, inner: bool) {
        let mut changes = Vec::new();
        self.on_stopped(|session, _| changes = session.select_beside(inner));
        if let Some(id) = self.host.debug.current {
            self.apply_debug(id, changes);
        }
    }

    /// Copy the calls the program is in, innermost first.
    pub(in crate::window) fn copy_call_stack(&mut self) {
        let mut calls = Vec::new();
        self.on_stopped(|session, _| {
            let frames = session.thread().map_or(&[][..], |thread| &thread.frames);
            calls = frames.iter().map(call_line).collect();
        });
        if !calls.is_empty() {
            self.copy_quietly(&calls.join("\n"));
            self.notify(DebugNotice::CopiedCalls(calls.len()));
        }
    }

    /// Let the program run back to the breakpoint before.
    pub(in crate::window) fn reverse_debugged(&mut self) {
        if self.debugger_can("supportsStepBack", "run backward") {
            self.on_stopped(|session, _| session.reverse());
        }
    }

    /// Stop the program where it is.
    pub(in crate::window) fn pause_debugged(&mut self) {
        self.on_debugged(|session, _| session.pause());
    }

    /// Run the call looked at again from its start.
    pub(in crate::window) fn restart_debugged_frame(&mut self) {
        if self.debugger_can("supportsRestartFrame", "run a call again") {
            self.on_stopped(|session, _| session.restart_frame());
        }
    }

    /// Run on to the cursor's line.
    pub(in crate::window) fn run_debugged_to_cursor(&mut self) {
        match self.debug_subject() {
            Some((path, line, _)) => {
                self.on_stopped(|session, breakpoints| session.run_to(&path, line, breakpoints));
            }
            None => self.notify(DebugNotice::NotDebuggable),
        }
    }

    /// `S-F5`: end the program looked at and those with it, or the build
    /// on the way to one.
    pub(in crate::window) fn stop_debugging(&mut self) {
        self.host.debug.restarting = None;
        if !self.host.debug.is_on() {
            self.notify(DebugNotice::NotDebugging);
            return;
        }
        self.end_debugging();
    }

    /// `C-S-F5`: build and start again what is debugged, or was last.
    pub(in crate::window) fn restart_debugging(&mut self) {
        let debug = &self.host.debug;
        let (root, _) = self.compile_context();
        let config = debug
            .alive()
            .next()
            .and(debug.begun.clone())
            .or_else(|| debug.building.as_ref().map(|it| it.config.clone()))
            .or_else(|| debug.last.get(&root).cloned());
        match config {
            Some(config) => self.begin_debugging(config),
            None => self.start_or_continue(),
        }
    }

    /// End every program debugged, those another started first.
    pub(super) fn end_debugging(&mut self) {
        self.host.debug.queued.clear();
        self.host.debug.cancel_build();
        let mut ids: Vec<(bool, SessionId)> = self
            .host
            .debug
            .alive()
            .map(|running| (running.parent.is_none(), running.session.id()))
            .collect();
        ids.sort_unstable();
        for (_, id) in ids {
            let changes = self
                .host
                .debug
                .running_mut(id)
                .map(|running| {
                    running.stopped = true;
                    running.session.stop(Instant::now())
                })
                .unwrap_or_default();
            self.apply_debug(id, changes);
        }
        // Only a build was under way: what follows it starts now.
        if !self.host.debug.is_on()
            && let Some(config) = self.host.debug.restarting.take()
        {
            self.begin_debugging(config);
        }
        self.dirty = true;
    }

    // --------------------------------------------------------------------
    // Breakpoints
    // --------------------------------------------------------------------

    /// `F9`: have the program stop at the cursor's line, or no more.
    pub(in crate::window) fn toggle_breakpoint(&mut self) {
        let Some((path, line, _)) = self.debug_subject() else {
            self.notify(DebugNotice::NotDebuggable);
            return;
        };
        self.host.debug.breakpoints.toggle(&path, line);
        self.breakpoints_changed(&path);
    }

    /// Tell the programs the breakpoints of `path`, and keep them.
    fn breakpoints_changed(&mut self, path: &Path) {
        let debug = &mut self.host.debug;
        for running in &mut debug.running {
            running.session.set_lines(path, &debug.breakpoints);
        }
        self.keep_breakpoints();
        self.dirty = true;
    }

    /// Tell the programs every breakpoint, after more than one changed.
    fn every_breakpoint_changed(&mut self, before: Vec<std::path::PathBuf>) {
        let now = self.host.debug.breakpoints.files();
        let mut files: Vec<_> = now.map(|(path, _)| path.to_path_buf()).collect();
        files.extend(before);
        files.sort();
        files.dedup();
        for path in files {
            self.breakpoints_changed(&path);
        }
        self.function_breakpoints_changed();
    }

    fn function_breakpoints_changed(&mut self) {
        let debug = &mut self.host.debug;
        for running in &mut debug.running {
            running.session.set_functions(&debug.breakpoints);
        }
        self.keep_breakpoints();
        self.dirty = true;
    }

    /// Turn every breakpoint off, or on where all are off.
    pub(in crate::window) fn toggle_all_breakpoints(&mut self) {
        self.host.debug.breakpoints.toggle_all();
        self.every_breakpoint_changed(Vec::new());
    }

    /// Take every breakpoint away.
    pub(in crate::window) fn remove_all_breakpoints(&mut self) {
        let files = self.host.debug.breakpoints.files();
        let before = files.map(|(path, _)| path.to_path_buf()).collect();
        self.host.debug.breakpoints.clear();
        self.every_breakpoint_changed(before);
    }

    /// Offer what the breakpoint at the cursor can be made to do; one is
    /// put there first where there is none.
    pub(in crate::window) fn edit_breakpoint(&mut self) {
        let Some((path, line, _)) = self.debug_subject() else {
            self.notify(DebugNotice::NotDebuggable);
            return;
        };
        self.edit_breakpoint_at(&path, line);
    }

    fn edit_breakpoint_at(&mut self, path: &Path, line: u32) {
        if self.host.debug.breakpoints.at(path, line).is_none() {
            self.host.debug.breakpoints.set(path, Breakpoint::at(line));
            self.breakpoints_changed(path);
        }
        let Some(breakpoint) = self.host.debug.breakpoints.at(path, line).cloned() else {
            return;
        };
        let said = |text: &Option<String>, none: &str| text.clone().unwrap_or(none.to_string());
        let edit = |edit| DebugChoice::Breakpoint(edit);
        let rows = [
            (
                "Condition…",
                said(
                    &breakpoint.condition,
                    "Stop only where an expression is true",
                ),
                DebugChoice::EditBreakpoint(BreakpointPart::Condition),
            ),
            (
                "Hit Count…",
                said(&breakpoint.hits, "Stop only from the nth time on"),
                DebugChoice::EditBreakpoint(BreakpointPart::Hits),
            ),
            (
                "Log Message…",
                said(&breakpoint.log, "Write this and go on; {name} is a value"),
                DebugChoice::EditBreakpoint(BreakpointPart::Log),
            ),
            (
                match breakpoint.disabled {
                    true => "Turn On",
                    false => "Turn Off",
                },
                String::new(),
                edit(BreakpointEdit::Toggle),
            ),
            ("Remove", String::new(), edit(BreakpointEdit::Remove)),
        ];
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let title = format!("Breakpoint at {name}:{line}");
        let mut listing = Listing::new("breakpoint", title).resume(Resume::Never);
        for (label, note, choice) in rows {
            let row = Row::new(RowKey(0), label).with_description(note);
            listing.push(Entry::new(row, WindowOutcome::Debug(choice)));
        }
        self.host.debug.editing = Some(Editing::Breakpoint(path.to_path_buf(), line));
        self.open_picker(Box::new(listing));
    }

    /// Ask what `part` of the breakpoint being edited is to say.
    fn ask_breakpoint_part(&mut self, part: BreakpointPart) {
        let Some(Editing::Breakpoint(path, line)) = &self.host.debug.editing else {
            return;
        };
        let Some(breakpoint) = self.host.debug.breakpoints.at(path, *line) else {
            return;
        };
        type Answer = fn(&str) -> Option<WindowOutcome>;
        let (title, placeholder, now, answer): (_, _, _, Answer) = match part {
            BreakpointPart::Condition => (
                "Stop only where this is true",
                "Expression, or nothing to always stop",
                &breakpoint.condition,
                |typed| part_typed(BreakpointPart::Condition, typed),
            ),
            BreakpointPart::Hits => (
                "Stop from this time on",
                "Number, or nothing to stop each time",
                &breakpoint.hits,
                |typed| part_typed(BreakpointPart::Hits, typed),
            ),
            BreakpointPart::Log => (
                "Write this and go on",
                "Message; {name} is a value. Nothing, to stop instead",
                &breakpoint.log,
                |typed| part_typed(BreakpointPart::Log, typed),
            ),
        };
        let initial = now.clone().unwrap_or_default();
        let typed = Typed::new("breakpoint-part", title, answer).placeholder(placeholder);
        self.open_typed(typed, &initial);
    }

    /// Do `edit` to the breakpoint being edited.
    fn change_breakpoint(&mut self, edit: BreakpointEdit) {
        let Some(Editing::Breakpoint(path, line)) = self.host.debug.editing.take() else {
            return;
        };
        let breakpoints = &mut self.host.debug.breakpoints;
        match edit {
            BreakpointEdit::Part(part, text) => {
                let Some(mut breakpoint) = breakpoints.at(&path, line).cloned() else {
                    return;
                };
                let text = Some(text.trim().to_string()).filter(|text| !text.is_empty());
                match part {
                    BreakpointPart::Condition => breakpoint.condition = text,
                    BreakpointPart::Hits => breakpoint.hits = text,
                    BreakpointPart::Log => breakpoint.log = text,
                }
                breakpoints.set(&path, breakpoint);
            }
            BreakpointEdit::Remove => {
                breakpoints.remove(&path, line);
            }
            BreakpointEdit::Toggle => breakpoints.toggle_enabled(&path, line),
        }
        self.breakpoints_changed(&path);
    }

    /// Ask for a function to stop at.
    pub(in crate::window) fn ask_function_breakpoint(&mut self) {
        let typed = Typed::new("function-breakpoint", "Stop at a function", |name| {
            let name = name.trim();
            let choice = DebugChoice::AddFunction(name.to_string());
            (!name.is_empty()).then_some(WindowOutcome::Debug(choice))
        })
        .placeholder("Function name");
        self.open_typed(typed, "");
    }

    /// Offer the kinds of exception the program's debugger stops at.
    pub(in crate::window) fn choose_exceptions(&mut self) {
        let Some(session) = self.host.debug.session() else {
            self.notify(DebugNotice::NotDebugging);
            return;
        };
        let filters = session.exception_filters();
        if filters.is_empty() {
            self.notify(DebugNotice::NotAble("stop at exceptions"));
            return;
        }
        let chosen = self.chosen_exceptions();
        let title = "Exceptions to stop at";
        let mut listing = Listing::new("exceptions", title).resume(Resume::Never);
        for filter in filters {
            let note = match chosen.contains(&filter.id) {
                true => CHOSEN,
                false => "",
            };
            let row = Row::new(RowKey(0), filter.label).with_description(note);
            let choice = DebugChoice::Exception(filter.id);
            listing.push(Entry::new(row, WindowOutcome::Debug(choice)));
        }
        self.open_picker(Box::new(listing));
    }

    /// The kinds of exception the program looked at stops at.
    pub(in crate::window) fn chosen_exceptions(&self) -> Vec<String> {
        let debug = &self.host.debug;
        let Some(session) = debug.session() else {
            return Vec::new();
        };
        match debug.breakpoints.exceptions(&session.target().adapter) {
            Some(chosen) => chosen.to_vec(),
            None => {
                let filters = session.exception_filters().into_iter();
                filters
                    .filter(|filter| filter.default)
                    .map(|filter| filter.id)
                    .collect()
            }
        }
    }

    /// Stop at the kind of exception `id`, or no more.
    fn toggle_exception(&mut self, id: &str) {
        let mut chosen = self.chosen_exceptions();
        match chosen.iter().position(|it| it == id) {
            Some(at) => {
                chosen.remove(at);
            }
            None => chosen.push(id.to_string()),
        }
        let debug = &mut self.host.debug;
        let Some(adapter) = debug.session().map(|it| it.target().adapter.clone()) else {
            return;
        };
        debug.breakpoints.set_exceptions(&adapter, chosen);
        for running in &mut debug.running {
            running.session.set_exceptions(&debug.breakpoints);
        }
        self.keep_breakpoints();
    }

    /// Stop when what the name at the cursor holds changes.
    pub(in crate::window) fn stop_when_value_changes(&mut self, tab: TabId) {
        let expression = self.with_text(tab, |text| text.expression_here());
        let Some(expression) = expression.flatten() else {
            return;
        };
        let rows = self.host.debug.session().map(Session::variable_rows);
        let known = rows.into_iter().flatten().find_map(|row| match row.what {
            RowKind::Variable(variable, holder) => {
                let written = variable.evaluate.as_ref().unwrap_or(&variable.name);
                (*written == expression).then_some((holder, variable))
            }
            RowKind::Failed(_) | RowKind::More(..) | RowKind::Reading | RowKind::Scope(_) => None,
        });
        let (holder, variable) = known.unwrap_or_else(|| {
            let variable = Variable {
                name: expression,
                ..Variable::default()
            };
            (0, variable)
        });
        self.stop_at_change(holder, &variable);
    }

    /// Stop when `variable`, a part of `holder`, changes.
    fn stop_at_change(&mut self, holder: i64, variable: &Variable) {
        if self.debugger_can("supportsDataBreakpoints", "stop when a value changes") {
            self.on_stopped(|session, _| session.stop_at_change(holder, variable));
        }
    }

    // --------------------------------------------------------------------
    // Values
    // --------------------------------------------------------------------

    /// Show what the name at the cursor holds, or what the language server
    /// says of it where it holds nothing.
    pub(in crate::window) fn show_value(&mut self, tab: TabId) {
        let expression = self.with_text(tab, |text| text.expression_here());
        let Some(expression) = expression.flatten() else {
            return;
        };
        if !self.host.debug.is_stopped() {
            self.notify(DebugNotice::NotStopped);
            return;
        }
        self.ask_debugged(Asked::Value(ShownIn::Card(tab), expression.clone()), |it| {
            it.evaluate(&expression, "hover")
        });
    }

    /// Show what `expression`, the name the pointer rests on in the tab
    /// `tab`, holds: nothing where the program is going on or knows no such
    /// name, since resting the pointer asked for nothing.
    pub(in crate::window) fn show_pointed_value(&mut self, tab: TabId, expression: String) {
        if self.host.debug.is_stopped() {
            let asked = Asked::Value(ShownIn::Pointer(tab), expression.clone());
            self.ask_debugged(asked, |it| it.evaluate(&expression, "hover"));
        }
    }

    /// Ask what is typed in the Debug Console of the program.
    pub(in crate::window) fn evaluate_in_console(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        self.host.debug.console.say(LineKind::Typed, line);
        let Some(session) = self.host.debug.session() else {
            let said = "Nothing is being debugged";
            self.host.debug.console.say(LineKind::Error, said);
            return;
        };
        let commands = COMMAND_CONSOLES.contains(&session.target().adapter.as_str());
        let (expression, context) = match (line.strip_prefix(COMMAND_MARK), commands) {
            (Some(command), _) => (command.trim(), "repl"),
            (None, true) => (line, "watch"),
            (None, false) => (line, "repl"),
        };
        let asked = Asked::Value(ShownIn::Console, expression.to_string());
        self.ask_debugged(asked, |session| session.evaluate(expression, context));
    }

    /// Finish what is typed in the Debug Console, `typed`: by the debugger
    /// where it can, else by the names of the variables here.
    pub(in crate::window) fn complete_in_console(&mut self, typed: &str) {
        let Some(session) = self.host.debug.session() else {
            return;
        };
        let command = typed.strip_prefix(COMMAND_MARK).map(str::trim_start);
        // CodeLLDB finishes its own commands alone.
        let by_debugger = session.can("supportsCompletionsRequest")
            && (command.is_some() || session.target().adapter != COMMAND_COMPLETER);
        if by_debugger {
            let text = command.unwrap_or(typed).to_string();
            let asked = Asked::Completions(typed.to_string());
            self.ask_debugged(asked, |session| session.complete(&text));
            return;
        }
        let locals = session.locals().into_iter();
        let names = locals.map(|(name, _)| Completion {
            text: name.to_string(),
            ..Completion::default()
        });
        self.offer_completions(typed, names.collect());
    }

    /// Finish `typed` as far as the `ways` to go on with it agree, and list
    /// them where they do not.
    fn offer_completions(&mut self, typed: &str, ways: Vec<Completion>) {
        let marked = typed.strip_prefix(COMMAND_MARK).map(str::trim_start);
        let text = marked.unwrap_or(typed);
        let mark = &typed[..typed.len() - text.len()];
        let (finished, offered) = completed(text, &ways);
        if finished == text && offered.len() > 1 {
            let console = &mut self.host.debug.console;
            console.say(LineKind::Aside, &offered.join("  "));
        }
        let finished = format!("{mark}{finished}");
        self.finish_in_console(typed, finished);
        self.dirty = true;
    }

    /// Put a question to the program looked at, its answer being for
    /// `asked`.
    fn ask_debugged(&mut self, asked: Asked, ask: impl FnOnce(&mut Session) -> Option<u64>) {
        let debug = &mut self.host.debug;
        let sent = debug
            .session_mut()
            .and_then(|session| Some((session.id(), ask(session)?)));
        match sent {
            Some(token) => {
                debug.asked.insert(token, asked);
            }
            None => self.notify(DebugNotice::NotDebugging),
        }
        self.dirty = true;
    }

    /// Take the answer to a question put for `asked`.
    pub(super) fn take_debug_answer(&mut self, asked: Asked, result: Result<Value, String>) {
        match (asked, result) {
            (Asked::Value(shown, expression), Ok(body)) => {
                let value = protocol::evaluated(&expression, &body);
                let head = match shown {
                    ShownIn::Card(_) | ShownIn::Pointer(_) => described(&value),
                    ShownIn::Console => value.value.trim_end().to_string(),
                };
                if value.reference == 0 {
                    self.show_answer(shown, &expression, &head);
                    self.read_after(shown);
                    return;
                }
                let parts = json!({ "variablesReference": value.reference });
                self.ask_debugged(Asked::Parts(shown, expression, head), |session| {
                    session.ask("variables", parts)
                });
            }
            (Asked::Value(ShownIn::Card(tab), _), Err(_)) => {
                // No value of the program's: a type, a function, a word.
                let asked = self.with_text(tab, TextEditor::ask_hover);
                if let Some(outcome) = asked {
                    self.act_on_editor_outcome(tab, outcome);
                }
            }
            (Asked::Value(ShownIn::Pointer(_), _), Err(_)) => {}
            (Asked::Value(ShownIn::Console, _), Err(why)) => {
                self.host.debug.console.say(LineKind::Error, &why);
            }
            (Asked::Parts(shown, expression, head), result) => {
                let parts = result.map(|body| protocol::variables(&body));
                let said = with_parts(&head, &parts.unwrap_or_default());
                self.show_answer(shown, &expression, &said);
                self.read_after(shown);
            }
            (Asked::Calls, Ok(body)) => self.offer_calls(protocol::destinations(&body)),
            (Asked::Completions(typed), Ok(body)) => {
                self.offer_completions(&typed, protocol::completions(&body));
            }
            (Asked::Completions(_), Err(_)) => {}
            (Asked::Source(name, line), Ok(body)) => {
                let text = body.get("content").and_then(Value::as_str);
                let lines = text.unwrap_or_default().lines().map(str::to_string);
                self.show_debug_lines(&name, lines.collect(), line as usize);
            }
            (Asked::Instructions(name, at, _), Ok(body)) => {
                let instructions = protocol::instructions(&body);
                let here = instructions.iter().position(|it| is_same(&it.address, &at));
                let lines = instructions
                    .iter()
                    .enumerate()
                    .map(|(index, it)| {
                        let before = index.checked_sub(1).map(|at| &instructions[at]);
                        let entered = before.is_none_or(|before| before.symbol != it.symbol);
                        instruction_line(it, Some(index) == here, entered)
                    })
                    .collect();
                let title = format!("Disassembly of {name}");
                self.show_debug_lines(&title, lines, here.map_or(1, |here| here + 1));
            }
            (Asked::Instructions(name, at, true), Err(_)) => self.ask_instructions(name, at, false),
            (Asked::Address(name), result) => {
                let at = result.ok().and_then(|body| {
                    let at = body.get("memoryReference")?.as_str()?;
                    Some(at.to_string())
                });
                match at {
                    Some(at) => self.read_memory(name, &at),
                    None => self.notify(DebugNotice::NotAble("say where this is in memory")),
                }
            }
            (Asked::Memory(name), Ok(body)) => {
                let text = |name: &str| body.get(name).and_then(Value::as_str);
                let bytes = decoded(text("data").unwrap_or_default());
                let lines = memory_lines(text("address").unwrap_or_default(), &bytes);
                self.show_debug_lines(&format!("Memory of {name}"), lines, 1);
            }
            (
                Asked::Calls | Asked::Source(..) | Asked::Instructions(..) | Asked::Memory(_),
                Err(why),
            ) => {
                self.notify(DebugNotice::Refused(why));
            }
        }
    }

    /// Read the variables again after what was typed in the console, which
    /// may have changed them.
    fn read_after(&mut self, shown: ShownIn) {
        if shown == ShownIn::Console
            && let Some(session) = self.host.debug.session_mut()
        {
            session.read_again();
        }
    }

    fn show_answer(&mut self, shown: ShownIn, expression: &str, said: &str) {
        match shown {
            ShownIn::Card(tab) => {
                self.with_text(tab, |text| text.show_value(said.to_string()));
            }
            ShownIn::Console => self.host.debug.console.say(LineKind::Result, said),
            ShownIn::Pointer(tab) => {
                self.with_text(tab, |text| {
                    text.show_pointed_value(expression, said.to_string())
                });
            }
        }
        self.dirty = true;
    }

    /// Run `act` on the text editor of `tab`.
    fn with_text<R>(&mut self, tab: TabId, act: impl FnOnce(&mut TextEditor) -> R) -> Option<R> {
        self.open_tabs.page_mut(&tab)?.page.with_kind_mut(act)
    }

    /// Show `lines` in a page of their own called `title`, the cursor on
    /// `line` (from 1).
    fn show_debug_lines(&mut self, title: &str, lines: Vec<String>, line: usize) {
        let mut list = ListEditor::new(title, "", lines);
        list.go_to_line(line);
        self.focus_main_area();
        self.show_editor(EditorKind::List, Box::new(list));
    }

    /// Ask the debugger for the text of `frame`'s source, which is no file.
    pub(super) fn read_debugged_source(&mut self, frame: &Frame) {
        let asked = Asked::Source(frame.source.name.clone(), frame.line);
        let reference = frame.source.reference;
        self.ask_debugged(asked, |session| {
            let source = json!({ "sourceReference": reference });
            let arguments = json!({ "source": source, "sourceReference": reference });
            session.ask("source", arguments)
        });
    }

    /// Show the instructions the call looked at is made of.
    pub(in crate::window) fn show_disassembly(&mut self) {
        if !self.debugger_can("supportsDisassembleRequest", "show instructions") {
            return;
        }
        let frame = self.host.debug.session().and_then(Session::frame);
        let at = frame.and_then(|frame| Some((frame.name.clone(), frame.instruction.clone()?)));
        match at {
            Some((name, at)) => self.ask_instructions(name, at, true),
            None => self.notify(DebugNotice::NotStopped),
        }
    }

    fn ask_instructions(&mut self, name: String, at: String, before: bool) {
        let offset = if before { -INSTRUCTIONS_BEFORE } else { 0 };
        let arguments = json!({
            "memoryReference": at, "instructionOffset": offset,
            "instructionCount": INSTRUCTIONS, "resolveSymbols": true,
        });
        self.ask_debugged(Asked::Instructions(name, at, before), |session| {
            session.ask("disassemble", arguments)
        });
    }

    /// Show the memory `variable` is at.
    fn show_memory(&mut self, variable: &Variable) {
        if !self.debugger_can("supportsReadMemoryRequest", "show memory") {
            return;
        }
        let name = variable.name.clone();
        match &variable.memory {
            Some(at) => self.read_memory(name, at),
            // GDB says where a pointer points, and of the rest nothing
            // until asked for a pointer to it.
            None => {
                let read = variable.evaluate.as_ref().unwrap_or(&variable.name);
                let pointer = format!("&({read})");
                self.ask_debugged(Asked::Address(name), |session| {
                    session.evaluate(&pointer, "watch")
                });
            }
        }
    }

    /// Read the memory at `at`, where the variable `name` is.
    fn read_memory(&mut self, name: String, at: &str) {
        let arguments = json!({ "memoryReference": at, "count": MEMORY_BYTES });
        self.ask_debugged(Asked::Memory(name), |session| {
            session.ask("readMemory", arguments)
        });
    }

    /// Ask for an expression to watch, starting from the one at the cursor.
    pub(in crate::window) fn ask_watch(&mut self, focused: TabId) {
        let here = self.with_text(focused, |text| text.expression_here());
        let typed = Typed::new("debug-watch", "Watch an expression", |typed| {
            let typed = typed.trim();
            let choice = DebugChoice::AddWatch(typed.to_string());
            (!typed.is_empty()).then_some(WindowOutcome::Debug(choice))
        })
        .placeholder("Expression");
        self.open_typed(typed, &here.flatten().unwrap_or_default());
    }

    /// Watch `expression`.
    fn add_watch(&mut self, expression: &str) {
        let mut watches = self.host.debug.watches.clone();
        if !watches.iter().any(|watch| watch == expression) {
            watches.push(expression.to_string());
            self.host.debug.set_watches(watches);
        }
    }

    /// Ask what is to be watched in place of `expression`.
    fn ask_other_watch(&mut self, expression: String) {
        let typed = Typed::new("debug-watch", "Change the expression", |typed| {
            let typed = typed.trim();
            let choice = DebugChoice::ReplaceWatch(typed.to_string());
            (!typed.is_empty()).then_some(WindowOutcome::Debug(choice))
        })
        .placeholder("Expression");
        self.host.debug.editing = Some(Editing::Watch(expression.clone()));
        self.open_typed(typed, &expression);
    }

    /// Watch `expression` in place of the one asked about.
    fn replace_watch(&mut self, expression: String) {
        let Some(Editing::Watch(before)) = self.host.debug.editing.take() else {
            return;
        };
        let mut watches = self.host.debug.watches.clone();
        if watches.contains(&expression) {
            return;
        }
        if let Some(watch) = watches.iter_mut().find(|watch| **watch == before) {
            *watch = expression;
            self.host.debug.set_watches(watches);
        }
    }

    /// Ask what `variable`, a part of `holder`, is to hold.
    fn ask_value(&mut self, holder: i64, variable: Variable) {
        if !self.host.debug.is_stopped() {
            self.notify(DebugNotice::NotStopped);
            return;
        }
        let typed = Typed::new("debug-value", format!("Set {}", variable.name), |typed| {
            let choice = DebugChoice::SetValue(typed.to_string());
            Some(WindowOutcome::Debug(choice))
        })
        .placeholder("New value");
        let initial = variable.value.clone();
        self.host.debug.editing = Some(Editing::Value(holder, Box::new(variable)));
        self.open_typed(typed, &initial);
    }

    fn set_value(&mut self, value: &str) {
        let Some(Editing::Value(holder, variable)) = self.host.debug.editing.take() else {
            return;
        };
        let mut set = false;
        self.on_stopped(|session, _| set = session.set_variable(holder, &variable, value));
        if !set && self.host.debug.is_stopped() {
            self.notify(DebugNotice::Unchangeable(variable.name));
        }
    }

    // --------------------------------------------------------------------
    // Answers and requests
    // --------------------------------------------------------------------

    /// Do what a list or a question about debugging was answered with.
    pub(in crate::window) fn carry_out_debug(&mut self, choice: DebugChoice) {
        match choice {
            DebugChoice::AddFunction(name) => {
                self.host.debug.breakpoints.add_function(&name);
                self.function_breakpoints_changed();
            }
            DebugChoice::AddWatch(expression) => self.add_watch(&expression),
            DebugChoice::AskCommandLine => self.ask_debug_command_line(),
            DebugChoice::AskProcess => self.attach_to_process(),
            DebugChoice::Attach(pid, name) => self.attach_to(pid, &name),
            DebugChoice::Breakpoint(edit) => self.change_breakpoint(edit),
            DebugChoice::CommandLine(line) => self.debug_command_line(&line),
            DebugChoice::Config(index) => self.debug_choice(index),
            DebugChoice::EditBreakpoint(part) => self.ask_breakpoint_part(part),
            DebugChoice::Exception(id) => self.toggle_exception(&id),
            DebugChoice::Install(id) => self.install_debugger(id),
            DebugChoice::ReplaceWatch(expression) => self.replace_watch(expression),
            DebugChoice::SetValue(value) => self.set_value(&value),
            DebugChoice::StepInto(id) => self.on_stopped(|session, _| session.step_into(id)),
            DebugChoice::WriteFile => self.edit_debug_file(),
        }
    }

    /// Do what the Debug sidebar asked.
    pub(in crate::window) fn carry_out_debug_request(&mut self, request: DebugRequest) {
        match request {
            DebugRequest::AskWatch => {
                let main = self.layout().main_return();
                self.ask_watch(main);
            }
            DebugRequest::Copy(text) => self.copy_quietly(&text),
            DebugRequest::EditBreakpoint(path, line) => self.edit_breakpoint_at(&path, line),
            DebugRequest::EditValue(holder, variable) => self.ask_value(holder, *variable),
            DebugRequest::EditWatch(expression) => self.ask_other_watch(expression),
            DebugRequest::ForgetChange(name) => {
                self.on_debugged(|session, _| session.forget_change(&name));
            }
            DebugRequest::Frame(id) => {
                let mut changes = Vec::new();
                self.on_debugged(|session, _| changes = session.select_frame(id));
                if let Some(id) = self.host.debug.current {
                    self.apply_debug(id, changes);
                }
            }
            DebugRequest::Memory(variable) => self.show_memory(&variable),
            DebugRequest::MoreFrames => self.on_debugged(|session, _| session.more_frames()),
            DebugRequest::MoreParts(path) => self.on_debugged(|it, _| it.more_parts(&path)),
            DebugRequest::OpenBreakpoint(path, line) => {
                self.focus_main_area();
                self.open_path_editor(OpenTarget::at_line(path, line as usize));
            }
            DebugRequest::Program(id) => {
                self.host.debug.current = Some(id);
                self.host.debug.revision += 1;
                let frame = self.host.debug.session().and_then(Session::frame).cloned();
                if let Some(frame) = frame {
                    self.show_debugged_frame(id, &frame);
                }
            }
            DebugRequest::RemoveBreakpoint(path, line) => {
                self.host.debug.breakpoints.remove(&path, line);
                self.breakpoints_changed(&path);
            }
            DebugRequest::RemoveFunction(name) => {
                self.host.debug.breakpoints.remove_function(&name);
                self.function_breakpoints_changed();
            }
            DebugRequest::RemoveWatch(expression) => {
                let mut watches = self.host.debug.watches.clone();
                watches.retain(|watch| *watch != expression);
                self.host.debug.set_watches(watches);
            }
            DebugRequest::Run(command) => {
                let focused = self.layout().focused();
                self.run_command(command, focused);
            }
            DebugRequest::StopAtChange(holder, variable) => {
                self.stop_at_change(holder, &variable);
            }
            DebugRequest::Thread(id) => self.on_debugged(|it, _| it.select_thread(id)),
            DebugRequest::ToggleBreakpoint(path, line) => {
                self.host.debug.breakpoints.toggle_enabled(&path, line);
                self.breakpoints_changed(&path);
            }
            DebugRequest::ToggleException(id) => self.toggle_exception(&id),
            DebugRequest::ToggleFunction(name) => {
                self.host.debug.breakpoints.toggle_function(&name);
                self.function_breakpoints_changed();
            }
            DebugRequest::ToggleVariable(path) => self.on_debugged(|it, _| it.toggle(&path)),
            DebugRequest::Watch(expression) => self.add_watch(&expression),
        }
        self.dirty = true;
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What `typed` for `part` of a breakpoint asks.
fn part_typed(part: BreakpointPart, typed: &str) -> Option<WindowOutcome> {
    let edit = BreakpointEdit::Part(part, typed.to_string());
    Some(WindowOutcome::Debug(DebugChoice::Breakpoint(edit)))
}

/// `frame` as a line to be read elsewhere: its name, and where it is.
fn call_line(frame: &Frame) -> String {
    match &frame.source.path {
        Some(path) => format!("{} ({}:{})", frame.name, path.display(), frame.line),
        None => frame.name.clone(),
    }
}

/// `typed` as far as the `ways` to go on with it agree, and what each way
/// puts there. A way that does not say what it takes the place of finishes
/// the name typed last.
fn completed(typed: &str, ways: &[Completion]) -> (String, Vec<String>) {
    let chars: Vec<char> = typed.chars().collect();
    let is_name = |c: &char| c.is_alphanumeric() || *c == '_';
    let named = chars.iter().rev().take_while(|c| is_name(c)).count();
    let offers = ways.iter().filter_map(|way| {
        let start = match (way.start, way.length) {
            (Some(start), _) => start,
            (None, 0) => chars.len() - named,
            (None, length) => chars.len().saturating_sub(length),
        };
        let (kept, replaced) = chars.split_at_checked(start)?;
        let replaced: String = replaced.iter().collect();
        // Some offer more than fits; what is typed is never taken back.
        way.text.starts_with(&replaced).then(|| {
            let whole: String = kept.iter().collect();
            (format!("{whole}{}", way.text), way.text.clone())
        })
    });
    let (wholes, offered): (Vec<String>, Vec<String>) = offers.unzip();
    let agreed = wholes
        .iter()
        .skip(1)
        .fold(wholes.first().cloned(), |so_far, next| {
            let so_far = so_far?;
            let same = so_far.chars().zip(next.chars()).take_while(|(a, b)| a == b);
            Some(same.map(|(a, _)| a).collect())
        });
    (agreed.unwrap_or_else(|| typed.to_string()), offered)
}

/// `variable` as a card says it: its name, type and value.
fn described(variable: &Variable) -> String {
    let Variable {
        kind, name, value, ..
    } = variable;
    let kind = match kind.is_empty() {
        true => String::new(),
        false => format!(": {kind}"),
    };
    format!("{name}{kind} = {}", value.trim_end())
}

/// `head` with the first of `parts` under it.
fn with_parts(head: &str, parts: &[Variable]) -> String {
    let mut said = head.to_string();
    for part in parts.iter().take(MAX_SHOWN_PARTS) {
        said.push_str(&format!("\n  {} = {}", part.name, part.value));
    }
    if parts.len() > MAX_SHOWN_PARTS {
        said.push_str("\n  \u{2026}");
    }
    said
}

/// Whether two addresses are the same, however each is written.
fn is_same(one: &str, other: &str) -> bool {
    let read = |text: &str| match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    };
    one == other || (read(one).is_some() && read(one) == read(other))
}

/// `instruction` as a line, marked where the program is `here`, and naming
/// the function it is in where that is `entered` at it.
fn instruction_line(instruction: &Instruction, here: bool, entered: bool) -> String {
    let mark = if here { '\u{25b6}' } else { ' ' };
    let Instruction {
        address,
        bytes,
        symbol,
        text,
        ..
    } = instruction;
    let symbol = symbol.as_deref().filter(|_| entered);
    let symbol = symbol.map(|it| format!("  <{it}>"));
    let symbol = symbol.unwrap_or_default();
    format!("{mark} {address}  {bytes:<24}  {text}{symbol}")
}

/// `bytes`, from `address` on, as hex and characters.
fn memory_lines(address: &str, bytes: &[u8]) -> Vec<String> {
    let hex = address.strip_prefix("0x").unwrap_or(address);
    let start = u64::from_str_radix(hex, 16).unwrap_or(0);
    let lines = bytes.chunks(MEMORY_LINE_BYTES).enumerate();
    lines
        .map(|(index, chunk)| {
            let at = start.wrapping_add((index * MEMORY_LINE_BYTES) as u64);
            let hex: Vec<String> = chunk.iter().map(|byte| format!("{byte:02x}")).collect();
            let shown: String = chunk
                .iter()
                .map(|byte| match byte {
                    b' '..=b'~' => char::from(*byte),
                    _ => '.',
                })
                .collect();
            let width = MEMORY_LINE_BYTES * 3;
            format!("{at:#018x}  {:<width$} {shown}", hex.join(" "))
        })
        .collect()
}

/// The bytes `text` spells in base 64, up to where it is none.
fn decoded(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let (mut bytes, mut held, mut bits) = (Vec::new(), 0u32, 0);
    for digit in text.bytes().map_while(value) {
        held = (held << 6) | u32::from(digit);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    bytes
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_memory_reads_as_hex_and_characters_from_its_address() {
        let bytes = decoded("SGVsbG8sIFdvcmxkIQAB/w==");
        assert_eq!(&bytes[..13], b"Hello, World!");
        assert_eq!(bytes[13..], [0, 1, 255]);
        let mut more = bytes;
        more.push(b'z');
        let lines = memory_lines("0x10", &more);
        assert_eq!(
            lines[0],
            "0x0000000000000010  48 65 6c 6c 6f 2c 20 57 6f 72 6c 64 21 00 01 ff  Hello, World!..."
        );
        assert!(lines[1].starts_with("0x0000000000000020  7a "));
    }

    #[test]
    fn test_what_is_typed_is_finished_as_far_as_the_ways_agree() {
        let named = |text: &str| Completion {
            text: text.to_string(),
            ..Completion::default()
        };
        let ways = [named("total"), named("totals"), named("point")];
        let (finished, offered) = completed("1 + to", &ways);
        assert_eq!(finished, "1 + total");
        assert_eq!(offered, ["total", "totals"]);
        assert_eq!(completed("zz", &ways).0, "zz", "nothing fits");
        // One that says what it takes the place of.
        let way = Completion {
            length: 2,
            start: Some(6),
            text: "xs".to_string(),
        };
        assert_eq!(completed("point.x", &[way]).0, "point.xs");
    }

    #[test]
    fn test_an_address_is_found_however_it_is_padded() {
        assert!(is_same("0x000000401136", "0x401136"));
        assert!(!is_same("0x401137", "0x401136"));
        assert!(!is_same("main", "other"));
    }
}
