//! Hex: a file's bytes, as many to a row as the pane is wide for, as an
//! offset, the bytes in hex, and the characters they read as.
//! `i` turns editing on and `Esc` off: a hex digit writes the half of the
//! byte under the cursor, or, with `Tab` over in the character column, a
//! character writes its bytes; `p` writes what was copied over the bytes from
//! the cursor. Every edit writes over bytes, so the file keeps its size. `u`
//! takes an edit back, `C-r` makes it again, and `C-S-s`, Winter's save,
//! writes the file. `v` selects bytes, `y` and `Y` copy them, and `/` finds
//! bytes or text.
//!
//! Misty draws the viewer as a view: the rows of bytes that fit around the
//! cursor, the cursor's byte (or the selection, or the match) lit in both
//! columns, beside an inspector card reading the bytes at the cursor as
//! numbers and text (under the rows in a narrow pane). A click on a byte
//! puts the cursor there; the keys are the viewer's own.
//!
//! - `notice`: what the viewer tells the user, typed until the window takes it.

#![deny(unsafe_code)]
#![deny(missing_docs)]

mod notice;

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Instant;

use misty::layout::Align;
use misty::view::{
    Corners, Extent, LazySource, badge, column, divider, item, lazy_column, page, row, section,
    text,
};
use misty::view::{Press, Space};
use misty::widgets::FindCase;
use misty::{
    AccessAction, Element, EventCx, Frame as MistyFrame, HostedView, Input, Rect, Theme, ThemeToken,
};

use notice::HexNotice;
use winter_model::built_in::{BuiltIn, FileViewer, Registrar};
use winter_model::editor::{
    Editor, EditorMenuItem, EditorOutcome, EditorStatus, Nav, Notice, OwnView, Page, PromptMode,
    PromptReply, PromptRequest, ViewSlot, menu_groups, present,
};
use winter_model::input::table::{self, Binding, KeyHelp, KeyTable, Listed, TableMatch};
use winter_model::input::{Key, KeyCode, Mods};
use winter_model::list::{ListView, Viewport};
use winter_model::paint::{Frame, IconKind, Row};
use winter_model::search::SearchReport;
use winter_model::text_file::{self, FileStamp};
use winter_model::vim::motion::CursorMove;
use winter_model::vim::nav::{VimKey, VimNav};

// ========================================================================
// Constants
// ========================================================================

/// How many bytes a row shows until the pane's width is known.
const DEFAULT_PER_ROW: usize = 16;

/// The bytes of a group, a gap after each: a row holds whole groups.
const GROUP: usize = 8;

/// The most bytes a row shows, however wide the pane.
const MAX_PER_ROW: usize = 64;

/// The columns before a row's first byte: the offset and a gap.
const OFFSET_COLS: usize = 10;

/// The columns a row takes besides its bytes' hex and characters: its
/// padding, its offset, and the borders around the characters.
const ROW_FRAME_COLS: usize = 2 * ROW_PAD_COLS + OFFSET_COLS + 3;

/// The text columns the page's own margins take from a pane's width.
const PAGE_MARGIN_COLS: usize = 4;

/// The largest file read, past which a hex view of it is no use to scroll.
const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// The questions the prompt answers: an offset to go to, a search forward
/// and one backward.
const ASK_OFFSET: &str = "hex-offset";
const ASK_SEARCH: &str = "hex-search";
const ASK_SEARCH_BACK: &str = "hex-search-back";

/// The text columns a pane needs to hold the inspector beside the rows
/// rather than under them.
const BESIDE_COLS: usize = 130;

/// How wide the inspector is beside the rows, in text columns, and the gap
/// before it.
const INSPECTOR_COLS: usize = 34;
const INSPECTOR_GAP_COLS: usize = 2;

/// What the heading's badges mean, for their tooltips.
const EDITING_ABOUT: &str = "Typing hex digits writes the byte at the cursor";
const READ_ONLY_ABOUT: &str = "The bytes are only shown; i edits them";
const MODIFIED_ABOUT: &str = "Changed since it was read; C-S-s writes it";

/// What the inspector's byte order switch does, for its tooltip.
const ORDER_ABOUT: &str = "Switch the byte order the numbers are read in (t)";

/// The blank text columns at each side of a row.
const ROW_PAD_COLS: usize = 1;

/// What stands for a byte that reads as no character.
const UNPRINTABLE: char = '.';

/// What the inspector shows for a value the bytes do not make.
const NO_VALUE: &str = "none";

/// The whole numbers the inspector reads from the cursor: their label, how
/// many bytes they take, and what they are, for the tooltip.
const WORDS: [(&str, usize, &str); 3] = [
    (
        "u16 \u{b7} i16",
        2,
        "The 2 bytes from the cursor as an unsigned and a signed number",
    ),
    (
        "u32 \u{b7} i32",
        4,
        "The 4 bytes from the cursor as an unsigned and a signed number",
    ),
    (
        "u64 \u{b7} i64",
        8,
        "The 8 bytes from the cursor as an unsigned and a signed number",
    ),
];

/// The sizes a float is written out in full between; past them, in
/// scientific notation.
const FLOAT_PLAIN_MIN: f64 = 1e-4;
const FLOAT_PLAIN_MAX: f64 = 1e15;

/// The floating-point numbers the inspector reads from the cursor, as
/// [`WORDS`] are.
const FLOATS: [(&str, usize, &str); 2] = [
    (
        "f32",
        4,
        "The 4 bytes from the cursor as a single-precision float",
    ),
    (
        "f64",
        8,
        "The 8 bytes from the cursor as a double-precision float",
    ),
];

/// The viewer's own keys, ahead of the row motions every list shares.
const KEYS: KeyTable<Act> = KeyTable {
    block: "hex",
    bindings: &[
        Binding {
            action: Act::ByteBefore,
            id: "byte_before",
            keys: &["h", "<left>"],
            label: "The byte before",
        },
        Binding {
            action: Act::ByteAfter,
            id: "byte_after",
            keys: &["l", "<right>"],
            label: "The byte after",
        },
        Binding {
            action: Act::RowStart,
            id: "row_start",
            keys: &["0"],
            label: "The row's first byte",
        },
        Binding {
            action: Act::RowEnd,
            id: "row_end",
            keys: &["$"],
            label: "The row's last byte",
        },
        Binding {
            action: Act::Top,
            id: "first_byte",
            keys: &["g g"],
            label: "The file's first byte",
        },
        Binding {
            action: Act::GotoOffset,
            id: "goto_offset",
            keys: &["g o", "M-g M-c"],
            label: "Go to an offset (decimal, or 0x hex)\u{2026}",
        },
        Binding {
            action: Act::Select,
            id: "select_bytes",
            keys: &["v"],
            label: "Select bytes from the cursor, or stop selecting",
        },
        Binding {
            action: Act::Leave,
            id: "stop_selecting_or_editing",
            keys: &["ESC"],
            label: "Stop selecting, else stop editing",
        },
        Binding {
            action: Act::Copy,
            id: "copy_hex",
            keys: &["y"],
            label: "Copy the selected bytes, or the cursor's, as hex",
        },
        Binding {
            action: Act::CopyText,
            id: "copy_text",
            keys: &["Y"],
            label: "Copy the selected bytes, or the cursor's, as text",
        },
        Binding {
            action: Act::Search,
            id: "search",
            keys: &["/"],
            label: "Find hex bytes, or \"text\"\u{2026}",
        },
        Binding {
            action: Act::SearchBack,
            id: "search_back",
            keys: &["?"],
            label: "Find backward\u{2026}",
        },
        Binding {
            action: Act::SearchNext,
            id: "search_next",
            keys: &["n"],
            label: "The next match",
        },
        Binding {
            action: Act::SearchPrev,
            id: "search_prev",
            keys: &["N"],
            label: "The previous match",
        },
        Binding {
            action: Act::ByteOrder,
            id: "byte_order",
            keys: &["t"],
            label: "Read numbers little-endian, or big-endian",
        },
        Binding {
            action: Act::ToggleEditing,
            id: "toggle_editing",
            keys: &["i"],
            label: "Turn editing on, or off",
        },
        Binding {
            action: Act::SwitchColumn,
            id: "switch_column",
            keys: &["TAB"],
            label: "Type in the hex column, or the character column",
        },
        Binding {
            action: Act::Paste,
            id: "paste",
            keys: &["p"],
            label: "While editing: write what was copied over the bytes from the cursor",
        },
        Binding {
            action: Act::Undo,
            id: "undo_edit",
            keys: &["u"],
            label: "While editing: take the last edit back",
        },
        Binding {
            action: Act::Redo,
            id: "redo_edit",
            keys: &["C-r"],
            label: "While editing: make an edit taken back again",
        },
        Binding {
            action: Act::Save,
            id: "save",
            keys: &["C-S-s"],
            label: "Write the file",
        },
    ],
    configurable: true,
    title: "Hex",
};

/// Every key table of this surface, for the Keys editor to list.
pub const KEY_TABLES: &[&dyn Listed] = &[&KEYS];

/// What the help heads what typing does with.
const TYPING_GROUP: &str = "Hex: Typing";

