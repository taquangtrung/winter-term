//! The open picker as a layer of the window's view tree, misty's quick pick
//! drawing it: where it goes, its rows' icons and colors, and its side
//! panel, all read from the picker view the frame worked out, are handed to
//! it before the tree draws; the tree hands it the pointer, and the keys go
//! on to the window's picker keys.

use std::collections::HashMap;

use crate::render::PickerPlacement;
use misty::picker::{PickerAct, RowKey};
use misty::view::{Overlay as Layer, held, overlay};
use misty::widgets;
use misty::{AnyIcon, Element, Frame, Rect, Rgb};
use winter_model::layout::TabId;

use super::keys::KEYS;
use crate::window::App;
use crate::window::input::overlay::{Owner, QuickPick};

// ========================================================================
// Constants
// ========================================================================

/// The acts the hints line names.
const HINTED: [PickerAct; 3] = [
    PickerAct::ActionMenu,
    PickerAct::Save,
    PickerAct::TogglePanel,
];

// ========================================================================
// App: the picker drawn by misty
// ========================================================================

impl App {
    /// Hand the open picker what the view the frame worked out says, before
    /// the window's tree draws it in `frame`: where it goes, its rows'
    /// colors and icons, its hints, and its side panel.
    pub(in crate::window) fn dress_picker(&mut self, frame: &Frame) {
        let Some(view) = self.pickers.drawn.take() else {
            return;
        };
        let cell_width = frame.cell_metrics().width;
        let Some(mut quick) = self.parts.quick_pick_mut() else {
            return;
        };
        quick.set_placement(placement(view.placement));
        quick.set_anchor(
            view.anchor
                .map(|(x, y, height)| Rect::new(x, y, cell_width, height)),
        );
        let rows: Vec<RowKey> = quick
            .picker()
            .view()
            .rows
            .iter()
            .map(|shown| shown.row.key)
            .collect();
        let colors: HashMap<RowKey, Vec<(usize, Rgb)>> = rows
            .iter()
            .zip(&view.items)
            .filter(|(_, item)| !item.description_colors.is_empty())
            .map(|(key, item)| (*key, runs(&item.description_colors)))
            .collect();
        quick.set_description_colors(colors);
        // The hints line names the keys of Winter's own table; its words are
        // the short ones Winter's misty theme sets.
        for act in HINTED {
            let Some(binding) = KEYS.bindings.iter().find(|binding| binding.action == act) else {
                continue;
            };
            if let Some(key) = binding.keys.first() {
                quick.set_hint_key(act, *key);
            }
        }
        quick.set_panel(
            view.panel
                .as_ref()
                .map(|panel| panel.lines.clone())
                .unwrap_or_default(),
        );
        load_shown_icons(&quick);
    }

