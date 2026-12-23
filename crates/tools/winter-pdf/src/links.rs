//! The links a page carries, read from its link annotations: hyperref's
//! `\ref`, `\cite`, and contents lines, which point at a spot in the
//! document, and the URLs a document points out at, each with the box on the
//! page it is followed from.

use pdfty::model;
use pdfty::{Dictionary, Object, Rect, Store};

use super::file::PdfFile;
use super::outline::Target;

// ========================================================================
// Constants
// ========================================================================

/// The action a link into the document carries.
const GO_TO: &[u8] = b"GoTo";

/// The most links read from one page: a malformed page listing annotations
/// without end stops here.
const MAX_LINKS: usize = 2_000;

/// How hyperref starts the name of a citation's destination.
const CITATION_PREFIX: &[u8] = b"cite.";

// ========================================================================
// Data Structures
// ========================================================================

/// One link on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// The box it is followed from, as `(left, top, width, height)` in
    /// points, down from the page's top-left as it is shown.
    pub bounds: (f32, f32, f32, f32),
    /// Where it leads.
    pub to: LinkTo,
}

/// A link as a page lists it: one that leads somewhere, or a citation
/// whose destination the PDF no longer names, by the box it is followed
/// from, for the bibliography to be looked up from its text.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    Citation((f32, f32, f32, f32)),
    Link(Link),
}

/// Where a link leads.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkTo {
    /// A spot in the document.
    Spot(Target),
    /// A URL, for the system to open.
    Uri(String),
}

// ========================================================================
// Link
// ========================================================================

