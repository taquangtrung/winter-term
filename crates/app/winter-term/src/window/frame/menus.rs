//! The menus, drawn by misty: the menubar's open menu dropped from its title
//! (or the hamburger button), with its submenus, and the right-click context
//! menu at the pointer. While one is open it takes every pointer input and
//! the keys it moves by (the arrows, Enter, Escape); a choice runs its
//! command, and a press outside puts the menu away.

use misty::view::{Overlay as Layer, canvas, overlay};
use misty::widgets::{MenuResponse, TitleBarHit};
use misty::{Element, EventCx, Frame, Input, Theme, Widget};

use crate::window::App;
use crate::window::frame::view_tree::WindowPart;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers call the menus' layer.
const MENUS_NAME: &str = "Menus";

// ========================================================================
// App: the menus misty draws
// ========================================================================

impl App {
    /// The open menus, as a layer of the window's tree over the rest; the
    /// window hands them the keys they move by and the pointer.
    pub(in crate::window) fn menus_layer(&self) -> Option<Layer<'_, App>> {
        let menus = &self.parts.menus;
        if menus.dropdown.is_none() && menus.context.is_none() {
            return None;
        }
        let menus = canvas(|frame, _, theme| self.draw_menus(frame, theme)).name(MENUS_NAME);
        Some(overlay(
            Element::from(menus).app_region(WindowPart::Menus.key()),
        ))
    }

    /// Draw the open menus over `frame`.
    fn draw_menus(&self, frame: &mut Frame, theme: &Theme) {
        let area = frame.bounds();
        if let Some(menu) = &self.parts.menus.dropdown {
            menu.borrow_mut().draw(frame, area, theme);
        }
        if let Some(menu) = &self.parts.menus.context {
            menu.borrow_mut().draw(frame, area, theme);
        }
    }

    /// Hand `input` to the open menu; whether it took it. A press outside
    /// the context menu goes on to what it landed on (a right press opens
    /// the menu there again); one outside the menubar's menu goes on only
    /// to another of the bar's elements, so a press on another title opens
    /// that menu.
    pub(in crate::window) fn offer_to_menus(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        if let Some(menu) = &mut self.parts.menus.context {
            return match menu.get_mut().handle(input, cx) {
                MenuResponse::Activated(index) => {
                    let action = self.parts.menus.context_actions.get(index).cloned();
                    self.close_context_menu();
                    if let Some(action) = action {
                        self.run_context_action(action);
                    }
                    true
                }
                MenuResponse::Closed => {
                    self.close_context_menu();
                    !matches!(input, Input::PointerButton(_))
                }
                MenuResponse::Handled => true,
                MenuResponse::Ignored => false,
                // A response misty adds later is none the menu acts on.
                _ => false,
            };
        }
        let Some(menu) = &mut self.parts.menus.dropdown else {
            return false;
        };
        match menu.get_mut().handle(input, cx) {
            MenuResponse::Activated(command) => {
                self.close_menu();
                let focused = self.layout().focused();
                self.run_command(command, focused);
                true
            }
            MenuResponse::Closed => {
                let passes = match input {
                    Input::PointerButton(button) => {
                        let (x, y) = (button.position.x, button.position.y);
                        let hit = self.title_bar_hit(x, y);
                        let own = hit == Some(TitleBarHit::MenuButton)
                            || self.parts.menus.open.map(TitleBarHit::MenuTitle) == hit;
                        y < self.top_bars_height() && !own
                    }
                    _ => false,
                };
                self.close_menu();
                !passes
            }
            MenuResponse::Handled => true,
            MenuResponse::Ignored => false,
            // A response misty adds later is none the menu acts on.
            _ => false,
        }
    }
}