/// What typing does while editing, for the help: typed text, not keys of
/// the table.
const TYPING_HELP: [(&str, &str); 2] = [
    (
        "0-9  a-f",
        "While editing the hex: write the half of the byte under the cursor",
    ),
    (
        "any character",
        "While editing the characters: write its bytes from the cursor",
    ),
];

// ========================================================================
// Data Structures
// ========================================================================

/// What a key of the viewer's own does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Act {
    ByteAfter,
    ByteBefore,
    ByteOrder,
    Copy,
    CopyText,
    GotoOffset,
    Leave,
    Paste,
    Redo,
    RowEnd,
    RowStart,
    Save,
    Search,
    SearchBack,
    SearchNext,
    SearchPrev,
    Select,
    SwitchColumn,
    ToggleEditing,
    Top,
    Undo,
}

/// A file's bytes in a tab.
#[derive(Debug)]
pub struct HexEditor {
    bytes: Vec<u8>,
    /// The byte the cursor is on.
    cursor: usize,
    /// Whether digits write bytes.
    editing: bool,
    /// Whether the inspector reads numbers most significant byte first.
    big_endian: bool,
    /// Whether the next digit writes the byte's low half, the high one
    /// having been written.
    low: bool,
    list: ListView<usize>,
    /// Whether the file was not on disk when last read.
    missing: bool,
    nav: VimNav,
    notice: Option<HexNotice>,
    path: PathBuf,
    /// Whether the file's bytes were read. A file too large or unreadable
    /// shows nothing, and writing that nothing back would empty it.
    loaded: bool,
    /// The keys of a sequence typed so far (`g`), while they wait for
    /// the rest.
    pending: Vec<Key>,
    /// How many bytes each row shows, as many groups as the pane fits.
    per_row: usize,
    /// The last search, kept for `n` and `N` after it stops showing.
    search: Option<HexSearch>,
    /// The byte the selection started on, while selecting.
    selecting: Option<usize>,
    /// The edits taken back, the latest last, to make again.
    redo: Vec<Change>,
    /// How many edits [`Self::undo`] held when the bytes were last the
    /// file's; `None` once those edits can no longer be got back to.
    saved: Option<usize>,
    /// Whether the bytes were let go, buried with nothing unsaved, to be
    /// read afresh once shown again.
    shed: bool,
    /// What the file looked like as last read or written.
    stamp: FileStamp,
    /// Whether typing writes characters, in the character column, rather
    /// than hex digits.
    text_column: bool,
    /// The edits made, the latest last, to take back.
    undo: Vec<Change>,
    /// Whether the pane is wide enough for the inspector beside the rows.
    beside: bool,
    /// How wide a text column was drawn last, in pixels, so a click finds
    /// its byte.
    cell_px: f32,
    /// The page's view, which the viewer is the state of.
    view: ViewSlot<HexEditor>,
}

/// One edit of the bytes, to take back or make again: where it starts, and
/// the bytes there before and after it, as many of each.
#[derive(Clone, Debug)]
struct Change {
    after: Vec<u8>,
    at: usize,
    before: Vec<u8>,
}

/// A search over the bytes: what was typed, the bytes it looks for, and
/// where it stands, counted once each time it runs or steps.
#[derive(Clone, Debug)]
struct HexSearch {
    /// The match the cursor went to, where it starts.
    found: Option<usize>,
    /// The bytes looked for.
    pattern: Vec<u8>,
    /// What was typed for them.
    query: String,
    /// Whether it runs backward (`?`).
    reverse: bool,
    /// Whether the search shows, until `Esc` ends it.
    shown: bool,
    /// How many matches the bytes hold.
    total: usize,
    /// The found match's place among them, from one.
    index: usize,
}

/// What one tab's view of the bytes keeps while another tab on them is the
/// one acted on: the byte the cursor is on and the rows scrolled to. The
/// bytes, what was written, and whether digits write are the file's, so
/// every tab on it shares them.
#[derive(Clone, Debug)]
struct HexView {
    cursor: usize,
    list: ListView<usize>,
    low: bool,
    selecting: Option<usize>,
}

// ========================================================================
// HexEditor
// ========================================================================

impl HexEditor {
    /// Move the cursor by `motion` over the rows, keeping its column.
    fn apply_motion(&mut self, motion: CursorMove) {
        self.list.apply_motion(motion);
        let row = self.list.cursor();
        let at = row * self.per_row + self.cursor % self.per_row;
        self.cursor = at.min(self.bytes.len().saturating_sub(1));
        self.low = false;
    }

    /// The bytes of the file at `path`.
    pub fn new(path: PathBuf) -> Self {
        let mut editor = Self {
            bytes: Vec::new(),
            cursor: 0,
            editing: false,
            big_endian: false,
            low: false,
            list: ListView::new(),
            missing: false,
            nav: VimNav::new(),
            loaded: false,
            notice: None,
            path,
            pending: Vec::new(),
            per_row: DEFAULT_PER_ROW,
            redo: Vec::new(),
            saved: Some(0),
            search: None,
            selecting: None,
            shed: false,
            stamp: FileStamp::default(),
            text_column: false,
            undo: Vec::new(),
            beside: false,
            cell_px: 0.0,
            view: ViewSlot::new(),
        };
        editor.read();
        editor
    }

    /// Read the file's bytes, as they are now, keeping the cursor on the
    /// byte it was on where the file still reaches.
    fn read(&mut self) {
        self.stamp = text_file::stamp_of(&self.path).unwrap_or_default();
        let meta = std::fs::metadata(&self.path);
        self.missing = meta
            .as_ref()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        let read = match meta {
            Ok(meta) if meta.len() > MAX_BYTES => Err(HexNotice::TooLarge),
            _ => std::fs::read(&self.path).map_err(|e| HexNotice::Failed(e.to_string())),
        };
        let (bytes, notice) = match read {
            Ok(bytes) => (Some(bytes), None),
            Err(notice) => (None, Some(notice)),
        };
        self.loaded = bytes.is_some();
        self.bytes = bytes.unwrap_or_default();
        self.notice = notice;
        self.shed = false;
        // Read only while nothing is unsaved, the bytes are the file's.
        self.saved = Some(self.undo.len());
        self.lay_rows();
    }

    /// Key the rows for the bytes as many to a row as it holds now, the
    /// cursor's row the list's.
    fn lay_rows(&mut self) {
        self.list.set_keys((0..self.list_len()).collect());
        self.move_to(self.cursor);
    }

    /// Put the cursor on byte `at`, the row following it.
    fn move_to(&mut self, at: usize) {
        self.cursor = at.min(self.bytes.len().saturating_sub(1));
        self.low = false;
        self.list.set_cursor(self.cursor / self.per_row);
    }

    /// Write `digit` into the half of the byte under the cursor it goes to,
    /// moving on to the next byte once both halves are written: the two
    /// halves one edit.
    fn write_digit(&mut self, digit: u8) {
        let Some(&byte) = self.bytes.get(self.cursor) else {
            return;
        };
        if !self.low {
            self.change(self.cursor, &[(digit << 4) | (byte & 0x0f)]);
            self.low = true;
            return;
        }
        let written = (byte & 0xf0) | digit;
        self.bytes[self.cursor] = written;
        if let Some(last) = self.undo.last_mut() {
            last.after = vec![written];
        }
        self.count_search();
        self.move_to(self.cursor + 1);
    }

    /// Write `typed`'s bytes from the cursor, as the character column
    /// shows them, moving past them.
    fn write_char(&mut self, typed: char) {
        let mut buf = [0u8; 4];
        let written = self.change(self.cursor, typed.encode_utf8(&mut buf).as_bytes());
        self.move_to(self.cursor + written);
    }

    /// Write `text`, copied, over the bytes from the selection's start or
    /// the cursor: hex digits as the bytes they spell, anything else as
    /// its text, as a search reads it; none past the file's end.
    fn paste(&mut self, text: &str) {
        let Some(bytes) = Self::parse_pattern(text) else {
            return;
        };
        let at = match self.selecting.take() {
            Some(anchor) => anchor.min(self.cursor),
            None => self.cursor,
        };
        let written = self.change(at, &bytes);
        self.move_to(at);
        self.notice = Some(match written < bytes.len() {
            true => HexNotice::PastedToEnd(written),
            false => HexNotice::Pasted(written),
        });
    }

    /// Write `bytes` over the file's from `at`, as far as its end, as one
    /// edit to take back; how many were written.
    fn change(&mut self, at: usize, bytes: &[u8]) -> usize {
        let end = at.saturating_add(bytes.len()).min(self.bytes.len());
        if at >= end {
            return 0;
        }
        let after = bytes[..end - at].to_vec();
        let before = self.bytes[at..end].to_vec();
        self.bytes[at..end].copy_from_slice(&after);
        // An edit made after taking back past the save leaves the saved
        // bytes out of reach.
        if self.saved.is_some_and(|saved| saved > self.undo.len()) {
            self.saved = None;
        }
        self.undo.push(Change { after, at, before });
        self.redo.clear();
        self.count_search();
        end - at
    }

