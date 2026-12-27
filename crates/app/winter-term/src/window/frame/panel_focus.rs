//! What says the keyboard is in a panel rather than among the panes: a line
//! along the panel's edge to the main area and a tint over its switcher while
//! it has the keyboard, and a flash over the whole of it as it takes it. A
//! program busy in the main area draws the eye there, so a panel says it at
//! the edge the two share.

use std::time::Instant;

use misty::view::{Overlay as Layer, canvas, overlay};
use misty::{Element, Frame, Rect, Rgb, Rgba, Theme};

use winter_model::layout::{Edge, Panel};

use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// How opaque the flash is the moment it lights. Fainter than a terminal's
/// flashed line, since it covers the whole panel.
const FLASH_PEAK_ALPHA: f32 = 32.0;

/// How thick the line along the panel's edge is, in logical pixels: as thin
/// as the lines between panes, told from them by its color alone.
const LINE_WIDTH: f32 = 1.0;

/// What screen readers call the layer.
const PANEL_FOCUS_NAME: &str = "Panel Focus";

/// How opaque the tint over the switcher is: its names stay easy to read.
const TINT_ALPHA: u8 = 18;

// ========================================================================
// Data Structures
// ========================================================================

/// The panel with the keyboard, and where it lies.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PanelFocus {
    /// The whole panel, its switcher included.
    area: Rect,
    /// How strongly it is lit for having just taken the keyboard, 0 to 1.
    flash: f32,
    panel: Panel,
    /// How tall its switcher is, along its top.
    switcher_height: f32,
}

// ========================================================================
// PanelFocus Implementations
// ========================================================================

impl PanelFocus {
    /// The line, `width` thick, along the edge the panel shares with the
    /// main area.
    fn line(&self, width: f32) -> Rect {
        let Rect {
            x,
            y,
            width: across,
            height: down,
        } = self.area;
        match self.panel {
            Panel::Bottom => Rect::new(x, y, across, width),
            Panel::Sidebar(Edge::Left) => Rect::new(x + across - width, y, width, down),
            Panel::Sidebar(Edge::Right) => Rect::new(x, y, width, down),
        }
    }

    /// The panel's switcher.
    fn switcher(&self) -> Rect {
        Rect::new(
            self.area.x,
            self.area.y,
            self.area.width,
            self.switcher_height.min(self.area.height),
        )
    }

    /// Draw the marks over the panel, in `accent`.
    fn draw(&self, frame: &mut Frame, accent: Rgb) {
        let flash = (FLASH_PEAK_ALPHA * self.flash).round() as u8;
        if flash > 0 {
            frame.fill_rect(self.area, accent.with_alpha(flash));
        }
        frame.fill_rect(self.switcher(), accent.with_alpha(TINT_ALPHA));
        let width = (LINE_WIDTH * frame.scale_factor() as f32).round().max(1.0);
        frame.fill_rect(self.line(width), Rgba::from(accent));
    }
}

// ========================================================================
// App: the panel with the keyboard
// ========================================================================

impl App {
    /// The marks of the panel with the keyboard, as a layer of the window's
    /// tree; `None` while the keyboard is anywhere else.
    pub(in crate::window) fn panel_focus_layer(&self) -> Option<Layer<'_, App>> {
        let focus = self.panel_focus(Instant::now())?;
        let marks = canvas(move |frame, _, theme: &Theme| focus.draw(frame, theme.accent))
            .name(PANEL_FOCUS_NAME);
        Some(overlay(Element::from(marks)))
    }

    /// The panel keys go to at `now`: none while a pane, a popup, the
    /// Floating Terminal, or another window has them.
    fn panel_focus(&self, now: Instant) -> Option<PanelFocus> {
        let tab = self.active_pane().filter(|_| self.input.focus.window)?;
        let panel = self.layout().panel_of(tab)?;
        let (_, area) = self
            .layout()
            .rects(self.viewport_rect())
            .into_iter()
            .find(|(shown, _)| *shown == tab)?;
        let flash = self
            .input
            .focus
            .flash
            .filter(|flash| flash.tab == tab)
            .and_then(|flash| flash.strength(now))
            .unwrap_or_default();
        Some(PanelFocus {
            area,
            flash,
            panel,
            switcher_height: self.strip_height(),
        })
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    const PANELS: [Panel; 3] = [
        Panel::Bottom,
        Panel::Sidebar(Edge::Left),
        Panel::Sidebar(Edge::Right),
    ];

    #[test]
    fn test_only_the_panel_the_keys_go_to_is_marked() {
        for panel in PANELS {
            let mut app = App::new();
            app.input.focus.window = true;
            let main = app.layout().focused();
            let marked = |app: &App| app.panel_focus(Instant::now()).map(|focus| focus.panel);
            assert_eq!(marked(&app), None, "the keyboard is in a pane");

            app.toggle_panel(panel);
            assert_eq!(marked(&app), Some(panel));

            app.input.focus.window = false;
            assert_eq!(marked(&app), None, "another window has the keys");
            app.input.focus.window = true;

            app.set_focus(main);
            assert_eq!(marked(&app), None, "{panel:?} shows, without the keyboard");
        }
    }

    #[test]
    fn test_a_panel_flashes_as_it_takes_the_keyboard_and_stays_marked_after() {
        let mut app = App::new();
        app.input.focus.window = true;
        app.sync_focus_reports();
        app.toggle_panel(Panel::Bottom);

        let lit = app.panel_focus(Instant::now()).expect("marked");
        assert!(lit.flash > 0.0, "lit as it takes the keyboard");

        let later = Instant::now() + std::time::Duration::from_secs(5);
        let faded = app.panel_focus(later).expect("still marked");
        assert_eq!(faded.flash, 0.0);
    }

    #[test]
    fn test_the_line_lies_along_the_edge_shared_with_the_main_area() {
        let mut app = App::new();
        app.input.focus.window = true;
        for panel in PANELS {
            app.toggle_panel(panel);
            let focus = app.panel_focus(Instant::now()).expect("marked");
            let line = focus.line(LINE_WIDTH);
            let main = app.layout().main_return();
            let (_, pane) = app
                .layout()
                .rects(app.viewport_rect())
                .into_iter()
                .find(|(tab, _)| *tab == main)
                .expect("the main pane shows");
            let gap = match panel {
                Panel::Bottom => line.y - (pane.y + pane.height),
                Panel::Sidebar(Edge::Left) => pane.x - (line.x + line.width),
                Panel::Sidebar(Edge::Right) => line.x - (pane.x + pane.width),
            };
            assert!(gap.abs() <= 2.0, "{panel:?}: {gap} from the main area");
            app.toggle_panel(panel);
        }
    }
}
