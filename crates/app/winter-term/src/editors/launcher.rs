//! A launcher: what a split opens in its new pane, holding the place for a
//! terminal, a file, a directory listing, or the git view, opened in the
//! directory the pane split from. Choosing one opens it in the launcher's tab.

use std::path::{Path, PathBuf};
use std::time::Instant;

use misty::layout::{Align, Justify};
use misty::view::{
    Corners, Extent, Space, canvas, column, divider, proportional_keycap, row, text,
};
use misty::{
    AccessAction, Element, EventCx, HostedView, IconSet, Input, Rect, Svg, Theme, ThemeToken,
};

use winter_model::editor::{Editor, EditorOutcome, Launch, OpenTarget, Page, PageView};
use winter_model::input::Key;
use winter_model::input::table::{self, Binding, KeyHelp, KeyTable, Listed};
use winter_model::paint::{Frame, IconKind, Row};
use winter_model::path::abbreviate_home;

use crate::icons;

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

/// Short descriptions shown under each launch choice.
const DESC_DIR: &str = "Browse files and folders";
const DESC_FILES: &str = "Find and open a file";
const DESC_GIT: &str = "Inspect status, diff, and commits";
const DESC_TERMINAL: &str = "Open a shell in this folder";

/// Packed icon set prefix for monochrome symbols tinted from the theme.
const SYMBOL_PREFIX: &str = "symbols/";

/// Bundled editor icon names for the non-terminal launch choices.
const ICON_DIR: &str = "dir";
const ICON_FILES: &str = "files";
const ICON_GIT: &str = "git";

/// Maximum width of the centered launcher panel, in cell columns.
const PANEL_COLS: f32 = 48.0;

/// Outer breathing room around the panel so narrow panes stay padded.
const OUTER_PAD_PX: f32 = 16.0;

/// Gap between the header, divider, and choice list, in logical pixels.
const SECTION_GAP_PX: f32 = 12.0;

/// Size of the folder icon in the header, in logical pixels.
const HEADER_ICON_PX: f32 = 28.0;

/// Horizontal gap between the header icon and its title stack, in logical pixels.
const HEADER_GAP_PX: f32 = 12.0;

/// Vertical gap between the folder name and its full path, in logical pixels.
const HEADER_TEXT_GAP_PX: f32 = 2.0;

/// Relative scale of the folder name in the header.
const HEADER_TITLE_SCALE: f32 = 1.25;

/// Relative scale of the secondary path line in the header.
const HEADER_PATH_SCALE: f32 = 0.9;

/// Vertical gap between choice rows, in logical pixels.
const ROW_GAP_PX: f32 = 6.0;

/// Horizontal padding inside a choice row, in logical pixels.
const ROW_PAD_X_PX: f32 = 12.0;

/// Vertical padding inside a choice row, in logical pixels.
const ROW_PAD_Y_PX: f32 = 9.0;

/// Horizontal gap between icon, label stack, and keycap in a choice row.
const ROW_INLINE_GAP_PX: f32 = 12.0;

/// Vertical gap between a choice's title and its description, in logical pixels.
const ROW_TEXT_GAP_PX: f32 = 2.0;

/// Size of each choice's leading icon, in logical pixels.
const CHOICE_ICON_PX: f32 = 20.0;

/// Relative scale of each choice's subtitle line.
const CHOICE_DESC_SCALE: f32 = 0.9;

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
    /// Bundled artwork for the header and choice rows.
    icons: IconSet,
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
// Choices
// ========================================================================

