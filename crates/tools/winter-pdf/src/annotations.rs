//! Finding annotations, saved or not: the one the keys act on, the one
//! under the pointer, and the next one along; and showing what is written
//! on them.

use winter_model::editor::{EditorOutcome, InfoCard, JumpTarget};
use winter_model::paint::Point;
use winter_model::picture::Tile;

use super::annotate::{AnnotationId, MarkKind};
use super::forms::FieldPlace;
use super::layout::Column;
use super::markup::Marked;
use super::notice::PdfNotice;
use super::saved::{self, SavedAnnotation};
use super::text::union;
use super::{Bounds, PdfEditor, Pending, READING_LINE, frame};

// ========================================================================
// Constants
// ========================================================================

/// How far from a note's icon, in points, the cursor may be and still be
/// on it: the icon is pinned over the start of its text, not on it.
const NOTE_REACH: f32 = 4.0;

/// How far outside the annotation selected its frame is drawn, and how
/// thick, in pane pixels.
const SELECTED_GAP: f32 = 2.0;
const SELECTED_LINE: f32 = 2.0;

/// How thick the frame round the field under the pointer is, in pane pixels.
const FIELD_LINE: f32 = 1.0;

// ========================================================================
// Data Structures
// ========================================================================

/// Which annotation: one the file holds, or one made and not saved yet, by
/// its place among the changes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum AnnotationAt {
    Saved(AnnotationId),
    Unsaved(usize),
}

/// What the pointer rests on, beside a link.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Pointed {
    Annotation(AnnotationAt),
    Field(FieldPlace),
}

/// An annotation, saved or not, as the viewer acts on it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FoundAnnotation {
    pub(super) at: AnnotationAt,
    author: Option<String>,
    pub(super) comment: Option<String>,
    /// The text it covers.
    covered: String,
    pub(super) is_note: bool,
    pub(super) page: usize,
    spans: Vec<Bounds>,
    /// Its kind, as the file names it.
    subtype: String,
}

// ========================================================================
// FoundAnnotation
// ========================================================================

impl FoundAnnotation {
    fn saved(saved: &SavedAnnotation) -> Self {
        Self {
            at: AnnotationAt::Saved(saved.id.clone()),
            author: saved.author.clone(),
            comment: saved.comment.clone(),
            covered: saved.covered.clone(),
            is_note: saved.is_note(),
            page: saved.id.page,
            spans: saved.spans.clone(),
            subtype: saved.id.subtype.clone(),
        }
    }

    fn unsaved(index: usize, mark: &Marked) -> Self {
        let annotation = &mark.annotation;
        let is_note = annotation.kind == MarkKind::Note;
        Self {
            at: AnnotationAt::Unsaved(index),
            author: None,
            comment: mark.commented.then(|| annotation.contents.clone()),
            covered: match mark.commented {
                true => String::new(),
                false => annotation.contents.clone(),
            },
            is_note,
            page: annotation.page,
            spans: match is_note {
                true => mark.icon().into_iter().collect(),
                false => mark.spans.clone(),
            },
            subtype: saved::subtype(annotation.kind).to_string(),
        }
    }

    /// What people call its kind.
    pub(super) fn noun(&self) -> &'static str {
        match self.subtype.as_str() {
            "Highlight" => "highlight",
            "StrikeOut" => "strike-out",
            "Text" => "note",
            "Underline" => "underline",
            _ => "annotation",
        }
    }

    /// Its row in a list: its page, what is written on it or the text it
    /// covers, and its kind.
    fn row(&self, target: usize) -> JumpTarget {
        let said = self.comment.as_ref().unwrap_or(&self.covered);
        let words: Vec<&str> = said.split_whitespace().collect();
        let page = self.page + 1;
        match words.is_empty() {
            true => JumpTarget::new(target, format!("{page}  {}", self.noun())),
            false => JumpTarget::new(target, format!("{page}  {}", words.join(" ")))
                .with_detail(self.noun().to_string()),
        }
    }

    /// The box around all it covers.
    pub(super) fn bounds(&self) -> Option<Bounds> {
        self.spans.iter().copied().reduce(union)
    }

    /// Whether it is under `rect`: a note's icon from a little way off.
    fn meets(&self, rect: Bounds) -> bool {
        let reach = if self.is_note { NOTE_REACH } else { 0.0 };
        self.spans.iter().any(|span| {
            span.0 - reach <= rect.0 + rect.2
                && rect.0 <= span.0 + span.2 + reach
                && span.1 - reach <= rect.1 + rect.3
                && rect.1 <= span.1 + span.3 + reach
        })
    }

    /// How much of the page it covers: of two in one spot, the smaller is
    /// the harder to reach otherwise.
    fn area(&self) -> f32 {
        self.spans.iter().map(|span| span.2 * span.3).sum()
    }
}

