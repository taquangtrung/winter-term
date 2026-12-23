//! The viewer's changes to its file: the Annotate menu, the annotations
//! made and not saved yet, drawn over the pages, the other changes, which
//! the file is read again with, and the save that writes them all.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::SystemTime;
use std::{env, fs, thread};

use pdfty::ops::{Point, Transform};

use winter_base::wake::wake_window;
use winter_model::editor::{
    Confirmation, EditorOutcome, PickPlacement, PickRequest, PromptMode, PromptRequest,
};
use winter_model::input::table::{self, Binding, KeyTable, Listed};
use winter_model::input::{ActionMenuKey, Key, action_menu_key};
use winter_model::picture::Tile;
use winter_model::view::{ActionMenuCommand, ActionMenuView};

use super::annotate::{
    self, Annotation, Edit, LINE_WEIGHT, MarkKind, NOTE_ICON, Quad, Recolor, Reword, Signature,
};
use super::annotations::AnnotationAt;
use super::caret::{Pos, Visual};
use super::layout::Column;
use super::notice::{FileFailure, PdfNotice};
use super::worker::{Source, Worker};
use super::{Bounds, Overlay, PdfEditor, stamp};

// ========================================================================
// Constants
// ========================================================================

/// The tag a note's text is asked for under.
pub(super) const ASK_NOTE: &str = "note";

/// The tags an annotation's new text and its new color are asked for under.
pub(super) const ASK_TEXT: &str = "annotation text";
pub(super) const CHOOSE_COLOR: &str = "annotation color";

/// The colors an annotation may be given, by name, in the order the theme's
/// tints are handed over.
pub(super) const TINT_NAMES: [&str; 7] =
    ["Yellow", "Green", "Blue", "Purple", "Pink", "Red", "Orange"];

/// What stands for a line break where a text is typed on one line.
const LINE_BREAK: char = '⏎';

/// The keys of the Annotate menu, `a` from the text.
pub(super) const ANNOTATE_KEYS: KeyTable<MenuAct> = KeyTable {
    block: "pdf.annotate",
    bindings: &[
        Binding {
            action: MenuAct::Mark(MarkKind::Highlight),
            id: "highlight",
            keys: &["a"],
            label: "Highlight",
        },
        Binding {
            action: MenuAct::Mark(MarkKind::Underline),
            id: "underline",
            keys: &["u"],
            label: "Underline",
        },
        Binding {
            action: MenuAct::Mark(MarkKind::StrikeOut),
            id: "strike_out",
            keys: &["s"],
            label: "Strike out",
        },
        Binding {
            action: MenuAct::Mark(MarkKind::Note),
            id: "note",
            keys: &["n"],
            label: "Note: pin one, asking for its text",
        },
        Binding {
            action: MenuAct::Reword,
            id: "edit_text",
            keys: &["e"],
            label: "Edit this annotation's text",
        },
        Binding {
            action: MenuAct::Recolor,
            id: "color",
            keys: &["c"],
            label: "Color this annotation",
        },
        Binding {
            action: MenuAct::Delete,
            id: "delete",
            keys: &["x"],
            label: "Delete this annotation",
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

/// The viewer's changes to the file, from the menu that makes them to the
/// save that writes them.
#[derive(Default)]
pub(super) struct Markup {
    /// The annotation a new text, a new color, or a yes is being asked for.
    changing: Option<AnnotationAt>,
    /// The Annotate menu while it is up.
    menu: Option<Menu>,
    /// What a note whose text is being asked for is to be pinned to.
    note_target: Option<Vec<Marked>>,
    /// The pages the viewer's own changes touch, while the file is read
    /// again to show them; `None` while it is read because it was rebuilt.
    pub(super) rereading: Option<HashSet<usize>>,
    /// Moves whenever the document's annotations may differ from before.
    pub(super) revision: u64,
    /// Written to the file, and drawn until the file is read again.
    saved: Vec<Marked>,
    /// A save on its way.
    saving: Option<Saving>,
    /// The annotation stepped to or clicked, which the keys act on.
    pub(super) selected: Option<AnnotationAt>,
    /// Made and not saved yet, oldest first.
    unsaved: Vec<Change>,
}

/// The Annotate menu while it is up.
struct Menu {
    /// The annotation its last entries act on.
    of: Option<AnnotationAt>,
    /// What it offers here.
    rows: Vec<MenuAct>,
    selected: usize,
}

/// What an entry of the Annotate menu does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MenuAct {
    Delete,
    Mark(MarkKind),
    Recolor,
    Reword,
}

/// A change not saved yet.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Change {
    /// A change to what the file holds, shown by reading the file with it.
    Edit(Edit),
    /// A new annotation, drawn over the pages.
    Mark(Marked),
}

/// One annotation, and where it is drawn on its page.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Marked {
    pub(super) annotation: Annotation,
    /// Whether its contents are somebody's words rather than the text it
    /// covers.
    pub(super) commented: bool,
    /// The lines it covers, on its page as drawn at scale one.
    pub(super) spans: Vec<Bounds>,
    /// The color it was given, by its place among [`TINT_NAMES`]; its kind's
    /// own for none.
    tint: Option<usize>,
}

