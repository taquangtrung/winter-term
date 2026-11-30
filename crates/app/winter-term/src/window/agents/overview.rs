//! `Agent: Overview`: the agents as a gallery of tiles over the window, each
//! with its icon, how it stands, its project, what it is doing, and its
//! folder, a spinner turning while it works. Typing filters the tiles;
//! `Enter` or a double click opens one as the agent list does.

use std::time::Instant;

use misty::view::{HostedView, column, gallery};
use misty::widgets::{RowIcon, Tile, TileSource};
use misty::{Element, EventCx, Frame, Input, Svg, ThemeToken};

use winter_model::editor::PageView;

use super::{Agent, AgentRow, Done, ensure_mux_server, list_agents, mux_sessions};
use crate::window::App;
use crate::window::appearance::ui_theme;
use crate::window::input::overlay::Overlay;
use crate::window::notice::WindowNotice;
use crate::window::panels::views::sessions::{Standing, agent_icon_kind};
use crate::window::picker::WindowOutcome;

// ========================================================================
// Constants
// ========================================================================

/// What the gallery is called, and what its filter field says while empty.
const TITLE: &str = "Agents";
const PLACEHOLDER: &str = "Agent, project, what it is doing, or folder";

/// The lines under each tile's title: its project, what it is doing, and
/// its folder.
const TILE_LINES: usize = 3;

/// What a tile's badge says of how its agent stands, and in which color.
const WAITING_UNSEEN: (&str, ThemeToken) = ("waiting, not seen", ThemeToken::Warning);
const WAITING: (&str, ThemeToken) = ("waiting", ThemeToken::Warning);
const WORKING: (&str, ThemeToken) = ("working", ThemeToken::Busy);
const RUNNING: (&str, ThemeToken) = ("running", ThemeToken::Muted);
const STOPPED: (&str, ThemeToken) = ("stopped", ThemeToken::Muted);

// ========================================================================
// Data Structures
// ========================================================================

/// The gallery over the window, while it is open.
pub(in crate::window) struct GalleryOverlay {
    page: PageView<Overview>,
}

/// The agents' tiles, which the query filters, and what the user did.
pub(in crate::window) struct Overview {
    /// Every agent's tile, the ones that need the user first.
    all: Vec<AgentTile>,
    /// Whether the user put the gallery away.
    closed: bool,
    /// The place among the tiles shown the user opened.
    chosen: Option<usize>,
    /// The place of the tile the cursor is on, among those shown.
    cursor: usize,
    /// What is typed into the filter field.
    query: String,
    /// The places in `all` of the tiles the query lets through, in order.
    shown: Vec<usize>,
}

/// One agent's tile, the words the query is matched against, and what
/// opening it does.
struct AgentTile {
    open: WindowOutcome,
    tile: Tile,
    words: String,
}

// ========================================================================
// GalleryOverlay Implementations
// ========================================================================

impl GalleryOverlay {
    /// What is typed into the filter field.
    #[cfg(test)]
    pub(in crate::window) fn query(&self) -> &str {
        &self.page.state().query
    }

    /// Put `text` at the end of the filter field, as typing it would.
    pub(in crate::window) fn paste(&mut self, text: &str) {
        let overview = self.page.state_mut();
        let query = format!("{}{text}", overview.query);
        overview.set_query(query);
    }
}

// ========================================================================
// Overview Implementations
// ========================================================================

impl Overview {
    /// The tiles of `rows`, every one shown.
    fn new(rows: Vec<AgentRow>) -> Self {
        let all: Vec<AgentTile> = rows.into_iter().map(tile_of).collect();
        Self {
            shown: (0..all.len()).collect(),
            all,
            closed: false,
            chosen: None,
            cursor: 0,
            query: String::new(),
        }
    }

    /// Show only the tiles holding every word of `query`, in any case.
    fn set_query(&mut self, query: String) {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.shown = (0..self.all.len())
            .filter(|&at| words.iter().all(|word| self.all[at].words.contains(word)))
            .collect();
        self.query = query;
        self.cursor = 0;
    }

    /// What opening the tile shown at `place` does.
    fn outcome(&self, place: usize) -> Option<WindowOutcome> {
        let at = *self.shown.get(place)?;
        Some(self.all[at].open.clone())
    }
}

impl TileSource for Overview {
    fn tile_count(&self) -> usize {
        self.shown.len()
    }

    fn tile(&self, index: usize) -> Tile {
        self.shown
            .get(index)
            .map(|&at| self.all[at].tile.clone())
            .unwrap_or_else(|| Tile::new(""))
    }
}

impl HostedView for Overview {
    fn view(&self) -> Element<'_, Self> {
        let tiles = gallery(TITLE, self, self.cursor)
            .lines(TILE_LINES)
            .query(&self.query)
            .placeholder(PLACEHOLDER)
            .on_query(|overview: &mut Self, query| overview.set_query(query))
            .on_cursor_move(|overview: &mut Self, place| overview.cursor = place)
            .on_activate(|overview: &mut Self, place| overview.chosen = Some(place))
            .on_close(|overview: &mut Self| overview.closed = true);
        column(Vec::new()).overlay(tiles)
    }
}

// ========================================================================
// App: the overview
// ========================================================================

impl App {
    /// `Agent: Overview`: read the agents, then show them as tiles.
    pub(in crate::window) fn open_agent_overview(&mut self) {
        let dir = self.focused_start_dir();
        self.on_agent_thread(move |inbox| {
            ensure_mux_server(inbox)?;
            let sessions = mux_sessions().unwrap_or_default();
            Ok(Done::Overviewed(list_agents(&dir, &sessions)?))
        });
    }

