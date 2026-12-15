//! The bottom panel's Sessions view: the agents and the terminals as tiles,
//! to watch them work. Two groups side by side, Agents then Terminals, each
//! a grid of tiles in pane and tab order, a tile in no pane after the rest.
//! A tile is the gallery's (`Sessions: Gallery`): how it stands as a
//! symbol, what it is doing, and where its tab is. `Enter` or a double click
//! shows it.
//!
//! The grids take the keys themselves: `h`, `j`, `k`, `l`, the arrows, and
//! `g g` and `G` move over a group's tiles, and `Tab` goes to the other
//! group. The window fills the view from the same look the Sessions sidebar
//! takes, and only while it is shown.

use std::ops::Range;
use std::time::Instant;

use misty::layout::Align;
use misty::view::{Space, column, row, text, tile_grid};
use misty::widgets::{Tile, TileSource};
use misty::{AccessAction, Element, EventCx, Frame as MistyFrame, HostedView, Input, Rect, Theme};

use winter_model::editor::{EditorOutcome, EditorStatus, Nav, Page, PageView};
use winter_model::input::Key;
use winter_model::layout::BottomPanelKind;
use winter_model::paint::{Frame, Row};

use crate::window::App;
use crate::window::agents::Agent;
use crate::window::agents::overview::OpenTile;
use crate::window::picker::WindowOutcome;

// ========================================================================
// Constants
// ========================================================================

/// What the panel's switcher calls the view.
const TITLE: &str = "Sessions";

/// What each group is called, and the id its grid is known by.
const AGENTS: &str = "Agents";
const TERMINALS: &str = "Terminals";

/// What the view says with nothing to show.
const NOTHING: &str = "No agents or terminals";

/// The lines under each tile's title: its `pane:tab`.
const TILE_LINES: usize = 1;

/// The side of each tile's icon, in logical pixels.
const ICON_SIDE: f32 = 40.0;

/// The narrowest a tile is, in logical pixels: room for a short name
/// under its icon.
const MIN_TILE_WIDTH: f32 = 104.0;

/// The space between a group's label and its tiles, in text lines.
const LABEL_GAP: f32 = 0.25;

/// The space between the two groups, in text lines.
const GROUP_GAP: f32 = 2.0;

// ========================================================================
// Data Structures
// ========================================================================

/// Which of the view's two groups.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Which {
    #[default]
    Agents,
    Terminals,
}

/// One group's tiles, its cursor, and the tiles that showed last.
#[derive(Default)]
struct Group {
    cursor: usize,
    /// The tiles on screen as last drawn: a page of the navigation keys.
    shown: Range<usize>,
    /// Each tile, with what opening it does.
    tiles: Vec<OpenTile>,
}

/// What the view shows: the state its grids are built from.
#[derive(Default)]
struct Sessions {
    /// The group the keyboard was last in.
    active: Which,
    /// The managed agents, as the last look found them; `None` before it.
    agents: Option<Vec<Agent>>,
    agent_tiles: Group,
    /// What opening a tile asked, until the window takes it.
    asked: Option<WindowOutcome>,
    shown: bool,
    /// Whether the window is to look for the agents again.
    stale: bool,
    terminal_tiles: Group,
}

/// The Sessions view as a page the bottom panel holds.
pub(in crate::window) struct SessionTilesPage {
    view: PageView<Sessions>,
}

// ========================================================================
// Group Implementations
// ========================================================================

impl Group {
    /// Show `tiles` instead, the cursor held to them.
    fn set_tiles(&mut self, tiles: Vec<OpenTile>) {
        self.tiles = tiles;
        self.cursor = self.cursor.min(self.tiles.len().saturating_sub(1));
    }

    /// What opening tile `at` does.
    fn open(&self, at: usize) -> Option<WindowOutcome> {
        self.tiles.get(at).map(|(open, _)| open.clone())
    }
}

impl TileSource for Group {
    fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    fn tile(&self, index: usize) -> Tile {
        self.tiles
            .get(index)
            .map(|(_, tile)| tile.clone())
            .unwrap_or_else(|| Tile::new(""))
    }
}