impl Choices {
    /// Header showing the directory icon, emphasized folder name, and muted path.
    fn header_view(&self) -> Element<'_, Self> {
        let (title, path) = header_labels(&self.dir);
        let mut lines: Vec<Element<'_, Self>> =
            vec![text(title).emphasized().scale(HEADER_TITLE_SCALE).into()];
        if let Some(full_path) = path {
            lines.push(text(full_path).muted().scale(HEADER_PATH_SCALE).into());
        }
        let labels = column(lines).gap(Space::Px(HEADER_TEXT_GAP_PX)).grow(1.0);
        let mut parts: Vec<Element<'_, Self>> = Vec::new();
        if let Some(art) = icons::name_for(&folder_icon_kind(&self.dir))
            && self.icons.get(&art).is_some()
        {
            parts.push(icon_view(
                &self.icons,
                art,
                ThemeToken::Accent,
                HEADER_ICON_PX,
            ));
        }
        parts.push(labels);
        row(parts)
            .align(Align::Center)
            .gap(Space::Px(HEADER_GAP_PX))
    }

    /// One interactive choice row with icon, title, description, and keycap.
    fn choice_row(
        &self,
        index: usize,
        launch: Launch,
        label: &'static str,
        key: &'static str,
    ) -> Element<'_, Self> {
        let is_selected = index == self.selected;
        let icon_color = match is_selected {
            true => ThemeToken::Accent,
            false => ThemeToken::Muted,
        };
        let mut parts: Vec<Element<'_, Self>> = Vec::new();
        if let Some(art) = icons::name_for(&choice_icon_kind(launch))
            && self.icons.get(&art).is_some()
        {
            parts.push(icon_view(&self.icons, art, icon_color, CHOICE_ICON_PX));
        }
        let body = column([
            text(label).emphasized().into(),
            text(choice_description(launch))
                .muted()
                .scale(CHOICE_DESC_SCALE)
                .into(),
        ])
        .gap(Space::Px(ROW_TEXT_GAP_PX))
        .grow(1.0);
        parts.push(body);
        parts.push(proportional_keycap(key));

        let card = row(parts)
            .align(Align::Center)
            .gap(Space::Px(ROW_INLINE_GAP_PX))
            .padding_px(ROW_PAD_X_PX, ROW_PAD_Y_PX)
            .corners(Corners::Box)
            .tooltip(format!("{label} ({key})"))
            .id(format!("choice/{key}"))
            .on_press(move |choices: &mut Self, _| {
                choices.selected = index;
                choices.chosen = Some(launch);
            });
        match is_selected {
            true => card
                .background(ThemeToken::SelectedRow)
                .border(ThemeToken::SelectedBorder),
            false => card
                .background(ThemeToken::Surface)
                .border(ThemeToken::Border)
                .hover_border(ThemeToken::Accent),
        }
    }
}

impl HostedView for Choices {
    /// A centered panel headed by the directory icon, folder name, and muted
    /// full path, over a vertical list of choice cards with icons, short
    /// descriptions, and keycaps.
    fn view(&self) -> Element<'_, Self> {
        let header = self.header_view();
        let rows = launch_choices()
            .enumerate()
            .map(|(index, (launch, label, key))| self.choice_row(index, launch, label, key));
        let list = column(rows).gap(Space::Px(ROW_GAP_PX));
        let panel = column([header, divider(), list])
            .gap(Space::Px(SECTION_GAP_PX))
            // As wide as the pane up to its own width, so a narrow pane shows
            // the list whole rather than spilling past its edges.
            .width(Extent::Fraction(1.0))
            .max_width(Extent::Cells(PANEL_COLS));
        column([panel])
            .align(Align::Center)
            .justify(Justify::Center)
            .padding_px(OUTER_PAD_PX, OUTER_PAD_PX)
            .grow(1.0)
    }
}

// ========================================================================
// LauncherEditor
// ========================================================================

