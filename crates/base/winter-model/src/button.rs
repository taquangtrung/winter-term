//! Modular button groups: button state, focus navigation, and keyboard dispatch.

use misty::Confirmation;

use crate::view::ButtonView;

use crate::input::{Key, KeyCode, Mods};

// ========================================================================
// Constants
// ========================================================================

/// The letter that presses a confirmation's `Cancel`.
const CANCEL_LETTER: char = 'c';

// ========================================================================
// Data Structures
// ========================================================================

/// A button in a button group.
#[derive(Clone, Debug, PartialEq)]
pub struct Button<T> {
    /// A second shortcut, answering as `shortcut_char` does but not shown:
    /// the `y` and `n` every question takes, on buttons whose own letter
    /// is their label's.
    pub alias: Option<char>,
    /// Button label text (e.g. "Yes", "No", "Cancel").
    pub label: String,
    /// Whether this button represents the primary/default action.
    pub primary: bool,
    /// Direct shortcut character (e.g. 'y' or 'n').
    pub shortcut_char: Option<char>,
    /// Visual shortcut hint string (e.g. "y", "n", "Esc").
    pub shortcut_hint: Option<String>,
    /// The value or action produced when activated.
    pub value: T,
}

/// A group of buttons with keyboard focus tracking and key reception.
#[derive(Clone, Debug, PartialEq)]
pub struct ButtonGroup<T> {
    buttons: Vec<Button<T>>,
    focused: usize,
}

// ========================================================================
// Button implementations
// ========================================================================

impl<T> Button<T> {
    /// Create a new button with `label` and `value`.
    pub fn new(label: impl Into<String>, value: T) -> Self {
        Self {
            alias: None,
            label: label.into(),
            primary: false,
            shortcut_char: None,
            shortcut_hint: None,
            value,
        }
    }

    /// Mark this button as the primary/default choice.
    pub fn primary(mut self, primary: bool) -> Self {
        self.primary = primary;
        self
    }

    /// Bind a single-character shortcut and an optional display hint to this button.
    pub fn with_shortcut(mut self, ch: char, hint: impl Into<String>) -> Self {
        self.shortcut_char = Some(ch.to_ascii_lowercase());
        self.shortcut_hint = Some(hint.into());
        self
    }

    /// Answer to `ch` too, without showing it.
    pub fn with_alias(mut self, ch: char) -> Self {
        self.alias = Some(ch.to_ascii_lowercase());
        self
    }

    /// Whether `ch` presses this button, by its shortcut or its alias.
    fn answers(&self, ch: char) -> bool {
        self.shortcut_char == Some(ch) || self.alias == Some(ch)
    }
}

// ========================================================================
// ButtonGroup implementations
// ========================================================================

impl<T: Clone> ButtonGroup<T> {
    /// Create a button group, initially focusing the primary button (or the first).
    pub fn new(buttons: Vec<Button<T>>) -> Self {
        let focused = buttons.iter().position(|b| b.primary).unwrap_or(0);
        Self { buttons, focused }
    }

    /// The list of buttons in this group.
    pub fn buttons(&self) -> &[Button<T>] {
        &self.buttons
    }

    /// Index of the currently focused button.
    pub fn focused(&self) -> usize {
        self.focused
    }

    /// Currently focused button reference, if any.
    pub fn focused_button(&self) -> Option<&Button<T>> {
        self.buttons.get(self.focused)
    }

    /// Set the focused button index.
    pub fn set_focused(&mut self, index: usize) {
        if index < self.buttons.len() {
            self.focused = index;
        }
    }

    /// Move focus to the next button, wrapping around at the end.
    pub fn focus_next(&mut self) {
        if !self.buttons.is_empty() {
            self.focused = (self.focused + 1) % self.buttons.len();
        }
    }

    /// Move focus to the previous button, wrapping around at the start.
    pub fn focus_prev(&mut self) {
        if !self.buttons.is_empty() {
            self.focused = match self.focused == 0 {
                true => self.buttons.len() - 1,
                false => self.focused - 1,
            };
        }
    }

    /// Convert buttons into renderable [`ButtonView`] items.
    pub fn to_view(&self) -> Vec<ButtonView> {
        self.buttons
            .iter()
            .enumerate()
            .map(|(i, b)| ButtonView {
                focused: i == self.focused,
                primary: b.primary,
                shortcut: b.shortcut_hint.clone(),
                text: b.label.clone(),
            })
            .collect()
    }

