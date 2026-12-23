//! PDF: one document, drawn by Winter itself.
//!
//! The pages are drawn on a thread of their own and placed over the pane as
//! pictures; their text is rebuilt from the glyphs, for a vim cursor to move
//! through, search, select, and copy.
//!
//! The viewer's state and its types are here; what it does is split by
//! topic: [`keys`], [`view`], [`navigate`], [`pages`], [`marks`],
//! [`controls`], and the window's side of it in [`editor`]; what it says to
//! the user is typed in `notice` until the window takes it.

#![deny(unsafe_code)]
#![deny(missing_docs)]

mod annotate;
mod annotations;
mod caret;
mod controls;
mod document;
mod editor;
mod file;
mod forms;
mod header;
mod keys;
mod layout;
mod links;
mod marks;
mod markup;
mod navigate;
mod notice;
mod outline;
mod outline_list;
mod pages;
mod parts;
mod references;
mod saved;
mod sentences;
mod spelling;
mod text;
mod view;
mod worker;

use notice::PdfNotice;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use winter_base::watch::FileWatch;
use winter_model::built_in::{BuiltIn, FileViewer, Registrar, ViewSettings};
use winter_model::editor::{DropList, EditorOutcome, OpenTarget, Page, PdfMark, ShownWatch};
use winter_model::input::Key;
use winter_model::picture::{Blend, Content, Pixels, Tile};
use winter_model::search::{Search, SearchReport};

use annotations::Pointed;
use caret::{Caret, FindKind, Motion, Operator, Pos, Visual};
use document::Document;
use forms::FieldPlace;
use layout::Crop;
use links::Link;
use markup::{Markup, TINT_NAMES};
use outline::Target;
use outline_list::OutlineList;
use parts::Parts;
use sentences::Run;
use winter_synctex::{Context, Source};
use winter_theme::{PdfColors, Rgb};
use worker::{Source as Opening, Worker};

pub use document::pages_lines;
pub use header::ICONS as HEADER_ICONS;
pub use keys::KEY_TABLES;

// ========================================================================
// Constants
// ========================================================================

/// Pane pixels one `j`/`k` scrolls, and one `h`/`l` sideways.
const LINE_PX: f32 = 48.0;
const COLUMN_PX: f32 = 48.0;

/// How much one zoom step scales by.
const ZOOM_STEP: f32 = 1.2;

/// The smallest and largest scale a zoom reaches, in pixels a point.
const MIN_SCALE: f32 = 0.1;
const MAX_SCALE: f32 = 16.0;

/// The longest side a page is drawn whole at. Zoomed past it, only the part
/// in view is drawn sharp, over the page stretched, which keeps one zoom from
/// asking for a texture no GPU holds or the memory to fill it.
const MAX_DRAWN_SIDE: f32 = 4096.0;

/// The narrowest a SyncTeX mark is drawn, in points: a box SyncTeX gives no
/// width still shows where it is.
const MIN_MARK_WIDTH: f32 = 3.0;

/// The keys a link's label is made of, the home row first.
const HINT_KEYS: &[char] = &[
    'a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l', 'q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p',
];

/// How much of a link's target its preview shows, in points: from a little
/// above the spot, so a heading it sits just under is not cut, down a
/// paragraph or two.
const PREVIEW_ABOVE: f32 = 12.0;
const PREVIEW_HEIGHT: f32 = 160.0;

/// The widest a preview is drawn, as a share of the pane's width.
const PREVIEW_WIDTH_SHARE: f32 = 0.9;

/// Pane pixels between a link and its preview, and the preview's frame.
const PREVIEW_GAP: f32 = 6.0;
const PREVIEW_FRAME: f32 = 2.0;

/// How long a scroll by keys or the wheel takes to glide to where it
/// lands, and how often the glide is drawn on its way.
const GLIDE: Duration = Duration::from_millis(120);
const GLIDE_FRAME: Duration = Duration::from_millis(16);

/// The thumbnails' strip down the pane's left: its share of the pane's
/// width, kept between a narrowest and a widest, in pixels; how thick the
/// frame round the page being read is; and how many thumbnails past either
/// end of the strip are drawn ahead.
const THUMB_SHARE: f32 = 0.2;
const THUMB_MIN_WIDTH: f32 = 96.0;
const THUMB_MAX_WIDTH: f32 = 200.0;
const THUMB_FRAME: f32 = 2.0;
const THUMB_LOOKAHEAD: usize = 2;

/// How far past the text's box a page cropped to its text keeps, in
/// points, so the ink at its edges is not cut.
const CROP_MARGIN: f32 = 6.0;

/// How long the pointer rests on a link before where it leads is shown:
/// long enough that a pointer passing over is let be.
const HOVER_DELAY: Duration = Duration::from_millis(100);

/// How long a file seen changing is left before it is looked at again, to
/// tell a rebuild that is done from one still being written.
const SETTLE: Duration = Duration::from_millis(500);

/// How many times a rebuilt file that will not open is read again before
/// the viewer gives up on it until it changes again: a build may still be
/// writing it.
const RELOAD_ATTEMPTS: u32 = 3;

/// Pages either side of the view drawn ahead, so scrolling onto one finds it
/// drawn.
const LOOKAHEAD: usize = 1;

/// How long a drawn page no view wants is kept. Two tabs showing the document
/// each want their own pages in turn, frame by frame; kept this long, neither
/// lets go of the other's.
const KEEP_UNWANTED: Duration = Duration::from_secs(1);

/// Where down the pane the page being read is reckoned from: a third of the
/// way, where the eye reads, not the top edge a page is half scrolled off.
const READING_LINE: f32 = 1.0 / 3.0;

/// How near, in points down the same page, a place may be to the last one
/// kept for `C-o` and be taken for it rather than kept as another.
const SAME_PLACE: f32 = 10.0;

