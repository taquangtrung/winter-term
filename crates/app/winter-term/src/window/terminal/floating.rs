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
    FrameHeader, PopupFrame, TabId as MistyTab, TabStrip, TabStripHit, TabStripResponse,
    draw_frame_header, frame_header_height,
};
use misty::{
    CellMetrics, EventCx, Frame, Input, MeasureCx, Paragraph, Point, PointerButton, Rect, Widget,
};

use winter_model::input::Action;
use winter_model::layout::TabId;
use winter_model::paint::IconKind;
use winter_terminal::session::Terminal;

use crate::render::PanePaint;
use crate::window::App;
use crate::window::strip::view::tab_strip;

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

/// The symbols a project's tab in the header wears: a terminal for one
/// whose Floating Terminal runs, a plus for one not started yet, which a
/// click starts; and what each means, for its tooltip.
const RUNNING_ICON: &str = "terminal";
const IDLE_ICON: &str = "add";
const RUNNING_NOTE: &str = "Running";
const IDLE_NOTE: &str = "Not started yet: choosing it starts one";

/// What the header calls the window's own Floating Terminal, for tabs in
/// no project.
const WINDOW_LABEL: &str = "Window";

// ========================================================================
// Data Structures
// ========================================================================

/// One of the window's Floating Terminals, once it has been opened.
pub(in crate::window) struct FloatingTerminal {
    /// Where its header's close button was drawn last, once it was.
    pub(in crate::window) close: Option<Rect>,
    /// Whether the pointer is over the close button.
    pub(in crate::window) close_hovered: bool,
    /// The root of the project it belongs to, `None` for the window's own.
    pub(in crate::window) project: Option<PathBuf>,
    /// Whether it is over the window now.
    pub(in crate::window) shown: bool,
    /// Its terminal among the open tabs, in no pane.
    pub(in crate::window) tab: TabId,
    /// While it shows, the projects its header lists to switch between, in
    /// order, as worked out when it was shown.
    pub(in crate::window) switcher: Vec<Option<PathBuf>>,
    /// Those projects as tabs, drawn as every strip of tabs is.
    pub(in crate::window) strip: TabStrip,
    /// The strip's tab for each of those projects, in the same order.
    pub(in crate::window) strip_tabs: Vec<MistyTab>,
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
            project,
            strip: tab_strip(false),
            strip_tabs: Vec::new(),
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

    /// Show `project`'s Floating Terminal in place of the one shown,
    /// starting it when it has none.
    fn switch_floating_terminal(&mut self, project: Option<PathBuf>) {
        if self
            .shown_floating()
            .is_some_and(|floating| floating.project == project)
        {
            return;
        }
        self.hide_floating_terminal();
        self.toggle_floating_terminal_for(project);
    }

