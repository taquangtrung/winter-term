//! The document's outline: the bookmarks a PDF lists its sections under,
//! read once when the document opens, each with the spot it points at.

use pdfty::model::{self, Destination, OutlineItem, View};
use pdfty::ops::Point;

use super::file::PdfFile;

// ========================================================================
// Constants
// ========================================================================

/// The most entries kept: a malformed outline listing them without end stops
/// here.
const MAX_ENTRIES: usize = 10_000;

// ========================================================================
// Data Structures
// ========================================================================

/// One bookmark, in the order the outline lists them, depth first.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// How deep it nests: zero for a top-level section.
    pub depth: usize,
    /// Where it points, when that could be worked out.
    pub target: Option<Target>,
    pub title: String,
}

/// A spot in the document: a page, counted from zero, and how far down it
/// in points, from the top as the page is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub page: usize,
    pub y: f32,
}

// ========================================================================
// Target
// ========================================================================

impl Target {
    /// The spot `destination` names in `pdf`: its page, and the top its view
    /// names, if it names one. `None` when the page is not in the document.
    pub(super) fn of(pdf: &PdfFile, destination: &Destination) -> Option<Self> {
        let page = pdf.page_number(destination.page)?;
        let top = match destination.view {
            View::FitBoundsWidth(top) | View::FitWidth(top) => top,
            View::FitRect(rect) => Some(rect.y1),
            View::Xyz(at) => at.top,
            _ => None,
        };
        let placed = &pdf.pages()[page];
        let y = top.map_or(0.0, |top| {
            let shown = placed.to_shown.apply(Point {
                x: 0.0,
                y: top as f32,
            });
            shown.y.clamp(0.0, placed.size.1)
        });
        Some(Self { page, y })
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// `pdf`'s outline, flattened depth first: empty when it has none, or none
/// that can be read.
pub fn read(pdf: &PdfFile) -> Vec<Entry> {
    let mut entries = Vec::new();
    let items = model::outline(pdf.store()).unwrap_or_default();
    flatten(pdf, items, 0, &mut entries);
    entries
}

/// Each of `items`, `depth` deep, and every entry under it.
fn flatten(pdf: &PdfFile, items: Vec<OutlineItem>, depth: usize, out: &mut Vec<Entry>) {
    for item in items {
        if out.len() >= MAX_ENTRIES {
            return;
        }
        let target = match &item.target {
            Some(model::Target::Destination(destination)) => Target::of(pdf, destination),
            _ => None,
        };
        out.push(Entry {
            depth,
            target,
            title: one_line(&item.title),
        });
        flatten(pdf, item.children, depth + 1, out);
    }
}

/// `title` with its line breaks and tabs as spaces, since it is shown on one
/// line.
fn one_line(title: &str) -> String {
    title
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_title_s_line_break_reads_as_a_space() {
        assert_eq!(one_line("Two\rlines\n"), "Two lines");
    }
}
