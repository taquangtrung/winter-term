//! The Floating Terminals: a strip of terminal tabs over the middle of the
//! window, for commands run beside the work without a tab in a pane.
//! `Terminal: Toggle Floating Terminal` (`C-j`) shows the strip with the tab
//! in front, starting one when there is none, and again puts it away; put
//! away, every program in it goes on out of sight. The strip lives in no pane,
//! so it never clutters one; it is the window's, whatever the project.
//!
//! Its tabs are plain terminals. While it shows, `New Terminal` adds one
//! there, started in the folder of the pane's tab under it, and `Close Tab`
//! closes the one in front, as in a pane; the strip's `+` and each tab's
//! close button do the same, and `C-]` and `C-[` step through them, stopping
//! at the ends. A tab's shell exiting ends it; the last tab gone puts the
//! strip away. `Terminal: Dock Floating Terminal` moves the tab in front into
//! the focused pane, and `Terminal: Move to Floating Terminal` moves a pane's
//! terminal into the strip.

use std::cell::RefCell;
use std::time::Instant;

use misty::view::{Overlay as Layer, canvas, floating as floating_panel, overlay};
use misty::widgets::{
    TabId as MistyTab, TabStrip, TabStripHit, TabStripResponse, TabStyle, TabWidth,
    frame_header_height,
};
use misty::{
    AnyIcon, CellMetrics, Element, EventCx, FocusId, Frame, Input, MeasureCx, Point, Rect, Widget,
};

use winter_model::input::Action;
use winter_model::layout::{Region, TabId};
use winter_terminal::session::Terminal;

use crate::render::PanePaint;
use crate::window::App;
use crate::window::editor::Closing;
use crate::window::frame::view_tree::WindowPart;
use crate::window::strip::view::{
    HARD_MIN_TAB_WIDTH, PREFERRED_MIN_TAB_WIDTH, TabMarks, min_tab_width,
};
use crate::window::tabbar::{CLOSE_TAB, LIST_TABS, NEW_TAB, NEXT_TAB, PREVIOUS_TAB, with_keys};

// ========================================================================
// Constants
// ========================================================================

/// The share of the panes' band the Floating Terminal takes, across and down.
const SHARE: (f32, f32) = (0.8, 0.7);

/// The room between the Floating Terminal's frame and its text above and
/// below it, in logical pixels. Across, the text takes the frame's width as
/// a pane's does, its side padding and scrollbar where a pane has them.
const INSET: f32 = 8.0;

/// Bundled monochrome terminal symbol drawn on each Floating Terminal tab.
const TERMINAL_SYMBOL: &str = "symbols/terminal";

/// Tooltip title for the header's close button, paired with the toggle key.
const HIDE_LABEL: &str = "Hide Floating Terminal";
const TOGGLE_COMMAND: &str = "toggle_floating_terminal";

/// What screen readers know the header's strip of tabs by.
const STRIP_ACCESS_ID: &str = "winter.floating.strip";

/// What screen readers call the Floating Terminal's box.
const FLOATING_NAME: &str = "Floating Terminal";

// ========================================================================
// Data Structures
// ========================================================================

/// The window's Floating Terminals: its terminal tabs in a strip of their
/// own, in no pane, the one in front shown while the strip shows.
pub(in crate::window) struct FloatingTerminals {
    /// What the header's close button says under the pointer: what it
    /// does, and its key.
    close_tip: String,
    /// The tab in front, if any is open.
    front: Option<TabId>,
    /// Whether the strip is over the window now.
    pub(in crate::window) shown: bool,
    /// The tabs as the header draws them, the one in front marked.
    strip: RefCell<TabStrip>,
    /// Each tab and its place on the strip, in the strip's order.
    tabs: Vec<(TabId, MistyTab)>,
}

/// The Floating Terminal as the last frame resolved it, for misty to draw.
pub(in crate::window) struct FloatingPaint {
    /// The frame around it.
    pub(in crate::window) frame: Rect,
    /// Its cells.
    pub(in crate::window) paint: PanePaint,
}

// ========================================================================
// FloatingTerminals Implementations
// ========================================================================

impl Default for FloatingTerminals {
    /// No tabs, put away.
    fn default() -> Self {
        Self {
            close_tip: HIDE_LABEL.to_string(),
            front: None,
            shown: false,
            strip: RefCell::new(floating_strip()),
            tabs: Vec::new(),
        }
    }
}

impl FloatingTerminals {
    /// The tabs, in the strip's order.
    pub(in crate::window) fn tabs(&self) -> Vec<TabId> {
        self.tabs.iter().map(|(tab, _)| *tab).collect()
    }

    /// The tab in front, if any is open.
    pub(in crate::window) fn front(&self) -> Option<TabId> {
        self.front
    }

    /// Whether `tab` is one of them.
    pub(in crate::window) fn contains(&self, tab: TabId) -> bool {
        self.tabs.iter().any(|(listed, _)| *listed == tab)
    }

    /// Add `tab` after the one in front, or last, and bring it to front.
    pub(in crate::window) fn add(&mut self, tab: TabId) {
        let at = self
            .front
            .and_then(|front| self.tabs.iter().position(|(listed, _)| *listed == front))
            .map_or(self.tabs.len(), |at| at + 1);
        let strip = self.strip.get_mut();
        let id = strip.insert(at, String::new());
        strip.set_icon(id, Some(AnyIcon::from(TERMINAL_SYMBOL).colored()));
        self.tabs.insert(at, (tab, id));
        self.bring_to_front(tab);
    }

    /// Take `tab` off the strip; the tab after it comes to front, else the
    /// one before.
    fn remove(&mut self, tab: TabId) {
        let Some(at) = self.tabs.iter().position(|(listed, _)| *listed == tab) else {
            return;
        };
        let (_, id) = self.tabs.remove(at);
        self.strip.get_mut().remove(id);
        if self.front == Some(tab) {
            self.front = None;
            let next = self.tabs.get(at).or_else(|| self.tabs.last());
            if let Some(&(next, _)) = next {
                self.bring_to_front(next);
            }
        }
    }

    /// Bring `tab` to front, marked so on the strip.
    pub(in crate::window) fn bring_to_front(&mut self, tab: TabId) {
        if let Some(&(_, id)) = self.tabs.iter().find(|(listed, _)| *listed == tab) {
            self.strip.get_mut().activate(id);
            self.front = Some(tab);
        }
    }

    /// The tab `step` places from the one in front, stopping at the ends.
    fn stepped(&self, step: isize) -> Option<TabId> {
        let front = self.front?;
        let at = self.tabs.iter().position(|(listed, _)| *listed == front)?;
        let (tab, _) = self.tabs.get(at.checked_add_signed(step)?)?;
        Some(*tab)
    }

