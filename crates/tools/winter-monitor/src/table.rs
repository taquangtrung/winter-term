//! The table every list monitor draws: fixed-width cells and the last one
//! taking the room left, a heading cell that sorts on a click, and text cut
//! to fit a cell.

use misty::layout::Align;
use misty::view::{Extent, Space, canvas, column, row, text};
use misty::{Element, Icon, ThemeToken};

// ========================================================================
// Constants
// ========================================================================

/// The mark on text too long for its cell.
const ELLIPSIS: char = '\u{2026}';

/// The text columns an arrow takes beside a name or a heading, and how tall
/// it is, in logical pixels.
pub const ARROW_COLS: usize = 2;
const ARROW_PX: f32 = 14.0;

/// The text columns at each side of a row, inside the mark the cursor's
/// row takes; what lines up with the table's text pads by as much.
pub const ROW_PADDING_COLS: f32 = 1.0;

// ========================================================================
// Functions
// ========================================================================

/// A cell holding `content`: `width` text columns wide and a column more for
/// the gap after it, or the room the others leave.
pub fn cell<'a, A: 'static>(
    content: impl Into<Element<'a, A>>,
    width: Option<usize>,
    right: bool,
) -> Element<'a, A> {
    let shown = match right {
        true => column([content.into()]).align(Align::End),
        false => column([content.into()]).align(Align::Start),
    };
    match width {
        Some(width) => shown.width(Extent::Text((width + 1) as f32)).shrink(0.0),
        None => shown.grow(1.0),
    }
}

/// A row of the table: its cells side by side, a text row tall with the
/// theme's row padding above and below, as the rows of misty's own tables
/// have.
pub fn table_row<A: 'static>(cells: Vec<Element<'_, A>>) -> Element<'_, A> {
    row(cells)
        .gap(Space::Text(0.0))
        .align(Align::Start)
        .padding(ROW_PADDING_COLS, 0.0)
        .row_padding()
}

/// `parts` side by side with no gap, on one line.
pub fn row_of_parts<'a, A: 'static, const N: usize>(parts: [Element<'a, A>; N]) -> Element<'a, A> {
    row(parts).gap(Space::Text(0.0)).align(Align::Center)
}

/// `icon` as an arrow beside a name or a heading, in `color`.
pub fn arrow<'a, A: 'static>(icon: Icon, color: ThemeToken) -> Element<'a, A> {
    Element::from(canvas(move |frame, area, theme| {
        frame.draw_icon(icon, area, theme, theme.color(color));
    }))
    .width(Extent::Text(ARROW_COLS as f32))
    .height(Extent::Px(ARROW_PX))
}

/// A column heading, `label` after `sorted`'s arrow where the table is sorted
/// by it, saying `about` and sorting by it on a click through `sort`.
pub fn heading<'a, A: 'static>(
    label: &str,
    about: &str,
    sorted: Option<Icon>,
    width: Option<usize>,
    right: bool,
    sort: impl Fn(&mut A) + 'static,
) -> Element<'a, A> {
    let shown: Element<'a, A> = match sorted {
        Some(icon) => row_of_parts([
            arrow(icon, ThemeToken::Accent),
            text(label.to_string()).color(ThemeToken::Accent).into(),
        ])
        // The cell's whole width, as plain words take, so the heading starts
        // where its column does.
        .width(Extent::Fraction(1.0)),
        None => text(label.to_string()).muted().into(),
    };
    cell(shown, width, right)
        .tooltip(format!("{about}; click to sort by it"))
        .on_press(move |editor: &mut A, _| sort(editor))
}

/// A table row the cursor is on, marked, or another, lit under the pointer.
pub fn marked<A: 'static>(line: Element<'_, A>, selected: bool) -> Element<'_, A> {
    let line = line.role(misty::Role::Item);
    match selected {
        true => line
            .background(ThemeToken::CursorLine)
            .border(ThemeToken::Accent)
            .corners(misty::view::Corners::Control),
        false => line,
    }
}

/// `text` cut to `width` cells, with a mark where it was cut.
pub fn fit(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    match width {
        0 => String::new(),
        _ => format!("{kept}{ELLIPSIS}"),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_text_too_long_for_its_cell_is_cut_with_a_mark() {
        assert_eq!(fit("firefox", 7), "firefox");
        assert_eq!(fit("firefox-bin", 7), "firefo\u{2026}");
        assert_eq!(fit("firefox", 0), "");
    }
}