// ========================================================================
// Sessions Implementations
// ========================================================================

impl Sessions {
    fn group(&self, which: Which) -> &Group {
        match which {
            Which::Agents => &self.agent_tiles,
            Which::Terminals => &self.terminal_tiles,
        }
    }

    fn group_mut(&mut self, which: Which) -> &mut Group {
        match which {
            Which::Agents => &mut self.agent_tiles,
            Which::Terminals => &mut self.terminal_tiles,
        }
    }

    /// The group `which` as a muted label over its grid of icons; `None`
    /// while empty.
    fn group_view(&self, which: Which) -> Option<Element<'_, Self>> {
        let group = self.group(which);
        if group.tiles.is_empty() {
            return None;
        }
        let name = match which {
            Which::Agents => AGENTS,
            Which::Terminals => TERMINALS,
        };
        let label = text(format!("{name} {}", group.tiles.len())).muted();
        let grid = tile_grid(group, group.cursor)
            .icon_view(ICON_SIDE)
            .lines(TILE_LINES)
            .min_tile_width(MIN_TILE_WIDTH)
            .on_cursor_move(move |state: &mut Self, at| {
                state.active = which;
                state.group_mut(which).cursor = at;
            })
            .on_activate(move |state: &mut Self, at| {
                state.active = which;
                state.asked = state.group(which).open(at);
            })
            .on_shown(move |state: &mut Self, shown| state.group_mut(which).shown = shown);
        Some(
            column([label.into(), Element::from(grid).id(name)])
                .gap(Space::Text(LABEL_GAP))
                .grow(1.0),
        )
    }
}

impl HostedView for Sessions {
    /// The groups side by side on one surface, space between them, or a
    /// note while both are empty.
    fn view(&self) -> Element<'_, Self> {
        let groups: Vec<Element<'_, Self>> = [Which::Agents, Which::Terminals]
            .into_iter()
            .filter_map(|which| self.group_view(which))
            .collect();
        if groups.is_empty() {
            return text(NOTHING).muted().into();
        }
        // The groups as tall as the panel, each grid taking what its
        // label leaves.
        let groups = row(groups).gap(Space::Text(GROUP_GAP));
        column([groups.align(Align::Stretch).grow(1.0)])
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

    /// Show `agents` and `terminals`, the two groups' tiles.
    pub(in crate::window) fn set_tiles(&mut self, agents: Vec<OpenTile>, terminals: Vec<OpenTile>) {
        let state = self.view.state_mut();
        state.agent_tiles.set_tiles(agents);
        state.terminal_tiles.set_tiles(terminals);
    }

    /// What opening a tile asked, taken once.
    pub(in crate::window) fn take_request(&mut self) -> Option<WindowOutcome> {
        self.view.state_mut().asked.take()
    }

    /// The group the keyboard is in, and its cursor, for a test.
    #[cfg(test)]
    fn cursor(&self) -> (Which, usize) {
        let state = self.view.state();
        (state.active, state.group(state.active).cursor)
    }
}