/// A page not drawn yet: white paper, or black while the pages are
/// inverted. Not a theme's to choose, being what the page itself is.
const BLANK_COLOR: [u8; 4] = [255, 255, 255, 255];
const BLANK_INVERTED_COLOR: [u8; 4] = [0, 0, 0, 255];

/// What every other overlay starts as until the window hands the theme's
/// colors over, before the first paint: nothing at all.
const UNSET_COLOR: [u8; 4] = [0; 4];

/// The opacity a color laid over the page's text takes when the theme gives
/// it solid, so the text still reads through it.
const OVER_TEXT_ALPHA: u8 = 115;

/// How many tints sentences are told apart by, one after another.
const SENTENCE_TINTS: usize = 4;

/// How many rows of breathing room the view keeps above and below a revealed
/// cursor or off-viewport search match by default, matching the window's
/// `scroll-margin`.
const DEFAULT_SCROLL_MARGIN: usize = 5;

/// How thick the links' outlines are drawn, a frame around a link to a spot
/// in the document or a line under a URL, in pane pixels.
const LINK_LINE: f32 = 1.0;

/// How thick the line under a word spelled wrong is drawn, in pane pixels.
const SPELLING_LINE: f32 = 2.0;

/// How wide the cursor's bar is drawn, and the least it is drawn tall, in
/// pane pixels: a bar on the left of its character, visible over a
/// footnote's type.
const CARET_WIDTH: f32 = 2.0;
const MIN_CARET_HEIGHT: f32 = 8.0;

/// Hands each drawn page, and each overlay, a key of its own.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// Which question a prompt's answer belongs to: what to look for down the
/// document, and what to look for back up it.
const ASK_SEARCH: &str = "search";
const ASK_SEARCH_BACK: &str = "search-back";

/// The header's questions: which page to go to, and what to zoom to.
const ASK_PAGE: &str = "page";
const ASK_PASSWORD: &str = "password";
const ASK_ZOOM: &str = "zoom";

/// The menu's entries, a group at a time, by the tables' keys and named
/// shorter than the help list names them: finding a place, the zoom, and
/// the colors. Copying the selection leads them while there is one.
const MENU_COPY: &str = "Copy";
const MENU_ANNOTATE: &str = "Change Annotation…";
const MENU_DELETE: &str = "Delete Annotation…";
const MENU: [&[(Act, &str)]; 4] = [
    &[
        (Act::Search(true), "Find"),
        (Act::AskPage, "Go to Page"),
        (Act::Outline, "Outline"),
    ],
    &[
        (Act::Zoom(1), "Zoom In"),
        (Act::Zoom(-1), "Zoom Out"),
        (Act::FitWidth, "Fit Width"),
    ],
    &[
        (Act::Invert, "Invert Colors"),
        (Act::ShowLinks, "Show Links"),
    ],
    &[(Act::SyncBack, "SyncTeX Backward")],
];

/// The most of the pane's rows the open outline takes over the pages.
const OUTLINE_SHARE: f32 = 0.6;

/// The cells the outline's card stands in from the pane's right edge,
/// under the outline button at the header's right.
const OUTLINE_COL: usize = 1;

/// How a zoom typed at the prompt is told apart from a percentage: the
/// words, and their first letters, that fit the pages instead.
const FIT_WIDTH_WORDS: &[&str] = &["w", "width"];
const FIT_HEIGHT_WORDS: &[&str] = &["h", "height"];
const FIT_PAGE_WORDS: &[&str] = &["p", "page"];

/// What the zoom percentage is a percentage of: one pixel a point.
const PERCENT: f32 = 100.0;

/// Fraction of the viewport `C-d` and `C-u` move, the half-screen step
/// vim's own are named for.
const HALF_SCREEN: f32 = 0.5;

/// Fraction of the viewport `C-f`, `C-b`, and the page keys move. Short
/// of a whole screen on purpose: the lines that were at the edge stay on it,
/// so a page read straight through never skips a band of text.
const FULL_SCREEN: f32 = 0.9;

/// The largest count a motion will accept, so a key held on the number row
/// cannot ask the surface for a scroll it has to compute its way out of.
const MAX_COUNT: usize = 99_999;

// ========================================================================
// Data Structures
// ========================================================================

