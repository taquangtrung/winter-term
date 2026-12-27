//! The find card: misty's [`FindCard`], the line a search is typed on, hung
//! from the top-right corner of the pane being searched, the way an
//! editor's find widget is, saying which match the search is on of how
//! many as the query is typed, as the status bar does.

use std::cell::RefCell;
use std::rc::Rc;

use misty::view::{Overlay as Layer, held, overlay};
use misty::widgets::FindCard;
use misty::{Element, FocusId, Frame, Rect};

use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers know the find card as.
const FIND_ID: FocusId = FocusId::new("winter.find");

// ========================================================================
// Data Structures
// ========================================================================

/// The find card while a search is typed: misty's card, which the window's
/// view tree draws and hands the pointer, and the pane it hangs over.
pub(in crate::window) struct ShownFind {
    /// The card, shared with the window's tree.
    card: Rc<RefCell<FindCard>>,
    /// The pane being searched, down to the window's foot.
    pane: Rect,
}

// ========================================================================
// App: the find card on the window's tree
// ========================================================================

impl App {
    /// Hand the find card what the last frame worked out, before the
    /// window's tree draws it in `frame`, or put it away when no search is
    /// typed.
    pub(in crate::window) fn dress_find(&mut self, frame: &Frame) {
        let Some(view) = &self.parts.last_frame.find else {
            self.parts.find_card = None;
            return;
        };
        let (x, y, width) = view.pane;
        let pane = Rect::new(x, y, width, frame.bounds().height - y);
        let shown = self.parts.find_card.get_or_insert_with(|| ShownFind {
            card: Rc::new(RefCell::new(FindCard::default())),
            pane,
        });
        shown.pane = pane;
        let mut card = shown.card.borrow_mut();
        card.set_query(&view.label, &view.query, view.caret, view.caret_visible);
        card.set_count(view.count.as_deref());
    }

    /// The find card as a layer of the window's tree over the pane being
    /// searched, hung from its top right corner. Not modal: it takes only a
    /// press on the card, and the keys go on to the search.
    pub(in crate::window) fn find_layer(&self) -> Option<Layer<'_, App>> {
        let shown = self.parts.find_card.as_ref()?;
        let card =
            held(&shown.card).access(|card: &FindCard, frame, _| card.access(frame, FIND_ID));
        Some(overlay(Element::from(card)).over_rect(shown.pane))
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::Point;
    use misty::testing::TestWindow;

    use super::*;
    use crate::render::FindView;
    use crate::window::frame::view_tree::test_support::{click, press};

    #[test]
    fn test_the_find_card_takes_a_press_on_it_and_leaves_the_rest_to_the_window() {
        let mut app = App::new();
        let mut window = TestWindow::new(1000, 700);
        app.parts.last_frame.find = Some(FindView {
            caret: 2,
            caret_visible: true,
            count: Some("1/3".to_string()),
            label: "/".to_string(),
            // Clear of the edges a window-less app resizes by.
            pane: (0.0, 40.0, 600.0),
            query: "ab".to_string(),
        });
        app.dress_find(&window.frame());
        crate::window::frame::view_tree::test_support::draw(&mut app, &window);
        let card = app
            .parts
            .find_card
            .as_ref()
            .and_then(|shown| shown.card.borrow().rect())
            .expect("the tree drew the card");
        assert!(card.x > 250.0, "hung from the pane's right: {card:?}");
        let on = Point::new(card.x + card.width / 2.0, card.y + card.height / 2.0);
        assert!(click(&mut app, &mut window, on), "the card's press");
        let beside = Point::new(card.x / 2.0, card.y + card.height / 2.0);
        assert!(!click(&mut app, &mut window, beside), "the pane's press");
        assert!(!press(&mut app, &mut window, &["a"]), "the search's key");
    }
}
