//! What the Debug sidebar shows, gathered from the program looked at and
//! what is kept for every program.

use std::collections::HashMap;

use winter_dap::session::Session;
use winter_model::input::KeyContext;

use super::why_stopped;
use crate::window::App;
use crate::window::commands::{command_label, palette_hint};
use crate::window::panels::views::debug::{
    BreakpointShown, ChangeShown, DebugShown, ProgramShown, ThreadShown,
};
use crate::window::tabbar::with_keys;

// ========================================================================
// Constants
// ========================================================================

/// The commands the sidebar has buttons for.
const BUTTONS: [&str; 7] = [
    "pause_program",
    "restart_debugging",
    "start_or_continue",
    "step_into",
    "step_out",
    "step_over",
    "stop_debugging",
];

/// What the status bar says of a program that is not stopped, and of a
/// click there.
const RUNNING: &str = "running";
const CLICK_NOTE: &str = "Click to show the Debug sidebar";

/// What the debugger's commands are headed by in the palette.
const COMMAND_GROUP: &str = "Debug: ";

/// What has the keys where the debugger's are pressed.
const EDITOR_FOCUS: &str = "editor";

// ========================================================================
// Data Structures
// ========================================================================

/// How the program looked at stands, for the status bar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct DebugStanding {
    pub(in crate::window) name: String,
    pub(in crate::window) stopped: bool,
    /// Why it is stopped, or that it runs.
    why: String,
}

// ========================================================================
// DebugStanding Implementations
// ========================================================================

impl DebugStanding {
    /// What the status bar says of it under the pointer.
    pub(in crate::window) fn tooltip(&self) -> String {
        format!("Debugging {}: {}\n{CLICK_NOTE}", self.name, self.why)
    }
}

// ========================================================================
// App: the Debug sidebar
// ========================================================================

impl App {
    /// What the Debug sidebar shows now.
    pub(in crate::window) fn debug_shown(&self) -> DebugShown {
        let debug = &self.host.debug;
        let session = debug.session();
        let chosen = self.chosen_exceptions();
        let filters = session.map(Session::exception_filters).unwrap_or_default();
        let files = debug.breakpoints.files();
        let breakpoints = files.flat_map(|(path, breakpoints)| {
            breakpoints.iter().map(move |breakpoint| BreakpointShown {
                line: breakpoint.line,
                look: debug.look_of(path, breakpoint),
                note: debug.note_of(path, breakpoint),
                path: path.to_path_buf(),
            })
        });
        let functions = debug.breakpoints.functions().iter();
        let sessions = debug.sessions().into_iter();
        let changes = session.map(Session::data_stops).unwrap_or_default();
        let exception = session.and_then(Session::exception);
        let stop = session
            .and_then(Session::thread)
            .and_then(|thread| thread.stopped.as_ref());
        DebugShown {
            breakpoints: breakpoints.collect(),
            building: debug.is_building(),
            changes: changes
                .iter()
                .map(|stop| ChangeShown {
                    message: stop.placed.message.clone(),
                    name: stop.name.clone(),
                    verified: stop.placed.verified,
                })
                .collect(),
            exceptions: filters
                .into_iter()
                .map(|filter| {
                    let on = chosen.contains(&filter.id);
                    (filter.id, filter.label, on)
                })
                .collect(),
            functions: functions
                .map(|function| (function.name.clone(), !function.disabled))
                .collect(),
            phase: session.map(Session::phase),
            programs: sessions
                .map(|(session, current)| ProgramShown {
                    current,
                    id: session.id(),
                    name: session.target().name.clone(),
                    stopped: session.phase() == winter_dap::session::Phase::Stopped,
                })
                .collect(),
            threads: session.map(threads_of).unwrap_or_default(),
            tips: self.debug_tips(),
            variables: session.map(Session::variable_rows).unwrap_or_default(),
            watches: match session {
                Some(session) => session.watch_rows(),
                None => debug.idle_watch_rows(),
            },
            why: match (stop, exception) {
                (Some(_), Some(exception)) => Some(exception.said()),
                (stop, _) => stop.map(why_stopped),
            },
            why_more: exception.and_then(|exception| exception.trace.clone()),
        }
    }

    /// How the program looked at stands, while one is debugged.
    pub(in crate::window) fn debug_standing(&self) -> Option<DebugStanding> {
        let session = self.host.debug.session()?;
        let stop = session.thread().and_then(|thread| thread.stopped.as_ref());
        let stopped = self.host.debug.is_stopped();
        let why = match (stop.filter(|_| stopped), session.exception()) {
            (Some(_), Some(exception)) => exception.said(),
            (Some(stop), None) => why_stopped(stop),
            (None, _) => RUNNING.to_string(),
        };
        Some(DebugStanding {
            name: session.target().name.clone(),
            stopped,
            why,
        })
    }

    /// What each button says under the pointer: what it does, and its key.
    fn debug_tips(&self) -> HashMap<&'static str, String> {
        let tip = |command| {
            let title = command_label(command).unwrap_or(command);
            let title = title.strip_prefix(COMMAND_GROUP).unwrap_or(title);
            // Pausing is for a program that runs; the rest are at their
            // most when it is stopped.
            let context = KeyContext {
                debugging: true,
                focus: EDITOR_FOCUS.to_string(),
                paused: command != "pause_program",
                ..KeyContext::default()
            };
            let keys = palette_hint(&self.keymap, &self.when_keys, &context, command);
            with_keys(title, &keys)
        };
        BUTTONS.map(|command| (command, tip(command))).into()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The threads of `session`, each with its calls as far as they were read.
fn threads_of(session: &Session) -> Vec<ThreadShown> {
    let looked_at = session.thread().map(|thread| thread.thread.id);
    let frame = session.frame().map(|frame| frame.id);
    let threads = session.threads().iter();
    threads
        .map(|thread| {
            let current = looked_at == Some(thread.thread.id);
            ThreadShown {
                current,
                frame: frame.filter(|_| current),
                frames: thread.frames.clone(),
                id: thread.thread.id,
                more: thread.more,
                name: thread.thread.name.clone(),
                stopped: thread.stopped.is_some(),
            }
        })
        .collect()
}