/// A save on its way, on a thread of its own.
struct Saving {
    /// Set once the thread has said how it went.
    changes: Vec<Change>,
    done: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<(), String>>,
}

// ========================================================================
// Markup
// ========================================================================

impl Markup {
    /// Whether changes are made that are not in the file yet.
    pub(super) fn is_dirty(&self) -> bool {
        !self.unsaved.is_empty() || self.saving.is_some()
    }

    /// Whether the Annotate menu is up, taking the keys.
    pub(super) fn is_menu_up(&self) -> bool {
        self.menu.is_some()
    }

    /// Whether a save is on its way.
    pub(super) fn is_saving(&self) -> bool {
        self.saving.is_some()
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

    /// The new annotations not saved yet, oldest first, each by its place
    /// among the changes.
    pub(super) fn new_marks(&self) -> impl Iterator<Item = (usize, &Marked)> {
        self.unsaved
            .iter()
            .enumerate()
            .filter_map(|(index, change)| Some((index, change.mark()?)))
    }

    /// The new annotation at place `index` among the changes.
    pub(super) fn new_mark(&self, index: usize) -> Option<&Marked> {
        self.unsaved.get(index)?.mark()
    }

    /// Every annotation drawn over the pages, saved or not.
    pub(super) fn drawn(&self) -> impl Iterator<Item = &Marked> {
        let saving = self.saving.iter().flat_map(|saving| &saving.changes);
        self.saved
            .iter()
            .chain(saving.chain(&self.unsaved).filter_map(Change::mark))
    }

    /// The changes the file is to be read with: all not saved yet but the
    /// new annotations, which are drawn over the pages.
    pub(super) fn edits(&self) -> Vec<Edit> {
        let saving = self.saving.iter().flat_map(|saving| &saving.changes);
        saving
            .chain(&self.unsaved)
            .filter_map(|change| match change {
                Change::Edit(edit) => Some(edit.clone()),
                Change::Mark(_) => None,
            })
            .collect()
    }

    /// Drop the edits the file would not take, by their place among
    /// [`Self::edits`].
    pub(super) fn drop_refused(&mut self, refused: &[usize]) {
        // Changes being saved may be in the file already, which refuses them
        // a second time.
        if self.saving.is_some() {
            return;
        }
        let mut place = 0;
        self.unsaved.retain(|change| {
            if change.mark().is_some() {
                return true;
            }
            let kept = !refused.contains(&place);
            place += 1;
            kept
        });
        self.forget_unsaved_places();
    }

    /// The unsaved changes moved: what named one by its place names nothing.
    fn forget_unsaved_places(&mut self) {
        self.revision += 1;
        for at in [&mut self.selected, &mut self.changing] {
            at.take_if(|at| matches!(at, AnnotationAt::Unsaved(_)));
        }
    }
}

// ========================================================================
// Marked
// ========================================================================

impl Marked {
    /// Where a note's icon is on its page, over the start of its text.
    pub(super) fn icon(&self) -> Option<Bounds> {
        let &(left, top, _, _) = self.spans.first()?;
        let icon = NOTE_ICON as f32;
        Some((left, top - icon, icon, icon))
    }
}

// ========================================================================
// Change
// ========================================================================

impl Change {
    fn mark(&self) -> Option<&Marked> {
        match self {
            Self::Edit(_) => None,
            Self::Mark(mark) => Some(mark),
        }
    }

