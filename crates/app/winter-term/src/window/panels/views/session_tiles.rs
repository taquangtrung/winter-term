//! The bottom panel's Sessions view: the agents and the terminals as tiles,
//! to watch them work. One grid across the panel, the agents under their
//! label first, then the terminals under theirs on a fresh row, each in pane
//! and tab order, a tile in no pane after the rest, and the Floating
//! Terminal's going on in the same row under a label of their own, and the
//! tmux sessions no tab shows on a row of theirs last. A tile is a gallery card:
//! its name, its `pane:tab`, how it stands in one cell, and what it is doing.
//! `Enter` or a click shows it.
//!
//! The grid takes the keys itself: `h`, `j`, `k`, `l`, the arrows, and
//! `g g` and `G`. The window fills the view from the same look the Sessions
//! sidebar takes, and only while it is shown.

use std::ops::Range;
use std::time::Instant;

use misty::view::{text, tile_grid};
use misty::widgets::{Tile, TileSource};
use misty::{AccessAction, Element, EventCx, Frame as MistyFrame, HostedView, Input, Rect, Theme};

use winter_model::editor::{EditorOutcome, EditorStatus, Nav, Page, PageView};
use winter_model::input::Key;
use winter_model::layout::BottomPanelKind;
use winter_model::paint::{Frame, Row};

use crate::window::App;
use crate::window::agents::Agent;
use crate::window::agents::overview::{OpenTile, SessionTiles};
use crate::window::agents::tmux::Hosts;
use crate::window::editor::buffers::BufferId;
use crate::window::picker::{AgentRequest, WindowOutcome};

// ========================================================================
// Constants
// ========================================================================

/// What the panel's switcher calls the view.
const TITLE: &str = "Sessions";

/// The labels over the sections.
const AGENTS: &str = "Agents";
const TERMINALS: &str = "Terminals";
const FLOATING: &str = "Floating";
const TMUX: &str = "tmux";

/// The id the grid is known by, for the keyboard.
const GRID_ID: &str = "sessions";

/// What the view says with nothing to show.
const NOTHING: &str = "No agents or terminals";

/// The lines under each tile's title: what it is doing.
const TILE_LINES: usize = 1;

/// The narrowest a tile is, in logical pixels: room for a name, its
/// `pane:tab`, and its state on one line.
const MIN_TILE_WIDTH: f32 = 220.0;

// ========================================================================
// Data Structures
// ========================================================================

/// The tiles, agents first, the cursor, and the tiles that showed last.
#[derive(Default)]
struct Tiles {
    /// How many of `tiles`, from the first, are agents'.
    agents: usize,
    cursor: usize,
    /// Where in `tiles` the Floating Terminal's start: the tmux sessions'
    /// place with none.
    floating: usize,
    /// The tiles on screen as last drawn: a page of the navigation keys.
    shown: Range<usize>,
    /// Each tile, with what opening it does.
    tiles: Vec<OpenTile>,
    /// Where in `tiles` the tmux sessions start: the end with none.
    tmux: usize,
}

/// What the view shows: the state its grid is built from.
#[derive(Default)]
struct Sessions {
    /// The managed agents, as the last look found them; `None` before it.
    agents: Option<Vec<Agent>>,
    /// What opening a tile asked, until the window takes it.
    asked: Option<WindowOutcome>,
    /// The hosts to ask for their tmux sessions, until the window does.
    hosts: Option<Hosts>,
    shown: bool,
    /// Whether the window is to look for the agents again.
    stale: bool,
    tiles: Tiles,
}

/// The Sessions view as a page the bottom panel holds.
pub(in crate::window) struct SessionTilesPage {
    view: PageView<Sessions>,
}

// ========================================================================
// Tiles Implementations
// ========================================================================

