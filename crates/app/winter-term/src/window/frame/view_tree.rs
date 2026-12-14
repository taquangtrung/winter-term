//! The window's own view tree, drawn over the panes: the popups misty lays
//! out, draws, and puts away as overlays of what they belong to, built
//! afresh from the window's state for each frame and input. See
//! `docs/design/window-view-tree.md`: the dialogs are the first popups on
//! it, a question's field among them.

use std::time::Instant;

use misty::view::{Overlay as Layer, canvas, column, confirm, dialog, overlay};
use misty::{
    CursorIcon, Element, EventCx, FocusId, Frame, HostedView, Input, Point, Rect, ViewHost,
};
use winter_field::winter_key;
use winter_model::editor::PromptMode;
use winter_model::input::{Key, KeyCode};
use winter_model::view::FieldView;

use crate::render::InputView;
use crate::window::appearance::ui_theme;
use crate::window::editor::prompt::{is_answer_key, recall_step};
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

/// What screen readers call the window outline's layer.
const OUTLINE_NAME: &str = "Window Outline";

// ========================================================================
// HostedView Implementations
// ========================================================================

impl HostedView for App {
    /// Nothing of its own over the panes, which the window still draws by
    /// hand, and a layer for each popup up.
    fn view(&self) -> Element<'_, Self> {
        let mut root = column(Vec::new());
        if let Some(panes) = self.panes_layer() {
            root = root.overlay(panes);
        }
        if let Some(texts) = self.text_editors_layer() {
            root = root.overlay(texts);
        }
        if let Some(bars) = self.toolbars_layer() {
            root = root.overlay(bars);
        }
        // Before the strips, whose active tab's accent rises over its
        // bottom border.
        if let Some(bar) = self.title_bar_layer() {
            root = root.overlay(bar);
        }
        if let Some(strips) = self.strips_layer() {
            root = root.overlay(strips);
        }
        if let Some(pages) = self.page_views_layer() {
            root = root.overlay(pages);
        }
        if let Some(bar) = self.status_bar_layer() {
            root = root.overlay(bar);
        }
        // After the pages and the status bar, whose own edges would cover
        // the focused pane's bottom border.
        if let Some(lines) = self.separators_layer() {
            root = root.overlay(lines);
        }
        if let Some(card) = self.token_card_layer() {
            root = root.overlay(card);
        }
        if let Some(find) = self.find_layer() {
            root = root.overlay(find);
        }
        if let Some(popups) = self.pane_popups_layer() {
            root = root.overlay(popups);
        }
        if let Some(floating) = self.floating_terminal_layer() {
            root = root.overlay(floating);
        }
        if let Some(hint) = self.key_hint_layer() {
            root = root.overlay(hint);
        }
        if let Some(menu) = self.action_menu_layer() {
            root = root.overlay(menu);
        }
        if self.shows_cards() {
            root = root.overlay(self.cards_layer());
        }
        if let Some(layer) = self.tree_layer() {
            root = root.overlay(layer);
        }
        if let Some(menus) = self.menus_layer() {
            root = root.overlay(menus);
        }
        root = root.overlay(self.tooltip_layer());
        match self.window_outline_layer() {
            Some(outline) => root.overlay(outline),
            None => root,
        }
    }

    /// A key a dialog's field left: Enter answers it, and Up and Down
    /// (`C-p`, `C-n`) walk back through a question's earlier answers. Every
    /// key is the dialog's while it is up, so none reaches the window's
    /// chords.
    fn key(&mut self, key: misty::Key, _cx: &mut EventCx<'_>) -> bool {
        if self.takes_every_key() {
            return true;
        }
        if self.tree_dialog().is_none_or(|view| view.field.is_none()) {
            return false;
        }
        let key = winter_key(key);
        if key.as_ref().is_some_and(is_answer_key) {
            self.answer_field(true);
        } else if let Some(older) = key.as_ref().and_then(recall_step) {
            self.recall_prompt_answer(older);
            self.sync_tree_dialog();
        }
        true
    }
}

// ========================================================================
// App: the window's view tree
// ========================================================================

