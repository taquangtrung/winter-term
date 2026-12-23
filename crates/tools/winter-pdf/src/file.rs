//! A parsed PDF: its pages, where each lies as it is shown, and drawing them.

use std::collections::HashMap;

use pdfty::color::Rgba;
use pdfty::error::{EncryptionError, Error};
use pdfty::ops::{Point, Transform};
use pdfty::render::{Bitmap, POINTS_PER_INCH, RenderOptions};
use pdfty::{Document, ObjectId, OpenOptions, Page, Rect, Store};

// ========================================================================
// Constants
// ========================================================================

/// The paper pages are drawn on.
const WHITE: Rgba = Rgba {
    a: 1.0,
    b: 1.0,
    g: 1.0,
    r: 1.0,
};

/// The degrees in a quarter turn, which a page's rotation counts in.
const QUARTER_TURN: u16 = 90;

// ========================================================================
// Data Structures
// ========================================================================

/// A parsed PDF, shared between the thread that draws it and the editor.
#[derive(Debug)]
pub struct PdfFile {
    document: Document,
    /// Which page each page object is.
    numbers: HashMap<ObjectId, usize>,
    pages: Vec<PlacedPage>,
}

/// A page and how it is shown: cropped, turned, at scale one, measured down
/// from its top-left.
#[derive(Debug)]
pub struct PlacedPage {
    pub page: Page,
    /// Its width and height in points.
    pub size: (f32, f32),
    /// What takes the page's user space to the page as shown.
    pub to_shown: Transform,
}

// ========================================================================
// PdfFile
// ========================================================================

impl PdfFile {
    /// The PDF `bytes` hold.
    pub fn new(bytes: Vec<u8>) -> pdfty::Result<Self> {
        let document = Document::from_bytes(bytes, OpenOptions::default())?;
        let pages = document
            .pages()?
            .into_iter()
            .map(|page| PlacedPage::new(document.store(), page))
            .collect::<pdfty::Result<Vec<_>>>()?;
        let numbers = pages
            .iter()
            .enumerate()
            .map(|(number, placed)| (placed.page.id, number))
            .collect();
        Ok(Self {
            document,
            numbers,
            pages,
        })
    }

    /// Its pages, in order.
    pub fn pages(&self) -> &[PlacedPage] {
        &self.pages
    }

    /// Which page the page object `id` is, counted from zero.
    pub fn page_number(&self, id: ObjectId) -> Option<usize> {
        self.numbers.get(&id).copied()
    }

    /// The objects it is made of.
    pub fn store(&self) -> &Store {
        self.document.store()
    }

    /// Page `page` drawn on white, `scale` pixels a point; `None` past the
    /// last page.
    pub fn draw(&self, page: usize, scale: f32) -> Option<pdfty::Result<Bitmap>> {
        let options = RenderOptions {
            background: WHITE,
            dpi: POINTS_PER_INCH * scale,
        };
        let placed = self.pages.get(page)?;
        Some(self.document.render_page(&placed.page, &options))
    }
}

// ========================================================================
// PlacedPage
// ========================================================================

impl PlacedPage {
    fn new(store: &Store, page: Page) -> pdfty::Result<Self> {
        let Rect { x0, x1, y0, y1 } = page.view_box(store)?;
        let unit = page.user_unit(store)?;
        let (width, height) = ((x1 - x0) * unit, (y1 - y0) * unit);
        let turns = page.rotation(store)? / QUARTER_TURN;
        let [a, b, c, d, e, f] = match turns {
            1 => [0.0, unit, unit, 0.0, -y0 * unit, -x0 * unit],
            2 => [-unit, 0.0, 0.0, unit, x1 * unit, -y0 * unit],
            3 => [0.0, -unit, -unit, 0.0, y1 * unit, x1 * unit],
            _ => [unit, 0.0, 0.0, -unit, -x0 * unit, y1 * unit],
        }
        .map(|part| part as f32);
        let size = match turns {
            1 | 3 => (height, width),
            _ => (width, height),
        };
        Ok(Self {
            page,
            size: (size.0 as f32, size.1 as f32),
            to_shown: Transform { a, b, c, d, e, f },
        })
    }

    /// The box `rect` of user space covers as shown, as `(left, top, width,
    /// height)`.
    pub fn shown_box(&self, rect: Rect) -> (f32, f32, f32, f32) {
        let corner = |x: f64, y: f64| {
            self.to_shown.apply(Point {
                x: x as f32,
                y: y as f32,
            })
        };
        let (a, b) = (corner(rect.x0, rect.y0), corner(rect.x1, rect.y1));
        (
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        )
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// What a PDF that would not open says.
pub fn load_error(error: &Error) -> String {
    match error {
        Error::Encryption(EncryptionError::WrongPassword) => {
            "it is encrypted, and needs a password".to_string()
        }
        Error::Encryption(why) => format!("its encryption cannot be read: {why}"),
        _ => "it is not a PDF that can be read".to_string(),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A page 200 by 100 points cut to its right half and turned `rotate`
    /// degrees, black from (150, 60) to (170, 90), all in user space.
    fn turned(rotate: u16) -> PdfFile {
        let pdf = format!(
            "%PDF-1.4
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /CropBox [100 0 200 100] /Rotate {rotate} /UserUnit 2 /Contents 4 0 R >> endobj
4 0 obj << /Length 18 >> stream
150 60 20 30 re f 
endstream endobj
trailer << /Root 1 0 R >>
%%EOF
"
        );
        PdfFile::new(pdf.into_bytes()).expect("a PDF")
    }

    #[test]
    fn test_a_turned_cropped_page_is_placed_where_it_is_drawn() {
        // Text boxes, links and annotations are placed by `to_shown`, the
        // pixels by pdfty: the two must agree or every box is off its text.
        for rotate in [0, 90, 180, 270] {
            let pdf = turned(rotate);
            let placed = &pdf.pages()[0];
            let rect = Rect {
                x0: 150.0,
                x1: 170.0,
                y0: 60.0,
                y1: 90.0,
            };
            let (left, top, width, height) = placed.shown_box(rect);
            let drawn = pdf.draw(0, 1.0).expect("a page").expect("drawn");
            assert_eq!(placed.size, (drawn.width as f32, drawn.height as f32));
            let dark: Vec<(u32, u32)> = (0..drawn.height)
                .flat_map(|y| (0..drawn.width).map(move |x| (x, y)))
                .filter(|(x, y)| drawn.data[((y * drawn.width + x) * 4) as usize] < 128)
                .collect();
            let min = |of: fn(&(u32, u32)) -> u32| dark.iter().map(of).min().expect("ink") as f32;
            let max = |of: fn(&(u32, u32)) -> u32| dark.iter().map(of).max().expect("ink") as f32;
            assert_eq!(
                (
                    min(|at| at.0),
                    min(|at| at.1),
                    max(|at| at.0) + 1.0,
                    max(|at| at.1) + 1.0
                ),
                (left, top, left + width, top + height),
                "turned {rotate}"
            );
        }
    }
}