    fn to_edit(&self) -> Edit {
        match self {
            Self::Edit(edit) => edit.clone(),
            Self::Mark(mark) => Edit::Add(mark.annotation.clone()),
        }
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
    /// cursor, and over the annotation there.
    pub(super) fn open_annotate_menu(&mut self) -> EditorOutcome {
        let of = self.annotation_here().map(|found| found.at);
        let has_text = !self.annotation_target(MarkKind::Highlight).is_empty();
        let rows: Vec<MenuAct> = ANNOTATE_KEYS
            .bindings
            .iter()
            .map(|binding| binding.action)
            .filter(|act| match act {
                MenuAct::Mark(_) => has_text,
                MenuAct::Delete | MenuAct::Recolor | MenuAct::Reword => of.is_some(),
            })
            .collect();
        if rows.is_empty() {
            self.notice = Some(PdfNotice::NothingToAnnotate);
            return EditorOutcome::Consumed;
        }
        self.markup.menu = Some(Menu {
            of,
            rows,
            selected: 0,
        });
        EditorOutcome::Consumed
    }

    /// The Annotate menu, while it is up.
    pub(super) fn annotate_menu(&self) -> Option<ActionMenuView> {
        let menu = self.markup.menu.as_ref()?;
        let commands = ANNOTATE_KEYS
            .bindings
            .iter()
            .zip(ANNOTATE_KEYS.listed())
            .filter(|(binding, _)| menu.rows.contains(&binding.action))
            .filter_map(|(_, entry)| {
                Some(ActionMenuCommand::new(
                    entry.keys.first()?.clone(),
                    entry.label,
                ))
            })
            .collect();
        Some(
            ActionMenuView::new(ANNOTATE_KEYS.title, commands, Vec::new())
                .with_selected(menu.selected),
        )
    }

    /// The pointer moved over row `row` of the Annotate menu.
    pub(super) fn select_annotate_row(&mut self, row: usize) {
        if let Some(menu) = self.markup.menu.as_mut() {
            menu.selected = row.min(menu.rows.len() - 1);
        }
    }

    /// A key while the Annotate menu is up: an entry's letter does what it
    /// says, the arrows and `RET` choose one, `Esc` closes the menu, and any
    /// other key is ignored so a slip costs nothing.
    pub(super) fn on_annotate_menu_key(&mut self, key: &Key) -> EditorOutcome {
        let Some(menu) = self.markup.menu.as_mut() else {
            return EditorOutcome::Consumed;
        };
        let chosen = match action_menu_key(key) {
            Some(ActionMenuKey::Close) => {
                self.markup.menu = None;
                return EditorOutcome::Consumed;
            }
            Some(ActionMenuKey::Next) => {
                menu.selected = (menu.selected + 1).min(menu.rows.len() - 1);
                return EditorOutcome::Consumed;
            }
            Some(ActionMenuKey::Previous) => {
                menu.selected = menu.selected.saturating_sub(1);
                return EditorOutcome::Consumed;
            }
            Some(ActionMenuKey::Choose) => menu.rows.get(menu.selected).copied(),
            None => table::find(&ANNOTATE_KEYS, key).filter(|act| menu.rows.contains(act)),
        };
        let Some(act) = chosen else {
            return EditorOutcome::Consumed;
        };
        let of = menu.of.clone();
        self.markup.menu = None;
        match (act, of) {
            (MenuAct::Mark(kind), _) => self.annotate(kind),
            (MenuAct::Delete, Some(at)) => self.ask_delete(at),
            (MenuAct::Recolor, Some(at)) => self.ask_color(at),
            (MenuAct::Reword, Some(at)) => self.ask_text(at),
            (MenuAct::Delete | MenuAct::Recolor | MenuAct::Reword, None) => EditorOutcome::Consumed,
        }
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
        self.markup
            .unsaved
            .extend(marks.into_iter().map(Change::Mark));
        self.markup.revision += 1;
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
            mark.annotation.contents = many_lines(&text);
            mark.commented = true;
        }
        self.markup
            .unsaved
            .extend(marks.into_iter().map(Change::Mark));
        self.markup.revision += 1;
        EditorOutcome::Consumed
    }

