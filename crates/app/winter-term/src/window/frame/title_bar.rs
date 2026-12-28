//! The title bar, drawn by misty: the app's name, the hamburger button or
//! the classic menubar's titles, and, in the borderless style, the window
//! buttons on the side the settings put them, the resize border, and the
//! empty bar that moves the window. Also the tooltip misty hangs under
//! whatever the pointer rests on, in the bar or anywhere else.

use std::cell::RefCell;

use crate::config::{ControlsSide, MenuStyle};
use misty::view::{Overlay as Layer, canvas, overlay};
use misty::widgets::{
    Popup, TitleAlign, TitleBar, TitleBarHit, TitleBarResponse, TooltipPlacement, WindowButtons,
    label_space, label_width,
};
use misty::{CellMetrics, Element, EventCx, Frame, Input, Point, Rect, Theme, Widget};

use crate::config::TitleBarStyle;
use crate::window::App;
use crate::window::appearance::ui_theme;
use crate::window::frame::view_tree::WindowPart;
use crate::window::menus::menu_defs;

// ========================================================================
// Constants
// ========================================================================

/// What the title bar reads: the app's name, whatever the focused pane
/// shows, which its header names.
const TITLE_BAR_LABEL: &str = "Winter";

/// How tall the title bar is, in cells: the height Winter's title bar has
/// had, kept whatever misty's own default becomes.
const TITLE_BAR_HEIGHT_RATIO: f32 = 1.6;

/// The space misty leaves above and below a tooltip's text, and between the
/// tooltip and what it is about, in logical pixels.
const TOOLTIP_PADDING: f32 = 3.0;
const TOOLTIP_GAP: f32 = 2.0;

/// The widest misty lets a tooltip's line run, in label spaces.
const TOOLTIP_MAX_SPACES: f32 = 60.0;

/// How much of what it is about a tooltip opening above may cover, where the
/// window's top leaves it too little room: enough for two lines, as a full
/// path often takes.
const TOOLTIP_MAX_COVER: f32 = 0.7;

/// What screen readers call the tooltip's layer.
const TOOLTIP_NAME: &str = "Tooltip";

/// What screen readers call the title bar's layer.
const TITLE_BAR_NAME: &str = "Title Bar";

/// What screen readers know the title bar's tooltip by.
const TOOLTIP_ID: misty::FocusId = misty::FocusId::new("winter.tooltip");

// ========================================================================
// Data Structures
// ========================================================================

/// What the settings make of the title bar: rebuilt when they change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) struct TitleBarShape {
    /// Where the window buttons go, or that the system draws its own.
    buttons: WindowButtons,
    /// The hamburger button or the classic menubar.
    menu_style: MenuStyle,
}

// ========================================================================
// App: the title bar misty draws
// ========================================================================

impl App {
    /// Build the title bar anew when the settings have changed its shape,
    /// and mark the open menu's title, before the tree draws it.
    pub(in crate::window) fn sync_title_bar(&mut self) {
        let shape = self.title_bar_shape();
        if self.parts.title_bar.as_ref().map(|(had, _)| *had) != Some(shape) {
            self.parts.title_bar = Some((shape, RefCell::new(title_bar_of(shape))));
        }
        let open = self.parts.menus.open;
        if let Some((_, bar)) = &mut self.parts.title_bar {
            bar.get_mut().set_open_menu(open);
        }
    }

