//! The viewer's annotations: the Annotate menu, the annotations made and
//! not saved yet, drawn over the pages, and the save that writes them into
//! the file.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::SystemTime;
use std::{env, fs, thread};

use pdfty::ops::{Point, Transform};

use winter_base::wake::wake_window;
use winter_model::editor::{EditorOutcome, PromptMode, PromptRequest};
use winter_model::input::table::{self, Binding, KeyTable, Listed};
use winter_model::input::{ActionMenuKey, Key, action_menu_key};
use winter_model::picture::Tile;
use winter_model::view::{ActionMenuCommand, ActionMenuView};

use super::annotate::{self, Annotation, LINE_WEIGHT, MarkKind, NOTE_ICON, Quad};
use super::caret::{Pos, Visual};
use super::layout::Column;
use super::notice::{FileFailure, PdfNotice};
use super::worker::Worker;
use super::{Bounds, PdfEditor, stamp};

// ========================================================================
// Constants
// ========================================================================

/// The tag a note's text is asked for under.
pub(super) const ASK_NOTE: &str = "note";

/// The keys of the Annotate menu, `a` from the text.
pub(super) const ANNOTATE_KEYS: KeyTable<MarkKind> = KeyTable {
    block: "pdf.annotate",
    bindings: &[
        Binding {
            action: MarkKind::Highlight,
            id: "highlight",
            keys: &["a"],
            label: "Highlight",
        },
        Binding {
            action: MarkKind::Underline,
            id: "underline",
            keys: &["u"],
            label: "Underline",
        },
        Binding {
            action: MarkKind::StrikeOut,
            id: "strike_out",
            keys: &["s"],
            label: "Strike out",
        },
        Binding {
            action: MarkKind::Note,
            id: "note",
            keys: &["n"],
            label: "Note: pin one, asking for its text",
        },
    ],
    configurable: true,
    title: "PDF: Annotate",
};

/// The environment variables a user's name is read from, for the author an
/// annotation is signed with.
const AUTHOR_VARIABLES: [&str; 2] = ["USER", "USERNAME"];

/// The thinnest an unsaved underline or strike-out is drawn, in pixels.
const MIN_LINE_PIXELS: f32 = 1.0;

// ========================================================================
// Data Structures
// ========================================================================

/// The viewer's annotations, from the menu that makes them to the save that
/// writes them.
#[derive(Default)]
pub(super) struct Markup {
    /// The Annotate menu while it is up: the row selected.
    menu: Option<usize>,
    /// What a note whose text is being asked for is to be pinned to.
    note_target: Option<Vec<Marked>>,
    /// Written to the file, and drawn until the file is read again.
    saved: Vec<Marked>,
    /// A save on its way.
    saving: Option<Saving>,
    /// Made and not saved yet, oldest first.
    unsaved: Vec<Marked>,
}

/// One annotation, and where it is drawn on its page.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Marked {
    pub(super) annotation: Annotation,
    /// The lines it covers, on its page as drawn at scale one.
    pub(super) spans: Vec<Bounds>,
}

/// A save on its way, on a thread of its own.
struct Saving {
    /// Set once the thread has said how it went.
    done: Arc<AtomicBool>,
    marks: Vec<Marked>,
    result: mpsc::Receiver<Result<(), String>>,
}

// ========================================================================
// Markup
// ========================================================================

impl Markup {
    /// Whether annotations are made that are not in the file yet.
    pub(super) fn is_dirty(&self) -> bool {
        !self.unsaved.is_empty() || self.saving.is_some()
    }

    /// Whether the Annotate menu is up, taking the keys.
    pub(super) fn is_menu_up(&self) -> bool {
        self.menu.is_some()
    }

    /// Whether a save has finished and waits to be taken in.
    pub(super) fn has_news(&self) -> bool {
        self.saving
            .as_ref()
            .is_some_and(|saving| saving.done.load(Ordering::Acquire))
    }

    /// The file was read again: what was saved is drawn by the page now.
    pub(super) fn forget_saved(&mut self) {
        self.saved.clear();
    }

    /// Made and not saved yet, oldest first.
    #[cfg(test)]
    pub(super) fn unsaved(&self) -> &[Marked] {
        &self.unsaved
    }

    /// Every annotation drawn over the pages, saved or not.
    pub(super) fn drawn(&self) -> impl Iterator<Item = &Marked> {
        let saving = self.saving.iter().flat_map(|saving| &saving.marks);
        self.saved.iter().chain(saving).chain(&self.unsaved)
    }
}

// ========================================================================
// PdfEditor
// ========================================================================

impl PdfEditor {
    // --------------------------------------------------------------------
    // The Annotate menu
    // --------------------------------------------------------------------

