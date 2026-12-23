//! The annotations a page carries, read from the file: each with where it
//! is shown, and what somebody wrote on it.

use pdfty::{Dictionary, Rect, Store, model};

use super::Bounds;
use super::annotate::{AnnotationId, MarkKind};
use super::file::{PdfFile, PlacedPage};
use super::references;
use super::text::PageText;

// ========================================================================
// Constants
// ========================================================================

/// The most annotations read from one page: a malformed page listing them
/// without end stops here.
const MAX_ANNOTATIONS: usize = 2_000;

/// The kinds the viewer shows some other way: links are followed, fields
/// filled, and a pop-up is only the window of another annotation.
const OTHER_KINDS: [&str; 3] = ["Link", "Popup", "Widget"];

/// Annotation flag: not shown at all.
const FLAG_HIDDEN: i64 = 2;

/// The numbers of one quadrilateral of `/QuadPoints`: four corners.
const QUAD_NUMBERS: usize = 8;

// ========================================================================
// Data Structures
// ========================================================================

/// An annotation in the file.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedAnnotation {
    /// Who made it.
    pub author: Option<String>,
    /// What somebody wrote on it; `None` where it says no more than the
    /// text it covers.
    pub comment: Option<String>,
    /// The text it covers.
    pub covered: String,
    pub id: AnnotationId,
    /// The areas it covers, on its page as shown at scale one: a box a line
    /// for a text markup.
    pub spans: Vec<Bounds>,
}

// ========================================================================
// SavedAnnotation
// ========================================================================

impl SavedAnnotation {
    /// Whether it is a note's icon rather than a mark on text.
    pub fn is_note(&self) -> bool {
        self.id.subtype == subtype(MarkKind::Note)
    }

    /// Read what it covers from its page's `text`, and drop a comment that
    /// says only that, as Winter and other readers keep one.
    pub fn read_covered(&mut self, text: &PageText) {
        let lines: Vec<String> = self
            .spans
            .iter()
            .map(|span| references::text_in(text, *span))
            .collect();
        self.covered = lines.join(" ");
        let letters = |said: &str| -> String { said.split_whitespace().collect() };
        let covered = letters(&self.covered);
        self.comment.take_if(|said| letters(said) == covered);
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What the file calls an annotation of `kind`.
pub fn subtype(kind: MarkKind) -> &'static str {
    match kind {
        MarkKind::Highlight => "Highlight",
        MarkKind::Note => "Text",
        MarkKind::StrikeOut => "StrikeOut",
        MarkKind::Underline => "Underline",
    }
}

/// The annotations on page `page` of `pdf`, in the order the page lists
/// them, the last drawn on top; what they cover is not read yet. One held
/// in no object of its own is left out: nothing could name it to change it.
pub fn page_annotations(pdf: &PdfFile, page: usize) -> Vec<SavedAnnotation> {
    let Some(placed) = pdf.pages().get(page) else {
        return Vec::new();
    };
    let store = pdf.store();
    model::annotations(store, &placed.page)
        .unwrap_or_default()
        .into_iter()
        .filter(|listed| !OTHER_KINDS.contains(&listed.subtype.as_str()))
        .take(MAX_ANNOTATIONS)
        .filter_map(|listed| {
            let id = listed.id?;
            let object = store.get(id).ok()?;
            let dictionary = object.as_dict().ok()?;
            if integer(dictionary, b"F") & FLAG_HIDDEN != 0 {
                return None;
            }
            let mut spans = quads(store, placed, dictionary);
            if spans.is_empty() {
                spans.push(placed.shown_box(listed.rect?));
            }
            Some(SavedAnnotation {
                author: listed.author.filter(|author| !author.is_empty()),
                comment: listed.contents.filter(|said| !said.trim().is_empty()),
                covered: String::new(),
                id: AnnotationId {
                    id,
                    page,
                    subtype: listed.subtype,
                },
                spans,
            })
        })
        .collect()
}

/// The number `dictionary` holds under `key`, or zero.
fn integer(dictionary: &Dictionary, key: &[u8]) -> i64 {
    dictionary
        .get(key)
        .and_then(|value| value.as_integer().ok())
        .unwrap_or(0)
}

/// The box around each quadrilateral of `dictionary`'s `/QuadPoints`, on
/// the page as shown.
fn quads(store: &Store, placed: &PlacedPage, dictionary: &Dictionary) -> Vec<Bounds> {
    let Ok(Some(points)) = store.get_key(dictionary, b"QuadPoints") else {
        return Vec::new();
    };
    let numbers: Vec<f64> = points
        .as_array()
        .unwrap_or_default()
        .iter()
        .filter_map(|point| point.as_number().ok())
        .collect();
    numbers
        .as_chunks::<QUAD_NUMBERS>()
        .0
        .iter()
        .map(|quad| {
            let around = |axis: usize| {
                let values = quad.iter().skip(axis).step_by(2).copied();
                (
                    values.clone().fold(f64::INFINITY, f64::min),
                    values.fold(f64::NEG_INFINITY, f64::max),
                )
            };
            let ((x0, x1), (y0, y1)) = (around(0), around(1));
            placed.shown_box(Rect { x0, x1, y0, y1 })
        })
        .collect()
}
