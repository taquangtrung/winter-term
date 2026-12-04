//! The Floating Terminal: one terminal over the middle of the window, for a
//! command run beside the work without a tab of its own. `Terminal: Toggle
//! Floating Terminal` shows it, and again puts it away; put away, its program
//! goes on out of sight, and the next toggle brings back the same terminal.
//! It lives among the open tabs but in no pane, so it never clutters a
//! strip; its shell exiting ends it, and the next toggle starts a fresh one.
//! A header across its top names it and its project, as a picker's does,
//! its close button putting it away.
//!
//! Each project has a Floating Terminal of its own: a working tree of any
//! version control tool, an agent's worktree being one of its own. The
//! toggle shows the one of the focused tab's project, so a build left
//! running in one project is there again on going back to it; a tab in no
//! project has the window's own. One shows at a time.
//!
//! Its header lists every project of the window's tabs, pane by pane, then
//! those of the workspaces put aside, each marked as running or not started
//! yet: a click on one, or `C-]` and `C-[` (the next and previous tab's keys)
//! switches to that project's, starting it when it has none. None is made
//! by hand; each project has its one.

use std::path::{Path, PathBuf};

use misty::widgets::{
    FrameHeader, PopupFrame, draw_frame_header, draw_styled_label, frame_header_height,
    styled_label_width,
};
use misty::{
    CellMetrics, ControlSize, EventCx, Frame, Input, MeasureCx, Paragraph, Point, PointerButton,
    Rect, Span, StyledText, Svg, TextColor, ThemeToken,
};

use winter_model::input::Action;
use winter_model::layout::TabId;
use winter_terminal::session::Terminal;

use crate::icons;
use crate::render::PanePaint;
use crate::window::App;
use crate::window::panels::views::sessions::Standing;
use crate::window::strip::view::min_tab_width;
use crate::window::tabbar::with_keys;

// ========================================================================
// Constants
// ========================================================================

/// The share of the panes' band the Floating Terminal takes, across and down.
const SHARE: (f32, f32) = (0.8, 0.7);

/// The room between the Floating Terminal's frame and its text, in logical
/// pixels.
const INSET: f32 = 8.0;

/// The thickness of the line under its header, in logical pixels.
const HEADER_LINE: f32 = 1.0;

/// Left padding before the header's project pills, in logical pixels.
const HEADER_EDGE_PAD: f32 = 10.0;

/// Right padding before the header's close button, in logical pixels.
const HEADER_RIGHT_PAD: f32 = 8.0;

/// Horizontal gap between adjacent project tabs and their divider, in logical pixels.
const PILL_GAP: f32 = 6.0;

/// Horizontal padding inside each project tab, in logical pixels.
const PILL_PAD_X: f32 = 8.0;

/// Terminal symbol icon size as a share of the UI label line height.
const TAB_ICON_SHARE: f32 = 0.85;

/// Horizontal gap between a tab's terminal icon and its label, in logical pixels.
const TAB_ICON_GAP: f32 = 5.0;

/// Thickness of the vertical border drawn between project tabs, in logical pixels.
const TAB_DIVIDER_WIDTH: f32 = 1.0;

/// Ellipsis appended when a Floating Terminal tab label is shortened to fit.
const ELLIPSIS: char = '…';

/// Bundled monochrome terminal symbol drawn on each Floating Terminal tab.
const TERMINAL_SYMBOL: &str = "symbols/terminal";

/// What the header calls the window's own Floating Terminal, for tabs in
/// no project, and what its tooltip says of it.
const WINDOW_LABEL: &str = "Window";
const WINDOW_NOTE: &str = "for tabs in no project";

/// Tooltip title for the header's close button, paired with the toggle key.
const HIDE_LABEL: &str = "Hide Floating Terminal";
const TOGGLE_COMMAND: &str = "floating_terminal";

// ========================================================================
// Data Structures
// ========================================================================

/// One of the window's Floating Terminals, once it has been opened.
pub(in crate::window) struct FloatingTerminal {
    /// Where its header's close button was drawn last, once it was.
    pub(in crate::window) close: Option<Rect>,
    /// Whether the pointer is over the close button.
    pub(in crate::window) close_hovered: bool,
    /// Index in `switcher` of the project pill currently under the pointer.
    pub(in crate::window) hovered_pill: Option<usize>,
    /// Where each project pill in `switcher` was drawn last, in the same order.
    pub(in crate::window) pills: Vec<Rect>,
    /// The root of the project it belongs to, `None` for the window's own.
    pub(in crate::window) project: Option<PathBuf>,
    /// Whether it is over the window now.
    pub(in crate::window) shown: bool,
    /// While it shows, the projects its header lists to switch between, in
    /// order, as worked out when it was shown.
    pub(in crate::window) switcher: Vec<Option<PathBuf>>,
    /// Its terminal among the open tabs, in no pane.
    pub(in crate::window) tab: TabId,
}

// ========================================================================
// FloatingTerminal Implementations
// ========================================================================

impl FloatingTerminal {
    /// `project`'s Floating Terminal on `tab`, over the window if `shown`.
    pub(in crate::window) fn new(project: Option<PathBuf>, tab: TabId, shown: bool) -> Self {
        Self {
            close: None,
            close_hovered: false,
            hovered_pill: None,
            pills: Vec::new(),
            project,
            shown,
            switcher: Vec::new(),
            tab,
        }
    }
}

/// The Floating Terminal as the last frame resolved it, for misty to draw.
pub(in crate::window) struct FloatingPaint {
    /// The frame around it.
    pub(in crate::window) frame: Rect,
    /// Its cells.
    pub(in crate::window) paint: PanePaint,
}

// ========================================================================
// App: the Floating Terminal
// ========================================================================

impl App {
    /// `Terminal: Toggle Floating Terminal`: put the Floating Terminal away when
    /// one shows, else show the focused tab's project's, starting one when
    /// there is none.
    pub(in crate::window) fn toggle_floating_terminal(&mut self) {
        let project = self.focused_project();
        self.toggle_floating_terminal_for(project);
    }