    /// `u`: take back the last change not saved yet.
    pub(super) fn take_back_change(&mut self) -> EditorOutcome {
        match self.markup.unsaved.pop() {
            Some(Change::Edit(edit)) => self.reread(edit.pages()),
            Some(Change::Mark(_)) => {}
            None => self.notice = Some(PdfNotice::NothingToTakeBack),
        }
        self.markup.forget_unsaved_places();
        self.pointed = None;
        EditorOutcome::Consumed
    }

    /// Make `edit` to what the file holds: unsaved, and shown by reading the
    /// file again with it.
    pub(super) fn make_edit(&mut self, edit: Edit) -> EditorOutcome {
        // The file being written has other contents from one moment to the
        // next: which changes it holds could not be told.
        if self.markup.saving.is_some() {
            self.notice = Some(PdfNotice::StillSaving);
            return EditorOutcome::Consumed;
        }
        let pages = edit.pages();
        self.markup.unsaved.push(Change::Edit(edit));
        self.reread(pages);
        EditorOutcome::Consumed
    }

    /// Read the file again with the changes made to it, which differs from
    /// what is shown on `pages` alone.
    fn reread(&mut self, pages: impl IntoIterator<Item = usize>) {
        // A rebuilt file being read differs anywhere, and is still to be
        // taken in as one.
        let rebuilt = self.reload.is_some() && self.markup.rereading.is_none();
        let mut known_texts = HashSet::new();
        if !rebuilt {
            let touched = self.markup.rereading.get_or_insert_default();
            touched.extend(pages);
            let read = self.document.iter().flat_map(|doc| doc.read_pages());
            known_texts = read.filter(|page| !touched.contains(page)).collect();
        }
        self.reload = Some(Worker::open(Source {
            known_texts,
            ..self.source()
        }));
    }

    /// The file, how it opens, and the changes made to it.
    pub(super) fn source(&self) -> Source {
        Source {
            edits: self.markup.edits(),
            known_texts: HashSet::new(),
            password: self.password.clone(),
            path: self.path.clone(),
        }
    }

    // --------------------------------------------------------------------
    // Changing annotations
    // --------------------------------------------------------------------

    /// `x`: ask before deleting the annotation the keys act on.
    pub(super) fn delete_annotation(&mut self) -> EditorOutcome {
        match self.annotation_here() {
            Some(found) => self.ask_delete(found.at),
            None => {
                self.notice = Some(PdfNotice::NoAnnotationHere);
                EditorOutcome::Consumed
            }
        }
    }

    fn ask_delete(&mut self, at: AnnotationAt) -> EditorOutcome {
        let Some(found) = self.found(&at) else {
            return EditorOutcome::Consumed;
        };
        let noun = found.noun();
        let said = found.comment.unwrap_or_default();
        let page = found.page + 1;
        self.markup.changing = Some(at);
        EditorOutcome::Confirm(Confirmation::destructive(
            format!("Delete this {noun}?"),
            match said.is_empty() {
                true => format!("The {noun} on page {page}."),
                false => format!("The {noun} on page {page}: {said}"),
            },
            "Delete",
        ))
    }