    /// Take the last edit back (`undo`), or make the last taken back
    /// again, the cursor going to it.
    fn step_history(&mut self, undo: bool) {
        let (from, to) = match undo {
            true => (&mut self.undo, &mut self.redo),
            false => (&mut self.redo, &mut self.undo),
        };
        let Some(change) = from.pop() else {
            self.notice = Some(match undo {
                true => HexNotice::NothingToTakeBack,
                false => HexNotice::NothingToRedo,
            });
            return;
        };
        let bytes = match undo {
            true => &change.before,
            false => &change.after,
        };
        let end = (change.at + bytes.len()).min(self.bytes.len());
        self.bytes[change.at..end].copy_from_slice(&bytes[..end - change.at]);
        let at = change.at;
        to.push(change);
        self.move_to(at);
        self.count_search();
    }

    /// Whether the bytes differ from the file's as last read or written.
    fn changed(&self) -> bool {
        self.saved != Some(self.undo.len())
    }

    /// Write the bytes back to the file, asking first where another program
    /// has changed it since it was read.
    fn save(&mut self) -> EditorOutcome {
        if !self.loaded {
            self.notice = Some(HexNotice::NeverRead);
            return EditorOutcome::Consumed;
        }
        if text_file::is_stale(&self.path, &self.stamp) {
            return EditorOutcome::Confirm(notice::overwrite_question(&self.path));
        }
        self.write_over();
        EditorOutcome::Consumed
    }

    /// Write the bytes over whatever the file holds.
    fn write_over(&mut self) {
        match text_file::write_user_file(&self.path, &self.bytes) {
            Ok(stamp) => {
                self.stamp = stamp;
                self.saved = Some(self.undo.len());
                // A digit typed next starts an edit of its own.
                self.low = false;
                self.notice = Some(HexNotice::Wrote(self.bytes.len()));
            }
            Err(e) => self.notice = Some(HexNotice::Failed(e.to_string())),
        }
    }

    /// The bytes lit: the selection while selecting, the match the cursor
    /// is on while a search shows, else the cursor's byte.
    fn lit(&self) -> Range<usize> {
        if let Some(anchor) = self.selecting {
            return anchor.min(self.cursor)..anchor.max(self.cursor) + 1;
        }
        let found = self
            .search
            .as_ref()
            .filter(|search| search.shown && search.found == Some(self.cursor));
        match found {
            Some(search) => self.cursor..self.cursor + search.pattern.len(),
            None => self.cursor..self.cursor + 1,
        }
    }

    /// The bytes the copy keys copy: the selection, else the cursor's byte.
    fn chosen(&self) -> &[u8] {
        let range = match self.selecting {
            Some(_) => self.lit(),
            None => self.cursor..self.cursor + 1,
        };
        let end = range.end.min(self.bytes.len());
        &self.bytes[range.start.min(end)..end]
    }

    /// Row `index` as the view shows it: its offset, its bytes (a gap after
    /// each group), and what they read as, the lit bytes lit in both
    /// columns; a click on a byte puts the cursor on it.
    fn row_view(&self, index: usize) -> Element<'_, Self> {
        let start = index * self.per_row;
        let end = (start + self.per_row).min(self.bytes.len());
        let bytes = &self.bytes[start..end];
        let lit = self.lit();
        let (from, to) = (lit.start.max(start), lit.end.min(end));
        let lit = (from < to).then(|| from - start..to - start);
        let hex: Vec<String> = bytes
            .iter()
            .enumerate()
            .map(|(at, byte)| match at > 0 && at % GROUP == 0 {
                true => format!(" {byte:02x} "),
                false => format!("{byte:02x} "),
            })
            .collect();
        let chars: Vec<String> = bytes
            .iter()
            .map(|byte| shown_char(*byte).to_string())
            .collect();
        let pad = hex_cols(self.per_row).saturating_sub(hex.iter().map(String::len).sum());
        let mut parts = vec![text(format!("{start:08x}  ")).monospace().muted().into()];
        parts.extend(self.lit_run(&hex, lit.clone(), " ".repeat(pad), self.tone(false)));
        parts.push(text(" \u{2502}").monospace().muted().into());
        parts.extend(self.lit_run(&chars, lit, String::new(), self.tone(true)));
        parts.push(text("\u{2502}").monospace().muted().into());
        row(parts)
            .gap(Space::Text(0.0))
            .align(Align::Start)
            .padding(ROW_PAD_COLS as f32, 0.0)
            .on_pointer_press(move |hex: &mut Self, press: Press| hex.click(index, press.point.x))
    }

    /// The color the lit bytes take in the character column (`chars`) or
    /// the hex one: the accent in the column typing writes, while editing
    /// with nothing selected.
    fn tone(&self, chars: bool) -> ThemeToken {
        match self.editing && self.selecting.is_none() && self.text_column == chars {
            true => ThemeToken::Accent,
            false => ThemeToken::Selection,
        }
    }

    /// `pieces` as text, those in `lit` (a run of a row's bytes) on `tone`,
    /// with `tail` after.
    fn lit_run<'a>(
        &self,
        pieces: &[String],
        lit: Option<Range<usize>>,
        tail: String,
        tone: ThemeToken,
    ) -> Vec<Element<'a, Self>> {
        let Some(lit) = lit else {
            return vec![text(pieces.concat() + &tail).monospace().into()];
        };
        let run = pieces[lit.clone()].concat();
        let shown = run.trim();
        let lead = &run[..run.find(shown).unwrap_or(0)];
        let trail = &run[lead.len() + shown.len()..];
        vec![
            text(pieces[..lit.start].concat() + lead).monospace().into(),
            row([text(shown.to_string()).monospace().into()])
                .width(Extent::Auto)
                .background(tone)
                .corners(Corners::Control),
            text(trail.to_string() + &pieces[lit.end..].concat() + &tail)
                .monospace()
                .into(),
        ]
    }

    /// A click on row `index`, `x` pixels from its left edge: the cursor
    /// goes to the byte there, typing to the column clicked.
    fn click(&mut self, index: usize, x: f32) {
        self.list.view_mut().release();
        if self.cell_px <= 0.0 {
            return;
        }
        let col = (x / self.cell_px) as usize;
        if let Some((byte, chars)) = byte_at_col(col.saturating_sub(ROW_PAD_COLS), self.per_row) {
            self.text_column = chars;
            self.move_to(index * self.per_row + byte);
        }
    }

    /// The card reading the bytes at the cursor, in the byte order chosen:
    /// where it is, what is selected, the byte in each base, the character
    /// it starts, and the numbers of each width starting there.
    fn inspector(&self) -> Element<'_, Self> {
        let byte = self.bytes.get(self.cursor).copied().unwrap_or(0);
        let fact = |label: &'static str, value: String, about: &'static str| {
            item(label).trailing(text(value).monospace()).tooltip(about)
        };
        let mut card = section("Inspector").item(fact(
            "Offset",
            format!("0x{:x} \u{b7} {}", self.cursor, self.cursor),
            "Where the cursor is, in hex and in decimal",
        ));
        if self.selecting.is_some() {
            let lit = self.lit();
            card = card.item(fact(
                "Selected",
                format!("{} \u{b7} 0x{:x}-0x{:x}", lit.len(), lit.start, lit.end - 1),
                "How many bytes are selected, and from where to where",
            ));
        }
        card = card
            .item(fact(
                "u8 \u{b7} i8",
                pair(u64::from(byte), i64::from(byte as i8)),
                "The byte as an unsigned and a signed number",
            ))
            .item(fact(
                "Binary",
                format!("{:04b} {:04b}", byte >> 4, byte & 0x0f),
                "The byte's bits, the high half first",
            ))
            .item(fact(
                "UTF-8",
                utf8_at(&self.bytes, self.cursor),
                "The character the bytes from the cursor make, and its code point",
            ));
        for (label, len, about) in WORDS {
            let value = word_at(&self.bytes, self.cursor, len, self.big_endian)
                .map(|word| pair(word, signed(word, len)))
                .unwrap_or_else(|| NO_VALUE.to_string());
            card = card.item(fact(label, value, about));
        }
        for (label, len, about) in FLOATS {
            let value = word_at(&self.bytes, self.cursor, len, self.big_endian)
                .map(|word| float(word, len))
                .unwrap_or_else(|| NO_VALUE.to_string());
            card = card.item(fact(label, value, about));
        }
        let order = match self.big_endian {
            true => "Big-endian",
            false => "Little-endian",
        };
        card = card.item(
            item("Byte order")
                .trailing(text(order))
                .tooltip(ORDER_ABOUT)
                .on_press(|hex: &mut Self, _| {
                    hex.run(Act::ByteOrder);
                }),
        );
        column([card.into()])
    }

    /// An offset typed as a number, decimal or `0x` hex.
    fn parse_offset(text: &str) -> Option<usize> {
        let text = text.trim();
        match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            Some(hex) => usize::from_str_radix(hex, 16).ok(),
            None => text.parse().ok(),
        }
    }

    /// Make the bytes per row as many groups as `cols` text columns hold
    /// beside the inspector (or over it), keying the rows again when that
    /// changed.
    fn fit_width(&mut self, cols: usize) {
        self.beside = cols >= BESIDE_COLS;
        let inspector = match self.beside {
            true => INSPECTOR_COLS + INSPECTOR_GAP_COLS,
            false => 0,
        };
        let room = cols.saturating_sub(PAGE_MARGIN_COLS + inspector);
        let per_row = bytes_per_row(room);
        if per_row != self.per_row {
            self.per_row = per_row;
            self.lay_rows();
        }
    }

    /// The bytes `query` looks for: hex digits (spaces between allowed) as
    /// the bytes they spell, text in quotes as its bytes, any other text as
    /// its bytes; `None` for nothing.
    fn parse_pattern(query: &str) -> Option<Vec<u8>> {
        let query = query.trim();
        if let Some(quoted) = query
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
        {
            return (!quoted.is_empty()).then(|| quoted.as_bytes().to_vec());
        }
        let digits: String = query.chars().filter(|c| !c.is_whitespace()).collect();
        let is_hex = !digits.is_empty()
            && digits.len().is_multiple_of(2)
            && digits.chars().all(|c| c.is_ascii_hexdigit());
        match is_hex {
            true => (0..digits.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).ok())
                .collect(),
            false => (!query.is_empty()).then(|| query.as_bytes().to_vec()),
        }
    }

    /// Look for `query` from the cursor, forward or (`reverse`) backward,
    /// going to the match found.
    fn start_search(&mut self, query: String, reverse: bool) {
        let Some(pattern) = Self::parse_pattern(&query) else {
            return;
        };
        self.search = Some(HexSearch {
            found: None,
            pattern,
            query,
            reverse,
            shown: true,
            total: 0,
            index: 0,
        });
        self.step_search(false);
    }

    /// Go to the next match of the search in its direction, or (`against`)
    /// the other way, wrapping at the ends.
    fn step_search(&mut self, against: bool) {
        let Some(search) = self.search.as_mut() else {
            self.notice = Some(HexNotice::NothingSearched);
            return;
        };
        search.shown = true;
        let forward = search.reverse == against;
        let found = find(&self.bytes, &search.pattern, self.cursor, forward);
        search.found = found;
        match found {
            Some(at) => {
                self.selecting = None;
                self.move_to(at);
            }
            None => self.notice = Some(HexNotice::NotFound(search.query.clone())),
        }
        self.count_search();
    }

    /// Count the search's matches, and the found one's place among them:
    /// once each time it runs, steps, or the bytes change.
    fn count_search(&mut self) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let (total, before) = count(&self.bytes, &search.pattern, search.found);
        search.total = total;
        search.index = search.found.map_or(0, |_| before + 1);
    }

    /// The selected bytes, or the cursor's, to copy: as hex, else as text.
    fn copy(&mut self, as_text: bool) -> EditorOutcome {
        let bytes = self.chosen();
        let copied = match as_text {
            true => String::from_utf8_lossy(bytes).into_owned(),
            false => bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(" "),
        };
        self.notice = Some(HexNotice::Copied(bytes.len()));
        self.selecting = None;
        EditorOutcome::Yank(copied)
    }
}