/// What a key of the viewer's own does, before the count and mode typed with
/// it say how.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    /// Escape with no cursor: drop what is half-typed.
    Abandon,
    /// Take the word spelled wrong last stepped to as right.
    AddWord,
    /// Open the Annotate menu over the selection, the word under the cursor,
    /// or the annotation there.
    Annotate,
    /// The next annotation when set, the previous otherwise.
    Annotation(bool),
    /// Ask which page to go to.
    AskPage,
    /// A cursor motion.
    Caret(Motion),
    /// `G` with a cursor: the end, or the page counted to.
    CaretEnd,
    /// Center the pages across the pane.
    Center,
    /// Scroll sideways this many steps per count.
    Columns(isize),
    /// Count the words selected, or the document's.
    Count,
    /// Crop the pages to their text, or show them whole again.
    Crop,
    /// Put a cursor in the text.
    Cursor,
    /// Delete the annotation selected or under the cursor.
    DeleteAnnotation,
    /// Wait for the character to find.
    Find(FindKind),
    /// `gg`: the first page, or with a cursor where the text starts.
    First,
    /// Fit the text's width to the pane's.
    FitContent,
    /// Fit the whole page in the pane.
    FitPage,
    /// Fit the page to the pane's width.
    FitWidth,
    /// Follow the link under the cursor.
    FollowAtCaret,
    /// Label the links in view, or the lines, for what a label is chosen
    /// for.
    Hints(HintUse),
    /// The first page.
    Home,
    /// Invert the pages' colors, or put them back.
    Invert,
    /// `G` with no cursor: the last page, or the page counted to.
    Last,
    /// Go back along the jumps made when set, forward again otherwise.
    Jump(bool),
    /// Escape with a cursor: one step back.
    Leave,
    /// Scroll this many lines per count.
    Lines(isize),
    /// The next word spelled wrong when set, the previous otherwise.
    Misspelling(bool),
    /// Open or close the outline.
    Outline,
    /// Step this many pages per count.
    Pages(isize),
    /// Put the page, or the cursor's line, at an edge.
    Place(PagePlace),
    /// Preview where the link under the cursor leads.
    PreviewAtCaret,
    /// Say where in the document the reader is.
    Position,
    /// Repeat the last find, the other way when set.
    RepeatFind(bool),
    /// Write the changes not saved yet into the file.
    Save,
    /// Scroll by this fraction of a screen.
    Screens(f32),
    /// Ask what to look for, down the document when set.
    Search(bool),
    /// Repeat the search, the other way when set.
    SearchStep(bool),
    /// Tint the sentences each their own color, or stop.
    Sentences,
    /// Underline the words spelled wrong, or stop.
    Spelling,
    /// Outline every link in view, or go back to only the one under the
    /// pointer.
    ShowLinks,
    /// Swap the selection's ends.
    SwapEnds,
    /// Go back to the LaTeX source of the cursor's spot.
    SyncBack,
    /// Take back the last change not saved yet.
    TakeBack,
    /// Show the pages small down the left, or hide them.
    Thumbnails,
    /// Ask for the password of an encrypted document.
    Unlock,
    /// Start, switch, or drop a selection.
    Visual(Visual),
    /// The `y` operator.
    Yank,
    /// Copy from the caret to the end of the line.
    YankLineTail,
    /// Zoom by this many steps.
    Zoom(isize),
}

/// A tab showing one PDF.
pub struct PdfEditor {
    /// The cursor in the text, and what it has selected.
    caret: Caret,
    /// A cell's size in pixels, which a pointer's cell is turned back into
    /// pixels by.
    cell: (f32, f32),
    /// A change to the file seen at the last look, read once it has held
    /// still for another.
    changed: Option<Stamp>,
    /// Whether the pages are cropped to their text.
    cropped: bool,
    /// The file as last read, which a rebuild is told apart from.
    disk: Option<Stamp>,
    /// Whether the file is to be looked at on the next tick: shown again, it
    /// may have been rebuilt meanwhile.
    disk_due: bool,
    /// The watch on the file while the viewer is shown, which says when a
    /// build wrote it.
    disk_watch: ShownWatch<FileWatch>,
    /// The document, once the thread has opened it.
    document: Option<Document>,
    /// Where a drag with the pointer started.
    drag_origin: Option<Pos>,
    /// Pages that could not be drawn, not asked for again.
    failed: HashSet<usize>,
    /// The form field whose value is being asked for, by its place.
    filling: Option<usize>,
    /// Numbers each layout, so a page drawn for one left behind is not taken
    /// for the current one.
    generation: u64,
    /// A scroll gliding to where it lands, while it is on its way.
    glide: Option<Glide>,
    /// The pane's rows and columns as last painted.
    grid: (usize, usize),
    /// The links in view, while their labels are up.
    hints: Option<Hints>,
    /// The link the pointer rests on, while it does.
    hover: Option<Hover>,
    /// Whether the pages are drawn with their colors inverted, light text on
    /// dark.
    inverted: bool,
    /// Where the view was when a picker over the outline began showing its
    /// sections, gone back to if the picker is called off.
    jump_origin: Option<Place>,
    /// The places jumps left (a link, a section, a page asked for, either
    /// end), latest last, for `C-o`, and the ones gone back from, for `C-i`.
    jumps_ahead: Vec<Place>,
    jumps_back: Vec<Place>,
    /// Whether every link in view is outlined, not only the one under the
    /// pointer.
    links_shown: bool,
    /// Whether the document waits for its password.
    locked: bool,
    /// Where a SyncTeX forward search landed, marked until the next key or
    /// click.
    mark: Option<PdfMark>,
    /// The changes made to the file, and the menu that makes them.
    markup: Markup,
    /// The character a right-click opened the menu over, for the one key
    /// the menu then sends.
    menu_spot: Option<Pos>,
    /// Whether the file was not on disk when last looked at.
    missing: bool,
    notice: Option<PdfNotice>,
    /// The outline, while it is open over the pages.
    outline: Option<OutlineList>,
    /// The open outline as last painted: a drop-down list over the pages.
    outline_drop: Option<DropList>,
    /// Moves whenever another document is shown, whose bookmarks may differ.
    outline_revision: u64,
    /// The pane's whole size, as the host last told it, the thumbnails'
    /// strip in it.
    outer: (f32, f32),
    /// The pixels drawn over the pages.
    overlays: Overlays,
    /// Whether the viewer is not shown: the file is not watched, and nothing
    /// is drawn, until it is.
    hidden: bool,
    /// Each page drawn and kept, at whatever scale it was drawn.
    pages: HashMap<usize, DrawnPage>,
    /// When each page was last wanted by a view, which keeps it drawn.
    wanted_at: HashMap<usize, Instant>,
    /// The size in pixels of the pane right of the thumbnails, as last drawn,
    /// which is what the pages are laid out in.
    pane: (f32, f32),
    /// The parts of pages zoomed in far, drawn sharp.
    parts: Parts,
    /// The password the document opened with, kept to read it again and to
    /// save it.
    password: Option<String>,
    path: PathBuf,
    /// The command being typed: a count, an operator, and any prefix waiting
    /// for the key that completes it.
    pending: Pending,
    /// The annotation or field the pointer rests on.
    pointed: Option<Pointed>,
    /// A link's target, shown under it before it is followed.
    preview: Option<Preview>,
    /// The rebuilt file being read, the document on screen kept until it
    /// has opened.
    reload: Option<Worker>,
    /// How many reads of the rebuilt file have failed in a row.
    reload_failures: u32,
    /// Pages asked for at the current layout and not drawn yet.
    requested: HashSet<usize>,
    /// The page to turn to as soon as the document has opened: a tab
    /// coming back after a restart, where it was left.
    resume_page: Option<usize>,
    /// How far the view is scrolled, in pixels from the column's top-left.
    scroll: (f32, f32),
    /// How many rows of breathing room the view keeps above and below a
    /// revealed cursor or off-viewport search match.
    scroll_margin: usize,
    /// What `/` or `?` last looked for, for the host to show.
    search: Option<Search>,
    /// Whether every match of `search` on visible pages is highlighted.
    search_highlighted: bool,
    /// Where the cursor and search stood when the search prompt opened: each
    /// letter typed searches from there again, and a prompt escaped out of
    /// puts them back.
    search_origin: Option<SearchOrigin>,
    /// The search as it stood when it last ran or stepped: which match the
    /// cursor is on of how many, counted then, since counting reads every
    /// page. Shown while `search_highlighted`.
    counted: Option<SearchReport>,
    /// A SyncTeX backward search on its way.
    /// Each page's sentences, while they are tinted: `None` while they
    /// are not, a page missing until it has been in view.
    sentences: Option<HashMap<usize, Vec<Vec<Run>>>>,
    /// The words spelled wrong, while they are checked.
    spelling: Option<Spelling>,
    sync: Option<BackSync>,
    /// A SyncTeX mark to show once the document has opened and the pane
    /// has a size.
    /// The box the text of the document's first pages falls in, in
    /// points, once a crop or a fit to it has asked for it.
    text_box: Option<Crop>,
    /// The pages drawn small down the pane's left, while they are shown.
    thumbnails: Option<Thumbnails>,
    waiting_mark: Option<PdfMark>,
    worker: Option<Worker>,
    zoom: Zoom,
}

