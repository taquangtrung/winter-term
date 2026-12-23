//! Changes written into a PDF, appended to the file as an incremental
//! update: highlights, underlines, strike-outs and notes, each with an
//! appearance stream so every reader, Winter included, draws it the same;
//! annotations changed or deleted; and form fields filled.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use pdfty::edit::{self, FormError};
use pdfty::model;
use pdfty::write::{SaveMode, SaveOptions};
use pdfty::{Dictionary, Document, Name, Object, ObjectId, PdfString, Store, Stream, StringFormat};

use super::file::open_options;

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

/// A change to a PDF.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Put a new annotation on its page.
    Add(Annotation),
    /// Take an annotation off its page.
    Delete(AnnotationId),
    /// Set a form field.
    Fill(Fill),
    /// Give an annotation another color.
    Recolor(Recolor),
    /// Give an annotation another text.
    Reword(Reword),
}

/// An annotation the file holds. Its page and kind tell it from whatever a
/// rebuilt file holds under the same object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnnotationId {
    pub id: ObjectId,
    /// The page, counted from zero.
    pub page: usize,
    /// Its kind, as the file names it: `Highlight`.
    pub subtype: String,
}

/// A form field set to a value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fill {
    /// The field's full name.
    pub name: String,
    /// The pages it is shown on.
    pub pages: Vec<usize>,
    pub value: String,
}

/// An annotation given a color.
#[derive(Clone, Debug, PartialEq)]
pub struct Recolor {
    /// Red, green and blue, from 0 to 1.
    pub color: [f32; 3],
    pub of: AnnotationId,
}

/// An annotation given a text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reword {
    pub of: AnnotationId,
    pub text: String,
}

/// Who makes changes, and when.
#[derive(Clone, Copy, Debug)]
pub struct Signature<'a> {
    pub author: Option<&'a str>,
    pub now: SystemTime,
}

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

/// Why changes could not be written.
#[derive(Debug)]
pub enum SaveError {
    /// The file is damaged, so saving would rewrite it, not add to it.
    Damaged,
    /// A form field would not take its value.
    Form(FormError),
    /// An annotation to change is not in the file any more.
    Gone,
    /// The file has no page this number (counted from zero).
    NoPage(usize),
    /// The file did not read as a PDF, or the update did not write.
    Pdf(pdfty::Error),
}

// ========================================================================
// SaveError
// ========================================================================

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Damaged => f.write_str("the file is damaged, and saving would rewrite all of it"),
            Self::Form(error) => write!(f, "{error}"),
            Self::Gone => f.write_str("an annotation to change is not in the file any more"),
            Self::NoPage(page) => write!(f, "the file has no page {}", page + 1),
            Self::Pdf(error) => write!(f, "{error}"),
        }
    }
}

impl From<pdfty::Error> for SaveError {
    fn from(error: pdfty::Error) -> Self {
        Self::Pdf(error)
    }
}

impl From<FormError> for SaveError {
    fn from(error: FormError) -> Self {
        Self::Form(error)
    }
}

// ========================================================================
// Edit
// ========================================================================

