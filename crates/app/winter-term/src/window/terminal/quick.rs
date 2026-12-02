//! The Quick Terminal: one terminal over the middle of the window, for a
//! command run beside the work without a tab of its own. `Terminal: Toggle
//! Quick Terminal` shows it, and again puts it away; put away, its program
//! goes on out of sight, and the next toggle brings back the same terminal.
//! It lives among the open tabs but in no pane, so it never clutters a
//! strip; its shell exiting ends it, and the next toggle starts a fresh one.
//! A header across its top names it, as a picker's does, its close button
//! putting it away.

use misty::widgets::{Popup, draw_popup_close};
use misty::{
    CellMetrics, Emphasis, Frame, Input, Paragraph, Point, PointerButton, Rect, Span, TextColor,
    ThemeToken,
};

use winter_model::input::Action;
use winter_model::layout::TabId;
use winter_terminal::session::Terminal;

use crate::render::PanePaint;
use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// The share of the panes' band the Quick Terminal takes, across and down.
const SHARE: (f32, f32) = (0.8, 0.7);

/// The room between the Quick Terminal's frame and its text, in logical
/// pixels.
const INSET: f32 = 8.0;

/// The thickness of the line under its header, in logical pixels.
const HEADER_LINE: f32 = 1.0;

/// How far in from the header's left end its title starts, in cells, as a
/// picker's does.
const TITLE_INSET_CELLS: f32 = 1.0;

// ========================================================================
// Data Structures
// ========================================================================

/// The window's Quick Terminal, once one has been opened.
pub(in crate::window) struct QuickTerminal {
    /// Where its header's close button was drawn last, once it was.
    pub(in crate::window) close: Option<Rect>,
    /// Whether the pointer is over the close button.
    pub(in crate::window) close_hovered: bool,
    /// Whether it is over the window now.
    pub(in crate::window) shown: bool,
    /// Its terminal among the open tabs, in no pane.
    pub(in crate::window) tab: TabId,
}

/// The Quick Terminal as the last frame resolved it, for misty to draw.
pub(in crate::window) struct QuickPaint {
    /// The frame around it.
    pub(in crate::window) frame: Rect,
    /// Its cells.
    pub(in crate::window) paint: PanePaint,
    /// What its header calls it: its terminal's title.
    pub(in crate::window) title: String,
}

// ========================================================================
// App: the Quick Terminal
// ========================================================================

impl App {
    /// `Terminal: Toggle Quick Terminal`: put the Quick Terminal away when
    /// it shows, else show it, starting one when there is none.
    pub(in crate::window) fn toggle_quick_terminal(&mut self) {
        let alive = self
            .parts
            .quick
            .as_ref()
            .filter(|quick| self.open_tabs.terminal(&quick.tab).is_some())
            .map(|quick| quick.shown);
        match alive {
            Some(true) => self.hide_quick_terminal(),
            Some(false) => {
                if let Some(quick) = &mut self.parts.quick {
                    quick.shown = true;
                }
                self.resize_quick_terminal();
            }
            None => self.open_quick_terminal(),
        }
        self.dirty = true;
    }

    /// Start a shell in the folder of the tab worked in and show it as the
    /// Quick Terminal.
    fn open_quick_terminal(&mut self) {
        let (cols, rows) = self
            .renderer
            .as_ref()
            .map(|renderer| renderer.grid_size_for(self.quick_terminal_text()))
            .unwrap_or_else(|| self.focused_grid_size());
        let shell = self.config.active_shell().map(String::from);
        let scrollback = self
            .config
            .scrollback_lines
            .unwrap_or(winter_emulator::MAX_SCROLLBACK);
        let cwd = self.focused_start_cwd();
        if let Some(terminal) = self.spawn_terminal_or_notify(
            cols.max(1),
            rows.max(1),
            shell.as_deref(),
            scrollback,
            cwd.as_deref(),
        ) {
            self.show_new_quick_terminal(terminal);
        }
    }