    /// Handle a key press directed at the button group.
    ///
    /// - `Tab` (or Right/Down arrow): cycles focus forward.
    /// - `Shift+Tab` / `BackTab` (or Left/Up arrow): cycles focus backward.
    /// - `Enter` / `Space`: activates the focused button.
    /// - Matching shortcut character (e.g. `'y'`, `'n'`): activates matching button directly.
    /// - `Escape` or `C-g`: activates a button bound to "Esc" or `'n'`, or the last button,
    ///   as every other dialog and list takes `C-g` for `Escape`.
    ///
    /// Returns `Some(value)` if a button was activated, or `None` if focus changed
    /// or the key was ignored.
    pub fn on_key(&mut self, key: &Key) -> Option<T> {
        match key.chord() {
            (Mods::NONE, KeyCode::Tab | KeyCode::Right | KeyCode::Down) => {
                self.focus_next();
                None
            }
            (Mods::SHIFT, KeyCode::Tab) | (Mods::NONE, KeyCode::Left | KeyCode::Up) => {
                self.focus_prev();
                None
            }
            (Mods::NONE, KeyCode::Enter | KeyCode::Space | KeyCode::Char(' ')) => {
                self.buttons.get(self.focused).map(|b| b.value.clone())
            }
            (Mods::NONE, KeyCode::Escape) | (Mods::CTRL, KeyCode::Char('g')) => {
                if let Some(btn) = self
                    .buttons
                    .iter()
                    .find(|b| b.shortcut_hint.as_deref() == Some("Esc") || b.answers('n'))
                {
                    return Some(btn.value.clone());
                }
                self.buttons.last().map(|b| b.value.clone())
            }
            (Mods::NONE, KeyCode::Char(c)) => {
                let lower = c.to_ascii_lowercase();
                self.buttons
                    .iter()
                    .find(|b| b.answers(lower))
                    .map(|b| b.value.clone())
            }
            _ => None,
        }
    }
}

impl ButtonGroup<bool> {
    /// The buttons that answer `asked`: its yes, saying what it does
    /// (`Discard`, `Move to Trash`), then `Cancel`. Each is pressed by the
    /// letter shown on it, the yes's first letter and `c`, as misty's
    /// confirmation dialog draws them; `y` and `n` answer as ever, unshown.
    /// The focus starts on the yes, destructive or not, so `Enter` gives
    /// what was asked for.
    pub fn confirming(asked: &Confirmation) -> Self {
        let letter = asked.yes_letter();
        Self::new(vec![
            Button::new(asked.yes(), true)
                .with_shortcut(letter, letter.to_string())
                .with_alias('y')
                .primary(true),
            Button::new("Cancel", false)
                .with_shortcut(CANCEL_LETTER, CANCEL_LETTER.to_string())
                .with_alias('n'),
        ])
    }

    /// The same buttons for a question whose yes loses unsaved edits for
    /// good: the focus starts on `Cancel`, so `Enter` never loses them.
    pub fn confirming_lost_edits(asked: &Confirmation) -> Self {
        let mut group = Self::confirming(asked);
        group.focus_next();
        group
    }
}

impl ButtonGroup<String> {
    /// Standard query-replace button group: `Yes` (y), `No` (n), `All` (!), `Stop` (q).
    pub fn query_replace() -> Self {
        Self::new(vec![
            Button::new("Yes", "y".to_string())
                .with_shortcut('y', "y")
                .primary(true),
            Button::new("No", "n".to_string()).with_shortcut('n', "n"),
            Button::new("All", "!".to_string()).with_shortcut('!', "!"),
            Button::new("Stop", "q".to_string()).with_shortcut('q', "q"),
        ])
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode) -> Key {
        Key::plain(code)
    }

    fn shift_press(code: KeyCode) -> Key {
        Key {
            alt: false,
            code,
            ctrl: false,
            shift: true,
            sup: false,
        }
    }

    /// The buttons of a confirmation whose yes says `yes`.
    fn confirming(yes: &str) -> ButtonGroup<bool> {
        ButtonGroup::confirming(&Confirmation::new("Go?", "", yes))
    }