    /// The title bar along the window's top, as a layer of the window's
    /// tree; the window hands it the pointer.
    pub(in crate::window) fn title_bar_layer(&self) -> Option<Layer<'_, App>> {
        let (_, bar) = self.parts.title_bar.as_ref()?;
        let bar = canvas(move |frame, _, theme: &Theme| {
            bar.borrow_mut().draw(frame, frame.bounds(), theme);
        })
        .name(TITLE_BAR_NAME);
        Some(overlay(
            Element::from(bar).app_region(WindowPart::TitleBar.key()),
        ))
    }

    /// Hang the tooltip for what the pointer rests on beside it, before the
    /// tree draws it in `frame`; or put it away when it rests on nothing that
    /// has one, a menu is open, or a tab is dragged.
    pub(in crate::window) fn sync_tooltip(&mut self, frame: &mut Frame) {
        // An open menu covers what the pointer rested on, and a tab dragged
        // off its strip has left it.
        let covered = self.parts.menus.dropdown.is_some()
            || self.parts.menus.context.is_some()
            || self.parts.tab_drag.is_some()
            || self.tab_list_open();
        match self.hover_tooltip().filter(|_| !covered) {
            Some(tip) => {
                // One that hangs off the pointer stays where it first rested
                // while it says the same, rather than following the pointer.
                let anchor = match tip.anchor {
                    Some(anchor) if tip.placement == TooltipPlacement::CenteredAbove => {
                        with_room_above(anchor, self.tooltip_room(frame, &tip.text))
                    }
                    Some(anchor) => anchor,
                    None => {
                        let (x, y) = self.input.pointer.cursor_pos;
                        let at = Rect::new(x, y, 1.0, frame.cell_metrics().height);
                        match &self.parts.pointer_tip {
                            Some((text, kept)) if *text == tip.text => *kept,
                            _ => {
                                self.parts.pointer_tip = Some((tip.text.clone(), at));
                                at
                            }
                        }
                    }
                };
                let tooltip = self.parts.tooltip.get_mut();
                tooltip.set_placement(tip.placement);
                tooltip.hover(anchor, tip.text);
            }
            None => {
                self.parts.pointer_tip = None;
                self.parts.tooltip.get_mut().leave();
            }
        }
    }

    /// How much room a tooltip saying `text` takes above what it is about, in
    /// `frame`'s pixels.
    fn tooltip_room(&self, frame: &mut Frame, text: &str) -> f32 {
        let scale_factor = frame.scale_factor();
        let physical = |size: f32| (size * scale_factor as f32).round().max(1.0);
        let theme = ui_theme(self.renderer.as_ref());
        let inset = Popup::inset(&theme.shape, scale_factor);
        let window = frame.bounds().width;
        let mut height = 0.0;
        frame.with_font(&self.small_ui_font(), |frame| {
            let space = label_space(frame, theme);
            let widest = (TOOLTIP_MAX_SPACES * space).min(window - 2.0 * (space.round() + inset));
            let lines = wrapped_lines(text, widest.max(space), |part| {
                label_width(frame, theme, part)
            });
            height = lines as f32 * frame.cell_metrics().height;
        });
        let edge = physical(TOOLTIP_PADDING) + inset;
        (height + 2.0 * edge).ceil() + physical(TOOLTIP_GAP)
    }

    /// The tooltip, as the window tree's top layer.
    pub(in crate::window) fn tooltip_layer(&self) -> Layer<'_, App> {
        let tip = canvas(|frame, _, theme| self.draw_tooltip(frame, theme)).name(TOOLTIP_NAME);
        overlay(Element::from(tip))
    }

    /// Draw the tooltip over `frame`, in the status bar's font, a step
    /// smaller than the text it hangs over, so a tooltip reads as a hint
    /// rather than as more content.
    fn draw_tooltip(&self, frame: &mut Frame, theme: &Theme) {
        let font = self.small_ui_font();
        let mut tooltip = self.parts.tooltip.borrow_mut();
        let bounds = frame.bounds();
        frame.with_font(&font, |frame| tooltip.draw(frame, bounds, theme));
        // Screen readers read it while it shows, as misty's own pages do.
        if let Some((help, rect)) = tooltip.shown() {
            let mut node = misty::accesskit::Node::new(misty::accesskit::Role::Tooltip);
            node.set_label(help);
            frame.access(TOOLTIP_ID, rect, node);
        }
    }

    /// Offer `input` to the title bar; whether it took it. A press at the
    /// window's edge stays Winter's (which keeps the scrollbar beside it),
    /// and so does every press while a dialog is up, which
    /// [`Self::manage_window_at`] answers. The pointer moving is the bar's
    /// to light its buttons by, and still Winter's too.
    pub(in crate::window) fn offer_to_title_bar(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        if let Input::PointerButton(button) = input {
            let (x, y) = (button.position.x, button.position.y);
            if button.pressed
                && (self.parts.dialog_open() || self.edge_resize_direction(x, y).is_some())
            {
                return false;
            }
        }
        let Some((_, bar)) = &mut self.parts.title_bar else {
            return false;
        };
        let answer = bar.get_mut().handle(input, cx);
        let moved = matches!(input, Input::PointerMoved(_) | Input::PointerLeft);
        match answer {
            // Drained after the input into the shared quit path.
            TitleBarResponse::Close => self.runtime.exit.requested = true,
            TitleBarResponse::OpenMenu => self.toggle_menu(0),
            TitleBarResponse::OpenMenuTitle(index) => {
                if self.parts.menus.open != Some(index) {
                    self.toggle_menu(index);
                }
                return true;
            }
            TitleBarResponse::Handled | TitleBarResponse::Tabs(_) => {}
            TitleBarResponse::Ignored => return false,
            // A response misty adds later is none the title bar acts on.
            _ => return false,
        }
        self.dirty = true;
        !moved
    }

    /// How tall the title bar is, in the font of the last frame (Winter's
    /// own cells before the first).
    pub(in crate::window) fn title_bar_height(&self) -> f32 {
        let metrics = self
            .window
            .as_ref()
            .and_then(|window| window.cell_metrics());
        let metrics = metrics.or_else(|| {
            let (width, height) = self.renderer.as_ref()?.cell_size();
            Some(CellMetrics {
                baseline: height,
                height,
                width,
            })
        });
        metrics.map_or(0.0, |metrics| sized_title_bar().bar_height(metrics))
    }

    /// What the title bar has at `(x, y)` as it was last drawn, or `None`
    /// off it.
    pub(in crate::window) fn title_bar_hit(&self, x: f32, y: f32) -> Option<TitleBarHit> {
        let (_, bar) = self.parts.title_bar.as_ref()?;
        bar.borrow().hit_test(Point::new(x, y))
    }

    /// Where the open menu drops from: its title, or the hamburger button.
    pub(in crate::window) fn menu_anchor(&self, index: usize) -> Option<Rect> {
        let (_, bar) = self.parts.title_bar.as_ref()?;
        let bar = bar.borrow();
        match self.config.menu_style {
            MenuStyle::Classic => bar.menu_title(index),
            MenuStyle::Modern => bar.menu_button(),
        }
    }

    /// The title bar the settings ask for.
    fn title_bar_shape(&self) -> TitleBarShape {
        let buttons = match (
            self.config.title_bar_style,
            self.config.window_controls_side,
        ) {
            (TitleBarStyle::System, _) => WindowButtons::None,
            (TitleBarStyle::Modern, ControlsSide::Left) => WindowButtons::Left,
            (TitleBarStyle::Modern, ControlsSide::Right) => WindowButtons::Right,
        };
        TitleBarShape {
            buttons,
            menu_style: self.config.menu_style,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// How many lines `text` wraps to in lines `room` wide, as `width` measures
/// it: at spaces, and inside a word too long for a line.
fn wrapped_lines(text: &str, room: f32, width: impl Fn(&str) -> f32) -> usize {
    text.lines()
        .map(|paragraph| {
            let mut lines = 1;
            let mut line = String::new();
            for word in paragraph.split_inclusive(' ') {
                if width(format!("{line}{word}").trim_end()) <= room {
                    line.push_str(word);
                    continue;
                }
                if !line.is_empty() {
                    lines += 1;
                    line.clear();
                }
                for ch in word.chars() {
                    line.push(ch);
                    if width(line.trim_end()) > room && line.chars().count() > 1 {
                        lines += 1;
                        line = ch.to_string();
                    }
                }
            }
            lines
        })
        .sum()
}

/// `anchor` with its top lowered to leave `room` above it. The title bar is a
/// few pixels short of a tooltip's height, which would send the tooltip of a
/// tab under it down over the tab's content. Unchanged where that would cover
/// too much of `anchor`, whose tooltip then opens under it.
fn with_room_above(anchor: Rect, room: f32) -> Rect {
    let cover = room - anchor.y;
    match cover > 0.0 && cover <= anchor.height * TOOLTIP_MAX_COVER {
        true => Rect::new(anchor.x, room, anchor.width, anchor.height - cover),
        false => anchor,
    }
}

/// A title bar at Winter's height, for measuring before one is drawn.
fn sized_title_bar() -> TitleBar {
    let mut bar = TitleBar::new(TITLE_BAR_LABEL);
    bar.set_height_ratio(Some(TITLE_BAR_HEIGHT_RATIO));
    bar
}

/// Misty's title bar of `shape`.
fn title_bar_of(shape: TitleBarShape) -> TitleBar {
    let bar = sized_title_bar()
        .with_window_buttons(shape.buttons)
        .with_title_align(TitleAlign::Center);
    match shape.menu_style {
        MenuStyle::Classic => {
            let titles = menu_defs(MenuStyle::Classic)
                .iter()
                .map(|menu| menu.title.to_string())
                .collect();
            bar.with_menus(titles)
        }
        MenuStyle::Modern => bar.with_menu_button(),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use misty::testing::TestWindow;
    use misty::widgets::Tooltip;

    use super::*;
    use crate::window::tabbar::NO_BREAK_SPACE;

    const SHORT: &str = "New Tab";

    /// A path too long for one line.
    const LONG: &str = "Text Editor: ~/Workspace/working/winter/crates/app/winter-term/src/\
                        window/frame/title_bar.rs";

    /// Where `app` draws a tooltip saying `text` about `tab`, opening above it.
    fn drawn_tooltip(app: &mut App, tab: Rect, text: &str) -> Rect {
        let mut frame = TestWindow::new(800, 600).frame();
        let anchor = with_room_above(tab, app.tooltip_room(&mut frame, text));
        let mut tooltip = Tooltip::new()
            .with_delay(Duration::ZERO)
            .with_placement(TooltipPlacement::CenteredAbove);
        tooltip.hover(anchor, text);
        app.parts.tooltip = RefCell::new(tooltip);
        app.draw_tooltip(&mut frame, ui_theme(None));
        let tooltip = app.parts.tooltip.borrow();
        tooltip.shown().expect("drawn").1
    }

    #[test]
    fn test_a_tab_s_tooltip_opens_above_it_under_the_title_bar() {
        // Regression: the title bar is a few pixels shorter than a tooltip,
        // so misty opened it under the tab instead.
        for size in [12.0, 14.0, 15.0, 20.0] {
            let mut app = App::new();
            app.config.font_size = size;
            let frame = TestWindow::new(800, 600).frame();
            let cell = frame.cell_metrics_of(&app.misty_font_at(size));
            let bar = sized_title_bar().bar_height(cell);
            let tab = Rect::new(200.0, bar, 160.0, bar);
            let short = drawn_tooltip(&mut app, tab, SHORT);
            let long = LONG.replace(' ', NO_BREAK_SPACE);
            let long = drawn_tooltip(&mut app, tab, &long);
            assert!(long.height > short.height, "{size}: the path wraps");
            for tip in [short, long] {
                assert!(tip.y >= 0.0 && tip.y < tab.y, "{size}: {tip:?}");
                let covered = tip.y + tip.height - tab.y;
                assert!(
                    covered <= tab.height * TOOLTIP_MAX_COVER,
                    "{size}: {tip:?} covers {tab:?}"
                );
            }
        }
    }

    #[test]
    fn test_a_tooltip_covers_its_tab_only_where_the_window_s_top_is_near() {
        let mut app = App::new();
        let low = Rect::new(200.0, 300.0, 160.0, 28.0);
        let tip = drawn_tooltip(&mut app, low, SHORT);
        assert!(tip.y + tip.height <= low.y, "clear above it: {tip:?}");
        // With the system's title bar the strip is the window's top.
        let top = Rect::new(200.0, 0.0, 160.0, 28.0);
        let tip = drawn_tooltip(&mut app, top, SHORT);
        assert!(tip.y >= top.height, "under it: {tip:?}");
    }
}
