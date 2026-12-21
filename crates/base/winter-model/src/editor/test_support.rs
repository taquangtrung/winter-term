//! What the tests of pages drawn by misty share: that a page over a list
//! builds only the rows that show, as AGENTS.md asks of every list that
//! grows with what its page reads; drawing a page over a window, finding
//! where a control of it was drawn, and clicking there.

use misty::testing::{TestWindow, access_tree};
use misty::{ButtonInput, Frame, Input, Point, PointerButton, Theme};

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

// ========================================================================
// Drawing and clicking
// ========================================================================

/// `page` drawn over the whole of `window`, told first how many text rows
/// and columns the window holds, as the window tells a page before each
/// frame.
pub fn drawn(page: &mut dyn Page, window: &TestWindow) -> Frame {
    let mut frame = window.frame();
    let bounds = frame.bounds();
    let cell = frame.cell_metrics();
    let rows = (bounds.height / cell.height) as usize;
    let cols = (bounds.width / cell.width) as usize;
    page.content(rows, cols, false);
    page.draw_view(&mut frame, bounds, &Theme::dark());
    // An element that scrolls itself inside a scrolling page has no height
    // to fill: every page drawn here is checked for one.
    let nested = misty::testing::nested_scrolls(&frame);
    assert!(
        nested.is_empty(),
        "scrolls inside a scrolling page: {nested:?}"
    );
    frame
}

/// Whether `page`, drawn over `window` with something selected, draws its
/// selection the same whether its view has the keyboard or not, which
/// AGENTS.md asks each page with a selection to check is `false`: an
/// unfocused page's selection dims.
pub fn undimmed(page: &mut dyn Page, window: &TestWindow) -> bool {
    misty::testing::undimmed_selection(&Theme::dark(), |theme| {
        let mut frame = window.frame();
        let bounds = frame.bounds();
        page.draw_view(&mut frame, bounds, theme);
        frame
    })
}

/// The controls of `page` drawn over `window` that the pointer does not
/// light, as AGENTS.md asks each page's test to check.
pub fn unlit(page: &mut dyn Page, window: &mut TestWindow) -> Vec<String> {
    let mut state = (page, window);
    misty::testing::unlit_controls(
        &mut state,
        |(page, window), input| {
            page.view_input(input, &mut window.cx());
        },
        |(page, window)| drawn(&mut **page, window),
    )
}

/// The text `frame` holds, in drawing order, one line a run.
pub fn text_of(frame: &Frame) -> String {
    misty::testing::drawn_text(frame).join("\n")
}

/// The middle of the control screen readers call `name` in `frame`.
pub fn middle_of(frame: &Frame, name: &str) -> Point {
    let tree = access_tree(frame, "page");
    let bounds = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(name))
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("{name:?} is drawn"));
    Point::new(
        ((bounds.x0 + bounds.x1) / 2.0) as f32,
        ((bounds.y0 + bounds.y1) / 2.0) as f32,
    )
}

/// A left click at `point` on `page`: what the press and then the release
/// came to.
pub fn click(
    page: &mut dyn Page,
    window: &mut TestWindow,
    point: Point,
) -> (Option<EditorOutcome>, Option<EditorOutcome>) {
    let press = Input::PointerButton(ButtonInput::press(PointerButton::Left, point));
    let release = Input::PointerButton(ButtonInput::release(PointerButton::Left, point));
    let pressed = page.view_input(&press, &mut window.cx());
    (pressed, page.view_input(&release, &mut window.cx()))
}

/// Assert that `page` catches up once shown again with what `change` did
/// while it was out of sight, as AGENTS.md asks of every page that watches:
/// it is shown, hidden, changed under, and shown again, and `caught_up` is
/// handed what being shown again asked of the window, to say whether the
/// change is read or asked for.
pub fn assert_catches_up_when_shown<P: Page + ?Sized>(
    page: &mut P,
    change: impl FnOnce(),
    caught_up: impl FnOnce(&mut P, EditorOutcome) -> bool,
) {
    let _ = page.on_shown();
    page.on_hidden();
    change();
    let outcome = page.on_shown();
    assert!(
        caught_up(page, outcome),
        "shown again, the page reads what changed out of sight"
    );
}

/// Assert that every command the page `page()` lists in the palette runs:
/// each is run by its id in a page made afresh, and a page that answers
/// "no such command" (`None`) for one fails. A palette row whose entry was
/// renamed, or that the page never wired up, would otherwise do nothing
/// when chosen.
pub fn assert_palette_commands_run<P: Page>(page: impl Fn() -> P) {
    let listed = page().palette_commands();
    assert!(!listed.is_empty(), "the page lists commands to check");
    for command in listed {
        assert!(
            page().run_command(command.id).is_some(),
            "the palette's `{}` ({}) runs",
            command.id,
            command.title
        );
    }
}
