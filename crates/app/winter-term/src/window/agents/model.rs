//! What the window knows of its agents and terminals, whichever view shows
//! them: how each stands, where its tab is, and what it runs in the
//! background.

use std::path::PathBuf;
use std::time::SystemTime;

use misty::ThemeToken;
use winter_model::paint::IconKind;
use winter_test::Counts;

use super::Agent;
use crate::control::AskKind;
use crate::icons;
use crate::window::editor::buffers::BufferId;

// ========================================================================
// Constants
// ========================================================================

/// The icon of an agent with no bundled icon of its own.
pub(in crate::window) const AGENT_FALLBACK_ICON: &str = "hubot";

/// How an agent's line of background shells counts them: `2 shells
/// running in the background`.
const SHELL: &str = "shell";
const SHELLS: &str = "shells";
const BACKGROUND: &str = "background";
const SHELLS_WHERE: &str = "running in the background";

/// How an agent's line of background subagents counts them, and what it
/// says on hover before what they were asked to do.
const SUBAGENT: &str = "agent";
const SUBAGENTS: &str = "agents";
const SUBAGENTS_NOTE: &str = "Claude's subagents at work in the background";

/// What an agent's background shells say on hover, before their commands.
const SHELLS_NOTE: &str = "Running in the background";

/// The word for each way an agent stands.
pub(in crate::window) const RUNNING: &str = "running";
const ASKING: &str = "asking";
const STOPPED: &str = "stopped";
pub(in crate::window) const WAITING: &str = "waiting";
const WORKING: &str = "working";

// ========================================================================
// Data Structures
// ========================================================================

/// A mux session no tab of the window shows, as the view lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct BackgroundEntry {
    /// What it runs, without the shell it runs through.
    pub(in crate::window) command: String,
    /// Its name on the server.
    pub(in crate::window) name: String,
}

/// Where a terminal's tab is in the main area: the pane, counted in the
/// order the pane keys count them, and its place on that pane's strip, as
/// the strip numbers it; both from 1. Ordered pane first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::window) struct TabPlace {
    pub(in crate::window) pane: usize,
    pub(in crate::window) tab: usize,
}

/// The shells an agent keeps running in the background once it stops
/// working (Claude Code's, as `npm run dev`), and what their mark says of
/// them on hover.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::window) struct Background {
    pub(in crate::window) commands: Vec<String>,
    pub(in crate::window) note: String,
    /// What its line in the card says: how many there are.
    pub(in crate::window) summary: String,
}

/// The subagents Claude Code runs in the background for an agent: what
/// they were asked to do, how its card's line counts them, what that line
/// says on hover, the folder Claude keeps their transcripts in, watched
/// while the view is shown, and when the last counts as finished unless
/// written to again.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::window) struct Subagents {
    pub(in crate::window) descriptions: Vec<String>,
    pub(in crate::window) note: String,
    pub(in crate::window) project: Option<PathBuf>,
    pub(in crate::window) quiet_at: Option<SystemTime>,
    pub(in crate::window) summary: String,
}

/// A managed agent, as the view shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct Managed {
    pub(in crate::window) agent: Agent,
    /// The subagents it runs in the background.
    pub(in crate::window) subagents: Subagents,
    /// What it keeps running in the background, while it does not work.
    pub(in crate::window) background: Background,
    /// Where its tab is, while it has one in the main area.
    pub(in crate::window) place: Option<TabPlace>,
    pub(in crate::window) standing: Standing,
    /// What it is doing, as its terminal's title says, while it has one.
    pub(in crate::window) task: Option<String>,
    /// How its tests stand, once run.
    pub(in crate::window) tests: Option<Counts>,
    /// Whether it waits for you and its tab has not been seen since.
    pub(in crate::window) unread: bool,
}