impl Tiles {
    /// Show `tiles` instead, the agents then the terminals then the
    /// floating ones, then tmux's, the cursor held to them.
    fn set(&mut self, tiles: SessionTiles) {
        self.agents = tiles.agents.len();
        self.floating = self.agents + tiles.terminals.len();
        self.tmux = self.floating + tiles.floating.len();
        self.tiles = tiles.agents;
        self.tiles.extend(tiles.terminals);
        self.tiles.extend(tiles.floating);
        self.tiles.extend(tiles.tmux);
        self.cursor = self.cursor.min(self.tiles.len().saturating_sub(1));
    }

    /// Put the cursor on the tile of `terminal`, attached to mux session
    /// `session`; where it is with no tile for it.
    fn follow(&mut self, terminal: BufferId, session: Option<&str>) {
        let opens = |(open, _): &OpenTile| match open {
            WindowOutcome::Agent(AgentRequest::Open(agent)) => {
                session == Some(agent.session().as_str())
            }
            WindowOutcome::Agent(AgentRequest::ShowTerminal(shown)) => *shown == terminal,
            _ => false,
        };
        if let Some(at) = self.tiles.iter().position(opens) {
            self.cursor = at;
        }
    }

    /// What opening tile `at` does.
    fn open(&self, at: usize) -> Option<WindowOutcome> {
        self.tiles.get(at).map(|(open, _)| open.clone())
    }
}

impl TileSource for Tiles {
    fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    fn tile(&self, index: usize) -> Tile {
        self.tiles
            .get(index)
            .map(|(_, tile)| tile.clone())
            .unwrap_or_else(|| Tile::new(""))
    }

    /// Each section's label over its first tile: the floating terminals'
    /// own when they are the only ones.
    fn section_before(&self, index: usize) -> Option<&str> {
        match index {
            0 if self.agents > 0 => Some(AGENTS),
            at if at == self.tmux => Some(TMUX),
            at if at == self.agents && at == self.floating => Some(FLOATING),
            at if at == self.agents => Some(TERMINALS),
            _ => None,
        }
    }

    /// The floating terminals' label over their first, going on in the
    /// docked terminals' row.
    fn group_before(&self, index: usize) -> Option<&str> {
        let goes_on = index == self.floating && index > self.agents;
        (goes_on && index < self.tmux).then_some(FLOATING)
    }
}

// ========================================================================
// Sessions Implementations
// ========================================================================

impl HostedView for Sessions {
    /// The tiles in one grid, or a note while there are none.
    fn view(&self) -> Element<'_, Self> {
        if self.tiles.tiles.is_empty() {
            return text(NOTHING).muted().into();
        }
        let grid = tile_grid(&self.tiles, self.tiles.cursor)
            .lines(TILE_LINES)
            .min_tile_width(MIN_TILE_WIDTH)
            .click_activates()
            .on_cursor_move(|state: &mut Self, at| state.tiles.cursor = at)
            .on_activate(|state: &mut Self, at| state.asked = state.tiles.open(at))
            .on_shown(|state: &mut Self, shown| state.tiles.shown = shown);
        Element::from(grid).id(GRID_ID).grow(1.0)
    }
}

// ========================================================================
// SessionTilesPage Implementations
// ========================================================================

impl SessionTilesPage {
    /// The view, which reads nothing until first shown.
    pub(in crate::window) fn new() -> Self {
        Self {
            view: PageView::with_keys(Sessions::default()),
        }
    }

    pub(in crate::window) fn is_shown(&self) -> bool {
        self.view.state().shown
    }

    /// Whether the window is to look for the agents now: taken once, and
    /// only while shown.
    pub(in crate::window) fn take_stale(&mut self) -> bool {
        let state = self.view.state_mut();
        std::mem::take(&mut state.stale) && state.shown
    }

    /// The hosts the window is to ask for their tmux sessions now: taken
    /// once, and only while shown.
    pub(in crate::window) fn take_hosts(&mut self) -> Option<Hosts> {
        let state = self.view.state_mut();
        state.hosts.take().filter(|_| state.shown)
    }

