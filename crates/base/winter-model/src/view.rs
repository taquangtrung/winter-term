//! The views of what floats over the panes (the picker, the popups, the
//! dialogs, the action menu, the toolbars), which editors and the window build
//! and the window draws.

use std::sync::Arc;

use misty::StyledText;
use winter_theme::{Rgb, Theme};

use crate::paint::IconKind;

// ========================================================================
// Data Structures
// ========================================================================

/// Whether a notice reports a problem or confirms an action, which colors
/// it and the dialog asking about it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeKind {
    /// A problem, drawn in red.
    Error,
    /// A confirmation, drawn in green.
    Info,
    /// Work still under way, drawn muted in the status bar.
    Progress,
    /// Something worth knowing that is not a failure, drawn in yellow.
    Warning,
}

impl NoticeKind {
    /// The theme accent color for this notice kind.
    pub fn color(&self, theme: &Theme) -> Rgb {
        match self {
            Self::Error => theme.ansi[1],
            Self::Info => theme.ansi[4],
            Self::Progress => theme.ansi[8],
            Self::Warning => theme.ansi[3],
        }
    }
}

/// One entry shown in the picker results list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickerItem {
    /// Command id or action payload dispatched when this entry is chosen.
    pub action: String,
    /// The icons of the entry's actions that are buttons, drawn at the
    /// selected entry's right and clicked to run them.
    pub buttons: Vec<Arc<[u8]>>,
    /// Drawn dimmer after the label, on its line. Empty for none.
    pub description: String,
    /// Char indices in `description` that matched the query.
    pub description_matches: Vec<usize>,
    /// The colors the description is drawn in, as runs of `(characters,
    /// color)`, in place of dim: a line of code in its syntax colors.
    /// Characters past the runs, and every one with none, are drawn dim.
    pub description_colors: Vec<(usize, Rgb)>,
    /// A second line under the label. Empty for an entry of one line.
    pub detail: String,
    /// Char indices in `detail` that matched the query.
    pub detail_matches: Vec<usize>,
    /// A lightweight hint drawn dim on the entry's right: a command's key
    /// binding (`"C-S-t"`), a pane's digit, `"up"`. Empty for none.
    pub hint: String,
    /// SVG drawn before the label, naming what the entry is (a file's type,
    /// a folder). Shared, so a list of a thousand `.rs` files holds one copy
    /// of the artwork and comparing views stays a pointer check.
    pub icon: Option<Arc<[u8]>>,
    /// Human-readable entry text shown in the list.
    pub label: String,
    /// Char indices in `label` that matched the query, used to highlight them.
    pub match_positions: Vec<usize>,
}

/// What the picker's side panel shows: lines of text in their colours, the
/// query's matches marked bold, one of them the line the selected entry is
/// about.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelView {
    /// The index in `lines` of the line the entry is about, drawn tinted.
    pub focus: Option<usize>,
    /// The lines.
    pub lines: Vec<StyledText>,
}

/// Where the picker floating window is anchored on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PickerPlacement {
    /// Window-wise picker: centered horizontally and vertically in the main window.
    #[default]
    WindowCenter,
    /// Editor-wise picker: docked along the bottom of the editor's pane `(x, y, w, h)`, its
    /// gutter included, across the pane's full width.
    EditorBottom((f32, f32, f32, f32)),
    /// A list an editor asked for: the editor card, centred in the editor's
    /// pane `(x, y, w, h)`, as the editor's menus are.
    Pane((f32, f32, f32, f32)),
    /// A list an action menu's choice asked for: drawn on the action menu's own card
    /// `(x, y, w, h)`, so the menu reads as turning into the list in place.
    ActionMenu((f32, f32, f32, f32)),
}

