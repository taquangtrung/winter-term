//! What says the keyboard is in a panel rather than among the panes: the
//! panes fade a little toward the background for as long as it is, and the
//! panel flashes as it takes it. The eye is on whatever program is busy in
//! the main area, so that is where the sign is.

use std::time::Instant;

use misty::view::{Overlay as Layer, canvas, overlay};
use misty::{Element, Frame, Rect, Rgb, Rgba, Theme};

use winter_model::layout::Region;

use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// How far the panes' text goes toward the background: enough to see beside
/// a panel at full strength, and half of what `dim-inactive` takes, since
/// what a program prints there is still read.
const FADE_SHARE: f32 = 0.2;

/// How opaque the flash is the moment it lights. Fainter than a terminal's
/// flashed line, since it covers the whole panel.
const FLASH_PEAK_ALPHA: f32 = 20.0;

/// What screen readers call the layer.
const PANEL_FOCUS_NAME: &str = "Panel Focus";

// ========================================================================
// Data Structures
// ========================================================================

/// The panel with the keyboard and the panes without it.
#[derive(Clone, Debug, PartialEq)]
struct PanelFocus {
    /// The main area's panes to fade, their strips included; none where
    /// `dim-inactive` dims them already.
    faded: Vec<Rect>,
    /// How strongly the panel is lit for having just taken the keyboard, 0
    /// to 1.
    flash: f32,
    /// The whole panel, its switcher included.
    panel: Rect,
}

// ========================================================================
// PanelFocus Implementations
// ========================================================================

impl PanelFocus {
    /// Draw the fade over the panes and the flash over the panel.
    fn draw(&self, frame: &mut Frame, theme: &Theme) {
        let veil = theme
            .background
            .with_alpha(fade_alpha(theme.foreground, theme.background));
        for pane in &self.faded {
            frame.fill_rect(*pane, veil);
        }
        let flash = (FLASH_PEAK_ALPHA * self.flash).round() as u8;
        if flash > 0 {
            frame.fill_rect(self.panel, theme.foreground.with_alpha(flash));
        }
    }
}

// ========================================================================
// App: the panel with the keyboard
// ========================================================================

impl App {
    /// The fade over the panes and the flash of the panel with the keyboard,
    /// as a layer of the window's tree; `None` while a pane has it.
    pub(in crate::window) fn panel_focus_layer(&self) -> Option<Layer<'_, App>> {
        let focus = self.panel_focus(Instant::now())?;
        let marks =
            canvas(move |frame, _, theme: &Theme| focus.draw(frame, theme)).name(PANEL_FOCUS_NAME);
        Some(overlay(Element::from(marks)))
    }

    /// The panel with the keyboard at `now`. A popup over it or another
    /// window taking the keys changes nothing: they come back to the panel,
    /// and the panes would only flicker.
    fn panel_focus(&self, now: Instant) -> Option<PanelFocus> {
        let focused = self.layout().focused();
        self.layout().panel_of(focused)?;
        let shown = self.layout().rects(self.viewport_rect());
        let panel = shown
            .iter()
            .find(|(tab, _)| *tab == focused)
            .map(|(_, area)| *area)?;
        let faded = shown
            .into_iter()
            .filter(|_| !self.config.dim_inactive)
            .filter(|(tab, _)| self.layout().region_of(*tab) == Some(Region::Main))
            .map(|(_, area)| area)
            .collect();
        let flash = self
            .input
            .focus
            .flash
            .filter(|flash| flash.tab == focused)
            .and_then(|flash| flash.strength(now))
            .unwrap_or_default();
        Some(PanelFocus {
            faded,
            flash,
            panel,
        })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// How opaque a veil of `background` takes `foreground` text
/// [`FADE_SHARE`] of the way to it. The two blend in linear light, where one
/// alpha fades dark text on a light page far more than light on dark.
fn fade_alpha(foreground: Rgb, background: Rgb) -> u8 {
    let light = |color: Rgb| -> f32 {
        let [r, g, b, _] = Rgba::from(color).to_linear();
        r + g + b
    };
    let (from, to) = (light(foreground), light(background));
    let faded = light(foreground.mix(background, FADE_SHARE));
    let share = match (to - from).abs() > f32::EPSILON {
        true => (faded - from) / (to - from),
        false => 0.0,
    };
    (share.clamp(0.0, 1.0) * f32::from(u8::MAX)).round() as u8
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use winter_model::layout::{Edge, Panel};

    use super::*;

    #[test]
    fn test_the_panes_fade_only_while_a_panel_has_the_keyboard() {
        for panel in [
            Panel::Bottom,
            Panel::Sidebar(Edge::Left),
            Panel::Sidebar(Edge::Right),
        ] {
            let mut app = App::new();
            let main = app.layout().focused();
            let faded = |app: &App| app.panel_focus(Instant::now()).map(|focus| focus.faded);
            assert_eq!(faded(&app), None, "the keyboard is in a pane");

            app.toggle_panel(panel);
            let shown = app.layout().rects(app.viewport_rect());
            let pane = shown.iter().find(|(tab, _)| *tab == main).expect("shown").1;
            assert_eq!(faded(&app), Some(vec![pane]), "{panel:?}: the pane alone");

            app.set_focus(main);
            assert_eq!(faded(&app), None, "{panel:?} shows, without the keyboard");
        }
    }

    #[test]
    fn test_panes_dimmed_by_the_setting_are_not_faded_on_top() {
        let mut app = App::new();
        app.config.dim_inactive = true;
        app.toggle_panel(Panel::Bottom);
        let focus = app.panel_focus(Instant::now()).expect("in the panel");
        assert_eq!(focus.faded, []);
    }

    #[test]
    fn test_a_panel_flashes_as_it_takes_the_keyboard_and_the_fade_outlasts_it() {
        let mut app = App::new();
        app.input.focus.window = true;
        app.sync_focus_reports();
        app.toggle_panel(Panel::Bottom);

        let lit = app.panel_focus(Instant::now()).expect("in the panel");
        assert!(lit.flash > 0.0, "lit as it takes the keyboard");

        let later = Instant::now() + Duration::from_secs(5);
        let after = app.panel_focus(later).expect("still in the panel");
        assert_eq!(after.flash, 0.0);
        assert_eq!(after.faded.len(), 1);
    }

    #[test]
    fn test_text_fades_as_far_on_a_dark_page_as_on_a_light_one() {
        let (dark, light) = (Rgb::new(30, 30, 30), Rgb::new(230, 230, 230));
        for (text, page) in [(light, dark), (dark, light)] {
            let seen = page.with_alpha(fade_alpha(text, page)).over(text);
            let moved = f32::from(seen.r.abs_diff(text.r));
            let share = moved / f32::from(page.r.abs_diff(text.r));
            assert!((share - FADE_SHARE).abs() < 0.03, "{text:?}: {share}");
        }
    }
}
