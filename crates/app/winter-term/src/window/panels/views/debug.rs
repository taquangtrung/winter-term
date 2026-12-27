//! The Debug view, a sidebar's: what the program being debugged holds and
//! where it is. Buttons to start, step and stop it, then its variables, the
//! watched expressions, its calls by thread, and the breakpoints.
//!
//! The window hands it what it shows, while it is in sight; what a row is
//! asked goes back to the window, which has the program.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use misty::layout::Align;
use misty::view::{Corners, Extent, Space, column, divider, row};
use misty::{Element, HostedView, ThemeToken};
use winter_dap::client::SessionId;
use winter_dap::protocol::{Frame, Variable};
use winter_dap::session::{Phase, RowKind, VarPath, VarRow};
use winter_model::editor::EditorOutcome;
use winter_model::input::Key;
use winter_model::input::table::{self, Binding, KeyTable};
use winter_model::paint::IconKind;
use winter_text::BreakpointLook;

use super::{
    ListAct, ListRow, Mark, PanelList, PanelView, RowIcon, art_name, icon_view, list_view,
};

// ========================================================================
// Constants
// ========================================================================

/// The Debug view's own keys, block `panel_debug`, ahead of the panel keys.
pub(super) const KEYS: KeyTable<DebugAct> = KeyTable {
    block: "panel_debug",
    bindings: &[
        Binding {
            action: DebugAct::Edit,
            id: "edit",
            keys: &["e"],
            label: "Change the Value, Watch or Breakpoint",
        },
        Binding {
            action: DebugAct::AddWatch,
            id: "add_watch",
            keys: &["a"],
            label: "Watch an Expression",
        },
        Binding {
            action: DebugAct::Watch,
            id: "watch_variable",
            keys: &["w"],
            label: "Watch This Variable",
        },
        Binding {
            action: DebugAct::StopAtChange,
            id: "stop_at_change",
            keys: &["c"],
            label: "Stop When the Value Changes",
        },
        Binding {
            action: DebugAct::Remove,
            id: "remove",
            keys: &["d"],
            label: "Remove the Watch or Breakpoint",
        },
        Binding {
            action: DebugAct::Toggle,
            id: "turn_on_or_off",
            keys: &["SPC"],
            label: "Turn the Breakpoint On or Off",
        },
        Binding {
            action: DebugAct::Copy,
            id: "copy_value",
            keys: &["y"],
            label: "Copy the Value",
        },
        Binding {
            action: DebugAct::Memory,
            id: "show_memory",
            keys: &["m"],
            label: "Show the Memory It Is At",
        },
    ],
    configurable: true,
    title: "Debug View",
};

/// What the view is called.
const TITLE: &str = "Debug";

/// What it says before anything was debugged.
const NOTHING: &str = "Nothing to show yet";

/// The space around the buttons, and between them, in logical pixels.
const BUTTONS_PADDING_PX: (f32, f32) = (6.0, 4.0);
const BUTTON_PADDING_PX: (f32, f32) = (5.0, 3.0);
const BUTTONS_GAP_PX: f32 = 2.0;

/// The icons marking a row: what changed since the last stop, and the call
/// shown in the editor.
const CHANGED_ICON: &str = "circle-filled";
const SHOWN_ICON: &str = "debug-here";

/// The longest a value is in its row; its tooltip has the rest.
const MAX_VALUE_CHARS: usize = 200;

// ========================================================================
// Data Structures
// ========================================================================

/// What a Debug view key does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum DebugAct {
    AddWatch,
    Copy,
    Edit,
    Memory,
    Remove,
    StopAtChange,
    Toggle,
    Watch,
}

/// What the view asks of the window.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) enum DebugRequest {
    AskWatch,
    Copy(String),
    EditBreakpoint(PathBuf, u32),
    /// A variable, and what it is a part of.
    EditValue(i64, Box<Variable>),
    EditWatch(String),
    /// Stop no more when the variable of this name changes.
    ForgetChange(String),
    Frame(i64),
    Memory(Box<Variable>),
    MoreFrames,
    MoreParts(VarPath),
    OpenBreakpoint(PathBuf, u32),
    Program(SessionId),
    RemoveBreakpoint(PathBuf, u32),
    RemoveFunction(String),
    RemoveWatch(String),
    /// Run a command of the window's.
    Run(&'static str),
    /// Stop when a variable changes: what it is a part of, and it.
    StopAtChange(i64, Box<Variable>),
    Thread(i64),
    ToggleBreakpoint(PathBuf, u32),
    ToggleException(String),
    ToggleFunction(String),
    ToggleVariable(VarPath),
    Watch(String),
}

