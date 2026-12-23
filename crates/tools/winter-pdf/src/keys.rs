//! The PDF viewer's keys: what each one is bound to in each mode, and
//! carrying out what a key, a count, or the menu asks.

use winter_model::editor::{EditorOutcome, Page, PaletteCommand, PromptMode, PromptRequest};
use winter_model::input::table::{Binding, KeyTable, Listed, TableMatch};
use winter_model::input::{Key, KeyCode, Mods, format_key, table};
use winter_model::modal::EditMode;
use winter_model::search::{Search, SearchReport};

use super::caret::{self, Caret, Effect, FindKind, Motion, Operator, Pos, Visual};
use super::document::Document;
use super::markup::ANNOTATE_KEYS;
use super::notice::{CaretRefusal, PdfNotice};
use super::outline_list::OutlineList;
use super::{
    ASK_SEARCH, ASK_SEARCH_BACK, Act, COLUMN_PX, CaretFind, CaretMotion, CaretRepeat, CaretSearch,
    CaretSearchStep, Command, FULL_SCREEN, HALF_SCREEN, HintUse, LINE_PX, MAX_COUNT, MAX_SCALE,
    MIN_SCALE, Mode, PagePlace, PdfEditor, Pending, Prefix, SearchOrigin, Spelling, Thumbnails,
    ZOOM_STEP, Zoom, find_key, layout, place_offset,
};

// ========================================================================
// Constants
// ========================================================================

/// The window's command that tints every pane's sentences, a PDF's with them.
pub(super) const SENTENCE_TOGGLE: &str = "toggle_sentence_highlight";

/// The keys that mean the same whichever way the document is being read.
/// Searching is Winter's one convention that holds whichever mode the
/// document is read in, so these are answered before the mode says what a
/// key means. A search finds text, and text is where the cursor lives, so
/// the surface puts one there.
/// The entries of [`COMMON_KEYS`] the palette lists, by id, under their
/// titles. The motions and the search stay keys alone, and Winter's own PDF
/// commands cover searching and SyncTeX.
pub(super) const COMMON_PALETTE: [(&str, &str); 8] = [
    ("save", "PDF: Save Changes"),
    ("show_links", "PDF: Toggle Link Outlines"),
    ("sentences", "PDF: Toggle Sentence Colors"),
    ("spelling", "PDF: Toggle Spelling"),
    ("position", "PDF: Say Where You Are"),
    ("count", "PDF: Count Words"),
    ("next_annotation", "PDF: Next Annotation"),
    ("previous_annotation", "PDF: Previous Annotation"),
];

/// The entries of [`WINDOW_KEYS`] the palette lists, by id, under their
/// titles.
pub(super) const VIEW_PALETTE: [(&str, &str); 11] = [
    ("ask_page", "PDF: Go to Page…"),
    ("outline", "PDF: Toggle Outline"),
    ("thumbnails", "PDF: Toggle Thumbnails"),
    ("zoom", "PDF: Zoom In"),
    ("zoom_out", "PDF: Zoom Out"),
    ("fit_width", "PDF: Fit Width"),
    ("fit_page", "PDF: Fit Page"),
    ("fit_content", "PDF: Fit Text Width"),
    ("crop", "PDF: Toggle Crop to Text"),
    ("center", "PDF: Center Pages"),
    ("invert", "PDF: Invert Colors"),
];