impl App {
    /// The window's own outline over everything, as the tree's last layer,
    /// when the system draws no frame for it.
    fn window_outline_layer(&self) -> Option<Layer<'_, App>> {
        let renderer = self
            .renderer
            .as_ref()
            .filter(|renderer| !renderer.is_decorated())?;
        let border = renderer.theme().window_border;
        let color = misty::Rgb::new(border.r, border.g, border.b);
        let outline =
            canvas(move |frame, _, _| frame.draw_window_outline(color)).name(OUTLINE_NAME);
        Some(overlay(Element::from(outline)))
    }

    /// The dialog up that the tree shows.
    fn tree_dialog(&self) -> Option<&InputView> {
        self.parts.drawn_dialog.as_ref()
    }

    /// The popup up that the tree shows, as a layer over the window: the
    /// gallery, or a dialog on the card that asked; `None` while none is.
    /// A popup moved onto the tree is one more kind here.
    fn tree_layer(&self) -> Option<Layer<'_, App>> {
        if let Some(overview) = self.parts.overview() {
            return Some(overview.layer());
        }
        if let Some(open) = self.parts.date_picker() {
            return Some(open.layer());
        }
        if let Some(picker) = self.picker_layer() {
            return Some(picker);
        }
        let view = self.tree_dialog()?;
        let card = self.parts.tree_dialog_card;
        Some(match &view.field {
            Some(field) => field_layer(view, field, card),
            None => dialog_layer(view, card),
        })
    }

    /// Hand the parts the window keeps itself (its bars, strips, and
    /// popups) what the last frame worked out, before the tree draws them
    /// in `frame`.
    pub(in crate::window) fn dress_tree(&mut self, frame: &Frame) {
        self.sync_strips();
        self.sync_spinners();
        self.sync_toolbar_icons();
        self.sync_title_bar();
        self.sync_tooltip(frame.cell_metrics().height);
        self.sync_floating_strip();
        self.dress_picker(frame);
        self.dress_find(frame);
        self.dress_key_hint();
        self.dress_action_menu();
    }

    /// Whether the tree shows a modal popup, which takes the input first.
    fn shows_popup(&self) -> bool {
        self.key_hint_shown() || self.action_menu_shown() || self.shows_tree_popup()
    }

    /// Whether the tree shows a popup of [`App::tree_layer`].
    fn shows_tree_popup(&self) -> bool {
        self.parts.overview().is_some()
            || self.parts.date_picker().is_some()
            || self.parts.quick_cell().is_some()
            || self.tree_dialog().is_some()
    }

    /// Whether the popup up takes every key, leaving none for the window's
    /// dialog keys: the gallery and the date picker do.
    fn takes_every_key(&self) -> bool {
        self.parts.overview().is_some() || self.parts.date_picker().is_some()
    }

    /// Whether the keys skip the tree, going on to the window's keymap: but
    /// for the gallery, the date picker, and a dialog, which take them, a
    /// popup up (a picker, the key hint, the action menu, the find card)
    /// leaves its keys to the window, which reads them for it.
    fn keys_go_to_window(&self) -> bool {
        !self.takes_every_key() && self.tree_dialog().is_none()
    }

    /// Read the dialog up from the overlay again, as the window's state now
    /// says it: a key may have opened or answered one since the last frame,
    /// or typed into it. Where it opens stays as the last frame placed it.
    fn sync_tree_dialog(&mut self) {
        self.parts.drawn_dialog = self.input_view();
        if self.parts.drawn_dialog.is_none() {
            self.parts.tree_dialog_card = None;
        }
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
            Some(Overlay::Password(input)) => text.clone_into(&mut input.text),
            Some(Overlay::Secret(input)) => text.clone_into(&mut input.text),
            Some(Overlay::ThemeName(name)) => text.clone_into(name),
            _ => return,
        }
        self.sync_tree_dialog();
        self.dirty = true;
    }

    /// Close the dialog whose field is up, answering it with what is typed
    /// where `submitted` (Enter, OK), else withdrawing it (Esc, `C-g`,
    /// Cancel).
    fn answer_field(&mut self, submitted: bool) {
        self.dirty = true;
        if let Some(Overlay::EditorPrompt(prompt)) = &self.parts.overlay {
            let answer = submitted.then(|| prompt.field.text());
            self.answer_prompt(answer);
            self.sync_tree_dialog();
            return;
        }
        let answered = self.parts.overlay.take_if(|overlay| {
            matches!(
                overlay,
                Overlay::Password(_) | Overlay::Secret(_) | Overlay::ThemeName(_)
            )
        });
        match (answered, submitted) {
            (Some(Overlay::Password(input)), true) => self.answer_password(input),
            (Some(Overlay::Secret(input)), true) => self.answer_secret(input),
            (Some(Overlay::ThemeName(name)), true) => self.create_named_theme(&name),
            _ => {}
        }
        self.sync_tree_dialog();
    }

    /// The pointer's shape at `point` over the tree's popups: the text beam
    /// over a field, the arrow over the rest of a dialog; `None` where the
    /// tree shows nothing.
    pub(in crate::window) fn view_tree_cursor(&self, point: Point) -> Option<CursorIcon> {
        if !self.shows_popup() {
            return None;
        }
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
        self.sync_tree_dialog();
        // The find card and the notifier's cards are not modal: they take a
        // press on them, and leave the rest to the window.
        let modal_up = self.shows_popup();
        if !modal_up && self.parts.find_card.is_none() && !self.shows_cards() {
            return false;
        }
        // A picker's, the key hint's, and the action menu's keys are the
        // window's: its chords first, then theirs, as a key no popup takes
        // goes.
        if matches!(input, Input::Key(_) | Input::KeyReleased(_)) && self.keys_go_to_window() {
            return false;
        }
        // A popup up is modal: the pointer is its everywhere, and the
        // gallery's and the date picker's keys are theirs too. A key a
        // dialog or a picker left goes on to the window's keys for it.
        let modal = modal_up && (!matches!(input, Input::Key(_)) || self.takes_every_key());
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
        for copied in cx.clipboard().take_copied() {
            self.input.remember_copy(&copied);
        }
        self.dirty |= used;
        used || modal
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
/// buttons of its own, placed as [`dialog_layer`] places a dialog. Esc and
/// `C-g` withdraw it; the keys it leaves go to the window's
/// [`HostedView::key`].
fn field_layer<'a>(
    view: &'a InputView,
    field: &'a FieldView,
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
            .button(CANCEL_LABEL, |app: &mut App| app.answer_field(false))
            .primary(OK_LABEL, |app: &mut App| app.answer_field(true)),
        false => buttons_of(view, asking),
    };
    let asking = asking.on_close(|app: &mut App| app.answer_field(false));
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
    use misty::testing::TestWindow;
    use misty::{ButtonInput, Input, Point, PointerButton};

    use crate::window::App;

    /// Work out `app`'s dialog and draw its tree into `window`'s frame, as a
    /// frame does; the words drawn.
    pub(in crate::window) fn draw(app: &mut App, window: &TestWindow) -> Vec<String> {
        app.parts.drawn_dialog = app.input_view();
        let mut frame = window.frame();
        app.dress_tree(&frame);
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

    /// Click `app`'s tree at `point`, drawing a frame first as the window
    /// does; whether the tree took the press.
    pub(in crate::window) fn click(app: &mut App, window: &mut TestWindow, point: Point) -> bool {
        draw(app, window);
        app.offer_to_view_tree(&Input::PointerMoved(point), &mut window.cx());
        let press = ButtonInput::press(PointerButton::Left, point);
        let used = app.offer_to_view_tree(&Input::PointerButton(press), &mut window.cx());
        let release = ButtonInput::release(PointerButton::Left, point);
        app.offer_to_view_tree(&Input::PointerButton(release), &mut window.cx());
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
        app.open_overlay(Overlay::ThemeName(String::new()));
        test_support::type_text(&mut app, &mut window, "dusk two");
        test_support::press(&mut app, &mut window, &["M-b", "M-u"]);
        let typed = app.parts.theme_name_input();
        assert_eq!(typed, Some("dusk TWO"));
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
                text: String::new(),
                then: crate::window::input::overlay::RootTarget::Browse("/".into()),
            },
        ));
        test_support::type_text(&mut app, &mut window, "hunter2");
        let typed = app.parts.password_input().map(|input| input.text.as_str());
        assert_eq!(typed, Some("hunter2"));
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
