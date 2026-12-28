//! What a debugger shows in the text: a dot by each line a program is to
//! stop at, the line it is stopped at, and what its variables hold beside
//! the lines naming them. The window says what to show for each file, and
//! reads back the lines edits have moved the dots to.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use cherry::misty::HighlightStyle;
use cherry::{Decoration, DecorationKind, DocumentId, GutterLane, HighlightId, Inlay, Sign};
use misty::{Point, Rect, Rgb, Theme};
use winter_dap::adapters::Language;

use super::requests::Card;
use super::session::Session;
use super::{TextEditor, session};

// ========================================================================
// Constants
// ========================================================================

/// The owner of the breakpoints' signs, which are read back.
const BREAKPOINTS: &str = "breakpoints";

/// The owner of everything else shown: where the program is stopped.
const STOPPED: &str = "stopped";

/// The gutter lane the dots are in, and the cells it takes.
const LANE: &str = "debugger";
const LANE_CELLS: u16 = 2;

/// The cells of the column left of the line numbers other signs are in.
const SIGN_CELLS: u16 = 2;

/// The marks: a breakpoint, one with a condition or a message, one that is
/// off or that the program will not stop at, and where the program is. The
/// large circles, as the small ones are how the editor shows a problem.
const DOT: &str = "\u{2b24}";
const DOT_MORE: &str = "\u{2b22}";
const DOT_OFF: &str = "\u{25ef}";
const ARROW: &str = "\u{25b6}";

/// What the sign of where the program is stopped says.
const STOPPED_HERE: &str = "Stopped here";
const CALLED_HERE: &str = "In a call made here";

/// How much of the warning color washes the line stopped at, in the call
/// stopped in and in one that made a call.
const LINE_WASH: f32 = 0.22;
const CALLER_WASH: f32 = 0.10;

/// How long the pointer rests on a name before its value is asked for.
const REST: Duration = Duration::from_millis(350);

/// How far over the line stopped at a variable is looked for.
const VALUE_LINES: usize = 200;

/// The longest value shown beside a line, and the longest of a line's
/// values together.
const VALUE_CHARS: usize = 48;
const LINE_CHARS: usize = 120;

/// What sets the values apart from the line they follow.
const VALUE_GAP: &str = "    ";

// ========================================================================
// Data Structures
// ========================================================================

/// A name the pointer rests on.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pointed {
    /// The cell pointed at, which its card hangs from.
    cell: Rect,
    /// When its value is to be asked for; `None` once it was.
    due: Option<Instant>,
    /// The name, with the path of fields to it.
    expression: String,
    /// Where its last word starts in the text.
    start: usize,
}

/// What the debugger shows in one file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DebugMarks {
    /// The file's breakpoints, by line.
    pub breakpoints: Vec<BreakpointMark>,
    /// Where the program is, where that is in the file.
    pub stopped: Option<StoppedAt>,
}

/// A breakpoint, as the gutter shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BreakpointMark {
    /// Its line, from 1.
    pub line: u32,
    /// How it is drawn.
    pub look: BreakpointLook,
    /// What it says under the pointer.
    pub note: String,
}

/// How a breakpoint is drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BreakpointLook {
    /// The program stops at it only sometimes, or writes instead.
    Conditional,
    /// It is off, or the program running will not stop at it.
    Off,
    /// The program stops at it.
    On,
}

/// Where a program is stopped in a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoppedAt {
    /// The line, from 1.
    pub line: u32,
    /// Whether it is the innermost call, rather than one that made a call.
    pub top: bool,
    /// The variables there and what each holds.
    pub values: Vec<(String, String)>,
    /// The exception it is stopped at, in a phrase.
    pub why: Option<String>,
}

/// What is laid in a document, so it is laid again only when it changes.
#[derive(Clone, Debug)]
struct Laid {
    /// The number of the first of the styles it is drawn in.
    base: usize,
    marks: DebugMarks,
    /// The document's version the dots' lines were last read at.
    read: Option<u64>,
}

/// What the debugger shows across the files, open or not.
#[derive(Debug, Default)]
pub(super) struct Debugging {
    laid: HashMap<DocumentId, Laid>,
    marks: HashMap<PathBuf, DebugMarks>,
}

