//! What the tests of the pages misty draws as views share: drawing a page
//! over a window, finding where a control of it was drawn, clicking there,
//! and clicking there.

use misty::testing::{TestWindow, access_tree};
use misty::{ButtonInput, Frame, Input, Point, PointerButton, Theme};

use winter_model::editor::{EditorOutcome, Page};

/// `page` drawn over the whole of `window`, told first how many text rows
/// and columns the window holds, as the window tells a page before each
/// frame.
pub(crate) fn drawn(page: &mut dyn Page, window: &TestWindow) -> Frame {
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

pub(crate) use winter_model::editor::test_support::assert_builds_only_what_shows;

/// Whether `page`, drawn over `window` with something selected, draws its
/// selection the same whether its view has the keyboard or not, which
/// AGENTS.md asks each page with a selection to check is `false`: an
/// unfocused page's selection dims.
pub(crate) fn undimmed(page: &mut dyn Page, window: &TestWindow) -> bool {
    misty::testing::undimmed_selection(&Theme::dark(), |theme| {
        let mut frame = window.frame();
        let bounds = frame.bounds();
        page.draw_view(&mut frame, bounds, theme);
        frame
    })
}

/// The controls of `page` drawn over `window` that the pointer does not
/// light, as AGENTS.md asks each page's test to check.
pub(crate) fn unlit(page: &mut dyn Page, window: &mut TestWindow) -> Vec<String> {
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
pub(crate) fn text_of(frame: &Frame) -> String {
    misty::testing::drawn_text(frame).join("\n")
}

/// The middle of the control screen readers call `name` in `frame`.
pub(crate) fn middle_of(frame: &Frame, name: &str) -> Point {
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
pub(crate) fn click(
    page: &mut dyn Page,
    window: &mut TestWindow,
    point: Point,
) -> (Option<EditorOutcome>, Option<EditorOutcome>) {
    let press = Input::PointerButton(ButtonInput::press(PointerButton::Left, point));
    let release = Input::PointerButton(ButtonInput::release(PointerButton::Left, point));
    let pressed = page.view_input(&press, &mut window.cx());
    (pressed, page.view_input(&release, &mut window.cx()))
}
