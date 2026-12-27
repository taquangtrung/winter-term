//! The key-hint dialog: misty's paged popup, the size of a picker, listing
//! the keys that may follow a pending prefix or open an editor's menu, or,
//! for `Help: Available Shortcut Keys`, every shortcut key of the focused tab, a page at a
//! time. The keys are written as text. A layer of the window's view tree,
//! which draws it and hands it the pointer; its keys go on to the window,
//! whose keymap reads the prefix.

use std::cell::RefCell;
use std::rc::Rc;

use misty::view::{Overlay as Layer, held, overlay};
use misty::widgets::{PagedEntry, PagedPopup, PagedPopupResponse};
use misty::{AccessAction, Element, FocusId};

use crate::render::KeyHintView;
use crate::window::App;
use crate::window::picker::{PICKER_HEIGHT_SHARE, PICKER_WIDTH_SHARE};

// ========================================================================
// Constants
// ========================================================================

/// What the footer says of a key hint's keys, and of a tab's key list.
const HINT_FOOTER: &str =
    "Press a key or click one \u{b7} Page Down and Page Up turn pages \u{b7} Esc dismisses";
const HELP_FOOTER: &str = "/ filters \u{b7} ] and [ turn pages \u{b7} q or Esc closes";

/// What the footer says after a tab's key list's filter, while it is typed
/// and once it is kept.
const TYPING_FOOTER: &str = "Enter keeps it \u{b7} Esc clears it";
const FILTERED_FOOTER: &str = "Esc clears it \u{b7} ] and [ turn pages \u{b7} q closes";

/// What screen readers know the dialog as.
const KEY_HINT_ID: FocusId = FocusId::new("winter.key_hint");

/// Option prefixes marking a checked or unchecked toggle entry.
const CHECKED_PREFIX: &str = "[x] ";
const UNCHECKED_PREFIX: &str = "[ ] ";

// ========================================================================
// Data Structures
// ========================================================================

/// The key-hint dialog: the paged popup it is drawn as, a picker's size.
pub(in crate::window) struct KeyHintDialog {
    /// The popup, its page and where it was drawn, shared with the window's
    /// tree.
    popup: Rc<RefCell<PagedPopup>>,
    /// What a tab's key list is narrowed to, typed after `/`.
    filter: String,
    /// Whether keys go to the filter, from `/` to Enter or Esc.
    typing: bool,
    /// Whether it shows, as the last frame worked out.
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
}

// ========================================================================
// App: the key-hint dialog
// ========================================================================

impl App {
    /// Hand the key-hint dialog what the last frame worked out, before the
    /// window's tree draws it, or put it away when none is up.
    pub(in crate::window) fn dress_key_hint(&mut self) {
        let Some(view) = &self.parts.last_frame.key_hint else {
            self.parts.key_hint.shown = false;
            return;
        };
        let help = self.parts.key_help.is_some();
        self.parts.key_hint.dress(view, help);
    }

    /// Whether the key-hint dialog shows.
    pub(in crate::window) fn key_hint_shown(&self) -> bool {
        self.parts.key_hint.shown
    }

