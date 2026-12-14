//! The window's own view tree, drawn over the panes: the popups misty lays
//! out, draws, and puts away as overlays of what they belong to, built
//! afresh from the window's state for each frame and input. See
//! `docs/design/window-view-tree.md`: the dialogs are the first popups on
//! it, a question's field among them.

use std::time::Instant;

use misty::view::{Overlay as Layer, column, confirm, dialog};
use misty::{
    CursorIcon, Element, EventCx, FocusId, Frame, HostedView, Input, Point, Rect, ViewHost,
};
use winter_field::winter_key;
use winter_model::editor::PromptMode;
use winter_model::input::{Key, KeyCode};

use crate::render::InputView;
use crate::window::appearance::ui_theme;
use crate::window::frame::dialog::{
    REPORT_WIDTH, body_of, card_of, severity_of, single_letter, title_of,
};
use crate::window::{App, Overlay};

// ========================================================================
// Constants
// ========================================================================

/// The id the window's tree makes its ids under.
const TREE_ID: &str = "winter.window";

/// What a question's button that answers it says.
const OK_LABEL: &str = "OK";

/// What a question's button that cancels it says.
const CANCEL_LABEL: &str = "Cancel";

// ========================================================================
// Data Structures
// ========================================================================

/// The field of the dialog up, as the tree last read it from the overlay.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::window) struct TreeField {
    /// Whether it shows dots for what is typed, for a password.
    pub(in crate::window) masked: bool,
    /// What is typed.
    pub(in crate::window) text: String,
}

// ========================================================================
// HostedView Implementations
// ========================================================================

impl HostedView for App {
    /// Nothing of its own over the panes, which the window still draws by
    /// hand, and a layer for each popup up.
    fn view(&self) -> Element<'_, Self> {
        let root = column(Vec::new());
        let Some(view) = self.tree_dialog() else {
            return root;
        };
        let card = self.parts.tree_dialog_card;
        match &self.parts.tree_field {
            Some(field) => root.overlay(field_layer(view, field, card)),
            None => root.overlay(dialog_layer(view, card)),
        }
    }

    /// A key a question's dialog left: Enter answers it, and Up and Down
    /// (`C-p`, `C-n`) walk back through its earlier answers. Every key is
    /// the dialog's while it is up, so none reaches the window's chords.
    fn key(&mut self, key: misty::Key, _cx: &mut EventCx<'_>) -> bool {
        if self.parts.tree_field.is_none() {
            return false;
        }
        if let Some(key) = winter_key(key) {
            self.dialog_key(&key);
            self.read_tree_field();
        }
        true
    }
}

// ========================================================================
// App: the window's view tree
// ========================================================================

impl App {
    /// The dialog up that the tree shows.
    fn tree_dialog(&self) -> Option<&InputView> {
        self.parts.drawn_dialog.as_ref()
    }

    /// Read the field of the dialog up from its overlay, for the tree to
    /// show and edit.
    fn read_tree_field(&mut self) {
        let (text, masked) = match &self.parts.overlay {
            Some(Overlay::EditorPrompt(prompt)) => match prompt.request.mode {
                PromptMode::QueryReplace | PromptMode::Search { .. } => {
                    self.parts.tree_field = None;
                    return;
                }
                PromptMode::Secret => (prompt.field.text(), true),
                PromptMode::Text => (prompt.field.text(), false),
            },
            Some(Overlay::Password(input)) => (input.field.text(), true),
            Some(Overlay::Secret(input)) => (input.field.text(), true),
            Some(Overlay::ThemeName(field)) => (field.text(), false),
            _ => {
                self.parts.tree_field = None;
                return;
            }
        };
        self.parts.tree_field = Some(TreeField { masked, text });
    }

    /// Put `text`, typed into the dialog's field, into the overlay it
    /// answers, a question's typing going on to its editor once it pauses.
    fn type_into_dialog(&mut self, text: &str) {
        match &mut self.parts.overlay {
            Some(Overlay::EditorPrompt(prompt)) => {
                prompt.field.set_text(text);
                let tab = prompt.tab;
                if prompt.request.mode == PromptMode::Text {
                    self.host.debounce_prompt_input(tab);
                }
            }
            Some(Overlay::Password(input)) => input.field.set_text(text),
            Some(Overlay::Secret(input)) => input.field.set_text(text),
            Some(Overlay::ThemeName(field)) => field.set_text(text),
            _ => return,
        }
        self.read_tree_field();
        self.dirty = true;
    }

    /// Answer the dialog up as `key` pressed in it would: Enter its OK,
    /// Esc its Cancel.
    fn answer_dialog_by(&mut self, key: KeyCode) {
        self.dialog_key(&Key::plain(key));
        self.read_tree_field();
    }

    /// The pointer's shape at `point` over the tree's popups: the text beam
    /// over a field, the arrow over the rest of a dialog; `None` where the
    /// tree shows nothing.
    pub(in crate::window) fn view_tree_cursor(&self, point: Point) -> Option<CursorIcon> {
        self.tree_dialog()?;
        let shape = self.parts.view_tree.as_ref()?.cursor_at(point);
        Some(shape.unwrap_or(CursorIcon::Default))
    }