/// The styles the marks are drawn in, by their place after the first.
#[derive(Clone, Copy)]
enum Look {
    On,
    Off,
    Arrow,
    Line,
    Caller,
}

// ========================================================================
// Session: the marks
// ========================================================================

impl Session {
    /// Lay the marks of `document`'s file in it, where they changed, their
    /// highlight ids numbered from `base`: the styles to draw them by.
    pub(crate) fn lay_debugging(
        &mut self,
        document: DocumentId,
        base: usize,
        theme: &Theme,
    ) -> Vec<HighlightStyle> {
        let path = self.files.get(&document).map(|file| file.path.as_path());
        let marks = path.and_then(|path| self.debugging.marks.get(path));
        let laid = self.debugging.laid.get(&document);
        match (marks, laid) {
            (None, None) => return Vec::new(),
            (None, Some(_)) => {
                self.debugging.laid.remove(&document);
                for owner in [BREAKPOINTS, STOPPED] {
                    self.editor.clear_decorations(document, owner);
                }
                self.editor.set_gutter_lanes(document, Vec::new());
                return Vec::new();
            }
            (Some(marks), Some(laid)) if laid.base == base && laid.marks == *marks => {}
            (Some(marks), _) => {
                let marks = marks.clone();
                self.lay_marks(document, base, &marks);
                let laid = Laid {
                    base,
                    marks,
                    read: self.editor.document_version(document),
                };
                self.debugging.laid.insert(document, laid);
            }
        }
        styles(theme)
    }

    /// Lay `marks` in `document`, in place of any before.
    fn lay_marks(&mut self, document: DocumentId, base: usize, marks: &DebugMarks) {
        let id = |look: Look| {
            let id = u16::try_from(base + look as usize).unwrap_or(u16::MAX);
            DecorationKind::Background(HighlightId::new(id))
        };
        let lane = GutterLane {
            name: LANE.to_owned(),
            width: LANE_CELLS,
        };
        self.editor.set_gutter_lanes(document, vec![lane]);
        let dots = marks.breakpoints.iter().map(|mark| {
            let (text, look) = match mark.look {
                BreakpointLook::Conditional => (DOT_MORE, Look::On),
                BreakpointLook::Off => (DOT_OFF, Look::Off),
                BreakpointLook::On => (DOT, Look::On),
            };
            Sign::new(from_zero(mark.line), text, id(look))
                .with_note(mark.note.as_str())
                .in_lane(LANE)
        });
        self.editor.set_signs(document, BREAKPOINTS, dots.collect());
        let (mut arrow, mut wash, mut inlays) = (Vec::new(), Vec::new(), Vec::new());
        if let Some(stopped) = &marks.stopped {
            let line = from_zero(stopped.line);
            // By a breakpoint its dot stays: the wash says where it is.
            if marks.breakpoints.iter().all(|it| it.line != stopped.line) {
                let note = if stopped.top {
                    STOPPED_HERE
                } else {
                    CALLED_HERE
                };
                let sign = Sign::new(line, ARROW, id(Look::Arrow));
                arrow.push(sign.with_note(note).in_lane(LANE));
            }
            let start = self.offset_of(document, line, 0);
            let end = self.offset_of(document, line + 1, 0);
            let look = if stopped.top {
                Look::Line
            } else {
                Look::Caller
            };
            wash.push(Decoration::new(start..end, id(look)));
            let lines = self.lines(document);
            let mut said = values_by_line(&lines, line, &stopped.values);
            if let Some(why) = &stopped.why {
                let why: String = why
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(LINE_CHARS)
                    .collect();
                match said.iter_mut().find(|(at, _)| *at == line) {
                    Some((_, text)) => text.insert_str(0, &format!("{VALUE_GAP}{why}")),
                    None => said.push((line, format!("{VALUE_GAP}{why}"))),
                }
            }
            for (at, text) in said {
                let end = lines.get(at).map_or(0, |line| line.chars().count());
                inlays.push(Inlay::new(self.offset_of(document, at, end), text));
            }
        }
        self.editor.set_signs(document, STOPPED, arrow);
        self.editor.set_decorations(document, STOPPED, wash);
        self.editor.set_inlays(document, STOPPED, inlays);
    }
}

