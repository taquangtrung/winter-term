//! The status bar as misty's element draws it: the line Winter builds for
//! the focused tab, with the notifier's message and tasks and a tooltip for
//! each part; misty lights its parts and hands back the clicks.

use misty::Element;
use misty::ThemeToken;
use misty::view::{Overlay as Layer, canvas, column, overlay, status_bar};

use super::{BELL_ID, SEGMENT_IDS};

// ========================================================================
// Constants
// ========================================================================

/// How big the status bar's and the tooltips' text is against the
/// terminal's: a step smaller, 13.5 pixels beside the default 15, so they
/// read as bars rather than another line of output.
const SMALL_UI_FONT_RATIO: f32 = 13.5 / 15.0;

/// What screen readers call the status bar's layer.
const STATUS_BAR_NAME: &str = "Status Bar";

use crate::window::App;
use crate::window::frame::view_tree::WindowPart;

// ========================================================================
// App: the status bar misty draws
// ========================================================================

impl App {
    /// The status bar the last frame built, as a layer of the window's
    /// tree along its bottom, on the terminal's own background as part of
    /// the content above it. The bell opens the history, a clickable
    /// segment tells what said it, the progress item shows the tasks as
    /// cards, and its stop button stops the oldest.
    pub(in crate::window) fn status_bar_layer(&self) -> Option<Layer<'_, App>> {
        let drawn = self.parts.last_frame.status.as_ref()?;
        let mut bar = status_bar(drawn.line.clone())
            .background(ThemeToken::Background)
            .icons(&self.parts.status_icons)
            .notifier(&self.parts.notifier)
            .on_click(|app: &mut App, id| app.click_status_part(id))
            .on_cancel_task(|app: &mut App, task| app.cancel_task(task))
            .on_progress(|app: &mut App| {
                app.parts.notifier.show_task_cards();
                app.dirty = true;
            });
        if let Some(font) = &self.parts.status_font {
            bar = bar.font(font);
        }
        for (id, tip) in &drawn.tips {
            bar = bar.tip(id, tip.clone());
        }
        // An empty canvas above it, taking no pointer, holds it at the foot.
        let above = Element::from(canvas(|_, _, _| {})).grow(1.0);
        let bar = Element::from(bar)
            .access_name(STATUS_BAR_NAME)
            .app_region(WindowPart::StatusBar.key());
        Some(overlay(column([above, bar])))
    }

    /// Act on a click on the status bar's part `id`: the bell opens the
    /// history, a segment tells what said it.
    fn click_status_part(&mut self, id: &str) {
        if id == BELL_ID {
            self.open_notifications();
        } else if let Some(index) = SEGMENT_IDS.iter().position(|segment| *segment == id) {
            self.click_status_segment(index);
        }
    }

    /// The font the status bar and the tooltips are drawn in: the
    /// UI font's, a step smaller.
    pub(in crate::window) fn small_ui_font(&self) -> misty::Font {
        self.misty_font_at(self.config.font_size * SMALL_UI_FONT_RATIO)
    }

    /// The height misty draws the status bar at, in its font at the
    /// window's scale; `None` before the window opens.
    pub(in crate::window) fn status_bar_height(&self) -> Option<f32> {
        let window = self.window.as_ref()?;
        let scale_factor = window.scale_factor();
        let metrics = self.small_ui_font().cell_metrics(scale_factor);
        Some(misty::widgets::StatusBar::height(metrics, scale_factor))
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::testing::TestWindow;
    use misty::{ButtonInput, Input, Point, PointerButton};

    use crate::render::Theme;
    use crate::window::App;
    use crate::window::editor::EditorKind;
    use crate::window::frame::view_tree::test_support::draw;

    /// The test window's size.
    const WIDTH: u32 = 1000;
    const HEIGHT: u32 = 700;

    #[test]
    fn test_a_click_on_the_bell_reaches_the_window_through_its_tree() {
        let mut app = App::new();
        let mut window = TestWindow::new(WIDTH, HEIGHT);
        let focused = app.input_tab();
        app.parts.last_frame.status =
            Some(app.build_status_bar(None, &Theme::default(), None, &focused));
        // The bell is the bar's last part, at the window's bottom-right
        // corner, clear of the edge a press resizes the window from.
        let bell = Point::new(WIDTH as f32 - 14.0, HEIGHT as f32 - 10.0);
        draw(&mut app, &window);
        for input in [
            Input::PointerMoved(bell),
            Input::PointerButton(ButtonInput::press(PointerButton::Left, bell)),
            Input::PointerButton(ButtonInput::release(PointerButton::Left, bell)),
        ] {
            app.offer_to_window_parts(&input, &mut window.cx());
        }
        let tab = app.layout().focused();
        let kind = app.open_tabs.page(&tab).map(|slot| slot.kind());
        assert_eq!(kind, Some(EditorKind::Notifications));
    }
}
