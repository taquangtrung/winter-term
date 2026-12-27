//! The Debug Console, the bottom panel's: what the program being debugged
//! writes, and a line to type expressions on, each answered under it.
//!
//! Shown with the keyboard it types; `Esc` goes to the lines, and `i` or
//! `RET` back to typing. The window hands it the lines while it is in
//! sight, and has the program asked.

use misty::view::{Space, column, divider, row, text, text_field};
use misty::{Element, HostedView, ThemeToken};
use winter_field::bound_key;
use winter_model::editor::EditorOutcome;
use winter_model::input::Key;
use winter_model::input::table::{self, Binding, KeyTable};

use super::{ListAct, ListRow, PanelField, PanelList, PanelView, list_view};
use crate::window::debug::console::{ConsoleLine, LineKind};

// ========================================================================
// Constants
// ========================================================================

/// The console's own keys while its lines have the keyboard, block
/// `panel_debug_console`, ahead of the panel keys.
pub(super) const KEYS: KeyTable<ConsoleAct> = KeyTable {
    block: "panel_debug_console",
    bindings: &[
        Binding {
            action: ConsoleAct::Type,
            id: "type_expression",
            keys: &["i", "a"],
            label: "Type an Expression",
        },
        Binding {
            action: ConsoleAct::Copy,
            id: "copy_line",
            keys: &["y"],
            label: "Copy the Line",
        },
        Binding {
            action: ConsoleAct::CopyAll,
            id: "copy_all_lines",
            keys: &["Y"],
            label: "Copy Every Line",
        },
        Binding {
            action: ConsoleAct::Clear,
            id: "clear_console",
            keys: &["C-l"],
            label: "Clear",
        },
    ],
    configurable: true,
    title: "Debug Console",
};

/// The keys the field hands on while it is typed in, block
/// `debug_expression`.
pub(super) const FIELD_KEYS: KeyTable<FieldAct> = KeyTable {
    block: "debug_expression",
    bindings: &[
        Binding {
            action: FieldAct::Complete,
            id: "complete_expression",
            keys: &["TAB"],
            label: "Finish the Name",
        },
        Binding {
            action: FieldAct::Recall(Recall::Older),
            id: "older_expression",
            keys: &["<up>"],
            label: "Earlier Expression",
        },
        Binding {
            action: FieldAct::Recall(Recall::Newer),
            id: "newer_expression",
            keys: &["<down>"],
            label: "Later Expression",
        },
    ],
    configurable: true,
    title: "Debug Expression",
};

/// What the view is called.
const TITLE: &str = "Debug Console";

/// What it says before anything was written, and in the empty field.
const NOTHING: &str = "What the program writes is shown here";
const PLACEHOLDER: &str = "Expression to evaluate; > before a command for the debugger itself";

/// What the field is known by.
const FIELD_ID: &str = "debug-expression";

/// What leads the field.
const PROMPT: &str = "\u{203a}";

/// The space around the field, in logical pixels.
const FIELD_PADDING_PX: (f32, f32) = (8.0, 3.0);

/// How long a line is before its tooltip has it whole.
const LONG_LINE_CHARS: usize = 100;

/// The most expressions remembered.
const MAX_REMEMBERED: usize = 200;

// ========================================================================
// Data Structures
// ========================================================================

/// What a console key does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum ConsoleAct {
    Clear,
    Copy,
    CopyAll,
    Type,
}

/// What a key does while an expression is typed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum FieldAct {
    Complete,
    Recall(Recall),
}

/// Which way to go through the expressions entered before.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Recall {
    Newer,
    Older,
}

/// The console.
#[derive(Debug)]
pub(in crate::window) struct DebugConsoleView {
    /// The expression entered, until the window takes it.
    asked: Option<String>,
    /// Whether the lines are to be forgotten, until the window is told.
    clear: bool,
    /// What is typed that is to be finished, until the window takes it.
    completing: Option<String>,
    /// The expressions entered before, and how far back `Up` has gone.
    entered: Vec<String>,
    /// The revision of the lines shown; `None` to be shown again.
    fed: Option<(u64, u64)>,
    field: PanelField,
    list: PanelList,
    recalled: Option<usize>,
    typed: String,
}

// ========================================================================
// DebugConsoleView Implementations
// ========================================================================

impl Default for DebugConsoleView {
    fn default() -> Self {
        Self {
            asked: None,
            clear: false,
            completing: None,
            entered: Vec::new(),
            fed: None,
            field: PanelField::new(FIELD_ID),
            list: PanelList::default(),
            recalled: None,
            typed: String::new(),
        }
    }
}

impl DebugConsoleView {
    /// Whether it shows the lines as of `revision`.
    pub(in crate::window) fn is_fed(&self, revision: (u64, u64)) -> bool {
        self.fed == Some(revision)
    }

