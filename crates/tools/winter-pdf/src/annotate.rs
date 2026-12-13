//! Annotations written into a PDF: highlights, underlines, strike-outs and
//! notes, appended to the file as an incremental update, each with an
//! appearance stream so every reader, hayro included, draws it the same.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, dictionary};

// ========================================================================
// Constants
// ========================================================================

/// Annotation flag: printed with the page.
const FLAG_PRINT: i64 = 4;

/// A note's icon, a square this many points on a side.
pub(super) const NOTE_ICON: f64 = 14.0;

/// How thick an underline or a strike-out is, against its line's height.
pub(super) const LINE_WEIGHT: f64 = 1.0 / 14.0;

/// The thinnest an underline or a strike-out is drawn, in points.
const MIN_LINE_WIDTH: f64 = 0.5;

/// The appearance's graphics state, by the name its content uses.
const GRAPHICS_STATE: &str = "G0";

const SECONDS_PER_DAY: u64 = 86_400;

// ========================================================================
// Data Structures
// ========================================================================

/// What an annotation does to the text it covers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkKind {
    Highlight,
    /// A note pinned at the start of the text, its words in `contents`.
    Note,
    StrikeOut,
    Underline,
}

/// One annotation to write: what it is, where, in which color.
#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    /// Red, green and blue, from 0 to 1.
    pub color: [f32; 3],
    /// A note's text, or the text a mark covers.
    pub contents: String,
    pub kind: MarkKind,
    /// The page, counted from zero.
    pub page: usize,
    /// One quadrilateral per line of text covered, in user space.
    pub quads: Vec<Quad>,
}

/// A line of text's box in user space, by its corners as the text reads:
/// turned with a rotated page, so its bottom is under the text whichever
/// way the page is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub bottom_left: (f64, f64),
    pub bottom_right: (f64, f64),
    pub top_left: (f64, f64),
    pub top_right: (f64, f64),
}

/// Why annotations could not be written.
#[derive(Debug)]
pub enum SaveError {
    /// The file is encrypted, which an incremental update cannot add to.
    Encrypted,
    /// The file has no page this number (counted from zero).
    NoPage(usize),
    /// The file did not read as a PDF, or the update did not write.
    Pdf(lopdf::Error),
}

// ========================================================================
// SaveError
// ========================================================================

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Encrypted => f.write_str("the file is encrypted"),
            Self::NoPage(page) => write!(f, "the file has no page {}", page + 1),
            Self::Pdf(error) => write!(f, "{error}"),
        }
    }
}

impl From<lopdf::Error> for SaveError {
    fn from(error: lopdf::Error) -> Self {
        Self::Pdf(error)
    }
}

// ========================================================================
// Quad
// ========================================================================

impl Quad {
    /// Its corners as `/QuadPoints` lists them, the order Acrobat writes.
    fn points(&self) -> [f64; 8] {
        let corners = [
            self.top_left,
            self.top_right,
            self.bottom_left,
            self.bottom_right,
        ];
        let mut points = [0.0; 8];
        for (index, (x, y)) in corners.into_iter().enumerate() {
            points[index * 2] = x;
            points[index * 2 + 1] = y;
        }
        points
    }

    /// How tall its line is: from its top-left corner to its bottom-left.
    fn height(&self) -> f64 {
        let (dx, dy) = (
            self.top_left.0 - self.bottom_left.0,
            self.top_left.1 - self.bottom_left.1,
        );
        dx.hypot(dy)
    }