    /// Put the Floating Terminal away when one shows, else show `project`'s,
    /// starting one when it has none.
    fn toggle_floating_terminal_for(&mut self, project: Option<PathBuf>) {
        if self.shown_floating().is_some() {
            self.hide_floating_terminal();
            return;
        }
        let kept = self.parts.floating.iter().position(|floating| {
            floating.project == project && self.open_tabs.terminal(&floating.tab).is_some()
        });
        match kept {
            Some(at) => {
                self.parts.floating[at].shown = true;
                self.resize_floating_terminal();
                self.list_floating_projects();
                self.sync_focus_reports();
            }
            None => self.open_floating_terminal(project),
        }
        self.dirty = true;
    }

    /// `C-]` or `C-[` while a Floating Terminal shows: switch to the next or
    /// previous project's in its header, by `step`, stopping at the ends.
    pub(in crate::window) fn step_floating_terminal(&mut self, step: isize) {
        let Some(shown) = self.shown_floating() else {
            return;
        };
        let at = shown
            .switcher
            .iter()
            .position(|project| *project == shown.project);
        let target = at
            .and_then(|at| at.checked_add_signed(step))
            .and_then(|at| shown.switcher.get(at))
            .cloned();
        if let Some(project) = target {
            self.switch_floating_terminal(project);
        }
    }

    /// Show `project`'s Floating Terminal in place of the one shown. One
    /// whose shell ended since the header listed it is never started again
    /// here, only by `C-j`: the header drops it instead.
    fn switch_floating_terminal(&mut self, project: Option<PathBuf>) {
        if self
            .shown_floating()
            .is_some_and(|floating| floating.project == project)
        {
            return;
        }
        let runs = self.parts.floating.iter().any(|floating| {
            floating.project == project && self.open_tabs.terminal(&floating.tab).is_some()
        });
        if !runs {
            self.list_floating_projects();
            self.dirty = true;
            return;
        }
        self.hide_floating_terminal();
        self.toggle_floating_terminal_for(project);
    }

    /// Note on the shown Floating Terminal the projects its header lists:
    /// those whose Floating Terminal runs, in the order of the window's
    /// tabs, pane by pane, then of each workspace put aside's by name, then
    /// any other, each once. A project not started is left out: one starts
    /// only when toggled by hand. Worked out on showing, not each frame, as
    /// finding a folder's project reads the disk.
    fn list_floating_projects(&mut self) {
        let mut tabs = self.layout().members();
        let mut parked: Vec<_> = self.workspace.parked.iter().collect();
        parked.sort_by(|a, b| a.0.cmp(b.0));
        tabs.extend(parked.into_iter().flat_map(|(_, layout)| layout.members()));
        let running: Vec<Option<PathBuf>> = self
            .parts
            .floating
            .iter()
            .filter(|floating| self.open_tabs.terminal(&floating.tab).is_some())
            .map(|floating| floating.project.clone())
            .collect();
        let found = tabs
            .into_iter()
            .filter_map(|tab| self.tab_project(tab))
            .filter(|project| running.contains(project));
        let mut projects: Vec<Option<PathBuf>> = Vec::new();
        for project in found.chain(running.iter().cloned()) {
            if !projects.contains(&project) {
                projects.push(project);
            }
        }
        if let Some(floating) = self.shown_floating_mut() {
            floating.hovered_pill = None;
            floating.pills.clear();
            floating.switcher = projects;
        }
    }

    /// The project of `tab`, by the folder it works in: `Some(None)` for a
    /// folder in no project, `None` for a tab that names no folder.
    fn tab_project(&self, tab: TabId) -> Option<Option<PathBuf>> {
        let dir = self
            .open_tabs
            .page(&tab)
            .and_then(|slot| slot.page.cwd())
            .or_else(|| {
                self.open_tabs
                    .terminal(&tab)
                    .and_then(|terminal| terminal.cwd())
                    .map(PathBuf::from)
            })?;
        Some(winter_base::project::repository_root(&dir))
    }

    /// The root of the focused tab's project: the working tree it is in, of
    /// any version control tool, or `None` in no project.
    fn focused_project(&self) -> Option<PathBuf> {
        self.focused_start_cwd()
            .and_then(|cwd| winter_base::project::repository_root(Path::new(&cwd)))
    }

    /// The Floating Terminal that shows, if one does.
    fn shown_floating(&self) -> Option<&FloatingTerminal> {
        self.parts.floating.iter().find(|floating| floating.shown)
    }

    /// The same, to change.
    fn shown_floating_mut(&mut self) -> Option<&mut FloatingTerminal> {
        self.parts
            .floating
            .iter_mut()
            .find(|floating| floating.shown)
    }

    /// Start a shell at `project`'s root, or in the folder of the tab worked
    /// in for none, and show it as `project`'s Floating Terminal.
    fn open_floating_terminal(&mut self, project: Option<PathBuf>) {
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
        let cwd = project
            .as_ref()
            .map(|root| root.to_string_lossy().into_owned())
            .or_else(|| self.focused_start_cwd());
        if let Some(terminal) = self.spawn_terminal_or_notify(
            cols.max(1),
            rows.max(1),
            shell.as_deref(),
            scrollback,
            cwd.as_deref(),
        ) {
            self.show_floating_for(project, terminal);
        }
    }

    /// Show `terminal` as `project`'s Floating Terminal, ending any it
    /// replaces and putting any other away.
    pub(in crate::window) fn show_floating_for(
        &mut self,
        project: Option<PathBuf>,
        terminal: Terminal,
    ) {
        let replaced: Vec<TabId> = self
            .parts
            .floating
            .iter()
            .filter(|floating| floating.project == project)
            .map(|floating| floating.tab)
            .collect();
        self.parts
            .floating
            .retain(|floating| floating.project != project);
        for tab in replaced {
            self.drop_tab_state(tab);
        }
        for floating in &mut self.parts.floating {
            floating.shown = false;
        }
        let tab = self.alloc_tab_id();
        self.open_tabs.insert_terminal(tab, terminal);
        self.parts
            .floating
            .push(FloatingTerminal::new(project, tab, true));
        self.resize_floating_terminal();
        self.list_floating_projects();
        self.sync_focus_reports();
    }