impl LazySource<HexEditor> for HexEditor {
    fn count(&self) -> usize {
        self.list_len()
    }

    fn row(&self, index: usize) -> Element<'_, HexEditor> {
        self.row_view(index)
    }
}

impl HostedView for HexEditor {
    /// The heading saying whether the bytes are written and changed, over
    /// the rows that fit and the inspector beside them or under them.
    fn view(&self) -> Element<'_, Self> {
        let mut rows = vec![
            row([text(heading(self.per_row)).monospace().muted().into()])
                .padding(ROW_PAD_COLS as f32, 0.0),
            divider(),
        ];
        // The list's own keys go by the rows misty shows.
        let lines = lazy_column(self, self.list.cursor())
            .on_shown(|hex: &mut Self, shown| hex.list.view_mut().set_shown(shown));
        rows.push(lines.into());
        let rows = column(rows).gap(Space::Text(0.0)).grow(1.0);
        let body = match self.beside {
            true => row([
                rows,
                column([self.inspector()])
                    .width(Extent::Text(INSPECTOR_COLS as f32))
                    .shrink(0.0),
            ])
            // The rows take the whole height, the inspector at their top.
            .align(Align::Stretch)
            .gap(Space::Text(INSPECTOR_GAP_COLS as f32)),
            false => column([rows, self.inspector()]).gap(Space::Text(0.5)),
        };
        let mode = match self.editing {
            true => badge("editing", ThemeToken::Accent).tooltip(EDITING_ABOUT),
            false => badge("read only", ThemeToken::Muted).tooltip(READ_ONLY_ABOUT),
        };
        let mut shown = page(self.title()).action(mode);
        if self.changed() {
            let modified = badge("modified", ThemeToken::Warning).tooltip(MODIFIED_ABOUT);
            shown = shown.action(modified);
        }
        shown.filled(body).into()
    }
}

impl OwnView for HexEditor {
    fn view_slot(&mut self) -> &mut ViewSlot<Self> {
        &mut self.view
    }
}

impl Page for HexEditor {
    fn navigate(&mut self, nav: Nav) -> EditorOutcome {
        self.apply_motion(nav.motion());
        EditorOutcome::Consumed
    }

    /// Shown again after its bytes were let go, the viewer reads the file
    /// afresh.
    fn on_shown(&mut self) -> EditorOutcome {
        if self.shed {
            self.read();
        }
        EditorOutcome::Consumed
    }

    /// Going to an offset, and turning editing on or off; while editing,
    /// taking the last byte back and writing the file.
    fn context_items(&self) -> Vec<EditorMenuItem> {
        let key = |act: Act, label: &str| EditorMenuItem::bound_as(&KEYS, act, label);
        let toggle = match self.editing {
            true => "Turn Editing Off",
            false => "Turn Editing On",
        };
        let editing = present([
            key(Act::Paste, "Paste Over").filter(|_| self.editing),
            key(Act::Undo, "Undo Edit").filter(|_| self.editing && !self.undo.is_empty()),
            key(Act::Redo, "Redo Edit").filter(|_| self.editing && !self.redo.is_empty()),
            key(Act::Save, "Write File").filter(|_| self.changed()),
        ]);
        menu_groups([
            present([
                key(Act::GotoOffset, "Go to Offset…"),
                key(Act::Search, "Find Bytes…"),
            ]),
            present([
                key(Act::Copy, "Copy as Hex"),
                key(Act::CopyText, "Copy as Text"),
            ]),
            present([key(Act::ToggleEditing, toggle).filter(|_| self.loaded)]),
            editing,
        ])
    }

    fn title(&self) -> String {
        let name = self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        format!("Hex {name}")
    }

    fn icon(&self) -> Option<IconKind> {
        Some(IconKind::Editor { kind: "hex" })
    }

    /// Misty draws the page; the grid under it is empty, its width kept for
    /// how many bytes a row shows and whether the inspector goes beside them.
    fn content(&mut self, _rows: usize, cols: usize, _wrap: bool) -> Frame {
        self.fit_width(cols);
        Frame::new(vec![Row::new()])
    }

    fn is_view(&self) -> bool {
        true
    }

    fn draw_view(&mut self, frame: &mut MistyFrame, area: Rect, theme: &Theme) {
        self.cell_px = frame.cell_metrics().width;
        self.draw_own_view(frame, area, theme);
    }

    fn cursor_at(&self, point: misty::Point) -> Option<misty::CursorIcon> {
        self.view.cursor_at(point)
    }

    fn view_input(&mut self, input: &Input, cx: &mut EventCx<'_>) -> Option<EditorOutcome> {
        self.own_view_input(input, cx)
            .then_some(EditorOutcome::Consumed)
    }

    fn view_access_action(&mut self, action: AccessAction) -> Option<EditorOutcome> {
        self.own_access_action(action)
            .then_some(EditorOutcome::Consumed)
    }