impl Link {
    /// Whether the point `(x, y)`, in the page's shown points, is in it.
    pub fn holds(&self, x: f32, y: f32) -> bool {
        let (left, top, width, height) = self.bounds;
        (left..=left + width).contains(&x) && (top..=top + height).contains(&y)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The links on page `page` of `pdf`, in the order it lists them: those
/// leading nowhere this can work out are left out, but for a citation.
pub fn page_links(pdf: &PdfFile, page: usize) -> Vec<Found> {
    let Some(placed) = pdf.pages().get(page) else {
        return Vec::new();
    };
    let links = model::links(pdf.store(), &placed.page).unwrap_or_default();
    // Looked for only when a link leads nowhere, which few documents have.
    let mut citations: Option<Vec<Rect>> = None;
    links
        .into_iter()
        .take(MAX_LINKS)
        .filter_map(|link| {
            let bounds = placed.shown_box(link.rect);
            let to = match link.target {
                Some(model::Target::Destination(destination)) => {
                    LinkTo::Spot(Target::of(pdf, &destination)?)
                }
                Some(model::Target::Uri(uri)) => LinkTo::Uri(uri),
                Some(_) => return None,
                None => {
                    let citations = citations
                        .get_or_insert_with(|| citation_boxes(pdf.store(), &placed.page.dict));
                    return citations
                        .contains(&link.rect)
                        .then_some(Found::Citation(bounds));
                }
            };
            Some(Found::Link(Link { bounds, to }))
        })
        .collect()
}

/// The boxes, in user space, of the links on the page `page` whose
/// destination is named as a citation's is.
fn citation_boxes(store: &Store, page: &Dictionary) -> Vec<Rect> {
    let Some(annotations) = value(store, page, b"Annots") else {
        return Vec::new();
    };
    let annotations = annotations.as_array().unwrap_or_default();
    annotations
        .iter()
        .take(MAX_LINKS)
        .filter_map(|annotation| {
            let annotation = store.resolve(annotation).ok()?;
            let annotation = annotation.as_dict().ok()?;
            let name = destination_name(store, annotation)?;
            name.starts_with(CITATION_PREFIX).then_some(())?;
            rect(store, annotation)
        })
        .collect()
}

/// The name the link `annotation` gives its destination by, as its `/Dest`
/// or its `GoTo` action's, when it gives one: what is left of a destination
/// a PDF no longer lists.
fn destination_name(store: &Store, annotation: &Dictionary) -> Option<Vec<u8>> {
    let destination = match value(store, annotation, b"Dest") {
        Some(destination) => destination,
        None => {
            let action = value(store, annotation, b"A")?;
            let action = action.as_dict().ok()?;
            let kind = value(store, action, b"S")?;
            (kind.as_name().ok()? == GO_TO).then_some(())?;
            value(store, action, b"D")?
        }
    };
    match destination {
        Object::Name(name) => Some(name.as_bytes().to_vec()),
        Object::String(name) => Some(name.bytes.to_vec()),
        _ => None,
    }
}

/// The `/Rect` of `annotation`, its corners put in order.
fn rect(store: &Store, annotation: &Dictionary) -> Option<Rect> {
    let corners = value(store, annotation, b"Rect")?;
    let corners: Vec<f64> = corners
        .as_array()
        .ok()?
        .iter()
        .map(|corner| store.resolve(corner).ok()?.as_number().ok())
        .collect::<Option<_>>()?;
    let &[a, b, c, d] = corners.as_slice() else {
        return None;
    };
    Some(Rect {
        x0: a.min(c),
        x1: a.max(c),
        y0: b.min(d),
        y1: b.max(d),
    })
}

/// The object `dict` has under `key`, a reference followed.
fn value(store: &Store, dict: &Dictionary, key: &[u8]) -> Option<Object> {
    store
        .get_key(dict, key)
        .ok()?
        .map(|found| Object::clone(&found))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A two-page PDF, 200 by 100 points: page one links to the top of page
    /// two, and out to a URL. Written with no cross-reference table, which
    /// a reader rebuilds.
    const LINKED: &str = "%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Annots [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R] >> endobj
4 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >> endobj
5 0 obj << /Type /Annot /Subtype /Link /Rect [10 70 60 80] /Dest [4 0 R /XYZ 0 100 0] >> endobj
6 0 obj << /Type /Annot /Subtype /Link /Rect [10 20 90 30] /A << /S /URI /URI (https://example.org) >> >> endobj
7 0 obj << /Type /Annot /Subtype /Text /Rect [0 0 10 10] >> endobj
8 0 obj << /Type /Annot /Subtype /Link /Rect [100 70 120 80] /Dest (cite.Smith20) >> endobj
9 0 obj << /Type /Annot /Subtype /Link /Rect [100 20 120 30] /Dest (section.1) >> endobj
trailer << /Root 1 0 R >>
%%EOF
";

    #[test]
    fn test_a_page_s_links_lead_to_spots_and_urls_from_boxes_measured_down() {
        let pdf = PdfFile::new(LINKED.as_bytes().to_vec()).expect("a PDF");
        let links: Vec<Link> = page_links(&pdf, 0)
            .into_iter()
            .filter_map(|found| match found {
                Found::Link(link) => Some(link),
                Found::Citation(_) => None,
            })
            .collect();
        assert_eq!(links.len(), 2, "the note is no link: {links:?}");
        // PDF measures up from the bottom; the box is measured down.
        assert_eq!(links[0].bounds, (10.0, 20.0, 50.0, 10.0));
        assert_eq!(links[0].to, LinkTo::Spot(Target { page: 1, y: 0.0 }));
        assert_eq!(links[1].to, LinkTo::Uri("https://example.org".to_string()));
        assert!(links[0].holds(30.0, 25.0) && !links[0].holds(30.0, 75.0));
        assert!(page_links(&pdf, 1).is_empty());
    }

    #[test]
    fn test_a_citation_named_nowhere_is_kept_for_its_text_and_any_other_is_not() {
        let pdf = PdfFile::new(LINKED.as_bytes().to_vec()).expect("a PDF");
        let citations: Vec<Found> = page_links(&pdf, 0)
            .into_iter()
            .filter(|found| matches!(found, Found::Citation(_)))
            .collect();
        assert_eq!(citations, [Found::Citation((100.0, 20.0, 20.0, 10.0))]);
    }
}
