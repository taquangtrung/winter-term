//! A launcher: what a split opens in its new pane, holding the place for a
//! terminal, a file, a directory listing, or the git view, opened in the
//! directory the pane split from. Choosing one opens it in the launcher's tab.

use std::path::PathBuf;
use std::time::Instant;

use misty::layout::{Align, Justify};
use misty::view::{Corners, Extent, Space, column, item, row, text};
use misty::{AccessAction, Element, EventCx, Frame as MistyFrame, HostedView, Input, Rect, Theme};

use winter_model::editor::{Editor, EditorOutcome, Launch, OpenTarget, Page, PageView};
use winter_model::input::Key;
use winter_model::input::table::{self, Binding, KeyHelp, KeyTable, Listed};
use winter_model::paint::{Frame, Row};
use winter_model::path::abbreviate_home;

// ========================================================================
// Constants
// ========================================================================

/// The editor's title.
const TITLE: &str = "New Pane";

/// What each key does, with the launch choices in the order the page lists them.
const KEYS: KeyTable<Act> = KeyTable {
    block: "launcher",
    bindings: &[
        Binding {
            action: Act::Open,
            id: "open",
            keys: &["RET"],
            label: "Open selected",
        },
        Binding {
            action: Act::Launch(Launch::Terminal),
            id: "terminal",
            keys: &["t"],
            label: "Terminal here",
        },
        Binding {
            action: Act::Launch(Launch::Files),
            id: "files",
            keys: &["f"],
            label: "Open file…",
        },
        Binding {
            action: Act::Launch(Launch::Dir),
            id: "dir",
            keys: &["d"],
            label: "Directory",
        },
        Binding {
            action: Act::Launch(Launch::Git),
            id: "git",
            keys: &["g"],
            label: "Git status",
        },
        Binding {
            action: Act::Down,
            id: "down",
            keys: &["j", "<down>"],
            label: "Next choice",
        },
        Binding {
            action: Act::Up,
            id: "up",
            keys: &["k", "<up>"],
            label: "Previous choice",
        },
    ],
    configurable: true,
    title: "New Pane",
};

/// Every key table of this surface, for the Keys editor to list.
pub(crate) const KEY_TABLES: &[&dyn Listed] = &[&KEYS];

/// How wide the centered list of choices is, in cell columns.
const PANEL_COLS: f32 = 38.0;

/// Horizontal inset aligning the directory heading with the item labels.
const HEADING_PAD_COLS: f32 = 1.5;

/// Vertical gap between the directory heading and the list of choices.
const HEADER_GAP_ROWS: f32 = 0.5;

/// Vertical gap between choice rows.
const ROW_GAP_ROWS: f32 = 0.0;

// ========================================================================
// Data Structures
// ========================================================================

/// A pane's placeholder until what it holds is chosen.
pub struct LauncherEditor {
    /// The page's view: where what is chosen opens, the cursor, and any click choice.
    view: PageView<Choices>,
}

/// What the launcher offers, which choice is selected, and what a click chose.
struct Choices {
    /// The choice a click made, until the window takes it.
    chosen: Option<Launch>,
    /// Where what is chosen opens.
    dir: PathBuf,
    /// Index of the currently selected choice.
    selected: usize,
}

/// Actions the launcher key table dispatches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    /// Step selection to the next choice.
    Down,
    /// Open a specific target immediately.
    Launch(Launch),
    /// Open the currently selected choice.
    Open,
    /// Step selection to the previous choice.
    Up,
}

// ========================================================================
// LauncherEditor
// ========================================================================

impl LauncherEditor {
    /// The launcher for `dir`.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            view: PageView::new(Choices {
                chosen: None,
                dir,
                selected: 0,
            }),
        }
    }
}

impl Page for LauncherEditor {
    fn title(&self) -> String {
        TITLE.to_string()
    }

    /// Misty draws the page; the grid under it is empty.
    fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
        Frame::new(vec![Row::new()])
    }

    fn is_view(&self) -> bool {
        true
    }

    fn draw_view(&mut self, frame: &mut MistyFrame, area: Rect, theme: &Theme) {
        self.view.draw_view(frame, area, theme);
    }

    fn view_input(&mut self, input: &Input, cx: &mut EventCx<'_>) -> Option<EditorOutcome> {
        let used = self.view.view_input(input, cx);
        let chosen = self.view.state_mut().chosen.take();
        chosen
            .map(EditorOutcome::Launch)
            .or(used.then_some(EditorOutcome::Consumed))
    }

    fn view_access_action(&mut self, action: AccessAction) -> Option<EditorOutcome> {
        let used = self.view.access_action(action);
        let chosen = self.view.state_mut().chosen.take();
        chosen
            .map(EditorOutcome::Launch)
            .or(used.then_some(EditorOutcome::Consumed))
    }

    fn view_about_to_wait(&mut self, cx: &mut EventCx<'_>) -> Option<Instant> {
        self.view.view_about_to_wait(cx)
    }

    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        let Some(act) = table::find(&KEYS, key) else {
            return EditorOutcome::Ignored;
        };
        let state = self.view.state_mut();
        match act {
            Act::Down => {
                let last = launch_choices().count().saturating_sub(1);
                state.selected = (state.selected + 1).min(last);
                EditorOutcome::Consumed
            }
            Act::Launch(launch) => EditorOutcome::Launch(launch),
            Act::Open => launch_choices()
                .nth(state.selected)
                .map_or(EditorOutcome::Consumed, |(launch, _, _)| {
                    EditorOutcome::Launch(launch)
                }),
            Act::Up => {
                state.selected = state.selected.saturating_sub(1);
                EditorOutcome::Consumed
            }
        }
    }

    fn keys(&self) -> Vec<KeyHelp> {
        table::help(&KEYS)
    }

    fn cwd(&self) -> Option<PathBuf> {
        Some(self.view.state().dir.clone())
    }
}