pub(super) const COMMON_KEYS: KeyTable<Act> = KeyTable {
    block: "pdf.search",
    bindings: &[
        Binding {
            action: Act::Save,
            id: "save",
            keys: &["C-S-s"],
            label: "Save the changes into the file",
        },
        Binding {
            action: Act::Jump(true),
            id: "back_where_last_jump_left",
            keys: &["C-o", "M-<left>", "M-S-b"],
            label: "Back to where the last jump left",
        },
        Binding {
            action: Act::Jump(false),
            id: "forward_again_after_going_back",
            keys: &["C-i", "M-<right>", "M-S-f"],
            label: "Forward again, after going back",
        },
        Binding {
            action: Act::ShowLinks,
            id: "show_links",
            keys: &["M-S-o"],
            label: "Outline every link, or only the one under the pointer",
        },
        Binding {
            action: Act::Sentences,
            id: "sentences",
            keys: &["M-S-s"],
            label: "Tint the sentences each their own color, or not",
        },
        Binding {
            action: Act::Spelling,
            id: "spelling",
            keys: &["M-S-i"],
            label: "Underline the words spelled wrong, or stop",
        },
        Binding {
            action: Act::Misspelling(true),
            id: "next_word_spelled_wrong_how",
            keys: &["C-M-n"],
            label: "Next word spelled wrong, and how to spell it",
        },
        Binding {
            action: Act::Misspelling(false),
            id: "previous_word_spelled_wrong",
            keys: &["C-M-p"],
            label: "Previous word spelled wrong",
        },
        Binding {
            action: Act::First,
            id: "first",
            keys: &["g g"],
            label: "First page, or the page counted to",
        },
        Binding {
            action: Act::Place(PagePlace::Top),
            id: "place_top",
            keys: &["z t"],
            label: "This page to the top",
        },
        Binding {
            action: Act::Place(PagePlace::Center),
            id: "place_center",
            keys: &["z z"],
            label: "This page to the middle",
        },
        Binding {
            action: Act::Place(PagePlace::Bottom),
            id: "place_bottom",
            keys: &["z b"],
            label: "This page to the bottom",
        },
        Binding {
            action: Act::AddWord,
            id: "add_word",
            keys: &["z g"],
            label: "Take the word stepped to as spelled right from now on",
        },
        Binding {
            action: Act::Search(true),
            id: "search_down_document",
            keys: &["/"],
            label: "Search down the document",
        },
        Binding {
            action: Act::Search(false),
            id: "search_back_up_document",
            keys: &["?"],
            label: "Search back up the document",
        },
        Binding {
            action: Act::SearchStep(false),
            id: "next_match",
            keys: &["n"],
            label: "Next match",
        },
        Binding {
            action: Act::SearchStep(true),
            id: "previous_match",
            keys: &["N"],
            label: "Previous match",
        },
        Binding {
            action: Act::Screens(-FULL_SCREEN),
            id: "screen_up",
            keys: &["C-b"],
            label: "A screen up",
        },
        Binding {
            action: Act::Screens(FULL_SCREEN),
            id: "screen_down",
            keys: &["C-f"],
            label: "A screen down",
        },
        Binding {
            action: Act::Screens(HALF_SCREEN),
            id: "half_screen_down",
            keys: &["C-d"],
            label: "Half a screen down",
        },
        Binding {
            action: Act::Screens(-HALF_SCREEN),
            id: "half_screen_up",
            keys: &["C-u"],
            label: "Half a screen up",
        },
        Binding {
            action: Act::Lines(1),
            id: "line_down",
            keys: &["C-e"],
            label: "A line down",
        },
        Binding {
            action: Act::Lines(-1),
            id: "line_up",
            keys: &["C-y"],
            label: "A line up",
        },
        Binding {
            action: Act::Position,
            id: "position",
            keys: &["C-g"],
            label: "Say where in the document you are",
        },
        Binding {
            action: Act::Count,
            id: "count",
            keys: &["g C-g"],
            label: "Count the words selected, or the whole document's",
        },
        Binding {
            action: Act::Annotation(true),
            id: "next_annotation",
            keys: &["g a"],
            label: "Next annotation",
        },
        Binding {
            action: Act::Annotation(false),
            id: "previous_annotation",
            keys: &["g A"],
            label: "Previous annotation",
        },
    ],
    configurable: true,
    title: "PDF: Search",
};

/// The keys with no cursor in the text, ahead of [`WINDOW_KEYS`].
pub(super) const NORMAL_KEYS: KeyTable<Act> = KeyTable {
    block: "pdf",
    bindings: &[
        Binding {
            action: Act::Cursor,
            id: "cursor",
            keys: &["i"],
            label: "Put a cursor in the text",
        },
        Binding {
            action: Act::Hints(HintUse::Follow),
            id: "hints_follow",
            keys: &["f"],
            label: "Label the links and form fields in view, to follow or fill one",
        },
        Binding {
            action: Act::Hints(HintUse::Preview),
            id: "hints_preview",
            keys: &["F"],
            label: "Label the links in view, to preview where one leads",
        },
        Binding {
            action: Act::Annotate,
            id: "change_annotation",
            keys: &["a"],
            label: "Change the annotation selected",
        },
        Binding {
            action: Act::Unlock,
            id: "unlock",
            keys: &["RET"],
            label: "Type an encrypted document's password",
        },
    ],
    configurable: true,
    title: "PDF",
};