/// How far a SyncTeX backward search has got, carrying the text around the
/// spot it started from to narrow SyncTeX's line down with.
enum BackSync {
    /// `synctex edit` is running.
    Locating(Context),
    /// The source SyncTeX named is being read.
    Reading(Context, Source),
    /// The files that source includes near its line are being read.
    Including(Context, Source),
}

/// A page as drawn: its pixels, and the scale they were drawn at.
struct DrawnPage {
    /// Its pixels cut to the crop they were cut to, while the pages are
    /// cropped to their text.
    cropped: Option<(Crop, u64, Arc<Pixels>)>,
    /// Whether it was drawn with its colors inverted.
    inverted: bool,
    key: u64,
    pixels: Arc<Pixels>,
    scale: f32,
    /// Whether it was drawn from the file before a rebuild: shown until the
    /// page is drawn anew, rather than a blank one.
    stale: bool,
}

/// A scroll gliding from where it was to where it lands, eased so it
/// slows into place.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Glide {
    from: (f32, f32),
    started: Instant,
    to: (f32, f32),
}

/// The links in view while their labels are up, and what typing one does.
struct Hints {
    /// What a label is chosen for.
    purpose: HintUse,
    links: Vec<Hinted>,
    /// What has been typed of a label so far.
    typed: String,
}

/// What the labels are put up for: to follow a link, to preview where one
/// leads, or to go to a line's LaTeX source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HintUse {
    Follow,
    Preview,
    Sync,
}

/// A box on a page, as `(left, top, width, height)` in points down from
/// its top-left.
type Bounds = (f32, f32, f32, f32);

/// What a label stands for: a form field, a link, or the start of a line of
/// text.
enum HintTo {
    Field(FieldPlace),
    Line(Pos),
    Link(Link),
}

/// A link in view, with the label it is chosen by.
struct Hinted {
    /// Where on its page the label is put.
    bounds: Bounds,
    /// What the label is drawn under, for the host to draw it once.
    key: u64,
    label: String,
    /// The page it is on.
    page: usize,
    to: HintTo,
}

/// The link the pointer rests on, and when where it leads is due to show.
struct Hover {
    /// When the preview is due; `None` once it is shown.
    due: Option<Instant>,
    link: Link,
    /// The page the link is on.
    page: usize,
}

/// The pages drawn small down the pane's left, the one being read framed.
#[derive(Default)]
struct Thumbnails {
    /// Each page drawn small, once drawn.
    drawn: HashMap<usize, DrawnThumb>,
    /// The pages asked to be drawn small, with the layout each was asked
    /// for: one asked for a layout since left is asked for again.
    requested: HashMap<usize, u64>,
}

/// The words spelled wrong, found a page at a time.
#[derive(Default)]
struct Spelling {
    /// The one last stepped to, by its page and its place among the page's.
    at: Option<(usize, usize)>,
    /// Each page's words spelled wrong, once it has been checked.
    found: HashMap<usize, Vec<Run>>,
}

/// A page drawn small.
struct DrawnThumb {
    /// Whether it was drawn with its colors inverted.
    inverted: bool,
    key: u64,
    pixels: Arc<Pixels>,
}

/// A link's target, shown under the link before it is followed.
struct Preview {
    /// The target page's pixels around the spot, once the page is drawn,
    /// under a key of their own.
    crop: Option<(u64, Arc<Pixels>)>,
    /// Whether the pointer resting on the link opened it, to close when the
    /// pointer leaves the link.
    hovered: bool,
    link: Link,
    /// The page the link is on.
    page: usize,
    target: Target,
}