    /// The tab whose place on the strip is `id`.
    fn tab_of(&self, id: MistyTab) -> Option<TabId> {
        self.tabs
            .iter()
            .find(|(_, listed)| *listed == id)
            .map(|(tab, _)| *tab)
    }

    /// Put the tabs in the order a drag left them in, so the keys that step
    /// through them step as the strip shows.
    fn follow_strip_order(&mut self) {
        let order: Vec<MistyTab> = self.strip.get_mut().ids().collect();
        let tabs: Vec<(TabId, MistyTab)> = order
            .iter()
            .filter_map(|id| Some((self.tab_of(*id)?, *id)))
            .collect();
        if tabs.len() == self.tabs.len() {
            self.tabs = tabs;
        }
    }
}

// ========================================================================
// App: the Floating Terminal
// ========================================================================

impl App {
    /// `Terminal: Toggle Floating Terminal`: put the Floating Terminal away
    /// when it shows, else show the tab in front, starting one when there is
    /// none.
    pub(in crate::window) fn toggle_floating_terminal(&mut self) {
        if self.parts.floating.shown {
            self.hide_floating_terminal();
            return;
        }
        match self.parts.floating.front() {
            Some(_) => {
                self.parts.floating.shown = true;
                self.leave_floating_header();
                self.resize_floating_terminal();
                self.sync_focus_reports();
                self.dirty = true;
            }
            None => self.new_floating_tab(),
        }
    }

    /// Start a shell in the folder of the pane's tab worked in, and show it
    /// as a new Floating Terminal tab, after the one in front.
    pub(in crate::window) fn new_floating_tab(&mut self) {
        let (cols, rows) = self
            .renderer
            .as_ref()
            .map(|renderer| renderer.grid_size_for(self.floating_terminal_text()))
            .unwrap_or_else(|| self.focused_grid_size());
        let shell = self.config.active_shell().map(String::from);
        let scrollback = self
            .config
            .scrollback_lines
            .unwrap_or(winter_emulator::MAX_SCROLLBACK);
        let cwd = self.main_working_dir().to_str().map(str::to_string);
        if let Some(terminal) = self.spawn_terminal_or_notify(
            cols.max(1),
            rows.max(1),
            shell.as_deref(),
            scrollback,
            cwd.as_deref(),
        ) {
            self.show_floating_terminal(terminal);
        }
    }

    /// Show `terminal` as a new Floating Terminal tab, in front; its tab.
    pub(in crate::window) fn show_floating_terminal(&mut self, terminal: Terminal) -> TabId {
        let tab = self.alloc_tab_id();
        self.open_tabs.insert_terminal(tab, terminal);
        self.parts.floating.add(tab);
        self.show_floating_front();
        tab
    }

    /// Show the strip, fitting the tab in front to it.
    fn show_floating_front(&mut self) {
        self.parts.floating.shown = true;
        self.leave_floating_header();
        self.parts.last_frame.floating = None;
        self.input.pointer.hovered_link = None;
        self.resize_floating_terminal();
        self.sync_focus_reports();
        self.dirty = true;
    }

    /// Take the keyboard from the panel's close button, as a click on it
    /// last left it: the keys are the terminal's, and a button holding the
    /// keyboard shows lit.
    fn leave_floating_header(&mut self) {
        if let Some(tree) = self.parts.view_tree.as_mut() {
            tree.blur();
        }
    }

    /// `C-]` or `C-[` while the Floating Terminal shows: bring the next or
    /// previous tab to front, by `step`, stopping at the ends.
    pub(in crate::window) fn step_floating_terminal(&mut self, step: isize) {
        if let Some(tab) = self.parts.floating.stepped(step) {
            self.parts.floating.bring_to_front(tab);
            self.show_floating_front();
        }
    }

    /// Show the Floating Terminal tab `tab` in front, as a click on it does;
    /// false when `tab` is no Floating Terminal's.
    pub(in crate::window) fn show_floating_terminal_of(&mut self, tab: TabId) -> bool {
        if !self.parts.floating.contains(tab) {
            return false;
        }
        self.parts.floating.bring_to_front(tab);
        self.show_floating_front();
        true
    }

    /// Show again the Floating Terminal a reload brought back as showing,
    /// fitted to its frame.
    pub(in crate::window) fn reshow_floating_terminal(&mut self) {
        if self.parts.floating.shown && self.parts.floating.front().is_some() {
            self.show_floating_front();
        } else {
            self.parts.floating.shown = false;
        }
    }

    /// Put the Floating Terminal out of sight, its programs still running.
    pub(in crate::window) fn hide_floating_terminal(&mut self) {
        let hidden = self.floating_terminal_shown();
        self.parts.floating.shown = false;
        self.parts.last_frame.floating = None;
        if let Some(tab) = hidden {
            // Its bar lets go of the pointer, held or over it.
            if let Some(bar) = self.parts.scrollbars.get_mut(&tab) {
                bar.clear();
            }
            self.input.pointer.hovered_link = None;
        }
        self.sync_focus_reports();
        self.dirty = true;
    }

    /// Take `tab` off the Floating Terminal's strip, its terminal kept for
    /// whoever takes it; with no tab left, the strip is put away.
    fn take_floating_tab(&mut self, tab: TabId) {
        let was_front = self.parts.floating.front() == Some(tab);
        self.parts.floating.remove(tab);
        self.parts.last_frame.floating = None;
        if self.parts.floating.front().is_none() {
            self.hide_floating_terminal();
        } else if was_front && self.parts.floating.shown {
            self.show_floating_front();
        }
        self.sync_focus_reports();
        self.dirty = true;
    }

    /// Close Floating Terminal tab `tab` as `closing` says, once asked: a
    /// program kept running is buried, as a pane's tab's is.
    pub(in crate::window) fn close_floating_tab(&mut self, tab: TabId, closing: Closing) {
        let buries = self.buries(tab, closing);
        self.take_floating_tab(tab);
        match buries {
            true => self.bury_tab(tab),
            false => self.drop_tab_state(tab),
        }
    }

    /// Move the tab in front into the focused pane as a normal tab, and put
    /// the strip away.
    pub(in crate::window) fn dock_floating_terminal(&mut self) {
        let Some(tab) = self.floating_terminal_shown() else {
            return;
        };
        self.take_floating_tab(tab);
        self.hide_floating_terminal();
        if self.open_tabs.terminal(&tab).is_some() {
            self.layout_mut().add_tab(tab);
            self.after_tab_change();
        }
        self.sync_focus_reports();
        self.dirty = true;
    }