    /// Have the window look again once the view is shown: an agent started
    /// or ended.
    pub(in crate::window) fn mark_stale(&mut self) {
        self.view.state_mut().stale = true;
    }

    /// The managed agents held, to tile again as their tabs say now; `None`
    /// before the first look answered.
    pub(in crate::window) fn agents(&self) -> Option<Vec<Agent>> {
        self.view.state().agents.clone()
    }

    /// Keep `agents`, the managed agents a look found.
    pub(in crate::window) fn set_agents(&mut self, agents: Vec<Agent>) {
        self.view.state_mut().agents = Some(agents);
    }

    /// Show `tiles`.
    pub(in crate::window) fn set_tiles(&mut self, tiles: SessionTiles) {
        self.view.state_mut().tiles.set(tiles);
    }

    /// Put the cursor on the tile of `terminal`, attached to mux session
    /// `session`, if it has one.
    pub(in crate::window) fn follow_terminal(&mut self, terminal: BufferId, session: Option<&str>) {
        self.view.state_mut().tiles.follow(terminal, session);
    }

    /// What opening a tile asked, taken once.
    pub(in crate::window) fn take_request(&mut self) -> Option<WindowOutcome> {
        self.view.state_mut().asked.take()
    }

    /// The cursor, for a test.
    #[cfg(test)]
    fn cursor(&self) -> usize {
        self.view.state().tiles.cursor
    }
}

impl Page for SessionTilesPage {
    /// Looks at the sessions again, asking every host.
    fn read_again(&mut self) -> Option<EditorOutcome> {
        let state = self.view.state_mut();
        state.stale = true;
        state.hosts = Some(Hosts::All);
        Some(EditorOutcome::Consumed)
    }

    /// The ends and a screen of tiles.
    fn navigate(&mut self, nav: Nav) -> EditorOutcome {
        let tiles = &mut self.view.state_mut().tiles;
        tiles.cursor = nav.index(tiles.cursor, tiles.tiles.len(), tiles.shown.len());
        EditorOutcome::Consumed
    }

    fn title(&self) -> String {
        TITLE.to_string()
    }

    /// Misty draws the view; the grid under it is empty.
    fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
        Frame::new(vec![Row::new()])
    }

    fn is_view(&self) -> bool {
        true
    }

    fn draw_view(&mut self, frame: &mut MistyFrame, area: Rect, theme: &Theme) {
        self.view.draw_view(frame, area, &flat_tiles(theme));
    }

    fn cursor_at(&self, point: misty::Point) -> Option<misty::CursorIcon> {
        self.view.cursor_at(point)
    }

    fn view_input(&mut self, input: &Input, cx: &mut EventCx<'_>) -> Option<EditorOutcome> {
        self.view
            .view_input(input, cx)
            .then_some(EditorOutcome::Consumed)
    }

    fn view_access_action(&mut self, action: AccessAction) -> Option<EditorOutcome> {
        self.view
            .access_action(action)
            .then_some(EditorOutcome::Consumed)
    }

    fn view_about_to_wait(&mut self, cx: &mut EventCx<'_>) -> Option<Instant> {
        self.view.view_about_to_wait(cx)
    }

    /// The grid takes its keys before this hears them.
    fn on_key(&mut self, _key: &Key) -> EditorOutcome {
        EditorOutcome::Ignored
    }

    /// Shown, it catches up once and gives the grid the keyboard; out of
    /// sight it reads nothing.
    /// It watches nothing, so it looks at the sessions again on every show.
    fn on_shown(&mut self) -> EditorOutcome {
        let state = self.view.state_mut();
        state.shown = true;
        state.stale = true;
        state.hosts = Some(Hosts::Unanswered);
        self.view.focus(GRID_ID);
        EditorOutcome::Consumed
    }

    fn on_hidden(&mut self) {
        self.view.state_mut().shown = false;
    }

    fn status(&self) -> EditorStatus {
        EditorStatus {
            mode: None,
            segments: Vec::new(),
        }
    }
}