/// What one tab's view of the document keeps while another tab on it is the
/// one acted on: where it is scrolled to, at what zoom, in what pane, and the
/// cursor in the text.
#[derive(Clone, Debug)]
struct PdfView {
    caret: Caret,
    cell: (f32, f32),
    grid: (usize, usize),
    jumps_ahead: Vec<Place>,
    jumps_back: Vec<Place>,
    outer: (f32, f32),
    pane: (f32, f32),
    scroll: (f32, f32),
    zoom: Zoom,
}

/// A place the reader was: a page, and how far down it in points.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    offset: f32,
    page: usize,
}

/// When the file was last written, and how long it was then: enough to tell
/// a rebuild from the file as it was read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

/// The colors the viewer draws over its pages, as RGBA bytes, all the
/// theme's: the window hands them over before each paint.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MarkColors {
    /// A highlight, drawn over its text until saved and saved in this color.
    pub annotation_highlight: [u8; 4],
    /// A note's square.
    pub annotation_note: [u8; 4],
    /// A line through text struck out.
    pub annotation_strike_out: [u8; 4],
    /// A line under text underlined.
    pub annotation_underline: [u8; 4],
    /// The cursor's bar in the text.
    pub caret: [u8; 4],
    /// The frame around a link to a spot in the document.
    pub link: [u8; 4],
    /// The search match the cursor is on, on a dark (inverted) page.
    pub search_current_dark: [u8; 4],
    /// The search match the cursor is on, on a light (normal) page.
    pub search_current_light: [u8; 4],
    /// The other search matches, on a dark (inverted) page.
    pub search_match_dark: [u8; 4],
    /// The other search matches, on a light (normal) page.
    pub search_match_light: [u8; 4],
    /// What is selected.
    pub selection: [u8; 4],
    /// The tints sentences are told apart by, one after another.
    pub sentences: [[u8; 4]; SENTENCE_TINTS],
    /// The line under a word spelled wrong.
    pub spelling: [u8; 4],
    /// The colors an annotation may be given, in the order they are offered.
    pub tints: [[u8; 4]; TINT_NAMES.len()],
    /// The line under a link to a web address.
    pub url: [u8; 4],
}

/// Where the cursor and search stood when the search prompt opened,
/// restored if the prompt is cancelled.
struct SearchOrigin {
    highlighted: bool,
    pointed: bool,
    pos: Option<Pos>,
    search: Option<Search>,
}

/// The single-color pixels stretched over the pages.
struct Overlays {
    blank: Overlay,
    blank_inverted: Overlay,
    caret: Overlay,
    found_dark: Overlay,
    found_light: Overlay,
    /// An unsaved highlight, and the color one is saved in.
    highlight: Overlay,
    link: Overlay,
    /// An unsaved note's square, and the color one is saved in.
    note: Overlay,
    search_match_dark: Overlay,
    search_match_light: Overlay,
    selection: Overlay,
    sentences: [Overlay; SENTENCE_TINTS],
    spelling: Overlay,
    /// An unsaved strike-out, and the color one is saved in.
    strike_out: Overlay,
    /// The colors an annotation may be given.
    tints: [Tint; TINT_NAMES.len()],
    /// An unsaved underline, and the color one is saved in.
    underline: Overlay,
    url: Overlay,
}

/// A color an annotation may be given: laid over the text of a highlight,
/// and solid for a line or a note.
struct Tint {
    line: Overlay,
    wash: Overlay,
}

/// One color, as a pixel stretched to whatever size it is drawn.
struct Overlay {
    key: u64,
    /// Whether it lies over the page's text, a highlight multiplied into
    /// the page so the text keeps its color, rather than laid over it.
    over_text: bool,
    pixels: Arc<Pixels>,
}

/// How the pages are scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zoom {
    /// The text's box fills the pane's width, its margins off the sides.
    FitContent,
    /// The tallest page fills the pane's height.
    FitHeight,
    /// The largest page fits the pane both ways.
    FitPage,
    /// The widest page fills the pane's width.
    FitWidth,
    /// This many pixels a point.
    Scale(f32),
}

/// The command being typed, which in vim's grammar is a count, then an
/// optional operator, then a key that may itself be the first of a pair.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Pending {
    /// The digits typed so far, `None` until one is. A motion with no count
    /// means once, which is not the same as a count of zero.
    count: Option<usize>,
    /// An operator waiting for the motion that says what it acts on.
    operator: Operator,
    prefix: Prefix,
}

/// A key that is the first of a pair, waiting for the one that says what it
/// meant.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Prefix {
    /// Nothing is pending; the next key starts a command.
    #[default]
    None,
    /// `f`, `F`, `t`, or `T`, waiting for the character to find.
    Find(FindKind),
    /// The first key of a sequence in `COMMON_KEYS` (`g` of `gg`, `z` of
    /// `zt`), waiting for the key that completes it.
    Keys(Key),
}

/// How the document is being read.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Mode {
    /// No cursor: the keys move the window over the document, the way a
    /// pager's do.
    #[default]
    Normal,
    /// A cursor sits in the text and the keys move it, the way vim's do.
    Cursor,
}

/// A cursor motion, repeated `count` times, with `operator` saying what is
/// being done to what it passes over.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CaretMotion {
    count: usize,
    motion: Motion,
    operator: Operator,
}

/// A find on the cursor's own line, under an operator or not.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CaretFind {
    ch: char,
    count: usize,
    kind: FindKind,
    operator: Operator,
}

/// A search down the document or back up it, under an operator or not.
#[derive(Clone, Debug, Eq, PartialEq)]
struct CaretSearch {
    count: usize,
    /// Whether the search runs down the document, which is what tells `/`
    /// from `?` and which way `n` then goes.
    forward: bool,
    operator: Operator,
    pattern: String,
}

