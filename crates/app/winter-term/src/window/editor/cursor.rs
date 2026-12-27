//! A Vim-style text cursor over an editor, for selecting and copying rows.
//!
//! An editor binds most of the Vim vocabulary for its own navigation: `j` and `k`
//! step entries, `g` and `G` jump, `/` searches. A cursor for selecting *text*
//! therefore cannot share those keys, so it is a mode of its own that `v`
//! enters and `Esc` leaves. While it is up it takes every key before the editor
//! sees one, which is what frees `V`, `y` and the motions to mean here what
//! they mean in Vim, whatever the editor binds them to.
//!
//! The rows it addresses are the editor's own painted grid, not the terminal
//! hidden underneath: see [`App::selection_grid`].

use winter_model::input::{Key, KeyCode, Mods};
use winter_model::layout::TabId;

use crate::window::{App, Selection};

// ========================================================================
// Data Structures
// ========================================================================

/// A text cursor over one editor, and the selection it is extending.
pub(in crate::window) struct EditorCursor {
    /// Where a visual selection was started from, or `None` when the cursor is
    /// only being moved.
    anchor: Option<(usize, usize)>,
    pub(in crate::window) col: usize,
    /// Whether the selection covers whole lines rather than characters.
    linewise: bool,
    /// The pane whose editor this cursor is over.
    pub(in crate::window) tab: TabId,
    pub(in crate::window) row: usize,
}

// ========================================================================
// App: the editor text cursor
// ========================================================================

impl App {
    /// Start a text cursor over `pane`'s editor, parked on the row the editor has
    /// its own cursor line on, so selecting begins where the user was looking.
    ///
    /// It lands on that row's first non-blank column, the way `^` does in Vim:
    /// starting on a row's leading blanks would put the cursor on an empty cell
    /// against the left edge.
    ///
    /// The selection is anchored straight away, because the cursor was already
    /// on screen before `v` was pressed: an editor tab draws one on its active
    /// row at all times. `v` therefore means what it means in Vim, "start
    /// selecting here", rather than "produce a cursor", and a motion after it
    /// extends a selection instead of silently selecting nothing.
    pub(in crate::window) fn start_editor_cursor(&mut self, tab: TabId) {
        let row = self
            .open_tabs
            .page(&tab)
            .and_then(|slot| slot.view.cursor_line)
            .unwrap_or(0);
        let col = self.editor_column(tab, row).unwrap_or(0);
        self.host.editor_cursor = Some(EditorCursor {
            anchor: Some((row, col)),
            col,
            linewise: false,
            tab,
            row,
        });
        self.sync_editor_selection();
        self.dirty = true;
    }

    /// Drop the text cursor and any selection it was building.
    pub(in crate::window) fn stop_editor_cursor(&mut self) {
        if let Some(cursor) = self.host.editor_cursor.take() {
            self.drop_selection_in_tab(cursor.tab);
        }
        self.dirty = true;
    }