    /// The answer to whether to delete the annotation asked about.
    pub(super) fn on_delete_answer(&mut self, yes: bool) -> EditorOutcome {
        let Some(at) = self.markup.changing.take().filter(|_| yes) else {
            return EditorOutcome::Consumed;
        };
        self.markup.selected = None;
        self.pointed = None;
        match at {
            AnnotationAt::Saved(id) => self.make_edit(Edit::Delete(id)),
            AnnotationAt::Unsaved(index) => {
                if self.markup.new_mark(index).is_some() {
                    self.markup.unsaved.remove(index);
                    self.markup.forget_unsaved_places();
                }
                EditorOutcome::Consumed
            }
        }
    }

    fn ask_text(&mut self, at: AnnotationAt) -> EditorOutcome {
        let Some(found) = self.found(&at) else {
            return EditorOutcome::Consumed;
        };
        self.markup.changing = Some(at);
        EditorOutcome::Prompt(PromptRequest {
            initial: one_line(&found.comment.unwrap_or_default()),
            label: "Note".to_string(),
            mode: PromptMode::Text,
            tag: ASK_TEXT,
        })
    }

    /// The annotation's new text came back: a note is never left blank, and
    /// a mark given none has only the text it covers.
    pub(super) fn on_annotation_text(&mut self, answer: Option<String>) -> EditorOutcome {
        let at = self.markup.changing.take();
        let (Some(at), Some(text)) = (at, answer) else {
            return EditorOutcome::Consumed;
        };
        let text = many_lines(&text);
        let Some(found) = self.found(&at) else {
            return EditorOutcome::Consumed;
        };
        let blank = text.trim().is_empty();
        if (blank && found.is_note) || text == found.comment.unwrap_or_default() {
            return EditorOutcome::Consumed;
        }
        match at {
            AnnotationAt::Saved(of) => self.make_edit(Edit::Reword(Reword { of, text })),
            AnnotationAt::Unsaved(index) => {
                if let Some(Change::Mark(mark)) = self.markup.unsaved.get_mut(index) {
                    mark.annotation.contents = text;
                    mark.commented = !blank;
                }
                self.markup.revision += 1;
                EditorOutcome::Consumed
            }
        }
    }

    fn ask_color(&mut self, at: AnnotationAt) -> EditorOutcome {
        self.markup.changing = Some(at);
        EditorOutcome::Pick(PickRequest {
            icons: Vec::new(),
            items: TINT_NAMES.map(str::to_string).to_vec(),
            label: "Color".to_string(),
            placeholder: String::new(),
            placement: PickPlacement::Centered,
            tag: CHOOSE_COLOR,
        })
    }

    /// The annotation's new color was chosen, by name.
    pub(super) fn on_annotation_color(&mut self, answer: Option<&str>) -> EditorOutcome {
        let at = self.markup.changing.take();
        let tint = answer.and_then(|name| TINT_NAMES.iter().position(|tint| *tint == name));
        let (Some(at), Some(tint)) = (at, tint) else {
            return EditorOutcome::Consumed;
        };
        let color = self.overlays.tints[tint].line.color();
        match at {
            AnnotationAt::Saved(of) => self.make_edit(Edit::Recolor(Recolor { color, of })),
            AnnotationAt::Unsaved(index) => {
                if let Some(Change::Mark(mark)) = self.markup.unsaved.get_mut(index) {
                    mark.annotation.color = color;
                    mark.tint = Some(tint);
                }
                self.markup.revision += 1;
                EditorOutcome::Consumed
            }
        }
    }