/// `n` or `N`: the last search again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CaretSearchStep {
    count: usize,
    operator: Operator,
    /// Whether to go the other way, which is what tells `N` from `n`.
    reverse: bool,
}

/// `;` or `,`: the last find again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CaretRepeat {
    count: usize,
    operator: Operator,
    /// Whether to look the other way, which is what tells `,` from `;`.
    reverse: bool,
}

/// Where `zt`, `zz`, and `zb` put the page the cursor is on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PagePlace {
    Bottom,
    Center,
    Top,
}

/// What a resolved key asks the surface to do. One variant per command the
/// viewer has, so the key handling decides *what* and this decides *how to
/// say it*: the two cannot drift into disagreeing about a script's name.
#[derive(Clone, Debug, PartialEq)]
enum Command {
    /// Put a cursor in the text.
    CaretEnter,
    /// Find a character on the cursor's own line.
    CaretFind(CaretFind),
    /// Take the cursor back out of the text.
    CaretLeave,
    /// Move the cursor, or act on what the motion passes over.
    CaretMotion(CaretMotion),
    /// Put the cursor's own line at an edge of the pane, moving the window
    /// and not the cursor.
    CaretPlaceLine(PagePlace),
    /// Repeat the last find, the same way or the opposite one.
    CaretRepeatFind(CaretRepeat),
    /// Look for text, down the document or back up it.
    CaretSearch(CaretSearch),
    /// Repeat the last search, the same way or the opposite one.
    CaretSearchStep(CaretSearchStep),
    /// Put the cursor on the other end of the selection.
    CaretSwapEnds,
    /// Start, change, or drop a selection.
    CaretVisual(Visual),
    /// Copy whole lines from the cursor's own.
    CaretYankLines(usize),
    /// Copy what is selected.
    CaretYankSelection,
    /// Center the pages across the pane.
    CenterPages,
    /// Fit the text's width to the pane, its margins off the sides.
    FitContent,
    /// Fit the page's width to the pane, which also ends a zoom.
    FitWidth,
    /// Crop the pages to their text, or show them whole again.
    ToggleCrop,
    /// Invert the pages' colors, or put them back.
    Invert,
    /// Open the outline, or close it.
    ToggleOutline,
    /// Say how many words are selected, or are in the document.
    ReportCount,
    /// Outline every link in view, or only the one under the pointer.
    ToggleLinks,
    /// Tint the sentences each their own color, or stop.
    ToggleSentences,
    /// Show the pages small down the left, or hide them.
    ToggleThumbnails,
    /// Underline the words spelled wrong, or stop.
    ToggleSpelling,
    /// Go to the next word spelled wrong when set, the previous otherwise.
    StepMisspelling(bool),
    /// Take the word spelled wrong last stepped to as right.
    AddWord,
    /// Show the pages at this zoom.
    SetZoom(Zoom),
    /// Jump to an absolute page, clamped by the surface.
    GoToPage(usize),
    /// Step this many pages, backwards when negative.
    GoToPageBy(isize),
    /// Jump to the last page.
    GoToLastPage,
    /// Put the current page at an edge of the viewport, scrolling nothing
    /// else.
    Place(PagePlace),
    /// Report where in the document the reader is.
    ReportPosition,
    /// Scroll sideways by this many steps, left when negative.
    ScrollColumns(isize),
    /// Scroll by this many lines, up when negative.
    ScrollLines(isize),
    /// Scroll by this fraction of the viewport, up when negative.
    ScrollScreens(f32),
    /// Zoom in when positive, out when negative.
    Zoom(isize),
}

// ========================================================================
// Overlay
// ========================================================================

impl Overlay {
    /// A pixel of `color`, under a key of its own.
    fn new(color: [u8; 4]) -> Self {
        Self {
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            over_text: false,
            pixels: Arc::new(Pixels {
                height: 1,
                rgba: color.to_vec(),
                width: 1,
            }),
        }
    }

    /// Draw in `rgba` from now on, under a new key only when it changes.
    fn set_rgba(&mut self, rgba: [u8; 4]) {
        if self.pixels.rgba != rgba {
            *self = Self::new(rgba);
        }
    }

    /// The color it draws.
    fn rgba(&self) -> [u8; 4] {
        let mut rgba = [0; 4];
        for (to, from) in rgba.iter_mut().zip(&self.pixels.rgba) {
            *to = *from;
        }
        rgba
    }

    /// Its red, green and blue, from 0 to 1.
    fn color(&self) -> [f32; 3] {
        let [red, green, blue, _] = self.rgba();
        [red, green, blue].map(|channel| f32::from(channel) / f32::from(u8::MAX))
    }

    /// Draw in `rgba` over the page's text, multiplied into the page so
    /// the text keeps its color: one given solid takes [`OVER_TEXT_ALPHA`].
    fn set_over_text(&mut self, rgba: [u8; 4]) {
        let alpha = match rgba[3] == u8::MAX {
            true => OVER_TEXT_ALPHA,
            false => rgba[3],
        };
        self.set_rgba([rgba[0], rgba[1], rgba[2], alpha]);
        self.over_text = true;
    }

    /// The color drawn over `rect`, `(left, top, width, height)` in the pane.
    fn tile(&self, rect: (f32, f32, f32, f32)) -> Tile {
        let blend = match self.over_text {
            true => Blend::Multiply,
            false => Blend::Over,
        };
        Tile {
            blend,
            content: Content::Pixels(Arc::clone(&self.pixels)),
            height: rect.3,
            key: self.key,
            width: rect.2,
            x: rect.0,
            y: rect.1,
        }
    }
}

// ========================================================================
// Overlays
// ========================================================================

impl Overlays {
    /// Active search match overlay for the page's current surface polarity.
    fn found(&self, inverted: bool) -> &Overlay {
        match inverted {
            true => &self.found_dark,
            false => &self.found_light,
        }
    }