    /// The key-hint dialog as a modal layer of the window's tree: the
    /// pointer is its everywhere, a click outside putting it away, and its
    /// keys go on to the window.
    pub(in crate::window) fn key_hint_layer(&self) -> Option<Layer<'_, App>> {
        if !self.parts.key_hint.shown {
            return None;
        }
        let popup = held(&self.parts.key_hint.popup)
            .access(|popup: &PagedPopup, frame, _| popup.access(frame, KEY_HINT_ID))
            .on_response(
                |_, response| answer_of(response),
                |app: &mut App, answer| {
                    app.answer_key_hint(answer);
                },
            );
        Some(overlay(Element::from(popup)).modal())
    }

    /// Do what a screen reader's `action` on the open key-hint dialog asks,
    /// as the pointer's click on the same part would; whether it was the
    /// dialog's.
    pub(in crate::window) fn key_hint_access_action(&mut self, action: AccessAction) -> bool {
        if !self.parts.key_hint.shown {
            return false;
        }
        let response = self
            .parts
            .key_hint
            .popup
            .borrow_mut()
            .access_action(KEY_HINT_ID, action);
        let Some(answer) = answer_of(response) else {
            return false;
        };
        self.answer_key_hint(answer);
        true
    }

    /// Act on what the dialog answered, from the pointer or a screen
    /// reader. A click on a hint's entry types its key; a tab's key list is
    /// only read.
    fn answer_key_hint(&mut self, answer: KeyHintResponse) {
        match answer {
            KeyHintResponse::Activated(_) if self.parts.key_help.is_some() => {}
            KeyHintResponse::Activated(index) => {
                let key = self
                    .parts
                    .last_frame
                    .key_hint
                    .as_ref()
                    .and_then(|view: &KeyHintView| view.items.get(index))
                    .map(|(key, _)| key.clone());
                if let Some(key) = key {
                    self.press_clicked_key(&key);
                }
                self.dirty = true;
            }
            KeyHintResponse::Closed if self.parts.key_help.is_some() => {
                self.close_key_help();
            }
            KeyHintResponse::Closed => {
                self.escape_clicked_outside();
                self.dirty = true;
            }
            KeyHintResponse::Handled => {
                self.dirty = true;
            }
        }
    }

    /// Turn the open dialog's page on toward the end for `forward`;
    /// whether a dialog was up to turn.
    pub(in crate::window) fn turn_key_hint_page(&mut self, forward: bool) -> bool {
        if self.parts.last_frame.key_hint.is_none() {
            return false;
        }
        let mut popup = self.parts.key_hint.popup.borrow_mut();
        match forward {
            true => popup.next_page(),
            false => popup.previous_page(),
        };
        drop(popup);
        self.dirty = true;
        true
    }

    /// Put the focused tab's key list away, its filter with it.
    pub(in crate::window) fn close_key_help(&mut self) {
        self.parts.key_help = None;
        self.clear_key_help_filter();
    }

    /// Whether keys go to the key list's filter, typed after `/`.
    pub(in crate::window) fn key_help_typing(&self) -> bool {
        self.parts.key_hint.typing
    }

    /// Whether the key list is narrowed by a filter.
    pub(in crate::window) fn key_help_filtered(&self) -> bool {
        !self.parts.key_hint.filter.is_empty()
    }

    /// Start typing the key list's filter, or go on typing the one kept.
    pub(in crate::window) fn type_key_help_filter(&mut self) {
        self.parts.key_hint.typing = true;
        self.dirty = true;
    }

    /// Change the key list's filter by `edit`: a character typed, or
    /// Backspace taking the last one off.
    pub(in crate::window) fn edit_key_help_filter(&mut self, edit: Option<char>) {
        let filter = &mut self.parts.key_hint.filter;
        match edit {
            Some(typed) => filter.push(typed),
            None => {
                filter.pop();
            }
        }
        self.dirty = true;
    }

    /// Stop typing the key list's filter, keeping what it lets through.
    pub(in crate::window) fn keep_key_help_filter(&mut self) {
        self.parts.key_hint.typing = false;
        self.dirty = true;
    }

    /// Show every key again, typing over.
    pub(in crate::window) fn clear_key_help_filter(&mut self) {
        self.parts.key_hint.filter.clear();
        self.parts.key_hint.typing = false;
        self.dirty = true;
    }
}

// ========================================================================
// KeyHintDialog Implementations
// ========================================================================

impl Default for KeyHintDialog {
    fn default() -> Self {
        let popup = PagedPopup::new().with_window_share(PICKER_WIDTH_SHARE, PICKER_HEIGHT_SHARE);
        Self {
            filter: String::new(),
            popup: Rc::new(RefCell::new(popup)),
            shown: false,
            typing: false,
        }
    }
}