    fn view_about_to_wait(&mut self, cx: &mut EventCx<'_>) -> Option<Instant> {
        self.own_view_about_to_wait(cx)
    }

    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        self.list.view_mut().release();
        // While editing, a hex digit in the hex column and any character in
        // the character column are typed, not commands.
        // key-table: typed text.
        if let (true, (Mods::NONE, KeyCode::Char(c))) =
            (self.editing && self.pending.is_empty(), key.chord())
        {
            if self.text_column && !c.is_control() {
                self.write_char(c);
                return EditorOutcome::Consumed;
            }
            if !self.text_column && c.is_ascii_hexdigit() {
                self.write_digit(c.to_digit(16).unwrap_or(0) as u8);
                return EditorOutcome::Consumed;
            }
        }
        self.pending.push(*key);
        match table::lookup(&KEYS, &self.pending) {
            TableMatch::Prefix => return EditorOutcome::Consumed,
            TableMatch::Exact(act) => {
                self.pending.clear();
                if !matches!(act, Act::Paste | Act::Redo | Act::Undo) || self.editing {
                    return self.run(act);
                }
                self.notice = Some(HexNotice::NotEditing);
                return EditorOutcome::Consumed;
            }
            // The rest of a sequence that is none of the table's is dropped.
            TableMatch::Miss if self.pending.len() > 1 => {
                self.pending.clear();
                return EditorOutcome::Consumed;
            }
            TableMatch::Miss => self.pending.clear(),
        }
        match self.nav.row_key(key) {
            VimKey::Motion(motion) => self.apply_motion(motion),
            VimKey::Pending => {}
            VimKey::Unhandled => return EditorOutcome::Ignored,
        }
        EditorOutcome::Consumed
    }

    fn on_paste(&mut self, text: String) -> EditorOutcome {
        self.paste(&text);
        EditorOutcome::Consumed
    }

    fn on_prompt(&mut self, reply: PromptReply) -> EditorOutcome {
        match (reply.tag, reply.answer) {
            (ASK_OFFSET, Some(answer)) => {
                match Self::parse_offset(&answer).filter(|at| *at < self.bytes.len().max(1)) {
                    Some(at) => self.move_to(at),
                    None => self.notice = Some(HexNotice::NoSuchOffset),
                }
            }
            (ASK_SEARCH, Some(query)) => self.start_search(query, false),
            (ASK_SEARCH_BACK, Some(query)) => self.start_search(query, true),
            _ => {}
        }
        EditorOutcome::Consumed
    }

    fn shown_search(&self) -> Option<SearchReport> {
        let search = self.search.as_ref().filter(|search| search.shown)?;
        Some(SearchReport {
            index: search.index,
            query: search.query.clone(),
            reverse: search.reverse,
            total: search.total,
        })
    }

    fn end_search(&mut self) {
        if let Some(search) = self.search.as_mut() {
            search.shown = false;
        }
    }

    /// Bytes are looked for as they are.
    fn own_search_case(&self) -> Option<FindCase> {
        Some(FindCase::Sensitive)
    }

    fn visit_viewports(&mut self, visit: &mut dyn FnMut(&mut Viewport)) {
        visit(self.list.view_mut());
    }

    fn keys(&self) -> Vec<KeyHelp> {
        let mut rows = table::help(&KEYS);
        rows.extend(TYPING_HELP.iter().map(|(keys, label)| KeyHelp {
            group: TYPING_GROUP.to_string(),
            keys: keys.to_string(),
            label: label.to_string(),
        }));
        rows.extend(VimNav::help());
        rows
    }

    /// The one question asked: whether to write over another program's
    /// change.
    fn on_confirm(&mut self, yes: bool) -> EditorOutcome {
        if yes {
            self.write_over();
        }
        EditorOutcome::Consumed
    }

    fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take().map(HexNotice::into_notice)
    }

    fn status(&self) -> EditorStatus {
        let byte = self.bytes.get(self.cursor).copied().unwrap_or(0);
        let mut segments = vec![
            format!("0x{:x} ({})", self.cursor, self.cursor),
            format!("{byte:02x} = {byte}"),
            format!("{} bytes", self.bytes.len()),
        ];
        if self.selecting.is_some() {
            segments.insert(0, format!("{} selected", self.lit().len()));
        }
        if self.editing {
            let column = match self.text_column {
                true => "Editing characters",
                false => "Editing hex",
            };
            segments.insert(0, column.to_string());
        }
        EditorStatus {
            mode: None,
            segments,
        }
    }

    fn header_path(&self) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    fn cwd(&self) -> Option<PathBuf> {
        self.path.parent().map(Path::to_path_buf)
    }
}

impl Editor for HexEditor {
    /// The file was not there when last read.
    fn is_missing_on_disk(&self) -> bool {
        self.missing
    }

    /// The file.
    fn presence_path(&self) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    fn set_missing_on_disk(&mut self, missing: bool) {
        self.missing = missing;
    }

    fn is_dirty(&self) -> bool {
        self.changed()
    }

    /// Buried with nothing unsaved, the viewer lets the bytes and their
    /// undo go; with edits unsaved, it keeps them all.
    fn shed_caches(&mut self) {
        if self.changed() || !self.loaded {
            return;
        }
        self.bytes = Vec::new();
        self.undo = Vec::new();
        self.redo = Vec::new();
        self.shed = true;
    }

    fn holds_file(&self, path: &Path) -> bool {
        self.path == path
    }

    fn address(&self) -> Option<String> {
        Some(winter_model::path::abbreviate_home(&self.path))
    }

    /// The file whose bytes show, never the folder it is in.
    fn file_reference(&self) -> Option<String> {
        Some(winter_model::path::abbreviate_home(&self.path))
    }

    fn snapshot(&self) -> Option<winter_model::editor::OpenTarget> {
        Some(winter_model::editor::OpenTarget::file(self.path.clone()))
    }

    fn save_view(&self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(HexView {
            cursor: self.cursor,
            list: self.list.clone(),
            low: self.low,
            selecting: self.selecting,
        }))
    }

    fn restore_view(&mut self, state: Box<dyn std::any::Any>) {
        let Ok(view) = state.downcast::<HexView>() else {
            return;
        };
        self.cursor = view.cursor;
        self.list = view.list;
        self.low = view.low;
        self.selecting = view.selecting;
        // The other tab may have laid the rows for another width.
        self.lay_rows();
    }
}

impl HexEditor {
    /// Carry out `act`, a key of the viewer's own.
    fn run(&mut self, act: Act) -> EditorOutcome {
        match act {
            Act::ByteAfter => self.move_to(self.cursor + 1),
            Act::ByteBefore => self.move_to(self.cursor.saturating_sub(1)),
            Act::ByteOrder => self.big_endian = !self.big_endian,
            Act::Copy => return self.copy(false),
            Act::CopyText => return self.copy(true),
            Act::GotoOffset => {
                return EditorOutcome::Prompt(PromptRequest {
                    initial: String::new(),
                    label: "Go to offset: ".to_string(),
                    mode: PromptMode::Text,
                    tag: ASK_OFFSET,
                });
            }
            Act::RowEnd => {
                self.move_to(self.cursor - self.cursor % self.per_row + self.per_row - 1);
            }
            Act::RowStart => self.move_to(self.cursor - self.cursor % self.per_row),
            Act::Save => return self.save(),
            Act::Search | Act::SearchBack => {
                let reverse = act == Act::SearchBack;
                return EditorOutcome::Prompt(PromptRequest {
                    initial: String::new(),
                    label: match reverse {
                        true => "?".to_string(),
                        false => "/".to_string(),
                    },
                    mode: PromptMode::Search { reverse },
                    tag: match reverse {
                        true => ASK_SEARCH_BACK,
                        false => ASK_SEARCH,
                    },
                });
            }
            Act::SearchNext => self.step_search(false),
            Act::SearchPrev => self.step_search(true),
            Act::Leave if self.selecting.take().is_some() => {}
            Act::Leave if self.editing => {
                self.editing = false;
                self.notice = Some(HexNotice::Editing(false));
            }
            // Neither selecting nor editing, `Esc` is the window's, which
            // ends a search shown.
            Act::Leave => return EditorOutcome::Ignored,
            Act::Paste => return EditorOutcome::Paste,
            Act::Redo => self.step_history(false),
            Act::SwitchColumn => {
                self.text_column = !self.text_column;
                self.low = false;
            }
            Act::Select => {
                self.selecting = match self.selecting {
                    Some(_) => None,
                    None => Some(self.cursor),
                };
            }
            Act::ToggleEditing => {
                self.editing = !self.editing;
                self.notice = Some(HexNotice::Editing(self.editing));
            }
            Act::Top => self.move_to(0),
            Act::Undo => self.step_history(true),
        }
        EditorOutcome::Consumed
    }

    /// How many rows the bytes take.
    fn list_len(&self) -> usize {
        self.bytes.len().div_ceil(self.per_row).max(1)
    }
}

// ========================================================================
// Hex
// ========================================================================

/// The hex viewer as a tool Winter builds in and may switch off.
pub struct Hex;

impl BuiltIn for Hex {
    fn id(&self) -> &'static str {
        "hex"
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.viewer(FileViewer {
            claims: |_| false,
            header_icons: &[],
            icon: "file/binary",
            key_tables: KEY_TABLES,
            name: "hex",
            offers: |_| true,
            open: |path, _| Box::new(HexEditor::new(path)),
            page_text: None,
            prepare: None,
            show_mark: None,
            shows_any_bytes: true,
            title: "Hex",
        });
    }
}

// ========================================================================
// Functions
// ========================================================================

/// `byte` as the character column shows it: itself where it reads as a
/// character, [`UNPRINTABLE`] where it does not.
fn shown_char(byte: u8) -> char {
    match byte.is_ascii_graphic() || byte == b' ' {
        true => byte as char,
        false => UNPRINTABLE,
    }
}

/// The text columns a row's hex takes for `per_row` bytes: three to a
/// byte, and a gap between groups.
fn hex_cols(per_row: usize) -> usize {
    per_row * 3 + per_row.div_ceil(GROUP).saturating_sub(1)
}

/// How many bytes a row of `cols` text columns shows: as many whole groups
/// as fit, from one group to [`MAX_PER_ROW`].
fn bytes_per_row(cols: usize) -> usize {
    let fits = |per_row: usize| ROW_FRAME_COLS + hex_cols(per_row) + per_row <= cols;
    (GROUP..=MAX_PER_ROW)
        .step_by(GROUP)
        .take_while(|per_row| fits(*per_row))
        .last()
        .unwrap_or(GROUP)
}