    /// `a`: the Annotate menu, over the selection or the word under the
    /// cursor.
    pub(super) fn open_annotate_menu(&mut self) -> EditorOutcome {
        if self.annotation_target(MarkKind::Highlight).is_empty() {
            self.notice = Some(PdfNotice::NothingToAnnotate);
            return EditorOutcome::Consumed;
        }
        self.markup.menu = Some(0);
        EditorOutcome::Consumed
    }

    /// The Annotate menu, while it is up.
    pub(super) fn annotate_menu(&self) -> Option<ActionMenuView> {
        let selected = self.markup.menu?;
        let listed = ANNOTATE_KEYS.listed();
        let commands = listed
            .iter()
            .filter_map(|entry| {
                Some(ActionMenuCommand::new(
                    entry.keys.first()?.clone(),
                    entry.label,
                ))
            })
            .collect();
        Some(ActionMenuView::new(ANNOTATE_KEYS.title, commands, Vec::new()).with_selected(selected))
    }

    /// The pointer moved over row `row` of the Annotate menu.
    pub(super) fn select_annotate_row(&mut self, row: usize) {
        if self.markup.menu.is_some() {
            self.markup.menu = Some(row.min(ANNOTATE_KEYS.bindings.len() - 1));
        }
    }

    /// A key while the Annotate menu is up: a kind's letter makes that
    /// kind, the arrows and `RET` choose one, `Esc` closes the menu, and any
    /// other key is ignored so a slip costs nothing.
    pub(super) fn on_annotate_menu_key(&mut self, key: &Key) -> EditorOutcome {
        let selected = self.markup.menu.unwrap_or(0);
        let last = ANNOTATE_KEYS.bindings.len() - 1;
        let chosen = match action_menu_key(key) {
            Some(ActionMenuKey::Close) => {
                self.markup.menu = None;
                return EditorOutcome::Consumed;
            }
            Some(ActionMenuKey::Next) => {
                self.markup.menu = Some((selected + 1).min(last));
                return EditorOutcome::Consumed;
            }
            Some(ActionMenuKey::Previous) => {
                self.markup.menu = Some(selected.saturating_sub(1));
                return EditorOutcome::Consumed;
            }
            Some(ActionMenuKey::Choose) => ANNOTATE_KEYS
                .bindings
                .get(selected)
                .map(|binding| binding.action),
            None => table::find(&ANNOTATE_KEYS, key),
        };
        let Some(kind) = chosen else {
            return EditorOutcome::Consumed;
        };
        self.markup.menu = None;
        self.annotate(kind)
    }

    // --------------------------------------------------------------------
    // Making annotations
    // --------------------------------------------------------------------

    /// Annotate the selection, or the word under the cursor, as `kind`: a
    /// note asks for its text first.
    pub(super) fn annotate(&mut self, kind: MarkKind) -> EditorOutcome {
        let marks = self.annotation_target(kind);
        if marks.is_empty() {
            self.notice = Some(PdfNotice::NothingToAnnotate);
            return EditorOutcome::Consumed;
        }
        self.caret.set_visual(Visual::None);
        if kind == MarkKind::Note {
            self.markup.note_target = Some(marks);
            return EditorOutcome::Prompt(PromptRequest {
                initial: String::new(),
                label: "Note".to_string(),
                mode: PromptMode::Text,
                tag: ASK_NOTE,
            });
        }
        self.markup.unsaved.extend(marks);
        EditorOutcome::Consumed
    }

    /// The note's text came back: pin it, or drop it when none was given.
    pub(super) fn on_note(&mut self, text: Option<String>) -> EditorOutcome {
        let target = self.markup.note_target.take();
        let (Some(mut marks), Some(text)) = (target, text.filter(|text| !text.trim().is_empty()))
        else {
            return EditorOutcome::Consumed;
        };
        // One note, pinned to the first page of the text.
        marks.truncate(1);
        for mark in &mut marks {
            mark.annotation.contents = text.clone();
        }
        self.markup.unsaved.extend(marks);
        EditorOutcome::Consumed
    }

    /// `u`: take back the last annotation not saved yet.
    pub(super) fn take_back_annotation(&mut self) -> EditorOutcome {
        if self.markup.unsaved.pop().is_none() {
            self.notice = Some(PdfNotice::NothingToTakeBack);
        }
        EditorOutcome::Consumed
    }