impl Edit {
    /// The pages it changes the look of.
    pub fn pages(&self) -> Vec<usize> {
        match self {
            Self::Add(annotation) => vec![annotation.page],
            Self::Delete(of) => vec![of.page],
            Self::Fill(fill) => fill.pages.clone(),
            Self::Recolor(recolor) => vec![recolor.of.page],
            Self::Reword(reword) => vec![reword.of.page],
        }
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

/// `original`, a PDF that opens with `password`, with `edits` appended as
/// one incremental update: the original bytes come first, unchanged.
pub fn append(
    original: Vec<u8>,
    password: Option<&str>,
    edits: &[Edit],
    signature: Signature<'_>,
) -> Result<Vec<u8>, SaveError> {
    let mut document = Document::from_bytes(original, open_options(password))?;
    let store = document.store_mut();
    for (index, edit) in edits.iter().enumerate() {
        apply(store, edit, index, signature)?;
    }
    // A damaged file would be written out anew, where what was there must
    // stay as it was. Asked last, as damage can show while objects are read.
    if document.store().is_repaired() {
        return Err(SaveError::Damaged);
    }
    Ok(document.save(SaveMode::Incremental, &SaveOptions::default())?)
}

/// Make `edit`, the `index`th of those made together, in `store`.
pub fn apply(
    store: &mut Store,
    edit: &Edit,
    index: usize,
    signature: Signature<'_>,
) -> Result<(), SaveError> {
    match edit {
        Edit::Add(annotation) => add(store, annotation, index, signature)?,
        Edit::Delete(of) => {
            check_present(store, of)?;
            model::remove_annotation(store, of.page, of.id)?;
        }
        Edit::Fill(fill) => edit::set_field_value(store, &fill.name, &fill.value)?,
        Edit::Recolor(Recolor { color, of }) => {
            check_present(store, of)?;
            edit::set_annotation_color(store, of.id, color.map(f64::from))?;
        }
        Edit::Reword(Reword { of, text }) => {
            check_present(store, of)?;
            edit::set_annotation_contents(store, of.id, Some(text))?;
        }
    }
    Ok(())
}

/// Whether the annotation `of` names is still on its page: a file built
/// again since it was read may hold something else under its object.
fn check_present(store: &Store, of: &AnnotationId) -> Result<(), SaveError> {
    let page = model::page(store, of.page)?.ok_or(SaveError::Gone)?;
    let present = model::annotations(store, &page)?
        .iter()
        .any(|listed| listed.id == Some(of.id) && listed.subtype == of.subtype);
    match present {
        true => Ok(()),
        false => Err(SaveError::Gone),
    }
}

/// Put `annotation` on its page; one over no text is left out.
fn add(
    store: &mut Store,
    annotation: &Annotation,
    index: usize,
    signature: Signature<'_>,
) -> Result<(), SaveError> {
    let date = pdf_date(signature.now);
    let page = model::page(store, annotation.page)?
        .ok_or(SaveError::NoPage(annotation.page))?
        .id;
    let Some(mut dictionary) = annotation_dictionary(annotation, page, signature.author, &date)
    else {
        return Ok(());
    };
    dictionary.insert(b"NM", text(&format!("winter-{date}-{index}")));
    let appearance = store.insert(appearance(annotation, &bounds(annotation)));
    dictionary.insert(b"AP", dictionary_of([(b"N", appearance.into())]));
    let id = store.insert(dictionary.into());
    attach(store, page, id)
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
    let subtype: &[u8] = match annotation.kind {
        MarkKind::Highlight => b"Highlight",
        MarkKind::Note => b"Text",
        MarkKind::StrikeOut => b"StrikeOut",
        MarkKind::Underline => b"Underline",
    };
    let mut dictionary = dictionary_of([
        (b"Type", name(b"Annot")),
        (b"Subtype", name(subtype)),
        (b"Rect", reals(&bounds(annotation))),
        (b"C", reals(&annotation.color.map(f64::from))),
        (b"F", FLAG_PRINT.into()),
        (b"P", page.into()),
        (b"M", text(date)),
        (b"CreationDate", text(date)),
        (b"Contents", text(&annotation.contents)),
    ]);
    if let Some(author) = author {
        dictionary.insert(b"T", text(author));
    }
    match annotation.kind {
        MarkKind::Note => {
            dictionary.insert(b"Name", name(b"Comment"));
            dictionary.insert(b"Open", Object::Boolean(false));
        }
        MarkKind::Highlight | MarkKind::StrikeOut | MarkKind::Underline => {
            let points: Vec<f64> = annotation.quads.iter().flat_map(Quad::points).collect();
            dictionary.insert(b"QuadPoints", reals(&points));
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
fn appearance(annotation: &Annotation, rect: &[f64; 4]) -> Object {
    let [red, green, blue] = annotation.color;
    let mut content = String::new();
    let mut state = Dictionary::new();
    match annotation.kind {
        MarkKind::Highlight => {
            // Multiplied over the page, so the text under it stays dark.
            state.insert(b"BM", name(b"Multiply"));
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
        state.insert(b"Type", name(b"ExtGState"));
        resources.insert(
            b"ExtGState",
            dictionary_of([(GRAPHICS_STATE.as_bytes(), state.into())]),
        );
    }
    let dictionary = dictionary_of([
        (b"Type", name(b"XObject")),
        (b"Subtype", name(b"Form")),
        (b"BBox", reals(rect)),
        (b"Resources", resources.into()),
    ]);
    Object::Stream(Stream::new(dictionary, content.into_bytes()))
}

/// Add annotation `id` to page `page`'s `/Annots`. The page gets a list of
/// its own, in case another page shares the one it had.
fn attach(store: &mut Store, page: ObjectId, id: ObjectId) -> Result<(), SaveError> {
    // A page the file has lost is still shown, found some other way, but
    // there is nothing to add to.
    let mut dictionary = store
        .get(page)?
        .as_dict()
        .map_err(|_| SaveError::Damaged)?
        .clone();
    let mut list = match store.get_key(&dictionary, b"Annots")? {
        Some(list) => list.as_array().map(<[Object]>::to_vec).unwrap_or_default(),
        None => Vec::new(),
    };
    list.push(id.into());
    dictionary.insert(b"Annots", Object::Array(list));
    store.update(page, dictionary.into());
    Ok(())
}

fn dictionary_of<const N: usize>(entries: [(&[u8], Object); N]) -> Dictionary {
    entries
        .into_iter()
        .map(|(key, value)| (Name::from(key), value))
        .collect()
}

fn name(value: &[u8]) -> Object {
    Object::Name(Name::from(value))
}

fn reals(values: &[f64]) -> Object {
    Object::Array(values.iter().map(|value| Object::Real(*value)).collect())
}

/// A text string: ASCII as it is, anything else as UTF-16 with a byte
/// order mark, which keeps any script readable.
fn text(value: &str) -> Object {
    if value.is_ascii() {
        return Object::String(PdfString::literal(value.as_bytes().to_vec()));
    }
    let mut bytes = vec![0xfe, 0xff];
    bytes.extend(value.encode_utf16().flat_map(u16::to_be_bytes));
    Object::String(PdfString {
        bytes: bytes.into(),
        format: StringFormat::Hexadecimal,
    })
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

    use pdfty::OpenOptions;
    use pdfty::write::{Encryption, EncryptionAlgorithm};

    use super::*;
    use crate::file::PdfFile;
    use crate::test_support::pdf_with_text;

    const BY_ME: Signature<'static> = Signature {
        author: Some("me"),
        now: UNIX_EPOCH,
    };
    const UNSIGNED: Signature<'static> = Signature {
        author: None,
        now: UNIX_EPOCH,
    };

    fn rewritten(pages: &[&[&str]], options: &SaveOptions) -> Vec<u8> {
        opened(pdf_with_text(pages))
            .save(SaveMode::FullRewrite, options)
            .expect("writes")
    }

    fn opened(bytes: Vec<u8>) -> Document {
        Document::from_bytes(bytes, OpenOptions::default()).expect("reads")
    }

    /// The annotations on each page, by subtype.
    fn subtypes(bytes: Vec<u8>) -> Vec<Vec<String>> {
        let document = opened(bytes);
        let pages = document.pages().expect("pages");
        pages
            .iter()
            .map(|page| {
                let annotations = model::annotations(document.store(), page).expect("read");
                annotations.into_iter().map(|one| one.subtype).collect()
            })
            .collect()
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
        let pdf = PdfFile::read(bytes.to_vec()).expect("a PDF");
        pdf.draw(0, 1.0).expect("a page").expect("drawn").data
    }

    fn changed_pixels(before: &[u8], after: &[u8]) -> usize {
        before
            .chunks(4)
            .zip(after.chunks(4))
            .filter(|(a, b)| a != b)
            .count()
    }

    #[test]
    fn test_saving_keeps_the_original_bytes_and_each_kind_is_drawn() {
        let original = pdf_with_text(&[&["the needle in the hay"]]);
        let before = drawn(&original);
        for kind in [
            MarkKind::Highlight,
            MarkKind::Note,
            MarkKind::StrikeOut,
            MarkKind::Underline,
        ] {
            let saved =
                append(original.clone(), None, &[Edit::Add(mark(kind))], BY_ME).expect("saved");
            assert!(saved.starts_with(&original), "{kind:?} rewrote the file");
            assert!(
                changed_pixels(&before, &drawn(&saved)) > 0,
                "{kind:?} not drawn"
            );
        }
    }

    #[test]
    fn test_a_saved_highlight_reads_back_as_a_standard_annotation_on_its_page() {
        let original = pdf_with_text(&[&["first"], &["second"]]);
        let annotation = Annotation {
            page: 1,
            ..mark(MarkKind::Highlight)
        };
        let saved = append(original, None, &[Edit::Add(annotation)], BY_ME).expect("saved");
        let document = opened(saved.clone());
        let page = &document.pages().expect("pages")[1];
        let id = model::annotations(document.store(), page).expect("read")[0]
            .id
            .expect("an object of its own");
        let highlight = document.store().get(id).expect("read");
        let highlight = highlight.as_dict().expect("a dictionary");
        let quads = highlight.get(b"QuadPoints").expect("quads");
        assert_eq!(quads.as_array().expect("a list").len(), 8);
        assert!(highlight.get(b"AP").is_some());
        assert_eq!(subtypes(saved), [vec![], vec!["Highlight".to_string()]]);
    }

    #[test]
    fn test_saving_twice_keeps_the_first_save_s_annotations() {
        let original = pdf_with_text(&[&["the needle"]]);
        let once = append(
            original,
            None,
            &[Edit::Add(mark(MarkKind::Highlight))],
            UNSIGNED,
        )
        .unwrap();
        let twice = append(
            once.clone(),
            None,
            &[Edit::Add(mark(MarkKind::Underline))],
            UNSIGNED,
        )
        .unwrap();
        assert!(twice.starts_with(&once));
        assert_eq!(subtypes(twice), [["Highlight", "Underline"]]);
    }

    #[test]
    fn test_an_encrypted_file_is_added_to_and_stays_encrypted() {
        let encryption =
            Encryption::new(EncryptionAlgorithm::Aes256, Vec::new(), b"owner".to_vec());
        let options = SaveOptions::default().with_encryption(Some(encryption));
        let original = rewritten(&[&["the needle"]], &options);
        let saved = append(
            original.clone(),
            None,
            &[Edit::Add(mark(MarkKind::Highlight))],
            UNSIGNED,
        )
        .expect("saved");
        assert!(saved.starts_with(&original));
        assert!(opened(saved.clone()).store().is_encrypted());
        assert!(changed_pixels(&drawn(&original), &drawn(&saved)) > 0);
        assert_eq!(subtypes(saved), [["Highlight"]]);
    }

    #[test]
    fn test_a_damaged_file_is_refused_rather_than_rewritten() {
        // With no cross-reference table, only a rewrite could save it.
        let mut damaged = pdf_with_text(&[&["the needle"]]);
        let table = damaged.windows(5).position(|at| at == b"xref\n");
        damaged.truncate(table.expect("a table"));
        let failed = append(
            damaged,
            None,
            &[Edit::Add(mark(MarkKind::Highlight))],
            UNSIGNED,
        );
        assert!(matches!(failed, Err(SaveError::Damaged)));
    }

    #[test]
    fn test_a_page_the_file_lacks_is_an_error_not_a_skipped_mark() {
        let original = pdf_with_text(&[&["only page"]]);
        let annotation = Annotation {
            page: 3,
            ..mark(MarkKind::Highlight)
        };
        let failed = append(original, None, &[Edit::Add(annotation)], UNSIGNED);
        assert!(matches!(failed, Err(SaveError::NoPage(3))));
    }

    #[test]
    fn test_text_beyond_ascii_is_written_as_utf_16() {
        let Object::String(PdfString { bytes, .. }) = text("Việt") else {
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