    /// Show `agents`, and those started by hand, as tiles over the window.
    pub(in crate::window) fn show_agent_overview(&mut self, agents: Vec<Agent>) {
        let rows = self.agent_rows(agents);
        if rows.is_empty() {
            self.notify(WindowNotice::NoAgents);
            return;
        }
        let overview = Overview::new(rows);
        let page = PageView::with_keys(overview);
        self.open_overlay(Overlay::Gallery(Box::new(GalleryOverlay { page })));
    }

    /// Draw the open gallery over the whole of `frame`.
    pub(in crate::window) fn draw_gallery(&mut self, frame: &mut Frame) {
        let theme = ui_theme(self.renderer.as_ref()).clone();
        if let Some(Overlay::Gallery(open)) = &mut self.parts.overlay {
            let bounds = frame.bounds();
            open.page.draw_view_over(frame, bounds, &theme);
        }
    }

    /// Hand `input` to the open gallery, which takes every input while it
    /// is open, and carry out what the user did there; whether one was
    /// open.
    pub(in crate::window) fn offer_to_gallery(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        let focused = self.layout().focused();
        let Some(Overlay::Gallery(open)) = &mut self.parts.overlay else {
            return false;
        };
        open.page.view_input(input, cx);
        let overview = open.page.state_mut();
        let (closed, chosen) = (overview.closed, overview.chosen.take());
        let outcome = chosen.and_then(|place| overview.outcome(place));
        if closed || outcome.is_some() {
            self.dismiss_overlay();
        }
        if let Some(outcome) = outcome {
            self.carry_out(outcome, focused);
        }
        self.dirty = true;
        true
    }

    /// When the open gallery next needs a frame: a busy tile's spinner
    /// turning; `None` with none open or nothing moving.
    pub(in crate::window) fn gallery_about_to_wait(
        &mut self,
        cx: &mut EventCx<'_>,
    ) -> Option<Instant> {
        let Some(Overlay::Gallery(open)) = &mut self.parts.overlay else {
            return None;
        };
        let next = open.page.view_about_to_wait(cx);
        if next.is_some() {
            self.dirty = true;
        }
        next
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The tile of `row`: its icon and name, a badge saying how it stands, its
/// project, what it is doing, and its folder, and a spinner while it works.
fn tile_of(row: AgentRow) -> AgentTile {
    let (said, color) = match (row.standing, row.unread) {
        (Standing::Waiting, true) => WAITING_UNSEEN,
        (Standing::Waiting, false) => WAITING,
        (Standing::Working, _) => WORKING,
        (Standing::Running, _) => RUNNING,
        (Standing::Stopped, _) => STOPPED,
    };
    let mut tile = Tile::new(row.name.as_str())
        .with_badge(said, color)
        .with_busy(row.standing == Standing::Working)
        .with_tooltip(row.columns[2].as_str());
    if let Some(icon) = icon_of(&row.kind) {
        tile = tile.with_icon(icon);
    }
    for line in &row.columns {
        tile = tile.with_line(line.as_str());
    }
    let words = std::iter::once(row.name.as_str())
        .chain(row.columns.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    AgentTile {
        open: row.open,
        tile,
        words,
    }
}

/// The icon of the agent `kind`: its bundled app icon in its own colors,
/// else the robot symbol in the words' color.
fn icon_of(kind: &str) -> Option<RowIcon> {
    let icon = agent_icon_kind(kind);
    let name = crate::icons::name_for(&icon)?;
    let svg = crate::icons::named_svg(&name).and_then(|bytes| Svg::parse(&bytes).ok())?;
    Some(match crate::icons::has_program_icon(kind) {
        true => RowIcon::colored(svg),
        false => RowIcon::tinted(svg, ThemeToken::Foreground),
    })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    use crate::window::picker::AgentRequest;
    use winter_model::layout::TabId;

    fn row(name: &str, project: &str, standing: Standing) -> AgentRow {
        AgentRow {
            actions: Vec::new(),
            columns: [project.to_string(), String::new(), format!("~/{name}")],
            kind: "claude".to_string(),
            name: name.to_string(),
            open: WindowOutcome::Agent(AgentRequest::ShowTab(TabId(1))),
            standing,
            unread: false,
        }
    }

    #[test]
    fn test_typing_keeps_the_tiles_holding_every_word_and_back_to_the_first() {
        let mut overview = Overview::new(vec![
            row("fix-login", "winter", Standing::Working),
            row("docs", "misty", Standing::Waiting),
            row("tidy", "winter", Standing::Stopped),
        ]);
        assert_eq!(overview.tile_count(), 3);
        overview.cursor = 2;
        overview.set_query("WINTER tid".to_string());
        assert_eq!(
            overview.shown,
            [2],
            "only tidy holds both words, in any case"
        );
        assert_eq!(overview.cursor, 0, "back to the first tile shown");
        overview.set_query(String::new());
        assert_eq!(overview.tile_count(), 3, "an empty query shows every tile");
        assert!(overview.outcome(5).is_none(), "no tile there");
    }

    #[test]
    fn test_a_working_agent_spins_and_each_standing_has_its_badge() {
        let working = tile_of(row("a", "p", Standing::Working)).tile;
        assert!(working.busy);
        assert_eq!(
            working.badge,
            Some(("working".to_string(), ThemeToken::Busy))
        );
        let stopped = tile_of(row("b", "p", Standing::Stopped)).tile;
        assert!(!stopped.busy);
        assert_eq!(working.lines.len(), TILE_LINES, "project, task, folder");
        assert!(icon_of("claude").is_some() && icon_of("someone-else").is_some());
    }
}
