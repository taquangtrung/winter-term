//! The action menu a tool opens, drawn by misty: the card of switches and
//! commands centred in the focused pane, its row lit where Winter's keys
//! (or the pointer) put it, a picker's share of the pane whatever it
//! lists. The card keeps where it was dragged and the size it grew to
//! while the menu is up; a click on a row types the row's key, and a click
//! outside puts the menu away. A modal layer of the window's view tree,
//! which draws it and hands it the pointer; its keys go on to the window.

use std::cell::RefCell;
use std::rc::Rc;

use misty::view::{Overlay as Layer, held, overlay};
use misty::widgets::{
    ActionMenu, ActionMenuCommand, ActionMenuResponse, ActionMenuRow, ActionMenuSwitch,
};
use misty::{Element, Rect};

use crate::render::ActionMenuView;
use crate::window::App;
use crate::window::picker::{PICKER_HEIGHT_SHARE, PICKER_WIDTH_SHARE};

// ========================================================================
// Data Structures
// ========================================================================

/// What the action menu's card answered an input with, and the row lit
/// under the pointer after it.
#[derive(Clone, Copy, Debug)]
struct MenuAnswer {
    /// What the card answered.
    response: ActionMenuResponse,
    /// The row lit after it, if any.
    selected: Option<ActionMenuRow>,
}

// ========================================================================
// App: the action menu on the window's tree
// ========================================================================

impl App {
    /// Hand the action menu the last frame worked out to its card, before
    /// the window's tree draws it: the card already up when it is the same
    /// menu, a new one otherwise.
    pub(in crate::window) fn dress_action_menu(&mut self) {
        let Some(view) = &self.parts.last_frame.action_menu else {
            self.parts.action_menu = None;
            return;
        };
        let same = self.parts.action_menu_title.as_deref() == Some(view.title.as_str())
            && self
                .parts
                .action_menu
                .as_ref()
                .is_some_and(|card| card.borrow().switches().len() == view.switches.len());
        if !same {
            self.parts.action_menu = Some(Rc::new(RefCell::new(card_of(view))));
            self.parts.action_menu_title = Some(view.title.clone());
        }
        let Some(card) = &self.parts.action_menu else {
            return;
        };
        let mut card = card.borrow_mut();
        for (index, switch) in view.switches.iter().enumerate() {
            card.set_checked(index, switch.checked);
        }
        card.set_selected(row_of(view.selected, view.switches.len()));
    }

    /// Whether the action menu shows.
    pub(in crate::window) fn action_menu_shown(&self) -> bool {
        self.parts.action_menu.is_some()
    }

    /// The action menu as a modal layer of the window's tree, over the pane
    /// it belongs to: the pointer is its everywhere, a press outside it
    /// putting it away, and its keys go on to the window and its tab.
    pub(in crate::window) fn action_menu_layer(&self) -> Option<Layer<'_, App>> {
        let card = self.parts.action_menu.as_ref()?;
        let card = held(card).on_response(
            |card: &ActionMenu, response| {
                let selected = card.selected();
                Some(MenuAnswer { response, selected })
            },
            |app: &mut App, answer| app.answer_action_menu(answer),
        );
        let layer = overlay(Element::from(card))
            .modal()
            .on_dismiss(|app: &mut App, _| {
                app.escape_clicked_outside();
                app.dirty = true;
            });
        let anchor = self.parts.last_frame.action_menu.as_ref()?.anchor_rect;
        Some(match anchor {
            Some((x, y, width, height)) => layer.over_rect(Rect::new(x, y, width, height)),
            None => layer,
        })
    }

    /// Act on what the card answered: a row clicked types its key, a click
    /// outside the card puts the menu away, and the row under the pointer
    /// is selected, as the arrows select it.
    fn answer_action_menu(&mut self, answer: MenuAnswer) {
        let Some(view) = &self.parts.last_frame.action_menu else {
            return;
        };
        let switches = view.switches.len();
        match answer.response {
            ActionMenuResponse::Activated(ActionMenuRow::Command(at)) => {
                if let Some(key) = view.commands.get(at).map(|command| command.key.clone()) {
                    self.press_clicked_key(&key);
                }
            }
            ActionMenuResponse::Activated(ActionMenuRow::Switch(at)) => {
                if let Some(key) = view.switches.get(at).map(|switch| switch.key.clone()) {
                    self.press_clicked_key(&key);
                }
            }
            ActionMenuResponse::Closed => self.escape_clicked_outside(),
            ActionMenuResponse::Handled => {
                let was = view.selected;
                let row = answer.selected.map(|row| index_of(row, switches));
                let Some(row) = row.filter(|row| *row != was) else {
                    return;
                };
                let focused = self.layout().focused();
                if let Some(slot) = self.open_tabs.page_mut(&focused) {
                    slot.page.select_action_menu_row(row);
                }
            }
            // Ignored, or a response misty adds later: nothing to act on.
            _ => return,
        }
        self.dirty = true;
    }

    /// Where the key menu's card was drawn last, as `(x, y, width,
    /// height)`, for the list a command opens to take its place.
    pub(in crate::window) fn action_menu_card_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let rect = self.parts.action_menu.as_ref()?.borrow().card_rect()?;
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