/// What the view shows, as the window has it now.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::window) struct DebugShown {
    pub(in crate::window) breakpoints: Vec<BreakpointShown>,
    /// Whether a program is being built to be debugged.
    pub(in crate::window) building: bool,
    /// The variables whose change is stopped at.
    pub(in crate::window) changes: Vec<ChangeShown>,
    /// The kinds of exception that can be stopped at: id, name, whether.
    pub(in crate::window) exceptions: Vec<(String, String, bool)>,
    /// The functions stopped at, and whether each is on.
    pub(in crate::window) functions: Vec<(String, bool)>,
    /// Where the program looked at is.
    pub(in crate::window) phase: Option<Phase>,
    /// The programs debugged, where they are more than one.
    pub(in crate::window) programs: Vec<ProgramShown>,
    pub(in crate::window) threads: Vec<ThreadShown>,
    /// What each button says under the pointer, by its command.
    pub(in crate::window) tips: HashMap<&'static str, String>,
    pub(in crate::window) variables: Vec<VarRow>,
    pub(in crate::window) watches: Vec<VarRow>,
    /// Why the program is stopped.
    pub(in crate::window) why: Option<String>,
    /// More on that: the calls an exception came through.
    pub(in crate::window) why_more: Option<String>,
}

/// A variable whose change is stopped at, as the view lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::window) struct ChangeShown {
    /// Why it is not stopped at, where the debugger says.
    pub(in crate::window) message: Option<String>,
    pub(in crate::window) name: String,
    pub(in crate::window) verified: bool,
}

/// A breakpoint, as the view lists it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) struct BreakpointShown {
    pub(in crate::window) line: u32,
    pub(in crate::window) look: BreakpointLook,
    pub(in crate::window) note: String,
    pub(in crate::window) path: PathBuf,
}

/// A program, as the view lists it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) struct ProgramShown {
    pub(in crate::window) current: bool,
    pub(in crate::window) id: SessionId,
    pub(in crate::window) name: String,
    pub(in crate::window) stopped: bool,
}

/// A thread, as the view lists it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) struct ThreadShown {
    pub(in crate::window) current: bool,
    /// The call looked at, by id.
    pub(in crate::window) frame: Option<i64>,
    pub(in crate::window) frames: Vec<Frame>,
    pub(in crate::window) id: i64,
    pub(in crate::window) more: bool,
    pub(in crate::window) name: String,
    pub(in crate::window) stopped: bool,
}

/// The view.
#[derive(Debug, Default)]
pub(in crate::window) struct DebugView {
    asked: Option<DebugRequest>,
    /// The sections folded away.
    closed: HashSet<Section>,
    /// What the window last showed it by; `None` to be shown again.
    fed: Option<(u64, u64)>,
    /// What each row's key stands for: a key once given stays its row's, so
    /// the cursor stays on it as others come and go.
    ids: Vec<RowId>,
    list: PanelList,
    shown: DebugShown,
}

/// A part of the view.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Section {
    Breakpoints,
    Calls,
    Programs,
    Variables,
    Watches,
}

/// What a row stands for.
#[derive(Clone, Debug, Eq, PartialEq)]
enum RowId {
    Breakpoint(PathBuf, u32),
    /// A variable whose change is stopped at, by name.
    Change(String),
    Exception(String),
    /// A call, by its place: its id is new at every stop.
    Frame(i64, usize),
    Function(String),
    MoreFrames,
    Note(Section),
    /// A row under a variable that is none: a reading, a failure, the rest.
    Other(VarPath),
    Program(SessionId),
    Section(Section),
    Thread(i64),
    Variable(VarPath),
    /// Why the program is stopped.
    Why,
}

/// A button of the view's.
struct Button {
    color: ThemeToken,
    command: &'static str,
    enabled: bool,
    icon: &'static str,
}

// ========================================================================
// Section Implementations
// ========================================================================

impl Section {
    fn title(self) -> &'static str {
        match self {
            Self::Breakpoints => "Breakpoints",
            Self::Calls => "Call Stack",
            Self::Programs => "Programs",
            Self::Variables => "Variables",
            Self::Watches => "Watches",
        }
    }
}

// ========================================================================
// DebugView Implementations
// ========================================================================

impl DebugView {
    /// Whether it shows things as of `revision`.
    pub(in crate::window) fn is_fed(&self, revision: (u64, u64)) -> bool {
        self.fed == Some(revision)
    }

