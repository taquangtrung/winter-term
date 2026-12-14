//! The window's own view tree, drawn over the panes: the popups misty lays
//! out, draws, and puts away as overlays of what they belong to, built
//! afresh from the window's state for each frame and input. See
//! `docs/design/window-view-tree.md`; the dialogs without a field come first.

use std::time::Instant;

use misty::view::{Overlay, column, confirm, dialog};
use misty::{Element, EventCx, FocusId, Frame, HostedView, Input, Rect, ViewHost};
use winter_model::input::{Key, KeyCode};

use crate::render::InputView;
use crate::window::App;
use crate::window::appearance::ui_theme;
use crate::window::frame::dialog::{
    REPORT_WIDTH, body_of, card_of, severity_of, single_letter, title_of,
};

// ========================================================================
// Constants
// ========================================================================

/// The id the window's tree makes its ids under.
const TREE_ID: &str = "winter.window";

// ========================================================================
// HostedView Implementations
// ========================================================================

impl HostedView for App {
    /// Nothing of its own over the panes, which the window still draws by
    /// hand, and a layer for each popup up.
    fn view(&self) -> Element<'_, Self> {
        let root = column(Vec::new());
        match self.tree_dialog() {
            Some(view) => root.overlay(dialog_layer(view, self.parts.tree_dialog_card)),
            None => root,
        }
    }
}

// ========================================================================
// App: the window's view tree
// ========================================================================

impl App {
    /// The dialog up that the tree shows: one with no field to type in.
    fn tree_dialog(&self) -> Option<&InputView> {
        self.parts
            .drawn_dialog
            .as_ref()
            .filter(|view| view.input.is_none())
    }

    /// Draw the window's tree over `frame`.
    pub(in crate::window) fn draw_view_tree(&mut self, frame: &mut Frame) {
        let Some(mut tree) = self.parts.view_tree.take() else {
            return;
        };
        self.parts.tree_dialog_card = self
            .tree_dialog()
            .and_then(|view| card_of(view, frame.cell_metrics()));
        let theme = ui_theme(self.renderer.as_ref()).clone();
        tree.draw_over(self, frame, frame.bounds(), &theme);
        self.parts.view_tree = Some(tree);
    }

    /// When the tree's animations (a button's light fading) next need a
    /// frame; `None` while nothing moves.
    pub(in crate::window) fn view_tree_deadline(
        &mut self,
        cx: &mut EventCx<'_>,
    ) -> Option<Instant> {
        let mut tree = self.parts.view_tree.take()?;
        let deadline = tree.about_to_wait(self, cx);
        self.parts.view_tree = Some(tree);
        deadline
    }

    /// Offer `input` to the window's tree, ahead of the rest of the window
    /// while a popup it shows is up: whether it took it. A press on the
    /// window's edges still resizes the window.
    pub(in crate::window) fn offer_to_view_tree(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        if self.tree_dialog().is_none() {
            return false;
        }
        if let Input::PointerButton(button) = input
            && button.pressed
            && self
                .edge_resize_direction(button.position.x, button.position.y)
                .is_some()
        {
            return false;
        }
        let Some(mut tree) = self.parts.view_tree.take() else {
            return false;
        };
        let used = tree.handle(self, input, cx);
        self.parts.view_tree = Some(tree);
        self.dirty |= used;
        used
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The window's tree, before its first frame.
pub(in crate::window) fn new_view_tree() -> ViewHost<App> {
    ViewHost::new(FocusId::new(TREE_ID))
}

/// The layer showing `view`, a dialog with no field: centred on `card`, the
/// action menu or editor card that asked, else on the window. Its buttons
/// and Esc answer as the overlay's own buttons and Esc do.
fn dialog_layer(view: &InputView, card: Option<Rect>) -> Overlay<'_, App> {
    let asking = match &view.confirmation {
        Some(asked) => confirm(
            asked,
            |app: &mut App| app.click_dialog_button(0),
            |app: &mut App| app.click_dialog_button(1),
        ),
        None => buttons_of(view, dialog(title_of(view), body_of(view))),
    };
    let asking = match view.buttons.iter().position(|button| button.focused) {
        Some(focused) => asking.focus(focused),
        None => asking,
    };
    let layer = Overlay::from(asking);
    match card {
        Some(card) => layer.over_rect(card),
        None => layer,
    }
}

/// `asking` with `view`'s marks and buttons: its kind's sign, its width,
/// and each button, pressed by its letter, answering as a click on it does.
fn buttons_of<'a>(
    view: &'a InputView,
    asking: misty::view::Dialog<'a, App>,
) -> misty::view::Dialog<'a, App> {
    let asking = asking.on_close(|app: &mut App| {
        app.dialog_key(&Key::plain(KeyCode::Escape));
    });
    let asking = match view.kind.and_then(severity_of) {
        Some(severity) => asking.severity(severity),
        None => asking,
    };
    let asking = match view.wide {
        true => asking.width(REPORT_WIDTH),
        false => asking,
    };
    view.buttons
        .iter()
        .enumerate()
        .fold(asking, |asking, (index, button)| {
            let answer = move |app: &mut App| app.click_dialog_button(index);
            let asking = match button.primary {
                true => asking.primary(&button.text, answer),
                false => asking.button(&button.text, answer),
            };
            match button.shortcut.as_deref().and_then(single_letter) {
                Some(letter) => asking.key(letter),
                None => asking,
            }
        })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    use crate::window::editor::notice::HostNotice;
    use misty::testing::{TestWindow, drawn_text};

    /// The window's size, in pixels.
    const SIZE: (u32, u32) = (1000, 700);

    /// `app` with an error posted, its frame worked out and its tree drawn
    /// into `window`'s frame; the words drawn.
    fn erring(app: &mut App, window: &TestWindow) -> Vec<String> {
        app.notify(HostNotice::RootSaveFailed("disk full".to_string()));
        app.parts.drawn_dialog = app.input_view();
        let mut frame = window.frame();
        app.draw_dialog(&mut frame);
        app.draw_view_tree(&mut frame);
        drawn_text(&frame)
    }

    #[test]
    fn test_a_dialog_with_no_field_is_drawn_by_the_window_s_tree() {
        let mut app = App::new();
        let window = TestWindow::new(SIZE.0, SIZE.1);
        let drawn = erring(&mut app, &window);
        assert!(
            drawn.iter().any(|text| text.contains("Error in Sudo")),
            "{drawn:?}"
        );
        assert!(app.parts.dialog.is_none(), "not drawn the old way as well");
    }

    #[test]
    fn test_esc_through_the_window_s_tree_answers_the_dialog() {
        let mut app = App::new();
        let mut window = TestWindow::new(SIZE.0, SIZE.1);
        erring(&mut app, &window);
        let esc = Input::Key(misty::Key::new(misty::KeyCode::Esc, misty::Mods::NONE));
        assert!(app.offer_to_view_tree(&esc, &mut window.cx()));
        assert!(app.parts.error_dialog().is_none(), "Esc pressed its OK");
    }
}