/// The picker state the renderer needs to draw its overlay.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickerView {
    /// The cell the list floats from, as its left edge, top edge, and
    /// bottom edge in surface pixels, for a list of what can be done at the
    /// cursor; `None` for a list centred on the window under a title bar.
    pub anchor: Option<(f32, f32, f32)>,
    /// Text shown when the filtered list is empty.
    pub empty_message: String,
    /// The entries to draw, already filtered and ranked by the caller.
    pub items: Vec<PickerItem>,
    /// How many characters of the query sit before the caret, which is drawn
    /// between them and the rest.
    pub caret: usize,
    /// Whether the caret is in its shown phase: it blinks with the terminal's
    /// cursor, and is always shown when cursor blinking is off.
    pub caret_visible: bool,
    /// The keys the picker offers, drawn dim on a line under the entries:
    /// `F4 actions · F6 panel`. Empty for no line.
    pub hints: String,
    /// Draw an underline under highlighted match characters.
    pub match_underline: bool,
    /// The action menu over the selected entry, while it is open: a short
    /// list hung from the entry, drawn as the list at the cursor is.
    pub menu: Option<Box<PickerView>>,
    /// The side panel's preview of the selected entry, when it is shown.
    pub panel: Option<PanelView>,
    /// What the query line says, dimmed, while nothing is typed: what to type
    /// into it. Empty says nothing.
    pub placeholder: String,
    /// The filter text as typed.
    pub query: String,
    /// Whether the query is a seed (the word under the cursor) typing
    /// replaces, drawn as selected text.
    pub query_selected: bool,
    /// What the list is of, drawn as a heading above the input line. Empty
    /// for a picker that needs no naming, which draws no heading at all.
    pub title: String,
    /// Where the selection stands, `2/10`, and whether more rows are
    /// coming, drawn dim at the title bar's right: never cut short to fit, as
    /// a long title is, and still as the selection moves.
    pub title_count: String,
    /// Index into `items` of the highlighted entry.
    pub selected: usize,
    /// Drag offset `(dx, dy)` from default placement.
    pub offset: Option<(f32, f32)>,
    /// Custom size `(width, height)` in pixels, overriding default fraction of surface.
    pub size: Option<(f32, f32)>,
    /// Placement mode of the picker: centered in the window or anchored at the bottom of an editor pane.
    pub placement: PickerPlacement,
}

impl PickerView {
    /// Set the placement mode of the picker.
    pub fn with_placement(mut self, placement: PickerPlacement) -> Self {
        self.placement = placement;
        self
    }
}

/// A search being typed, drawn on a small card at the top-right of the pane
/// it searches.
#[derive(Clone, Debug, PartialEq)]
pub struct FindView {
    /// How many characters of the query sit before the caret.
    pub caret: usize,
    /// Whether the caret is in its shown phase (see
    /// [`PickerView::caret_visible`]).
    pub caret_visible: bool,
    /// Which match the search is on of how many, drawn at the card's right
    /// as it is typed, or that it found none; `None` before anything is
    /// typed.
    pub count: Option<String>,
    /// The search's direction, drawn beside the field: `/` or `?`.
    pub label: String,
    /// The pane being searched, as its left edge, top edge, and width in
    /// surface pixels: the card hangs from its top-right corner.
    pub pane: (f32, f32, f32),
    /// What has been typed.
    pub query: String,
}

/// One row of a drop-down list.
#[derive(Clone, Debug, PartialEq)]
pub struct DropListRow {
    /// Whether it is drawn dim: an entry that leads nowhere.
    pub dim: bool,
    /// Whether it folds, and if so whether it is unfolded.
    pub fold: Option<bool>,
    /// What it reads as.
    pub label: String,
    /// The cell, from the card's left, its chevron is drawn on; its title
    /// starts two cells on.
    pub mark_col: usize,
    /// What is drawn dim at its right: the page an outline entry is on.
    pub note: String,
}

/// A drop-down list an editor opens over its pane, lying on its cells.
#[derive(Clone, Debug, PartialEq)]
pub struct DropListView {
    /// A cell's width and height in surface pixels.
    pub cell: (f32, f32),
    /// How many cells wide the card is.
    pub cols: usize,
    /// The card's top-left corner in surface pixels.
    pub origin: (f32, f32),
    /// The rows, one to a cell row.
    pub rows: Vec<DropListRow>,
    /// Which row is chosen, if any shows.
    pub selected: Option<usize>,
}

/// One entry of a completion popup.
#[derive(Clone, Debug, PartialEq)]
pub struct CompletionRow {
    /// More about it, drawn dim after it.
    pub detail: Option<String>,
    /// The letter its kind is marked with.
    pub kind: char,
    /// What it reads as.
    pub label: String,
    /// The back-end that offered it, drawn dim at the right.
    pub source: String,
}