    /// Route one key into the editor text cursor. Returns whether it was used.
    ///
    /// Every key is answered while the cursor is up, including the ones the
    /// editor binds: a mode that let some keys through to the listing underneath
    /// would move the selection and the listing at the same time.
    pub(in crate::window) fn handle_editor_cursor_key(&mut self, key: &Key) -> bool {
        // Chorded keys stay with the window: splitting, zooming and moving
        // focus have to work from here, exactly as they do from an editor, and
        // none of them collide with a motion.
        if !matches!(key.chord().0, Mods::NONE | Mods::SHIFT) {
            return false;
        }
        let Some(cursor) = self.host.editor_cursor.as_ref() else {
            return false;
        };
        let tab = cursor.tab;
        // Focus moved on while the cursor was up, so it belongs to a tab the
        // keys are no longer going to.
        if tab != self.layout().focused() {
            self.stop_editor_cursor();
            return false;
        }
        // A key the editor acts on over every selected row (Git staging
        // them) ends the selection, as a Visual operator does.
        if let Some((anchor_row, _)) = cursor.anchor {
            let rows = anchor_row.min(cursor.row)..=anchor_row.max(cursor.row);
            let outcome = self
                .open_tabs
                .page_mut(&tab)
                .and_then(|slot| slot.page.on_selected_rows_key(key, rows));
            if let Some(outcome) = outcome {
                self.stop_editor_cursor();
                self.act_on_editor_outcome(tab, outcome);
                return true;
            }
        }
        let Some(cursor) = self.host.editor_cursor.as_ref() else {
            return false;
        };
        let Some(grid) = self.selection_grid(tab) else {
            self.stop_editor_cursor();
            return true;
        };
        let last_row = grid.rows().saturating_sub(1);
        let first_col = 0;
        let last_col = grid.cols().saturating_sub(1);
        let (mut row, mut col) = (cursor.row, cursor.col);
        let (mut anchor, mut linewise) = (cursor.anchor, cursor.linewise);

        match key.chord() {
            (Mods::NONE, KeyCode::Escape) => {
                self.stop_editor_cursor();
                return true;
            }
            // Copying is the point of the cursor, so it ends here: leaving the
            // mode up after a yank would swallow the next key the user meant
            // for the listing.
            // What was copied stays lit for a moment, as a Visual yank in a
            // terminal does, and then goes: left up, it was a highlight with
            // no mode behind it that nothing would ever clear.
            (Mods::NONE, KeyCode::Char('y' | 'Y') | KeyCode::Enter) => {
                self.copy_selection();
                self.copy_selection_to_primary();
                self.flash_yank();
                self.host.editor_cursor = None;
                self.dirty = true;
                return true;
            }
            (Mods::NONE, KeyCode::Char('v')) => {
                anchor = match anchor {
                    Some(_) if !linewise => None,
                    _ => Some((row, col)),
                };
                linewise = false;
            }
            (Mods::NONE, KeyCode::Char('V')) => {
                anchor = match anchor {
                    Some(_) if linewise => None,
                    _ => Some((row, col)),
                };
                linewise = true;
            }
            (Mods::NONE, KeyCode::Char('h') | KeyCode::Left) => {
                col = col.saturating_sub(1).max(first_col)
            }
            (Mods::NONE, KeyCode::Char('l') | KeyCode::Right) => col = (col + 1).min(last_col),
            (Mods::NONE, KeyCode::Char('j') | KeyCode::Down) => row = (row + 1).min(last_row),
            (Mods::NONE, KeyCode::Char('k') | KeyCode::Up) => row = row.saturating_sub(1),
            (Mods::NONE, KeyCode::Char('0') | KeyCode::Home) => col = first_col,
            (Mods::NONE, KeyCode::Char('$') | KeyCode::End) => col = last_col,
            (Mods::NONE, KeyCode::Char('g')) => row = 0,
            (Mods::NONE, KeyCode::Char('G')) => row = last_row,
            (Mods::NONE, KeyCode::Char('w')) => {
                col = next_word(grid, row, col, last_col, true).max(first_col)
            }
            (Mods::NONE, KeyCode::Char('b')) => {
                col = next_word(grid, row, col, last_col, false).max(first_col)
            }
            _ => return true,
        }

        let Some(cursor) = self.host.editor_cursor.as_mut() else {
            return true;
        };
        cursor.anchor = anchor;
        cursor.col = col;
        cursor.linewise = linewise;
        cursor.row = row;
        self.sync_editor_selection();
        self.dirty = true;
        true
    }

    /// Rebuild the highlighted span from the cursor and its anchor.
    ///
    /// An editor's grid keeps no scrollback, so its viewport rows are already the
    /// absolute rows a [`Selection`] names and no conversion is needed.
    fn sync_editor_selection(&mut self) {
        let Some(cursor) = self.host.editor_cursor.as_ref() else {
            return;
        };
        let Some((anchor_row, anchor_col)) = cursor.anchor else {
            let tab = cursor.tab;
            self.drop_selection_in_tab(tab);
            return;
        };
        let last_col = self
            .selection_grid(cursor.tab)
            .map(|grid| grid.cols().saturating_sub(1))
            .unwrap_or(0);
        let (start_col, end_col) = if cursor.linewise {
            (0, last_col)
        } else {
            (anchor_col, cursor.col)
        };
        self.term.selection.span = Some(Selection {
            block: false,
            end_col,
            end_row: cursor.row,
            tab: cursor.tab,
            start_col,
            start_row: anchor_row,
        });
    }