    /// `Terminal: Move to Floating Terminal`: move the pane's terminal tab
    /// `tab` onto the Floating Terminal's strip, in front, and show it; never
    /// the window's last tab.
    pub(in crate::window) fn float_terminal(&mut self, tab: TabId) {
        if self.open_tabs.terminal(&tab).is_none()
            || self.layout().region_of(tab) != Some(Region::Main)
            || self.layout().members().len() <= 1
        {
            return;
        }
        let pane_gone = self.layout().tabs_in_pane(tab).len() <= 1;
        self.layout_mut().close(tab);
        if pane_gone {
            self.layout_mut().balance();
        }
        self.after_tab_change();
        self.parts.floating.add(tab);
        self.show_floating_front();
    }

    /// End the tab in front cleanly instead of hiding it.
    pub(in crate::window) fn kill_floating_terminal(&mut self) {
        if let Some(tab) = self.floating_terminal_shown() {
            self.reap_floating_terminal(tab);
        }
    }

    /// The Floating Terminal's tab in front while it shows: it has the
    /// keyboard then.
    pub(in crate::window) fn floating_terminal_shown(&self) -> Option<TabId> {
        let floating = &self.parts.floating;
        floating.shown.then_some(floating.front()).flatten()
    }

    /// Whether `tab` is a Floating Terminal's, shown or not.
    pub(in crate::window) fn is_floating_terminal(&self, tab: TabId) -> bool {
        self.parts.floating.contains(tab)
    }

    /// Where the Floating Terminal's frame goes: centered in the panes' band,
    /// a share of it each way.
    pub(in crate::window) fn floating_terminal_frame(&self) -> Rect {
        let band = self.viewport_rect();
        let (width, height) = (band.width * SHARE.0, band.height * SHARE.1);
        Rect::new(
            (band.x + (band.width - width) / 2.0).round(),
            (band.y + (band.height - height) / 2.0).round(),
            width.round(),
            height.round(),
        )
    }

    /// Where the Floating Terminal's text goes: its panel's body, inside the
    /// box's border and under its header, less the inset above and below.
    pub(in crate::window) fn floating_terminal_text(&self) -> Rect {
        let frame = self.floating_terminal_frame();
        let (inset, border) = self.renderer.as_ref().map_or((INSET, 0.0), |renderer| {
            let scale = renderer.scale_factor();
            let border = renderer.misty_theme().shape.border(scale);
            (INSET * scale as f32, border)
        });
        let inset = inset.round();
        let top = border + self.floating_header_height() + inset;
        Rect::new(
            frame.x + border,
            frame.y + top,
            (frame.width - 2.0 * border).max(1.0),
            (frame.height - top - inset - border).max(1.0),
        )
    }

    /// How tall the Floating Terminal's header is: a popup header's height, as
    /// the picker's, for the window's cells.
    fn floating_header_height(&self) -> f32 {
        // Every popup's header height, by what the last frame measured in;
        // before the first, by the cells alone.
        let measured = self.window.as_ref().and_then(|window| window.measure());
        let cx = measured.unwrap_or_else(|| {
            let (width, height) = self
                .renderer
                .as_ref()
                .map_or((0.0, 0.0), |renderer| renderer.cell_size());
            let scale_factor = self.renderer.as_ref().map_or(1.0, |r| r.scale_factor());
            let cell = CellMetrics {
                baseline: 0.0,
                height,
                width,
            };
            MeasureCx::cells(cell, scale_factor)
        });
        frame_header_height(&cx)
    }

    /// Fit the shown Floating Terminal's grid to its frame, as the window's size
    /// or font says.
    pub(in crate::window) fn resize_floating_terminal(&mut self) {
        let Some(tab) = self.floating_terminal_shown() else {
            return;
        };
        let Some(renderer) = &self.renderer else {
            return;
        };
        let (cols, rows) = renderer.grid_size_for(self.floating_terminal_text());
        if let Some(terminal) = self.open_tabs.terminal_mut(&tab) {
            terminal.resize(cols, rows);
        }
    }

    /// `action` sent to `focused` and the tab it is for: while the Floating
    /// Terminal has the keyboard, a new terminal opens among its tabs, closing
    /// a tab closes its tab in front, the next and previous tab's keys step
    /// through its tabs, and a tab's number (`C-1`) brings that one to front,
    /// none past the last; one that arranges the panes or their tabs puts
    /// it away and acts on the focused pane's tab. `None` when nothing is
    /// left to do.
    pub(in crate::window) fn floating_terminal_yields(
        &mut self,
        action: &Action,
        focused: TabId,
    ) -> Option<TabId> {
        if self.floating_terminal_shown() != Some(focused) {
            return Some(focused);
        }
        match action {
            Action::CloseTab(None) => {
                self.close_tab(focused);
                None
            }
            Action::NewTerminal => {
                self.new_floating_tab();
                None
            }
            Action::NextTab => {
                self.step_floating_terminal(1);
                None
            }
            Action::PrevTab => {
                self.step_floating_terminal(-1);
                None
            }
            Action::GotoTab(n) => {
                let tab = self.parts.floating.tabs().get(n.saturating_sub(1)).copied();
                if let Some(tab) = tab {
                    self.show_floating_terminal_of(tab);
                }
                None
            }
            action if arranges_panes(action) => {
                self.hide_floating_terminal();
                self.parts.floating_made_way = Some(focused);
                Some(self.layout().focused())
            }
            _ => Some(focused),
        }
    }

    /// Hand `input` to a shown Floating Terminal as a stacking window: its
    /// header's tabs take chrome events, pointer events over its text area
    /// pass through to the terminal mouse handler, and moves and wheel
    /// turns over the header or outside are absorbed so nothing reaches the
    /// tiled panes underneath. The close button is the tree's. A press
    /// outside never gets here: [`App::offer_to_layers`] put it away first.
    pub(in crate::window) fn offer_to_floating_terminal(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        if self.floating_terminal_shown().is_none() {
            return false;
        }
        let frame = self.floating_terminal_frame();
        let text = self.floating_terminal_text();
        let continuing_gesture =
            self.input.pointer.mouse_down || self.input.pointer.forwarded_button.is_some();
        if !continuing_gesture {
            let response = self.parts.floating.strip.get_mut().handle(input, cx);
            if response != TabStripResponse::Ignored {
                self.answer_floating_strip(response);
                self.dirty = true;
                return true;
            }
        }
        match input {
            Input::PointerButton(press) => {
                if !press.pressed {
                    return false;
                }
                !text.contains(press.position)
            }
            Input::PointerMoved(at) => {
                if text.contains(*at) || continuing_gesture {
                    return false;
                }
                if self.input.pointer.hovered_link.take().is_some() {
                    self.dirty = true;
                }
                // Off the terminal, its bar is no longer under the pointer.
                self.offer_to_scrollbars(&Input::PointerLeft);
                true
            }
            Input::Wheel(_) => {
                let (x, y) = self.input.pointer.cursor_pos;
                !frame.contains(Point::new(x, y))
            }
            _ => false,
        }
    }