/// A completion popup, hung under the word it completes.
#[derive(Clone, Debug, PartialEq)]
pub struct CompletionView {
    /// The word being completed's first cell, as its left edge, top edge,
    /// and bottom edge in surface pixels: the popup hangs under it, or over
    /// it where there is no room below.
    pub anchor: (f32, f32, f32),
    /// The entries, the best first.
    pub rows: Vec<CompletionRow>,
    /// Which entry is chosen.
    pub selected: usize,
}

/// A card of text hung over the word it is about: what a language server
/// says of a name, or the problems found there.
#[derive(Clone, Debug, PartialEq)]
pub struct InfoView {
    /// The word's first cell, as its left edge, top edge, and bottom edge in
    /// surface pixels: the card hangs over it, or under it where there is no
    /// room above.
    pub anchor: (f32, f32, f32),
    /// What kind of thing it is about, drawn apart at the card's foot under
    /// a hairline, dim, as VS Code says what found a problem: `None` for a
    /// card with no foot.
    pub footer: Option<String>,
    /// Per line of `text`, its runs each in its look, for a card showing
    /// code or docs: empty for plain text, drawn in the foreground.
    pub spans: Vec<StyledText>,
    /// What it says, one line per line.
    pub text: String,
}

/// How one item of a pane's toolbar is drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolbarTone {
    /// In the accent color: a button that is on.
    Accent,
    /// In the danger color: something that failed.
    Danger,
    /// Receded: a separator, or a label with nothing to press.
    Dim,
    /// In the text color.
    Normal,
    /// In the text color, heavier: a button that does something.
    Strong,
    /// In the warning color: a state to notice, such as readings paused.
    Warning,
}

/// Which edge of its column a [`ToolbarColumn`]'s name stands against.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColumnAlign {
    /// The column's left edge: a name over text.
    Left,
    /// The column's right edge: a name over numbers.
    Right,
}

/// A column's name on a pane's toolbar, drawn over the column it names,
/// wherever on the bar that is.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolbarColumn {
    /// Which edge of the column it stands against.
    pub align: ColumnAlign,
    /// What pressing the name is told back as; `None` for a name with
    /// nothing to press.
    pub button: Option<u16>,
    /// The column's left edge, in surface pixels.
    pub left: f32,
    /// The column's right edge, in surface pixels.
    pub right: f32,
    /// The name.
    pub text: String,
}

/// One item of a pane's toolbar: a button, a label, or a separator.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolbarItem {
    /// What pressing it is told back as, for a button; `None` for the rest.
    pub button: Option<u16>,
    /// Optional icon drawn before the item's text.
    pub icon: Option<IconKind>,
    /// Whether it gives up characters, ending in an ellipsis, where the bar
    /// is short of room: a title, rather than a button that must stay whole.
    pub shrinks: bool,
    /// What it says.
    pub text: String,
    /// How it is drawn.
    pub tone: ToolbarTone,
    /// How wide what it says always is, in text units, or `None` to be as
    /// wide as it says: see [`HeaderPart::width`](crate::editor::HeaderPart::width).
    pub width: Option<f32>,
}

/// A bar over the top of a pane, drawn in the window's own font rather than
/// in the pane's cells: an editor's toolbar.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolbarView {
    /// The names of the pane's columns, each over its column; the left items
    /// give way before the first of them.
    pub columns: Vec<ToolbarColumn>,
    /// The items from the left edge.
    pub left: Vec<ToolbarItem>,
    /// Whose bar it is, told back with a press so the host knows whose
    /// button was pressed.
    pub owner: u64,
    /// The band it covers, as left edge, top edge, width, and height in
    /// surface pixels.
    pub rect: (f32, f32, f32, f32),
    /// The items against the right edge, in order from the left.
    pub right: Vec<ToolbarItem>,
    /// Where in `right` each group after the first starts, set apart from
    /// the one before by a wider gap and a divider: a header's segments.
    pub right_groups: Vec<usize>,
    /// A big header's title, drawn large under the bar's items; `None` for
    /// a thin bar.
    pub title: Option<String>,
}