    /// Show `shown`, as of `revision`.
    pub(in crate::window) fn set_shown(&mut self, shown: DebugShown, revision: (u64, u64)) {
        self.fed = Some(revision);
        if shown != self.shown || self.list.rows.is_empty() {
            self.shown = shown;
            self.relist();
        }
    }

    /// What was asked of the window, taken once.
    pub(in crate::window) fn take_request(&mut self) -> Option<DebugRequest> {
        self.asked.take()
    }

    /// The key of the row standing for `id`.
    fn key_of(&mut self, id: RowId) -> usize {
        match self.ids.iter().position(|known| *known == id) {
            Some(key) => key,
            None => {
                self.ids.push(id);
                self.ids.len() - 1
            }
        }
    }

    /// Make the rows again.
    fn relist(&mut self) {
        let shown = std::mem::take(&mut self.shown);
        let mut rows = Vec::new();
        if shown.programs.len() > 1 {
            let programs = shown.programs.iter().map(program_row).collect();
            self.push_section(&mut rows, Section::Programs, None, programs);
        }
        let note = match (shown.phase, shown.building) {
            (Some(Phase::Stopped), _) => "Nothing here",
            (Some(Phase::Running), _) => "The program is running",
            (Some(Phase::Starting), _) | (None, true) => "The program is being started",
            (Some(Phase::Stopping), _) => "The program is ending",
            (Some(Phase::Ended) | None, false) | (Some(Phase::Ended), true) => {
                "Nothing is being debugged"
            }
        };
        let variables = shown.variables.iter().map(variable_row).collect();
        self.push_section(&mut rows, Section::Variables, Some(note), variables);
        let watches = shown.watches.iter().map(variable_row).collect();
        let none = "Press a to watch an expression";
        self.push_section(&mut rows, Section::Watches, Some(none), watches);
        let calls = call_rows(&shown.threads);
        self.push_section(&mut rows, Section::Calls, Some(note), calls);
        if let (Some(why), Some(at)) = (&shown.why, self.section_at(&rows, Section::Calls)) {
            let whole = match &shown.why_more {
                Some(more) => format!("{why}\n{more}"),
                None => why.clone(),
            };
            rows[at].tooltip = Some(whole.clone());
            let id = self.key_of(RowId::Why);
            if !self.closed.contains(&Section::Calls) {
                rows.insert(
                    at + 1,
                    ListRow {
                        heading: true,
                        note: true,
                        key: id,
                        label: why.clone(),
                        tooltip: Some(whole),
                        ..ListRow::default()
                    },
                );
            }
        }
        let breakpoints = breakpoint_rows(&shown);
        let none = "F9, or a click left of a line's number, sets one";
        self.push_section(&mut rows, Section::Breakpoints, Some(none), breakpoints);
        self.shown = shown;
        self.list.set_rows(rows);
    }

    fn section_at(&self, rows: &[ListRow], section: Section) -> Option<usize> {
        let id = RowId::Section(section);
        rows.iter()
            .position(|row| self.ids.get(row.key) == Some(&id) && row.heading)
    }

    /// Add `section` and its `parts` to `rows`, or `none` where it has none.
    fn push_section(
        &mut self,
        rows: &mut Vec<ListRow>,
        section: Section,
        none: Option<&str>,
        parts: Vec<(RowId, ListRow)>,
    ) {
        let open = !self.closed.contains(&section);
        rows.push(ListRow {
            fold: Some(open),
            heading: true,
            key: self.key_of(RowId::Section(section)),
            label: section.title().to_string(),
            ..ListRow::default()
        });
        if !open {
            return;
        }
        if let (true, Some(none)) = (parts.is_empty(), none) {
            rows.push(ListRow {
                heading: true,
                note: true,
                key: self.key_of(RowId::Note(section)),
                label: none.to_string(),
                ..ListRow::default()
            });
        }
        for (id, part) in parts {
            let key = self.key_of(id);
            rows.push(ListRow { key, ..part });
        }
    }

    /// What the row the cursor is on stands for.
    fn selected(&self) -> Option<RowId> {
        self.ids.get(self.list.selected_row()?.key).cloned()
    }

    /// The variable at `path`, and what it is a part of.
    fn variable(&self, path: &VarPath) -> Option<(Variable, i64)> {
        let rows = self.shown.variables.iter().chain(&self.shown.watches);
        rows.filter(|row| row.path == *path)
            .find_map(|row| match &row.what {
                RowKind::Variable(variable, holder) => Some((variable.clone(), *holder)),
                _ => None,
            })
    }