    /// Show `terminal` as the Quick Terminal, ending any it replaces.
    pub(in crate::window) fn show_new_quick_terminal(&mut self, terminal: Terminal) {
        if let Some(old) = self.parts.quick.take() {
            self.drop_tab_state(old.tab);
        }
        let tab = self.alloc_tab_id();
        self.open_tabs.insert_terminal(tab, terminal);
        self.parts.quick = Some(QuickTerminal {
            close: None,
            close_hovered: false,
            shown: true,
            tab,
        });
        self.resize_quick_terminal();
    }

    /// Put the Quick Terminal out of sight, its program still running.
    pub(in crate::window) fn hide_quick_terminal(&mut self) {
        if let Some(quick) = &mut self.parts.quick {
            quick.shown = false;
        }
        self.parts.drawn_quick = None;
        self.dirty = true;
    }

    /// The Quick Terminal's tab while it shows: it has the keyboard then.
    pub(in crate::window) fn quick_terminal_shown(&self) -> Option<TabId> {
        self.parts
            .quick
            .as_ref()
            .filter(|quick| quick.shown)
            .map(|quick| quick.tab)
    }

    /// Whether `tab` is the Quick Terminal's, shown or not.
    pub(in crate::window) fn is_quick_terminal(&self, tab: TabId) -> bool {
        self.parts
            .quick
            .as_ref()
            .is_some_and(|quick| quick.tab == tab)
    }

    /// Where the Quick Terminal's frame goes: centered in the panes' band,
    /// a share of it each way.
    pub(in crate::window) fn quick_terminal_frame(&self) -> Rect {
        let band = self.viewport_rect();
        let (width, height) = (band.width * SHARE.0, band.height * SHARE.1);
        Rect::new(
            (band.x + (band.width - width) / 2.0).round(),
            (band.y + (band.height - height) / 2.0).round(),
            width.round(),
            height.round(),
        )
    }

    /// Where the Quick Terminal's text goes: its frame under its header,
    /// less the inset.
    pub(in crate::window) fn quick_terminal_text(&self) -> Rect {
        let frame = self.quick_terminal_frame();
        let inset = self
            .renderer
            .as_ref()
            .map_or(INSET, |renderer| INSET * renderer.scale_factor() as f32)
            .round();
        let top = self.quick_header_height() + inset;
        Rect::new(
            frame.x + inset,
            frame.y + top,
            (frame.width - 2.0 * inset).max(1.0),
            (frame.height - top - inset).max(1.0),
        )
    }

    /// How tall the Quick Terminal's header is: a popup header's height, as
    /// the picker's, for the window's cells.
    fn quick_header_height(&self) -> f32 {
        let (width, height) = self
            .renderer
            .as_ref()
            .map_or((0.0, 0.0), |renderer| renderer.cell_size());
        Popup::header_height(CellMetrics {
            baseline: 0.0,
            height,
            width,
        })
    }

    /// Fit the shown Quick Terminal's grid to its frame, as the window's size
    /// or font says.
    pub(in crate::window) fn resize_quick_terminal(&mut self) {
        let Some(tab) = self.quick_terminal_shown() else {
            return;
        };
        let Some(renderer) = &self.renderer else {
            return;
        };
        let (cols, rows) = renderer.grid_size_for(self.quick_terminal_text());
        if let Some(terminal) = self.open_tabs.terminal_mut(&tab) {
            terminal.resize(cols, rows);
        }
    }

    /// The tab worked in, which keys and commands act on: the Quick Terminal
    /// while it shows, else the focused tab.
    pub(in crate::window) fn key_target(&self) -> TabId {
        self.quick_terminal_shown()
            .unwrap_or_else(|| self.layout().focused())
    }

    /// `action` sent to `focused` and the tab it is for: one that arranges
    /// the panes or their tabs puts a shown Quick Terminal away and acts on
    /// the focused tab, and closing the Quick Terminal only puts it away;
    /// `None` when nothing is left to do.
    pub(in crate::window) fn quick_terminal_yields(
        &mut self,
        action: &Action,
        focused: TabId,
    ) -> Option<TabId> {
        if self.quick_terminal_shown() != Some(focused) {
            return Some(focused);
        }
        match action {
            Action::CloseTab(None) => {
                self.hide_quick_terminal();
                None
            }
            action if arranges_panes(action) => {
                self.hide_quick_terminal();
                Some(self.layout().focused())
            }
            _ => Some(focused),
        }
    }