// ========================================================================
// App: the Sessions view
// ========================================================================

impl App {
    /// Carry out what the Sessions view asked, and look for its agents when
    /// it is to: once a frame.
    pub(in crate::window) fn take_session_tiles_requests(&mut self) {
        let Some((asked, look, hosts)) = self
            .with_session_tiles(|page| (page.take_request(), page.take_stale(), page.take_hosts()))
        else {
            return;
        };
        if let Some(outcome) = asked {
            let focused = self.layout().focused();
            self.focus_main_area();
            self.carry_out(outcome, focused);
        }
        if look {
            self.look_for_agents_view();
        }
        if let Some(hosts) = hosts {
            self.ask_hosts_for_tmux(hosts);
        }
    }

    /// Keep `agents`, a look's managed agents, in the Sessions view, and
    /// tile them.
    pub(in crate::window) fn fill_session_tiles(&mut self, agents: &[Agent]) {
        let kept = self.with_session_tiles(|page| page.set_agents(agents.to_vec()));
        if kept.is_some() {
            self.sync_session_tiles();
        }
    }

    /// Tile the agents and terminals again as they stand now, when the
    /// Sessions view is shown and a look has found the agents.
    pub(in crate::window) fn sync_session_tiles(&mut self) {
        let agents = self
            .with_session_tiles(|page| page.is_shown().then(|| page.agents()).flatten())
            .flatten();
        let Some(agents) = agents else {
            return;
        };
        let tiles = self.session_tiles(agents);
        self.with_session_tiles(|page| page.set_tiles(tiles));
        self.dirty = true;
    }

    /// The terminal the tile under the Sessions view's cursor shows, for a
    /// test.
    #[cfg(test)]
    pub(in crate::window) fn selected_session_tile(&mut self) -> Option<BufferId> {
        let open = self.with_session_tiles(|page| {
            let tiles = &page.view.state().tiles;
            tiles.open(tiles.cursor)
        });
        match open.flatten()? {
            WindowOutcome::Agent(AgentRequest::ShowTerminal(terminal)) => Some(terminal),
            _ => None,
        }
    }

    /// Whether the Sessions view is shown.
    pub(in crate::window) fn session_tiles_shown(&mut self) -> bool {
        self.with_session_tiles(|page| page.is_shown()) == Some(true)
    }

    /// Have the Sessions view look again once shown: an agent started or
    /// ended.
    pub(in crate::window) fn refresh_session_tiles(&mut self) {
        self.with_session_tiles(SessionTilesPage::mark_stale);
    }