    /// Non-active search match overlay for the page's current surface polarity.
    fn search_match(&self, inverted: bool) -> &Overlay {
        match inverted {
            true => &self.search_match_dark,
            false => &self.search_match_light,
        }
    }
}

// ========================================================================
// PdfEditor
// ========================================================================

impl PdfEditor {
    /// A tab showing `path`, opened on a thread of its own.
    pub fn new(path: PathBuf) -> Self {
        let source = Opening {
            path: path.clone(),
            ..Opening::default()
        };
        Self::opening(Some(Worker::open(source)), path)
    }

    /// The editor showing `path`, turned to `page` as soon as the document has
    /// opened: a tab coming back after a restart, where it was left.
    pub fn at_page(path: PathBuf, page: Option<usize>) -> Self {
        Self {
            resume_page: page.filter(|page| *page > 1),
            ..Self::new(path)
        }
    }

    /// Whether `path` is a file this viewer should be the one to open.
    pub fn handles(path: &Path) -> bool {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    }

    fn opening(worker: Option<Worker>, path: PathBuf) -> Self {
        Self {
            caret: Caret::default(),
            cell: (0.0, 0.0),
            changed: None,
            cropped: false,
            disk: stamp(&path),
            disk_due: false,
            disk_watch: ShownWatch::stale(),
            document: None,
            drag_origin: None,
            failed: HashSet::new(),
            filling: None,
            generation: 0,
            glide: None,
            grid: (0, 0),
            hints: None,
            hover: None,
            inverted: false,
            jump_origin: None,
            jumps_ahead: Vec::new(),
            jumps_back: Vec::new(),
            links_shown: false,
            locked: false,
            mark: None,
            markup: Markup::default(),
            menu_spot: None,
            missing: false,
            notice: None,
            outline: None,
            outline_drop: None,
            outline_revision: 0,
            outer: (0.0, 0.0),
            overlays: Overlays {
                blank: Overlay::new(BLANK_COLOR),
                blank_inverted: Overlay::new(BLANK_INVERTED_COLOR),
                caret: Overlay::new(UNSET_COLOR),
                found_dark: Overlay::new(UNSET_COLOR),
                found_light: Overlay::new(UNSET_COLOR),
                highlight: Overlay::new(UNSET_COLOR),
                link: Overlay::new(UNSET_COLOR),
                note: Overlay::new(UNSET_COLOR),
                search_match_dark: Overlay::new(UNSET_COLOR),
                search_match_light: Overlay::new(UNSET_COLOR),
                selection: Overlay::new(UNSET_COLOR),
                sentences: [UNSET_COLOR; SENTENCE_TINTS].map(Overlay::new),
                spelling: Overlay::new(UNSET_COLOR),
                strike_out: Overlay::new(UNSET_COLOR),
                tints: TINT_NAMES.map(|_| Tint {
                    line: Overlay::new(UNSET_COLOR),
                    wash: Overlay::new(UNSET_COLOR),
                }),
                underline: Overlay::new(UNSET_COLOR),
                url: Overlay::new(UNSET_COLOR),
            },
            hidden: true,
            pages: HashMap::new(),
            wanted_at: HashMap::new(),
            pane: (0.0, 0.0),
            parts: Parts::default(),
            password: None,
            path,
            pending: Pending::default(),
            pointed: None,
            preview: None,
            reload: None,
            reload_failures: 0,
            requested: HashSet::new(),
            resume_page: None,
            scroll: (0.0, 0.0),
            scroll_margin: DEFAULT_SCROLL_MARGIN,
            search: None,
            search_highlighted: false,
            search_origin: None,
            counted: None,
            sentences: None,
            spelling: None,
            sync: None,
            text_box: None,
            thumbnails: None,
            waiting_mark: None,
            worker,
            zoom: Zoom::FitWidth,
        }
    }

    // --------------------------------------------------------------------
    // The grammar
    // --------------------------------------------------------------------
}

// ========================================================================
// Free functions
// ========================================================================

/// Copy `text` to the clipboard, saying how many characters it holds rather
/// The first `count` labels made of [`HINT_KEYS`], all the same length:
/// the shortest that gives every link one of its own.
fn hint_labels(count: usize) -> Vec<String> {
    let base = HINT_KEYS.len();
    let mut length = 1;
    while base.pow(length) < count {
        length += 1;
    }
    (0..count)
        .map(|mut index| {
            let mut label = vec![HINT_KEYS[0]; length as usize];
            for slot in label.iter_mut().rev() {
                *slot = HINT_KEYS[index % base];
                index /= base;
            }
            label.into_iter().collect()
        })
        .collect()
}

/// The four sides of `rect`, `(left, top, width, height)` in the pane,
/// drawn `thickness` thick in `overlay`'s color, inside it.
fn frame(overlay: &Overlay, rect: (f32, f32, f32, f32), thickness: f32) -> [Tile; 4] {
    let (x, y, width, height) = rect;
    [
        (x, y, width, thickness),
        (x, y + height - thickness, width, thickness),
        (x, y, thickness, height),
        (x + width - thickness, y, thickness, height),
    ]
    .map(|side| overlay.tile(side))
}

/// The part of `pixels` in `rect`, `(left, top, width, height)` in its
/// pixels, cut short at its edges.
fn crop_rect(pixels: &Pixels, rect: (u32, u32, u32, u32)) -> Pixels {
    let (left, top) = (rect.0.min(pixels.width), rect.1.min(pixels.height));
    let width = rect.2.min(pixels.width - left);
    let height = rect.3.min(pixels.height - top);
    let row = pixels.width as usize * 4;
    let rgba = (top..top + height)
        .flat_map(|y| {
            let start = y as usize * row + left as usize * 4;
            pixels.rgba[start..start + width as usize * 4]
                .iter()
                .copied()
        })
        .collect();
    Pixels {
        height,
        rgba,
        width,
    }
}