    /// Hand `input` to a shown Quick Terminal: a press outside it puts it
    /// away, and the pointer goes no further while it shows; whether it
    /// took `input`.
    pub(in crate::window) fn offer_to_quick_terminal(&mut self, input: &Input) -> bool {
        if self.quick_terminal_shown().is_none() {
            return false;
        }
        let on_close = |at: Point| {
            self.parts
                .quick
                .as_ref()
                .and_then(|quick| quick.close)
                .is_some_and(|close| close.contains(at))
        };
        match input {
            Input::PointerButton(press)
                if press.pressed
                    && press.button == PointerButton::Left
                    && (on_close(press.position)
                        || !self.quick_terminal_frame().contains(press.position)) =>
            {
                self.hide_quick_terminal();
                true
            }
            Input::PointerMoved(at) => {
                let hovered = on_close(*at);
                self.light_quick_close(hovered);
                true
            }
            Input::PointerLeft => {
                self.light_quick_close(false);
                false
            }
            Input::PointerButton(_) | Input::Wheel(_) => true,
            _ => false,
        }
    }

    /// Light the Quick Terminal's close button, or not, as the pointer is
    /// over it.
    fn light_quick_close(&mut self, hovered: bool) {
        if let Some(quick) = self.parts.quick.as_mut()
            && quick.close_hovered != hovered
        {
            quick.close_hovered = hovered;
            self.dirty = true;
        }
    }

    /// End the Quick Terminal if `tab`, its shell having exited, is its;
    /// whether it was.
    pub(in crate::window) fn reap_quick_terminal(&mut self, tab: TabId) -> bool {
        if !self.is_quick_terminal(tab) {
            return false;
        }
        self.parts.quick = None;
        self.parts.drawn_quick = None;
        self.drop_tab_state(tab);
        self.dirty = true;
        true
    }