/// An agent started by hand in one of the window's terminals.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct Detected {
    /// Which agent it is, as `settings.darl` names it.
    pub(in crate::window) agent: String,
    /// What it keeps running in the background, while it does not work.
    pub(in crate::window) background: Background,
    /// The subagents it runs in the background.
    pub(in crate::window) subagents: Subagents,
    /// Where it works.
    pub(in crate::window) folder: Option<String>,
    /// Where its tab is, while it is in the main area.
    pub(in crate::window) place: Option<TabPlace>,
    pub(in crate::window) standing: Standing,
    /// Its terminal.
    pub(in crate::window) terminal: BufferId,
    /// What it is doing, as its terminal's title says.
    pub(in crate::window) task: Option<String>,
    /// Whether it waits for you and its tab has not been seen since.
    pub(in crate::window) unread: bool,
}

/// How an agent stands, as every view shows it: the tab strip, the
/// Sessions view, the Sessions gallery, the agent list, and the status bar, each asking
/// [`App::tab_standing`](crate::window::App::tab_standing) and showing it as
/// [`Standing::spinner`] and [`Standing::meaning`] say.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Standing {
    /// It is stopped until you answer what it asks.
    Asking(AskKind),
    /// Its session is live; its tab says no more.
    Running,
    /// It waits for you, with work it left running in the background:
    /// shells, subagents, or both.
    Background,
    /// Its session is gone.
    Stopped,
    /// It waits for you.
    Waiting,
    /// It works.
    Working,
}

/// An ordinary terminal open in the window, as the view shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct TerminalEntry {
    /// Whether it is a Floating Terminal, in no pane.
    pub(in crate::window) floating: bool,
    /// Where its shell is.
    pub(in crate::window) folder: Option<String>,
    /// The command it ran last, once nothing runs in it: shown under its
    /// name, with how it went.
    pub(in crate::window) last: Option<String>,
    /// Where its tab is, while it is in the main area.
    pub(in crate::window) place: Option<TabPlace>,
    /// Program currently running in the terminal, when known.
    pub(in crate::window) program: Option<String>,
    pub(in crate::window) ran: Ran,
    /// Its terminal.
    pub(in crate::window) terminal: BufferId,
    /// What it runs, the command line, else the program; at its prompt, its
    /// shell; else its tab's name.
    pub(in crate::window) task: String,
    /// The parked workspace it belongs to; `None` for the active workspace.
    pub(in crate::window) workspace: Option<String>,
}

/// How an ordinary terminal's command went.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Ran {
    /// Its last command failed, with this exit code.
    Failed(i32),
    /// Its last command finished well.
    Finished,
    /// It has run nothing the shell reported, or did not say how it went.
    Idle,
    /// A command runs in it.
    Running,
    /// A command waits for a password (canonical line mode with echo off).
    Waiting,
}

// ========================================================================
// Standing Implementations
// ========================================================================

impl Standing {
    /// The word for it: `working`.
    pub(in crate::window) fn label(self) -> &'static str {
        match self {
            Standing::Asking(_) => ASKING,
            Standing::Running => RUNNING,
            Standing::Background => BACKGROUND,
            Standing::Stopped => STOPPED,
            Standing::Waiting => WAITING,
            Standing::Working => WORKING,
        }
    }

    /// What it means, for a tooltip.
    pub(in crate::window) fn meaning(self) -> &'static str {
        match self {
            Standing::Asking(AskKind::Input) => "Asking for input",
            Standing::Asking(AskKind::Permission) => "Asking for permission",
            Standing::Asking(AskKind::Plan) => "Asking you to approve its plan",
            Standing::Asking(AskKind::Question) => "Asking you a question",
            Standing::Running => "Running",
            Standing::Background => "Waiting, work running in the background",
            Standing::Stopped => "Stopped: Enter opens it again",
            Standing::Waiting => "Waiting for you",
            Standing::Working => "Working on a request",
        }
    }

    /// The color its spinner turns in, while one turns: the busy color for
    /// an agent at work, the running orange for one waiting on work it left
    /// running in the background.
    pub(in crate::window) fn spinner(self) -> Option<ThemeToken> {
        match self {
            Standing::Working => Some(ThemeToken::Busy),
            Standing::Background => Some(ThemeToken::Running),
            Standing::Asking(_) | Standing::Running | Standing::Stopped | Standing::Waiting => None,
        }
    }

    /// The symbol, in the warning color, of an agent stopped until you
    /// answer it, one for each thing it asks; `None` for any other.
    pub(in crate::window) fn asking_symbol(self) -> Option<&'static str> {
        match self {
            Standing::Asking(AskKind::Input) => Some("edit"),
            Standing::Asking(AskKind::Permission) => Some("shield"),
            Standing::Asking(AskKind::Plan) => Some("checklist"),
            Standing::Asking(AskKind::Question) => Some("question"),
            Standing::Running
            | Standing::Background
            | Standing::Stopped
            | Standing::Waiting
            | Standing::Working => None,
        }
    }

    /// Whether it waits for you, shells running or not.
    pub(in crate::window) fn waits(self) -> bool {
        matches!(self, Standing::Background | Standing::Waiting)
    }
}