/// The keys that move the window rather than a cursor: reached with no
/// cursor, and with one for the keys [`CURSOR_KEYS`] leaves alone, so a
/// document can still be paged through with a cursor in it.
pub(super) const WINDOW_KEYS: KeyTable<Act> = KeyTable {
    block: "pdf.view",
    bindings: &[
        Binding {
            action: Act::SyncBack,
            id: "sync_back",
            keys: &["S"],
            label: "Go to the LaTeX source of the cursor's spot (SyncTeX)",
        },
        Binding {
            action: Act::Hints(HintUse::Sync),
            id: "hints_sync",
            keys: &["s"],
            label: "Label the lines in view, to go to one's LaTeX source",
        },
        Binding {
            action: Act::Lines(1),
            id: "scroll_down",
            keys: &["j", "<down>"],
            label: "Scroll down",
        },
        Binding {
            action: Act::Lines(-1),
            id: "scroll_up",
            keys: &["k", "<up>"],
            label: "Scroll up",
        },
        // Sideways, for a page zoomed in past the pane's width. Vim has no
        // vertical-only rule here and neither does the reader.
        Binding {
            action: Act::Columns(-1),
            id: "scroll_left",
            keys: &["h", "H", "<left>"],
            label: "Scroll left",
        },
        Binding {
            action: Act::Columns(1),
            id: "scroll_right",
            keys: &["l", "L", "<right>"],
            label: "Scroll right",
        },
        // The surface relays every key home rather than acting on it, so the
        // scrolling a web engine would have done itself is the page's to do:
        // without these, the keys a reader reaches for first would do nothing.
        Binding {
            action: Act::Screens(FULL_SCREEN),
            id: "screen_down",
            keys: &["SPC"],
            label: "A screen down",
        },
        Binding {
            action: Act::Screens(-FULL_SCREEN),
            id: "screen_up",
            keys: &["b", "S-SPC"],
            label: "A screen up",
        },
        Binding {
            action: Act::Last,
            id: "last",
            keys: &["G", "<end>"],
            label: "Last page, or the page counted to",
        },
        Binding {
            action: Act::Home,
            id: "home",
            keys: &["<home>"],
            label: "First page",
        },
        Binding {
            action: Act::Pages(1),
            id: "next_page",
            keys: &["]"],
            label: "Next page",
        },
        Binding {
            action: Act::Pages(-1),
            id: "previous_page",
            keys: &["["],
            label: "Previous page",
        },
        Binding {
            action: Act::Zoom(1),
            id: "zoom",
            keys: &["+", "S-="],
            label: "Zoom in",
        },
        Binding {
            action: Act::Zoom(-1),
            id: "zoom_out",
            keys: &["-"],
            label: "Zoom out",
        },
        Binding {
            action: Act::FitWidth,
            id: "fit_width",
            keys: &["="],
            label: "Fit the width",
        },
        Binding {
            action: Act::FitPage,
            id: "fit_page",
            keys: &["P"],
            label: "Fit the whole page",
        },
        Binding {
            action: Act::FitContent,
            id: "fit_content",
            keys: &["T"],
            label: "Fit the text's width, the margins off the sides",
        },
        Binding {
            action: Act::Crop,
            id: "crop",
            keys: &["C"],
            label: "Crop the pages to their text, or show them whole",
        },
        Binding {
            action: Act::Center,
            id: "center",
            keys: &["E"],
            label: "Center the pages across the pane",
        },
        Binding {
            action: Act::Thumbnails,
            id: "thumbnails",
            keys: &["V"],
            label: "Show the pages small down the left, or hide them",
        },
        Binding {
            action: Act::AskPage,
            id: "ask_page",
            keys: &[":"],
            label: "Go to a page",
        },
        Binding {
            action: Act::Outline,
            id: "outline",
            keys: &["O"],
            label: "Open or close the outline",
        },
        Binding {
            action: Act::Invert,
            id: "invert",
            keys: &["I"],
            label: "Invert the pages' colors",
        },
        Binding {
            action: Act::DeleteAnnotation,
            id: "delete_annotation",
            keys: &["x"],
            label: "Delete the annotation selected or under the cursor, asking first",
        },
        Binding {
            action: Act::TakeBack,
            id: "take_back",
            keys: &["u"],
            label: "Take back the last change not saved yet",
        },
        // Whatever was half-typed, abandoned, the way Escape does everywhere
        // else. Consumed even when nothing was pending, so Escape in a document
        // never falls through to the pane.
        Binding {
            action: Act::Abandon,
            id: "abandon",
            keys: &["ESC"],
            label: "Abandon what is half-typed",
        },
    ],
    configurable: true,
    title: "PDF: Paging",
};

