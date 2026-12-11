//! What the tests of pages drawn by misty share: that a page over a list
//! builds only the rows that show, as AGENTS.md asks of every list that
//! grows with what its page reads.

use misty::testing::TestWindow;
use misty::{Frame, Theme};

use super::Page;

// ========================================================================
// Constants
// ========================================================================

/// How many rows the smaller of the two lists
/// [`assert_builds_only_what_shows`] draws holds; the larger holds
/// [`MORE`] times as many.
const FEW_ROWS: usize = 250;

/// How many times as many rows the larger list holds.
const MORE: usize = 4;

/// How many frames a list is drawn before it is counted: a lazy list builds
/// the rows the frame before showed.
const SETTLE_FRAMES: usize = 4;

// ========================================================================
// Functions
// ========================================================================

/// Assert that a page over a list builds only the rows that show:
/// `listing(n)` is the page listing `n` rows, drawn with a few hundred and
/// with four times as many, which must lay out as many elements. A page
/// that builds every row lays out four times as many the second time, and
/// slows with each row a user has. A page with one row lays out fewer
/// than one with a few hundred, so a page that draws no rows fails too.
pub fn assert_builds_only_what_shows<P: Page>(listing: impl Fn(usize) -> P) {
    let window = TestWindow::new(1200, 800);
    let laid_out = |rows: usize| {
        let mut page = listing(rows);
        let mut frame = drawn(&mut page, &window);
        for _ in 1..SETTLE_FRAMES {
            frame = drawn(&mut page, &window);
        }
        misty::testing::laid_out(&frame)
    };
    let one = laid_out(1);
    let few = laid_out(FEW_ROWS);
    assert!(
        few > one,
        "{FEW_ROWS} rows laid out {few} elements, one row {one}: the rows are not drawn"
    );
    let many = laid_out(MORE * FEW_ROWS);
    assert_eq!(
        few,
        many,
        "{FEW_ROWS} rows laid out {few} elements, {} rows {many}: every row is built",
        MORE * FEW_ROWS
    );
}

/// `page` drawn over the whole of `window`, told first how many text rows
/// and columns it holds, as the window tells a page before each frame.
fn drawn(page: &mut dyn Page, window: &TestWindow) -> Frame {
    let mut frame = window.frame();
    let bounds = frame.bounds();
    let cell = frame.cell_metrics();
    page.content(
        (bounds.height / cell.height) as usize,
        (bounds.width / cell.width) as usize,
        false,
    );
    page.draw_view(&mut frame, bounds, &Theme::dark());
    frame
}