    /// Draw the shown Quick Terminal the last frame resolved over `frame`:
    /// a floating box in the terminal's background, headed by its title and
    /// close button, its cells inside.
    pub(in crate::window) fn draw_quick_terminal(&mut self, frame: &mut Frame) {
        let header_height = self.quick_header_height();
        let hovered = self
            .parts
            .quick
            .as_ref()
            .is_some_and(|quick| quick.close_hovered);
        let (Some(quick), Some(renderer)) = (&self.parts.drawn_quick, &self.renderer) else {
            return;
        };
        let theme = renderer.misty_theme();
        let background = renderer.theme().background;
        let style = theme.shape.floating_box(
            misty::Rgb::new(background.r, background.g, background.b),
            theme.border,
            renderer.scale_factor(),
        );
        frame.draw_box(quick.frame, &style);
        let paint = &quick.paint;
        let origin = Point::new(paint.origin.0, paint.origin.1);
        frame.clipped(quick.frame, |frame| {
            frame.draw_cells_in(paint, origin, &renderer.grid_font(), theme);
            for fill in &paint.fills {
                frame.fill_rect(fill.rect, fill.color);
            }
        });
        let scale_factor = renderer.scale_factor();
        let strip =
            Popup::with_rect(quick.frame).header_strip(&theme.shape, scale_factor, header_height);
        let line = (HEADER_LINE * scale_factor as f32).round().max(1.0);
        let under = Rect::new(strip.x, strip.y + strip.height - line, strip.width, line);
        frame.overlay(|frame| frame.fill_rect(under, theme.border));
        let close = draw_popup_close(frame, theme, strip, hovered);
        // The title as a picker heads itself: on the box's own color, a cell
        // in from the left, centered above the line, cut short of the close
        // button.
        let span = Span::new(
            quick.title.as_str(),
            TextColor::Token(ThemeToken::Foreground),
        );
        let title = Paragraph::new().with(match theme.emphasis {
            Emphasis::Bold => span.bold(),
            _ => span,
        });
        let width = frame.paragraph_width(&title).ceil() + 1.0;
        let height = frame.measure_paragraph(&title, width);
        let inner_height = (strip.height - line).max(0.0);
        let x = strip.x + (TITLE_INSET_CELLS * frame.cell_metrics().width).round();
        let y = (strip.y + (inner_height - height) / 2.0).round();
        let room = Rect::new(strip.x, strip.y, (close.x - strip.x).max(0.0), inner_height);
        frame.overlay(|frame| {
            frame.clipped(room, |frame| {
                frame.draw_paragraph(&title, Rect::new(x, y, width, height), theme);
            });
        });
        if let Some(quick) = self.parts.quick.as_mut() {
            quick.close = Some(close);
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether `action` arranges the panes or the tabs in them, which the Quick
/// Terminal, in no pane, makes way for.
fn arranges_panes(action: &Action) -> bool {
    matches!(
        action,
        Action::ClosePane
            | Action::CloseOtherPanes
            | Action::CloseOtherTabs
            | Action::CloseTabsToLeft
            | Action::CloseTabsToRight
            | Action::CloseTab(Some(_))
            | Action::ClosePaneByIndex(_)
            | Action::FocusPane(_)
            | Action::FocusPaneByIndex(_)
            | Action::GotoTab(_)
            | Action::MoveTabLeft
            | Action::MoveTabRight
            | Action::MoveTabToPane(_)
            | Action::NewTerminal
            | Action::NewWindow
            | Action::NextTab
            | Action::PrevTab
            | Action::SplitPane(_)
            | Action::TogglePaneSwitcher
            | Action::ZoomPane
    )
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    use misty::{ButtonInput, Mods};
    use winter_model::input::{Key, KeyCode};
    use winter_model::mode::Mode;
    use winter_pty::CommandBuilder;

    use crate::window::test_support::{app_pane_and_id, idle_terminal, insert_dead_pane};

    #[test]
    fn test_toggling_hides_and_brings_back_the_same_terminal_in_no_pane() {
        let (mut app, pane) = app_pane_and_id();
        app.show_new_quick_terminal(idle_terminal());
        let tab = app.quick_terminal_shown().expect("shown");
        assert!(!app.layout().contains(tab), "in no pane");
        assert_eq!(app.key_target(), tab, "it has the keyboard");

        app.toggle_quick_terminal();
        assert_eq!(app.quick_terminal_shown(), None, "put away");
        assert!(app.open_tabs.terminal(&tab).is_some(), "still running");
        assert_eq!(app.key_target(), pane, "keys go back to the pane");

        app.toggle_quick_terminal();
        assert_eq!(app.quick_terminal_shown(), Some(tab), "the same terminal");
    }

    #[test]
    fn test_its_key_puts_it_away_from_inside_and_typing_reaches_it() {
        let (mut app, _) = app_pane_and_id();
        let terminal = Terminal::with_command(40, 10, CommandBuilder::new("cat"), 1000)
            .expect("test terminal spawn");
        app.show_new_quick_terminal(terminal);
        let tab = app.quick_terminal_shown().expect("shown");
        app.open_tabs.set_mode(&tab, Mode::Insert);
        let key = |code, ctrl| Key {
            alt: false,
            code,
            ctrl,
            shift: false,
            sup: false,
        };

        app.route_key(true, key(KeyCode::Char('a'), false));
        assert_eq!(
            app.input.keys.forwarded.get(&KeyCode::Char('a')),
            Some(&tab),
            "a letter typed goes to the Quick Terminal"
        );
        app.route_key(false, key(KeyCode::Char('a'), false));

        app.route_key(true, key(KeyCode::Char('`'), true));
        assert_eq!(app.quick_terminal_shown(), None, "C-` puts it away");
    }

    #[test]
    fn test_arranging_the_panes_puts_it_away_and_closing_it_only_hides_it() {
        let (mut app, pane) = app_pane_and_id();
        app.show_new_quick_terminal(idle_terminal());
        let tab = app.quick_terminal_shown().expect("shown");

        assert_eq!(
            app.quick_terminal_yields(&Action::CloseTab(None), tab),
            None
        );
        assert_eq!(app.quick_terminal_shown(), None, "closing hides it");
        assert!(app.layout().contains(pane), "the pane under it stays");

        app.toggle_quick_terminal();
        assert_eq!(
            app.quick_terminal_yields(&Action::NextTab, tab),
            Some(pane),
            "a pane action goes to the focused tab"
        );
        assert_eq!(app.quick_terminal_shown(), None);

        app.toggle_quick_terminal();
        let typing = Action::SendBytes(b"ls".to_vec());
        assert_eq!(app.quick_terminal_yields(&typing, tab), Some(tab));
        assert_eq!(app.quick_terminal_shown(), Some(tab), "typing stays in it");
    }

    #[test]
    fn test_a_press_outside_puts_it_away_and_the_pointer_stops_at_it() {
        let (mut app, _) = app_pane_and_id();
        assert!(!app.offer_to_quick_terminal(&Input::PointerMoved(Point::new(1.0, 1.0))));
        app.show_new_quick_terminal(idle_terminal());
        let frame = app.quick_terminal_frame();
        let inside = Point::new(frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
        let press = |position| {
            Input::PointerButton(ButtonInput {
                button: PointerButton::Left,
                mods: Mods::NONE,
                position,
                pressed: true,
            })
        };
        assert!(app.offer_to_quick_terminal(&press(inside)));
        assert!(
            app.quick_terminal_shown().is_some(),
            "a press inside keeps it"
        );
        assert!(app.offer_to_quick_terminal(&press(Point::new(0.0, 0.0))));
        assert_eq!(app.quick_terminal_shown(), None, "a press outside hides it");
    }

    #[test]
    fn test_its_shell_exiting_ends_it_and_the_next_toggle_starts_afresh() {
        let (mut app, _) = app_pane_and_id();
        app.show_new_quick_terminal(idle_terminal());
        let tab = app.quick_terminal_shown().expect("shown");
        insert_dead_pane(&mut app, tab);
        app.reap_dead_panes();
        assert!(app.parts.quick.is_none(), "ended with its shell");
        assert!(app.open_tabs.terminal(&tab).is_none());
        assert!(app.stale_tab_ids().is_empty(), "nothing left behind");
    }

    #[test]
    fn test_the_header_s_close_button_lights_under_the_pointer_and_puts_it_away() {
        let (mut app, _) = app_pane_and_id();
        app.show_new_quick_terminal(idle_terminal());
        let frame = app.quick_terminal_frame();
        let close = Rect::new(frame.x + frame.width - 30.0, frame.y + 4.0, 20.0, 20.0);
        app.parts.quick.as_mut().expect("shown").close = Some(close);
        let lit = |app: &App| {
            app.parts
                .quick
                .as_ref()
                .is_some_and(|quick| quick.close_hovered)
        };

        let over = Point::new(close.x + 10.0, close.y + 10.0);
        assert!(app.offer_to_quick_terminal(&Input::PointerMoved(over)));
        assert!(lit(&app), "lit under the pointer");
        let away = Point::new(frame.x + 10.0, frame.y + frame.height / 2.0);
        app.offer_to_quick_terminal(&Input::PointerMoved(away));
        assert!(!lit(&app), "dark again off it");

        let press = Input::PointerButton(ButtonInput {
            button: PointerButton::Left,
            mods: Mods::NONE,
            position: over,
            pressed: true,
        });
        assert!(app.offer_to_quick_terminal(&press));
        assert_eq!(
            app.quick_terminal_shown(),
            None,
            "the close button puts it away"
        );
    }

    #[test]
    fn test_the_frame_is_centered_in_the_panes_band() {
        let (app, _) = app_pane_and_id();
        let band = app.viewport_rect();
        let frame = app.quick_terminal_frame();
        assert!(
            band.contains(Point::new(frame.x, frame.y)),
            "{frame:?} in {band:?}"
        );
        let left = frame.x - band.x;
        let right = band.x + band.width - (frame.x + frame.width);
        assert!((left - right).abs() <= 1.0, "centered: {left} vs {right}");
        let text = app.quick_terminal_text();
        assert!(text.width < frame.width && text.height < frame.height);
    }
}