    /// The watched expression at the root of `path`, where it is one.
    fn watch_at(&self, path: &VarPath) -> Option<String> {
        let root = vec![path.first()?.clone()];
        let watched = self.shown.watches.iter().any(|row| row.path == root);
        let named = |row: &VarRow| match &row.what {
            RowKind::Variable(variable, _) => Some(variable.name.clone()),
            _ => None,
        };
        let row = self.shown.watches.iter().find(|row| row.path == root);
        row.filter(|_| watched).and_then(named)
    }

    /// Fold `section` away, or show it again.
    fn toggle_section(&mut self, section: Section) {
        if !self.closed.remove(&section) {
            self.closed.insert(section);
        }
        self.relist();
    }

    /// Put the cursor on the row over the one it is on that holds it.
    fn go_to_holder(&mut self) {
        let at = self.list.selected;
        let Some(depth) = self.list.selected_row().map(|row| row.depth) else {
            return;
        };
        let holder = (0..at)
            .rev()
            .find(|over| self.list.rows[*over].depth < depth && !self.list.rows[*over].heading);
        if let Some(holder) = holder {
            self.list.selected = holder;
        }
    }

    /// What opening the row of `id` asks: the variable's parts or a new
    /// value for it, the call or thread looked at, the breakpoint's line.
    fn open(&self, id: RowId) -> Option<DebugRequest> {
        Some(match id {
            RowId::Breakpoint(path, line) => DebugRequest::OpenBreakpoint(path, line),
            RowId::Exception(id) => DebugRequest::ToggleException(id),
            RowId::Frame(thread, at) => {
                let thread = self.shown.threads.iter().find(|it| it.id == thread)?;
                DebugRequest::Frame(thread.frames.get(at)?.id)
            }
            RowId::Function(name) => DebugRequest::ToggleFunction(name),
            RowId::MoreFrames => DebugRequest::MoreFrames,
            RowId::Change(_) | RowId::Note(_) | RowId::Section(_) | RowId::Why => return None,
            RowId::Other(path) => DebugRequest::MoreParts(path),
            RowId::Program(id) => DebugRequest::Program(id),
            RowId::Thread(id) => DebugRequest::Thread(id),
            RowId::Variable(path) => match self.list.selected_row()?.fold {
                Some(_) => DebugRequest::ToggleVariable(path),
                None => {
                    let (variable, holder) = self.variable(&path)?;
                    DebugRequest::EditValue(holder, Box::new(variable))
                }
            },
        })
    }

    /// What `act` asks of the row of `id`.
    fn asked_of(&self, act: DebugAct, id: RowId) -> Option<DebugRequest> {
        Some(match (act, id) {
            (DebugAct::AddWatch, _) => DebugRequest::AskWatch,
            (DebugAct::Copy, RowId::Variable(path)) => {
                DebugRequest::Copy(self.variable(&path)?.0.value)
            }
            (DebugAct::Copy, _) => DebugRequest::Copy(self.list.selected_row()?.label.clone()),
            (DebugAct::Edit, RowId::Breakpoint(path, line)) => {
                DebugRequest::EditBreakpoint(path, line)
            }
            (DebugAct::Edit, RowId::Variable(path) | RowId::Other(path))
                if path.len() == 1 && self.watch_at(&path).is_some() =>
            {
                DebugRequest::EditWatch(self.watch_at(&path)?)
            }
            (DebugAct::Edit, RowId::Variable(path)) => {
                let (variable, holder) = self.variable(&path)?;
                DebugRequest::EditValue(holder, Box::new(variable))
            }
            (DebugAct::Memory, RowId::Variable(path)) => {
                DebugRequest::Memory(Box::new(self.variable(&path)?.0))
            }
            (DebugAct::Remove, RowId::Breakpoint(path, line)) => {
                DebugRequest::RemoveBreakpoint(path, line)
            }
            (DebugAct::Remove, RowId::Change(name)) => DebugRequest::ForgetChange(name),
            (DebugAct::Remove, RowId::Function(name)) => DebugRequest::RemoveFunction(name),
            (DebugAct::Remove, RowId::Variable(path) | RowId::Other(path)) => {
                DebugRequest::RemoveWatch(self.watch_at(&path)?)
            }
            (DebugAct::StopAtChange, RowId::Variable(path)) => {
                let (variable, holder) = self.variable(&path)?;
                DebugRequest::StopAtChange(holder, Box::new(variable))
            }
            (DebugAct::Toggle, RowId::Breakpoint(path, line)) => {
                DebugRequest::ToggleBreakpoint(path, line)
            }
            (DebugAct::Toggle, RowId::Exception(id)) => DebugRequest::ToggleException(id),
            (DebugAct::Toggle, RowId::Function(name)) => DebugRequest::ToggleFunction(name),
            (DebugAct::Watch, RowId::Variable(path)) => {
                let (variable, _) = self.variable(&path)?;
                DebugRequest::Watch(variable.evaluate.unwrap_or(variable.name))
            }
            (
                DebugAct::Edit
                | DebugAct::Memory
                | DebugAct::Remove
                | DebugAct::StopAtChange
                | DebugAct::Toggle
                | DebugAct::Watch,
                _,
            ) => return None,
        })
    }

