//! An open document: its pages' sizes, and each page's text, read from the
//! PDF the first time something needs it and kept.

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use pdfty::device::{Device, ShowGlyph, draw_page};
use pdfty::ops::{Point, Transform};

use super::file::PdfFile;
use super::forms::{self, Field};
use super::links::{Found, Link, LinkTo, page_links};
use super::outline::{Entry, Target};
use super::references;
use super::saved::{self, SavedAnnotation};
use super::text::{Glyph, PageText, union};

// ========================================================================
// Constants
// ========================================================================

/// How far past the end of a run of glyphs, in font sizes, the next may stand
/// and still be of the run.
const MAX_RUN_GAP: f32 = 0.5;

/// How many pages, from the first, the text's box is measured over: enough
/// to see past a title page, few enough to read at once.
const TEXT_BOX_PAGES: usize = 10;

// ========================================================================
// Data Structures
// ========================================================================

/// One open document.
pub struct Document {
    /// Each page's annotations, once read.
    annotations: HashMap<usize, Vec<SavedAnnotation>>,
    /// The form's fields, once read.
    fields: Option<Vec<Field>>,
    /// Each page's links, once read.
    links: HashMap<usize, Vec<Link>>,
    /// The bookmarks it lists its sections under.
    outline: Vec<Entry>,
    /// The parsed PDF, read for text; `None` for a document made of text
    /// alone, as a test's is.
    pdf: Option<Arc<PdfFile>>,
    /// Where each entry of the numbered bibliography starts, once a
    /// citation has needed it looked for.
    references: Option<HashMap<usize, Target>>,
    /// Each page's size in points.
    sizes: Vec<(f32, f32)>,
    /// Each page's text, once read.
    texts: HashMap<usize, PageText>,
}

/// Collects the glyphs a page draws, and draws nothing.
#[derive(Default)]
struct GlyphCollector {
    glyphs: Vec<Glyph>,
}

// ========================================================================
// Document
// ========================================================================

impl Document {
    /// The document `pdf`, its pages `sizes` points, its bookmarks
    /// `outline`.
    pub fn new(pdf: Arc<PdfFile>, sizes: Vec<(f32, f32)>, outline: Vec<Entry>) -> Self {
        Self {
            annotations: HashMap::new(),
            fields: None,
            links: HashMap::new(),
            outline,
            pdf: Some(pdf),
            references: None,
            sizes,
            texts: HashMap::new(),
        }
    }

    /// A document with no PDF behind it, of pages `sizes` reading `texts`.
    #[cfg(test)]
    pub fn of_text(sizes: Vec<(f32, f32)>, texts: Vec<PageText>) -> Self {
        Self {
            annotations: HashMap::new(),
            fields: None,
            links: HashMap::new(),
            outline: Vec::new(),
            pdf: None,
            references: None,
            sizes,
            texts: texts.into_iter().enumerate().collect(),
        }
    }

    /// A text-only document with bookmarks `outline`.
    #[cfg(test)]
    pub fn with_outline(self, outline: Vec<Entry>) -> Self {
        Self { outline, ..self }
    }

    /// A text-only document whose page `page` carries `links`.
    #[cfg(test)]
    pub fn with_links(mut self, page: usize, links: Vec<Link>) -> Self {
        self.links.insert(page, links);
        self
    }

    /// A text-only document whose page `page` carries citation links with
    /// no destination of their own, from boxes `citations`.
    #[cfg(test)]
    pub fn with_citations(mut self, page: usize, citations: Vec<(f32, f32, f32, f32)>) -> Self {
        let found = citations.into_iter().map(Found::Citation).collect();
        let links = self.resolve(page, found);
        self.links.insert(page, links);
        self
    }
    /// Take over what `old`, the same file before some changes, had read of
    /// the pages the changes do not touch.
    pub fn keep_from(&mut self, old: Self, touched: &HashSet<usize>) {
        let kept = |page: &usize| !touched.contains(page);
        self.annotations = old.annotations;
        self.annotations.retain(|page, _| kept(page));
        self.links = old.links;
        self.links.retain(|page, _| kept(page));
        self.references = old.references;
        self.texts = old.texts;
        self.texts.retain(|page, _| kept(page));
    }

    /// The pages whose text has been read.
    pub fn read_pages(&self) -> impl Iterator<Item = usize> {
        self.texts.keys().copied()
    }

    /// Page `page`'s annotations, read the first time they are asked for:
    /// none past the last page.
    pub fn annotations(&mut self, page: usize) -> &[SavedAnnotation] {
        if !self.annotations.contains_key(&page) {
            let pdf = self.pdf.clone();
            let mut read = pdf
                .map(|pdf| saved::page_annotations(&pdf, page))
                .unwrap_or_default();
            // Most pages have none, and need no text read to tell.
            if !read.is_empty()
                && let Some(text) = self.text(page)
            {
                read.iter_mut().for_each(|saved| saved.read_covered(text));
            }
            self.annotations.insert(page, read);
        }
        &self.annotations[&page]
    }