    /// Show again the Floating Terminal a reload brought back as showing,
    /// fitted to its frame and headed by the window's projects as when it
    /// was opened; the first, should more than one say so.
    pub(in crate::window) fn reshow_floating_terminal(&mut self) {
        let mut seen = false;
        for floating in &mut self.parts.floating {
            if floating.shown && std::mem::replace(&mut seen, true) {
                floating.shown = false;
            }
        }
        if seen {
            self.resize_floating_terminal();
            self.list_floating_projects();
            self.dirty = true;
        }
    }

    /// Put the Floating Terminal out of sight, its program still running.
    pub(in crate::window) fn hide_floating_terminal(&mut self) {
        let hidden = self.floating_terminal_shown();
        for floating in &mut self.parts.floating {
            floating.shown = false;
        }
        self.parts.drawn_floating = None;
        if let Some(tab) = hidden {
            if self.input.pointer.scrollbar_hover == Some(tab) {
                self.input.pointer.scrollbar_hover = None;
            }
            if self
                .input
                .pointer
                .scrollbar_drag
                .is_some_and(|drag| drag.tab == tab)
            {
                self.input.pointer.scrollbar_drag = None;
            }
            self.input.pointer.hovered_url = None;
        }
        self.sync_focus_reports();
        self.dirty = true;
    }

    /// Move the shown Floating Terminal into the focused pane as a normal tab.
    pub(in crate::window) fn dock_floating_terminal(&mut self) {
        let Some(index) = self.parts.floating.iter().position(|f| f.shown) else {
            return;
        };
        let floating = self.parts.floating.remove(index);
        self.parts.drawn_floating = None;
        self.input.pointer.hovered_url = None;
        if self.open_tabs.terminal(&floating.tab).is_some() {
            self.layout_mut().add_tab(floating.tab);
            self.after_tab_change();
        }
        self.sync_focus_reports();
        self.dirty = true;
    }

    /// End the shown Floating Terminal cleanly instead of hiding it.
    pub(in crate::window) fn kill_floating_terminal(&mut self) {
        if let Some(tab) = self.floating_terminal_shown() {
            self.reap_floating_terminal(tab);
        }
    }

    /// The Floating Terminal's tab while it shows: it has the keyboard then.
    pub(in crate::window) fn floating_terminal_shown(&self) -> Option<TabId> {
        self.shown_floating().map(|floating| floating.tab)
    }

    /// Whether `tab` is a Floating Terminal's, shown or not.
    pub(in crate::window) fn is_floating_terminal(&self, tab: TabId) -> bool {
        self.parts
            .floating
            .iter()
            .any(|floating| floating.tab == tab)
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

    /// Where the Floating Terminal's text goes: its frame under its header,
    /// less the inset.
    pub(in crate::window) fn floating_terminal_text(&self) -> Rect {
        let frame = self.floating_terminal_frame();
        let inset = self
            .renderer
            .as_ref()
            .map_or(INSET, |renderer| INSET * renderer.scale_factor() as f32)
            .round();
        let top = self.floating_header_height() + inset;
        Rect::new(
            frame.x + inset,
            frame.y + top,
            (frame.width - 2.0 * inset).max(1.0),
            (frame.height - top - inset).max(1.0),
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

    /// The tab worked in, which keys and commands act on: the Floating Terminal
    /// while it shows, else the focused tab.
    pub(in crate::window) fn key_target(&self) -> TabId {
        self.floating_terminal_shown()
            .unwrap_or_else(|| self.layout().focused())
    }

    /// `action` sent to `focused` and the tab it is for: one that arranges
    /// the panes or their tabs puts a shown Floating Terminal away and acts on
    /// the focused tab, and closing the Floating Terminal only puts it away;
    /// `None` when nothing is left to do.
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
                self.hide_floating_terminal();
                None
            }
            // The next and previous tab's keys step through the projects'
            // Floating Terminals, as through a strip's tabs.
            Action::NextTab => {
                self.step_floating_terminal(1);
                None
            }
            Action::PrevTab => {
                self.step_floating_terminal(-1);
                None
            }
            action if arranges_panes(action) => {
                self.hide_floating_terminal();
                Some(self.layout().focused())
            }
            _ => Some(focused),
        }
    }