    /// What annotating as `kind` would make: one annotation for each page
    /// of the selection, or of the word under the cursor, covering its
    /// lines; none with the cursor on no text.
    fn annotation_target(&mut self, kind: MarkKind) -> Vec<Marked> {
        let spans = match self.caret.selection() {
            Some((start, end, _)) => self.selection_spans(start.page..end.page + 1),
            None => self
                .caret
                .shown()
                .and_then(|pos| self.word_span(pos))
                .into_iter()
                .collect(),
        };
        let contents = match self.caret.selection() {
            Some(_) => self
                .document
                .as_mut()
                .and_then(|doc| self.caret.selected_text(doc)),
            None => self.caret.shown().and_then(|pos| self.word_at(pos)),
        }
        .unwrap_or_default();
        let color = self.annotation_color(kind);
        let mut marks: Vec<Marked> = Vec::new();
        for (page, rect) in spans {
            let Some(to_user) = self
                .document
                .as_ref()
                .and_then(|doc| doc.to_user_space(page))
            else {
                continue;
            };
            let quad = quad_of(to_user, rect);
            match marks.last_mut() {
                Some(last) if last.annotation.page == page => {
                    last.annotation.quads.push(quad);
                    last.spans.push(rect);
                }
                _ => marks.push(Marked {
                    annotation: Annotation {
                        color,
                        contents: contents.clone(),
                        kind,
                        page,
                        quads: vec![quad],
                    },
                    spans: vec![rect],
                }),
            }
        }
        marks
    }

    /// The word the cursor is on, as `(page, its box)`; the one character
    /// it is on when that is not part of a word.
    fn word_span(&self, pos: Pos) -> Option<(usize, Bounds)> {
        let (from, to) = self.word_ends(pos)?;
        let doc = self.document.as_ref()?;
        let rect = super::marks::line_bounds(doc, pos.page, pos.line, from, to)?;
        Some((pos.page, rect))
    }

    /// The word the cursor is on, as text.
    fn word_at(&self, pos: Pos) -> Option<String> {
        let (from, to) = self.word_ends(pos)?;
        let line = self
            .document
            .as_ref()?
            .read(pos.page)?
            .lines
            .get(pos.line)?;
        Some(line.text.get(from..=to)?.iter().collect())
    }

    /// The first and last character of the word the cursor is on.
    fn word_ends(&self, pos: Pos) -> Option<(usize, usize)> {
        let line = self
            .document
            .as_ref()?
            .read(pos.page)?
            .lines
            .get(pos.line)?;
        let text = &line.text;
        let at = pos.char.min(text.len().checked_sub(1)?);
        if !text[at].is_alphanumeric() {
            return Some((at, at));
        }
        let from = text[..at]
            .iter()
            .rposition(|ch| !ch.is_alphanumeric())
            .map_or(0, |before| before + 1);
        let to = text[at..]
            .iter()
            .position(|ch| !ch.is_alphanumeric())
            .map_or(text.len() - 1, |after| at + after - 1);
        Some((from, to))
    }

    /// The color `kind` is drawn and saved in, from the theme.
    fn annotation_color(&self, kind: MarkKind) -> [f32; 3] {
        let [red, green, blue, _] = self.annotation_overlay(kind).rgba();
        [red, green, blue].map(|channel| f32::from(channel) / f32::from(u8::MAX))
    }

    fn annotation_overlay(&self, kind: MarkKind) -> &super::Overlay {
        let overlays = &self.overlays;
        match kind {
            MarkKind::Highlight => &overlays.highlight,
            MarkKind::Note => &overlays.note,
            MarkKind::StrikeOut => &overlays.strike_out,
            MarkKind::Underline => &overlays.underline,
        }
    }

    // --------------------------------------------------------------------
    // Saving
    // --------------------------------------------------------------------

    /// `C-S-s`: write the annotations not saved yet into the file, on a
    /// thread, appended so the bytes already there stay as they are.
    pub(super) fn save_annotations(&mut self) -> EditorOutcome {
        if self.markup.saving.is_some() {
            return EditorOutcome::Consumed;
        }
        if self.markup.unsaved.is_empty() {
            self.notice = Some(PdfNotice::NothingToSave);
            return EditorOutcome::Consumed;
        }
        let marks = std::mem::take(&mut self.markup.unsaved);
        let annotations: Vec<Annotation> =
            marks.iter().map(|mark| mark.annotation.clone()).collect();
        let (answer, result) = mpsc::channel();
        let done = Arc::new(AtomicBool::new(false));
        let told = Arc::clone(&done);
        let path = self.path.clone();
        let spawned = thread::Builder::new()
            .name("winter-pdf-save".to_string())
            .spawn(move || {
                let _ = answer.send(write_annotations(&path, &annotations));
                told.store(true, Ordering::Release);
                wake_window();
            });
        if let Err(error) = spawned {
            self.markup.unsaved = marks;
            self.notice = Some(PdfNotice::SaveFailed(FileFailure {
                file: self.file_name(),
                why: error.to_string(),
            }));
            return EditorOutcome::Consumed;
        }
        self.markup.saving = Some(Saving {
            done,
            marks,
            result,
        });
        EditorOutcome::Consumed
    }

