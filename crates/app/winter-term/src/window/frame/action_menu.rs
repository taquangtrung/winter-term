//! The action menu a tool opens, drawn by misty: the card of switches and
//! commands centred in the focused pane, its row lit where Winter's keys
//! (or the pointer) put it, a picker's share of the pane whatever it
//! lists. The card keeps where it was dragged and the size it grew to
//! while the menu is up; a click on a row types the row's
//! key, and a click outside puts the menu away.

use crate::render::ActionMenuView;
use misty::widgets::{
    ActionMenu, ActionMenuCommand, ActionMenuResponse, ActionMenuRow, ActionMenuSwitch,
};
use misty::{EventCx, Frame, Input, Rect, Widget};

use crate::window::App;
use crate::window::appearance::ui_theme;
use crate::window::picker::{PICKER_HEIGHT_SHARE, PICKER_WIDTH_SHARE};

// ========================================================================
// App: the key menu misty draws
// ========================================================================

impl App {
    /// Draw the key menu the last frame worked out over `frame`: the card
    /// already up when it is the same menu, a new one otherwise.
    pub(in crate::window) fn draw_action_menu(&mut self, frame: &mut Frame) {
        let Some(view) = self.parts.drawn_action_menu.clone() else {
            self.parts.action_menu = None;
            return;
        };
        let theme = ui_theme(self.renderer.as_ref());
        let same = self.parts.action_menu_title.as_deref() == Some(view.title.as_str())
            && self
                .parts
                .action_menu
                .as_ref()
                .is_some_and(|card| card.switches().len() == view.switches.len());
        if !same {
            self.parts.action_menu = Some(card_of(&view));
            self.parts.action_menu_title = Some(view.title.clone());
        }
        let Some(card) = &mut self.parts.action_menu else {
            return;
        };
        for (index, switch) in view.switches.iter().enumerate() {
            card.set_checked(index, switch.checked);
        }
        card.set_selected(row_of(view.selected, view.switches.len()));
        let area = match view.anchor_rect {
            Some((x, y, width, height)) => Rect::new(x, y, width, height),
            None => frame.bounds(),
        };
        card.draw(frame, area, theme);
    }

    /// Hand pointer `input` to the key menu; whether it took it. A row
    /// clicked types its key; the row under the pointer is selected, as the
    /// arrows select it.
    pub(in crate::window) fn point_at_action_menu(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        let (Some(card), Some(view)) = (&mut self.parts.action_menu, &self.parts.drawn_action_menu)
        else {
            return false;
        };
        let answer = card.handle(input, cx);
        let selected = card
            .selected()
            .map(|row| index_of(row, view.switches.len()));
        let was = view.selected;
        let chosen = match answer {
            ActionMenuResponse::Activated(ActionMenuRow::Command(at)) => {
                view.commands.get(at).map(|command| command.key.clone())
            }
            ActionMenuResponse::Activated(ActionMenuRow::Switch(at)) => {
                view.switches.get(at).map(|switch| switch.key.clone())
            }
            ActionMenuResponse::Closed
            | ActionMenuResponse::Handled
            | ActionMenuResponse::Ignored => None,
            // A response misty adds later chooses nothing.
            _ => None,
        };
        match answer {
            ActionMenuResponse::Activated(_) => {
                if let Some(key) = chosen {
                    self.press_clicked_key(&key);
                }
            }
            ActionMenuResponse::Closed => self.escape_clicked_outside(),
            ActionMenuResponse::Handled => {
                let Some(row) = selected.filter(|row| *row != was) else {
                    return true;
                };
                let focused = self.layout().focused();
                if let Some(slot) = self.open_tabs.page_mut(&focused) {
                    slot.page.select_action_menu_row(row);
                }
            }
            ActionMenuResponse::Ignored => return false,
            // A response misty adds later is none the popup acts on.
            _ => return false,
        }
        self.dirty = true;
        true
    }

    /// Where the key menu's card was drawn last, as `(x, y, width,
    /// height)`, for the list a command opens to take its place.
    pub(in crate::window) fn action_menu_card_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let rect = self.parts.action_menu.as_ref()?.card_rect()?;
        Some((rect.x, rect.y, rect.width, rect.height))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Misty's card for Winter's menu `view`.
fn card_of(view: &ActionMenuView) -> ActionMenu {
    let switches = view
        .switches
        .iter()
        .map(|switch| {
            let shown = ActionMenuSwitch::new(switch.key.as_str(), switch.label.as_str())
                .with_checked(switch.checked);
            let shown = match switch.flag.is_empty() {
                true => shown,
                false => shown.with_flag(switch.flag.as_str()),
            };
            match switch.kind {
                crate::render::SwitchKind::Checkbox => shown,
                crate::render::SwitchKind::Radio => shown.radio(),
            }
        })
        .collect();
    let commands = view
        .commands
        .iter()
        .map(|command| ActionMenuCommand::new(command.key.as_str(), command.label.as_str()))
        .collect();
    // One size for every menu, a picker's share of the pane.
    ActionMenu::new(view.title.as_str(), switches, commands)
        .with_area_share(PICKER_WIDTH_SHARE, PICKER_HEIGHT_SHARE)
}

/// The row at `index`, counting `switches` switches first.
fn row_of(index: usize, switches: usize) -> ActionMenuRow {
    match index.checked_sub(switches) {
        Some(at) => ActionMenuRow::Command(at),
        None => ActionMenuRow::Switch(index),
    }
}

/// The index of `row`, counting `switches` switches first.
fn index_of(row: ActionMenuRow, switches: usize) -> usize {
    match row {
        ActionMenuRow::Command(at) => switches + at,
        ActionMenuRow::Switch(at) => at,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rows_count_the_switches_first_both_ways() {
        assert_eq!(row_of(1, 2), ActionMenuRow::Switch(1));
        assert_eq!(row_of(3, 2), ActionMenuRow::Command(1));
        assert_eq!(index_of(ActionMenuRow::Command(1), 2), 3);
        assert_eq!(index_of(row_of(0, 0), 0), 0);
    }
}
