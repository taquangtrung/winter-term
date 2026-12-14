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

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Instant;

use misty::view::{Overlay as Layer, canvas, overlay};
use misty::widgets::{
    FrameHeader, PopupFrame, TabClose, TabId as MistyTab, TabStrip, TabStripHit, TabStripResponse,
    TabStyle, TabWidth, draw_frame_header, frame_header_height,
};
use misty::{
    CellMetrics, Element, EventCx, FocusId, Frame, Input, MeasureCx, Paragraph, Point,
    PointerButton, Rect, Widget,
};

use winter_model::input::Action;
use winter_model::layout::TabId;
use winter_terminal::session::Terminal;

use crate::icons;
use crate::render::PanePaint;
use crate::window::App;
use crate::window::frame::view_tree::WindowPart;
use crate::window::strip::view::TabMarks;
use crate::window::tabbar::with_keys;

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

/// What the header calls the window's own Floating Terminal, for tabs in
/// no project, and what its tooltip says of it.
const WINDOW_LABEL: &str = "Window";
const WINDOW_NOTE: &str = "for tabs in no project";

/// Tooltip title for the header's close button, paired with the toggle key.
const HIDE_LABEL: &str = "Hide Floating Terminal";
const TOGGLE_COMMAND: &str = "toggle_floating_terminal";

/// What screen readers know the header's strip of projects by.
const STRIP_ACCESS_ID: &str = "winter.floating.strip";

/// What screen readers call the Floating Terminal's box.
const FLOATING_NAME: &str = "Floating Terminal";

// ========================================================================
// Data Structures
// ========================================================================