    /// Whether the shown panel's strip has its list of all tabs open.
    pub(in crate::window) fn floating_tab_list_open(&self) -> bool {
        self.floating_terminal_shown().is_some()
            && self.parts.floating.strip.borrow().is_tab_list_open()
    }

    /// Hand `input` to the panel's open list of all tabs.
    pub(in crate::window) fn offer_to_floating_tab_list(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) {
        let response = self.parts.floating.strip.get_mut().handle(input, cx);
        self.answer_floating_strip(response);
    }

    /// Act on what the header's strip answered: a tab clicked comes to
    /// front, its close button closes it, `+` opens a new one, and a drag
    /// reorders them.
    fn answer_floating_strip(&mut self, response: TabStripResponse) {
        match response {
            TabStripResponse::Activated(id) => {
                if let Some(tab) = self.parts.floating.tab_of(id) {
                    self.show_floating_terminal_of(tab);
                }
            }
            TabStripResponse::Close(id) => {
                if let Some(tab) = self.parts.floating.tab_of(id) {
                    self.close_tab(tab);
                }
            }
            TabStripResponse::NewTab => self.new_floating_tab(),
            TabStripResponse::Moved(_) => self.parts.floating.follow_strip_order(),
            // Whatever else the strip did with the input, it took it.
            _ => {}
        }
    }

    /// End the Floating Terminal tab `tab`, its shell having exited, if it is
    /// one; whether it was.
    pub(in crate::window) fn reap_floating_terminal(&mut self, tab: TabId) -> bool {
        if !self.is_floating_terminal(tab) {
            return false;
        }
        self.take_floating_tab(tab);
        self.drop_tab_state(tab);
        true
    }

    /// Name each of the Floating Terminal's tabs as a pane's strip would, led
    /// by its number, the key that brings it to front (`C-1`); show on it
    /// what every strip shows of a tab's standing ([`App::tab_marks`]), and
    /// dim its accent while the window has lost the focus.
    pub(in crate::window) fn sync_floating_strip(&mut self) {
        if !self.parts.floating.shown {
            return;
        }
        let named: Vec<(MistyTab, String, TabMarks)> = self
            .parts
            .floating
            .tabs
            .iter()
            .enumerate()
            .map(|(at, &(tab, id))| {
                let title = numbered(at, &self.strip_title(tab));
                (id, title, self.tab_marks(tab))
            })
            .collect();
        let window_focused = self.input.focus.window;
        self.parts.floating.close_tip =
            with_keys(HIDE_LABEL, &self.keymap.chord_hint(TOGGLE_COMMAND));
        let strip = self.parts.floating.strip.get_mut();
        strip.set_min_tab_width(min_tab_width(named.len()));
        for (id, title, marks) in named {
            strip.set_title(id, title);
            strip.set_attention(id, marks.attention);
            strip.set_badge(id, marks.badge);
            strip.set_busy(id, marks.busy);
        }
        strip.set_window_active(window_focused);
    }

    /// When the shown Floating Terminal's tabs next need drawing for a
    /// spinner's turn.
    pub(in crate::window) fn floating_strip_deadline(
        &mut self,
        cx: &mut EventCx<'_>,
    ) -> Option<Instant> {
        if !self.parts.floating.shown {
            return None;
        }
        self.parts.floating.strip.get_mut().about_to_wait(cx)
    }

