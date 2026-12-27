//! The popups an editor opens over its pane, drawn by misty: the completion
//! list under the word being completed, the info card over the word it is
//! about, and the drop list under a toolbar button. The frame works out what
//! each shows and where; misty draws them over the window.

use crate::render::{CompletionView, DropListView, InfoView};
use misty::view::{Overlay as Layer, canvas, overlay};
use misty::widgets::{CompletionList, CompletionRow, DropList, DropRow, InfoCard};
use misty::{Element, Frame, LabelFont, Rect, StyledText, TextColor, Theme, Widget};

use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers call the panes' popups.
const POPUPS_NAME: &str = "Pane Popups";

/// The cells one level of a drop list's indent takes, as misty indents.
const INDENT_CELLS: usize = 2;

// ========================================================================
// Data Structures
// ========================================================================

/// One pane's popups, as the last frame worked them out.
#[derive(Clone, Debug, Default)]
pub(in crate::window) struct PanePopups {
    /// The completion list, in the pane the keys go to.
    pub(in crate::window) completion: Option<CompletionView>,
    /// The drop list.
    pub(in crate::window) drop_list: Option<DropListView>,
    /// The info card.
    pub(in crate::window) info: Option<InfoView>,
}

// ========================================================================
// App: the popups misty draws
// ========================================================================

impl App {
    /// Each pane's popups as a layer of the window's tree, under the
    /// Floating Terminal, which covers them. They only paint.
    pub(in crate::window) fn pane_popups_layer(&self) -> Option<Layer<'_, App>> {
        if self.parts.last_frame.pane_popups.is_empty() {
            return None;
        }
        let popups =
            canvas(|frame, _, theme| self.draw_pane_popups(frame, theme)).name(POPUPS_NAME);
        Some(overlay(Element::from(popups)))
    }

    /// Draw each pane's popups over `frame` in `theme`.
    fn draw_pane_popups(&self, frame: &mut Frame, theme: &Theme) {
        let bounds = frame.bounds();
        for popups in &self.parts.last_frame.pane_popups {
            if let Some(view) = &popups.drop_list {
                let (left, top) = view.origin;
                let (cell_width, cell_height) = view.cell;
                let area = Rect::new(
                    left,
                    top,
                    view.cols as f32 * cell_width,
                    view.rows.len() as f32 * cell_height,
                );
                let mut list = DropList::new(view.rows.iter().map(drop_row).collect());
                list.set_selected(view.selected);
                list.draw(frame, area, theme);
            }
            if let Some(view) = &popups.info {
                // A card in syntax colors is code, on the cell grid.
                let (lines, font) = match view.spans.is_empty() {
                    true => (
                        view.text.lines().map(plain_line).collect(),
                        LabelFont::Proportional,
                    ),
                    false => (view.spans.clone(), LabelFont::Cells),
                };
                let mut card = InfoCard::new(lines, anchor(view.anchor));
                if let Some(footer) = &view.footer {
                    card = card.with_footer(footer.as_str());
                }
                frame.with_label_font(font, |frame| card.draw(frame, bounds, theme));
            }
            if let Some(view) = &popups.completion {
                let rows = view.rows.iter().map(completion_row).collect();
                let mut list = CompletionList::new(rows, anchor(view.anchor));
                list.set_selected(Some(view.selected));
                // Completions are code, on the cell grid.
                frame.with_label_font(LabelFont::Cells, |frame| list.draw(frame, bounds, theme));
            }
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Misty's anchor for Winter's `(x, y, height)` cell box: a cell there.
fn anchor((x, y, height): (f32, f32, f32)) -> Rect {
    Rect::new(x, y, 1.0, height)
}

/// Misty's completion row for Winter's.
fn completion_row(row: &crate::render::CompletionRow) -> CompletionRow {
    let mut built = CompletionRow::new(row.label.clone());
    if let Some(detail) = &row.detail {
        built = built.with_detail(detail.clone());
    }
    if row.kind != ' ' {
        built = built.with_kind(row.kind);
    }
    if !row.source.is_empty() {
        built = built.with_source(row.source.clone());
    }
    built
}

/// Misty's drop list row for Winter's: its indent from where its fold mark
/// sits.
fn drop_row(row: &crate::render::DropListRow) -> DropRow {
    let mut shown = DropRow::new(row.label.as_str()).with_depth(row.mark_col / INDENT_CELLS);
    if let Some(open) = row.fold {
        shown = shown.with_fold(open);
    }
    if !row.note.is_empty() {
        shown = shown.with_note(row.note.as_str());
    }
    match row.dim {
        true => shown.dimmed(),
        false => shown,
    }
}

/// A line of an info card in the foreground color.
fn plain_line(line: &str) -> StyledText {
    StyledText::plain(line, TextColor::Token(misty::ThemeToken::Foreground))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_the_tree_draws_a_pane_s_info_card() {
        let mut app = App::new();
        let window = misty::testing::TestWindow::new(1000, 700);
        let info = InfoView {
            anchor: (200.0, 300.0, 20.0),
            footer: Some("rust-analyzer".to_string()),
            spans: Vec::new(),
            text: "fn main()".to_string(),
        };
        app.parts.last_frame.pane_popups = vec![PanePopups {
            info: Some(info),
            ..PanePopups::default()
        }];
        let text = crate::window::frame::view_tree::test_support::draw(&mut app, &window);
        for words in ["fn main()", "rust-analyzer"] {
            assert!(
                text.iter().any(|shown| shown == words),
                "{words:?} in {text:?}"
            );
        }
    }
}
