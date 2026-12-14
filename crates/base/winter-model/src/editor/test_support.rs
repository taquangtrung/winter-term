//! What the tests of pages drawn by misty share: that a page over a list
//! builds only the rows that show, as AGENTS.md asks of every list that
//! grows with what its page reads.

use misty::testing::TestWindow;
use misty::{Frame, Theme};

use super::{EditorOutcome, Nav, Page};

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

/// Assert that `page` answers every standard navigation (see [`Nav`]):
/// `place(page)` reads where it is (a cursor's row, a scroll offset, a
/// page number), painting it first where the page learns its size so. The
/// page holds more than a screen: from the top, a page down moves on, the
/// bottom is further still, a page up comes back from it, and the top is
/// where it started.
pub fn assert_navigates<P: Page + ?Sized>(page: &mut P, place: impl Fn(&mut P) -> usize) {
    let go = |page: &mut P, nav: Nav| {
        assert_ne!(
            page.navigate(nav),
            EditorOutcome::Ignored,
            "{nav:?} ignored"
        );
        place(page)
    };
    let top = go(page, Nav::Top);
    let down = go(page, Nav::PageDown);
    assert!(down > top, "a page down from {top} stayed at {down}");
    let bottom = go(page, Nav::Bottom);
    assert!(
        bottom >= down,
        "the bottom, {bottom}, is above a page down, {down}"
    );
    assert!(bottom > top, "the bottom is the top, {top}");
    let up = go(page, Nav::PageUp);
    assert!(
        up < bottom,
        "a page up from the bottom, {bottom}, stayed at {up}"
    );
    assert_eq!(go(page, Nav::Top), top, "back to the top");
}

/// Assert that `page`, which the test has just searched for `query`, shows
/// that search, counted, the same each time it is asked, as the window
/// asks it each frame; that ending it, as `Esc` does, leaves none shown;
/// and that `step` (the test pressing `n`) shows the same search again.
pub fn assert_shows_search<P: Page + ?Sized>(page: &mut P, query: &str, step: impl Fn(&mut P)) {
    let shown = page
        .shown_search()
        .unwrap_or_else(|| panic!("no search shown for {query:?}"));
    assert_eq!(shown.query, query, "the search shown");
    assert!(shown.total > 0, "{query:?} counted no matches");
    assert_eq!(
        page.shown_search(),
        Some(shown),
        "asking again changes nothing"
    );
    page.end_search();
    assert_eq!(page.shown_search(), None, "an ended search is still shown");
    step(page);
    let again = page.shown_search().map(|shown| shown.query);
    assert_eq!(
        again.as_deref(),
        Some(query),
        "n shows the same search again"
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