    /// Draw the window's tree over `frame`.
    pub(in crate::window) fn draw_view_tree(&mut self, frame: &mut Frame) {
        let Some(mut tree) = self.parts.view_tree.take() else {
            return;
        };
        self.parts.tree_dialog_card = self
            .tree_dialog()
            .and_then(|view| card_of(view, frame.cell_metrics()));
        self.read_tree_field();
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
        self.read_tree_field();
        let used = tree.handle(self, input, cx);
        self.parts.view_tree = Some(tree);
        for copied in cx.clipboard().take_copied() {
            self.input.remember_copy(&copied);
        }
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
fn dialog_layer(view: &InputView, card: Option<Rect>) -> Layer<'_, App> {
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
    let layer = Layer::from(asking);
    match card {
        Some(card) => layer.over_rect(card),
        None => layer,
    }
}

/// The layer showing `view`, a question typed into `field`: its text edited
/// by misty's field, a Cancel and an OK under it when the question has no
/// buttons of its own, placed as [`dialog_layer`] places a dialog. The keys
/// it leaves go to the window's [`HostedView::key`].
fn field_layer<'a>(
    view: &'a InputView,
    field: &'a TreeField,
    card: Option<Rect>,
) -> Layer<'a, App> {
    let asking = dialog(title_of(view), body_of(view)).field(&field.text, |app: &mut App, text| {
        app.type_into_dialog(&text)
    });
    let asking = match field.masked {
        true => asking.masked(),
        false => asking,
    };
    let asking = match view.buttons.is_empty() {
        true => asking
            .on_close(|app: &mut App| app.answer_dialog_by(KeyCode::Escape))
            .button(CANCEL_LABEL, |app: &mut App| {
                app.answer_dialog_by(KeyCode::Escape)
            })
            .primary(OK_LABEL, |app: &mut App| {
                app.answer_dialog_by(KeyCode::Enter)
            }),
        false => buttons_of(view, asking),
    };
    let layer = Layer::from(asking).keys_to_app();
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
// Test Support
// ========================================================================

/// Press keys in the window's tree as a user would, for tests of what it
/// shows.
#[cfg(test)]
pub(in crate::window) mod test_support {
    use misty::Input;
    use misty::testing::TestWindow;

    use crate::window::App;

    /// Work out `app`'s dialog and draw its tree into `window`'s frame, as a
    /// frame does; the words drawn.
    pub(in crate::window) fn draw(app: &mut App, window: &TestWindow) -> Vec<String> {
        app.parts.drawn_dialog = app.input_view();
        let mut frame = window.frame();
        app.draw_view_tree(&mut frame);
        misty::testing::drawn_text(&frame)
    }

    /// Press each of `specs` (`RET`, `C-g`, `a`) in `app`'s tree, drawing a
    /// frame before each as the window does; whether the tree took the last.
    pub(in crate::window) fn press(app: &mut App, window: &mut TestWindow, specs: &[&str]) -> bool {
        let mut used = false;
        for spec in specs {
            draw(app, window);
            let key = misty::parse_key(spec).expect("a valid key");
            used = app.offer_to_view_tree(&Input::Key(key), &mut window.cx());
        }
        used
    }

    /// Type `text` into the field of `app`'s dialog, one key at a time.
    pub(in crate::window) fn type_text(app: &mut App, window: &mut TestWindow, text: &str) {
        for c in text.chars() {
            let spec = match c {
                ' ' => "SPC".to_string(),
                c => c.to_string(),
            };
            press(app, window, &[&spec]);
        }
    }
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

    /// A test window taking the Emacs keys, as Winter's does.
    fn emacs_window() -> TestWindow {
        let mut window = TestWindow::new(SIZE.0, SIZE.1);
        window.set_key_scheme(misty::KeyScheme::VIM_AND_EMACS);
        window
    }

    /// `app` with an error posted, its frame worked out and its tree drawn
    /// into `window`'s frame; the words drawn.
    fn erring(app: &mut App, window: &TestWindow) -> Vec<String> {
        app.notify(HostNotice::RootSaveFailed("disk full".to_string()));
        app.parts.drawn_dialog = app.input_view();
        let mut frame = window.frame();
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
    }

    #[test]
    fn test_a_name_typed_into_the_tree_s_field_reaches_the_overlay_and_c_g_closes_it() {
        let mut app = App::new();
        let mut window = emacs_window();
        app.open_overlay(Overlay::ThemeName(winter_field::Field::line("")));
        test_support::type_text(&mut app, &mut window, "dusk two");
        test_support::press(&mut app, &mut window, &["M-b", "M-u"]);
        let typed = app.parts.theme_name_input().map(winter_field::Field::text);
        assert_eq!(typed.as_deref(), Some("dusk TWO"));
        let drawn = test_support::draw(&mut app, &window);
        assert!(
            drawn.iter().any(|text| text.contains("dusk TWO")),
            "{drawn:?}"
        );
        assert!(
            test_support::press(&mut app, &mut window, &["C-S-t"]),
            "no chord gets past"
        );
        assert!(app.parts.theme_name_input().is_some());
        test_support::press(&mut app, &mut window, &["C-g"]);
        assert!(
            app.parts.theme_name_input().is_none(),
            "C-g cancels as Esc does"
        );
    }

    #[test]
    fn test_a_password_typed_into_the_tree_is_drawn_as_dots() {
        let mut app = App::new();
        let mut window = emacs_window();
        app.open_overlay(Overlay::Password(
            crate::window::input::overlay::PasswordInput {
                field: winter_field::Field::line(""),
                then: crate::window::input::overlay::RootTarget::Browse("/".into()),
            },
        ));
        test_support::type_text(&mut app, &mut window, "hunter2");
        let typed = app.parts.password_input().map(|input| input.field.text());
        assert_eq!(typed.as_deref(), Some("hunter2"));
        let drawn = test_support::draw(&mut app, &window);
        assert!(
            drawn.iter().all(|text| !text.contains("hunter")),
            "{drawn:?}"
        );
        test_support::press(&mut app, &mut window, &["<esc>"]);
        assert!(
            app.parts.password_input().is_none(),
            "Esc cancels, asking sudo nothing"
        );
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