    /// The buttons for where the program is.
    fn buttons(&self) -> Vec<Button> {
        let stopped = self.shown.phase == Some(Phase::Stopped);
        let running = self.shown.phase == Some(Phase::Running);
        let on = self.shown.phase.is_some() || self.shown.building;
        let button = |icon, command, enabled, color| Button {
            color,
            command,
            enabled,
            icon,
        };
        let go = match running {
            true => button("debug-pause", "pause_program", true, ThemeToken::Accent),
            false => button(
                "play-circle",
                "start_or_continue",
                stopped || !on,
                ThemeToken::Running,
            ),
        };
        let step = |icon, command| button(icon, command, stopped, ThemeToken::Foreground);
        vec![
            go,
            step("debug-step-over", "step_over"),
            step("debug-step-into", "step_into"),
            step("debug-step-out", "step_out"),
            button(
                "debug-restart",
                "restart_debugging",
                on,
                ThemeToken::Foreground,
            ),
            button("debug-stop", "stop_debugging", on, ThemeToken::Danger),
        ]
    }

    fn button_view(&self, button: &Button) -> Option<Element<'_, Self>> {
        let kind = IconKind::Symbol { name: button.icon };
        let art = art_name(self.list.icons(), &kind)?;
        let tip = self.shown.tips.get(button.command)?.as_str();
        let color = match button.enabled {
            true => button.color,
            false => ThemeToken::Border,
        };
        let command = button.command;
        let shown = row([icon_view(self.list.icons(), art, color, tip)])
            .width(Extent::Auto)
            .padding_px(BUTTON_PADDING_PX.0, BUTTON_PADDING_PX.1)
            .corners(Corners::Control)
            .tooltip(tip);
        Some(match button.enabled {
            true => shown
                .role(misty::Role::Quiet)
                .on_pointer_press(move |view: &mut Self, _| {
                    view.asked = Some(DebugRequest::Run(command));
                }),
            false => shown,
        })
    }
}

impl PanelView for DebugView {
    /// The window feeds it again, whatever it missed.
    fn on_shown(&mut self) -> EditorOutcome {
        self.fed = None;
        self.list.ensure_symbol_icons(&[
            "debug-pause",
            "debug-restart",
            "debug-step-into",
            "debug-step-out",
            "debug-step-over",
            "debug-stop",
            "play-circle",
        ]);
        EditorOutcome::Consumed
    }

    fn title(&self) -> String {
        TITLE.to_string()
    }

    fn list(&self) -> &PanelList {
        &self.list
    }

    fn list_mut(&mut self) -> &mut PanelList {
        &mut self.list
    }

    /// A call, a thread or a program is only looked at: one click does.
    fn opens_on_click(&self, key: usize) -> bool {
        matches!(
            self.ids.get(key),
            Some(
                RowId::Exception(_)
                    | RowId::Frame(..)
                    | RowId::MoreFrames
                    | RowId::Other(_)
                    | RowId::Program(_)
                    | RowId::Thread(_)
            )
        )
    }

    fn act(&mut self, act: ListAct) -> EditorOutcome {
        let Some(id) = self.selected() else {
            return EditorOutcome::Consumed;
        };
        let fold = self.list.selected_row().and_then(|row| row.fold);
        match (act, id) {
            (ListAct::Collapse | ListAct::Expand, RowId::Section(section)) => {
                self.toggle_section(section);
            }
            (ListAct::Open, id) => self.asked = self.open(id),
            (ListAct::Expand, RowId::Variable(path)) if fold == Some(false) => {
                self.asked = Some(DebugRequest::ToggleVariable(path));
            }
            (ListAct::Collapse, RowId::Variable(path)) if fold == Some(true) => {
                self.asked = Some(DebugRequest::ToggleVariable(path));
            }
            (ListAct::Collapse, _) => self.go_to_holder(),
            (ListAct::Refresh, _) => self.fed = None,
            (
                ListAct::Down
                | ListAct::Expand
                | ListAct::First
                | ListAct::Last
                | ListAct::OpenTool
                | ListAct::Toggle
                | ListAct::Up,
                _,
            ) => {}
        }
        EditorOutcome::Consumed
    }