    /// The open picker as a modal layer of the window's tree, over the whole
    /// window, where it places itself: the pointer is its everywhere. Its
    /// keys never reach the tree (`offer_to_view_tree`): the window's chords
    /// come first, then the picker's own table.
    pub(in crate::window) fn picker_layer(&self) -> Option<Layer<'_, App>> {
        let quick = self.parts.quick_cell()?;
        // The window steps its session itself (`tick_picker`), acting on
        // what the step hands back.
        let picker = held(quick).stepped_by_app().on_response(
            |_, reply| Some(reply),
            |app: &mut App, reply| {
                let focused = app.layout().focused();
                app.answer_reply(reply, focused);
            },
        );
        Some(overlay(Element::from(picker)).modal())
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Where a picker belonging to `owner` is drawn: in its action menu's card,
/// on its tab where `rect_of` finds it, docked at the tab's foot `at_bottom`,
/// else centred on the window.
pub(in crate::window) fn picker_placement(
    owner: Owner,
    at_bottom: bool,
    rect_of: impl Fn(TabId) -> Option<(f32, f32, f32, f32)>,
) -> PickerPlacement {
    match owner {
        Owner::Card(card) => PickerPlacement::ActionMenu(card.rect),
        Owner::Tab(tab) => match (rect_of(tab), at_bottom) {
            (Some(rect), true) => PickerPlacement::EditorBottom(rect),
            (Some(rect), false) => PickerPlacement::Pane(rect),
            (None, _) => PickerPlacement::WindowCenter,
        },
        Owner::Window => PickerPlacement::WindowCenter,
    }
}

/// Misty's placement for Winter's.
fn placement(placement: PickerPlacement) -> widgets::PickerPlacement {
    let rect = |(x, y, width, height): (f32, f32, f32, f32)| Rect::new(x, y, width, height);
    match placement {
        PickerPlacement::EditorBottom(pane) => widgets::PickerPlacement::DockedBottom(rect(pane)),
        PickerPlacement::Pane(pane) => widgets::PickerPlacement::CenteredIn(rect(pane)),
        PickerPlacement::ActionMenu(card) => widgets::PickerPlacement::Filling(rect(card)),
        PickerPlacement::WindowCenter => widgets::PickerPlacement::Window,
    }
}

/// Misty's color runs for Winter's.
fn runs(colors: &[(usize, crate::render::ThemeRgb)]) -> Vec<(usize, Rgb)> {
    colors
        .iter()
        .map(|&(count, color)| (count, Rgb::new(color.r, color.g, color.b)))
        .collect()
}

/// Load every icon the picker's rows on screen and their buttons are drawn
/// with. Rows off screen name theirs without loading them.
fn load_shown_icons(quick: &QuickPick) {
    for shown in &quick.picker().view().rows {
        let buttons = shown
            .buttons
            .iter()
            .filter_map(|action| action.button.as_ref());
        for name in shown
            .row
            .icon
            .iter()
            .chain(buttons)
            .filter_map(AnyIcon::name)
        {
            crate::icons::load(name);
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    use misty::Point;
    use misty::testing::TestWindow;
    use winter_model::input::Action;

    use crate::window::ActionMenuCard;
    use crate::window::frame::view_tree::test_support::{click, draw};

    const RECT: (f32, f32, f32, f32) = (10.0, 20.0, 300.0, 200.0);

    #[test]
    fn test_a_picker_is_drawn_on_what_it_belongs_to() {
        let tab = TabId(1);
        let found = |_: TabId| Some(RECT);
        let gone = |_: TabId| None;
        let card = Owner::Card(ActionMenuCard { rect: RECT, tab });
        assert_eq!(
            picker_placement(card, true, found),
            PickerPlacement::ActionMenu(RECT)
        );
        assert_eq!(
            picker_placement(Owner::Tab(tab), true, found),
            PickerPlacement::EditorBottom(RECT)
        );
        assert_eq!(
            picker_placement(Owner::Tab(tab), false, found),
            PickerPlacement::Pane(RECT)
        );
        assert_eq!(
            picker_placement(Owner::Tab(tab), true, gone),
            PickerPlacement::WindowCenter,
            "a tab out of sight leaves it centred"
        );
        assert_eq!(
            picker_placement(Owner::Window, true, found),
            PickerPlacement::WindowCenter
        );
    }

    #[test]
    fn test_the_tree_draws_the_picker_and_a_click_outside_puts_it_away_to_resume() {
        let mut app = App::new();
        let mut window = TestWindow::new(1000, 700);
        let focused = app.layout().focused();
        app.handle_action(Action::TogglePalette, focused);
        app.settle_picker();
        draw(&mut app, &window);
        let area = app
            .parts
            .quick_pick()
            .and_then(|quick| quick.drawn_area())
            .expect("the tree drew the picker");
        // Inside the picker, under its query, it stays open.
        let inside = Point::new(area.x + area.width / 2.0, area.y + 4.0);
        assert!(click(&mut app, &mut window, inside), "the picker's press");
        assert!(app.parts.picker().is_some());
        let outside = Point::new(area.x / 2.0, area.y + area.height / 2.0);
        assert!(click(&mut app, &mut window, outside), "never the panes'");
        assert!(app.parts.picker().is_none(), "put away");
        app.resume_picker();
        assert_eq!(
            app.parts.picker().map(|picker| picker.id().to_string()),
            Some("commands".to_string()),
            "kept whole to resume"
        );
    }
}