/// A button shown in a dialog or toolbar.
#[derive(Clone, Debug, PartialEq)]
pub struct ButtonView {
    /// Whether this button is currently focused by keyboard navigation.
    pub focused: bool,
    /// Whether this button represents the primary/default action.
    pub primary: bool,
    /// Keyboard shortcut hint shown inside the button (e.g. "y", "n", "Esc").
    pub shortcut: Option<String>,
    /// Button label text (e.g. "Yes", "No", "Cancel").
    pub text: String,
}

/// The text field of a dialog asking for a line of text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FieldView {
    /// Whether it shows a dot for each character, for a password.
    pub masked: bool,
    /// What has been typed.
    pub text: String,
}

/// A question being answered in a floating dialog: what is being asked, what
/// has been typed so far, and how to answer it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputView {
    /// Buttons drawn along the dialog foot, if any.
    pub buttons: Vec<ButtonView>,
    /// The confirmation asked, drawn as misty's standard confirmation
    /// dialog; `None` for any other question.
    pub confirmation: Option<misty::Confirmation>,
    /// Why it happened, drawn muted under the message: an error's cause,
    /// its message saying what happened. `None` for none.
    pub cause: Option<String>,
    /// What a report says under its message, as the details of an error
    /// (a command's output, a parser's error), drawn muted and in the
    /// monospace font, its line breaks kept. `None` for none.
    pub detail: Option<String>,
    /// The field the answer is typed into. `None` for a question answered
    /// by a button or one key, which has no line to type on.
    pub field: Option<FieldView>,
    /// What is being asked, drawn as the dialog's heading.
    pub label: String,
    /// A last line in small print under the rest, such as how many times
    /// an error came. `None` for none.
    pub note: Option<String>,
    /// Optional title shown centered above the message for confirmations.
    pub title: Option<String>,
    /// Optional notice kind (e.g. Warning, Error) showing an icon in the title bar.
    pub kind: Option<NoticeKind>,
    /// The card `(x, y, w, h)` of the action menu whose choice asked: the dialog
    /// opens on it, at its top and across its middle, rather than centred on
    /// the window. `None` for a question asked otherwise.
    pub card: Option<(f32, f32, f32, f32)>,
    /// The pane `(x, y, w, h)` of the editor that asked, with no action menu
    /// card to open on: the dialog opens on the editor card there, as wide
    /// as the editor's menus and lists. `None` for the window's own
    /// questions, centred on the window.
    pub pane: Option<(f32, f32, f32, f32)>,
    /// Whether it is drawn wide, as a report with details reads; a
    /// question stays a short column.
    pub wide: bool,
}

/// The key hint overlay state shown when the user pauses mid-prefix.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyHintView {
    /// The pane `(x, y, w, h)` the card is sized to and centred in, as a
    /// action menu is; `None` for the whole window.
    pub anchor_rect: Option<(f32, f32, f32, f32)>,
    /// The headings over the items, each with the index of the item it
    /// stands before: a tab's key list grouped; none for a hint.
    pub headings: Vec<(usize, String)>,
    /// The continuations available from the pending prefix, as
    /// `(key, description)`.
    pub items: Vec<(String, String)>,
    /// The prefix already typed, shown as the popup's heading.
    pub title: String,
}

/// The token and TextMate scopes under the cursor to display in the inspect popup.
#[derive(Clone, Debug, PartialEq)]
pub struct TokenInspectView {
    /// The cursor's cell, as its left edge, top edge, and bottom edge in
    /// surface pixels: the tooltip hangs under it, or over it where there
    /// is no room below.
    pub anchor: (f32, f32, f32),
    /// The character and its Unicode codepoint (e.g. `'a' (U+0061)`).
    pub character: String,
    /// The scope selector rule that matched the token's foreground color.
    pub color_rule: Option<String>,
    /// The hex foreground color from the matching theme rule (e.g. `"#c678dd"`).
    pub foreground_hex: Option<String>,
    /// The syntax grammar name (e.g. `"Rust"`).
    pub language: String,
    /// Line and column in the document (e.g. `"ln 42, col 15"`).
    pub position: String,
    /// The TextMate scope stack from outermost (root) to innermost (leaf).
    pub scopes: Vec<String>,
    /// The font style (e.g. `"bold"`, `"italic"`, `"normal"`).
    pub style: Option<String>,
}