    fn own_key(&mut self, key: &Key) -> Option<EditorOutcome> {
        let act = table::find(&KEYS, key)?;
        // A watch is added whatever the cursor is on.
        let id = self.selected().unwrap_or(RowId::MoreFrames);
        self.asked = self.asked_of(act, id);
        Some(EditorOutcome::Consumed)
    }
}

impl HostedView for DebugView {
    fn view(&self) -> Element<'_, Self> {
        let buttons = self.buttons();
        let buttons = row(buttons.iter().filter_map(|it| self.button_view(it)))
            .gap(Space::Px(BUTTONS_GAP_PX))
            .align(Align::Center)
            .padding_px(BUTTONS_PADDING_PX.0, BUTTONS_PADDING_PX.1);
        column([buttons, divider(), list_view(self, NOTHING)]).gap(Space::Px(0.0))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The row of `program`.
fn program_row(program: &ProgramShown) -> (RowId, ListRow) {
    let said = match program.stopped {
        true => "Stopped",
        false => "Running",
    };
    let row = ListRow {
        label: program.name.clone(),
        mark: program.current.then(|| mark(SHOWN_ICON, "Looked at here")),
        tooltip: Some(format!("{}: {said}", program.name)),
        ..ListRow::default()
    };
    (RowId::Program(program.id), row)
}

/// The row of `shown`, a part of the variables' tree.
fn variable_row(shown: &VarRow) -> (RowId, ListRow) {
    let depth = shown.depth;
    match &shown.what {
        RowKind::Scope(name) => (
            RowId::Variable(shown.path.clone()),
            ListRow {
                depth,
                fold: shown.open,
                label: name.clone(),
                muted: true,
                ..ListRow::default()
            },
        ),
        RowKind::Variable(variable, _) => {
            let value: String = variable.value.chars().take(MAX_VALUE_CHARS).collect();
            let kind = match variable.kind.is_empty() {
                true => String::new(),
                false => format!(": {}", variable.kind),
            };
            let row = ListRow {
                depth,
                description: Some(value.replace('\n', " ")),
                fold: shown.open,
                label: variable.name.clone(),
                mark: shown
                    .changed
                    .then(|| mark(CHANGED_ICON, "Changed since the last stop")),
                tooltip: Some(format!("{}{kind} = {}", variable.name, variable.value)),
                ..ListRow::default()
            };
            (RowId::Variable(shown.path.clone()), row)
        }
        RowKind::Failed(why) => (
            RowId::Other(shown.path.clone()),
            ListRow {
                depth,
                label: why.clone(),
                muted: true,
                tooltip: Some(why.clone()),
                ..ListRow::default()
            },
        ),
        RowKind::More(shown_parts, total) => {
            let of = total.map_or_else(String::new, |total| format!(" of {total}"));
            let row = ListRow {
                depth,
                label: format!("Show more ({shown_parts}{of} shown)"),
                muted: true,
                ..ListRow::default()
            };
            (RowId::Other(shown.path.clone()), row)
        }
        RowKind::Reading => (
            RowId::Other(shown.path.clone()),
            ListRow {
                depth,
                label: "Reading\u{2026}".to_string(),
                muted: true,
                ..ListRow::default()
            },
        ),
    }
}

/// The calls of `threads`, under the thread of each where they are several.
fn call_rows(threads: &[ThreadShown]) -> Vec<(RowId, ListRow)> {
    let several = threads.len() > 1;
    let mut rows = Vec::new();
    for thread in threads {
        if several {
            let said = match thread.stopped {
                true => "stopped",
                false => "running",
            };
            let row = ListRow {
                description: Some(said.to_string()),
                label: thread.name.clone(),
                mark: thread.current.then(|| mark(SHOWN_ICON, "Looked at here")),
                tooltip: Some(format!("Thread {}: {} ({said})", thread.id, thread.name)),
                ..ListRow::default()
            };
            rows.push((RowId::Thread(thread.id), row));
        }
        let depth = usize::from(several);
        for (at, frame) in thread.frames.iter().enumerate() {
            let place = match frame.source.path.as_deref() {
                Some(path) => format!("{}:{}", file_name(path), frame.line),
                None => frame.source.name.clone(),
            };
            let path = frame.source.path.as_deref();
            let whole = path.map_or_else(
                || "no source".to_string(),
                |path| format!("{}:{}", path.display(), frame.line),
            );
            let row = ListRow {
                depth,
                description: Some(place),
                label: frame.name.clone(),
                mark: (thread.frame == Some(frame.id))
                    .then(|| mark(SHOWN_ICON, "Shown in the editor")),
                muted: frame.subtle || path.is_none(),
                tooltip: Some(format!("{}\n{whole}", frame.name)),
                ..ListRow::default()
            };
            rows.push((RowId::Frame(thread.id, at), row));
        }
        if thread.more {
            let row = ListRow {
                depth,
                label: "Show more calls".to_string(),
                muted: true,
                ..ListRow::default()
            };
            rows.push((RowId::MoreFrames, row));
        }
    }
    rows
}

/// The breakpoints: those on lines, those on functions, and the exceptions.
fn breakpoint_rows(shown: &DebugShown) -> Vec<(RowId, ListRow)> {
    let dot = |on: bool, meaning: &str| {
        let (name, color) = match on {
            true => ("circle-filled", ThemeToken::Danger),
            false => ("circle-outline", ThemeToken::Muted),
        };
        Some(RowIcon::new(IconKind::Symbol { name }, meaning, color))
    };
    let lines = shown.breakpoints.iter().map(|breakpoint| {
        let BreakpointShown {
            line,
            look,
            note,
            path,
        } = breakpoint;
        let on = *look != BreakpointLook::Off;
        let more = (*look == BreakpointLook::Conditional).then(|| note.clone());
        let row = ListRow {
            description: more,
            icon: dot(on, note),
            label: format!("{}:{line}", file_name(path)),
            muted: !on,
            tooltip: Some(format!("{}:{line}\n{note}", path.display())),
            ..ListRow::default()
        };
        (RowId::Breakpoint(path.clone(), *line), row)
    });
    let functions = shown.functions.iter().map(|(name, on)| {
        let row = ListRow {
            description: Some("function".to_string()),
            icon: dot(*on, "Function breakpoint"),
            label: name.clone(),
            muted: !on,
            tooltip: Some(format!("Stops where {name} is called")),
            ..ListRow::default()
        };
        (RowId::Function(name.clone()), row)
    });
    let changes = shown.changes.iter().map(|change| {
        let ChangeShown {
            message,
            name,
            verified,
        } = change;
        let row = ListRow {
            description: Some("changes".to_string()),
            icon: dot(*verified, "Stops when the value changes"),
            label: name.clone(),
            muted: !verified,
            tooltip: Some(match (verified, message) {
                (true, _) => format!("Stops when {name} changes"),
                (false, Some(message)) => message.clone(),
                (false, None) => format!("The debugger cannot tell when {name} changes"),
            }),
            ..ListRow::default()
        };
        (RowId::Change(name.clone()), row)
    });
    let exceptions = shown.exceptions.iter().map(|(id, name, on)| {
        let row = ListRow {
            icon: dot(*on, if *on { "On" } else { "Off" }),
            label: name.clone(),
            muted: !on,
            tooltip: Some(match on {
                true => format!("{name}: the program stops at these"),
                false => format!("{name}: the program does not stop at these"),
            }),
            ..ListRow::default()
        };
        (RowId::Exception(id.clone()), row)
    });
    lines
        .chain(functions)
        .chain(changes)
        .chain(exceptions)
        .collect()
}

/// The mark drawn as the icon `name`, which `meaning` puts in words.
fn mark(name: &'static str, meaning: &str) -> Mark {
    Mark {
        color: ThemeToken::Warning,
        icon: Some(IconKind::Symbol { name }),
        meaning: meaning.to_string(),
        text: String::new(),
    }
}

/// The last part of `path`.
fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_dap::protocol::Source;

