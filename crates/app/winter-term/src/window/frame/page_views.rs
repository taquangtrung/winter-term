//! The pages misty draws as views in their panes ([`Page::is_view`]): the
//! frame leaves a view page's body to it, and it takes the pointer over
//! its body and the keys while its tab has the focus before Winter's own
//! dispatch does, which gets what it leaves. What it asks of the window
//! goes the way every page's requests go.
//!
//! [`Page::is_view`]: winter_model::editor::Page::is_view

use std::time::Instant;

use misty::view::{Overlay as Layer, canvas, overlay};
use misty::{AccessAction, Element, EventCx, Frame, Input, Rect, Theme};

use winter_model::layout::TabId;

use crate::render::{focused, unfocused};
use crate::window::App;
use crate::window::frame::view_tree::WindowPart;
use crate::worklog::Stage;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers call the layer of the pages drawn as views.
const PAGE_VIEWS_NAME: &str = "Pages";

// ========================================================================
// App: the pages misty draws
// ========================================================================

impl App {
    /// Do what a screen reader's `action` asks of the page it names among
    /// those drawn as views, carrying out what came of it as a press would,
    /// a click putting the keyboard in that pane; whether a page took it.
    pub(in crate::window) fn page_views_access_action(&mut self, action: AccessAction) -> bool {
        for (tab, _) in self.shown_page_views() {
            let outcome = self
                .open_tabs
                .page_mut(&tab)
                .and_then(|slot| slot.page.view_access_action(action.clone()));
            if let Some(outcome) = outcome {
                if let AccessAction::Click(_) = action {
                    self.set_focus(tab);
                }
                self.act_on_editor_outcome(tab, outcome);
                return true;
            }
        }
        false
    }

    /// Each tab a pane shows that is a view, and the body it is drawn in.
    fn shown_page_views(&self) -> Vec<(TabId, Rect)> {
        self.pane_rects()
            .into_iter()
            .filter(|(tab, _)| {
                self.open_tabs
                    .page(tab)
                    .is_some_and(|slot| slot.page.is_view())
            })
            .collect()
    }

    /// The view pages the panes show, as a layer of the window's tree; the
    /// window hands them the pointer and the keys.
    pub(in crate::window) fn page_views_layer(&self) -> Option<Layer<'_, App>> {
        if self.shown_page_views().is_empty() {
            return None;
        }
        let pages =
            canvas(|frame, _, theme| self.draw_page_views(frame, theme)).name(PAGE_VIEWS_NAME);
        Some(overlay(
            Element::from(pages).app_region(WindowPart::PageViews.key()),
        ))
    }

    /// Draw every view page a pane shows over `frame`, in its pane's body:
    /// the one with the keyboard in `theme` focused, its scrollbars kept in
    /// sight, the rest in it unfocused, so their selections dim and say the
    /// keys go elsewhere.
    fn draw_page_views(&self, frame: &mut Frame, theme: &Theme) {
        let focused = focused(theme);
        let unfocused = unfocused(theme);
        let keyboard = self.active_pane().filter(|_| self.input.focus.window);
        for (tab, body) in self.shown_page_views() {
            let theme = match keyboard == Some(tab) {
                true => &focused,
                false => &unfocused,
            };
            if let Some(mut page) = self.open_tabs.page_to_draw(&tab) {
                // Named while it draws, for a hang's report.
                let name = page.type_name();
                crate::watchdog::drawing(Some(name));
                // A page laid out taller than its pane stops at its edges.
                crate::watchdog::within(Stage::for_page("draw page", name), || {
                    frame.clipped(body, |frame| page.draw_view(frame, body, theme));
                });
                crate::watchdog::drawing(None);
            }
        }
    }

    /// Hand `input` to the view page it is for: a key while its tab has
    /// the focus, the pointer while over its body. Whether it took it; what
    /// it asks of the window is carried out at once.
    pub(in crate::window) fn offer_to_page_views(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        let pointer = matches!(
            input,
            Input::PointerButton(_) | Input::PointerMoved(_) | Input::PointerLeft | Input::Wheel(_)
        );
        if pointer && self.input.pointer.divider_drag.is_some() {
            return false;
        }
        if let Input::PointerButton(button) = input
            && button.pressed
            && self
                .layout()
                .divider_at(button.position.x, button.position.y, self.viewport_rect())
                .is_some()
        {
            return false;
        }
        let focused = self.active_pane();
        let shown = self.shown_page_views();
        // A page the pointer left hears so, for its hovers and tooltip.
        if let Input::PointerMoved(_) | Input::PointerLeft = input {
            let over = match input {
                Input::PointerMoved(point) => shown
                    .iter()
                    .find(|(_, body)| body.contains(*point))
                    .map(|(tab, _)| *tab),
                _ => None,
            };
            let left = std::mem::replace(&mut self.input.pointer.over_page, over);
            if let Some(left) = left.filter(|left| Some(*left) != over)
                && let Some(slot) = self.open_tabs.page_mut(&left)
            {
                slot.page.view_input(&Input::PointerLeft, cx);
                self.dirty = true;
            }
        }
        let target = shown.into_iter().find(|(tab, body)| match input {
            Input::Key(_) | Input::KeyReleased(_) | Input::Ime(_) => focused == Some(*tab),
            Input::PointerButton(button) => body.contains(button.position),
            Input::Wheel(wheel) => body.contains(wheel.position),
            Input::PointerMoved(point) => body.contains(*point),
            _ => false,
        });
        let Some((tab, _)) = target else {
            return false;
        };
        let outcome = self
            .open_tabs
            .page_mut(&tab)
            .and_then(|slot| slot.page.view_input(input, cx));
        let Some(outcome) = outcome else {
            return false;
        };
        if matches!(input, Input::PointerButton(button) if button.pressed) {
            self.set_focus(tab);
        }
        self.act_on_editor_outcome(tab, outcome);
        self.dirty = true;
        // The pointer moving is still Winter's, for its hovers.
        !matches!(input, Input::PointerMoved(_))
    }

    /// When the view pages shown next need drawing for an animation or a
    /// timer of theirs.
    pub(in crate::window) fn page_views_deadline(
        &mut self,
        cx: &mut EventCx<'_>,
    ) -> Option<Instant> {
        self.shown_page_views()
            .into_iter()
            .filter_map(|(tab, _)| self.open_tabs.page_mut(&tab)?.page.view_about_to_wait(cx))
            .min()
    }
}