    /// Show `lines`, every one there is, as of `revision`: only those new,
    /// and the last before them, are made again where the others have not
    /// moved.
    pub(in crate::window) fn set_lines(&mut self, lines: &[ConsoleLine], revision: (u64, u64)) {
        let unmoved = self.fed.is_some_and(|(_, shifts)| shifts == revision.1);
        let from = match unmoved {
            true => self.list.rows.len().saturating_sub(1).min(lines.len()),
            false => 0,
        };
        self.fed = Some(revision);
        let rows = lines[from..].iter().enumerate();
        let rows = rows.map(|(at, line)| line_row(from + at, line)).collect();
        self.list.replace_rows(from, rows);
    }

    /// Note whether the panel has the keyboard.
    pub(in crate::window) fn hold_keyboard(&mut self, keyboard: bool) {
        self.field.hold_keyboard(keyboard);
    }

    /// The expression entered, taken once.
    pub(in crate::window) fn take_expression(&mut self) -> Option<String> {
        self.asked.take()
    }

    /// What is typed that is to be finished, taken once.
    pub(in crate::window) fn take_completing(&mut self) -> Option<String> {
        self.completing.take()
    }

    /// Have `finished` where `typed` was, unless more was typed since.
    pub(in crate::window) fn finish(&mut self, typed: &str, finished: String) {
        if self.typed == typed {
            self.typed = finished;
        }
    }

    /// Whether the lines were to be forgotten, taken once.
    pub(in crate::window) fn take_clear(&mut self) -> bool {
        std::mem::take(&mut self.clear)
    }

    /// Enter what is typed.
    fn enter(&mut self) {
        let typed = std::mem::take(&mut self.typed);
        self.recalled = None;
        if typed.trim().is_empty() {
            return;
        }
        if self.entered.last() != Some(&typed) {
            self.entered.push(typed.clone());
            let extra = self.entered.len().saturating_sub(MAX_REMEMBERED);
            self.entered.drain(..extra);
        }
        self.asked = Some(typed);
        // What it comes to is at the end.
        self.list.selected = self.list.rows.len().saturating_sub(1);
    }

    /// Bring back an expression entered before, or one after it.
    fn recall(&mut self, way: Recall) {
        let at = match (self.recalled, way) {
            (None, Recall::Older) => self.entered.len().checked_sub(1),
            (Some(at), Recall::Older) => Some(at.saturating_sub(1)),
            (Some(at), Recall::Newer) => Some(at + 1).filter(|at| *at < self.entered.len()),
            (None, Recall::Newer) => return,
        };
        self.recalled = at;
        self.typed = at.map(|at| self.entered[at].clone()).unwrap_or_default();
    }
}

impl PanelView for DebugConsoleView {
    /// The window feeds it again, whatever it missed.
    fn on_shown(&mut self) -> EditorOutcome {
        self.fed = None;
        self.field.enter();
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

    fn field(&mut self) -> Option<&mut PanelField> {
        Some(&mut self.field)
    }

    fn is_typing(&self) -> bool {
        self.field.typing()
    }

    fn act(&mut self, act: ListAct) -> EditorOutcome {
        match act {
            ListAct::Open => self.field.enter(),
            ListAct::Refresh => self.fed = None,
            ListAct::Collapse
            | ListAct::Down
            | ListAct::Expand
            | ListAct::First
            | ListAct::Last
            | ListAct::OpenTool
            | ListAct::Toggle
            | ListAct::Up => {}
        }
        EditorOutcome::Consumed
    }

    fn own_key(&mut self, key: &Key) -> Option<EditorOutcome> {
        let act = table::find(&KEYS, key)?;
        match act {
            ConsoleAct::Clear => self.clear = true,
            ConsoleAct::Copy => {
                let line = self.list.selected_row().map(|row| row.label.clone());
                return line.map(EditorOutcome::Yank);
            }
            ConsoleAct::CopyAll => {
                let lines: Vec<&str> = self.list.rows.iter().map(|it| it.label.as_str()).collect();
                return Some(EditorOutcome::Yank(lines.join("\n")));
            }
            ConsoleAct::Type => self.field.enter(),
        }
        Some(EditorOutcome::Consumed)
    }
}

impl HostedView for DebugConsoleView {
    fn view(&self) -> Element<'_, Self> {
        let lines = list_view(self, NOTHING).grow(1.0);
        column([lines, divider(), self.typing_line()]).gap(Space::Px(0.0))
    }
}

