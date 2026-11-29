//! What the GTD view moves through its list with: the selection, its keys,
//! and the pieces of its lines.

use winter_ext_api::{Line, Styled, Tone, ViewKey};

// ========================================================================
// Data Structures
// ========================================================================

/// Tracks item selection and scroll window offset for list-based views.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SelectionState {
    pub selected: usize,
    pub scroll: usize,
    /// How many rows the view last showed: the window scrolling keeps the
    /// selection in, none before it is drawn.
    pub window: usize,
}

// ========================================================================
// Functions
// ========================================================================

/// The keys every list view answers: moving the selection, doing `open`
/// (what the view does with the entry selected), and reading it again.
/// A view adds its own after them.
pub fn list_keys(open: &str) -> Vec<ViewKey> {
    vec![
        ViewKey::new("down", "Next entry", &["j", "<down>"]),
        ViewKey::new("up", "Previous entry", &["k", "<up>"]),
        ViewKey::new("open", open, &["RET"]),
        ViewKey::new("reload", "Reload", &["r"]),
    ]
}

// ========================================================================
// SelectionState
// ========================================================================

impl SelectionState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Moves selection up by one item, adjusting scroll offset if needed.
    pub fn move_up(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
            if self.selected < self.scroll {
                self.scroll = self.selected;
            }
        }
    }

    /// Moves selection down by one item within bounds.
    pub fn move_down(&mut self, total_items: usize) {
        if total_items == 0 {
            return;
        }
        if self.selected + 1 < total_items {
            self.selected += 1;
            if self.window > 0 && self.selected >= self.scroll + self.window {
                self.scroll = self.selected - self.window + 1;
            }
        }
    }

    /// Moves selection to the first item.
    pub fn move_first(&mut self) {
        self.selected = 0;
        self.scroll = 0;
    }

    /// Takes `window` rows as what the view shows, scrolling so the
    /// selection is still among them.
    pub fn fit(&mut self, window: usize) {
        self.window = window.max(1);
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + self.window {
            self.scroll = self.selected - self.window + 1;
        }
    }

    /// Clamps selection within valid bounds if the item count shrank.
    pub fn clamp(&mut self, total_items: usize) {
        if total_items == 0 {
            self.selected = 0;
            self.scroll = 0;
        } else if self.selected >= total_items {
            self.selected = total_items - 1;
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Creates a stylized tab bar with active tab highlighted.
pub fn render_tabs(tabs: &[(&str, bool)]) -> Line {
    let mut line = Vec::new();
    line.push(Styled::new(Tone::Normal, " "));
    for (name, is_active) in tabs {
        if *is_active {
            line.push(Styled::new(Tone::Accent, format!("[ {name} ]")));
        } else {
            line.push(Styled::new(Tone::Dim, format!("  {name}  ")));
        }
        line.push(Styled::new(Tone::Normal, " "));
    }
    line
}

/// Creates a horizontal separator line of `width` length.
pub fn render_separator(width: usize) -> Line {
    let text = "─".repeat(width);
    vec![Styled::new(Tone::Dim, text)]
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_selection_navigation_bounds() {
        let mut state = SelectionState::new();
        state.fit(3);
        state.move_up();
        assert_eq!(state.selected, 0);

        state.move_down(5);
        assert_eq!(state.selected, 1);
        assert_eq!(state.scroll, 0);

        state.move_down(5);
        assert_eq!(state.selected, 2);

        state.move_down(5);
        assert_eq!(state.selected, 3);
        assert_eq!(state.scroll, 1);

        state.move_first();
        assert_eq!(state.selected, 0);
        assert_eq!(state.scroll, 0);
    }

    #[test]
    fn test_a_smaller_window_scrolls_to_keep_the_selection_in_it() {
        let mut state = SelectionState {
            selected: 20,
            scroll: 0,
            window: 30,
        };
        state.fit(8);
        assert_eq!(state.scroll, 13, "the selection is the window's last row");
        state.fit(30);
        assert_eq!(state.scroll, 13, "a larger window leaves it where it is");
    }
}