    /// The shown Floating Terminal the last frame resolved, as a layer of the
    /// window's tree: misty's floating panel where the window put it, its
    /// header the tab strip beside the close button, its body the cells on
    /// the terminal's background. The tree takes the close button; the
    /// window hands the strip and the cells the pointer.
    pub(in crate::window) fn floating_terminal_layer(&self) -> Option<Layer<'_, App>> {
        let drawn = self.parts.last_frame.floating.as_ref()?;
        let scale = self
            .renderer
            .as_ref()
            .map_or(1.0, |renderer| renderer.scale_factor() as f32);
        let floating = &self.parts.floating;
        let strip = canvas(move |frame, room, theme| {
            let mut strip = floating.strip.borrow_mut();
            // The tabs as tall as the header, their line its own.
            let cell = frame.cell_metrics().height;
            strip.set_height_ratio((cell > 0.0).then(|| room.height / cell));
            strip.draw(frame, room, theme);
            strip.access(frame, FocusId::new(STRIP_ACCESS_ID));
        });
        let body =
            canvas(move |frame, room, _| self.draw_floating_cells(frame, room)).name(FLOATING_NAME);
        let frame = drawn.frame;
        // The panel's place is in logical pixels, the frame's physical.
        let place = Rect::new(
            frame.x / scale,
            frame.y / scale,
            frame.width / scale,
            frame.height / scale,
        );
        let panel = floating_panel("", body)
            .header(strip)
            .close_tip(&floating.close_tip)
            .place(Some(place))
            .on_close(|app: &mut App| app.hide_floating_terminal());
        let part = WindowPart::FloatingTerminal.key();
        Some(overlay(Element::from(panel).app_region(part)))
    }

    /// Draw the cells the last frame resolved for the Floating Terminal on
    /// its background, filling `room`, its panel's body.
    fn draw_floating_cells(&self, frame: &mut Frame, room: Rect) {
        let (Some(floating), Some(renderer)) = (&self.parts.last_frame.floating, &self.renderer)
        else {
            return;
        };
        let theme = renderer.misty_theme();
        let background = renderer.theme().background;
        frame.fill_rect(
            room,
            misty::Rgb::new(background.r, background.g, background.b),
        );
        let paint = &floating.paint;
        let origin = Point::new(paint.origin.0, paint.origin.1);
        frame.draw_cells_in(paint, origin, &renderer.grid_font(), theme);
        for fill in &paint.fills {
            frame.fill_rect(fill.rect, fill.color);
        }
        if let Some(scrollbar) = paint.scrollbar {
            scrollbar.draw(frame, theme, std::time::Instant::now());
        }
    }

    /// What the pointer over the shown Floating Terminal's strip says, and
    /// where that part was drawn: a strip button's command and key, or what a
    /// tab holds where its title leaves that out. The close button's
    /// tooltip is the panel's own.
    pub(in crate::window) fn floating_name_tooltip(&self) -> Option<(String, Rect)> {
        if !self.parts.floating.shown {
            return None;
        }
        let floating = &self.parts.floating;
        let (x, y) = self.input.pointer.cursor_pos;
        let point = Point::new(x, y);
        let strip = floating.strip.borrow();
        let hit = strip.hit_test(point)?;
        let rect = strip.part_rect(point)?;
        let keyed = |label: &str, command: &str| with_keys(label, &self.keymap.chord_hint(command));
        let tip = match hit {
            TabStripHit::Close(_) => keyed(CLOSE_TAB, "close_tab"),
            TabStripHit::NewTab => keyed(NEW_TAB, "new_terminal"),
            TabStripHit::NextTab => keyed(NEXT_TAB, "next_tab"),
            TabStripHit::PrevTab => keyed(PREVIOUS_TAB, "prev_tab"),
            TabStripHit::TabList => LIST_TABS.to_string(),
            TabStripHit::Tab(id) => {
                let tab = floating.tab_of(id)?;
                let description = self.tab_description(tab);
                let at = floating
                    .tabs
                    .iter()
                    .position(|(listed, _)| *listed == tab)?;
                let whole = strip.title(id) == Some(numbered(at, &description).as_str())
                    && !strip.title_cut(id);
                if whole {
                    return None;
                }
                description
            }
            // A part misty adds later has no tooltip yet.
            _ => return None,
        };
        Some((tip, rect))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The Floating Terminal header's strip: underlined tabs of one width, the
/// widest title's but no narrower than a pane's, so a title that changes
/// with the command run rarely moves them; the close button on the tab in
/// front and the one under the pointer, and the new-tab button after them.
fn floating_strip() -> TabStrip {
    TabStrip::new()
        .with_tab_style(TabStyle::Underlined)
        .with_tab_width(TabWidth::Equal)
        .with_min_tab_width(PREFERRED_MIN_TAB_WIDTH)
        .with_shrink_min_width(HARD_MIN_TAB_WIDTH)
        .with_new_tab_button(true)
        .with_tab_list_button(true)
}

/// `title` led by the number of the tab at place `at`, as a pane's strip
/// numbers its tabs.
fn numbered(at: usize, title: &str) -> String {
    format!("{}: {title}", at + 1)
}

/// Whether `action` shows or puts away the Floating Terminal.
pub(in crate::window) fn is_toggle(action: &Action) -> bool {
    matches!(action, Action::RunCommand(id) if id == TOGGLE_COMMAND)
}

/// Whether `action` arranges the panes or the tabs in them, which the
/// Floating Terminal, in no pane, makes way for.
pub(in crate::window) fn arranges_panes(action: &Action) -> bool {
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
            | Action::NewWindow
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
    use crate::window::input::overlay::Owner;
    use crate::window::strip::StripHit;
    use std::path::PathBuf;

    use misty::testing::TestWindow;
    use misty::{ButtonInput, Mods, PointerButton};
    use winter_model::input::{Key, KeyCode};
    use winter_model::mode::Mode;
    use winter_pty::CommandBuilder;

    use crate::window::test_support::{app_pane_and_id, idle_terminal, insert_dead_pane};

    /// A picker of one row about the panes, its id `id`.
    fn pane_picker(app: &mut App, id: &'static str) {
        let mut list = crate::window::picker::sources::Listing::new(id, "Panes");
        let row = misty::picker::Row::new(misty::picker::RowKey(0), "a row");
        list.push(crate::window::picker::sources::Entry::new(
            row,
            crate::window::picker::WindowOutcome::RunCommand(String::new()),
        ));
        app.open_picker(Box::new(list));
    }

    #[test]
    fn test_a_picker_about_the_panes_puts_the_floating_terminal_away_until_esc() {
        let mut app = App::new();
        app.show_floating_terminal(idle_terminal());
        let floating = app.floating_terminal_shown().expect("shown");
        pane_picker(&mut app, "test_panes");
        assert_eq!(app.floating_terminal_shown(), None, "away while picking");
        app.press_in_picker("ESC");
        assert_eq!(
            app.floating_terminal_shown(),
            Some(floating),
            "back, unanswered"
        );

        pane_picker(&mut app, "test_panes");
        app.press_in_picker("RET");
        assert_eq!(
            app.floating_terminal_shown(),
            None,
            "a row chosen acts on the panes"
        );
    }

    #[test]
    fn test_a_picker_belongs_to_the_floating_terminal_it_is_about_and_goes_with_it() {
        let mut app = App::new();
        app.show_floating_terminal(idle_terminal());
        let floating = app.floating_terminal_shown().expect("shown");
        let mut live = crate::window::picker::sources::Listing::new("test_live", "Live")
            .preview(misty::picker::PreviewKind::Live);
        live.push(crate::window::picker::sources::Entry::new(
            misty::picker::Row::new(misty::picker::RowKey(0), "a row"),
            crate::window::picker::WindowOutcome::RunCommand(String::new()),
        ));
        app.open_picker(Box::new(live));
        assert_eq!(app.parts.picker_owner(), Some(Owner::Tab(floating)));

        app.hide_floating_terminal();
        let window = misty::testing::TestWindow::new(800, 600);
        crate::window::frame::view_tree::test_support::draw(&mut app, &window);
        assert!(app.parts.picker().is_none(), "put away with it");
    }

    #[test]
    fn test_a_picker_about_a_tab_goes_once_another_tab_comes_in_front_of_it() {
        let mut app = App::new();
        let behind = app.layout().focused();
        if !app.open_tabs.has(&behind) {
            app.open_tabs.insert_terminal(behind, idle_terminal());
        }
        let mut live = crate::window::picker::sources::Listing::new("test_live", "Live")
            .preview(misty::picker::PreviewKind::Live);
        live.push(crate::window::picker::sources::Entry::new(
            misty::picker::Row::new(misty::picker::RowKey(0), "a row"),
            crate::window::picker::WindowOutcome::RunCommand(String::new()),
        ));
        app.open_picker(Box::new(live));
        assert_eq!(app.parts.picker_owner(), Some(Owner::Tab(behind)));
        let window = misty::testing::TestWindow::new(800, 600);
        crate::window::frame::view_tree::test_support::draw(&mut app, &window);
        assert!(app.parts.picker().is_some(), "kept while its tab shows");
        let front = app.alloc_tab_id();
        app.open_tabs.insert_terminal(front, idle_terminal());
        app.layout_mut().add_tab(front);
        crate::window::frame::view_tree::test_support::draw(&mut app, &window);
        assert!(
            app.parts.picker().is_none(),
            "put away with the tab it is about"
        );
    }

    #[test]
    fn test_a_picker_about_the_panes_belongs_to_the_window() {
        let mut app = App::new();
        app.show_floating_terminal(idle_terminal());
        pane_picker(&mut app, "test_panes");
        assert_eq!(app.parts.picker_owner(), Some(Owner::Window));
    }

    #[test]
    fn test_a_picker_about_the_terminal_in_front_opens_over_the_floating_terminal() {
        let mut app = App::new();
        app.show_floating_terminal(idle_terminal());
        let floating = app.floating_terminal_shown().expect("shown");
        pane_picker(&mut app, crate::window::picker::sources::CLIP_HISTORY);
        assert_eq!(app.floating_terminal_shown(), Some(floating), "still shown");
        assert_eq!(app.parts.picker_owner(), Some(Owner::Tab(floating)));
        app.press_in_picker("ESC");
        assert_eq!(app.floating_terminal_shown(), Some(floating));
    }

    /// Offer `input` to `app`'s layers and then its Floating Terminal, as
    /// the window does.
    fn offer(app: &mut App, input: &Input) -> bool {
        let mut window = misty::testing::TestWindow::new(800, 600);
        app.offer_to_layers(input);
        app.offer_to_floating_terminal(input, &mut window.cx())
    }

    #[test]
    fn test_toggling_hides_and_brings_back_the_same_terminal_in_no_pane() {
        let (mut app, pane) = app_pane_and_id();
        app.show_floating_terminal(idle_terminal());
        let tab = app.floating_terminal_shown().expect("shown");
        assert!(!app.layout().contains(tab), "in no pane");
        assert_eq!(app.input_tab(), tab, "it has the keyboard");

        app.toggle_floating_terminal();
        assert_eq!(app.floating_terminal_shown(), None, "put away");
        assert!(app.open_tabs.terminal(&tab).is_some(), "still running");
        assert_eq!(app.input_tab(), pane, "keys go back to the pane");

        app.toggle_floating_terminal();
        assert_eq!(
            app.floating_terminal_shown(),
            Some(tab),
            "the same terminal"
        );
    }

    #[test]
    fn test_a_reload_shows_again_the_tab_that_showed_in_front() {
        let (mut app, _) = app_pane_and_id();
        // As a reload brings them back, in the strip's order.
        let tabs: Vec<TabId> = (0..2)
            .map(|_| {
                let tab = app.alloc_tab_id();
                app.open_tabs.insert_terminal(tab, idle_terminal());
                app.parts.floating.add(tab);
                tab
            })
            .collect();
        app.parts.floating.bring_to_front(tabs[0]);
        app.parts.floating.shown = true;
        app.reshow_floating_terminal();
        assert_eq!(app.floating_terminal_shown(), Some(tabs[0]));
        assert_eq!(app.parts.floating.tabs(), tabs, "in their order");
    }
    #[test]
    fn test_a_new_tab_goes_after_the_one_in_front_and_comes_to_front() {
        let (mut app, _) = app_pane_and_id();
        let a = app.show_floating_terminal(idle_terminal());
        let b = app.show_floating_terminal(idle_terminal());
        app.show_floating_terminal_of(a);
        let c = app.show_floating_terminal(idle_terminal());
        assert_eq!(app.parts.floating.tabs(), [a, c, b]);
        assert_eq!(app.floating_terminal_shown(), Some(c));
        let strip = app.parts.floating.strip.borrow();
        assert_eq!(strip.ids().count(), 3, "a tab each on the strip");
        assert_eq!(
            strip.active(),
            app.parts.floating.tabs.get(1).map(|(_, id)| *id)
        );
    }
    #[test]
    fn test_a_press_off_its_open_tab_list_closes_the_list_and_leaves_the_panel_up() {
        let (mut app, _) = app_pane_and_id();
        for _ in 0..8 {
            app.show_floating_terminal(idle_terminal());
        }
        let front = app.floating_terminal_shown();
        app.sync_floating_strip();
        let mut window = misty::testing::TestWindow::new(800, 600);
        {
            let mut strip = app.parts.floating.strip.borrow_mut();
            let bar = Rect::new(0.0, 0.0, 300.0, 30.0);
            strip.draw(&mut window.frame(), bar, &misty::Theme::default());
            assert!(strip.open_tab_list(), "too many tabs to fit");
        }
        let press = Input::PointerButton(misty::ButtonInput::press(
            misty::PointerButton::Left,
            Point::new(5.0, 590.0),
        ));
        assert!(app.offer_to_tab_list(&press, &mut window.cx()));
        assert!(!app.tab_list_open());
        assert_eq!(app.floating_terminal_shown(), front, "still up");
    }

    #[test]
    fn test_its_tabs_are_numbered_and_a_number_s_key_brings_that_one_to_front() {
        let (mut app, _) = app_pane_and_id();
        let a = app.show_floating_terminal(idle_terminal());
        let b = app.show_floating_terminal(idle_terminal());
        app.sync_floating_strip();
        {
            let strip = app.parts.floating.strip.borrow();
            let titles: Vec<String> = app
                .parts
                .floating
                .tabs
                .iter()
                .filter_map(|(_, id)| strip.title(*id).map(str::to_string))
                .collect();
            assert!(titles[0].starts_with("1: "), "{titles:?}");
            assert!(titles[1].starts_with("2: "), "{titles:?}");
        }
        app.handle_action(Action::GotoTab(1), b);
        assert_eq!(
            app.floating_terminal_shown(),
            Some(a),
            "still shown, a in front"
        );
        app.handle_action(Action::GotoTab(3), a);
        assert_eq!(app.floating_terminal_shown(), Some(a), "none past the last");
        let ctrl_2 = Key {
            alt: false,
            code: KeyCode::Char('2'),
            ctrl: true,
            shift: false,
            sup: false,
        };
        app.route_key(true, ctrl_2);
        assert_eq!(app.floating_terminal_shown(), Some(b), "C-2 pressed in it");
    }

    #[test]
    fn test_closing_its_tab_in_front_brings_the_next_and_the_last_puts_it_away() {
        let (mut app, pane) = app_pane_and_id();
        let a = app.show_floating_terminal(idle_terminal());
        let b = app.show_floating_terminal(idle_terminal());
        app.show_floating_terminal_of(a);
        assert_eq!(
            app.floating_terminal_yields(&Action::CloseTab(None), a),
            None
        );
        assert!(app.open_tabs.terminal(&a).is_none(), "an idle shell goes");
        assert_eq!(app.floating_terminal_shown(), Some(b), "the next in front");
        app.handle_action(Action::CloseTab(None), b);
        assert_eq!(app.floating_terminal_shown(), None, "the last put it away");
        assert!(app.parts.floating.tabs().is_empty());
        assert!(app.layout().contains(pane), "the pane under it stays");
    }
    #[test]
    fn test_the_next_and_previous_tab_keys_step_through_its_tabs_to_the_ends() {
        let (mut app, _) = app_pane_and_id();
        let tabs: Vec<TabId> = (0..3)
            .map(|_| app.show_floating_terminal(idle_terminal()))
            .collect();
        let ctrl = |ch| Key {
            alt: false,
            code: KeyCode::Char(ch),
            ctrl: true,
            shift: false,
            sup: false,
        };
        app.route_key(true, ctrl(']'));
        assert_eq!(
            app.floating_terminal_shown(),
            Some(tabs[2]),
            "stops at the last"
        );
        app.route_key(true, ctrl('['));
        assert_eq!(app.floating_terminal_shown(), Some(tabs[1]), "back one");
        app.route_key(true, ctrl('['));
        app.route_key(true, ctrl('['));
        assert_eq!(
            app.floating_terminal_shown(),
            Some(tabs[0]),
            "stops at the first"
        );
        assert_eq!(app.parts.floating.tabs(), tabs, "none made by stepping");
    }
    #[test]
    fn test_its_key_puts_it_away_from_inside_and_typing_reaches_it() {
        let (mut app, _) = app_pane_and_id();
        let terminal = Terminal::with_command(40, 10, CommandBuilder::new("cat"), 1000)
            .expect("test terminal spawn");
        app.show_floating_terminal(terminal);
        let tab = app.floating_terminal_shown().expect("shown");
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
            "a letter typed goes to the Floating Terminal"
        );
        app.route_key(false, key(KeyCode::Char('a'), false));

        app.route_key(true, key(KeyCode::Char('j'), true));
        assert_eq!(app.floating_terminal_shown(), None, "C-j puts it away");
    }

    #[test]
    fn test_arranging_the_panes_puts_it_away_and_typing_stays_in_it() {
        let (mut app, pane) = app_pane_and_id();
        let tab = app.show_floating_terminal(idle_terminal());
        assert_eq!(
            app.floating_terminal_yields(&Action::ZoomPane, tab),
            Some(pane),
            "a pane action goes to the focused tab"
        );
        assert_eq!(app.floating_terminal_shown(), None);

        app.toggle_floating_terminal();
        let typing = Action::SendBytes(b"ls".to_vec());
        assert_eq!(app.floating_terminal_yields(&typing, tab), Some(tab));
        assert_eq!(
            app.floating_terminal_shown(),
            Some(tab),
            "typing stays in it"
        );
    }
    #[test]
    fn test_a_press_outside_puts_it_away_and_inside_text_reaches_the_terminal() {
        let (mut app, pane) = app_pane_and_id();
        assert!(!offer(&mut app, &Input::PointerMoved(Point::new(1.0, 1.0))));
        app.show_floating_terminal(idle_terminal());
        let frame = app.floating_terminal_frame();
        let text = app.floating_terminal_text();
        let inside_text = Point::new(text.x + text.width / 2.0, text.y + text.height / 2.0);
        let on_header = Point::new(frame.x + frame.width / 2.0, frame.y + 2.0);
        let press = |position| {
            Input::PointerButton(ButtonInput {
                button: PointerButton::Left,
                mods: Mods::NONE,
                position,
                pressed: true,
            })
        };
        assert!(
            !offer(&mut app, &press(inside_text)),
            "a press inside the text area flows to the terminal mouse handler"
        );
        assert!(
            app.floating_terminal_shown().is_some(),
            "a press inside keeps it"
        );
        assert!(
            offer(&mut app, &press(on_header)),
            "a press on the frame chrome is absorbed"
        );
        assert!(
            !offer(&mut app, &press(Point::new(0.0, 0.0))),
            "a press outside goes on to what it landed on"
        );
        assert_eq!(
            app.floating_terminal_shown(),
            None,
            "a press outside hides it"
        );
        assert_eq!(app.input_tab(), pane, "input goes to the pane again");
    }

    #[test]
    fn test_cursor_icon_treats_floating_terminal_as_stacking_window() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_terminal(idle_terminal());
        let frame = app.floating_terminal_frame();
        let text = app.floating_terminal_text();
        let inside_text = (text.x + text.width / 2.0, text.y + text.height / 2.0);
        let on_header = (frame.x + frame.width / 2.0, frame.y + 2.0);
        let on_backdrop = (frame.x / 2.0, frame.y + frame.height / 2.0);

        assert_eq!(
            app.cursor_icon_at(inside_text.0, inside_text.1),
            misty::CursorIcon::Text,
            "text beam over the Floating Terminal's text area"
        );
        assert_eq!(
            app.cursor_icon_at(on_header.0, on_header.1),
            misty::CursorIcon::Default,
            "arrow over the Floating Terminal's header"
        );
        assert_eq!(
            app.cursor_icon_at(on_backdrop.0, on_backdrop.1),
            misty::CursorIcon::Default,
            "arrow over the dimmed backdrop, never leaking panes underneath"
        );
    }

    #[test]
    fn test_a_main_area_tab_says_nothing_from_under_the_floating_terminal() {
        // Regression: the strips' hover froze when the Floating Terminal
        // showed, so a tab pointed at before `C-j` named itself over the
        // Floating Terminal once the pointer left a link there.
        let (mut app, tab) = app_pane_and_id();
        app.tabs.strip_hover = StripHit::Tab(tab);
        app.show_floating_terminal(idle_terminal());
        let text = app.floating_terminal_text();
        app.input.pointer.cursor_pos = (text.x + text.width / 2.0, text.y + text.height / 2.0);
        assert_eq!(app.hover_tooltip().map(|tip| tip.text), None);
    }

    #[test]
    fn test_dock_and_kill_floating_terminal() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_terminal(idle_terminal());
        let docked = app.floating_terminal_shown().expect("shown");
        app.dock_floating_terminal();
        assert_eq!(app.floating_terminal_shown(), None);
        assert!(app.parts.floating.tabs().is_empty());
        assert!(
            app.layout().contains(docked),
            "docked into the focused pane"
        );

        app.show_floating_terminal(idle_terminal());
        let killed = app.floating_terminal_shown().expect("shown");
        app.kill_floating_terminal();
        assert_eq!(app.floating_terminal_shown(), None);
        assert!(app.parts.floating.tabs().is_empty());
        assert!(app.open_tabs.terminal(&killed).is_none());
    }

    #[test]
    fn test_close_button_tooltip_names_command_and_key() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_terminal(idle_terminal());
        app.sync_floating_strip();
        let tip = &app.parts.floating.close_tip;
        assert!(tip.starts_with(HIDE_LABEL), "unexpected tooltip: {tip}");
        assert!(tip.contains("C-j"), "tooltip should name toggle key: {tip}");
    }

    #[test]
    fn test_a_pane_s_terminal_moves_onto_its_strip_and_docks_back() {
        let (mut app, pane) = app_pane_and_id();
        let other = app.alloc_tab_id();
        app.open_tabs.insert_terminal(other, idle_terminal());
        app.layout_mut().add_tab(other);
        app.float_terminal(other);
        assert!(!app.layout().contains(other), "out of its pane");
        assert_eq!(app.floating_terminal_shown(), Some(other), "in front");
        assert!(app.open_tabs.terminal(&other).is_some(), "still running");

        app.dock_floating_terminal();
        assert!(app.layout().contains(other), "back in a pane");
        assert!(app.layout().contains(pane));

        let (mut alone, only) = app_pane_and_id();
        assert_eq!(alone.layout().members(), [only]);
        alone.float_terminal(only);
        assert!(alone.layout().contains(only), "never the window's last tab");
        assert!(alone.parts.floating.tabs().is_empty());
    }
    #[test]
    fn test_its_shell_exiting_ends_it_and_the_next_toggle_starts_afresh() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_terminal(idle_terminal());
        let tab = app.floating_terminal_shown().expect("shown");
        insert_dead_pane(&mut app, tab);
        app.reap_dead_panes();
        assert!(app.parts.floating.tabs().is_empty(), "ended with its shell");
        assert_eq!(app.floating_terminal_shown(), None, "and put away");
        assert!(app.open_tabs.terminal(&tab).is_none());
        assert!(app.stale_records().is_empty(), "nothing left behind");
    }

    /// Where the shown Floating Terminal's close button was drawn, its
    /// panel drawn at `frame` in `window`, as a frame draws the tree.
    fn drawn_close(app: &mut App, window: &TestWindow, frame: Rect) -> Point {
        app.parts.last_frame.floating = Some(FloatingPaint {
            frame,
            paint: PanePaint {
                blinks: false,
                cells: Vec::new(),
                cols: 0,
                fills: Vec::new(),
                highlights: Vec::new(),
                origin: (frame.x, frame.y),
                rows: 0,
                scrollbar: None,
                scrollbar_across: None,
            },
        });
        let mut drawn = window.frame();
        app.dress_tree(&mut drawn);
        app.draw_view_tree(&mut drawn);
        let words = misty::testing::drawn_text(&drawn).join("\n");
        assert!(
            words.contains("1: "),
            "the strip's tab in the header: {words}"
        );
        let id = misty::testing::node_named(&drawn, "Close").expect("a close button");
        let tree = misty::testing::access_tree(&drawn, "t");
        let node = misty::testing::access_node(&tree, id).expect("its node");
        let bounds = node.bounds().expect("drawn somewhere");
        Point::new(
            ((bounds.x0 + bounds.x1) / 2.0) as f32,
            ((bounds.y0 + bounds.y1) / 2.0) as f32,
        )
    }

    #[test]
    fn test_the_header_s_close_button_is_misty_s_and_puts_it_away() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_terminal(idle_terminal());
        let mut window = TestWindow::new(800, 600);
        let frame = Rect::new(100.0, 100.0, 400.0, 300.0);
        let close = drawn_close(&mut app, &window, frame);
        assert!(
            close.x > frame.x + frame.width / 2.0 && close.y < frame.y + 60.0,
            "at the header's right: {close:?}"
        );
        let press = |pressed| {
            Input::PointerButton(ButtonInput {
                button: PointerButton::Left,
                mods: Mods::NONE,
                position: close,
                pressed,
            })
        };
        let mut cx = window.cx();
        app.offer_to_window_parts(&Input::PointerMoved(close), &mut cx);
        assert!(app.offer_to_window_parts(&press(true), &mut cx));
        app.offer_to_window_parts(&press(false), &mut cx);
        assert_eq!(
            app.floating_terminal_shown(),
            None,
            "the close button puts it away"
        );
    }

    #[test]
    fn test_the_frame_is_centered_in_the_panes_band() {
        let (app, _) = app_pane_and_id();
        let band = app.viewport_rect();
        let frame = app.floating_terminal_frame();
        assert!(
            band.contains(Point::new(frame.x, frame.y)),
            "{frame:?} in {band:?}"
        );
        let left = frame.x - band.x;
        let right = band.x + band.width - (frame.x + frame.width);
        assert!((left - right).abs() <= 1.0, "centered: {left} vs {right}");
        let text = app.floating_terminal_text();
        assert_eq!(
            (text.x, text.width),
            (frame.x, frame.width),
            "across, as a pane"
        );
        assert!(text.height < frame.height, "under the header, inset below");
    }

    #[test]
    fn test_a_command_run_while_it_shows_starts_in_its_folder() {
        let mut app = App::new();
        let main = app.layout().focused();
        let mut terminal = idle_terminal();
        terminal.feed_program_output(b"\x1b]7;file://localhost/work/main\x1b\\");
        app.open_tabs.insert_terminal(main, terminal);
        let mut floating = idle_terminal();
        floating.feed_program_output(b"\x1b]7;file://localhost/work/floating\x1b\\");
        app.show_floating_terminal(floating);

        let floating = PathBuf::from("/work/floating");
        assert_eq!(app.working_dir(), floating, "where it is worked in");
        assert_eq!(
            app.main_working_dir(),
            PathBuf::from("/work/main"),
            "the tab under it, where a new Floating Terminal tab starts"
        );
        // The palette puts it away while it is open; the command chosen in
        // it still starts where the terminal was working.
        let shown = app.floating_terminal_shown();
        pane_picker(&mut app, "test_panes");
        assert_eq!(app.floating_terminal_shown(), None, "away while picking");
        app.parts.floating_made_way = shown;
        assert_eq!(app.working_dir(), floating, "the row chosen starts there");
        app.parts.floating_made_way = None;
        assert_eq!(app.working_dir(), PathBuf::from("/work/main"), "put away");
    }

    #[test]
    fn test_a_pane_split_while_it_shows_starts_in_its_folder() {
        let mut app = App::new();
        let main = app.layout().focused();
        let mut terminal = idle_terminal();
        terminal.feed_program_output(b"\x1b]7;file://localhost/work/main\x1b\\");
        app.open_tabs.insert_terminal(main, terminal);
        let mut floating = idle_terminal();
        floating.feed_program_output(b"\x1b]7;file://localhost/work/floating\x1b\\");
        app.show_floating_terminal(floating);
        let shown = app.floating_terminal_shown().expect("shown");

        app.handle_action(
            Action::SplitPane(winter_model::layout::Direction::Horizontal),
            shown,
        );
        assert_eq!(
            app.floating_terminal_shown(),
            None,
            "it makes way for the split"
        );
        let launcher = app.layout().focused();
        assert_ne!(launcher, main, "the new pane has the keyboard");
        assert_eq!(
            app.open_tabs
                .page(&launcher)
                .and_then(|slot| slot.page.cwd()),
            Some(PathBuf::from("/work/floating")),
            "where it was working, not the tab under it"
        );
        assert_eq!(
            app.parts.floating_made_way, None,
            "forgotten once the split is made"
        );
    }
}