impl KeyHintDialog {
    /// Show `view`, a tab's key list when `help`, narrowed by the filter.
    fn dress(&mut self, view: &KeyHintView, help: bool) {
        let mut headings = view.headings.iter().peekable();
        let mut entries = Vec::with_capacity(view.items.len() + view.headings.len());
        for (index, (key, title)) in view.items.iter().enumerate() {
            if let Some((_, heading)) = headings.next_if(|(at, _)| *at == index) {
                entries.push(PagedEntry::heading(heading));
            }
            entries.push(entry(key, title));
        }
        let footer = match (help, self.typing, self.filter.is_empty()) {
            (false, _, _) => HINT_FOOTER.to_string(),
            (true, true, _) => format!("/{} \u{b7} {TYPING_FOOTER}", self.filter),
            (true, false, false) => format!("/{} \u{b7} {FILTERED_FOOTER}", self.filter),
            (true, false, true) => HELP_FOOTER.to_string(),
        };
        let mut popup = self.popup.borrow_mut();
        popup.set_entries(view.title.as_str(), entries);
        popup.set_filter(match help {
            true => self.filter.as_str(),
            false => "",
        });
        popup.set_footer(footer);
        drop(popup);
        self.shown = true;
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What the dialog answered, for one of the popup's `response`s it acts on.
fn answer_of(response: PagedPopupResponse) -> Option<KeyHintResponse> {
    match response {
        PagedPopupResponse::Activated(index) => Some(KeyHintResponse::Activated(index)),
        PagedPopupResponse::Closed => Some(KeyHintResponse::Closed),
        PagedPopupResponse::Handled => Some(KeyHintResponse::Handled),
        _ => None,
    }
}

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
    use misty::Point;
    use misty::testing::TestWindow;

    use super::*;
    use crate::window::frame::view_tree::test_support::{click, draw, press};

    fn sample_view(items: Vec<(&str, &str)>) -> KeyHintView {
        KeyHintView {
            anchor_rect: None,
            headings: Vec::new(),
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

    /// `app` showing `view`, a tab's key list when `help`, its tree drawn
    /// in `window`; the words drawn.
    fn show(app: &mut App, window: &TestWindow, view: KeyHintView, help: bool) -> Vec<String> {
        if help {
            app.parts.key_help = Some(view.clone());
        }
        app.parts.last_frame.key_hint = Some(view);
        draw(app, window)
    }

    #[test]
    fn test_the_dialog_writes_its_keys_as_text_and_its_footer_by_kind() {
        let view = sample_view(vec![("g", "Go to top of file"), ("w", "[x] Wrap lines")]);
        let window = TestWindow::new(1200, 800);
        let text = show(&mut App::new(), &window, view.clone(), false);
        for words in ["g", "Go to top of file", "Wrap lines", HINT_FOOTER] {
            assert!(
                text.iter().any(|shown| shown == words),
                "{words:?} in {text:?}"
            );
        }
        let text = show(&mut App::new(), &window, view, true);
        assert!(text.iter().any(|shown| shown == HELP_FOOTER));
    }

    #[test]
    fn test_a_click_outside_puts_it_away_and_keys_are_left_to_the_window() {
        let mut app = App::new();
        let view = sample_view(vec![("g", "Go to top"), ("d", "Go to definition")]);
        let mut window = TestWindow::new(1200, 800);
        show(&mut app, &window, view, true);
        assert!(
            !press(&mut app, &mut window, &["<next>"]),
            "the window's key"
        );
        assert!(app.parts.key_help.is_some());
        // Left of the dialog, clear of the edges a window-less app resizes by.
        let outside = Point::new(100.0, 300.0);
        assert!(click(&mut app, &mut window, outside), "never the panes'");
        assert!(app.parts.key_help.is_none(), "the key list put away");
    }
}