    /// Page `page`'s annotations if they have been read already, without
    /// reading them: none otherwise.
    pub fn read_annotations(&self, page: usize) -> &[SavedAnnotation] {
        self.annotations.get(&page).map_or(&[], Vec::as_slice)
    }

    /// The form's fields, read the first time they are asked for.
    pub fn fields(&mut self) -> &[Field] {
        let pdf = &self.pdf;
        self.fields
            .get_or_insert_with(|| pdf.as_deref().map(forms::read).unwrap_or_default())
    }

    /// The form's fields if they have been read already.
    pub fn read_fields(&self) -> &[Field] {
        self.fields.as_deref().unwrap_or_default()
    }

    /// Page `page`'s links, read the first time they are asked for: none
    /// past the last page.
    pub fn links(&mut self, page: usize) -> &[Link] {
        if !self.links.contains_key(&page) {
            let found = match &self.pdf {
                Some(pdf) => page_links(pdf, page),
                None => Vec::new(),
            };
            let links = self.resolve(page, found);
            self.links.insert(page, links);
        }
        &self.links[&page]
    }

    /// The links `found` on page `page`, a citation sent to the entry of the
    /// bibliography its number names, or left out when none can be found.
    fn resolve(&mut self, page: usize, found: Vec<Found>) -> Vec<Link> {
        found
            .into_iter()
            .filter_map(|found| match found {
                Found::Link(link) => Some(link),
                Found::Citation(bounds) => {
                    let text = references::text_in(self.text(page)?, bounds);
                    let target = self.reference(references::cited_number(&text)?)?;
                    Some(Link {
                        bounds,
                        to: LinkTo::Spot(target),
                    })
                }
            })
            .collect()
    }

    /// Where entry `number` of the numbered bibliography starts, the
    /// bibliography looked for the first time one is asked for.
    fn reference(&mut self, number: usize) -> Option<Target> {
        if self.references.is_none() {
            self.references = Some(self.find_references());
        }
        self.references.as_ref()?.get(&number).copied()
    }

    /// The numbered bibliography, read back from the last page to the one
    /// where its first entry is: a bibliography follows the text, so the
    /// pages before it are never read for it.
    fn find_references(&mut self) -> HashMap<usize, Target> {
        let mut pages = Vec::new();
        for page in (0..self.page_count()).rev() {
            let markers = self.text(page).map(references::markers).unwrap_or_default();
            let first = markers.iter().any(|marker| marker.number == 1);
            pages.push((page, markers));
            if first {
                break;
            }
        }
        let found = pages
            .into_iter()
            .rev()
            .flat_map(|(page, markers)| markers.into_iter().map(move |marker| (page, marker)));
        references::bibliography(found)
    }

    /// Page `page`'s links if they have been read already, without reading
    /// them: none otherwise.
    pub fn read_links(&self, page: usize) -> &[Link] {
        self.links.get(&page).map_or(&[], Vec::as_slice)
    }

    /// The bookmarks it lists its sections under, depth first.
    pub fn outline(&self) -> &[Entry] {
        &self.outline
    }

    /// How many pages it has.
    pub fn page_count(&self) -> usize {
        self.sizes.len()
    }

    /// What takes a point on page `page` as drawn (top-left origin, crop box
    /// and rotation applied, scale one) to the page's user space, where an
    /// annotation is placed. A document of text alone has pages from the
    /// origin, unturned.
    pub fn to_user_space(&self, page: usize) -> Option<Transform> {
        match &self.pdf {
            Some(pdf) => pdf.pages().get(page)?.to_shown.inverse(),
            None => {
                let (_, height) = *self.sizes.get(page)?;
                Some(Transform {
                    d: -1.0,
                    f: height,
                    ..Transform::IDENTITY
                })
            }
        }
    }

    /// Each page's size in points.
    pub fn sizes(&self) -> &[(f32, f32)] {
        &self.sizes
    }

    /// Keep `text` as page `page`'s, read elsewhere, unless it has been read
    /// already.
    pub fn insert_text(&mut self, page: usize, text: PageText) {
        self.texts.entry(page).or_insert(text);
    }

    /// The box the text of the first [`TEXT_BOX_PAGES`] pages falls in, as
    /// `(left, top, width, height)` in points, or `None` for pages with no
    /// text, as a scan's are.
    pub fn text_box(&mut self) -> Option<(f32, f32, f32, f32)> {
        let mut found: Option<(f32, f32, f32, f32)> = None;
        for page in 0..self.page_count().min(TEXT_BOX_PAGES) {
            let Some(text) = self.text(page) else {
                continue;
            };
            for bounds in text.lines.iter().filter_map(|line| line.bounds()) {
                found = Some(found.map_or(bounds, |found| union(found, bounds)));
            }
        }
        found
    }

    /// Page `page`'s text if it has been read already, without reading it.
    pub fn read(&self, page: usize) -> Option<&PageText> {
        self.texts.get(&page)
    }