// ========================================================================
// TextEditor: debugging
// ========================================================================

impl TextEditor {
    /// The file and the line (from 1) the cursor is on.
    pub fn debug_place(&self) -> (PathBuf, u32) {
        let (line, _) = self.cursor_line_column();
        let line = u32::try_from(line + 1).unwrap_or(u32::MAX);
        (self.path.clone(), line)
    }

    /// The file's text, for what is at the cursor to be made out of it.
    pub fn debug_text(&self) -> String {
        self.lines().join("\n")
    }

    /// The expression at the cursor: the selection, else the name there
    /// with what it is a part of (`self.point.x`).
    pub fn expression_here(&self) -> Option<String> {
        let view = self.view_id();
        let selected = session::with(|session| {
            let state = session.editor.view(view)?;
            let document = session.editor.document(self.document)?;
            let range = super::own::selected(state, document)?;
            Some(document.slice(range))
        });
        if let Some(selected) = selected.filter(|text| !text.trim().is_empty()) {
            return Some(selected.trim().to_owned());
        }
        let (line, column) = self.cursor_line_column();
        let lines = self.lines();
        expression_at(lines.get(line)?, column)
    }

    /// Whether a program is stopped, so that a name has a value to show.
    pub(super) fn has_values(&self) -> bool {
        session::with(|session| {
            let mut marks = session.debugging.marks.values();
            marks.any(|marks| marks.stopped.is_some())
        })
    }

    /// Shows `text`, what an expression came to, in a card at the cursor.
    pub fn show_value(&mut self, text: String) {
        self.lsp.card = Some(Card {
            at: None,
            code: true,
            footer: None,
            text,
        });
    }

    /// Follows the pointer to `point`, or out of the text (`None`), while a
    /// program is stopped: a name it comes to rest on is asked for, and the
    /// card of one it left goes. Whether a card went.
    pub(super) fn point_at(&mut self, point: Option<Point>, now: Instant) -> bool {
        let name = point
            .filter(|_| self.has_values() && Language::of(&self.path).is_some())
            .and_then(|point| self.name_under(point));
        let resting = match (&name, &self.pointed) {
            (Some(name), Some(pointed)) => {
                (name.start, &name.expression) == (pointed.start, &pointed.expression)
            }
            _ => false,
        };
        if resting {
            return false;
        }
        self.pointed = name.map(|name| Pointed {
            due: Some(now + REST),
            ..name
        });
        self.close_pointed_card()
    }

    /// Forgets the name the pointer rests on, as a key, a press, or the text
    /// scrolling under it does. Whether its card was open.
    pub(super) fn stop_pointing(&mut self) -> bool {
        self.pointed = None;
        self.close_pointed_card()
    }

    fn close_pointed_card(&mut self) -> bool {
        let open = self.lsp.card.as_ref().is_some_and(|card| card.at.is_some());
        open && self.close_card()
    }

    /// When the name the pointer rests on is next to be asked for.
    pub(super) fn pointed_next_tick(&self) -> Option<Instant> {
        self.pointed.as_ref()?.due
    }

    /// The name the pointer has rested on long enough by `now`, once.
    pub(super) fn pointed_tick(&mut self, now: Instant) -> Option<String> {
        let pointed = self.pointed.as_mut()?;
        pointed.due.take_if(|due| *due <= now)?;
        Some(pointed.expression.clone())
    }

    /// Shows `text`, what `expression` came to, at the pointer, if it still
    /// rests there.
    pub fn show_pointed_value(&mut self, expression: &str, text: String) {
        let Some(pointed) = self.pointed.as_ref() else {
            return;
        };
        if pointed.expression == expression && pointed.due.is_none() {
            self.lsp.card = Some(Card {
                at: Some(pointed.cell),
                code: true,
                footer: None,
                text,
            });
        }
    }