/// One of the window's Floating Terminals, once it has been opened.
pub(in crate::window) struct FloatingTerminal {
    /// Where its header's close button was drawn last, once it was.
    pub(in crate::window) close: Cell<Option<Rect>>,
    /// Whether the pointer is over the close button.
    pub(in crate::window) close_hovered: bool,
    /// The root of the project it belongs to, `None` for the window's own.
    pub(in crate::window) project: Option<PathBuf>,
    /// Whether it is over the window now.
    pub(in crate::window) shown: bool,
    /// Those projects as underlined tabs, the shown one marked.
    strip: RefCell<TabStrip>,
    /// The strip's tab of each project in `switcher`, in the same order.
    strip_ids: Vec<MistyTab>,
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
            close: Cell::new(None),
            close_hovered: false,
            project,
            shown,
            strip: RefCell::new(project_strip()),
            strip_ids: Vec::new(),
            switcher: Vec::new(),
            tab,
        }
    }

    /// The project whose tab on the header's strip is `id`.
    fn project_of(&self, id: MistyTab) -> Option<&Option<PathBuf>> {
        let at = self.strip_ids.iter().position(|&listed| listed == id)?;
        self.switcher.get(at)
    }

    /// Put the projects in the order a drag left their tabs in, so the keys
    /// that step through them step as the strip shows.
    fn follow_strip_order(&mut self) {
        let order: Vec<MistyTab> = self.strip.get_mut().ids().collect();
        let mut projects = Vec::with_capacity(order.len());
        for id in &order {
            if let Some(project) = self.project_of(*id) {
                projects.push(project.clone());
            }
        }
        if projects.len() == order.len() {
            self.switcher = projects;
            self.strip_ids = order;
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

    /// Show the Floating Terminal on `tab` in place of any shown, as a
    /// click on its header's tab does; false when `tab` is no Floating
    /// Terminal's.
    pub(in crate::window) fn show_floating_terminal_of(&mut self, tab: TabId) -> bool {
        let Some(floating) = self.parts.floating.iter().find(|f| f.tab == tab) else {
            return false;
        };
        let project = floating.project.clone();
        self.switch_floating_terminal(project);
        true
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
            let mut strip = project_strip();
            icons::add_to(strip.icons_mut(), &[TERMINAL_SYMBOL.to_string()]);
            let ids: Vec<MistyTab> = projects
                .iter()
                .map(|project| {
                    let id = strip.push(name_of(project));
                    strip.set_icon(id, Some(TERMINAL_SYMBOL.to_string()));
                    id
                })
                .collect();
            let shown = projects
                .iter()
                .position(|project| *project == floating.project);
            if let Some(&id) = shown.and_then(|at| ids.get(at)) {
                strip.activate(id);
            }
            *floating.strip.get_mut() = strip;
            floating.strip_ids = ids;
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
    /// any version control tool, or `None` in no project. The main area's
    /// tab, never the Floating Terminal's own folder, which would choose
    /// the one it already is.
    fn focused_project(&self) -> Option<PathBuf> {
        winter_base::project::repository_root(&self.main_start_dir())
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
            .or_else(|| self.main_start_dir().to_str().map(str::to_string));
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
            // Its bar lets go of the pointer, held or over it.
            if let Some(bar) = self.parts.scrollbars.get_mut(&tab) {
                bar.clear();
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
    /// less the inset above and below.
    pub(in crate::window) fn floating_terminal_text(&self) -> Rect {
        let frame = self.floating_terminal_frame();
        let inset = self
            .renderer
            .as_ref()
            .map_or(INSET, |renderer| INSET * renderer.scale_factor() as f32)
            .round();
        let top = self.floating_header_height() + inset;
        Rect::new(
            frame.x,
            frame.y + top,
            frame.width.max(1.0),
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
                self.parts.floating_made_way = Some(focused);
                Some(self.layout().focused())
            }
            _ => Some(focused),
        }
    }

    /// Hand `input` to a shown Floating Terminal as a stacking window: its
    /// header's project tabs and close button take chrome events, pointer
    /// events over its text area pass through to the terminal mouse handler,
    /// and moves and wheel turns over the header or outside are absorbed so
    /// nothing reaches the tiled panes underneath. A press outside never
    /// gets here: [`App::offer_to_layers`] put it away first.
    pub(in crate::window) fn offer_to_floating_terminal(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        if self.floating_terminal_shown().is_none() {
            return false;
        }
        let close = self
            .shown_floating()
            .and_then(|floating| floating.close.get());
        let on_close = |at: Point| close.is_some_and(|close| close.contains(at));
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
        let pressed_close = matches!(input, Input::PointerButton(press)
            if press.pressed && press.button == PointerButton::Left && on_close(press.position));
        let continuing_gesture =
            self.input.pointer.mouse_down || self.input.pointer.forwarded_button.is_some();
        if !pressed_close && !continuing_gesture {
            let response = match self.shown_floating_mut() {
                Some(floating) => floating.strip.get_mut().handle(input, cx),
                None => TabStripResponse::Ignored,
            };
            match response {
                TabStripResponse::Ignored => {}
                TabStripResponse::Activated(id) => {
                    let project = self
                        .shown_floating()
                        .and_then(|floating| floating.project_of(id).cloned());
                    if let Some(project) = project {
                        self.switch_floating_terminal(project);
                    }
                    self.dirty = true;
                    return true;
                }
                TabStripResponse::Moved(_) => {
                    if let Some(floating) = self.shown_floating_mut() {
                        floating.follow_strip_order();
                    }
                    self.dirty = true;
                    return true;
                }
                // Whatever else the strip did with the input, it took it.
                _ => {
                    self.dirty = true;
                    return true;
                }
            }
        }
        match input {
            Input::PointerButton(press) if press.pressed && press.button == PointerButton::Left => {
                if pressed_close {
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
                if self.input.pointer.hovered_url.take().is_some() {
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

    /// Show on the shown Floating Terminal's project tabs what every strip
    /// shows of a tab's standing ([`App::tab_marks`]), and dim its accent
    /// while the window has lost the focus.
    pub(in crate::window) fn sync_floating_strip(&mut self) {
        let Some(shown) = self.shown_floating() else {
            return;
        };
        let marks: Vec<TabMarks> = shown
            .switcher
            .iter()
            .map(|project| {
                self.parts
                    .floating
                    .iter()
                    .find(|floating| floating.project == *project)
                    .map(|floating| self.tab_marks(floating.tab))
                    .unwrap_or_default()
            })
            .collect();
        let window_focused = self.input.focus.window;
        if let Some(floating) = self.shown_floating_mut() {
            let strip = floating.strip.get_mut();
            for (&id, marks) in floating.strip_ids.iter().zip(marks) {
                strip.set_attention(id, marks.attention);
                strip.set_badge(id, marks.badge);
                strip.set_busy(id, marks.busy);
            }
            strip.set_window_active(window_focused);
        }
    }

    /// When the shown Floating Terminal's project tabs next need drawing
    /// for a spinner's turn.
    pub(in crate::window) fn floating_strip_deadline(
        &mut self,
        cx: &mut EventCx<'_>,
    ) -> Option<Instant> {
        self.shown_floating_mut()?.strip.get_mut().about_to_wait(cx)
    }

    /// The shown Floating Terminal the last frame resolved, as a layer of the
    /// window's tree: a floating box in the terminal's background, headed by
    /// its project tab strip (each with the terminal symbol, no `+` button)
    /// and close button. It only paints; the window hands it the pointer.
    pub(in crate::window) fn floating_terminal_layer(&self) -> Option<Layer<'_, App>> {
        self.parts.drawn_floating.as_ref()?;
        let header_height = self.floating_header_height();
        let shown = self.shown_floating();
        let close_lit = shown.is_some_and(|shown| shown.close_hovered);
        let box_ = canvas(move |frame, _, _| {
            let mut strip = shown.map(|shown| shown.strip.borrow_mut());
            let close =
                self.draw_floating_box(frame, header_height, close_lit, strip.as_deref_mut());
            if let (Some(shown), Some(close)) = (shown, close) {
                shown.close.set(Some(close));
            }
        })
        .name(FLOATING_NAME);
        let part = WindowPart::FloatingTerminal.key();
        Some(overlay(Element::from(box_).app_region(part)))
    }

    /// Draw the Floating Terminal the last frame resolved, its cells and its
    /// header with `strip`'s tabs inside one box, so nothing inside covers
    /// the box's border or shows past its rounded corners; returns where the
    /// close button went, or `None` when nothing was drawn.
    fn draw_floating_box(
        &self,
        frame: &mut Frame,
        header_height: f32,
        close_lit: bool,
        strip: Option<&mut TabStrip>,
    ) -> Option<Rect> {
        let (Some(floating), Some(renderer)) = (&self.parts.drawn_floating, &self.renderer) else {
            return None;
        };
        let theme = renderer.misty_theme();
        let background = renderer.theme().background;
        let scale_factor = renderer.scale_factor();
        let style = theme.shape.floating_box(
            misty::Rgb::new(background.r, background.g, background.b),
            theme.border,
            scale_factor,
        );
        let parts =
            PopupFrame::default().parts(floating.frame, &theme.shape, scale_factor, header_height);
        let bar = parts.strip;
        let close = parts.close.unwrap_or_default();
        let room = Rect::new(bar.x, bar.y, (close.x - bar.x).max(0.0), bar.height);
        let paint = &floating.paint;
        let origin = Point::new(paint.origin.0, paint.origin.1);
        frame.overlay(|frame| {
            frame.boxed(floating.frame, &style, |frame| {
                frame.draw_cells_in(paint, origin, &renderer.grid_font(), theme);
                for fill in &paint.fills {
                    frame.fill_rect(fill.rect, fill.color);
                }
                if let Some(scrollbar) = paint.scrollbar {
                    scrollbar.draw(frame, theme, std::time::Instant::now());
                }
                let untitled = Paragraph::new();
                let mut header = FrameHeader::new(frame, theme, &untitled);
                header.close_lit = close_lit;
                header.fill = Some(theme.surface);
                // The strip and the stretch under the close button draw the
                // header's bottom line, the active tab's underline over it.
                header.line = false;
                draw_frame_header(frame, theme, &parts, &header);
                if let Some(strip) = strip {
                    // The tabs as tall as the header, their line its own.
                    let cell = frame.cell_metrics().height;
                    strip.set_height_ratio((cell > 0.0).then(|| room.height / cell));
                    strip.draw(frame, room, theme);
                    strip.access(frame, FocusId::new(STRIP_ACCESS_ID));
                }
                let stroke = scale_factor.round().max(1.0) as f32;
                let after_x = room.x + room.width;
                let after = Rect::new(
                    after_x,
                    bar.y + bar.height - stroke,
                    (bar.x + bar.width - after_x).max(0.0),
                    stroke,
                );
                frame.fill_rect_over_text(after, theme.border);
            });
        });
        Some(close)
    }

    /// What the pointer over the shown Floating Terminal's header says, and
    /// where that part was drawn: the close button's command and key, or a
    /// project tab's name, root, and current subfolder.
    pub(in crate::window) fn floating_name_tooltip(&self) -> Option<(String, Rect)> {
        let shown = self.shown_floating()?;
        let (x, y) = self.input.pointer.cursor_pos;
        let point = Point::new(x, y);
        if let Some(close) = shown.close.get()
            && close.contains(point)
        {
            let tip = with_keys(HIDE_LABEL, &self.keymap.chord_hint(TOGGLE_COMMAND));
            return Some((tip, close));
        }
        let strip = shown.strip.borrow();
        let Some(TabStripHit::Tab(id)) = strip.hit_test(point) else {
            return None;
        };
        let project = shown.project_of(id)?;
        let rect = strip.tab_rect(id)?;
        drop(strip);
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

/// The Floating Terminal header's strip of projects: underlined tabs of one
/// width, the widest name's, as a pane's are, so none stands out, with no
/// close or new-tab button, as a switcher over the terminal rather than
/// joined to it.
fn project_strip() -> TabStrip {
    TabStrip::new()
        .with_tab_style(TabStyle::Underlined)
        .with_tab_width(TabWidth::Equal)
        .with_close_buttons(TabClose::Never)
        .with_new_tab_button(false)
}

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

/// Whether `action` arranges the panes or the tabs in them, which the
/// Floating Terminal, in no pane, makes way for.
/// Whether `action` shows or puts away the Floating Terminal.
pub(in crate::window) fn is_toggle(action: &Action) -> bool {
    matches!(action, Action::RunCommand(id) if id == TOGGLE_COMMAND)
}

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
    use crate::window::input::overlay::Owner;

    use misty::{ButtonInput, Mods};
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
        app.show_floating_for(None, idle_terminal());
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
        app.show_floating_for(None, idle_terminal());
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
        app.show_floating_for(None, idle_terminal());
        pane_picker(&mut app, "test_panes");
        assert_eq!(app.parts.picker_owner(), Some(Owner::Window));
    }

    #[test]
    fn test_a_picker_about_the_terminal_in_front_opens_over_the_floating_terminal() {
        let mut app = App::new();
        app.show_floating_for(None, idle_terminal());
        let floating = app.floating_terminal_shown().expect("shown");
        pane_picker(&mut app, crate::window::picker::sources::CLIP_RING);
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
        app.show_floating_for(None, idle_terminal());
        let tab = app.floating_terminal_shown().expect("shown");
        assert!(!app.layout().contains(tab), "in no pane");
        assert_eq!(app.input_tab(), tab, "it has the keyboard");

        app.toggle_floating_terminal_for(None);
        assert_eq!(app.floating_terminal_shown(), None, "put away");
        assert!(app.open_tabs.terminal(&tab).is_some(), "still running");
        assert_eq!(app.input_tab(), pane, "keys go back to the pane");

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
        let shown = app.shown_floating_mut().expect("shown");
        assert_eq!(shown.strip.borrow().ids().count(), listed.len());
        assert_eq!(
            shown.strip.borrow().active(),
            shown.strip_ids.last().copied()
        );
        assert!(
            shown
                .strip
                .borrow_mut()
                .icons_mut()
                .get(TERMINAL_SYMBOL)
                .is_some(),
            "dedicated terminal symbol is loaded on the strip"
        );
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
        let (mut app, pane) = app_pane_and_id();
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
        assert!(
            app.layout().contains(docked),
            "docked into the focused pane"
        );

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
        app.shown_floating_mut()
            .expect("shown")
            .close
            .set(Some(close));
        app.input.pointer.cursor_pos = (close.x + 10.0, close.y + 10.0);
        let (tip, rect) = app.floating_name_tooltip().expect("close tooltip");
        assert_eq!(rect, close);
        assert!(tip.starts_with(HIDE_LABEL), "unexpected tooltip: {tip}");
        assert!(tip.contains("C-j"), "tooltip should name toggle key: {tip}");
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
        assert!(app.stale_records().is_empty(), "nothing left behind");
    }

    #[test]
    fn test_the_header_s_close_button_lights_under_the_pointer_and_puts_it_away() {
        let (mut app, _) = app_pane_and_id();
        app.show_floating_for(None, idle_terminal());
        let frame = app.floating_terminal_frame();
        let close = Rect::new(frame.x + frame.width - 30.0, frame.y + 4.0, 20.0, 20.0);
        app.shown_floating_mut()
            .expect("shown")
            .close
            .set(Some(close));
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
        app.show_floating_for(None, floating);

        let floating = PathBuf::from("/work/floating");
        assert_eq!(app.focused_start_dir(), floating, "where it is worked in");
        assert_eq!(
            app.main_start_dir(),
            PathBuf::from("/work/main"),
            "the tab under it, which chooses the project's Floating Terminal"
        );
        // The palette puts it away while it is open; the command chosen in
        // it still starts where the terminal was working.
        let shown = app.floating_terminal_shown();
        pane_picker(&mut app, "test_panes");
        assert_eq!(app.floating_terminal_shown(), None, "away while picking");
        app.parts.floating_made_way = shown;
        assert_eq!(
            app.focused_start_dir(),
            floating,
            "the row chosen starts there"
        );
        app.parts.floating_made_way = None;
        assert_eq!(
            app.focused_start_dir(),
            PathBuf::from("/work/main"),
            "put away"
        );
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
        app.show_floating_for(None, floating);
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