/// The keys with a cursor in the text: vim's motions, meaning here what they
/// mean there. The three that cannot are the ones with no character to step
/// over: `h` and `l` still move the cursor, but `zt`, `zz`, and `zb` move the
/// window, and the Ctrl scrolls leave the cursor where it is.
pub(super) const CURSOR_KEYS: KeyTable<Act> = KeyTable {
    block: "pdf.cursor",
    bindings: &[
        Binding {
            action: Act::FollowAtCaret,
            id: "follow_at_caret",
            keys: &["RET"],
            label: "Follow the link under the cursor",
        },
        Binding {
            action: Act::PreviewAtCaret,
            id: "preview_at_caret",
            keys: &["K"],
            label: "Preview where the link under the cursor leads",
        },
        Binding {
            action: Act::Caret(Motion::Left),
            id: "caret_left",
            keys: &["h", "<left>"],
            label: "Cursor left",
        },
        Binding {
            action: Act::Caret(Motion::Right),
            id: "caret_right",
            keys: &["l", "<right>"],
            label: "Cursor right",
        },
        Binding {
            action: Act::Caret(Motion::Down),
            id: "caret_down",
            keys: &["j", "<down>"],
            label: "Cursor down",
        },
        Binding {
            action: Act::Caret(Motion::Up),
            id: "caret_up",
            keys: &["k", "<up>"],
            label: "Cursor up",
        },
        Binding {
            action: Act::Caret(Motion::WordForward),
            id: "caret_word_forward",
            keys: &["w"],
            label: "Next word",
        },
        Binding {
            action: Act::Caret(Motion::WordBackward),
            id: "caret_word_backward",
            keys: &["b"],
            label: "Previous word",
        },
        Binding {
            action: Act::Caret(Motion::WordEnd),
            id: "caret_word_end",
            keys: &["e"],
            label: "End of the word",
        },
        Binding {
            action: Act::Caret(Motion::LineStart),
            id: "caret_line_start",
            keys: &["0", "<home>"],
            label: "Start of the line",
        },
        Binding {
            action: Act::Caret(Motion::LineFirstNonBlank),
            id: "caret_line_first_non_blank",
            keys: &["^"],
            label: "First non-blank of the line",
        },
        Binding {
            action: Act::Caret(Motion::LineEnd),
            id: "caret_line_end",
            keys: &["$", "<end>"],
            label: "End of the line",
        },
        Binding {
            action: Act::Caret(Motion::ParagraphBackward),
            id: "caret_paragraph_backward",
            keys: &["{"],
            label: "Previous paragraph",
        },
        Binding {
            action: Act::Caret(Motion::ParagraphForward),
            id: "caret_paragraph_forward",
            keys: &["}"],
            label: "Next paragraph",
        },
        Binding {
            action: Act::Caret(Motion::SentenceBackward),
            id: "caret_sentence_backward",
            keys: &["("],
            label: "Previous sentence",
        },
        Binding {
            action: Act::Caret(Motion::SentenceForward),
            id: "caret_sentence_forward",
            keys: &[")"],
            label: "Next sentence",
        },
        // Uppercase, as vim has them: the line nearest an edge of what is on
        // screen, without scrolling to get there.
        Binding {
            action: Act::Caret(Motion::ViewTop),
            id: "caret_view_top",
            keys: &["H"],
            label: "Line nearest the top of the pane",
        },
        Binding {
            action: Act::Caret(Motion::ViewMiddle),
            id: "caret_view_middle",
            keys: &["M"],
            label: "Line nearest the middle of the pane",
        },
        Binding {
            action: Act::Caret(Motion::ViewBottom),
            id: "caret_view_bottom",
            keys: &["L"],
            label: "Line nearest the bottom of the pane",
        },
        Binding {
            action: Act::CaretEnd,
            id: "caret_end",
            keys: &["G"],
            label: "End of the document, or the page counted to",
        },
        Binding {
            action: Act::Find(FindKind::Forward),
            id: "find_forward",
            keys: &["f"],
            label: "Find a character forward",
        },
        Binding {
            action: Act::Find(FindKind::Backward),
            id: "find_backward",
            keys: &["F"],
            label: "Find a character backward",
        },
        Binding {
            action: Act::Find(FindKind::ForwardTill),
            id: "find_forward_till",
            keys: &["t"],
            label: "Till a character forward",
        },
        Binding {
            action: Act::Find(FindKind::BackwardTill),
            id: "find_backward_till",
            keys: &["T"],
            label: "Till a character backward",
        },
        Binding {
            action: Act::RepeatFind(false),
            id: "repeat_find",
            keys: &[";"],
            label: "Repeat the find",
        },
        Binding {
            action: Act::RepeatFind(true),
            id: "repeat_find_other_way",
            keys: &[","],
            label: "Repeat the find the other way",
        },
        Binding {
            action: Act::Visual(Visual::Char),
            id: "visual_char",
            keys: &["v"],
            label: "Select characters",
        },
        Binding {
            action: Act::Visual(Visual::Line),
            id: "visual_line",
            keys: &["V"],
            label: "Select lines",
        },
        Binding {
            action: Act::Annotate,
            id: "annotate",
            keys: &["a"],
            label: "Annotate the selection or the word under the cursor, or change the annotation there",
        },
        Binding {
            action: Act::SwapEnds,
            id: "swap_ends",
            keys: &["o"],
            label: "Swap the selection's ends",
        },
        // `y` on its own is the operator; in visual mode it takes the selection
        // there and then, and `yy` takes whole lines.
        Binding {
            action: Act::Yank,
            id: "yank",
            keys: &["y"],
            label: "Copy: the selection, `yy` lines, or with a motion",
        },
        Binding {
            action: Act::YankLineTail,
            id: "yank_line_tail",
            keys: &["Y"],
            label: "Copy to line end",
        },
        Binding {
            action: Act::Leave,
            id: "leave",
            keys: &["ESC"],
            label: "Step back: what is half-typed, the selection, the cursor",
        },
    ],
    configurable: true,
    title: "PDF: With a Cursor",
};

/// Every key table of this surface, for the Keys editor to list.
pub const KEY_TABLES: &[&dyn Listed] = &[
    &COMMON_KEYS,
    &NORMAL_KEYS,
    &WINDOW_KEYS,
    &CURSOR_KEYS,
    &ANNOTATE_KEYS,
];

// ========================================================================
// PdfEditor
// ========================================================================

impl PdfEditor {
    /// Carry out a resolved command, clearing whatever was being typed: a
    /// count belongs to the motion it preceded and to nothing after it.
    pub(super) fn act(&mut self, command: Command) -> EditorOutcome {
        self.pending = Pending::default();
        self.execute(command)
    }

    /// The count typed before the pending motion, or one when none was.
    pub(super) fn count(&self) -> usize {
        self.pending.count.unwrap_or(1).min(MAX_COUNT)
    }

    /// The count as a signed repeat in `direction`.
    pub(super) fn steps(&self, direction: isize) -> isize {
        (self.count() as isize).saturating_mul(direction)
    }

    /// Take `digit` as part of the count being typed, or say it is not one:
    /// a leading `0` is a motion in vim, not a count.
    pub(super) fn take_count_digit(&mut self, digit: char) -> bool {
        let Some(value) = digit.to_digit(10).map(|value| value as usize) else {
            return false;
        };
        if value == 0 && self.pending.count.is_none() {
            return false;
        }
        let so_far = self.pending.count.unwrap_or(0);
        self.pending.count = Some(
            so_far
                .saturating_mul(10)
                .saturating_add(value)
                .min(MAX_COUNT),
        );
        true
    }

    /// How the document is being read: with a cursor in it or without.
    pub(super) fn mode(&self) -> Mode {
        match self.caret.shown() {
            Some(_) => Mode::Cursor,
            None => Mode::Normal,
        }
    }

    /// The mode the status bar shows: none while the view only scrolls.
    pub(super) fn edit_mode(&self) -> Option<EditMode> {
        match (self.mode(), self.caret.visual) {
            (Mode::Normal, _) => None,
            (Mode::Cursor, Visual::None) => Some(EditMode::Normal),
            (Mode::Cursor, Visual::Char | Visual::Line) => Some(EditMode::Visual),
        }
    }