    /// The name under `point`, with the path of fields to it. Only a name,
    /// never a selection: resting the pointer must not run a call.
    fn name_under(&self, point: Point) -> Option<Pointed> {
        let id = self.view_id();
        let (cell, offset) = self.with_view(|view| {
            session::with(|session| {
                let editor = &session.editor;
                let state = editor.view(id)?;
                let (cols, rows) = (state.cols(), state.rows());
                // Any cell of the text drawn tells where every other is.
                let shown = |column, row| {
                    let offset = editor.offset_at_cell(id, column, row)?;
                    Some((view.offset_rect(editor, offset)?, column, row))
                };
                let (known, column, row) =
                    (0..rows).find_map(|row| (0..cols).find_map(|column| shown(column, row)))?;
                let across = ((point.x - known.x) / known.width).floor() + f32::from(column);
                let down = ((point.y - known.y) / known.height).floor() + f32::from(row);
                let inside = (0.0..f32::from(cols)).contains(&across)
                    && (0.0..f32::from(rows)).contains(&down);
                if !inside {
                    return None;
                }
                let offset = editor.offset_at_cell(id, across as u16, down as u16)?;
                Some((view.offset_rect(editor, offset)?, offset))
            })
        })?;
        let (line, column) = session::with(|session| {
            let document = session.editor.document(self.document)?;
            let at = document.char_to_position(offset)?;
            Some((document.line_text(at.line)?.to_string(), at.column))
        })?;
        let expression = expression_at(&line, column)?;
        let chars: Vec<char> = line.chars().collect();
        Some(Pointed {
            cell,
            due: None,
            expression,
            start: offset - column + word_start(&chars, column),
        })
    }