impl HostedView for Choices {
    /// A borderless column headed by the muted directory path, centered in the
    /// pane and no wider than it, each choice paired with a plain muted key
    /// hint and opened by a click or keyboard selection.
    fn view(&self) -> Element<'_, Self> {
        let heading =
            row([text(abbreviate_home(&self.dir)).muted().into()]).padding(HEADING_PAD_COLS, 0.0);
        let rows = launch_choices()
            .enumerate()
            .map(|(index, (launch, label, key))| {
                Element::from(
                    item(label)
                        .selected(index == self.selected)
                        .trailing(text(key).muted())
                        .on_press(move |choices: &mut Self, _| {
                            choices.selected = index;
                            choices.chosen = Some(launch);
                        }),
                )
                .corners(Corners::Control)
            });
        let list = column(rows).gap(Space::Cells(ROW_GAP_ROWS));
        let panel = column([heading, list])
            .gap(Space::Cells(HEADER_GAP_ROWS))
            // As wide as the pane up to its own width, so a narrow pane shows
            // the list whole rather than spilling past its edges.
            .width(Extent::Fraction(1.0))
            .max_width(Extent::Cells(PANEL_COLS));
        column([panel])
            .align(Align::Center)
            .justify(Justify::Center)
            .grow(1.0)
    }
}

impl Editor for LauncherEditor {
    fn address(&self) -> Option<String> {
        Some(abbreviate_home(&self.view.state().dir))
    }

    /// A launcher only holds an empty pane's place: there is nothing to
    /// come back to.
    fn is_kept_when_closed(&self) -> bool {
        false
    }

    fn snapshot(&self) -> Option<OpenTarget> {
        Some(OpenTarget::file(self.view.state().dir.clone()))
    }
}

/// The launchable choices from the key table, in display order.
fn launch_choices() -> impl Iterator<Item = (Launch, &'static str, &'static str)> {
    KEYS.iter().filter_map(|binding| match binding.action {
        Act::Launch(launch) => Some((launch, binding.label, binding.keys[0])),
        Act::Down | Act::Open | Act::Up => None,
    })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::testing::{TestWindow, unnamed_controls};
    use winter_model::input::KeyCode;

    use super::*;
    use crate::editors::view_tests::{click, drawn, middle_of, text_of, unlit};

    #[test]
    fn test_every_key_spec_parses() {
        assert!(table::invalid_specs(&KEYS).is_empty());
    }

    #[test]
    fn test_the_list_names_the_directory_and_each_choice_with_its_key() {
        let mut editor = LauncherEditor::new(PathBuf::from("/test"));
        let drawn = text_of(&drawn(&mut editor, &TestWindow::new(900, 600)));
        for words in ["/test", "Terminal here", "t", "Git status", "g"] {
            assert!(drawn.contains(words), "{words:?} in {drawn:?}");
        }
    }

    #[test]
    fn test_a_click_on_a_choice_launches_it_and_keys_launch_theirs() {
        let mut editor = LauncherEditor::new(PathBuf::from("/test"));
        let mut window = TestWindow::new(900, 600);
        let point = middle_of(&drawn(&mut editor, &window), "Git status g");
        let (pressed, released) = click(&mut editor, &mut window, point);
        let launched = Some(EditorOutcome::Launch(Launch::Git));
        assert!(
            [&pressed, &released].contains(&&launched),
            "{pressed:?} then {released:?}"
        );
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Char('d'))),
            EditorOutcome::Launch(Launch::Dir)
        );
    }

    #[test]
    fn test_stepping_selection_and_pressing_enter_launches_the_selected_choice() {
        let mut editor = LauncherEditor::new(PathBuf::from("/test"));
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Enter)),
            EditorOutcome::Launch(Launch::Terminal)
        );
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Char('j'))),
            EditorOutcome::Consumed
        );
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Down)),
            EditorOutcome::Consumed
        );
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Enter)),
            EditorOutcome::Launch(Launch::Dir)
        );
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Up)),
            EditorOutcome::Consumed
        );
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Enter)),
            EditorOutcome::Launch(Launch::Files)
        );
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let mut editor = LauncherEditor::new(PathBuf::from("/test"));
        let frame = drawn(&mut editor, &TestWindow::new(1000, 800));
        let unnamed = unnamed_controls(&frame);
        assert!(unnamed.is_empty(), "{unnamed:?}");
        let mut window = TestWindow::new(1000, 800);
        let unlit_items = unlit(&mut editor, &mut window);
        assert!(
            unlit_items.is_empty(),
            "unlit under the pointer: {unlit_items:?}"
        );
    }
}
