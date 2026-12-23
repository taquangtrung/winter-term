//! The sharp drawing over a page zoomed in past what is drawn whole: only
//! the part in view is drawn at the scale it is shown at, over the whole
//! page stretched.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use winter_model::picture::{Blend, Content, Pixels, Tile};

use super::file::Part;
use super::layout::{Column, PageRect};
use super::worker::{Drawn, Request};
use super::{KEEP_UNWANTED, NEXT_KEY, PdfEditor};

// ========================================================================
// Constants
// ========================================================================

/// How far past each edge of the pane a part is drawn, as a share of the
/// pane's side, so a short scroll stays on what is drawn.
const PART_MARGIN: f32 = 0.25;

/// The most parts of one page kept, so scrolling along it does not pile
/// them up.
const MAX_PARTS: usize = 3;

// ========================================================================
// Data Structures
// ========================================================================

/// The parts drawn, and those asked for.
#[derive(Default)]
pub(super) struct Parts {
    drawn: Vec<DrawnPart>,
    /// The part asked for of each page and not drawn yet.
    requested: Vec<(usize, Part)>,
}

/// Part of a page as drawn.
struct DrawnPart {
    /// Whether it was drawn with its colors inverted.
    inverted: bool,
    key: u64,
    page: usize,
    part: Part,
    pixels: Arc<Pixels>,
    scale: f32,
    /// Whether it was drawn from the file before it was read again.
    stale: bool,
    /// When a view last wanted it, which keeps it: two tabs on one document
    /// each want their own.
    wanted: Instant,
}

// ========================================================================
// Part
// ========================================================================

impl Part {
    /// Whether all of `other` is in it.
    fn holds(&self, other: &Self) -> bool {
        self.x <= other.x
            && self.y <= other.y
            && self.x + self.width >= other.x + other.width
            && self.y + self.height >= other.y + other.height
    }
}

// ========================================================================
// Parts
// ========================================================================

impl Parts {
    /// Let go of every part.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The layout changed: what was asked for the last one never comes.
    pub(super) fn forget_requests(&mut self) {
        self.requested.clear();
    }

    /// The file was read again, `changed` saying which pages differ: their
    /// parts stay up until they are drawn anew.
    pub(super) fn mark_stale(&mut self, changed: impl Fn(usize) -> bool) {
        for drawn in &mut self.drawn {
            drawn.stale |= changed(drawn.page);
        }
    }

    /// Take in a part of a page drawn for the layout in force, in place of
    /// the page's outdated ones.
    pub(super) fn take(&mut self, part: Part, drawn: Drawn) {
        let Request {
            invert,
            page,
            scale,
            ..
        } = drawn.request;
        self.requested.retain(|asked| *asked != (page, part));
        self.drawn.retain(|old| {
            old.page != page || (old.scale == scale && old.inverted == invert && !old.stale)
        });
        self.drawn.push(DrawnPart {
            inverted: invert,
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            page,
            part,
            pixels: drawn.pixels,
            scale,
            stale: false,
            wanted: Instant::now(),
        });
        let of_page = |old: &DrawnPart| old.page == page;
        if self.drawn.iter().filter(|old| of_page(old)).count() > MAX_PARTS
            && let Some(first) = self.drawn.iter().position(of_page)
        {
            self.drawn.remove(first);
        }
    }
}

// ========================================================================
// PdfEditor
// ========================================================================

impl PdfEditor {
    /// Ask for the part in view of each page shown larger than it is drawn
    /// whole, unless a part drawn already holds it. One at a time for a page:
    /// the next is asked for where the view is once this one has come.
    pub(super) fn request_parts(&mut self, column: &Column) {
        let (Some(doc), Some(worker)) = (self.document.as_ref(), self.worker.as_ref()) else {
            return;
        };
        let now = Instant::now();
        let scale = self.scale();
        for page in column.visible(self.scroll.1, self.pane.1) {
            if self.drawn_scale(doc.sizes()[page]) >= scale || self.failed.contains(&page) {
                continue;
            }
            let rect = &column.pages[page];
            let Some(seen) = self.part_in_view(rect, 0.0) else {
                continue;
            };
            let kept = self.parts.drawn.iter_mut().find(|drawn| {
                drawn.page == page
                    && drawn.scale == scale
                    && drawn.inverted == self.inverted
                    && !drawn.stale
                    && drawn.part.holds(&seen)
            });
            if let Some(kept) = kept {
                kept.wanted = now;
                continue;
            }
            let asked = self.parts.requested.iter().any(|(asked, _)| *asked == page);
            let Some(part) = self.part_in_view(rect, PART_MARGIN).filter(|_| !asked) else {
                continue;
            };
            worker.request(Request {
                generation: self.generation,
                invert: self.inverted,
                page,
                part: Some(part),
                scale,
                thumb: false,
            });
            self.parts.requested.push((page, part));
        }
        self.parts
            .drawn
            .retain(|drawn| now.saturating_duration_since(drawn.wanted) < KEEP_UNWANTED);
    }

    /// The part in view of the page laid out at `rect`, with `margin` of the
    /// pane past each edge, on whole pixels. `None` for a page out of view.
    fn part_in_view(&self, rect: &PageRect, margin: f32) -> Option<Part> {
        let (origin_x, origin_y) = rect.origin();
        let (around_x, around_y) = (self.pane.0 * margin, self.pane.1 * margin);
        // Never past what the crop shows of the page.
        let side = |from: f32, room: f32, around: f32, shown: f32, length: f32| {
            let start = (from - around).max(shown).floor();
            let end = (from + room + around).min(shown + length).ceil();
            (end > start).then_some((start as u32, (end - start) as u32))
        };
        let (x, width) = side(
            self.scroll.0 - origin_x,
            self.pane.0,
            around_x,
            rect.left,
            rect.width,
        )?;
        let (y, height) = side(
            self.scroll.1 - origin_y,
            self.pane.1,
            around_y,
            rect.top,
            rect.height,
        )?;
        Some(Part {
            height,
            width,
            x,
            y,
        })
    }

    /// The parts drawn at the scale the pages are shown at, over their pages.
    pub(super) fn part_tiles(&self, column: &Column) -> Vec<Tile> {
        let shown = column.visible(self.scroll.1, self.pane.1);
        let scale = self.scale();
        self.parts
            .drawn
            .iter()
            .filter(|drawn| drawn.scale == scale && shown.contains(&drawn.page))
            .map(|drawn| {
                let (x, y) = column.pages[drawn.page].origin();
                Tile {
                    blend: Blend::Over,
                    content: Content::Pixels(Arc::clone(&drawn.pixels)),
                    height: drawn.pixels.height as f32,
                    key: drawn.key,
                    width: drawn.pixels.width as f32,
                    x: x + drawn.part.x as f32 - self.scroll.0,
                    y: y + drawn.part.y as f32 - self.scroll.1,
                }
            })
            .collect()
    }
}