    /// The keys typed so far towards a command that is not finished.
    pub(super) fn typed(&self) -> String {
        let count = match self.pending.count {
            Some(count) => count.to_string(),
            None => String::new(),
        };
        let operator = match self.pending.operator {
            Operator::Move => "",
            Operator::Yank => "y",
        };
        let prefix = match self.pending.prefix {
            Prefix::Find(kind) => find_key(kind).to_string(),
            Prefix::Keys(first) => format_key(&first),
            Prefix::None => String::new(),
        };
        format!("{count}{operator}{prefix}")
    }

    /// Act on `key` after the first key of a sequence: the sequence it
    /// completes, or the prefix abandoned, as vim does.
    pub(super) fn on_sequence_key(&mut self, first: Key, key: &Key) -> EditorOutcome {
        match table::lookup(&COMMON_KEYS, &[first, *key]) {
            TableMatch::Exact(act) => self.on_act(act),
            TableMatch::Miss | TableMatch::Prefix => {
                self.pending = Pending::default();
                EditorOutcome::Consumed
            }
        }
    }

    /// Act on the character typed after `f`, `F`, `t`, or `T`.
    pub(super) fn on_find_key(&mut self, kind: FindKind, key: &Key) -> EditorOutcome {
        let pending = self.pending;
        self.pending = Pending::default();
        let (Mods::NONE, KeyCode::Char(ch)) = key.chord() else {
            // Anything but a character abandons the find, as vim does.
            return EditorOutcome::Consumed;
        };
        self.act(Command::CaretFind(CaretFind {
            ch,
            count: pending.count.unwrap_or(1).min(MAX_COUNT),
            kind,
            operator: pending.operator,
        }))
    }

    /// Run `motion` with whatever count and operator were typed before it.
    pub(super) fn caret_motion(&mut self, motion: Motion) -> EditorOutcome {
        let pending = self.pending;
        self.act(Command::CaretMotion(CaretMotion {
            count: pending.count.unwrap_or(1).min(MAX_COUNT),
            motion,
            operator: pending.operator,
        }))
    }

    /// `/` and `?`: ask the host for what to look for, keeping the count and
    /// operator typed until the answer comes back.
    pub(super) fn ask_search(&mut self, forward: bool) -> EditorOutcome {
        self.search_origin = Some(SearchOrigin {
            highlighted: self.search_highlighted,
            pointed: self.caret.pointed,
            pos: self.caret.pos,
            search: self.search.clone(),
        });
        EditorOutcome::Prompt(PromptRequest {
            initial: String::new(),
            label: match forward {
                true => "/".to_string(),
                false => "?".to_string(),
            },
            mode: PromptMode::Search { reverse: !forward },
            tag: match forward {
                true => ASK_SEARCH,
                false => ASK_SEARCH_BACK,
            },
        })
    }

    /// Put the cursor back where it was when the search prompt opened.
    pub(super) fn back_to_search_origin(&mut self) {
        if let Some(origin) = &self.search_origin {
            self.caret.pos = origin.pos;
            self.caret.pointed = origin.pointed;
        }
        self.caret.found = None;
    }

    /// Look for what the prompt came back with, from where it was opened.
    pub(super) fn start_search(&mut self, pattern: String, forward: bool) -> EditorOutcome {
        self.back_to_search_origin();
        self.search_origin = None;
        if pattern.is_empty() {
            self.pending = Pending::default();
            return EditorOutcome::Consumed;
        }
        let pending = self.pending;
        self.search = Some(Search::new(pattern.clone(), forward));
        self.search_highlighted = pending.operator == Operator::Move;
        let outcome = self.act(Command::CaretSearch(CaretSearch {
            count: pending.count.unwrap_or(1).min(MAX_COUNT),
            forward,
            operator: pending.operator,
            pattern,
        }));
        self.count_search();
        outcome
    }

    /// `n` and `N`, which need a search to repeat and say so when there has
    /// not been one.
    pub(super) fn search_step(&mut self, reverse: bool) -> EditorOutcome {
        if self.search.is_none() {
            self.pending = Pending::default();
            self.notice = Some(PdfNotice::Refused(CaretRefusal::NothingSearched));
            return EditorOutcome::Consumed;
        }
        let pending = self.pending;
        self.search_highlighted = pending.operator == Operator::Move;
        let outcome = self.act(Command::CaretSearchStep(CaretSearchStep {
            count: pending.count.unwrap_or(1).min(MAX_COUNT),
            operator: pending.operator,
            reverse,
        }));
        self.count_search();
        outcome
    }

    /// Counts the search where the cursor now is, for
    /// [`Page::shown_search`]: once each time it runs or steps, since it
    /// reads every page.
    pub(super) fn count_search(&mut self) {
        let Some(search) = self.search.as_ref() else {
            self.counted = None;
            return;
        };
        let at = self.caret.found.map(|found| found.at);
        let (index, total) = match self.document.as_mut() {
            Some(doc) => caret::count_matches(doc, &search.pattern, at),
            None => (0, 0),
        };
        self.counted = Some(SearchReport {
            index,
            query: search.pattern.clone(),
            reverse: !search.forward,
            total,
        });
    }

    /// `;` and `,`, which repeat the last find.
    pub(super) fn repeat_find(&mut self, reverse: bool) -> EditorOutcome {
        let pending = self.pending;
        self.act(Command::CaretRepeatFind(CaretRepeat {
            count: pending.count.unwrap_or(1).min(MAX_COUNT),
            operator: pending.operator,
            reverse,
        }))
    }