impl DebugConsoleView {
    /// The line typed on: a field while the keys go to it, else what it
    /// holds, for a press to put them there.
    fn typing_line(&self) -> Element<'_, Self> {
        let prompt = Element::from(text(PROMPT).monospace().color(ThemeToken::Accent));
        let prompt = prompt.shrink(0.0);
        if !self.field.typing() {
            let held = match self.typed.is_empty() {
                true => text(PLACEHOLDER).monospace().muted(),
                false => text(self.typed.as_str()).monospace(),
            };
            return typing_row([prompt, Element::from(held).grow(1.0)])
                .role(misty::Role::Quiet)
                .on_pointer_press(|view: &mut Self, _| view.field.enter());
        }
        let field = text_field(&self.typed)
            .monospace()
            .borderless()
            .placeholder(PLACEHOLDER)
            .on_key(
                |key| field_act(key).is_some(),
                |view: &mut Self, key| match field_act(key) {
                    Some(FieldAct::Complete) => view.completing = Some(view.typed.clone()),
                    Some(FieldAct::Recall(way)) => view.recall(way),
                    None => {}
                },
            )
            .on_change(|view: &mut Self, typed| view.typed = typed)
            .on_submit(Self::enter)
            .on_cancel(|view: &mut Self| view.field.leave());
        typing_row([prompt, Element::from(field).id(FIELD_ID).grow(1.0)])
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The prompt and what is after it, as the typing line sets them.
fn typing_row(parts: [Element<'_, DebugConsoleView>; 2]) -> Element<'_, DebugConsoleView> {
    row(parts)
        .gap(Space::Px(FIELD_PADDING_PX.0))
        .padding_px(FIELD_PADDING_PX.0, FIELD_PADDING_PX.1)
}

/// What `key` does while an expression is typed.
fn field_act(key: misty::Key) -> Option<FieldAct> {
    table::find(&FIELD_KEYS, &bound_key(key)?)
}

/// The row of `line`, the `key`th.
fn line_row(key: usize, line: &ConsoleLine) -> ListRow {
    let color = match line.kind {
        LineKind::Aside => Some(ThemeToken::Muted),
        LineKind::Error => Some(ThemeToken::Danger),
        LineKind::Result => Some(ThemeToken::Data),
        LineKind::Program | LineKind::Typed => None,
    };
    let long = line.text.chars().nth(LONG_LINE_CHARS).is_some();
    ListRow {
        cells: true,
        color,
        key,
        label: line.text.clone(),
        tooltip: long.then(|| line.text.clone()),
        ..ListRow::default()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::debug::console::Console;

    fn labels(view: &DebugConsoleView) -> Vec<&str> {
        let rows = view.list.rows.iter();
        rows.map(|row| row.label.as_str()).collect()
    }

    #[test]
    fn test_a_line_written_in_pieces_grows_and_the_cursor_follows_the_end() {
        let mut console = Console::default();
        let mut view = DebugConsoleView::default();
        let wrote = |text: &str| winter_dap::protocol::Output {
            from: winter_dap::protocol::OutputFrom::Program,
            text: text.to_string(),
        };
        console.write(&wrote("a\nb"));
        view.set_lines(console.lines(), console.revision());
        console.write(&wrote("c\nd\n"));
        view.set_lines(console.lines(), console.revision());
        assert_eq!(labels(&view), ["a", "bc", "d"]);
        assert_eq!(view.list.selected, 2);
        console.clear();
        console.say(LineKind::Aside, "again");
        view.set_lines(console.lines(), console.revision());
        assert_eq!(labels(&view), ["again"]);
    }

    #[test]
    fn test_up_and_down_walk_the_expressions_entered() {
        let mut view = DebugConsoleView::default();
        for typed in ["one", "two", "two"] {
            view.typed = typed.to_string();
            view.enter();
            assert_eq!(view.take_expression().as_deref(), Some(typed));
        }
        view.recall(Recall::Older);
        assert_eq!(view.typed, "two");
        view.recall(Recall::Older);
        view.recall(Recall::Older);
        assert_eq!(view.typed, "one", "kept once, and no further back");
        view.recall(Recall::Newer);
        view.recall(Recall::Newer);
        assert_eq!(view.typed, "", "back to a line of one's own");
    }

    #[test]
    fn test_a_name_finished_late_does_not_take_back_what_was_typed_since() {
        let mut view = DebugConsoleView {
            typed: "tot".to_string(),
            ..DebugConsoleView::default()
        };
        view.finish("tot", "total".to_string());
        assert_eq!(view.typed, "total");
        view.finish("tot", "totals".to_string());
        assert_eq!(view.typed, "total");
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let mut console = Console::default();
        console.say(LineKind::Error, "it failed");
        let mut view = DebugConsoleView::default();
        view.set_lines(console.lines(), console.revision());
        let (unnamed, unlit) = super::super::tests::control_faults_in(view);
        assert!(unnamed.is_empty(), "unnamed: {unnamed:?}");
        assert!(unlit.is_empty(), "unlit under the pointer: {unlit:?}");
    }
}