    use super::*;

    fn variable(path: &[&str], value: &str, open: Option<bool>) -> VarRow {
        VarRow {
            changed: value == "2",
            depth: path.len() - 1,
            open,
            path: path.iter().map(|part| part.to_string()).collect(),
            what: RowKind::Variable(
                Variable {
                    name: path[path.len() - 1].to_string(),
                    value: value.to_string(),
                    ..Variable::default()
                },
                7,
            ),
        }
    }

    fn stopped() -> DebugShown {
        let frame = |id, name: &str| Frame {
            id,
            line: 3,
            name: name.to_string(),
            source: Source {
                path: Some(PathBuf::from("/p/a.rs")),
                ..Source::default()
            },
            ..Frame::default()
        };
        DebugShown {
            breakpoints: vec![BreakpointShown {
                line: 3,
                look: BreakpointLook::On,
                note: "Breakpoint".to_string(),
                path: PathBuf::from("/p/a.rs"),
            }],
            phase: Some(Phase::Stopped),
            threads: vec![ThreadShown {
                current: true,
                frame: Some(10),
                frames: vec![frame(10, "inner"), frame(11, "main")],
                id: 1,
                more: false,
                name: "main".to_string(),
                stopped: true,
            }],
            tips: ["start_or_continue", "step_over", "stop_debugging"]
                .map(|command| (command, command.to_string()))
                .into(),
            variables: vec![
                variable(&["point"], "{..}", Some(false)),
                variable(&["total"], "2", None),
            ],
            ..DebugShown::default()
        }
    }