/// What the headings over rows of `per_row` bytes say: the offset, each
/// byte's place in the row, and the characters.
fn heading(per_row: usize) -> String {
    let mut line = format!("{:<OFFSET_COLS$}", "offset");
    for at in 0..per_row {
        if at > 0 && at % GROUP == 0 {
            line.push(' ');
        }
        line.push_str(&format!("{at:02x} "));
    }
    line + "  ascii"
}

/// Which of a row's `per_row` bytes text column `col` of the row is on, and
/// whether in the character column rather than the hex one (a gap after
/// each group); `None` over the offset, the gaps, and the borders.
fn byte_at_col(col: usize, per_row: usize) -> Option<(usize, bool)> {
    let hex = col.checked_sub(OFFSET_COLS)?;
    let hex_width = hex_cols(per_row);
    if hex < hex_width {
        // Each group is three columns a byte, then a gap column.
        let span = GROUP * 3 + 1;
        let (group, within) = (hex / span, hex % span);
        let byte = group * GROUP + (within / 3).min(GROUP - 1);
        return (within < GROUP * 3 && byte < per_row).then_some((byte, false));
    }
    // The character column starts past the hex and its border.
    let chars = hex.checked_sub(hex_width + 2)?;
    (chars < per_row).then_some((chars, true))
}

/// The `len` bytes of `bytes` from `at` read as a number, most significant
/// first when `big_endian`; `None` past the end.
fn word_at(bytes: &[u8], at: usize, len: usize, big_endian: bool) -> Option<u64> {
    let word = bytes.get(at..at.checked_add(len)?)?;
    let mut wide = [0u8; 8];
    Some(match big_endian {
        true => {
            wide[8 - len..].copy_from_slice(word);
            u64::from_be_bytes(wide)
        }
        false => {
            wide[..len].copy_from_slice(word);
            u64::from_le_bytes(wide)
        }
    })
}

/// `word`, a number of `len` bytes, read as a signed one.
fn signed(word: u64, len: usize) -> i64 {
    let shift = 64 - 8 * len as u32;
    ((word << shift) as i64) >> shift
}

/// `word`, a number of `len` bytes (four or eight), read as a float: in
/// scientific notation when very small or very large, which written out
/// would run to dozens of digits.
fn float(word: u64, len: usize) -> String {
    let value = match len {
        4 => f64::from(f32::from_bits(word as u32)),
        _ => f64::from_bits(word),
    };
    let size = value.abs();
    let plain =
        size == 0.0 || !size.is_finite() || (FLOAT_PLAIN_MIN..FLOAT_PLAIN_MAX).contains(&size);
    match (plain, len) {
        (true, 4) => format!("{}", value as f32),
        (true, _) => format!("{value}"),
        (false, 4) => format!("{:e}", value as f32),
        (false, _) => format!("{value:e}"),
    }
}

/// An unsigned and a signed reading of one number, once when they agree.
fn pair(unsigned: u64, signed: i64) -> String {
    match i64::try_from(unsigned) == Ok(signed) {
        true => unsigned.to_string(),
        false => format!("{unsigned} \u{b7} {signed}"),
    }
}

/// The character the UTF-8 bytes from `at` make, and its code point, or
/// [`NO_VALUE`] where they make none or one that does not show.
fn utf8_at(bytes: &[u8], at: usize) -> String {
    let start = bytes.get(at..).unwrap_or_default();
    let head = &start[..start.len().min(4)];
    let valid = match std::str::from_utf8(head) {
        Ok(text) => text,
        Err(error) => std::str::from_utf8(&head[..error.valid_up_to()]).unwrap_or_default(),
    };
    match valid.chars().next() {
        Some(c) if !c.is_control() => format!("{c} U+{:04X}", c as u32),
        Some(c) => format!("U+{:04X}", c as u32),
        None => NO_VALUE.to_string(),
    }
}

/// Where the next match of `pattern` in `bytes` starts, past `from` going
/// forward or before it going backward, wrapping round at the ends.
fn find(bytes: &[u8], pattern: &[u8], from: usize, forward: bool) -> Option<usize> {
    let starts = || {
        bytes
            .windows(pattern.len())
            .enumerate()
            .filter(|(_, window)| *window == pattern)
            .map(|(at, _)| at)
    };
    match forward {
        true => starts().find(|at| *at > from).or_else(|| starts().next()),
        false => starts()
            .take_while(|at| *at < from)
            .last()
            .or_else(|| starts().next_back()),
    }
}