// ========================================================================
// PdfEditor
// ========================================================================

impl PdfEditor {
    // --------------------------------------------------------------------
    // Finding
    // --------------------------------------------------------------------

    /// The annotations on page `page`, down it.
    fn annotations_on(&mut self, page: usize) -> Vec<FoundAnnotation> {
        let saved = self
            .document
            .as_mut()
            .map(|doc| doc.annotations(page))
            .unwrap_or_default();
        let mut found: Vec<FoundAnnotation> = saved.iter().map(FoundAnnotation::saved).collect();
        let marks = self.markup.new_marks();
        found.extend(
            marks
                .filter(|(_, mark)| mark.annotation.page == page)
                .map(|(index, mark)| FoundAnnotation::unsaved(index, mark)),
        );
        let place = |found: &FoundAnnotation| {
            found
                .bounds()
                .map_or((0.0, 0.0), |bounds| (bounds.1, bounds.0))
        };
        found.sort_by(|a, b| {
            let (a, b) = (place(a), place(b));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        found
    }

    /// The annotation `at` names, as last read.
    pub(super) fn found(&self, at: &AnnotationAt) -> Option<FoundAnnotation> {
        match at {
            AnnotationAt::Saved(id) => self
                .document
                .as_ref()?
                .read_annotations(id.page)
                .iter()
                .find(|saved| saved.id == *id)
                .map(FoundAnnotation::saved),
            AnnotationAt::Unsaved(index) => self
                .markup
                .new_mark(*index)
                .map(|mark| FoundAnnotation::unsaved(*index, mark)),
        }
    }

    /// The smallest annotation on page `page` under `rect`.
    fn annotation_under(&mut self, page: usize, rect: Bounds) -> Option<FoundAnnotation> {
        self.annotations_on(page)
            .into_iter()
            .filter(|found| found.meets(rect))
            .min_by(|a, b| a.area().total_cmp(&b.area()))
    }

    /// The annotation the keys act on: the one selected, while it is in
    /// view, or the one under the cursor.
    pub(super) fn annotation_here(&mut self) -> Option<FoundAnnotation> {
        let selected = self
            .markup
            .selected
            .as_ref()
            .and_then(|at| self.found(at))
            .filter(|found| self.pane_rect(found).is_some());
        if selected.is_some() {
            return selected;
        }
        let pos = self.caret.shown()?;
        let doc = self.document.as_ref()?;
        let rect = super::marks::line_bounds(doc, pos.page, pos.line, pos.char, pos.char)?;
        self.annotation_under(pos.page, rect)
    }

    /// Where `found` is in the pane; `None` out of view.
    fn pane_rect(&self, found: &FoundAnnotation) -> Option<Bounds> {
        self.in_pane(found.page, found.bounds()?)
    }

    /// Where `bounds` of page `page` are in the pane; `None` out of view.
    pub(super) fn in_pane(&self, page: usize, bounds: Bounds) -> Option<Bounds> {
        let column = self.column()?;
        column.pages.get(page)?;
        let rect = self.on_screen(&column, page, bounds);
        let shown = rect.0 < self.pane.0
            && rect.1 < self.pane.1
            && rect.0 + rect.2 > 0.0
            && rect.1 + rect.3 > 0.0;
        shown.then_some(rect)
    }

    // --------------------------------------------------------------------
    // Listing
    // --------------------------------------------------------------------

    /// Every annotation in the document, a row each, named by its place;
    /// `None` until the document is open.
    pub(super) fn annotation_rows(&mut self) -> Option<Vec<JumpTarget>> {
        self.document.as_ref()?;
        let pages = 0..self.page_count();
        let listed: Vec<FoundAnnotation> =
            pages.flat_map(|page| self.annotations_on(page)).collect();
        let rows = listed.iter().enumerate();
        Some(rows.map(|(place, found)| found.row(place)).collect())
    }

    /// Select the annotation at `place` among all the document's.
    pub(super) fn select_annotation(&mut self, place: usize) {
        let found = (0..self.page_count())
            .flat_map(|page| self.annotations_on(page))
            .nth(place);
        if let Some(found) = found {
            self.remember_place();
            self.reveal_annotation(&found);
        }
    }

    // --------------------------------------------------------------------
    // Stepping
    // --------------------------------------------------------------------

    /// Select the next annotation (`forward`), or the previous, from the one
    /// selected, the cursor, or the top of the pane, round past the document's
    /// end.
    pub(super) fn step_annotation(&mut self, forward: bool) -> EditorOutcome {
        self.pending = Pending::default();
        let count = self.page_count();
        if count == 0 {
            return EditorOutcome::Consumed;
        }
        let selected = self.markup.selected.as_ref().and_then(|at| self.found(at));
        let (from, down) = match (&selected, self.caret_spot(), self.top_spot()) {
            (Some(found), _, _) => (found.page, 0.0),
            (None, Some(spot), _) => spot,
            (None, None, Some(spot)) => spot,
            (None, None, None) => (0, 0.0),
        };
        for step in 0..=count {
            let page = match forward {
                true => (from + step) % count,
                false => (from + count - step % count) % count,
            };
            let mut listed = self.annotations_on(page);
            if step == 0 {
                let at = selected
                    .as_ref()
                    .and_then(|on| listed.iter().position(|found| found.at == on.at));
                // One on the cursor's own line is ahead of it.
                let is_past = |found: &FoundAnnotation| {
                    let bounds = found.bounds();
                    bounds.is_some_and(|(_, top, _, height)| top + height <= down)
                };
                let place = at.unwrap_or_else(|| {
                    let ahead = listed.iter().position(|found| !is_past(found));
                    ahead.unwrap_or(listed.len())
                });
                match forward {
                    true => drop(listed.drain(..(place + usize::from(at.is_some())))),
                    false => listed.truncate(place),
                }
            }
            let next = match forward {
                true => listed.into_iter().next(),
                false => listed.pop(),
            };
            if let Some(found) = next {
                self.remember_place();
                self.reveal_annotation(&found);
                return EditorOutcome::Consumed;
            }
        }
        self.notice = Some(PdfNotice::NoAnnotations);
        EditorOutcome::Consumed
    }

    /// The page the cursor is on, and how far down it.
    fn caret_spot(&self) -> Option<(usize, f32)> {
        let pos = self.caret.shown()?;
        let doc = self.document.as_ref()?;
        let rect = super::marks::line_bounds(doc, pos.page, pos.line, pos.char, pos.char)?;
        Some((pos.page, rect.1))
    }

    /// The page at the top of the pane, and how far down it.
    fn top_spot(&self) -> Option<(usize, f32)> {
        let column = self.column()?;
        let page = column.page_at(self.scroll.1);
        let down = self.scroll.1 - column.pages.get(page)?.origin().1;
        Some((page, down / self.scale()))
    }

    /// Select `found`, scrolled to the reading line when it is out of view.
    fn reveal_annotation(&mut self, found: &FoundAnnotation) {
        self.markup.selected = Some(found.at.clone());
        if self.pane_rect(found).is_none()
            && let Some((left, top, _, _)) = found.bounds()
        {
            self.scroll_to_spot(found.page, left, top);
        }
    }

    // --------------------------------------------------------------------
    // The pointer
    // --------------------------------------------------------------------

    /// What is under the pane point `(x, y)`, from the pages' top, beside a
    /// link: a form field, or an annotation.
    pub(super) fn pointed_at(&mut self, x: f32, y: f32) -> Option<Pointed> {
        let column = self.column()?;
        let scale = self.scale();
        let page = column.page_at(self.scroll.1 + y);
        let origin = column.pages.get(page)?.origin();
        let at = (
            (x + self.scroll.0 - origin.0) / scale,
            (y + self.scroll.1 - origin.1) / scale,
        );
        if let Some(place) = self.field_at(page, at) {
            return Some(Pointed::Field(place));
        }
        let rect = (at.0, at.1, 0.0, 0.0);
        let found = self
            .annotations_on(page)
            .into_iter()
            .filter(|found| {
                found.spans.iter().any(|&(left, top, width, height)| {
                    (left..=left + width).contains(&rect.0)
                        && (top..=top + height).contains(&rect.1)
                })
            })
            .min_by(|a, b| a.area().total_cmp(&b.area()))?;
        Some(Pointed::Annotation(found.at))
    }

    /// The field shown at the point `at` of page `page`.
    fn field_at(&mut self, page: usize, at: (f32, f32)) -> Option<FieldPlace> {
        let fields = self.document.as_mut()?.fields();
        fields.iter().enumerate().find_map(|(field, shown)| {
            let widget = shown.widgets().iter().position(|widget| {
                let (left, top, width, height) = widget.bounds;
                widget.page == page
                    && (left..=left + width).contains(&at.0)
                    && (top..=top + height).contains(&at.1)
            })?;
            Some(FieldPlace { field, widget })
        })
    }

    /// The pointer rests on `pointed` now. Whether that is new.
    pub(super) fn point_at(&mut self, pointed: Option<Pointed>) -> bool {
        let moved = pointed != self.pointed;
        self.pointed = pointed;
        moved
    }

    /// A click at `at`: on a field it is filled, on a note it is selected.
    /// `None` for a click on neither.
    pub(super) fn click_pointed(&mut self, at: Point) -> Option<EditorOutcome> {
        let (x, y) = self.page_point(at);
        match self.pointed_at(x, y)? {
            Pointed::Annotation(annotation) => {
                self.found(&annotation).filter(|found| found.is_note)?;
                self.markup.selected = Some(annotation);
                Some(EditorOutcome::Consumed)
            }
            Pointed::Field(place) => Some(self.act_on_field(place)),
        }
    }

    // --------------------------------------------------------------------
    // Drawing
    // --------------------------------------------------------------------

    /// What is written on the annotation under the pointer, or on the one
    /// selected; or what the field under the pointer is for.
    pub(super) fn annotation_card(&self) -> Option<InfoCard> {
        let (rect, text, footer) = match &self.pointed {
            Some(Pointed::Field(place)) => {
                let field = self.document.as_ref()?.read_fields().get(place.field)?;
                let widget = field.widgets().get(place.widget)?;
                let rect = self.in_pane(widget.page, widget.bounds)?;
                (rect, field.label().to_string(), None)
            }
            Some(Pointed::Annotation(at)) => self.written_on(at).or_else(|| self.written_here())?,
            None => self.written_here()?,
        };
        let cell = |at: f32, side: f32, count: usize| {
            ((at.max(0.0) / side.max(1.0)) as usize).min(count.saturating_sub(1))
        };
        Some(InfoCard {
            cell: Some((
                cell(rect.1, self.cell.1, self.grid.0),
                cell(rect.0 + self.thumbs_width(), self.cell.0, self.grid.1),
            )),
            footer,
            styles: Vec::new(),
            text,
        })
    }

    fn written_here(&self) -> Option<(Bounds, String, Option<String>)> {
        self.written_on(self.markup.selected.as_ref()?)
    }

    /// Where the annotation `at` is in the pane, what is written on it, and
    /// by whom.
    fn written_on(&self, at: &AnnotationAt) -> Option<(Bounds, String, Option<String>)> {
        let found = self.found(at)?;
        Some((self.pane_rect(&found)?, found.comment?, found.author))
    }

    /// The frames round the annotation selected and the field under the
    /// pointer.
    pub(super) fn pointed_tiles(&self, column: &Column) -> Vec<Tile> {
        let mut tiles = Vec::new();
        if let Some(found) = self.markup.selected.as_ref().and_then(|at| self.found(at))
            && let Some((x, y, width, height)) = self.pane_rect(&found)
        {
            let gap = SELECTED_GAP + SELECTED_LINE;
            let around = (
                (x - gap).round(),
                (y - gap).round(),
                (width + 2.0 * gap).round(),
                (height + 2.0 * gap).round(),
            );
            tiles.extend(frame(&self.overlays.caret, around, SELECTED_LINE));
        }
        if let Some(Pointed::Field(place)) = &self.pointed
            && let Some(doc) = &self.document
            && let Some(field) = doc.read_fields().get(place.field)
            && let Some(widget) = field.widgets().get(place.widget)
            && column.pages.len() > widget.page
        {
            let (x, y, width, height) = self.on_screen(column, widget.page, widget.bounds);
            let around = (x.round(), y.round(), width.round(), height.round());
            tiles.extend(frame(&self.overlays.link, around, FIELD_LINE));
        }
        tiles
    }

    /// Scroll so the spot `(left, top)` of page `page` is at the reading
    /// line, sideways too where it is out of view.
    pub(super) fn scroll_to_spot(&mut self, page: usize, left: f32, top: f32) {
        let Some(column) = self.column() else {
            return;
        };
        let Some(rect) = column.pages.get(page) else {
            return;
        };
        let scale = self.scale();
        let (origin_x, origin_y) = rect.origin();
        let left = origin_x + left * scale;
        let x = match left < self.scroll.0 || left > self.scroll.0 + self.pane.0 {
            true => left - super::layout::GAP,
            false => self.scroll.0,
        };
        let y = origin_y + top * scale - self.pane.1 * READING_LINE;
        self.scroll_to((x, y));
    }
}