    fn select(view: &mut DebugView, label: &str) {
        let at = view.list.rows.iter().position(|row| row.label == label);
        view.list.selected = at.unwrap_or_else(|| panic!("no row {label}"));
    }

    #[test]
    fn test_the_cursor_stays_on_its_variable_as_others_come_and_go() {
        let mut view = DebugView::default();
        view.set_shown(stopped(), (1, 0));
        select(&mut view, "total");
        let mut next = stopped();
        next.variables
            .insert(1, variable(&["point", "x"], "1", None));
        view.set_shown(next, (2, 0));
        let on = view.list.selected_row().map(|row| row.label.as_str());
        assert_eq!(on, Some("total"));
        select(&mut view, "x");
        view.act(ListAct::Collapse);
        let on = view.list.selected_row().map(|row| row.label.as_str());
        assert_eq!(on, Some("point"), "closing a leaf goes to what holds it");
    }

    #[test]
    fn test_no_two_rows_share_a_key_while_the_calls_are_read() {
        let mut view = DebugView::default();
        let mut shown = stopped();
        shown.threads.clear();
        shown.why = Some("Stopped at a breakpoint".to_string());
        view.set_shown(shown, (1, 0));
        let keys: HashSet<usize> = view.list.rows.iter().map(|row| row.key).collect();
        assert_eq!(keys.len(), view.list.rows.len());
    }

    #[test]
    fn test_opening_a_row_asks_for_what_it_stands_for() {
        let mut view = DebugView::default();
        view.set_shown(stopped(), (1, 0));
        let mut asks = |label: &str| {
            select(&mut view, label);
            view.act(ListAct::Open);
            view.take_request()
        };
        let path = vec!["point".to_string()];
        assert_eq!(asks("point"), Some(DebugRequest::ToggleVariable(path)));
        assert_eq!(asks("main"), Some(DebugRequest::Frame(11)));
        assert!(matches!(asks("total"), Some(DebugRequest::EditValue(7, _))));
        let line = DebugRequest::OpenBreakpoint(PathBuf::from("/p/a.rs"), 3);
        assert_eq!(asks("a.rs:3"), Some(line));
    }

    #[test]
    fn test_a_watch_is_edited_as_an_expression_and_a_change_is_taken_away() {
        let mut view = DebugView::default();
        let mut shown = stopped();
        shown.watches = vec![VarRow {
            path: winter_dap::session::watch_path("a + b"),
            ..variable(&["a + b"], "3", None)
        }];
        shown.changes = vec![ChangeShown {
            name: "count".to_string(),
            verified: true,
            ..ChangeShown::default()
        }];
        view.set_shown(shown, (1, 0));
        let mut asks = |label: &str, act| {
            select(&mut view, label);
            let id = view.selected().expect("a row");
            view.asked_of(act, id)
        };
        let edit = DebugRequest::EditWatch("a + b".to_string());
        assert_eq!(asks("a + b", DebugAct::Edit), Some(edit));
        let edit = asks("total", DebugAct::Edit);
        assert!(matches!(edit, Some(DebugRequest::EditValue(7, _))));
        let forget = DebugRequest::ForgetChange("count".to_string());
        assert_eq!(asks("count", DebugAct::Remove), Some(forget));
        let stop = asks("total", DebugAct::StopAtChange);
        assert!(matches!(stop, Some(DebugRequest::StopAtChange(7, _))));
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let mut view = DebugView::default();
        view.on_shown();
        view.set_shown(stopped(), (1, 0));
        let (unnamed, unlit) = super::super::tests::control_faults_in(view);
        assert!(unnamed.is_empty(), "unnamed: {unnamed:?}");
        assert!(unlit.is_empty(), "unlit under the pointer: {unlit:?}");
    }
}
