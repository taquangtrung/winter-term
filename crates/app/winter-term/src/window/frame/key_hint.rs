//! The key-hint dialog: misty's paged popup, the size of a picker, listing
//! the keys that may follow a pending prefix or open an editor's menu, or,
//! for `Help: Keys of This Tab`, every key of the focused tab, a page at a
//! time. The keys are written as text.

use misty::widgets::{PagedEntry, PagedPopup, PagedPopupResponse};
use misty::{AccessAction, EventCx, FocusId, Frame, Input, Rect, Theme, Widget};

use crate::render::KeyHintView;
use crate::window::App;
use crate::window::appearance::ui_theme;
use crate::window::picker::{PICKER_HEIGHT_SHARE, PICKER_WIDTH_SHARE};

// ========================================================================
// Constants
// ========================================================================

/// What the footer says of a key hint's keys, and of a tab's key list.
const HINT_FOOTER: &str =
    "Press a key or click one \u{b7} Page Down and Page Up turn pages \u{b7} Esc dismisses";
const HELP_FOOTER: &str = "] and [ turn pages \u{b7} q or Esc closes";

/// What screen readers know the dialog as.
const KEY_HINT_ID: FocusId = FocusId::new("winter.key_hint");

/// Option prefixes marking a checked or unchecked toggle entry.
const CHECKED_PREFIX: &str = "[x] ";
const UNCHECKED_PREFIX: &str = "[ ] ";

// ========================================================================
// Data Structures
// ========================================================================

/// The key-hint dialog: the paged popup it is drawn as, a picker's size.
#[derive(Clone, Debug)]
pub(in crate::window) struct KeyHintDialog {
    /// The popup, its page and where it was drawn.
    popup: PagedPopup,
    /// Whether it was drawn in the last frame.
    shown: bool,
}

/// What became of a pointer input offered to the dialog.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyHintResponse {
    /// The entry at this index was clicked.
    Activated(usize),
    /// The close button or the backdrop was clicked.
    Closed,
    /// The dialog took the input.
    Handled,
    /// The dialog was hidden, or the input was not its.
    Ignored,
}

// ========================================================================
// App: the key-hint dialog
// ========================================================================

impl App {
    /// Draw the key-hint dialog over the window, or forget it when none is
    /// up.
    pub(in crate::window) fn draw_key_hint(&mut self, frame: &mut Frame) {
        let theme = ui_theme(self.renderer.as_ref());
        let Some(view) = &self.parts.drawn_key_hint else {
            self.parts.key_hint.reset();
            return;
        };
        let help = self.parts.key_help.is_some();
        let bounds = frame.bounds();
        self.parts.key_hint.draw(frame, bounds, theme, view, help);
        self.parts.key_hint.popup.access(frame, KEY_HINT_ID);
    }

    /// Do what a screen reader's `action` on the open key-hint dialog asks,
    /// as the pointer's click on the same part would; whether it was the
    /// dialog's.
    pub(in crate::window) fn key_hint_access_action(&mut self, action: AccessAction) -> bool {
        if !self.parts.key_hint.shown {
            return false;
        }
        let answer = match self.parts.key_hint.popup.access_action(KEY_HINT_ID, action) {
            PagedPopupResponse::Activated(index) => KeyHintResponse::Activated(index),
            PagedPopupResponse::Closed => KeyHintResponse::Closed,
            PagedPopupResponse::Handled => KeyHintResponse::Handled,
            _ => return false,
        };
        self.answer_key_hint(answer)
    }

    /// Offer pointer `input` to the open key-hint dialog; returns whether it
    /// consumed the event. A click on a hint's entry types its key; a tab's
    /// key list is only read.
    pub(in crate::window) fn point_at_key_hint(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        let answer = self.parts.key_hint.handle(input, cx);
        self.answer_key_hint(answer)
    }

    /// Act on what the dialog answered, from the pointer or a screen
    /// reader; whether it was the dialog's.
    fn answer_key_hint(&mut self, answer: KeyHintResponse) -> bool {
        match answer {
            KeyHintResponse::Activated(_) if self.parts.key_help.is_some() => true,
            KeyHintResponse::Activated(index) => {
                let key = self
                    .parts
                    .drawn_key_hint
                    .as_ref()
                    .and_then(|view: &KeyHintView| view.items.get(index))
                    .map(|(key, _)| key.clone());
                if let Some(key) = key {
                    self.press_clicked_key(&key);
                }
                self.dirty = true;
                true
            }
            KeyHintResponse::Closed if self.parts.key_help.is_some() => {
                self.close_key_help();
                true
            }
            KeyHintResponse::Closed => {
                self.escape_clicked_outside();
                self.dirty = true;
                true
            }
            KeyHintResponse::Handled => {
                self.dirty = true;
                true
            }
            KeyHintResponse::Ignored => false,
        }
    }

    /// Turn the open dialog's page on toward the end for `forward`;
    /// whether a dialog was up to turn.
    pub(in crate::window) fn turn_key_hint_page(&mut self, forward: bool) -> bool {
        if self.parts.drawn_key_hint.is_none() {
            return false;
        }
        match forward {
            true => self.parts.key_hint.popup.next_page(),
            false => self.parts.key_hint.popup.previous_page(),
        };
        self.dirty = true;
        true
    }