// ========================================================================
// Background Implementations
// ========================================================================

impl Background {
    /// An agent standing at `standing` keeping `commands` running: none
    /// while it works, since the command it runs then looks the same.
    pub(in crate::window) fn of(standing: Standing, commands: Vec<String>) -> Self {
        let commands = match standing {
            Standing::Working => Vec::new(),
            Standing::Asking(_)
            | Standing::Running
            | Standing::Background
            | Standing::Stopped
            | Standing::Waiting => commands,
        };
        let note = format!("{SHELLS_NOTE}: {}", commands.join(", "));
        let shells = match commands.len() {
            1 => SHELL,
            _ => SHELLS,
        };
        let summary = format!("{} {shells} {SHELLS_WHERE}", commands.len());
        Self {
            commands,
            note,
            summary,
        }
    }

    /// Whether it keeps nothing running.
    pub(in crate::window) fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

// ========================================================================
// Subagents Implementations
// ========================================================================

impl Subagents {
    /// The subagents `descriptions` names, at work in the background in
    /// Claude's `project` folder until `quiet_at`.
    pub(in crate::window) fn new(
        project: Option<PathBuf>,
        descriptions: Vec<String>,
        quiet_at: Option<SystemTime>,
    ) -> Self {
        let agents = match descriptions.len() {
            1 => SUBAGENT,
            _ => SUBAGENTS,
        };
        let summary = format!("{} {agents} {SHELLS_WHERE}", descriptions.len());
        let note = format!("{SUBAGENTS_NOTE}: {}", descriptions.join("; "));
        Self {
            descriptions,
            note,
            project,
            quiet_at,
            summary,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The icon of the agent `name`: its bundled app icon when there is one,
/// otherwise a robot symbol.
pub(in crate::window) fn agent_icon_kind(name: &str) -> IconKind {
    match icons::has_program_icon(name) {
        true => IconKind::Program {
            name: name.to_string(),
        },
        false => IconKind::Symbol {
            name: AGENT_FALLBACK_ICON,
        },
    }
}

/// How a card with `place` sorts: by where its tab is, one with none after.
pub(in crate::window) fn by_place(place: Option<TabPlace>) -> (bool, Option<TabPlace>) {
    (place.is_none(), place)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_background_shells_show_once_the_agent_stops_working() {
        let commands = || vec!["npm run dev".to_string(), "cargo watch".to_string()];
        let waiting = Background::of(Standing::Waiting, commands());
        assert_eq!(waiting.commands.len(), 2);
        assert_eq!(
            waiting.note,
            format!("{SHELLS_NOTE}: npm run dev, cargo watch")
        );
        assert_eq!(waiting.summary, format!("2 {SHELLS} {SHELLS_WHERE}"));
        let one = Background::of(Standing::Waiting, vec!["npm run dev".to_string()]);
        assert_eq!(one.summary, format!("1 {SHELL} {SHELLS_WHERE}"));
        assert!(
            Background::of(Standing::Working, commands()).is_empty(),
            "its own command looks the same while it works"
        );
    }
}