    /// Whether the pointer at `x` is over the signs left of the line
    /// numbers, the view drawn from `left` and the cursor put in the row
    /// pressed.
    ///
    /// `false` for a file no debugger reads, whose signs take no press.
    pub(super) fn is_over_signs(&self, x: f32) -> bool {
        if Language::of(&self.path).is_none() {
            return false;
        }
        let lane = session::with(|session| {
            let laid = session.debugging.laid.contains_key(&self.document);
            if laid { LANE_CELLS } else { 0 }
        });
        let Some(cell) = self.with_view(|view| view.cursor_rect()) else {
            return false;
        };
        x >= self.left.get() && x < self.left.get() + cell.width * f32::from(SIGN_CELLS + lane)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Show `marks` in the files they are for, and nothing in any other.
pub fn mark_debugging(marks: HashMap<PathBuf, DebugMarks>) {
    session::with(|session| session.debugging.marks = marks);
}

/// The files whose breakpoints edits have moved since last asked, each with
/// the lines (from 1) they are on now, in the order they were given.
pub fn take_moved_breakpoints() -> Vec<(PathBuf, Vec<u32>)> {
    session::with(|session| {
        let mut moved = Vec::new();
        for (document, laid) in &mut session.debugging.laid {
            let version = session.editor.document_version(*document);
            if version == laid.read || laid.marks.breakpoints.is_empty() {
                continue;
            }
            laid.read = version;
            let lines: Vec<u32> = session
                .editor
                .signs(*document, BREAKPOINTS)
                .iter()
                .filter_map(|sign| u32::try_from(sign.line + 1).ok())
                .collect();
            let were = laid.marks.breakpoints.iter().map(|mark| mark.line);
            if lines.len() != laid.marks.breakpoints.len() || were.eq(lines.iter().copied()) {
                continue;
            }
            if let Some(file) = session.files.get(document) {
                moved.push((file.path.clone(), lines));
            }
        }
        // A document closed is laid in no more.
        let files = &session.files;
        session
            .debugging
            .laid
            .retain(|document, _| files.contains_key(document));
        moved
    })
}

/// The styles of each [`Look`], in order.
fn styles(theme: &Theme) -> Vec<HighlightStyle> {
    let text = |color: Rgb| HighlightStyle {
        foreground: Some(color),
        ..HighlightStyle::default()
    };
    let wash = |share: f32| HighlightStyle {
        background: Some(washed(theme.warning, theme.background, share)),
        ..HighlightStyle::default()
    };
    vec![
        text(theme.danger),
        text(theme.muted),
        text(theme.warning),
        wash(LINE_WASH),
        wash(CALLER_WASH),
    ]
}

/// `share` of `color` over `under`.
fn washed(color: Rgb, under: Rgb, share: f32) -> Rgb {
    let mix = |color: u8, under: u8| {
        (f32::from(color) * share + f32::from(under) * (1.0 - share)).round() as u8
    };
    Rgb::new(
        mix(color.r, under.r),
        mix(color.g, under.g),
        mix(color.b, under.b),
    )
}

/// `line`, counted from 1, counted from 0.
fn from_zero(line: u32) -> usize {
    (line as usize).saturating_sub(1)
}

/// What to write beside which of `lines`, for the program stopped at
/// `line` (from 0): each of `values` beside the nearest line at or over it
/// that names it, so each is said once, near where it matters.
fn values_by_line(
    lines: &[String],
    line: usize,
    values: &[(String, String)],
) -> Vec<(usize, String)> {
    let mut left: HashMap<&str, &str> = values
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let mut found = Vec::new();
    let last = line.min(lines.len().saturating_sub(1));
    for at in (last.saturating_sub(VALUE_LINES)..=last).rev() {
        if left.is_empty() {
            break;
        }
        let Some(text) = lines.get(at) else { continue };
        let said: Vec<String> = names(text)
            .into_iter()
            .filter_map(|name| {
                let value = left.remove(name)?;
                Some(format!("{name} = {}", cut(value, VALUE_CHARS)))
            })
            .collect();
        if !said.is_empty() {
            let said = cut(&said.join(", "), LINE_CHARS);
            found.push((at, format!("{VALUE_GAP}{said}")));
        }
    }
    found.reverse();
    found
}

/// The names `line` writes, once each, in order; none in a comment line.
fn names(line: &str) -> Vec<&str> {
    let start = line.trim_start();
    if start.starts_with("//") || start.starts_with('#') {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    line.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|word| word.starts_with(|c: char| c.is_alphabetic() || c == '_'))
        .filter(|word| seen.insert(*word))
        .collect()
}

/// `text` on one line, cut to `chars` characters.
fn cut(text: &str, chars: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(chars) {
        Some((at, _)) => format!("{}\u{2026}", &text[..at]),
        None => text,
    }
}

/// Whether `c` may be in a name.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where the word ending before or holding `at` in `chars` starts.
fn word_start(chars: &[char], at: usize) -> usize {
    let word = chars[..at].iter().rev();
    at - word.take_while(|c| is_word(**c)).count()
}

/// The name at `column` of `line`, with the path of fields to it.
fn expression_at(line: &str, column: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    chars.get(column).filter(|c| is_word(**c))?;
    let mut start = word_start(&chars, column);
    let end = column + chars[column..].iter().take_while(|c| is_word(**c)).count();
    loop {
        let joint = match &chars[..start] {
            [.., '.'] => 1,
            [.., '-', '>'] | [.., ':', ':'] => 2,
            _ => break,
        };
        let before = word_start(&chars, start - joint);
        if before == start - joint {
            break;
        }
        start = before;
    }
    let name: String = chars[start..end].iter().collect();
    (!name.starts_with(|c: char| c.is_ascii_digit())).then_some(name)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::Font;
    use misty::testing::TestWindow;
    use winter_model::editor::Page;
    use winter_model::input::{Key, KeyCode};

    use super::*;

    #[test]
    fn test_each_value_is_said_once_by_the_nearest_line_naming_it() {
        let lines: Vec<String> = [
            "fn f(total: i32) {",
            "    // total is kept",
            "    let point = make(total);",
            "    total += point.x;",
            "    done(point);",
        ]
        .map(str::to_owned)
        .to_vec();
        let values = [("total", "7"), ("point", "{x:\n 1}"), ("empty", "")]
            .map(|(name, value)| (name.to_owned(), value.to_owned()));
        assert_eq!(
            values_by_line(&lines, 3, &values),
            [(3, "    total = 7, point = {x: 1}".to_owned())]
        );
        assert_eq!(
            values_by_line(&lines, 1, &values),
            [(0, "    total = 7".to_owned())],
            "not beside a comment"
        );
    }

    #[test]
    fn test_the_expression_at_a_field_is_the_path_to_it() {
        let line = "let y = self.point.x + p->q + 3.max(n);";
        let at = |text: &str| line.find(text).expect("there");
        let here = |column| expression_at(line, column);
        assert_eq!(here(at("x +")).as_deref(), Some("self.point.x"));
        assert_eq!(here(at("point")).as_deref(), Some("self.point"));
        assert_eq!(here(at("q +")).as_deref(), Some("p->q"));
        assert_eq!(here(at("3.max")), None, "a number");
        assert_eq!(here(at("+")), None);
    }

    #[test]
    fn test_a_name_the_pointer_rests_on_is_asked_for_and_its_card_goes_with_it() {
        let dir = std::env::temp_dir().join(format!("winter-pointed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("a.rs");
        std::fs::write(&path, "\nlet y = at.x;\n").expect("written");
        let mut editor = TextEditor::new(path.clone(), None).expect("opens");
        let area = Rect::new(20.0, 10.0, 600.0, 200.0);
        let window = TestWindow::new(700, 300);
        let theme = Theme::default();
        let mut frame = window.frame();
        editor.draw(&mut frame, area, &theme, &Font::default(), Vec::new(), true);
        // The middle of the cell each char of the text was drawn in.
        let over = |editor: &TextEditor, offset: usize| {
            let cell = editor.with_view(|view| {
                session::with(|session| view.offset_rect(&session.editor, offset))
            });
            let cell = cell.expect("drawn");
            Point::new(cell.x + cell.width / 2.0, cell.y + cell.height / 2.0)
        };
        let (field, word) = (over(&editor, 12), over(&editor, 1));
        let now = Instant::now();
        editor.point_at(Some(field), now);
        assert_eq!(editor.pointed_next_tick(), None, "nothing is stopped");

        let stopped = DebugMarks {
            breakpoints: Vec::new(),
            stopped: Some(StoppedAt {
                line: 2,
                top: true,
                values: Vec::new(),
                why: None,
            }),
        };
        mark_debugging(HashMap::from([(path, stopped)]));
        editor.point_at(Some(field), now);
        assert_eq!(editor.pointed_tick(now), None, "it has not rested yet");
        let rested = now + REST;
        assert_eq!(editor.pointed_tick(rested).as_deref(), Some("at.x"));
        assert_eq!(editor.pointed_tick(rested), None, "asked once");
        editor.show_pointed_value("other", "2".to_owned());
        assert_eq!(editor.lsp.card, None, "an answer come too late");
        editor.show_pointed_value("at.x", "at.x = 1".to_owned());
        assert!(
            editor
                .lsp
                .card
                .as_ref()
                .is_some_and(|card| card.at.is_some())
        );
        assert!(!editor.point_at(Some(field), rested), "still on it");
        assert!(editor.point_at(Some(word), rested), "the card goes");
        assert_eq!(editor.lsp.card, None);
        assert!(!editor.point_at(None, rested));
        assert_eq!(editor.pointed_next_tick(), None, "idle again");
        mark_debugging(HashMap::new());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_a_breakpoint_follows_its_line_through_an_edit() {
        let dir = std::env::temp_dir().join(format!("winter-debugging-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("a.rs");
        std::fs::write(&path, "one\ntwo\nthree\n").expect("written");
        let mut editor = TextEditor::new(path.clone(), None).expect("opens");
        let mark = BreakpointMark {
            line: 2,
            look: BreakpointLook::On,
            note: "Breakpoint".to_owned(),
        };
        let marks = DebugMarks {
            breakpoints: vec![mark],
            stopped: None,
        };
        mark_debugging(HashMap::from([(path.clone(), marks)]));
        let document = editor.document;
        let theme = Theme::default();
        session::with(|session| session.lay_debugging(document, 0, &theme));
        assert_eq!(take_moved_breakpoints(), []);
        for key in "Onew".chars() {
            editor.on_key(&Key::plain(KeyCode::Char(key)));
        }
        assert_eq!(take_moved_breakpoints(), [(path, vec![3])]);
        assert_eq!(take_moved_breakpoints(), [], "told once");
        mark_debugging(HashMap::new());
        let _ = std::fs::remove_dir_all(dir);
    }
}