    /// Note on the shown Floating Terminal the projects its header lists:
    /// those of the window's tabs, pane by pane, then of each workspace put
    /// aside's by name, then any other with a Floating Terminal running,
    /// each once. Worked out on showing, not each frame, as finding a
    /// folder's project reads the disk.
    fn list_floating_projects(&mut self) {
        let mut tabs = self.layout().members();
        let mut parked: Vec<_> = self.workspace.parked.iter().collect();
        parked.sort_by(|a, b| a.0.cmp(b.0));
        tabs.extend(parked.into_iter().flat_map(|(_, layout)| layout.members()));
        let mut projects: Vec<Option<PathBuf>> = Vec::new();
        let running = self
            .parts
            .floating
            .iter()
            .map(|floating| floating.project.clone());
        let found: Vec<Option<PathBuf>> = tabs
            .into_iter()
            .filter_map(|tab| self.tab_project(tab))
            .collect();
        for project in found.into_iter().chain(running) {
            if !projects.contains(&project) {
                projects.push(project);
            }
        }
        let icons: Vec<String> = [RUNNING_ICON, IDLE_ICON]
            .into_iter()
            .filter_map(|name| crate::icons::name_for(&IconKind::Symbol { name }))
            .collect();
        if let Some(floating) = self.shown_floating_mut() {
            let mut strip = tab_strip(false);
            crate::icons::add_to(strip.icons_mut(), &icons);
            let tabs: Vec<MistyTab> = projects
                .iter()
                .map(|project| strip.push(name_of(project)))
                .collect();
            let shown = projects
                .iter()
                .position(|project| *project == floating.project);
            if let Some(&tab) = shown.and_then(|at| tabs.get(at)) {
                strip.activate(tab);
            }
            floating.strip = strip;
            floating.strip_tabs = tabs;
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
        for floating in &mut self.parts.floating {
            floating.shown = false;
        }
        self.parts.drawn_floating = None;
        self.dirty = true;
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

    /// Hand `input` to a shown Floating Terminal: its header's tabs switch
    /// projects as a strip's tabs do, a press outside it puts it away, and
    /// the pointer goes no further while it shows; whether it took `input`.
    pub(in crate::window) fn offer_to_floating_terminal(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        if self.floating_terminal_shown().is_none() {
            return false;
        }
        let close = self.shown_floating().and_then(|floating| floating.close);
        let on_close = |at: Point| close.is_some_and(|close| close.contains(at));
        let frame = self.floating_terminal_frame();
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
        let outside = matches!(input, Input::PointerButton(press)
            if press.pressed && !frame.contains(press.position));
        if !pressed_close && !outside {
            let response = match self.shown_floating_mut() {
                Some(floating) => floating.strip.handle(input, cx),
                None => TabStripResponse::Ignored,
            };
            match response {
                TabStripResponse::Activated(tab) => {
                    let project = self.shown_floating().and_then(|floating| {
                        let at = floating.strip_tabs.iter().position(|id| *id == tab)?;
                        floating.switcher.get(at).cloned()
                    });
                    if let Some(project) = project {
                        self.switch_floating_terminal(project);
                    }
                    self.dirty = true;
                    return true;
                }
                TabStripResponse::Ignored => {}
                _ => {
                    self.dirty = true;
                    return true;
                }
            }
        }
        match input {
            Input::PointerButton(press) if press.pressed && press.button == PointerButton::Left => {
                if pressed_close || outside {
                    self.hide_floating_terminal();
                }
                true
            }
            Input::PointerMoved(_) | Input::PointerButton(_) | Input::Wheel(_) => true,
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
        self.dirty = true;
        true
    }

    /// Draw the shown Floating Terminal the last frame resolved over `frame`:
    /// a floating box in the terminal's background, headed by its title and
    /// close button, its cells inside.
    pub(in crate::window) fn draw_floating_terminal(&mut self, frame: &mut Frame) {
        let header_height = self.floating_header_height();
        let hovered = self
            .shown_floating()
            .is_some_and(|floating| floating.close_hovered);
        self.mark_floating_tabs();
        let (Some(floating), Some(renderer)) = (&self.parts.drawn_floating, &self.renderer) else {
            return;
        };
        let theme = renderer.misty_theme();
        let background = renderer.theme().background;
        let style = theme.shape.floating_box(
            misty::Rgb::new(background.r, background.g, background.b),
            theme.border,
            renderer.scale_factor(),
        );
        frame.draw_box(floating.frame, &style);
        let paint = &floating.paint;
        let origin = Point::new(paint.origin.0, paint.origin.1);
        frame.clipped(floating.frame, |frame| {
            frame.draw_cells_in(paint, origin, &renderer.grid_font(), theme);
            for fill in &paint.fills {
                frame.fill_rect(fill.rect, fill.color);
            }
        });
        let scale_factor = renderer.scale_factor();
        // Every popup's header (its fill, line, and close button); the
        // projects' names, its switcher, go where its title would.
        let parts =
            PopupFrame::default().parts(floating.frame, &theme.shape, scale_factor, header_height);
        let strip = parts.strip;
        let line = (HEADER_LINE * scale_factor as f32).round().max(1.0);
        let untitled = Paragraph::new();
        let mut header = FrameHeader::new(frame, theme, &untitled);
        header.close_lit = hovered;
        frame.overlay(|frame| draw_frame_header(frame, theme, &parts, &header));
        let close = parts.close.unwrap_or_default();
        // The projects as tabs, as every strip of tabs is drawn, across the
        // header above its line, short of the close button.
        let room = Rect::new(
            strip.x,
            strip.y,
            (close.x - strip.x).max(0.0),
            (strip.height - line).max(0.0),
        );
        let ratio = room.height / frame.cell_metrics().height.max(1.0);
        let theme = theme.clone();
        if let Some(floating) = self.shown_floating_mut() {
            floating.close = Some(close);
            floating.strip.set_height_ratio(Some(ratio));
            frame.overlay(|frame| {
                floating.strip.draw(frame, room, &theme);
            });
        }
    }

    /// Put on each project's tab in the shown Floating Terminal's header the
    /// symbol of whether its Floating Terminal runs, as it is now.
    fn mark_floating_tabs(&mut self) {
        let Some(shown) = self.shown_floating() else {
            return;
        };
        let icons: Vec<Option<String>> = shown
            .switcher
            .iter()
            .map(|project| {
                let name = self.floating_mark(project).0;
                crate::icons::name_for(&IconKind::Symbol { name })
            })
            .collect();
        if let Some(floating) = self.shown_floating_mut() {
            for (tab, icon) in floating.strip_tabs.clone().into_iter().zip(icons) {
                floating.strip.set_icon(tab, icon);
            }
        }
    }

    /// The symbol of `project`'s tab in the header and what it means:
    /// running, or not started yet.
    fn floating_mark(&self, project: &Option<PathBuf>) -> (&'static str, &'static str) {
        let running = self.parts.floating.iter().any(|floating| {
            floating.project == *project && self.open_tabs.terminal(&floating.tab).is_some()
        });
        match running {
            true => (RUNNING_ICON, RUNNING_NOTE),
            false => (IDLE_ICON, IDLE_NOTE),
        }
    }

    /// What the pointer over a project's tab in the shown Floating
    /// Terminal's header says, and where that tab was drawn: the project,
    /// and whether its Floating Terminal runs.
    pub(in crate::window) fn floating_name_tooltip(&self) -> Option<(String, Rect)> {
        let shown = self.shown_floating()?;
        let (x, y) = self.input.pointer.cursor_pos;
        let Some(TabStripHit::Tab(tab)) = shown.strip.hit_test(Point::new(x, y)) else {
            return None;
        };
        let at = shown.strip_tabs.iter().position(|id| *id == tab)?;
        let project = shown.switcher.get(at)?;
        let rect = shown.strip.tab_rect(tab)?;
        let note = self.floating_mark(project).1;
        Some((format!("{}: {note}", name_of(project)), rect))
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
    fn test_its_header_lists_each_project_once_and_marks_the_running_ones() {
        let (mut app, _) = app_pane_and_id();
        let (a, b) = (PathBuf::from("/projects/a"), PathBuf::from("/projects/b"));
        app.show_floating_for(Some(a.clone()), idle_terminal());
        app.show_floating_for(Some(b.clone()), idle_terminal());
        let switcher = &app.shown_floating().expect("shown").switcher;
        for project in [Some(a.clone()), Some(b.clone())] {
            let times = switcher.iter().filter(|listed| **listed == project).count();
            assert_eq!(times, 1, "{project:?} in {switcher:?}");
        }
        assert_eq!(app.floating_mark(&Some(a)).1, RUNNING_NOTE);
        let other = Some(PathBuf::from("/projects/c"));
        assert_eq!(app.floating_mark(&other).1, IDLE_NOTE);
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
        // The header's tabs are those projects, the shown one's active.
        let shown = app.shown_floating().expect("shown");
        assert_eq!(shown.strip_tabs.len(), listed.len());
        assert_eq!(shown.strip.active(), shown.strip_tabs.last().copied());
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

        app.route_key(true, key(KeyCode::Char(';'), true));
        assert_eq!(app.floating_terminal_shown(), None, "C-; puts it away");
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
    fn test_a_press_outside_puts_it_away_and_the_pointer_stops_at_it() {
        let (mut app, _) = app_pane_and_id();
        assert!(!offer(&mut app, &Input::PointerMoved(Point::new(1.0, 1.0))));
        app.show_floating_for(None, idle_terminal());
        let frame = app.floating_terminal_frame();
        let inside = Point::new(frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
        let press = |position| {
            Input::PointerButton(ButtonInput {
                button: PointerButton::Left,
                mods: Mods::NONE,
                position,
                pressed: true,
            })
        };
        assert!(offer(&mut app, &press(inside)));
        assert!(
            app.floating_terminal_shown().is_some(),
            "a press inside keeps it"
        );
        assert!(offer(&mut app, &press(Point::new(0.0, 0.0))));
        assert_eq!(
            app.floating_terminal_shown(),
            None,
            "a press outside hides it"
        );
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