impl LauncherEditor {
    /// The launcher for `dir`.
    pub fn new(dir: PathBuf) -> Self {
        let icons = load_launcher_icons(&dir);
        Self {
            view: PageView::new(Choices {
                chosen: None,
                dir,
                icons,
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

    fn draw_view(&mut self, frame: &mut misty::Frame, area: Rect, theme: &Theme) {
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

// ========================================================================
// Functions
// ========================================================================

/// The launchable choices from the key table, in display order.
fn launch_choices() -> impl Iterator<Item = (Launch, &'static str, &'static str)> {
    KEYS.iter().filter_map(|binding| match binding.action {
        Act::Launch(launch) => Some((launch, binding.label, binding.keys[0])),
        Act::Down | Act::Open | Act::Up => None,
    })
}

/// Short subtitle describing what `launch` opens.
fn choice_description(launch: Launch) -> &'static str {
    match launch {
        Launch::Dir => DESC_DIR,
        Launch::Files => DESC_FILES,
        Launch::Git => DESC_GIT,
        Launch::Terminal => DESC_TERMINAL,
    }
}

/// Bundled icon representing `launch`.
fn choice_icon_kind(launch: Launch) -> IconKind {
    match launch {
        Launch::Dir => IconKind::Editor { kind: ICON_DIR },
        Launch::Files => IconKind::Editor { kind: ICON_FILES },
        Launch::Git => IconKind::Editor { kind: ICON_GIT },
        Launch::Terminal => IconKind::Terminal,
    }
}

/// Bundled folder icon representing `dir`.
fn folder_icon_kind(dir: &Path) -> IconKind {
    let name = dir
        .file_name()
        .map(|segment| segment.to_string_lossy().into_owned())
        .unwrap_or_default();
    IconKind::Dir {
        expanded: true,
        name,
    }
}

/// Primary folder title and optional muted full path for `dir`.
fn header_labels(dir: &Path) -> (String, Option<String>) {
    let abbreviated = abbreviate_home(dir);
    match dir.file_name() {
        Some(segment) => {
            let name = segment.to_string_lossy().into_owned();
            let subtitle = (name != abbreviated).then_some(abbreviated);
            (name, subtitle)
        }
        None => (abbreviated, None),
    }
}

/// Load the bundled icons needed for the header and the four launch choices.
fn load_launcher_icons(dir: &Path) -> IconSet {
    let mut set = IconSet::new();
    let kinds = [
        folder_icon_kind(dir),
        choice_icon_kind(Launch::Terminal),
        choice_icon_kind(Launch::Files),
        choice_icon_kind(Launch::Dir),
        choice_icon_kind(Launch::Git),
    ];
    for kind in &kinds {
        insert_icon(&mut set, kind);
    }
    set
}

/// Insert `kind`'s SVG into `icons`, preserving color for artwork and tinting
/// monochrome symbols.
fn insert_icon(icons: &mut IconSet, kind: &IconKind) {
    let Some(name) = icons::name_for(kind) else {
        return;
    };
    if icons.get(&name).is_some() {
        return;
    }
    let Some(svg) = icons::named_svg(&name).and_then(|bytes| Svg::parse(&bytes).ok()) else {
        return;
    };
    if name.starts_with(SYMBOL_PREFIX) {
        icons.insert(name, svg);
    } else {
        icons.insert_colored(name, svg);
    }
}

/// Draw a square icon from `icons` centered inside a `size_px` box.
fn icon_view<'a>(
    icons: &'a IconSet,
    art: String,
    color: ThemeToken,
    size_px: f32,
) -> Element<'a, Choices> {
    let drawn = canvas(move |frame: &mut misty::Frame, area: Rect, theme: &Theme| {
        let side = area.width.min(area.height);
        let square = Rect::new(
            area.x + (area.width - side) / 2.0,
            area.y + (area.height - side) / 2.0,
            side,
            side,
        );
        frame.draw_named_icon(icons, &art, square, theme.color(color));
    });
    Element::from(drawn)
        .width(Extent::Px(size_px))
        .height(Extent::Px(size_px))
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
        let mut editor = LauncherEditor::new(PathBuf::from("/workspace/winter-term"));
        let drawn = text_of(&drawn(&mut editor, &TestWindow::new(900, 600)));
        for words in [
            "winter-term",
            "/workspace/winter-term",
            "Terminal here",
            DESC_TERMINAL,
            "t",
            "Git status",
            DESC_GIT,
            "g",
        ] {
            assert!(drawn.contains(words), "{words:?} in {drawn:?}");
        }
    }

    #[test]
    fn test_root_directory_does_not_repeat_its_path_as_subtitle() {
        let (title, subtitle) = header_labels(Path::new("/"));
        assert_eq!(title, "/");
        assert_eq!(subtitle, None);
    }

    #[test]
    fn test_a_click_on_a_choice_launches_it_and_keys_launch_theirs() {
        let mut editor = LauncherEditor::new(PathBuf::from("/test"));
        let mut window = TestWindow::new(900, 600);
        let point = middle_of(
            &drawn(&mut editor, &window),
            &format!("Git status {DESC_GIT} g"),
        );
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