    /// Page `page`'s text, read the first time it is asked for. `None` past
    /// the last page.
    pub fn text(&mut self, page: usize) -> Option<&PageText> {
        if page >= self.sizes.len() {
            return None;
        }
        if !self.texts.contains_key(&page) {
            let text = self
                .pdf
                .as_ref()
                .map(|pdf| page_text(pdf, page))
                .unwrap_or_default();
            self.texts.insert(page, text);
        }
        self.texts.get(&page)
    }
}

// ========================================================================
// GlyphCollector
// ========================================================================

impl GlyphCollector {
    /// Take `rest`, a glyph of a run the file gives one text for
    /// (`/ActualText`), into the glyph before it: the run's first has all of
    /// the text, so its box is the run's.
    fn extend_last(&mut self, rest: &Glyph) {
        if let Some(last) = self.glyphs.last_mut()
            && last.y == rest.y
            && (rest.x - last.x - last.width).abs() < last.height * MAX_RUN_GAP
        {
            last.width = last.width.max(rest.x + rest.width - last.x);
        }
    }
}

impl Device for GlyphCollector {
    fn supports_glyphs(&self) -> bool {
        true
    }

    fn supports_images(&self) -> bool {
        false
    }

    fn supports_masks(&self) -> bool {
        false
    }

    fn supports_outlines(&self) -> bool {
        false
    }

    fn supports_shadings(&self) -> bool {
        false
    }

    fn show_glyph(&mut self, glyph: &ShowGlyph<'_>) -> ControlFlow<()> {
        let Some(text) = glyph.unicode else {
            return ControlFlow::Continue(());
        };
        let place = |x: f32, y: f32| glyph.transform.apply(Point { x, y });
        let (start, end, up) = (place(0.0, 0.0), place(glyph.advance, 0.0), place(0.0, 1.0));
        let read = Glyph {
            height: (up.x - start.x).hypot(up.y - start.y),
            text: text.to_string(),
            width: (end.x - start.x).abs(),
            x: glyph.origin.x,
            y: glyph.origin.y,
        };
        if text.is_empty() {
            self.extend_last(&read);
        } else {
            self.glyphs.push(read);
        }
        ControlFlow::Continue(())
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// The text of page `page` of `pdf`, rebuilt from the glyphs it draws.
pub fn page_text(pdf: &PdfFile, page: usize) -> PageText {
    PageText::new(read_glyphs(pdf, page))
}

/// The text of each page of the PDF `bytes` hold, a page's lines in reading
/// order, read a page at a time so a search can stop part-way through a long
/// document. `None` for bytes that are no PDF.
pub fn pages_lines(bytes: Vec<u8>) -> Option<impl Iterator<Item = Vec<String>>> {
    let pdf = PdfFile::read(bytes).ok()?;
    let count = pdf.pages().len();
    Some((0..count).map(move |page| {
        page_text(&pdf, page)
            .lines
            .iter()
            .map(|line| line.text.iter().collect())
            .collect()
    }))
}

/// The glyphs page `page` of `pdf` draws, placed as the page is shown:
/// turned and cropped, at scale one, down from its top-left.
fn read_glyphs(pdf: &PdfFile, page: usize) -> Vec<Glyph> {
    let Some(placed) = pdf.pages().get(page) else {
        return Vec::new();
    };
    let mut collector = GlyphCollector::default();
    // A page that stops part-way keeps the text read before it did.
    let _ = draw_page(pdf.store(), &placed.page, placed.to_shown, &mut collector);
    collector.glyphs
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_text_given_for_a_run_of_glyphs_is_boxed_over_all_of_them() {
        // Word and LaTeX name what a run reads as. Boxed by its first glyph
        // alone, a selection covers one letter, and a space is read after it.
        let content =
            "BT /F1 10 Tf 20 100 Td /Span << /ActualText (read) >> BDC (mmmm) Tj EMC (m) Tj ET";
        let pdf = format!(
            "%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >> endobj
4 0 obj << /Length {} >> stream
{content}
endstream endobj
5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Courier >> endobj
trailer << /Root 1 0 R >>
%%EOF
",
            content.len()
        );
        let pdf = PdfFile::read(pdf.into_bytes()).expect("a PDF");
        let text = page_text(&pdf, 0);
        let line: String = text.lines[0].text.iter().collect();
        assert_eq!(line, "readm");
        // Courier's glyphs are 6 points wide at this size.
        let ends: Vec<f32> = text.lines[0]
            .boxes
            .iter()
            .map(|at| at.x + at.width)
            .collect();
        for (end, want) in ends.iter().zip([26.0, 32.0, 38.0, 44.0, 50.0]) {
            assert!((end - want).abs() < 0.1, "{ends:?}");
        }
    }

    #[test]
    fn test_each_page_s_text_is_read_in_its_turn_and_no_pdf_reads_as_none() {
        // What a search over a folder of papers reads, a page at a time.
        let pdf =
            crate::test_support::pdf_with_text(&[&["first page"], &["the needle", "and more"]]);
        let pages: Vec<Vec<String>> = pages_lines(pdf).expect("a PDF").collect();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0], ["first page"]);
        assert_eq!(pages[1], ["the needle", "and more"]);
        assert!(pages_lines(b"not a pdf".to_vec()).is_none());
    }
}
