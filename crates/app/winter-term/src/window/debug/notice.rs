//! What the window says of debugging, its wording and severity decided here.

use winter_dap::adapters::INSTALL_COMMAND_TITLE;
use winter_dap::launch::PROJECT_DEBUG;
use winter_model::editor::Notice;

use crate::window::notice::sourced;

// ========================================================================
// Constants
// ========================================================================

/// What the notices are said to come from.
const SOURCE: &str = "Debug";

// ========================================================================
// Data Structures
// ========================================================================

/// One message about debugging.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum DebugNotice {
    /// The breakpoints could not be kept, with the system's error.
    BreakpointsNotKept(String),
    /// The build before debugging failed, by the name of what it builds.
    BuildFailed(String),
    /// The program could not be debugged, and why.
    Failed(String),
    /// A debugger is being installed, by its name.
    Installing(String),
    /// The program's debugger does not do this, by what it is called.
    NotAble(&'static str),
    /// The calls the program is in were copied, by how many.
    CopiedCalls(usize),
    /// Nothing is being debugged.
    NotDebugging,
    /// The tab in front is no file a debugger reads.
    NotDebuggable,
    /// The program is not stopped.
    NotStopped,
    /// No program of this name runs.
    NoProcess(String),
    /// The call shown has no source file, by its name.
    NoSource(String),
    /// No test is at the cursor.
    NoTest,
    /// The project's list could not be read, and why.
    ProjectFile(String),
    /// Something asked of the program could not be done, and why.
    Refused(String),
    /// The program runs already.
    Running,
    /// The value cannot be changed, by the variable's name.
    Unchangeable(String),
    /// The program is still being built or started.
    Underway,
}

// ========================================================================
// DebugNotice Implementations
// ========================================================================

impl From<DebugNotice> for Notice {
    fn from(notice: DebugNotice) -> Self {
        use DebugNotice::*;
        let built = match notice {
            BreakpointsNotKept(error) => {
                Notice::error(format!("could not keep the breakpoints: {error}"))
            }
            BuildFailed(name) => {
                Notice::warning(format!("{name} did not build: the Debug Console says why"))
            }
            Failed(why) => Notice::error(why),
            Installing(name) => Notice::info(format!("installing {name} in a new tab")),
            CopiedCalls(count) => Notice::info(format!(
                "copied {count} {}",
                if count == 1 { "call" } else { "calls" }
            ))
            .unlogged(),
            NotAble(what) => Notice::refusal(format!("this debugger does not {what}")),
            NotDebugging => Notice::refusal("nothing is being debugged"),
            NotDebuggable => Notice::refusal("the tab in front is not a file Winter can debug"),
            NotStopped => Notice::refusal("the program is not stopped"),
            NoProcess(name) => Notice::refusal(format!("no process of yours is called {name}")),
            NoSource(name) => Notice::info(format!(
                "no source for {name}: Debug: Show Disassembly shows its instructions"
            ))
            .unlogged(),
            NoTest => Notice::refusal("no test Winter can debug is at the cursor"),
            ProjectFile(why) => Notice::error(format!("{PROJECT_DEBUG}: {why}")),
            Refused(why) => Notice::warning(why),
            Running => {
                Notice::refusal("the program is running: Debug: Pause Program stops it here")
            }
            Unchangeable(name) => Notice::refusal(format!("{name} cannot be changed")),
            Underway => Notice::refusal("the program is still being started"),
        };
        sourced(built, Some(SOURCE.to_string()))
    }
}

/// `why` a program could not be attached to, with what to do where the
/// system forbids it.
pub(in crate::window) fn explain(why: &str) -> String {
    let lower = why.to_lowercase();
    if lower.contains("ptrace_scope") {
        return why.to_string();
    }
    if lower.contains("ptrace") || lower.contains("operation not permitted") {
        return format!(
            "{why}\nLinux lets a debugger attach only to what it started: \
             sudo sysctl kernel.yama.ptrace_scope=0 allows the rest until the next restart"
        );
    }
    if lower.contains("no module named debugpy") {
        return format!("{why}\n{INSTALL_COMMAND_TITLE} installs it");
    }
    why.to_string()
}