    /// Take in a save that has finished: what was written stays drawn
    /// until the file read again draws it, and what failed is unsaved again.
    pub(super) fn take_saved(&mut self) {
        if !self.markup.has_news() {
            return;
        }
        let Some(saving) = self.markup.saving.take() else {
            return;
        };
        match saving.result.recv() {
            Ok(Ok(())) => {
                let count = saving.marks.len();
                self.markup.saved.extend(saving.marks);
                self.notice = Some(PdfNotice::Saved(count));
                // Read again, so the page draws what the file now holds; the
                // stamp keeps the watch from reading it a second time.
                self.disk = stamp(&self.path);
                self.changed = None;
                self.reload = Some(Worker::open(self.path.clone()));
            }
            Ok(Err(why)) => self.save_failed(saving.marks, why),
            Err(_) => self.save_failed(saving.marks, "the save stopped".to_string()),
        }
    }

    fn save_failed(&mut self, mut marks: Vec<Marked>, why: String) {
        marks.append(&mut self.markup.unsaved);
        self.markup.unsaved = marks;
        self.notice = Some(PdfNotice::SaveFailed(FileFailure {
            file: self.file_name(),
            why,
        }));
    }

    // --------------------------------------------------------------------
    // Drawing
    // --------------------------------------------------------------------

    /// The annotations not drawn by the page itself yet, over the pages in
    /// view: a highlight over its lines, a line under or through them, and
    /// a note's square.
    pub(super) fn markup_tiles(&self, column: &Column) -> Vec<Tile> {
        let shown = column.visible(self.scroll.1, self.pane.1);
        let scale = self.scale();
        let mut tiles = Vec::new();
        for mark in self.markup.drawn() {
            let page = mark.annotation.page;
            if !shown.contains(&page) {
                continue;
            }
            let kind = mark.annotation.kind;
            let overlay = self.annotation_overlay(kind);
            if kind == MarkKind::Note {
                let Some(&(left, top, _, _)) = mark.spans.first() else {
                    continue;
                };
                let icon = NOTE_ICON as f32;
                let rect = (left, top - icon, icon, icon);
                tiles.push(overlay.tile(self.on_screen(column, page, rect)));
                continue;
            }
            for &(left, top, width, height) in &mark.spans {
                let thick = (height * LINE_WEIGHT as f32).max(MIN_LINE_PIXELS / scale);
                let rect = match kind {
                    MarkKind::Highlight | MarkKind::Note => (left, top, width, height),
                    MarkKind::StrikeOut => (left, top + (height - thick) / 2.0, width, thick),
                    MarkKind::Underline => (left, top + height - thick, width, thick),
                };
                tiles.push(overlay.tile(self.on_screen(column, page, rect)));
            }
        }
        tiles
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// The quad in user space of `rect`, `(left, top, width, height)` on the
/// page as drawn, by the transform `to_user` taking the page to user space.
fn quad_of(to_user: Transform, (left, top, width, height): Bounds) -> Quad {
    let corner = |x: f32, y: f32| {
        let point = to_user.apply(Point { x, y });
        (f64::from(point.x), f64::from(point.y))
    };
    Quad {
        bottom_left: corner(left, top + height),
        bottom_right: corner(left + width, top + height),
        top_left: corner(left, top),
        top_right: corner(left + width, top),
    }
}

/// Append `annotations` to the file at `path`: written beside it and moved
/// over it, so a save cut short leaves the file as it was.
fn write_annotations(path: &Path, annotations: &[Annotation]) -> Result<(), String> {
    let original = fs::read(path).map_err(|error| error.to_string())?;
    let author = AUTHOR_VARIABLES
        .iter()
        .find_map(|name| env::var(name).ok().filter(|value| !value.is_empty()));
    let saved = annotate::append(original, annotations, author.as_deref(), SystemTime::now())
        .map_err(|error| error.to_string())?;
    let mut beside = path.as_os_str().to_owned();
    beside.push(".saving");
    fs::write(&beside, saved).map_err(|error| error.to_string())?;
    // The file moved over keeps the permissions the old one had.
    if let Ok(metadata) = fs::metadata(path) {
        let _ = fs::set_permissions(&beside, metadata.permissions());
    }
    fs::rename(&beside, path).map_err(|error| {
        let _ = fs::remove_file(&beside);
        error.to_string()
    })
}