/// A command action in an action menu.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionMenuCommand {
    /// Shortcut key that triggers the command (e.g. `"c"`, `"b"`).
    pub key: String,
    /// Human-readable description of what the command does.
    pub label: String,
}

impl ActionMenuCommand {
    /// Create a new action menu command entry.
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
        }
    }
}

/// The visual presentation of a switch parameter in an action menu.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SwitchKind {
    /// Standard square checkbox (`[✓]` / `[ ]`).
    #[default]
    Checkbox,
    /// Circular radio / bullet button (`(•)` / `( )`).
    Radio,
}

/// A switch parameter in an action menu with a toggleable checkbox or radio bullet.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionMenuSwitch {
    /// Whether the switch is currently checked.
    pub checked: bool,
    /// CLI argument or flag associated with the switch (e.g. `"--all"`).
    pub flag: String,
    /// Shortcut key or prefix that toggles the switch (e.g. `"-a"`).
    pub key: String,
    /// The visual style of the switch (square checkbox or circular radio bullet).
    pub kind: SwitchKind,
    /// Human-readable label for the parameter switch.
    pub label: String,
}

impl ActionMenuSwitch {
    /// Create a new action menu switch entry (defaulting to square checkbox).
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        flag: impl Into<String>,
        checked: bool,
    ) -> Self {
        Self {
            checked,
            flag: flag.into(),
            key: key.into(),
            kind: SwitchKind::Checkbox,
            label: label.into(),
        }
    }

    /// Set the switch kind (e.g. `SwitchKind::Radio` for a bullet checked button).
    pub fn with_kind(mut self, kind: SwitchKind) -> Self {
        self.kind = kind;
        self
    }

    /// Create a new circular radio / bullet switch entry.
    pub fn radio(
        key: impl Into<String>,
        label: impl Into<String>,
        flag: impl Into<String>,
        checked: bool,
    ) -> Self {
        Self::new(key, label, flag, checked).with_kind(SwitchKind::Radio)
    }
}

/// An action menu containing action commands and parameter switches.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionMenuView {
    /// Bounding rectangle `(x, y, width, height)` of the active pane/editor to anchor within.
    pub anchor_rect: Option<(f32, f32, f32, f32)>,
    /// Action commands in this action menu.
    pub commands: Vec<ActionMenuCommand>,
    /// Drag offset `(dx, dy)` from default placement.
    pub offset: Option<(f32, f32)>,
    /// The least size `(w, h)` the card keeps: the size it was drawn at while
    /// the menu has been up, so moving to a child menu or back does not make
    /// the card jump. `None` for a card fitted to its content alone.
    pub min_size: Option<(f32, f32)>,
    /// Index of the selected switch or command row.
    pub selected: usize,
    /// Parameter switches with checkboxes.
    pub switches: Vec<ActionMenuSwitch>,
    /// Window title shown in the header.
    pub title: String,
}

impl ActionMenuView {
    /// Create a new action menu view.
    pub fn new(
        title: impl Into<String>,
        commands: Vec<ActionMenuCommand>,
        switches: Vec<ActionMenuSwitch>,
    ) -> Self {
        Self {
            anchor_rect: None,
            commands,
            min_size: None,
            offset: None,
            selected: 0,
            switches,
            title: title.into(),
        }
    }

    /// Set the anchor bounding rectangle (e.g. active pane bounds) for default centering.
    pub fn with_anchor_rect(mut self, anchor_rect: Option<(f32, f32, f32, f32)>) -> Self {
        self.anchor_rect = anchor_rect;
        self
    }

    /// Set the least size the card keeps (see [`Self::min_size`]).
    pub fn with_min_size(mut self, min_size: Option<(f32, f32)>) -> Self {
        self.min_size = min_size;
        self
    }

    /// Set the selected item index of this action menu view.
    pub fn with_selected(mut self, selected: usize) -> Self {
        self.selected = selected;
        self
    }

    /// Set the drag offset of this action menu view.
    pub fn with_offset(mut self, offset: Option<(f32, f32)>) -> Self {
        self.offset = offset;
        self
    }
}