    /// Put the focused tab's key list away.
    pub(in crate::window) fn close_key_help(&mut self) {
        self.parts.key_help = None;
        self.dirty = true;
    }
}

// ========================================================================
// KeyHintDialog Implementations
// ========================================================================

impl Default for KeyHintDialog {
    fn default() -> Self {
        Self {
            popup: PagedPopup::new().with_window_share(PICKER_WIDTH_SHARE, PICKER_HEIGHT_SHARE),
            shown: false,
        }
    }
}

impl KeyHintDialog {
    /// Forget where the dialog was drawn once it is put away.
    pub(in crate::window) fn reset(&mut self) {
        self.shown = false;
    }

    /// Draw `view` over `bounds`, a tab's key list when `help`.
    pub(in crate::window) fn draw(
        &mut self,
        frame: &mut Frame,
        bounds: Rect,
        theme: &Theme,
        view: &KeyHintView,
        help: bool,
    ) {
        let entries = view
            .items
            .iter()
            .map(|(key, title)| entry(key, title))
            .collect();
        self.popup.set_entries(view.title.as_str(), entries);
        self.popup.set_footer(match help {
            true => HELP_FOOTER,
            false => HINT_FOOTER,
        });
        self.popup.draw(frame, bounds, theme);
        self.shown = true;
    }

    /// Offer pointer `input` to the dialog as last drawn.
    fn handle(&mut self, input: &Input, cx: &mut EventCx<'_>) -> KeyHintResponse {
        if !self.shown || matches!(input, Input::Key(_) | Input::KeyReleased(_)) {
            return KeyHintResponse::Ignored;
        }
        match self.popup.handle(input, cx) {
            PagedPopupResponse::Activated(index) => KeyHintResponse::Activated(index),
            PagedPopupResponse::Closed => KeyHintResponse::Closed,
            PagedPopupResponse::Handled => KeyHintResponse::Handled,
            _ => KeyHintResponse::Ignored,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The popup's entry for `key` and `title`, a `[x] ` or `[ ] ` before the
/// title made a check box.
fn entry(key: &str, title: &str) -> PagedEntry {
    match (
        title.strip_prefix(CHECKED_PREFIX),
        title.strip_prefix(UNCHECKED_PREFIX),
    ) {
        (Some(rest), _) => PagedEntry::new(key, rest).with_checked(true),
        (None, Some(rest)) => PagedEntry::new(key, rest).with_checked(false),
        (None, None) => PagedEntry::new(key, title),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::testing::{TestWindow, drawn_text};
    use misty::{ButtonInput, Point, PointerButton};

    use super::*;

    fn sample_view(items: Vec<(&str, &str)>) -> KeyHintView {
        KeyHintView {
            anchor_rect: None,
            items: items
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            title: "Key hints: (g) was pressed, wait for the next key stroke…".to_string(),
        }
    }

    #[test]
    fn test_a_toggle_prefix_becomes_a_check_box() {
        assert_eq!(
            entry("w", "[x] Wrap lines"),
            PagedEntry::new("w", "Wrap lines").with_checked(true)
        );
        assert_eq!(
            entry("n", "[ ] Line numbers"),
            PagedEntry::new("n", "Line numbers").with_checked(false)
        );
        assert_eq!(entry("g", "Go to top"), PagedEntry::new("g", "Go to top"));
    }

    #[test]
    fn test_the_dialog_writes_its_keys_as_text_and_its_footer_by_kind() {
        let mut dialog = KeyHintDialog::default();
        let view = sample_view(vec![("g", "Go to top of file"), ("w", "[x] Wrap lines")]);
        let window = TestWindow::new(1200, 800);
        let mut frame = window.frame();
        let bounds = frame.bounds();
        dialog.draw(&mut frame, bounds, &Theme::dark(), &view, false);
        let text = drawn_text(&frame);
        for words in ["g", "Go to top of file", "Wrap lines", HINT_FOOTER] {
            assert!(
                text.iter().any(|shown| shown == words),
                "{words:?} in {text:?}"
            );
        }
        let mut frame = window.frame();
        dialog.draw(&mut frame, bounds, &Theme::dark(), &view, true);
        assert!(drawn_text(&frame).iter().any(|shown| shown == HELP_FOOTER));
    }

    #[test]
    fn test_a_click_outside_closes_it_and_keys_are_left_to_the_window() {
        let mut dialog = KeyHintDialog::default();
        let view = sample_view(vec![("g", "Go to top"), ("d", "Go to definition")]);
        let mut window = TestWindow::new(1200, 800);
        let mut frame = window.frame();
        let bounds = frame.bounds();
        dialog.draw(&mut frame, bounds, &Theme::dark(), &view, false);
        let click = Input::PointerButton(ButtonInput::press(
            PointerButton::Left,
            Point::new(4.0, 790.0),
        ));
        let clicked = window.send(&click, |input, cx| dialog.handle(input, cx));
        assert_eq!(clicked, KeyHintResponse::Closed);
        let key = Input::Key(misty::Key::new(misty::KeyCode::PageDown, misty::Mods::NONE));
        let keyed = window.send(&key, |input, cx| dialog.handle(input, cx));
        assert_eq!(keyed, KeyHintResponse::Ignored, "the window routes keys");
    }
}