impl Page for SessionTilesPage {
    /// The ends and a screen of tiles, in the group the keyboard is in.
    fn navigate(&mut self, nav: Nav) -> EditorOutcome {
        let state = self.view.state_mut();
        let group = state.group_mut(state.active);
        group.cursor = nav.index(group.cursor, group.tiles.len(), group.shown.len());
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
        self.view.draw_view(frame, area, theme);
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

    /// The grids take their keys before this hears them.
    fn on_key(&mut self, _key: &Key) -> EditorOutcome {
        EditorOutcome::Ignored
    }

    /// Shown, it catches up once and gives the keyboard to the group it
    /// was last in; out of sight it reads nothing.
    fn set_shown(&mut self, shown: bool) -> EditorOutcome {
        let state = self.view.state_mut();
        state.shown = shown;
        state.stale |= shown;
        let active = match state.active {
            Which::Agents if state.agent_tiles.tiles.is_empty() => TERMINALS,
            Which::Agents => AGENTS,
            Which::Terminals => TERMINALS,
        };
        if shown {
            self.view.focus(active);
        }
        EditorOutcome::Consumed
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
        let Some((asked, look)) =
            self.with_session_tiles(|page| (page.take_request(), page.take_stale()))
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
        let (agents, terminals) = self.session_tiles(agents);
        self.with_session_tiles(|page| page.set_tiles(agents, terminals));
        self.dirty = true;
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
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::testing::TestWindow;

    use super::*;
    use crate::editors::view_tests::{drawn, unlit};
    use crate::window::picker::AgentRequest;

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
        page.set_shown(true);
        page.set_tiles(tiles("agent", agents), tiles("terminal", terminals));
        page
    }

    #[test]
    fn test_out_of_sight_it_asks_for_no_look_and_shown_it_asks_once() {
        let mut page = SessionTilesPage::new();
        page.mark_stale();
        assert!(!page.take_stale(), "not shown");
        assert_eq!(page.next_tick(), None, "it never ticks");
        page.set_shown(true);
        assert!(page.take_stale(), "shown, it catches up");
        assert!(!page.take_stale(), "once");
    }

    #[test]
    fn test_the_groups_sit_side_by_side_agents_first() {
        let mut page = page_with(2, 3);
        let frame = drawn(&mut page, &TestWindow::new(WINDOW_PX.0, WINDOW_PX.1));
        let left_of = |name: &str| {
            misty::testing::access_tree(&frame, "view")
                .nodes
                .iter()
                .find(|(_, node)| node.label().is_some_and(|label| label.starts_with(name)))
                .and_then(|(_, node)| node.bounds())
                .map(|bounds| bounds.x0)
                .unwrap_or_else(|| panic!("{name} is drawn"))
        };
        let (agent, terminal) = (left_of("agent 0"), left_of("terminal 0"));
        assert!(
            agent < terminal,
            "agents at {agent}, terminals at {terminal}"
        );
    }

    #[test]
    fn test_an_empty_group_is_left_out_and_two_say_so() {
        let mut page = page_with(0, 1);
        let window = TestWindow::new(WINDOW_PX.0, WINDOW_PX.1);
        let names = misty::testing::drawn_text(&drawn(&mut page, &window));
        let said = |name: &str| {
            let name = name.to_uppercase();
            names.iter().any(|line| line.to_uppercase().contains(&name))
        };
        assert!(said(TERMINALS), "{names:?}");
        assert!(!said(AGENTS), "{names:?}");
        let mut empty = page_with(0, 0);
        let names = misty::testing::drawn_text(&drawn(&mut empty, &window));
        assert!(names.iter().any(|line| line.contains(NOTHING)));
    }

    #[test]
    fn test_the_window_s_navigation_moves_in_the_group_the_keyboard_is_in() {
        let mut page = page_with(40, 2);
        page.view.state_mut().agent_tiles.shown = 0..8;
        page.navigate(Nav::PageDown);
        assert_eq!(page.cursor(), (Which::Agents, 8), "a screen of tiles");
        page.navigate(Nav::Bottom);
        assert_eq!(page.cursor(), (Which::Agents, 39));
        page.navigate(Nav::Top);
        assert_eq!(page.cursor(), (Which::Agents, 0));
        page.view.state_mut().active = Which::Terminals;
        page.navigate(Nav::Bottom);
        assert_eq!(
            page.cursor(),
            (Which::Terminals, 1),
            "the other group's own"
        );
    }

    #[test]
    fn test_opening_a_tile_asks_the_window_for_what_it_opens() {
        let mut page = page_with(1, 2);
        let state = page.view.state_mut();
        state.active = Which::Terminals;
        state.asked = state.group(Which::Terminals).open(1);
        assert!(matches!(
            page.take_request(),
            Some(WindowOutcome::Agent(AgentRequest::AttachSession(name))) if name == "1"
        ));
        assert!(page.take_request().is_none(), "taken once");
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
    }
}