    // --------------------------------------------------------------------
    // What an annotation covers
    // --------------------------------------------------------------------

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
        let color = self.annotation_overlay(kind).color();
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
                    commented: false,
                    spans: vec![rect],
                    tint: None,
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
    fn annotation_overlay(&self, kind: MarkKind) -> &Overlay {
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

    /// `C-S-s`: write the changes not saved yet into the file, on a thread,
    /// appended so the bytes already there stay as they are.
    pub(super) fn save_changes(&mut self) -> EditorOutcome {
        if self.markup.saving.is_some() {
            return EditorOutcome::Consumed;
        }
        if self.markup.unsaved.is_empty() {
            self.notice = Some(PdfNotice::NothingToSave);
            return EditorOutcome::Consumed;
        }
        let changes = std::mem::take(&mut self.markup.unsaved);
        self.markup.forget_unsaved_places();
        self.pointed = None;
        let source = Source {
            edits: changes.iter().map(Change::to_edit).collect(),
            ..self.source()
        };
        let (answer, result) = mpsc::channel();
        let done = Arc::new(AtomicBool::new(false));
        let told = Arc::clone(&done);
        let spawned = thread::Builder::new()
            .name("winter-pdf-save".to_string())
            .spawn(move || {
                let _ = answer.send(write_edits(&source));
                told.store(true, Ordering::Release);
                wake_window();
            });
        if let Err(error) = spawned {
            self.save_failed(changes, error.to_string());
            return EditorOutcome::Consumed;
        }
        self.markup.saving = Some(Saving {
            changes,
            done,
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
                self.notice = Some(PdfNotice::Saved(saving.changes.len()));
                let edits = saving.changes.iter().map(Change::to_edit);
                let pages: Vec<usize> = edits.flat_map(|edit| edit.pages()).collect();
                let marks = saving
                    .changes
                    .into_iter()
                    .filter_map(|change| match change {
                        Change::Edit(_) => None,
                        Change::Mark(mark) => Some(mark),
                    });
                self.markup.saved.extend(marks);
                // Read again, so the page draws what the file now holds; the
                // stamp keeps the watch from reading it a second time.
                self.disk = stamp(&self.path);
                self.changed = None;
                self.reread(pages);
            }
            Ok(Err(why)) => self.save_failed(saving.changes, why),
            Err(_) => self.save_failed(saving.changes, "the save stopped".to_string()),
        }
    }

    fn save_failed(&mut self, mut changes: Vec<Change>, why: String) {
        changes.append(&mut self.markup.unsaved);
        self.markup.unsaved = changes;
        self.markup.forget_unsaved_places();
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
            let overlay = match (mark.tint.map(|tint| &self.overlays.tints[tint]), kind) {
                (Some(tint), MarkKind::Highlight) => &tint.wash,
                (Some(tint), _) => &tint.line,
                (None, _) => self.annotation_overlay(kind),
            };
            if kind == MarkKind::Note {
                if let Some(rect) = mark.icon() {
                    tiles.push(overlay.tile(self.on_screen(column, page, rect)));
                }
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

/// Append the changes `source` holds to its file: written beside it and
/// moved over it, so a save cut short leaves the file as it was.
fn write_edits(source: &Source) -> Result<(), String> {
    let path = &source.path;
    let original = fs::read(path).map_err(|error| error.to_string())?;
    let author = AUTHOR_VARIABLES
        .iter()
        .find_map(|name| env::var(name).ok().filter(|value| !value.is_empty()));
    let signature = Signature {
        author: author.as_deref(),
        now: SystemTime::now(),
    };
    let password = source.password.as_deref();
    let saved = annotate::append(original, password, &source.edits, signature)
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

/// `text` as it is typed on one line, each line break shown.
pub(super) fn one_line(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace(['\n', '\r'], &LINE_BREAK.to_string())
}

/// What was typed on one line, its line breaks put back.
pub(super) fn many_lines(typed: &str) -> String {
    typed.replace(LINE_BREAK, "\n")
}