    /// `y`: the selection when there is one, `yy` when it follows itself,
    /// and otherwise the operator waiting for a motion.
    pub(super) fn on_yank_key(&mut self) -> EditorOutcome {
        if self.caret.visual != Visual::None {
            return self.act(Command::CaretYankSelection);
        }
        if self.pending.operator == Operator::Yank {
            let count = self.count();
            return self.act(Command::CaretYankLines(count));
        }
        self.pending.operator = Operator::Yank;
        EditorOutcome::Consumed
    }

    /// Escape with a cursor in the text: give up what is half-typed first,
    /// then the selection, then the cursor itself.
    pub(super) fn on_cursor_escape(&mut self) -> EditorOutcome {
        if self.pending != Pending::default() {
            self.pending = Pending::default();
            return EditorOutcome::Consumed;
        }
        if self.caret.visual != Visual::None {
            return self.act(Command::CaretVisual(Visual::None));
        }
        if self.markup.selected.take().is_some() {
            return EditorOutcome::Consumed;
        }
        self.act(Command::CaretLeave)
    }

    /// Start a selection, swap which kind it is, or drop it: the same key
    /// again ends the selection it started.
    pub(super) fn set_visual(&mut self, kind: Visual) -> EditorOutcome {
        let visual = match self.caret.visual == kind {
            true => Visual::None,
            false => kind,
        };
        self.act(Command::CaretVisual(visual))
    }

    /// Do what a key of the viewer's own asks, with the count and the mode
    /// saying how.
    pub(super) fn on_act(&mut self, act: Act) -> EditorOutcome {
        let count = self.pending.count;
        match act {
            Act::Abandon => {
                self.pending = Pending::default();
                self.search_highlighted = false;
                self.caret.found = None;
                self.markup.selected = None;
                EditorOutcome::Consumed
            }
            Act::AskPage => self.ask_page(),
            Act::Caret(motion) => self.caret_motion(motion),
            Act::CaretEnd => match count {
                Some(_) => self.caret_motion(Motion::Page),
                None => self.caret_motion(Motion::DocEnd),
            },
            Act::Columns(direction) => {
                let steps = self.steps(direction);
                self.act(Command::ScrollColumns(steps))
            }
            Act::Cursor => self.act(Command::CaretEnter),
            Act::Find(kind) => {
                self.pending.prefix = Prefix::Find(kind);
                EditorOutcome::Consumed
            }
            // `gg` is the first page, or the page a count names: the one
            // place vim reads a count as an absolute. With a cursor, it is
            // where the text starts.
            Act::First => match (self.mode(), count) {
                (Mode::Cursor, Some(_)) => self.caret_motion(Motion::Page),
                (Mode::Cursor, None) => self.caret_motion(Motion::DocStart),
                (Mode::Normal, _) => self.act(Command::GoToPage(count.unwrap_or(1))),
            },
            Act::Center => self.act(Command::CenterPages),
            Act::Crop => self.act(Command::ToggleCrop),
            Act::FitContent => self.act(Command::FitContent),
            Act::FitPage => self.act(Command::SetZoom(Zoom::FitPage)),
            Act::FitWidth => self.act(Command::FitWidth),
            Act::Home => self.act(Command::GoToPage(1)),
            Act::Invert => self.act(Command::Invert),
            Act::ShowLinks => self.act(Command::ToggleLinks),
            Act::Sentences => self.act(Command::ToggleSentences),
            Act::Thumbnails => self.act(Command::ToggleThumbnails),
            Act::Spelling => self.act(Command::ToggleSpelling),
            Act::Misspelling(forward) => self.act(Command::StepMisspelling(forward)),
            Act::AddWord => self.act(Command::AddWord),
            Act::Last => match count {
                Some(page) => self.act(Command::GoToPage(page)),
                None => self.act(Command::GoToLastPage),
            },
            Act::Leave => self.on_cursor_escape(),
            Act::Lines(direction) => {
                let lines = self.steps(direction);
                self.act(Command::ScrollLines(lines))
            }
            Act::Outline => self.act(Command::ToggleOutline),
            Act::Pages(direction) => {
                let pages = self.steps(direction);
                self.act(Command::GoToPageBy(pages))
            }
            Act::Place(place) => match self.mode() {
                Mode::Cursor => self.act(Command::CaretPlaceLine(place)),
                Mode::Normal => self.act(Command::Place(place)),
            },
            Act::Position => self.act(Command::ReportPosition),
            Act::Count => self.act(Command::ReportCount),
            Act::RepeatFind(reverse) => self.repeat_find(reverse),
            Act::Screens(fraction) => self.act(Command::ScrollScreens(fraction)),
            Act::Search(forward) => self.ask_search(forward),
            Act::SearchStep(reverse) => self.search_step(reverse),
            Act::SwapEnds => self.act(Command::CaretSwapEnds),
            Act::FollowAtCaret => match self.link_at_caret() {
                Some((_, link)) => self.follow(link),
                None => EditorOutcome::Consumed,
            },
            Act::Hints(purpose) => self.show_hints(purpose),
            Act::Jump(back) => self.jump(back),
            Act::PreviewAtCaret => match self.link_at_caret() {
                Some((page, link)) => self.show_preview(link, page),
                None => EditorOutcome::Consumed,
            },
            Act::SyncBack => self.sync_back(None),
            Act::Annotate => self.open_annotate_menu(),
            Act::Annotation(forward) => self.step_annotation(forward),
            Act::DeleteAnnotation => self.delete_annotation(),
            Act::Save => self.save_changes(),
            Act::TakeBack => self.take_back_change(),
            Act::Unlock => self.ask_password(),
            Act::Visual(kind) => self.set_visual(kind),
            Act::Yank => self.on_yank_key(),
            Act::YankLineTail => {
                self.pending.operator = Operator::Yank;
                self.caret_motion(Motion::LineEnd)
            }
            Act::Zoom(steps) => self.act(Command::Zoom(steps)),
        }
    }