/// How many matches of `pattern` `bytes` holds, and how many start before
/// `found`.
fn count(bytes: &[u8], pattern: &[u8], found: Option<usize>) -> (usize, usize) {
    let mut total = 0;
    let mut before = 0;
    for (at, window) in bytes.windows(pattern.len().max(1)).enumerate() {
        if window == pattern {
            total += 1;
            before += usize::from(found.is_some_and(|found| at < found));
        }
    }
    (total, before)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use misty::testing::TestWindow;

    use super::*;
    use winter_model::editor::test_support::{assert_navigates, assert_shows_search};
    use winter_model::editor::test_support::{drawn, text_of};

    fn press(editor: &mut HexEditor, code: KeyCode, ctrl: bool) {
        editor.on_key(&Key {
            ctrl,
            ..Key::plain(code)
        });
    }

    /// `C-S-s`, Winter's save, as the window reports it.
    fn save(editor: &mut HexEditor) {
        editor.on_key(&Key {
            ctrl: true,
            shift: true,
            ..Key::plain(KeyCode::Char('S'))
        });
    }

    #[test]
    fn test_its_file_reference_is_the_file_not_its_folder() {
        let path = std::env::temp_dir().join("winter-hex-ref").join("data.bin");
        let hex = HexEditor::new(path.clone());
        assert_eq!(
            Editor::file_reference(&hex),
            Some(winter_model::path::abbreviate_home(&path))
        );
    }

    #[test]
    fn test_the_bytes_navigate_by_rows_and_keep_the_cursor_s_column() {
        let dir = std::env::temp_dir().join(format!("winter-hex-nav-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let path = dir.join("data.bin");
        std::fs::write(&path, vec![0u8; 4096]).expect("written");
        let mut hex = HexEditor::new(path);
        let _ = hex.on_shown();
        assert_navigates(&mut hex, |hex| hex.cursor);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_buried_clean_it_lets_the_bytes_go_and_reads_them_afresh_when_shown() {
        let dir = std::env::temp_dir().join(format!("winter-hex-shed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let path = dir.join("data.bin");
        std::fs::write(&path, [1u8, 2, 3]).expect("written");
        let mut hex = HexEditor::new(path.clone());
        hex.shed_caches();
        assert!(hex.bytes.is_empty(), "nothing held while buried");

        std::fs::write(&path, [9u8, 8, 7, 6]).expect("rewritten");
        let _ = hex.on_shown();
        assert_eq!(hex.bytes, [9, 8, 7, 6], "the file as it is now");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_buried_with_edits_unsaved_it_keeps_every_byte() {
        let dir = std::env::temp_dir().join(format!("winter-hex-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let path = dir.join("data.bin");
        std::fs::write(&path, [1u8, 2, 3]).expect("written");
        let mut hex = HexEditor::new(path.clone());
        hex.write_digit(0xf);
        hex.shed_caches();
        std::fs::write(&path, [0u8]).expect("rewritten");
        let _ = hex.on_shown();
        assert_eq!(hex.bytes, [0xf1, 2, 3], "the unsaved edit stays");
        assert!(hex.is_dirty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_column_of_a_row_is_on_the_byte_drawn_there() {
        for per_row in [16, 32] {
            let at = |col| byte_at_col(col, per_row);
            assert_eq!(at(0), None, "the offset");
            assert_eq!(at(OFFSET_COLS), Some((0, false)));
            assert_eq!(at(OFFSET_COLS + 3), Some((1, false)));
            // The eighth byte, then the gap, then the ninth.
            assert_eq!(at(OFFSET_COLS + 7 * 3), Some((7, false)));
            assert_eq!(at(OFFSET_COLS + 8 * 3), None, "the gap");
            assert_eq!(at(OFFSET_COLS + 8 * 3 + 1), Some((8, false)));
            let chars = OFFSET_COLS + hex_cols(per_row) + 2;
            assert_eq!(at(chars), Some((0, true)), "the character column");
            assert_eq!(at(chars + per_row - 1), Some((per_row - 1, true)));
            assert_eq!(at(chars + per_row), None, "the border");
        }
        assert_eq!(
            byte_at_col(OFFSET_COLS + 3 * 25 + 1, 32),
            Some((24, false)),
            "the fourth group"
        );
    }

    #[test]
    fn test_a_row_holds_as_many_groups_as_the_width_fits_and_the_heading_matches() {
        assert_eq!(bytes_per_row(0), GROUP, "never less than a group");
        assert_eq!(bytes_per_row(ROW_FRAME_COLS + hex_cols(16) + 16), 16);
        assert_eq!(bytes_per_row(ROW_FRAME_COLS + hex_cols(24) + 24 - 1), 16);
        assert_eq!(bytes_per_row(ROW_FRAME_COLS + hex_cols(24) + 24), 24);
        assert_eq!(bytes_per_row(10_000), MAX_PER_ROW);
        // The heading's byte numbers stand over the bytes of a row.
        let row = heading(24);
        let col = |name: &str| row.find(name).expect("in the heading");
        assert_eq!(col("00"), OFFSET_COLS);
        assert_eq!(byte_at_col(col("10"), 24), Some((16, false)));
        assert_eq!(byte_at_col(col("ascii"), 24), Some((0, true)));
        // A wide pane gives each row more bytes, and the cursor stays put.
        let (mut editor, path) = viewer("wide", &[7u8; 200]);
        editor.move_to(40);
        editor.content(40, 220, false);
        assert!(editor.beside);
        assert_eq!(editor.per_row, 40);
        assert_eq!((editor.cursor, editor.list.cursor()), (40, 1));
        editor.content(40, 60, false);
        assert!(!editor.beside);
        assert_eq!(editor.per_row, 8);
        assert_eq!((editor.cursor, editor.list.cursor()), (40, 5));
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn test_a_number_reads_in_the_byte_order_chosen_and_not_past_the_end() {
        let bytes = [0x01, 0x02, 0x03, 0x04];
        assert_eq!(word_at(&bytes, 0, 2, false), Some(0x0201));
        assert_eq!(word_at(&bytes, 0, 2, true), Some(0x0102));
        assert_eq!(word_at(&bytes, 0, 4, true), Some(0x0102_0304));
        assert_eq!(word_at(&bytes, 3, 2, false), None);
        assert_eq!(signed(0xfffe, 2), -2);
        assert_eq!(signed(0x7fff, 2), 0x7fff);
        assert_eq!(pair(200, -56), "200 \u{b7} -56");
        assert_eq!(pair(5, 5), "5", "once when they agree");
        assert_eq!(float(0x3f80_0000, 4), "1");
        assert_eq!(float(1e-300f64.to_bits(), 8), "1e-300", "no run of zeros");
        assert_eq!(float(f64::NAN.to_bits(), 8), "NaN");
        assert_eq!(utf8_at("é!".as_bytes(), 0), "é U+00E9");
        assert_eq!(utf8_at(&[0xff], 0), NO_VALUE, "no character");
        assert_eq!(
            utf8_at(&[0x0a], 0),
            "U+000A",
            "a control character is not drawn"
        );
    }

    #[test]
    fn test_writing_a_file_that_was_never_read_leaves_it_alone() {
        // Writing the empty bytes of a file too large or unreadable to show
        // would wipe it to nothing.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let dir =
                std::env::temp_dir().join(format!("winter-hex-unread-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("dir");
            let path = dir.join("locked.bin");
            std::fs::write(&path, b"keep me").expect("file");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o200)).expect("chmod");
            let mut editor = HexEditor::new(path.clone());
            save(&mut editor);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
                .expect("chmod back");
            assert_eq!(std::fs::read(&path).expect("reads"), b"keep me");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn test_a_row_shows_the_offset_the_bytes_and_what_they_read_as() {
        let dir = std::env::temp_dir().join(format!("winter-hex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("a.bin");
        std::fs::write(&path, b"Hello\x00\x01world, again!").expect("file");
        let mut editor = HexEditor::new(path.clone());
        let window = TestWindow::new(1400, 900);
        let shown = text_of(&drawn(&mut editor, &window));
        assert!(shown.contains("00000000  "), "{shown}");
        assert!(shown.contains("65 6c 6c 6f 00 01 77  6f"), "{shown}");
        assert!(shown.contains("ello..world, ag"), "{shown}");
        assert!(shown.contains("61 69 6e 21"), "{shown}");
        assert!(
            !shown.contains("00000010  "),
            "a wide pane holds 24 bytes a row: {shown}"
        );
        assert!(
            shown.contains("H U+0048"),
            "the inspector reads the first byte"
        );
        assert!(
            !shown.contains("File"),
            "no card repeating the header's path"
        );
        // A click on the second byte's hex, from the row's left edge, puts
        // the cursor there.
        let col = ROW_PAD_COLS + OFFSET_COLS + 3 + 1;
        editor.click(0, editor.cell_px * col as f32 + 1.0);
        assert_eq!(editor.cursor, 1);
        assert!(text_of(&drawn(&mut editor, &window)).contains("e U+0065"));
        press(&mut editor, KeyCode::Char('4'), false);
        assert_eq!(editor.bytes[1], b'e', "not editing yet");
        press(&mut editor, KeyCode::Char('i'), false);
        press(&mut editor, KeyCode::Char('4'), false);
        press(&mut editor, KeyCode::Char('1'), false);
        assert_eq!(editor.bytes[1], b'A');
        assert_eq!(editor.cursor, 2, "on to the next byte");
        press(&mut editor, KeyCode::Char('u'), false);
        assert_eq!(editor.bytes[1], b'e');
        press(&mut editor, KeyCode::Char('4'), false);
        press(&mut editor, KeyCode::Char('1'), false);
        save(&mut editor);
        assert_eq!(std::fs::read(&path).expect("written")[..2], *b"HA");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_saving_over_another_program_s_change_asks_first() {
        let path = std::env::temp_dir().join(format!("winter-hex-stale-{}", std::process::id()));
        std::fs::write(&path, "abc").expect("written");
        let mut editor = HexEditor::new(path.clone());
        std::fs::write(&path, "from elsewhere").expect("written");
        assert!(matches!(editor.save(), EditorOutcome::Confirm(_)));
        editor.on_confirm(false);
        assert_eq!(std::fs::read(&path).expect("reads"), b"from elsewhere");
        editor.save();
        editor.on_confirm(true);
        assert_eq!(std::fs::read(&path).expect("reads"), b"abc");
        assert!(matches!(editor.save(), EditorOutcome::Consumed));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_a_tab_s_cursor_comes_back_but_a_byte_written_in_another_stays() {
        // Two tabs on one file: each keeps its own cursor, and both see the
        // same bytes.
        let dir = std::env::temp_dir().join(format!("winter-hex-view-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("a.bin");
        std::fs::write(&path, [0u8; 64]).expect("file");
        let mut editor = HexEditor::new(path);
        let first = editor.save_view().expect("a view to keep");
        press(&mut editor, KeyCode::Char('j'), false);
        press(&mut editor, KeyCode::Char('i'), false);
        press(&mut editor, KeyCode::Char('f'), false);
        assert_eq!(
            editor.cursor, DEFAULT_PER_ROW,
            "the other tab went down a row"
        );
        editor.restore_view(first);
        assert_eq!(editor.cursor, 0, "and this one is where it was");
        assert_eq!(editor.list.cursor(), 0);
        assert_eq!(
            editor.bytes[DEFAULT_PER_ROW], 0xf0,
            "the byte the other tab wrote"
        );
        assert!(editor.editing, "editing is the file's, not the tab's");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_an_offset_is_read_in_decimal_or_hex() {
        assert_eq!(HexEditor::parse_offset("0x1f"), Some(31));
        assert_eq!(HexEditor::parse_offset("31"), Some(31));
        assert_eq!(HexEditor::parse_offset("zz"), None);
    }

    /// A viewer on a file of `bytes` in a directory of its own, `name`d.
    fn viewer(name: &str, bytes: &[u8]) -> (HexEditor, PathBuf) {
        let dir = std::env::temp_dir().join(format!("winter-hex-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("a.bin");
        std::fs::write(&path, bytes).expect("file");
        (HexEditor::new(path.clone()), path)
    }

    #[test]
    fn test_the_page_builds_only_the_lines_that_show() {
        winter_model::editor::test_support::assert_builds_only_what_shows(|lines| {
            let (mut editor, _) = viewer(&format!("lazy-{lines}"), &vec![0x41; lines * 16]);
            let _ = editor.on_shown();
            editor.on_tick(Instant::now());
            editor
        });
    }

    #[test]
    fn test_the_tables_keys_edit_take_back_and_write_a_byte() {
        let (mut editor, path) = viewer("keys", b"\x00\x00");
        press(&mut editor, KeyCode::Char('l'), false);
        assert_eq!(editor.cursor, 1);
        press(&mut editor, KeyCode::Char('i'), false);
        assert!(editor.editing);
        // A hex digit, even `0`, is typed while editing, not the row-start key.
        press(&mut editor, KeyCode::Char('f'), false);
        press(&mut editor, KeyCode::Char('0'), false);
        assert_eq!(editor.bytes[1], 0xf0);
        press(&mut editor, KeyCode::Char('u'), false);
        assert_eq!(editor.bytes[1], 0x00, "taken back");
        press(&mut editor, KeyCode::Char('a'), false);
        save(&mut editor);
        assert_eq!(std::fs::read(&path).expect("reads")[1] >> 4, 0xa, "written");
        // `i` is no hex digit, so it turns editing off again.
        press(&mut editor, KeyCode::Char('i'), false);
        assert!(!editor.editing);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn test_g_o_asks_for_an_offset_and_a_rebound_key_does_instead() {
        let (mut editor, path) = viewer("goto", b"abc");
        let g = Key::plain(KeyCode::Char('g'));
        assert_eq!(editor.on_key(&g), EditorOutcome::Consumed);
        assert!(matches!(
            editor.on_key(&Key::plain(KeyCode::Char('o'))),
            EditorOutcome::Prompt(_)
        ));
        let ids = HashMap::from([("goto_offset".to_string(), vec!["C-g".to_string()])]);
        table::set_overrides(HashMap::from([("hex".to_string(), ids)]));
        let ctrl_g = Key {
            ctrl: true,
            ..Key::plain(KeyCode::Char('g'))
        };
        assert!(
            matches!(editor.on_key(&ctrl_g), EditorOutcome::Prompt(_)),
            "the user's key"
        );
        editor.on_key(&g);
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Char('o'))),
            EditorOutcome::Consumed,
            "the default is gone"
        );
        table::set_overrides(HashMap::new());
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    /// What the prompt `tag` answers with `query`, as the window hands it.
    fn answer(editor: &mut HexEditor, tag: &'static str, query: &str) {
        editor.on_prompt(PromptReply {
            answer: Some(query.to_string()),
            tag,
        });
    }

    #[test]
    fn test_a_search_finds_hex_bytes_or_quoted_text_and_steps_round() {
        let (mut editor, path) = viewer("search", b"ab\xde\xadcdab\xde\xad");
        assert!(matches!(
            editor.on_key(&Key::plain(KeyCode::Char('/'))),
            EditorOutcome::Prompt(_)
        ));
        answer(&mut editor, ASK_SEARCH, "de ad");
        assert_eq!(editor.cursor, 2);
        assert_eq!(editor.lit(), 2..4, "the match lit");
        assert_shows_search(&mut editor, "de ad", |editor| {
            editor.on_key(&Key::plain(KeyCode::Char('n')));
        });
        assert_eq!(editor.cursor, 8, "n, the next match");
        press(&mut editor, KeyCode::Char('n'), false);
        assert_eq!(editor.cursor, 2, "round past the end to the first");
        press(&mut editor, KeyCode::Char('N'), false);
        assert_eq!(editor.cursor, 8, "back round to the last");
        let report = editor.shown_search().expect("shown");
        assert_eq!((report.index, report.total), (2, 2));
        answer(&mut editor, ASK_SEARCH, "\"cd\"");
        assert_eq!(editor.cursor, 4, "quoted, the text's bytes");
        answer(&mut editor, ASK_SEARCH, "zz");
        assert_eq!(editor.cursor, 4, "not found, the cursor stays");
        assert_eq!(HexEditor::parse_pattern("cafe"), Some(vec![0xca, 0xfe]));
        assert_eq!(HexEditor::parse_pattern("\"cafe\""), Some(b"cafe".to_vec()));
        assert_eq!(HexEditor::parse_pattern("PNG"), Some(b"PNG".to_vec()));
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn test_v_selects_bytes_and_y_and_capital_y_copy_them_as_hex_and_as_text() {
        let (mut editor, path) = viewer("copy", b"Hi!\x00");
        let key = |editor: &mut HexEditor, c: char| editor.on_key(&Key::plain(KeyCode::Char(c)));
        assert_eq!(key(&mut editor, 'y'), EditorOutcome::Yank("48".to_string()));
        key(&mut editor, 'v');
        key(&mut editor, 'l');
        key(&mut editor, 'l');
        assert_eq!(editor.lit(), 0..3);
        assert!(editor.status().segments[0].contains("3 selected"));
        assert_eq!(
            key(&mut editor, 'Y'),
            EditorOutcome::Yank("Hi!".to_string())
        );
        assert_eq!(editor.selecting, None, "a copy ends the selection");
        key(&mut editor, 'v');
        key(&mut editor, 'h');
        assert_eq!(
            key(&mut editor, 'y'),
            EditorOutcome::Yank("69 21".to_string())
        );
        key(&mut editor, 'v');
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Escape)),
            EditorOutcome::Consumed,
            "Esc stops selecting"
        );
        assert_eq!(editor.selecting, None);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn test_t_and_a_click_switch_the_byte_order_the_inspector_reads() {
        let (mut editor, path) = viewer("order", &[0x01, 0x02]);
        let window = TestWindow::new(1400, 900);
        let shown = |editor: &mut HexEditor| text_of(&drawn(editor, &window));
        assert!(shown(&mut editor).contains("513"), "0x0201, little-endian");
        press(&mut editor, KeyCode::Char('t'), false);
        assert!(editor.big_endian);
        assert!(shown(&mut editor).contains("258"), "0x0102, big-endian");
        assert!(shown(&mut editor).contains("Big-endian"));
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn test_tab_types_characters_and_esc_stops_editing() {
        let (mut editor, path) = viewer("chars", b"....");
        press(&mut editor, KeyCode::Char('i'), false);
        press(&mut editor, KeyCode::Tab, false);
        assert!(editor.text_column);
        // In the character column every character is typed, `i` and `u` too.
        for c in "iué".chars() {
            press(&mut editor, KeyCode::Char(c), false);
        }
        assert_eq!(editor.bytes, "iué".as_bytes(), "é is two bytes");
        assert_eq!(editor.cursor, 3, "the last byte: none past the end");
        press(&mut editor, KeyCode::Escape, false);
        assert!(!editor.editing, "Esc stops editing");
        assert!(editor.is_dirty());
        // A click on the hex column types hex there again.
        let col = ROW_PAD_COLS + OFFSET_COLS + 1;
        editor.cell_px = 10.0;
        editor.click(0, editor.cell_px * col as f32 + 1.0);
        assert!(!editor.text_column);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn test_p_writes_what_was_copied_over_the_bytes_as_far_as_the_end() {
        let (mut editor, path) = viewer("paste", &[0u8; 6]);
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Char('p'))),
            EditorOutcome::Consumed,
            "not editing: nothing asked for"
        );
        assert_eq!(
            editor.notice,
            Some(HexNotice::NotEditing),
            "and it says why"
        );
        press(&mut editor, KeyCode::Char('i'), false);
        assert_eq!(
            editor.on_key(&Key::plain(KeyCode::Char('p'))),
            EditorOutcome::Paste
        );
        editor.on_paste("de ad".to_string());
        assert_eq!(editor.bytes, [0xde, 0xad, 0, 0, 0, 0], "hex as its bytes");
        editor.move_to(2);
        editor.on_paste("\"ab\"".to_string());
        assert_eq!(&editor.bytes[2..4], b"ab", "quoted, the text");
        editor.move_to(4);
        editor.on_paste("xyz".to_string());
        assert_eq!(&editor.bytes[4..], b"xy", "never past the end");
        assert_eq!(editor.bytes.len(), 6, "the file keeps its size");
        assert_eq!(editor.notice, Some(HexNotice::PastedToEnd(2)));
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn test_u_and_ctrl_r_take_edits_back_and_make_them_again_and_say_when_saved() {
        let (mut editor, path) = viewer("history", &[0u8; 4]);
        let redo = Key {
            ctrl: true,
            ..Key::plain(KeyCode::Char('r'))
        };
        press(&mut editor, KeyCode::Char('i'), false);
        for c in "abcd".chars() {
            press(&mut editor, KeyCode::Char(c), false);
        }
        assert_eq!(editor.bytes[..2], [0xab, 0xcd]);
        save(&mut editor);
        assert!(!editor.is_dirty());
        press(&mut editor, KeyCode::Char('u'), false);
        assert_eq!(editor.bytes[..2], [0xab, 0x00], "both halves one edit");
        assert!(editor.is_dirty(), "no longer what was written");
        editor.on_key(&redo);
        assert_eq!(editor.bytes[..2], [0xab, 0xcd]);
        assert!(!editor.is_dirty(), "back to what was written");
        press(&mut editor, KeyCode::Char('u'), false);
        press(&mut editor, KeyCode::Char('u'), false);
        assert_eq!(editor.bytes[..2], [0x00, 0x00]);
        press(&mut editor, KeyCode::Char('f'), false);
        assert!(
            editor.redo.is_empty(),
            "a new edit drops what was taken back"
        );
        assert!(editor.is_dirty(), "and the saved bytes are out of reach");
        editor.on_key(&redo);
        assert_eq!(editor.notice, Some(HexNotice::NothingToRedo));
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn test_every_key_of_the_viewer_is_spelled_right() {
        assert_eq!(table::invalid_specs(&KEYS), Vec::<&str>::new());
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let (mut editor, _) = viewer("named", b"\x00\x01\x02");
        let frame =
            winter_model::editor::test_support::drawn(&mut editor, &TestWindow::new(1200, 800));
        let unnamed = misty::testing::unnamed_controls(&frame);
        assert!(unnamed.is_empty(), "{unnamed:?}");
        let mut window = TestWindow::new(1200, 800);
        let unlit = winter_model::editor::test_support::unlit(&mut editor, &mut window);
        assert!(unlit.is_empty(), "unlit under the pointer: {unlit:?}");
    }
}