    /// The point `share` of the way up from its bottom edge, at its left
    /// end and at its right.
    fn level(&self, share: f64) -> ((f64, f64), (f64, f64)) {
        let along = |from: (f64, f64), to: (f64, f64)| {
            (
                from.0 + (to.0 - from.0) * share,
                from.1 + (to.1 - from.1) * share,
            )
        };
        (
            along(self.bottom_left, self.top_left),
            along(self.bottom_right, self.top_right),
        )
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// `original`, a PDF, with `annotations` appended as one incremental
/// update: the original bytes come first, unchanged.
pub fn append(
    original: Vec<u8>,
    annotations: &[Annotation],
    author: Option<&str>,
    now: SystemTime,
) -> Result<Vec<u8>, SaveError> {
    let previous = Document::load_mem(&original)?;
    if previous.is_encrypted() || previous.encryption_state.is_some() {
        return Err(SaveError::Encrypted);
    }
    let pages = previous.get_pages();
    let mut update = IncrementalDocument::create_from(original, previous);
    let date = pdf_date(now);
    for (index, annotation) in annotations.iter().enumerate() {
        let number = u32::try_from(annotation.page + 1).unwrap_or(u32::MAX);
        let page = *pages
            .get(&number)
            .ok_or(SaveError::NoPage(annotation.page))?;
        let Some(dictionary) = annotation_dictionary(annotation, page, author, &date) else {
            continue;
        };
        let mut dictionary = dictionary;
        dictionary.set("NM", text(&format!("winter-{date}-{index}")));
        let appearance = update
            .new_document
            .add_object(appearance(annotation, &bounds(annotation)));
        dictionary.set("AP", dictionary! { "N" => Object::Reference(appearance) });
        let id = update.new_document.add_object(dictionary);
        attach(&mut update, page, id)?;
    }
    let mut out = Vec::new();
    update.save_to(&mut out).map_err(lopdf::Error::from)?;
    Ok(out)
}

/// The annotation's dictionary, all but its appearance and name; `None`
/// for a mark over no text.
fn annotation_dictionary(
    annotation: &Annotation,
    page: ObjectId,
    author: Option<&str>,
    date: &str,
) -> Option<Dictionary> {
    if annotation.quads.is_empty() {
        return None;
    }
    let subtype = match annotation.kind {
        MarkKind::Highlight => "Highlight",
        MarkKind::Note => "Text",
        MarkKind::StrikeOut => "StrikeOut",
        MarkKind::Underline => "Underline",
    };
    let mut dictionary = dictionary! {
        "Type" => "Annot",
        "Subtype" => subtype,
        "Rect" => reals(&bounds(annotation)),
        "C" => reals(&annotation.color.map(f64::from)),
        "F" => FLAG_PRINT,
        "P" => Object::Reference(page),
        "M" => text(date),
        "CreationDate" => text(date),
        "Contents" => text(&annotation.contents),
    };
    if let Some(author) = author {
        dictionary.set("T", text(author));
    }
    match annotation.kind {
        MarkKind::Note => {
            dictionary.set("Name", "Comment");
            dictionary.set("Open", false);
        }
        MarkKind::Highlight | MarkKind::StrikeOut | MarkKind::Underline => {
            let points: Vec<f64> = annotation.quads.iter().flat_map(Quad::points).collect();
            dictionary.set("QuadPoints", reals(&points));
        }
    }
    Some(dictionary)
}

/// The box the annotation is drawn in, `[x0, y0, x1, y1]`: around its
/// quads, or a note's icon pinned over the start of its text.
fn bounds(annotation: &Annotation) -> [f64; 4] {
    if annotation.kind == MarkKind::Note {
        let (x, y) = annotation
            .quads
            .first()
            .map_or((0.0, 0.0), |quad| quad.top_left);
        return [x, y, x + NOTE_ICON, y + NOTE_ICON];
    }
    let corners = annotation.quads.iter().flat_map(|quad| {
        [
            quad.top_left,
            quad.top_right,
            quad.bottom_left,
            quad.bottom_right,
        ]
    });
    corners.fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[x0, y0, x1, y1], (x, y)| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
    )
}

/// The appearance stream drawing `annotation` in `rect`, in user space.
fn appearance(annotation: &Annotation, rect: &[f64; 4]) -> Stream {
    let [red, green, blue] = annotation.color;
    let mut content = String::new();
    let mut state = Dictionary::new();
    match annotation.kind {
        MarkKind::Highlight => {
            // Multiplied over the page, so the text under it stays dark.
            state.set("BM", "Multiply");
            content.push_str(&format!("/{GRAPHICS_STATE} gs {red} {green} {blue} rg\n"));
            for quad in &annotation.quads {
                let [tlx, tly, trx, try_, blx, bly, brx, bry] = quad.points();
                content.push_str(&format!(
                    "{tlx} {tly} m {trx} {try_} l {brx} {bry} l {blx} {bly} l h f\n"
                ));
            }
        }
        MarkKind::StrikeOut | MarkKind::Underline => {
            let share = match annotation.kind {
                MarkKind::StrikeOut => 0.5,
                _ => LINE_WEIGHT,
            };
            content.push_str(&format!("{red} {green} {blue} RG\n"));
            for quad in &annotation.quads {
                let width = (quad.height() * LINE_WEIGHT).max(MIN_LINE_WIDTH);
                let ((x0, y0), (x1, y1)) = quad.level(share);
                content.push_str(&format!("{width} w {x0} {y0} m {x1} {y1} l S\n"));
            }
        }
        MarkKind::Note => {
            // A sheet in the color with ruled lines across it.
            let [x0, y0, x1, y1] = *rect;
            let side = x1 - x0;
            content.push_str(&format!(
                "{red} {green} {blue} rg 0 0 0 RG 0.6 w {} {} {} {} re B\n",
                x0 + 0.5,
                y0 + 0.5,
                side - 1.0,
                y1 - y0 - 1.0
            ));
            for step in 1..=3 {
                let y = y1 - side * f64::from(step) / 4.0;
                content.push_str(&format!("{} {y} m {} {y} l S\n", x0 + 3.0, x1 - 3.0));
            }
        }
    }
    let mut resources = Dictionary::new();
    if !state.is_empty() {
        state.set("Type", "ExtGState");
        resources.set("ExtGState", dictionary! { GRAPHICS_STATE => state });
    }
    Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => reals(rect),
            "Resources" => resources,
        },
        content.into_bytes(),
    )
}