    /// The commands the palette lists: those of the tables in force in
    /// every mode.
    pub(super) fn palette(&self) -> Vec<PaletteCommand> {
        let mut commands = PaletteCommand::from_table(&COMMON_KEYS, &COMMON_PALETTE);
        commands.extend(PaletteCommand::from_table(&WINDOW_KEYS, &VIEW_PALETTE));
        commands
    }

    /// Run the entry named `id` of a table in force, as the palette does, as
    /// its key would. `None` for an id none of them holds.
    pub(super) fn run_entry(&mut self, id: &str) -> Option<EditorOutcome> {
        let act = std::iter::once(&COMMON_KEYS)
            .chain(self.mode_tables())
            .find_map(|keys| table::action_by_id(keys, id))?;
        Some(self.on_key_act(act, None))
    }

    /// The tables a key is looked up in, in order, for the mode the
    /// document is being read in.
    pub(super) fn mode_tables(&self) -> [&'static KeyTable<Act>; 2] {
        match self.mode() {
            Mode::Cursor => [&CURSOR_KEYS, &WINDOW_KEYS],
            Mode::Normal => [&NORMAL_KEYS, &WINDOW_KEYS],
        }
    }

    // --------------------------------------------------------------------
    // Carrying commands out
    // --------------------------------------------------------------------