    /// Run `run` on the Sessions view, while the bottom panel holds it.
    fn with_session_tiles<R>(&mut self, run: impl FnOnce(&mut SessionTilesPage) -> R) -> Option<R> {
        let tab = self
            .layout()
            .bottom_panel()
            .tab_of(BottomPanelKind::Sessions)?;
        self.open_tabs.page_mut(&tab)?.page.with_kind_mut(run)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// `theme` with the tiles flat on the panel, so the selected one's fill is
/// the only one, with the keyboard or without.
fn flat_tiles(theme: &Theme) -> Theme {
    Theme {
        control: theme.background,
        ..theme.clone()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::testing::TestWindow;

    use super::*;
    use winter_model::editor::test_support::{drawn, undimmed, unlit};

    /// A window of the bottom panel's shape, wide and short.
    const WINDOW_PX: (u32, u32) = (1200, 300);

    /// `count` tiles named by their number, each opening nothing.
    fn tiles(name: &str, count: usize) -> Vec<OpenTile> {
        (0..count)
            .map(|at| {
                let open = WindowOutcome::Agent(AgentRequest::AttachSession(format!("{at}")));
                (open, Tile::new(format!("{name} {at}")).with_line("idle"))
            })
            .collect()
    }

    /// The view shown, holding `agents` and `terminals` tiles.
    fn page_with(agents: usize, terminals: usize) -> SessionTilesPage {
        let mut page = SessionTilesPage::new();
        let _ = page.on_shown();
        page.set_tiles(SessionTiles {
            agents: tiles("agent", agents),
            terminals: tiles("terminal", terminals),
            ..SessionTiles::default()
        });
        page
    }

    #[test]
    fn test_out_of_sight_it_asks_for_no_look_and_shown_it_asks_once() {
        let mut page = SessionTilesPage::new();
        page.mark_stale();
        assert!(!page.take_stale(), "not shown");
        assert_eq!(page.next_tick(), None, "it never ticks");
        let _ = page.on_shown();
        assert!(page.take_stale(), "shown, it catches up");
        assert!(!page.take_stale(), "once");
    }

    #[test]
    fn test_hosts_are_asked_only_once_shown_and_every_one_when_read_again() {
        let mut page = SessionTilesPage::new();
        let _ = page.read_again();
        assert_eq!(page.take_hosts(), None, "not shown");
        let _ = page.on_shown();
        assert_eq!(page.take_hosts(), Some(Hosts::Unanswered));
        page.mark_stale();
        assert_eq!(page.take_hosts(), None, "not for an agent's change");
        let _ = page.read_again();
        assert_eq!(page.take_hosts(), Some(Hosts::All));
    }

    #[test]
    fn test_the_tmux_sessions_come_last_under_their_label_whatever_is_before_them() {
        let labels = |agents, terminals, floating| {
            let mut held = Tiles::default();
            held.set(SessionTiles {
                agents: tiles("agent", agents),
                floating: tiles("floating", floating),
                terminals: tiles("terminal", terminals),
                tmux: tiles("tmux", 1),
            });
            let at = |at| (held.section_before(at), held.group_before(at));
            (0..held.tile_count())
                .filter_map(|index| at(index).0.or(at(index).1).map(str::to_string))
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(1, 1, 1), [AGENTS, TERMINALS, FLOATING, TMUX]);
        assert_eq!(labels(1, 1, 0), [AGENTS, TERMINALS, TMUX]);
        assert_eq!(labels(1, 0, 1), [AGENTS, FLOATING, TMUX]);
        assert_eq!(labels(1, 0, 0), [AGENTS, TMUX]);
        assert_eq!(labels(0, 0, 0), [TMUX]);
    }

    #[test]
    fn test_the_agents_come_first_and_the_terminals_on_a_row_of_their_own() {
        let mut page = page_with(2, 3);
        let frame = drawn(&mut page, &TestWindow::new(WINDOW_PX.0, WINDOW_PX.1));
        let at = |name: &str| {
            misty::testing::access_tree(&frame, "view")
                .nodes
                .iter()
                .find(|(_, node)| node.label().is_some_and(|label| label.starts_with(name)))
                .and_then(|(_, node)| node.bounds())
                .unwrap_or_else(|| panic!("{name} is drawn"))
        };
        let (agent, terminal) = (at("agent 0"), at("terminal 0"));
        assert_eq!(agent.x0, terminal.x0, "both from the left edge");
        assert!(agent.y1 <= terminal.y0, "terminals under the agents");
        let names = misty::testing::drawn_text(&frame);
        for label in [AGENTS, TERMINALS] {
            assert!(
                names.iter().any(|line| line.eq_ignore_ascii_case(label)),
                "{names:?}"
            );
        }
    }

    #[test]
    fn test_the_floating_terminals_go_on_in_the_terminals_row_under_their_own_label() {
        let window = TestWindow::new(WINDOW_PX.0, WINDOW_PX.1);
        let mut page = SessionTilesPage::new();
        let _ = page.on_shown();
        page.set_tiles(SessionTiles {
            agents: tiles("agent", 1),
            floating: tiles("floating", 1),
            terminals: tiles("terminal", 1),
            ..SessionTiles::default()
        });
        let frame = drawn(&mut page, &window);
        let at = |name: &str| {
            misty::testing::access_tree(&frame, "view")
                .nodes
                .iter()
                .find(|(_, node)| node.label().is_some_and(|label| label.starts_with(name)))
                .and_then(|(_, node)| node.bounds())
                .unwrap_or_else(|| panic!("{name} is drawn"))
        };
        let (terminal, floating) = (at("terminal 0"), at("floating 0"));
        assert_eq!(terminal.y0, floating.y0, "the same row");
        assert!(terminal.x1 <= floating.x0, "after the docked terminal");
        let names = misty::testing::drawn_text(&frame);
        let said = |label: &str| names.iter().any(|line| line.eq_ignore_ascii_case(label));
        assert!(said(TERMINALS) && said(FLOATING), "{names:?}");

        page.set_tiles(SessionTiles {
            floating: tiles("floating", 1),
            ..SessionTiles::default()
        });
        let names = misty::testing::drawn_text(&drawn(&mut page, &window));
        let said = |label: &str| names.iter().any(|line| line.eq_ignore_ascii_case(label));
        assert!(
            said(FLOATING) && !said(TERMINALS),
            "alone, labelled as what they are"
        );
    }

    #[test]
    fn test_an_empty_section_is_left_out_and_none_says_so() {
        let mut page = page_with(0, 1);
        let window = TestWindow::new(WINDOW_PX.0, WINDOW_PX.1);
        let names = misty::testing::drawn_text(&drawn(&mut page, &window));
        let said = |label: &str| names.iter().any(|line| line.eq_ignore_ascii_case(label));
        assert!(said(TERMINALS), "{names:?}");
        assert!(!said(AGENTS), "{names:?}");
        let mut empty = page_with(0, 0);
        let names = misty::testing::drawn_text(&drawn(&mut empty, &window));
        assert!(names.iter().any(|line| line.contains(NOTHING)));
    }

    #[test]
    fn test_the_window_s_navigation_moves_over_both_sections() {
        let mut page = page_with(30, 12);
        page.view.state_mut().tiles.shown = 0..8;
        page.navigate(Nav::PageDown);
        assert_eq!(page.cursor(), 8, "a screen of tiles");
        page.navigate(Nav::Bottom);
        assert_eq!(page.cursor(), 41, "the last terminal");
        page.navigate(Nav::Top);
        assert_eq!(page.cursor(), 0);
    }

    #[test]
    fn test_opening_a_tile_asks_the_window_for_what_it_opens() {
        let mut page = page_with(1, 2);
        let state = page.view.state_mut();
        state.asked = state.tiles.open(2);
        assert!(matches!(
            page.take_request(),
            Some(WindowOutcome::Agent(AgentRequest::AttachSession(name))) if name == "1"
        ));
        assert!(page.take_request().is_none(), "taken once");
    }

    /// Regression: without the keyboard the selected tile was fainter than
    /// the tiles beside it.
    #[test]
    fn test_the_selected_tile_stands_out_without_the_keyboard() {
        use crate::render::{Theme as WinterTheme, Themes, unfocused};
        for winter in [WinterTheme::dark(), WinterTheme::light()] {
            let themes = Themes::new(winter);
            let theme = flat_tiles(&unfocused(themes.misty()));
            let apart = theme.selected_row.contrast(theme.control);
            assert!(apart >= 1.2, "{apart}");
        }
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let mut page = page_with(3, 3);
        let mut window = TestWindow::new(WINDOW_PX.0, WINDOW_PX.1);
        let frame = drawn(&mut page, &window);
        assert_eq!(
            misty::testing::unnamed_controls(&frame),
            Vec::<String>::new()
        );
        assert_eq!(unlit(&mut page, &mut window), Vec::<String>::new());
        assert!(
            !undimmed(&mut page, &window),
            "the cursor's tile dims unfocused"
        );
    }
}