    /// Hand `input` to a shown Floating Terminal as a stacking window: its
    /// header's project pills and close button take chrome events, a press
    /// outside dismisses it, pointer events over its text area pass through
    /// to the terminal mouse handler, and events over the header or outside
    /// area are absorbed so nothing reaches the tiled panes underneath.
    pub(in crate::window) fn offer_to_floating_terminal(
        &mut self,
        input: &Input,
        _cx: &mut EventCx<'_>,
    ) -> bool {
        if self.floating_terminal_shown().is_none() {
            return false;
        }
        let close = self.shown_floating().and_then(|floating| floating.close);
        let on_close = |at: Point| close.is_some_and(|close| close.contains(at));
        let pill_hit = input.position().and_then(|at| {
            self.shown_floating()
                .and_then(|floating| floating.pills.iter().position(|rect| rect.contains(at)))
        });
        let frame = self.floating_terminal_frame();
        let text = self.floating_terminal_text();
        let close_lit = match input {
            Input::PointerMoved(at) => Some(on_close(*at)),
            Input::PointerLeft => Some(false),
            _ => None,
        };
        if let Some(lit) = close_lit {
            self.light_floating_close(lit);
        }
        let pill_lit = match input {
            Input::PointerMoved(_) => Some(pill_hit),
            Input::PointerLeft => Some(None),
            _ => None,
        };
        if let Some(hovered) = pill_lit {
            self.light_floating_pill(hovered);
        }
        let pressed_close = matches!(input, Input::PointerButton(press)
            if press.pressed && press.button == PointerButton::Left && on_close(press.position));
        let outside = matches!(input, Input::PointerButton(press)
            if press.pressed && !frame.contains(press.position));
        let continuing_gesture =
            self.input.pointer.mouse_down || self.input.pointer.forwarded_button.is_some();
        if !pressed_close
            && !outside
            && !continuing_gesture
            && let Input::PointerButton(press) = input
            && press.pressed
            && press.button == PointerButton::Left
            && let Some(at) = pill_hit
        {
            let project = self
                .shown_floating()
                .and_then(|floating| floating.switcher.get(at).cloned());
            if let Some(project) = project {
                self.switch_floating_terminal(project);
            }
            self.dirty = true;
            return true;
        }
        match input {
            Input::PointerButton(press) if press.pressed && press.button == PointerButton::Left => {
                if pressed_close || outside {
                    self.hide_floating_terminal();
                    return true;
                }
                !text.contains(press.position)
            }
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
                if self.input.pointer.hovered_url.take().is_some()
                    || self.input.pointer.scrollbar_hover.take().is_some()
                {
                    self.dirty = true;
                }
                true
            }
            Input::Wheel(_) => {
                let (x, y) = self.input.pointer.cursor_pos;
                !frame.contains(Point::new(x, y))
            }
            _ => false,
        }
    }

    /// Light the Floating Terminal's close button, or not, as the pointer is
    /// over it.
    fn light_floating_close(&mut self, hovered: bool) {
        if let Some(floating) = self.shown_floating_mut()
            && floating.close_hovered != hovered
        {
            floating.close_hovered = hovered;
            self.dirty = true;
        }
    }

    /// Light the Floating Terminal's hovered project pill, if changed.
    fn light_floating_pill(&mut self, hovered: Option<usize>) {
        if let Some(floating) = self.shown_floating_mut()
            && floating.hovered_pill != hovered
        {
            floating.hovered_pill = hovered;
            self.dirty = true;
        }
    }

    /// End the Floating Terminal on `tab`, its shell having exited, if it is
    /// one; whether it was.
    pub(in crate::window) fn reap_floating_terminal(&mut self, tab: TabId) -> bool {
        if !self.is_floating_terminal(tab) {
            return false;
        }
        if self.floating_terminal_shown() == Some(tab) {
            self.parts.drawn_floating = None;
        }
        self.parts.floating.retain(|floating| floating.tab != tab);
        self.drop_tab_state(tab);
        self.sync_focus_reports();
        self.dirty = true;
        true
    }

    /// Icon tint color for a Floating Terminal's project tab, reflecting its
    /// running state and whether it is active or hovered.
    fn floating_tab_icon_tint(
        &self,
        project: &Option<PathBuf>,
        active: bool,
        hovered: bool,
        theme: &misty::Theme,
    ) -> misty::Rgb {
        let standing_tint = self
            .parts
            .floating
            .iter()
            .find(|floating| floating.project == *project)
            .and_then(|floating| {
                let tab = floating.tab;
                let standing = self.tab_standing(tab);
                let attention = self.tab_shows_unseen(tab) || self.tab_waiting_for_password(tab);
                let busy =
                    self.busy.spinning.contains(&tab) || standing == Some(Standing::Working);
                match (standing, busy, attention) {
                    (Some(Standing::Asking(_)), _, _) | (_, _, true) => Some(theme.warning),
                    (_, true, _) => Some(theme.accent),
                    _ => None,
                }
            });
        standing_tint.unwrap_or_else(|| match (active, hovered) {
            (true, _) => theme.accent,
            (false, true) => theme.foreground,
            (false, false) => theme.muted,
        })
    }

    /// Draw the shown Floating Terminal the last frame resolved over `frame`:
    /// a floating box in the terminal's background, headed by its project
    /// switcher tabs (each with a terminal icon and a divider between them)
    /// and close button.
    pub(in crate::window) fn draw_floating_terminal(&mut self, frame: &mut Frame) {
        let header_height = self.floating_header_height();
        let hovered_close = self
            .shown_floating()
            .is_some_and(|floating| floating.close_hovered);
        let hovered_pill = self
            .shown_floating()
            .and_then(|floating| floating.hovered_pill);
        let (Some(floating), Some(renderer)) = (&self.parts.drawn_floating, &self.renderer) else {
            return;
        };
        let theme = renderer.misty_theme().clone();
        let background = renderer.theme().background;
        let scale_factor = renderer.scale_factor();
        let style = theme.shape.floating_box(
            misty::Rgb::new(background.r, background.g, background.b),
            theme.border,
            scale_factor,
        );
        frame.draw_box(floating.frame, &style);
        let paint = &floating.paint;
        let origin = Point::new(paint.origin.0, paint.origin.1);
        frame.clipped(floating.frame, |frame| {
            frame.draw_cells_in(paint, origin, &renderer.grid_font(), &theme);
            for fill in &paint.fills {
                frame.fill_rect(fill.rect, fill.color);
            }
        });
        let parts = PopupFrame::default().parts(
            floating.frame,
            &theme.shape,
            scale_factor,
            header_height,
        );
        let strip = parts.strip;
        let line = (HEADER_LINE * scale_factor as f32).round().max(1.0);
        let untitled = Paragraph::new();
        let mut header = FrameHeader::new(frame, &theme, &untitled);
        header.close_lit = hovered_close;
        frame.overlay(|frame| draw_frame_header(frame, &theme, &parts, &header));
        let close = parts.close.unwrap_or_default();
        let room = Rect::new(
            strip.x,
            strip.y,
            (close.x - strip.x).max(0.0),
            (strip.height - line).max(0.0),
        );

        if self.parts.toolbar_icons.get(TERMINAL_SYMBOL).is_none()
            && let Some(bytes) = icons::named_svg(TERMINAL_SYMBOL)
            && let Ok(svg) = Svg::parse(&bytes)
        {
            self.parts
                .toolbar_icons
                .insert(TERMINAL_SYMBOL.to_string(), svg);
        }
        let has_icon = self.parts.toolbar_icons.get(TERMINAL_SYMBOL).is_some();
        let entries: Vec<(String, bool, misty::Rgb)> = self
            .shown_floating()
            .map(|shown| {
                shown
                    .switcher
                    .iter()
                    .enumerate()
                    .map(|(index, project)| {
                        let active = *project == shown.project;
                        let hovered = hovered_pill == Some(index);
                        let tint = self.floating_tab_icon_tint(project, active, hovered, &theme);
                        (name_of(project), active, tint)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let scale = scale_factor as f32;
        let cx = MeasureCx::new(frame, &theme);
        let text_h = cx.label_line;
        let pill_h = cx.control_height(ControlSize::Compact).min(room.height);
        let pill_top = room.y + ((room.height - pill_h) / 2.0).round();
        let text_top = room.y + ((room.height - text_h) / 2.0).round();
        let edge_pad = (HEADER_EDGE_PAD * scale).round();
        let right_pad = (HEADER_RIGHT_PAD * scale).round();
        let pill_gap = (PILL_GAP * scale).round();
        let pill_pad_x = (PILL_PAD_X * scale).round();
        let icon_size = (text_h * TAB_ICON_SHARE).round().max(1.0);
        let icon_top = room.y + ((room.height - icon_size) / 2.0).round();
        let icon_gap = (TAB_ICON_GAP * scale).round();
        let divider_w = (TAB_DIVIDER_WIDTH * scale).round().max(1.0);
        let icon_w = match has_icon {
            true => icon_size + icon_gap,
            false => 0.0,
        };
        let styled_for = |label: &str, active: bool, hovered: bool| {
            let tone = match active || hovered {
                true => ThemeToken::Foreground,
                false => ThemeToken::Muted,
            };
            let span = Span::new(label, TextColor::Token(tone));
            let span = match active {
                true => span.bold(),
                false => span,
            };
            StyledText::from(span)
        };
        let natural_widths: Vec<f32> = entries
            .iter()
            .enumerate()
            .map(|(index, (label, active, _))| {
                let styled = styled_for(label, *active, hovered_pill == Some(index));
                let label_w = styled_label_width(frame, &theme, &styled);
                (2.0 * pill_pad_x + icon_w + label_w).ceil()
            })
            .collect();
        let divider_total =
            entries.len().saturating_sub(1) as f32 * (pill_gap + divider_w);
        let available = (room.width - edge_pad - right_pad - divider_total).max(0.0);
        let min_width = (min_tab_width(entries.len()) * scale).round();
        let tab_widths = allocate_tab_widths(&natural_widths, min_width, available);
        let mut pills = Vec::with_capacity(entries.len());

        frame.overlay(|frame| {
            let mut x = room.x + edge_pad;
            for (index, ((label, active, icon_tint), &tab_w)) in
                entries.iter().zip(&tab_widths).enumerate()
            {
                if index > 0 {
                    let divider_x = x + (pill_gap / 2.0).floor();
                    if divider_x + divider_w <= room.x + room.width {
                        frame.fill_rect(
                            Rect::new(divider_x, pill_top, divider_w, pill_h),
                            theme.border,
                        );
                    }
                    x += pill_gap + divider_w;
                }
                if tab_w <= 0.0 {
                    break;
                }
                let is_hovered = hovered_pill == Some(index);
                let pill = Rect::new(x, pill_top, tab_w, pill_h);
                if !*active && is_hovered {
                    frame.draw_box(pill, &theme.tab_hover_box(scale_factor));
                }
                let mut content_x = x + pill_pad_x;
                if has_icon && content_x + icon_size <= x + tab_w {
                    let icon_rect = Rect::new(content_x, icon_top, icon_size, icon_size);
                    frame.draw_named_icon(
                        &self.parts.toolbar_icons,
                        TERMINAL_SYMBOL,
                        icon_rect,
                        *icon_tint,
                    );
                    content_x += icon_w;
                }
                let label_room = (x + tab_w - content_x - pill_pad_x).max(0.0);
                let display = fit_tab_label(label, label_room, |text| {
                    let styled = styled_for(text, *active, is_hovered);
                    styled_label_width(frame, &theme, &styled)
                });
                let styled = styled_for(&display, *active, is_hovered);
                let text_clip = Rect::new(content_x, room.y, label_room, room.height);
                draw_styled_label(
                    frame,
                    &theme,
                    &styled,
                    Point::new(content_x, text_top),
                    text_clip,
                );
                pills.push(pill);
                x += tab_w;
            }
        });
        if let Some(floating) = self.shown_floating_mut() {
            floating.close = Some(close);
            floating.pills = pills;
        }
    }

    /// What the pointer over the shown Floating Terminal's header says, and
    /// where that part was drawn: the close button's command and key, or a
    /// project pill's name, root, and current subfolder.
    pub(in crate::window) fn floating_name_tooltip(&self) -> Option<(String, Rect)> {
        let shown = self.shown_floating()?;
        let (x, y) = self.input.pointer.cursor_pos;
        let point = Point::new(x, y);
        if let Some(close) = shown.close
            && close.contains(point)
        {
            let tip = with_keys(HIDE_LABEL, &self.keymap.chord_hint(TOGGLE_COMMAND));
            return Some((tip, close));
        }
        let (at, &rect) = shown
            .pills
            .iter()
            .enumerate()
            .find(|(_, rect)| rect.contains(point))?;
        let project = shown.switcher.get(at)?;
        let cwd = self
            .parts
            .floating
            .iter()
            .find(|f| f.project == *project)
            .and_then(|f| self.open_tabs.terminal(&f.tab))
            .and_then(|term| term.cwd());
        let tip = match (project, cwd) {
            (Some(root), Some(dir)) if Path::new(&dir) != root => {
                let shown_dir = Path::new(&dir)
                    .strip_prefix(root)
                    .map(|rel| rel.display().to_string())
                    .unwrap_or(dir);
                format!("{}: {} ({})", name_of(project), root.display(), shown_dir)
            }
            (Some(root), _) => format!("{}: {}", name_of(project), root.display()),
            (None, Some(dir)) => format!("{WINDOW_LABEL}: {dir}"),
            (None, None) => format!("{WINDOW_LABEL}: {WINDOW_NOTE}"),
        };
        Some((tip, rect))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What a Floating Terminal's header calls the project at `root`: its
/// repository's name, and for another worktree of it, as an agent's, its own
/// folder too, so it is told from the main one.
fn project_label(root: &Path) -> String {
    let folder = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    match winter_base::project::repository_name(root) {
        Some(name) if name != folder => format!("{name} ({folder})"),
        _ => folder,
    }
}

/// What the header calls `project`: its name, or the window's for none.
fn name_of(project: &Option<PathBuf>) -> String {
    match project {
        Some(root) => project_label(root),
        None => WINDOW_LABEL.to_string(),
    }
}

/// Allocate header widths across tabs using water-filling with a progressive
/// minimum width: each tab aims for at least `min_width` (or its natural width
/// if wider), and when the header is tight, shorter tabs keep their target
/// width while longer tabs share the remaining room equally.
fn allocate_tab_widths(natural: &[f32], min_width: f32, available: f32) -> Vec<f32> {
    if natural.is_empty() || available <= 0.0 {
        return vec![0.0; natural.len()];
    }
    let desired: Vec<f32> = natural.iter().map(|&w| w.max(min_width)).collect();
    let total: f32 = desired.iter().sum();
    if total <= available {
        return desired;
    }
    let mut order: Vec<usize> = (0..desired.len()).collect();
    order.sort_by(|&a, &b| desired[a].total_cmp(&desired[b]));

    let mut widths = vec![0.0; desired.len()];
    let mut remaining = available;
    for (pos, &idx) in order.iter().enumerate() {
        let left = (order.len() - pos) as f32;
        let share = (remaining / left).floor();
        if desired[idx] <= share {
            widths[idx] = desired[idx];
            remaining = (remaining - desired[idx]).max(0.0);
        } else {
            for &rest in &order[pos..] {
                widths[rest] = share;
            }
            break;
        }
    }
    widths
}

/// Fit `label` into `max_width` using `measure`, trimming trailing characters
/// and appending an ellipsis when it does not fit whole.
fn fit_tab_label(label: &str, max_width: f32, measure: impl Fn(&str) -> f32) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    if measure(label) <= max_width {
        return label.to_string();
    }
    let chars: Vec<char> = label.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let head: String = chars[..mid].iter().collect();
        let candidate = format!("{}{ELLIPSIS}", head.trim_end());
        if measure(&candidate) <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        let single = ELLIPSIS.to_string();
        return match measure(&single) <= max_width {
            true => single,
            false => String::new(),
        };
    }
    let head: String = chars[..lo].iter().collect();
    format!("{}{ELLIPSIS}", head.trim_end())
}

/// Whether `action` arranges the panes or the tabs in them, which the
/// Floating Terminal, in no pane, makes way for.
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

    /// Offer `input` to `app`'s Floating Terminal, as the window does.
    fn offer(app: &mut App, input: &Input) -> bool {
        let mut window = misty::testing::TestWindow::new(800, 600);
        app.offer_to_floating_terminal(input, &mut window.cx())
    }

    #[test]
    fn test_toggling_hides_and_brings_back_the_same_terminal_in_no_pane() {
        let (mut app, pane) = app_pane_and_id();
        app.show_floating_for(None, idle_terminal());
        let tab = app.floating_terminal_shown().expect("shown");
        assert!(!app.layout().contains(tab), "in no pane");
        assert_eq!(app.key_target(), tab, "it has the keyboard");

        app.toggle_floating_terminal_for(None);
        assert_eq!(app.floating_terminal_shown(), None, "put away");
        assert!(app.open_tabs.terminal(&tab).is_some(), "still running");
        assert_eq!(app.key_target(), pane, "keys go back to the pane");

        app.toggle_floating_terminal_for(None);
        assert_eq!(
            app.floating_terminal_shown(),
            Some(tab),
            "the same terminal"
        );
    }

    #[test]
    fn test_a_reload_shows_again_the_one_floating_terminal_that_showed() {
        let (mut app, _) = app_pane_and_id();
        let (a, b) = (PathBuf::from("/projects/a"), PathBuf::from("/projects/b"));
        // As a reload brings them back: both say they showed.
        for project in [a.clone(), b] {
            let tab = app.alloc_tab_id();
            app.open_tabs.insert_terminal(tab, idle_terminal());
            app.parts
                .floating
                .push(FloatingTerminal::new(Some(project), tab, true));
        }
        app.reshow_floating_terminal();
        let shown: Vec<_> = app.parts.floating.iter().filter(|f| f.shown).collect();
        assert_eq!(shown.len(), 1, "one shows at a time");
        assert_eq!(shown[0].project, Some(a));
        assert!(!shown[0].switcher.is_empty(), "headed by the projects");
    }

    #[test]
    fn test_its_header_lists_each_running_project_once_and_none_not_started() {
        let (mut app, pane) = app_pane_and_id();
        let (a, b) = (PathBuf::from("/projects/a"), PathBuf::from("/projects/b"));
        app.show_floating_for(Some(a.clone()), idle_terminal());
        app.show_floating_for(Some(b.clone()), idle_terminal());
        let switcher = &app.shown_floating().expect("shown").switcher;
        for project in [Some(a.clone()), Some(b.clone())] {
            let times = switcher.iter().filter(|listed| **listed == project).count();
            assert_eq!(times, 1, "{project:?} in {switcher:?}");
        }
        // The pane's own project has none started, so it is left out.
        let pane_project = app.tab_project(pane).expect("the pane names its folder");
        assert!(!switcher.contains(&pane_project), "{switcher:?}");
        assert_eq!(app.parts.floating.len(), 2, "none started by listing");
    }

    #[test]
    fn test_switching_to_a_project_whose_shell_ended_starts_none() {
        let (mut app, _) = app_pane_and_id();
        let (a, b) = (PathBuf::from("/projects/a"), PathBuf::from("/projects/b"));
        app.show_floating_for(Some(a.clone()), idle_terminal());
        let ended = app.parts.floating[0].tab;
        app.show_floating_for(Some(b.clone()), idle_terminal());
        app.drop_tab_state(ended);
        let running = app.open_tabs.terminals().count();
        app.switch_floating_terminal(Some(a.clone()));
        let shown = app.shown_floating().expect("still shown");
        assert_eq!(shown.project, Some(b), "the one shown stays");
        assert!(
            !shown.switcher.contains(&Some(a)),
            "dropped from the header"
        );
        assert_eq!(app.open_tabs.terminals().count(), running, "none started");
    }

    #[test]
    fn test_the_next_and_previous_tab_keys_step_through_the_projects_to_the_ends() {
        let (mut app, pane) = app_pane_and_id();
        let (a, b) = (PathBuf::from("/projects/a"), PathBuf::from("/projects/b"));
        // The pane's own project comes first in the header; it runs one too,
        // so no step starts a shell.
        let first = app.tab_project(pane).expect("the pane names its folder");
        app.show_floating_for(first.clone(), idle_terminal());
        app.show_floating_for(Some(a.clone()), idle_terminal());
        app.show_floating_for(Some(b.clone()), idle_terminal());
        let listed = app.shown_floating().expect("shown").switcher.clone();
        assert_eq!(listed, [first.clone(), Some(a.clone()), Some(b.clone())]);
        let shown = app.shown_floating().expect("shown");
        assert_eq!(shown.project, Some(b.clone()));
        let ctrl = |ch| Key {
            alt: false,
            code: KeyCode::Char(ch),
            ctrl: true,
            shift: false,
            sup: false,
        };
        let shown = |app: &App| app.shown_floating().and_then(|f| f.project.clone());
        app.route_key(true, ctrl(']'));
        assert_eq!(shown(&app), Some(b.clone()), "stops at the last");
        app.route_key(true, ctrl('['));
        assert_eq!(shown(&app), Some(a), "back to the one before");
        app.route_key(true, ctrl('['));
        app.route_key(true, ctrl('['));
        assert_eq!(shown(&app), first, "stops at the first");
        assert_eq!(app.parts.floating.len(), 3, "none made by stepping");
    }

    #[test]
    fn test_its_key_puts_it_away_from_inside_and_typing_reaches_it() {
        let (mut app, _) = app_pane_and_id();
        let terminal = Terminal::with_command(40, 10, CommandBuilder::new("cat"), 1000)
            .expect("test terminal spawn");
        app.show_floating_for(None, terminal);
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
    fn test_arranging_the_panes_puts_it_away_and_closing_it_only_hides_it() {
        let (mut app, pane) = app_pane_and_id();
        app.show_floating_for(None, idle_terminal());
        let tab = app.floating_terminal_shown().expect("shown");

        assert_eq!(
            app.floating_terminal_yields(&Action::CloseTab(None), tab),
            None
        );
        assert_eq!(app.floating_terminal_shown(), None, "closing hides it");
        assert!(app.layout().contains(pane), "the pane under it stays");

        app.toggle_floating_terminal_for(None);
        assert_eq!(
            app.floating_terminal_yields(&Action::ZoomPane, tab),
            Some(pane),
            "a pane action goes to the focused tab"
        );
        assert_eq!(app.floating_terminal_shown(), None);

        app.toggle_floating_terminal_for(None);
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
        let (mut app, _) = app_pane_and_id();
        assert!(!offer(&mut app, &Input::PointerMoved(Point::new(1.0, 1.0))));
        app.show_floating_for(None, idle_terminal());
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
        assert!(offer(&mut app, &press(Point::new(0.0, 0.0))));
        assert_eq!(
            app.floating_terminal_shown(),
            None,
            "a press outside hides it"
        );
    }

    #[test]
    fn test_cursor_icon_treats_floating_terminal_as_stacking_window() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_for(None, idle_terminal());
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
    fn test_dock_and_kill_floating_terminal() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_for(None, idle_terminal());
        let docked = app.floating_terminal_shown().expect("shown");
        app.dock_floating_terminal();
        assert_eq!(app.floating_terminal_shown(), None);
        assert!(app.parts.floating.is_empty());
        assert!(app.layout().contains(docked), "docked into the focused pane");

        app.show_floating_for(None, idle_terminal());
        let killed = app.floating_terminal_shown().expect("shown");
        app.kill_floating_terminal();
        assert_eq!(app.floating_terminal_shown(), None);
        assert!(app.parts.floating.is_empty());
        assert!(app.open_tabs.terminal(&killed).is_none());
    }

    #[test]
    fn test_close_button_tooltip_names_command_and_key() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_for(None, idle_terminal());
        let frame = app.floating_terminal_frame();
        let close = Rect::new(frame.x + frame.width - 30.0, frame.y + 4.0, 20.0, 20.0);
        app.shown_floating_mut().expect("shown").close = Some(close);
        app.input.pointer.cursor_pos = (close.x + 10.0, close.y + 10.0);
        let (tip, rect) = app.floating_name_tooltip().expect("close tooltip");
        assert_eq!(rect, close);
        assert!(tip.starts_with(HIDE_LABEL), "unexpected tooltip: {tip}");
        assert!(tip.contains("C-j"), "tooltip should name toggle key: {tip}");
    }

    #[test]
    fn test_project_pills_light_on_hover_and_switch_on_click() {
        let (mut app, _) = app_pane_and_id();
        let (a, b) = (PathBuf::from("/work/a"), PathBuf::from("/work/b"));
        app.show_floating_for(Some(a.clone()), idle_terminal());
        app.show_floating_for(Some(b.clone()), idle_terminal());
        let frame = app.floating_terminal_frame();
        let pill_a = Rect::new(frame.x + 28.0, frame.y + 4.0, 50.0, 20.0);
        let pill_b = Rect::new(frame.x + 84.0, frame.y + 4.0, 50.0, 20.0);
        app.shown_floating_mut().expect("shown").pills = vec![pill_a, pill_b];

        let over_a = Point::new(pill_a.x + 10.0, pill_a.y + 10.0);
        assert!(offer(&mut app, &Input::PointerMoved(over_a)));
        assert_eq!(
            app.shown_floating().expect("shown").hovered_pill,
            Some(0),
            "hover lights the first project pill"
        );
        app.input.pointer.cursor_pos = (over_a.x, over_a.y);
        let (tip, rect) = app.floating_name_tooltip().expect("pill tooltip");
        assert_eq!(rect, pill_a);
        assert!(tip.contains("/work/a"), "unexpected pill tooltip: {tip}");

        let click_a = Input::PointerButton(ButtonInput {
            button: PointerButton::Left,
            mods: Mods::NONE,
            position: over_a,
            pressed: true,
        });
        assert!(offer(&mut app, &click_a));
        assert_eq!(
            app.shown_floating().expect("shown").project,
            Some(a),
            "clicking pill switches to that project's Floating Terminal"
        );
    }

    #[test]
    fn test_allocate_tab_widths_applies_min_width_and_trims_long_ones() {
        assert_eq!(
            allocate_tab_widths(&[60.0, 60.0, 100.0], 120.0, 500.0),
            vec![120.0, 120.0, 120.0],
            "short tabs expand to the minimum width when room allows"
        );
        assert_eq!(
            allocate_tab_widths(&[60.0, 60.0, 300.0], 100.0, 360.0),
            vec![100.0, 100.0, 160.0],
            "short tabs hold the minimum width while the long tab takes the remaining room"
        );
        assert_eq!(
            allocate_tab_widths(&[50.0, 200.0, 250.0], 80.0, 280.0),
            vec![80.0, 100.0, 100.0],
            "multiple long tabs split the remaining room equally"
        );
        assert!(
            min_tab_width(2) > min_tab_width(6),
            "minimum tab width steps down as tab count grows"
        );
    }

    #[test]
    fn test_fit_tab_label_truncates_with_ellipsis_when_narrow() {
        let measure = |s: &str| s.chars().count() as f32 * 10.0;
        assert_eq!(fit_tab_label("winter", 60.0, measure), "winter");
        assert_eq!(fit_tab_label("winter-term", 60.0, measure), "winte…");
        assert_eq!(fit_tab_label("winter", 10.0, measure), "…");
        assert_eq!(fit_tab_label("winter", 0.0, measure), "");
    }

    #[test]
    fn test_each_project_keeps_a_floating_terminal_of_its_own() {
        let (mut app, _) = app_pane_and_id();
        let (a, b) = (PathBuf::from("/work/a"), PathBuf::from("/work/b"));
        app.show_floating_for(Some(a.clone()), idle_terminal());
        let a_tab = app.floating_terminal_shown().expect("a's shows");
        app.hide_floating_terminal();
        app.show_floating_for(Some(b.clone()), idle_terminal());
        let b_tab = app.floating_terminal_shown().expect("b's shows");
        assert_ne!(a_tab, b_tab, "a terminal each");
        assert_eq!(app.parts.floating.len(), 2, "a's runs on, put away");

        app.toggle_floating_terminal_for(Some(a.clone()));
        assert_eq!(
            app.floating_terminal_shown(),
            None,
            "the toggle puts b's away first"
        );
        app.toggle_floating_terminal_for(Some(a));
        assert_eq!(
            app.floating_terminal_shown(),
            Some(a_tab),
            "back to a's own"
        );
        assert!(
            app.open_tabs.terminal(&b_tab).is_some(),
            "b's still running"
        );
    }

    #[test]
    fn test_the_header_names_the_project_and_an_agent_s_worktree_too() {
        let base = std::env::temp_dir().join(format!("winter-floating-{}", std::process::id()));
        let main = base.join("shop");
        let worktree = base.join("shop.worktrees").join("agent-1");
        std::fs::create_dir_all(main.join(".git").join("worktrees").join("agent-1")).unwrap();
        std::fs::create_dir_all(&worktree).unwrap();
        let gitdir = main.join(".git/worktrees/agent-1");
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", gitdir.display()),
        )
        .unwrap();

        assert_eq!(name_of(&Some(main)), "shop");
        assert_eq!(name_of(&Some(worktree)), "shop (agent-1)");
        assert_eq!(name_of(&None), WINDOW_LABEL);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_its_shell_exiting_ends_it_and_the_next_toggle_starts_afresh() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_for(None, idle_terminal());
        let tab = app.floating_terminal_shown().expect("shown");
        insert_dead_pane(&mut app, tab);
        app.reap_dead_panes();
        assert!(app.parts.floating.is_empty(), "ended with its shell");
        assert!(app.open_tabs.terminal(&tab).is_none());
        assert!(app.stale_tab_ids().is_empty(), "nothing left behind");
    }

    #[test]
    fn test_the_header_s_close_button_lights_under_the_pointer_and_puts_it_away() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_for(None, idle_terminal());
        let frame = app.floating_terminal_frame();
        let close = Rect::new(frame.x + frame.width - 30.0, frame.y + 4.0, 20.0, 20.0);
        app.shown_floating_mut().expect("shown").close = Some(close);
        let lit = |app: &App| {
            app.shown_floating()
                .is_some_and(|floating| floating.close_hovered)
        };

        let over = Point::new(close.x + 10.0, close.y + 10.0);
        assert!(offer(&mut app, &Input::PointerMoved(over)));
        assert!(lit(&app), "lit under the pointer");
        let away = Point::new(frame.x + 10.0, frame.y + frame.height / 2.0);
        offer(&mut app, &Input::PointerMoved(away));
        assert!(!lit(&app), "dark again off it");

        let press = Input::PointerButton(ButtonInput {
            button: PointerButton::Left,
            mods: Mods::NONE,
            position: over,
            pressed: true,
        });
        assert!(offer(&mut app, &press));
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
        assert!(text.width < frame.width && text.height < frame.height);
    }
}