    /// Carry out `command` on the document and the view.
    pub(super) fn execute(&mut self, command: Command) -> EditorOutcome {
        match command {
            Command::CaretEnter => {
                let at = self.screen_line(0.0);
                self.with_caret(|caret, doc| caret.enter(doc, at))
            }
            Command::CaretFind(find) => self.with_caret(|caret, doc| {
                caret.find(doc, find.kind, find.ch, find.count, find.operator)
            }),
            Command::CaretLeave => {
                self.caret.leave();
                self.search_highlighted = false;
                EditorOutcome::Consumed
            }
            Command::CaretMotion(motion) => {
                let screen = match motion.motion {
                    Motion::ViewTop => self.screen_line(0.0),
                    Motion::ViewMiddle => self.screen_line(self.pane.1 / 2.0),
                    Motion::ViewBottom => self.screen_line(self.pane.1),
                    _ => None,
                };
                self.with_caret(|caret, doc| {
                    caret.motion(doc, motion.motion, motion.count, motion.operator, screen)
                })
            }
            Command::CaretPlaceLine(place) => {
                if let Some(rect) = self.caret_line_rect() {
                    let offset = place_offset(place, rect.3, self.pane.1, 0.0);
                    self.scroll_to((self.scroll.0, self.scroll.1 + rect.1 - offset));
                }
                EditorOutcome::Consumed
            }
            Command::CaretRepeatFind(repeat) => self.with_caret(|caret, doc| {
                caret.repeat_find(doc, repeat.reverse, repeat.count, repeat.operator)
            }),
            Command::CaretSearch(search) => {
                let from = self.screen_line(0.0);
                self.with_caret(|caret, doc| {
                    caret.search(
                        doc,
                        &search.pattern,
                        search.forward,
                        search.count,
                        search.operator,
                        from,
                    )
                })
            }
            Command::CaretSearchStep(step) => {
                let from = self.screen_line(0.0);
                self.with_caret(|caret, doc| {
                    caret.search_again(doc, step.reverse, step.count, step.operator, from)
                })
            }
            Command::CaretSwapEnds => self.with_caret(|caret, _| caret.swap_ends()),
            Command::CaretVisual(visual) => {
                self.caret.set_visual(visual);
                EditorOutcome::Consumed
            }
            Command::CaretYankLines(count) => {
                self.with_caret(|caret, doc| caret.yank_lines(doc, count))
            }
            Command::CaretYankSelection => self.with_caret(|caret, doc| caret.yank_selection(doc)),
            Command::CenterPages => {
                if let Some(column) = self.column() {
                    let x = (column.width - self.pane.0) / 2.0;
                    self.scroll_to((x, self.scroll.1));
                }
                EditorOutcome::Consumed
            }
            Command::FitContent => {
                if self.measure_text().is_none() {
                    self.notice = Some(PdfNotice::NoTextToFit);
                    return EditorOutcome::Consumed;
                }
                self.set_zoom(Zoom::FitContent);
                self.align_to_text();
                EditorOutcome::Consumed
            }
            Command::FitWidth => {
                self.set_zoom(Zoom::FitWidth);
                EditorOutcome::Consumed
            }
            Command::ToggleCrop => {
                if !self.cropped && self.measure_text().is_none() {
                    self.notice = Some(PdfNotice::NoTextToCrop);
                    return EditorOutcome::Consumed;
                }
                // Parts drawn already reach past the crop, or short of it.
                self.parts.clear();
                self.relayout(|pdf| pdf.cropped = !pdf.cropped);
                self.crop_drawn();
                EditorOutcome::Consumed
            }
            Command::ToggleSpelling => {
                self.spelling = match self.spelling {
                    Some(_) => None,
                    None => Some(Spelling::default()),
                };
                self.read_visible();
                EditorOutcome::Consumed
            }
            Command::StepMisspelling(forward) => self.step_misspelling(forward),
            Command::AddWord => self.add_word(),
            Command::ToggleThumbnails => {
                self.thumbnails = match self.thumbnails {
                    Some(_) => None,
                    None => Some(Thumbnails::default()),
                };
                // The pages are laid out again in what the strip leaves.
                self.set_pane_size(self.outer);
                self.request_visible();
                EditorOutcome::Consumed
            }
            // The window's toggle, which tints every pane's sentences, this
            // one's with them (see `set_sentence_wash`).
            Command::ToggleSentences => EditorOutcome::RunActionHere(SENTENCE_TOGGLE.to_string()),
            Command::ToggleLinks => {
                self.links_shown = !self.links_shown;
                self.read_visible();
                EditorOutcome::Consumed
            }
            Command::Invert => {
                // Drawn again, inverted or not: what is shown meanwhile is
                // the drawing it replaces, as at a zoom.
                self.inverted = !self.inverted;
                self.generation += 1;
                self.requested.clear();
                self.parts.forget_requests();
                self.request_visible();
                EditorOutcome::Consumed
            }
            Command::SetZoom(zoom) => {
                self.set_zoom(zoom);
                EditorOutcome::Consumed
            }
            Command::ToggleOutline => {
                self.outline = match self.outline.take() {
                    Some(_) => None,
                    None => self.document.as_ref().and_then(|doc| {
                        let entries = doc.outline();
                        (!entries.is_empty())
                            .then(|| OutlineList::open(entries, self.current_section()))
                    }),
                };
                EditorOutcome::Consumed
            }
            Command::GoToLastPage => {
                self.remember_place();
                self.go_to_page(self.page_count().saturating_sub(1));
                EditorOutcome::Consumed
            }
            Command::GoToPage(number) => {
                self.remember_place();
                self.go_to_page(number.saturating_sub(1));
                EditorOutcome::Consumed
            }
            Command::GoToPageBy(delta) => {
                let page = self.current_page().saturating_add_signed(delta);
                self.go_to_page(page);
                EditorOutcome::Consumed
            }
            Command::Place(place) => {
                if let Some(column) = self.column() {
                    let rect = column.pages[self.current_page()];
                    let offset = place_offset(place, rect.height, self.pane.1, layout::GAP);
                    self.scroll_to((self.scroll.0, rect.y - offset));
                }
                EditorOutcome::Consumed
            }
            Command::ReportCount => {
                self.notice = self.word_count().map(PdfNotice::Counted);
                EditorOutcome::Consumed
            }
            Command::ReportPosition => {
                self.notice = Some(PdfNotice::Position(self.position()));
                EditorOutcome::Consumed
            }
            Command::ScrollColumns(steps) => {
                let (x, y) = self.scroll_target();
                self.glide_to((x + steps as f32 * COLUMN_PX, y));
                EditorOutcome::Consumed
            }
            Command::ScrollLines(lines) => {
                let (x, y) = self.scroll_target();
                self.glide_to((x, y + lines as f32 * LINE_PX));
                EditorOutcome::Consumed
            }
            Command::ScrollScreens(fraction) => {
                let (x, y) = self.scroll_target();
                self.glide_to((x, y + fraction * self.pane.1));
                EditorOutcome::Consumed
            }
            Command::Zoom(steps) => {
                let steps = i32::try_from(steps).unwrap_or(i32::MAX);
                let scale = self.scale() * ZOOM_STEP.powi(steps);
                self.set_zoom(Zoom::Scale(scale.clamp(MIN_SCALE, MAX_SCALE)));
                EditorOutcome::Consumed
            }
        }
    }

    /// Run `act` on the cursor and the document, once there is one, and
    /// follow up what it did.
    pub(super) fn with_caret(
        &mut self,
        act: impl FnOnce(&mut Caret, &mut Document) -> Effect,
    ) -> EditorOutcome {
        let Some(doc) = self.document.as_mut() else {
            return EditorOutcome::Consumed;
        };
        match act(&mut self.caret, doc) {
            Effect::Moved => {
                self.markup.selected = None;
                match self.caret.found.is_some() {
                    true => self.scroll_search_into_view(),
                    false => self.scroll_caret_into_view(),
                }
                EditorOutcome::Consumed
            }
            Effect::Nothing => EditorOutcome::Consumed,
            Effect::Refused(why) => {
                self.notice = Some(PdfNotice::Refused(why));
                EditorOutcome::Consumed
            }
            Effect::Yanked(text) => EditorOutcome::copied(text),
        }
    }

    // --------------------------------------------------------------------
    // Layout
    // --------------------------------------------------------------------

    /// Carry out `act` from a key, which a right-click's menu may have sent:
    /// going back to the source then starts from where the menu was opened.
    pub(super) fn on_key_act(&mut self, act: Act, menu_spot: Option<Pos>) -> EditorOutcome {
        match act {
            Act::SyncBack => self.sync_back(menu_spot),
            _ => self.on_act(act),
        }
    }

    // --------------------------------------------------------------------
    // Drawing
    // --------------------------------------------------------------------
}