    /// Yank from the editor column cursor on the active row to the end of the line:
    /// `Y` on a list editor without entering Visual mode first.
    pub(in crate::window) fn yank_editor_line_tail(&mut self, tab: TabId) -> bool {
        let Some(view) = self.open_tabs.page(&tab).map(|slot| slot.view) else {
            return false;
        };
        let (Some(row), Some(grid)) = (view.cursor_line, view.painted.as_ref()) else {
            return false;
        };
        let col = self.editor_column(tab, row).unwrap_or(0);
        let Some(last_col) = grid.visible_line_content_end(row) else {
            return false;
        };
        if last_col < col {
            return false;
        }
        self.term.selection.span = Some(Selection {
            block: false,
            end_col: last_col,
            end_row: row,
            tab,
            start_col: col,
            start_row: row,
        });
        if self.selected_text().is_none() {
            self.term.selection.span = None;
            return false;
        }
        self.copy_selection();
        self.copy_selection_to_primary();
        self.flash_yank();
        self.dirty = true;
        true
    }
}

// ========================================================================
// Free functions
// ========================================================================
// Free functions
// ========================================================================

/// The column one word away from `col` on `row`, in the given direction.
fn next_word(
    grid: &winter_emulator::Grid,
    row: usize,
    col: usize,
    last_col: usize,
    forward: bool,
) -> usize {
    let blank = |c: usize| {
        grid.cell(row, c)
            .map(|cell| cell.ch.is_whitespace())
            .unwrap_or(true)
    };
    let mut at = col;
    if forward {
        while at < last_col && !blank(at) {
            at += 1;
        }
        while at < last_col && blank(at) {
            at += 1;
        }
    } else {
        while at > 0 && blank(at.saturating_sub(1)) {
            at -= 1;
        }
        while at > 0 && !blank(at.saturating_sub(1)) {
            at -= 1;
        }
    }
    at
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::keys::KeysEditor;
    use crate::window::editor::EditorKind;
    use std::time::Instant;
    use winter_emulator::Grid;
    use winter_model::input::Keymap;

    /// An app whose focused tab is an editor already painted with `lines`,
    /// which is what a real frame would have left on the slot.
    fn app_with_painted_editor(lines: &[&str]) -> (App, TabId) {
        let mut app = App::new();
        let tab = app.show_page(
            EditorKind::Keys,
            Box::new(KeysEditor::new(
                &Keymap::default(),
                Default::default(),
                &Default::default(),
            )),
        );
        let mut grid = Grid::new(40, lines.len().max(1));
        for (row, line) in lines.iter().enumerate() {
            grid.move_to(row, 0);
            for ch in line.chars() {
                grid.print(ch);
            }
        }
        if let Some(slot) = app.open_tabs.page_mut(&tab) {
            slot.view.painted = Some(grid);
        }
        (app, tab)
    }

    fn press(app: &mut App, code: KeyCode) -> bool {
        app.handle_editor_cursor_key(&Key {
            alt: false,
            code,
            ctrl: false,
            shift: false,
            sup: false,
        })
    }

    #[test]
    fn test_a_visual_selection_copies_the_rows_the_editor_painted() {
        // The whole point of the cursor: an editor has no terminal grid, so a
        // selection has to resolve against the rows the editor painted.
        let (mut app, pane) = app_with_painted_editor(&["alpha", "bravo", "charlie"]);
        app.start_editor_cursor(pane);
        assert!(
            press(&mut app, KeyCode::Char('V')),
            "V starts a linewise span"
        );
        assert!(press(&mut app, KeyCode::Char('j')));
        assert_eq!(app.selected_text().as_deref(), Some("alpha\nbravo"));
    }

    #[test]
    fn test_the_cursor_starts_on_the_first_non_blank_column() {
        // Starting on a row's leading blanks put a block cursor on an empty
        // cell hard against the left edge, which reads as a margin stripe
        // rather than a cursor, and was reported as there being no cursor.
        let (mut app, pane) = app_with_painted_editor(&["   indented", "x"]);
        app.start_editor_cursor(pane);
        let cursor = app.host.editor_cursor.as_ref().expect("a cursor");
        assert_eq!(cursor.col, 3, "lands on the `i`, not the leading blanks");
    }

    #[test]
    fn test_a_blank_row_leaves_the_cursor_at_column_zero() {
        // Nothing to land on, and scanning off the end of the row would be
        // worse than the blank it was avoiding.
        let (mut app, pane) = app_with_painted_editor(&["   "]);
        app.start_editor_cursor(pane);
        assert_eq!(app.host.editor_cursor.as_ref().expect("a cursor").col, 0);
    }

    #[test]
    fn test_v_anchors_straight_away_so_the_next_motion_selects() {
        // Regression: `v` used to only produce the cursor, leaving the anchor
        // unset, so `v l l y` copied nothing at all. The cursor is on screen
        // before `v` is pressed now, so `v` has to mean "start selecting".
        let (mut app, pane) = app_with_painted_editor(&["alpha", "bravo"]);
        app.start_editor_cursor(pane);
        press(&mut app, KeyCode::Char('l'));
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(app.selected_text().as_deref(), Some("alp"));
    }

    #[test]
    fn test_v_a_second_time_drops_the_selection() {
        // The toggle Vim has: `v` out of charwise Visual leaves the cursor
        // where it is with nothing selected.
        let (mut app, pane) = app_with_painted_editor(&["alpha", "bravo"]);
        app.start_editor_cursor(pane);
        press(&mut app, KeyCode::Char('l'));
        assert!(
            app.term.selection.span.is_some(),
            "fixture: something is selected"
        );
        press(&mut app, KeyCode::Char('v'));
        assert!(app.term.selection.span.is_none());
    }

    #[test]
    fn test_a_yank_lights_what_it_copied_and_then_clears_it() {
        let (mut app, pane) = app_with_painted_editor(&["alpha", "bravo"]);
        app.start_editor_cursor(pane);
        press(&mut app, KeyCode::Char('l'));
        press(&mut app, KeyCode::Char('y'));
        assert!(app.host.editor_cursor.is_none(), "copying ends the cursor");
        assert!(app.term.selection.span.is_some(), "lit for a moment");
        let (span, _) = app.term.yank_flash.clone().expect("a flash");
        app.term.yank_flash = Some((span, Instant::now()));
        app.expire_yank_flash();
        assert!(app.term.selection.span.is_none(), "and then cleared");
    }

    #[test]
    fn test_escape_drops_the_cursor_and_its_selection() {
        let (mut app, pane) = app_with_painted_editor(&["alpha", "bravo"]);
        app.start_editor_cursor(pane);
        press(&mut app, KeyCode::Char('l'));
        assert!(
            app.term.selection.span.is_some(),
            "fixture: something is selected"
        );
        press(&mut app, KeyCode::Escape);
        assert!(app.host.editor_cursor.is_none());
        assert!(
            app.term.selection.span.is_none(),
            "the highlight goes with it"
        );
    }

    #[test]
    fn test_chorded_keys_fall_through_to_the_window() {
        // Regression risk: a mode that answers every key traps the user in it,
        // with no way to split, zoom, or move focus until they press Escape.
        let (mut app, pane) = app_with_painted_editor(&["alpha"]);
        app.start_editor_cursor(pane);
        let chord = Key {
            alt: true,
            code: KeyCode::Char('h'),
            ctrl: false,
            shift: false,
            sup: false,
        };
        assert!(!app.handle_editor_cursor_key(&chord));
        assert!(
            app.host.editor_cursor.is_some(),
            "and the cursor survives the chord"
        );
    }

    #[test]
    fn test_closing_the_editor_takes_the_cursor_with_it() {
        // A cursor left behind would keep answering keys for rows nothing is
        // painting any more.
        let (mut app, pane) = app_with_painted_editor(&["alpha"]);
        app.start_editor_cursor(pane);
        app.close_editor(pane);
        assert!(app.host.editor_cursor.is_none());
    }

    #[test]
    fn test_yank_editor_line_tail_copies_from_cursor_column_to_end_of_line() {
        let (mut app, pane) = app_with_painted_editor(&["  alpha", "bravo"]);
        if let Some(slot) = app.open_tabs.page_mut(&pane) {
            slot.view.cursor_line = Some(0);
            slot.view.column.place(2);
        }
        assert!(app.yank_editor_line_tail(pane));
        assert_eq!(app.selected_text().as_deref(), Some("alpha"));

        if let Some(slot) = app.open_tabs.page_mut(&pane) {
            slot.view.column.place(4);
        }
        assert!(app.yank_editor_line_tail(pane));
        assert_eq!(app.selected_text().as_deref(), Some("pha"));
    }
}
