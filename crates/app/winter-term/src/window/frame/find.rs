//! The find card: misty's [`FindCard`], the line a search is typed on, hung
//! from the top-right corner of the pane being searched, the way an
//! editor's find widget is, saying which match the search is on of how
//! many as the query is typed, as the status bar does.

use misty::widgets::FindCard;
use misty::{FocusId, Frame, Point, Rect, Widget};

use crate::window::App;
use crate::window::appearance::ui_theme;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers know the find card as.
const FIND_ID: FocusId = FocusId::new("winter.find");

// ========================================================================
// App: the find card misty draws
// ========================================================================

impl App {
    /// Draw the find card the last frame worked out over `frame`, keeping
    /// it for the pointer, or put it away when no search is typed.
    pub(in crate::window) fn draw_find(&mut self, frame: &mut Frame) {
        let Some(view) = &self.parts.drawn_find else {
            self.parts.find_card = None;
            return;
        };
        let theme = ui_theme(self.renderer.as_ref());
        let (x, y, width) = view.pane;
        let pane = Rect::new(x, y, width, frame.bounds().height);
        let card = self.parts.find_card.get_or_insert_with(FindCard::default);
        card.set_query(&view.label, &view.query, view.caret, view.caret_visible);
        card.set_count(view.count.as_deref());
        card.draw(frame, pane, theme);
        card.access(frame, FIND_ID);
    }

    /// Whether `(x, y)` is on the find card as last drawn.
    pub(in crate::window) fn find_card_at(&self, x: f32, y: f32) -> bool {
        self.parts
            .find_card
            .as_ref()
            .is_some_and(|card| card.contains(Point::new(x, y)))
    }
}