    #[test]
    fn test_a_labeled_confirmation_answers_to_its_letters_and_to_y_and_n() {
        let group = confirming("Discard");
        let answer = |c| group.clone().on_key(&press(KeyCode::Char(c)));
        assert_eq!(
            group.buttons()[0].shortcut_hint.as_deref(),
            Some("d"),
            "its own letter shows"
        );
        assert_eq!((answer('d'), answer('y')), (Some(true), Some(true)));
        assert_eq!((answer('c'), answer('n')), (Some(false), Some(false)));
        assert_eq!(group.clone().on_key(&press(KeyCode::Escape)), Some(false));
        let cancel_like = confirming("Close");
        assert_eq!(
            cancel_like.buttons()[0].shortcut_char,
            Some('y'),
            "Cancel keeps c"
        );
    }

    #[test]
    fn test_tab_cycles_focus_forward_and_shift_tab_backward() {
        let mut group = confirming("Go");
        assert_eq!(group.focused(), 0);

        // Tab -> focus moves to No (index 1)
        assert_eq!(group.on_key(&press(KeyCode::Tab)), None);
        assert_eq!(group.focused(), 1);

        // Tab -> wraps back to Yes (index 0)
        assert_eq!(group.on_key(&press(KeyCode::Tab)), None);
        assert_eq!(group.focused(), 0);

        // Shift+Tab -> moves back to No (index 1)
        assert_eq!(group.on_key(&shift_press(KeyCode::Tab)), None);
        assert_eq!(group.focused(), 1);

        // Shift+Tab again -> moves back to Yes (index 0)
        assert_eq!(group.on_key(&shift_press(KeyCode::Tab)), None);
        assert_eq!(group.focused(), 0);
    }

    #[test]
    fn test_arrow_keys_cycle_focus() {
        let mut group = confirming("Go");
        assert_eq!(group.focused(), 0);

        // Right arrow moves to No
        assert_eq!(group.on_key(&press(KeyCode::Right)), None);
        assert_eq!(group.focused(), 1);

        // Left arrow moves to Yes
        assert_eq!(group.on_key(&press(KeyCode::Left)), None);
        assert_eq!(group.focused(), 0);
    }

    #[test]
    fn test_enter_activates_currently_focused_button() {
        let mut group = confirming("Go");

        // Yes is focused initially; Enter confirms true
        assert_eq!(group.on_key(&press(KeyCode::Enter)), Some(true));

        // Move to No; Enter confirms false
        let mut group = confirming("Go");
        group.focus_next();
        assert_eq!(group.on_key(&press(KeyCode::Enter)), Some(false));
    }

    #[test]
    fn test_enter_gives_a_destructive_confirmation() {
        let mut group = ButtonGroup::confirming(&Confirmation::destructive("Kill?", "", "Kill"));
        assert_eq!(group.on_key(&press(KeyCode::Enter)), Some(true));
    }

    #[test]
    fn test_enter_and_space_never_lose_edits() {
        let asked = Confirmation::destructive("Discard?", "", "Discard");
        let group = ButtonGroup::confirming_lost_edits(&asked);
        let answer = |code| group.clone().on_key(&press(code));
        assert_eq!(answer(KeyCode::Enter), Some(false));
        assert_eq!(answer(KeyCode::Space), Some(false));
        assert_eq!(answer(KeyCode::Char(' ')), Some(false));
        assert_eq!(answer(KeyCode::Char('d')), Some(true), "its letter does");
    }

    #[test]
    fn test_shortcut_keys_activate_directly_regardless_of_focus() {
        let mut group = confirming("Go");
        // Even when Yes is focused, pressing 'n' directly answers false
        assert_eq!(group.on_key(&press(KeyCode::Char('n'))), Some(false));

        // Even when No is focused, pressing 'y' directly answers true
        let mut group = confirming("Go");
        group.focus_next();
        assert_eq!(group.on_key(&press(KeyCode::Char('y'))), Some(true));
    }

    #[test]
    fn test_escape_activates_cancel() {
        let mut group = confirming("Go");
        assert_eq!(group.on_key(&press(KeyCode::Escape)), Some(false));
    }

    #[test]
    fn test_ctrl_g_cancels_as_escape_does() {
        let mut group = confirming("Go");
        group.focus_next();
        let ctrl_g = Key {
            ctrl: true,
            ..press(KeyCode::Char('g'))
        };
        assert_eq!(group.on_key(&ctrl_g), Some(false));
    }

    #[test]
    fn test_to_view_reflects_current_focus() {
        let mut group = confirming("Go");
        let views = group.to_view();
        assert!(views[0].focused);
        assert!(!views[1].focused);

        group.focus_next();
        let views = group.to_view();
        assert!(!views[0].focused);
        assert!(views[1].focused);
    }
}