/// When `path` was last written and how long it is, or `None` where it
/// cannot be looked at.
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some(Stamp {
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

/// Open `source` in the editor, at its line, beside the PDF viewer so the
/// document stays in sight.
fn open_source(source: Source) -> EditorOutcome {
    EditorOutcome::OpenBeside(OpenTarget::at_line(source.path, source.line))
}

/// What vim's own key for `kind` is, as the status bar shows it pending.
fn find_key(kind: FindKind) -> &'static str {
    match kind {
        FindKind::Backward => "F",
        FindKind::BackwardTill => "T",
        FindKind::Forward => "f",
        FindKind::ForwardTill => "t",
    }
}

/// How far below the pane's top something `height` tall stands when placed
/// at `place` in a pane `room` tall, `margin` off the edge it is put at.
fn place_offset(place: PagePlace, height: f32, room: f32, margin: f32) -> f32 {
    match place {
        PagePlace::Top => margin,
        PagePlace::Center => (room - height) / 2.0,
        PagePlace::Bottom => room - height - margin,
    }
}

/// How far `value` lies outside `[low, high]`, or nothing inside it.
fn outside(value: f32, low: f32, high: f32) -> f32 {
    if value < low {
        return low - value;
    }
    (value - high).max(0.0)
}

// ========================================================================
// Pdf
// ========================================================================

/// The PDF viewer as a tool Winter builds in and may switch off.
pub struct Pdf;

impl BuiltIn for Pdf {
    fn id(&self) -> &'static str {
        "pdf"
    }

    fn register(&self, registrar: &mut Registrar) {
        registrar.viewer(FileViewer {
            claims: PdfEditor::handles,
            header_icons: &HEADER_ICONS,
            icon: "file/file_pdf",
            key_tables: KEY_TABLES,
            name: "pdf",
            offers: PdfEditor::handles,
            open: |path, page| Box::new(PdfEditor::at_page(path, page)),
            page_text: Some(|bytes| pages_lines(bytes).map(Iterator::collect)),
            prepare: Some(prepare),
            show_mark: Some(|page, mark| {
                page.with_kind_mut(|pdf: &mut PdfEditor| pdf.show_mark(mark));
            }),
            shows_any_bytes: false,
            title: "PDF",
        });
    }
}

/// Hand the viewer in `page` what the window says before a frame: the
/// sentence wash, the scroll margin, and the theme's colors.
fn prepare(page: &mut dyn Page, settings: &ViewSettings) {
    let colors = mark_colors(&settings.theme.pdf);
    page.with_kind_mut(|pdf: &mut PdfEditor| {
        pdf.set_sentence_wash(settings.sentences);
        pdf.set_scroll_margin(settings.scroll_margin);
        pdf.set_mark_colors(colors);
    });
}

/// The viewer's colors from the theme's `pdf` block, as RGBA bytes; one the
/// theme leaves unset, which a built-in theme never does, draws nothing.
fn mark_colors(pdf: &PdfColors) -> MarkColors {
    let rgba = |color: Option<Rgb>| color.map_or([0; 4], |c| [c.r, c.g, c.b, c.a]);
    MarkColors {
        annotation_highlight: rgba(pdf.annotation_highlight),
        annotation_note: rgba(pdf.annotation_note),
        annotation_strike_out: rgba(pdf.annotation_strike_out),
        annotation_underline: rgba(pdf.annotation_underline),
        caret: rgba(pdf.caret),
        link: rgba(pdf.link),
        search_current_dark: rgba(pdf.search_current_dark),
        search_current_light: rgba(pdf.search_current_light),
        search_match_dark: rgba(pdf.search_match_dark),
        search_match_light: rgba(pdf.search_match_light),
        selection: rgba(pdf.selection),
        sentences: [
            pdf.sentence_1,
            pdf.sentence_2,
            pdf.sentence_3,
            pdf.sentence_4,
        ]
        .map(rgba),
        spelling: rgba(pdf.spelling),
        tints: [
            pdf.annotation_yellow,
            pdf.annotation_green,
            pdf.annotation_blue,
            pdf.annotation_purple,
            pdf.annotation_pink,
            pdf.annotation_red,
            pdf.annotation_orange,
        ]
        .map(rgba),
        url: rgba(pdf.url),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests;

/// What the tests of a PDF's readers build on, here and in the app's.
#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    /// A PDF of one page per entry of `pages`, each line of an entry set in
    /// Helvetica down the page.
    pub fn pdf_with_text(pages: &[&[&str]]) -> Vec<u8> {
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            String::new(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut kids = Vec::new();
        for lines in pages {
            let mut content = String::from("BT /F1 12 Tf 14 TL 20 180 Td ");
            for line in lines.iter() {
                content.push_str(&format!("({line}) Tj T* "));
            }
            content.push_str("ET");
            objects.push(format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ));
            let contents = objects.len();
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources << /Font << /F1 3 0 R >> >> /Contents {contents} 0 R >>"
            ));
            kids.push(format!("{} 0 R", objects.len()));
        }
        objects[1] = format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        );
        let mut pdf = String::from("%PDF-1.4\n");
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for (index, object) in objects.iter().enumerate() {
            table.push_str(&format!("{:010} 00000 n \n", pdf.len()));
            pdf.push_str(&format!("{} 0 obj {object} endobj\n", index + 1));
        }
        let start = pdf.len();
        pdf.push_str(&format!(
            "{table}trailer << /Root 1 0 R /Size {} >>\nstartxref\n{start}\n%%EOF\n",
            objects.len() + 1
        ));
        pdf.into_bytes()
    }
}