/// Add annotation `id` to page `page`'s `/Annots`, the page copied into
/// the update to change it.
fn attach(update: &mut IncrementalDocument, page: ObjectId, id: ObjectId) -> Result<(), SaveError> {
    if !update.new_document.objects.contains_key(&page) {
        update.opt_clone_object_to_new_document(page)?;
    }
    let existing = update
        .new_document
        .get_dictionary(page)?
        .get(b"Annots")
        .ok()
        .cloned();
    let mut list = match existing {
        Some(Object::Array(list)) => list,
        Some(Object::Reference(list)) => update
            .get_prev_documents()
            .get_object(list)
            .and_then(Object::as_array)
            .cloned()
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    list.push(Object::Reference(id));
    update
        .new_document
        .get_dictionary_mut(page)?
        .set("Annots", Object::Array(list));
    Ok(())
}

fn reals(values: &[f64]) -> Object {
    Object::Array(
        values
            .iter()
            .map(|value| Object::Real(*value as f32))
            .collect(),
    )
}

/// A text string: ASCII as it is, anything else as UTF-16 with a byte
/// order mark, which keeps any script readable.
fn text(value: &str) -> Object {
    if value.is_ascii() {
        return Object::string_literal(value);
    }
    let mut bytes = vec![0xfe, 0xff];
    bytes.extend(value.encode_utf16().flat_map(u16::to_be_bytes));
    Object::String(bytes, lopdf::StringFormat::Hexadecimal)
}

/// `now` as a PDF date in UTC: `D:YYYYMMDDHHmmSSZ`.
fn pdf_date(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let (days, rest) = (seconds / SECONDS_PER_DAY, seconds % SECONDS_PER_DAY);
    let (year, month, day) = civil_date(days);
    format!(
        "D:{year:04}{month:02}{day:02}{:02}{:02}{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// The year, month and day `days` after 1970-01-01, by Howard Hinnant's
/// civil-from-days.
fn civil_date(days: u64) -> (i64, u32, u32) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

    use super::*;
    use crate::test_support::pdf_with_text;

    /// A PDF of `pages` with a cross-reference table, as real files have:
    /// the test builder writes none.
    fn pdf(pages: &[&[&str]]) -> Vec<u8> {
        let mut document = Document::load_mem(&pdf_with_text(pages)).expect("reads");
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).expect("writes");
        bytes
    }

    fn band(x0: f64, y0: f64, x1: f64, y1: f64) -> Quad {
        Quad {
            bottom_left: (x0, y0),
            bottom_right: (x1, y0),
            top_left: (x0, y1),
            top_right: (x1, y1),
        }
    }

    fn mark(kind: MarkKind) -> Annotation {
        Annotation {
            color: [1.0, 0.8, 0.0],
            contents: "the needle".to_string(),
            kind,
            page: 0,
            quads: vec![band(20.0, 176.0, 120.0, 190.0)],
        }
    }

    /// Page one drawn at scale one, a pixel's four bytes after another.
    fn drawn(bytes: &[u8]) -> Vec<u8> {
        let pdf = Pdf::new(bytes.to_vec()).expect("a PDF");
        let pages = pdf.pages();
        let pixmap = render(
            pages.first().expect("a page"),
            &RenderCache::new(),
            &Default::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                bg_color: WHITE,
                x_scale: 1.0,
                y_scale: 1.0,
            },
        );
        pixmap.data_as_u8_slice().to_vec()
    }

    fn changed_pixels(before: &[u8], after: &[u8]) -> usize {
        before
            .chunks(4)
            .zip(after.chunks(4))
            .filter(|(a, b)| a != b)
            .count()
    }

    #[test]
    fn test_saving_keeps_the_original_bytes_and_hayro_draws_each_kind() {
        let original = pdf(&[&["the needle in the hay"]]);
        let before = drawn(&original);
        for kind in [
            MarkKind::Highlight,
            MarkKind::Note,
            MarkKind::StrikeOut,
            MarkKind::Underline,
        ] {
            let saved =
                append(original.clone(), &[mark(kind)], Some("me"), UNIX_EPOCH).expect("saved");
            assert!(saved.starts_with(&original), "{kind:?} rewrote the file");
            assert!(
                changed_pixels(&before, &drawn(&saved)) > 0,
                "{kind:?} not drawn"
            );
        }
    }

    #[test]
    fn test_a_saved_highlight_reads_back_as_a_standard_annotation_on_its_page() {
        let original = pdf(&[&["first"], &["second"]]);
        let annotation = Annotation {
            page: 1,
            ..mark(MarkKind::Highlight)
        };
        let saved = append(original, &[annotation], Some("me"), UNIX_EPOCH).expect("saved");
        let document = Document::load_mem(&saved).expect("reads");
        let pages = document.get_pages();
        let annots = |number: u32| {
            document
                .get_dictionary(pages[&number])
                .ok()
                .and_then(|page| page.get(b"Annots").ok())
                .and_then(|list| list.as_array().ok())
                .map_or(0, Vec::len)
        };
        assert_eq!((annots(1), annots(2)), (0, 1));
        let list = document
            .get_dictionary(pages[&2])
            .unwrap()
            .get(b"Annots")
            .unwrap();
        let id = list.as_array().unwrap()[0].as_reference().unwrap();
        let highlight = document.get_dictionary(id).unwrap();
        assert_eq!(
            highlight.get(b"Subtype").unwrap().as_name().unwrap(),
            b"Highlight"
        );
        assert_eq!(
            highlight
                .get(b"QuadPoints")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            8
        );
        assert!(highlight.has(b"AP"));
    }

    #[test]
    fn test_saving_twice_keeps_the_first_save_s_annotations() {
        let original = pdf(&[&["the needle"]]);
        let once = append(original, &[mark(MarkKind::Highlight)], None, UNIX_EPOCH).unwrap();
        let twice = append(once.clone(), &[mark(MarkKind::Underline)], None, UNIX_EPOCH).unwrap();
        assert!(twice.starts_with(&once));
        let document = Document::load_mem(&twice).unwrap();
        let page = document.get_pages()[&1];
        let annots = document
            .get_dictionary(page)
            .unwrap()
            .get(b"Annots")
            .unwrap();
        assert_eq!(annots.as_array().unwrap().len(), 2);
    }

    #[test]
    fn test_a_page_the_file_lacks_is_an_error_not_a_skipped_mark() {
        let original = pdf(&[&["only page"]]);
        let annotation = Annotation {
            page: 3,
            ..mark(MarkKind::Highlight)
        };
        let failed = append(original, &[annotation], None, UNIX_EPOCH);
        assert!(matches!(failed, Err(SaveError::NoPage(3))));
    }

    #[test]
    fn test_text_beyond_ascii_is_written_as_utf_16() {
        let Object::String(bytes, _) = text("Việt") else {
            panic!("not a string");
        };
        assert_eq!(&bytes[..2], &[0xfe, 0xff]);
        assert_eq!(bytes.len(), 2 + 4 * 2);
    }

    #[test]
    fn test_dates_are_utc_in_the_pdf_form() {
        assert_eq!(pdf_date(UNIX_EPOCH), "D:19700101000000Z");
        // 2026-12-14 10:20:30, past a leap day.
        let at = UNIX_EPOCH + Duration::from_secs(1_797_243_630);
        assert_eq!(pdf_date(at), "D:20261214102030Z");
    }
}
