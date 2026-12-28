//! `Sessions: Gallery`: agents and terminal sessions
//! (including detached mux sessions and tmux's) as a gallery of tiles over the window,
//! status badge, details, and a spinner while working or running. Typing
//! filters the tiles; `Enter` or a double click opens or attaches one.

use std::path::Path;

use misty::view::{Overlay as Layer, gallery};
use misty::widgets::{RowContent, Tile, TileSource};
use misty::{AnyIcon, Span, StyledText, ThemeToken};

use winter_base::project;
use winter_base::remote::TmuxServer;
use winter_model::paint::IconKind;
use winter_model::path::expand_home;
use winter_mux::protocol::SessionInfo;

use super::model::{
    BackgroundEntry, Ran, Standing, TabPlace, TerminalEntry, agent_icon_kind, by_place,
};
use super::tmux::{Hosts, TmuxAnswer, TmuxEntry, tmux_entries};
use super::{Agent, AgentRow, Done, ensure_mux_server, list_agents, mux_session_infos};
use crate::icons;
use crate::window::App;
use crate::window::editor::buffers::BufferId;
use crate::window::input::overlay::Overlay;
use crate::window::notice::WindowNotice;
use crate::window::picker::{AgentRequest, WindowOutcome};

// ========================================================================
// Constants
// ========================================================================

/// What the gallery is called, and what its filter field says while empty.
const TITLE_SESSIONS: &str = "Sessions";
const PLACEHOLDER_SESSIONS: &str = "Agent, terminal, project, command, or folder";

/// The lines under each tile's title.
const TILE_LINES: usize = 3;

/// What parts a tile's name from its project in its title.
const PROJECT_SEPARATOR: &str = " · ";

/// Bundled symbol name for an ordinary terminal tile.
pub(in crate::window) const TERMINAL_SYMBOL: &str = "terminal";
pub(in crate::window) const BACKGROUND_SYMBOL: &str = "terminal-background";
pub(in crate::window) const FLOATING_SYMBOL: &str = "terminal-floating";
pub(in crate::window) const TMUX_SYMBOL: &str = "terminal-tmux";

/// An agent tile's badge for how it stands: the symbol shown, its color,
/// and what it means, for its tooltip and screen readers.
const WAITING_UNSEEN: StateBadge = ("bell-dot", ThemeToken::Warning, "Waiting, not seen");
const WAITING: StateBadge = ("bell", ThemeToken::Warning, "Waiting");
/// The symbol of an agent asking you, should its own not be known.
const ASKING_FALLBACK: &str = "question";
const WORKING: StateBadge = ("pulse", ThemeToken::Busy, "Working");
const BACKGROUND: StateBadge = (
    "server-process",
    ThemeToken::Muted,
    "Waiting, work running in the background",
);
const RUNNING: StateBadge = ("play-circle", ThemeToken::Muted, "Running");
const STOPPED: StateBadge = ("stop-circle", ThemeToken::Muted, "Stopped");

/// A terminal or background session tile's badge, as an agent's.
const TERMINAL_RUNNING: StateBadge = ("play-circle", ThemeToken::Busy, "Running");
const TERMINAL_WAITING: StateBadge = ("bell", ThemeToken::Warning, "Waiting for password");
const TERMINAL_DONE: StateBadge = ("pass", ThemeToken::Muted, "Done");
const BACKGROUND_BADGE: StateBadge = ("server-process", ThemeToken::Muted, "Background");

/// A failed command's badge symbol, color, and what its name opens with.
const TERMINAL_FAILED: StateBadge = ("error", ThemeToken::Danger, "Exited with code");

/// Subtitle line for a detached mux session tile.
const MUX_SESSION_LABEL: &str = "mux session";

/// The second line of a tmux session's tile, and of a host's that did not
/// say what sessions it has.
const TMUX_SESSION_LABEL: &str = "tmux session";
const TMUX_UNKNOWN_LABEL: &str = "tmux sessions unknown";

/// The badge of a host that did not say what tmux sessions it has.
const HOST_FAILED: StateBadge = ("error", ThemeToken::Warning, "Could not ask");

/// Extra filter keywords for terminal and background tiles.
pub(super) const FILTER_TERMINAL: &str = "terminal";
pub(super) const FILTER_FLOATING: &str = "floating";
pub(super) const FILTER_BACKGROUND: &str = "background terminal mux";
pub(super) const FILTER_TMUX: &str = "tmux";

/// Section headings in `Sessions: Gallery`.
pub(super) const SECTION_AGENTS: &str = "Agents";
pub(super) const SECTION_TERMINALS: &str = "Terminals";
pub(super) const SECTION_FLOATING: &str = "Floating";
pub(super) const SECTION_BACKGROUND: &str = "Background";
pub(super) const SECTION_TMUX: &str = "tmux";

// ========================================================================
// Data Structures
// ========================================================================

/// A state badge: a bundled symbol's name, its color, and what it means.
type StateBadge = (&'static str, ThemeToken, &'static str);

/// A tile, with what opening it does.
pub(in crate::window) type OpenTile = (WindowOutcome, Tile);

/// The Sessions view's tiles, by group, each in pane and tab order.
#[derive(Default)]
pub(in crate::window) struct SessionTiles {
    pub(in crate::window) agents: Vec<OpenTile>,
    /// The Floating Terminal's tabs, after the others.
    pub(in crate::window) floating: Vec<OpenTile>,
    /// The terminals in the main area, and those in no pane.
    pub(in crate::window) terminals: Vec<OpenTile>,
    /// The tmux sessions no tab was opened for.
    pub(in crate::window) tmux: Vec<OpenTile>,
}

/// The agents and sessions a look on the agent thread found, for the gallery
/// and the Sessions views.
pub(in crate::window) struct Overviewed {
    pub(in crate::window) agents: Vec<Agent>,
    pub(in crate::window) sessions: Vec<SessionInfo>,
    /// This machine's tmux sessions.
    pub(in crate::window) tmux: Vec<TmuxEntry>,
}

/// The gallery's tiles, which the query filters, while it is open over
/// the window: the window's view tree draws it.
pub(in crate::window) struct Overview {
    /// Every agent and terminal tile, sorted by section and tab position.
    all: Vec<OverviewTile>,
    /// The place of the tile the cursor is on, among those shown.
    cursor: usize,
    /// What is typed into the filter field.
    query: String,
    /// The places in `all` of the tiles the query lets through, in order.
    shown: Vec<usize>,
}

/// One gallery tile, its tab position when open in the main area, the words
/// the query is matched against, and what opening it does.
struct OverviewTile {
    open: WindowOutcome,
    place: Option<TabPlace>,
    section: Section,
    tile: Tile,
    words: String,
}

/// What a bottom panel card tells of an agent or a terminal.
struct Card<'a> {
    /// What it is doing: an agent's task, a terminal's last command.
    doing: &'a str,
    /// The folder it works in.
    folder: &'a str,
    /// Its name.
    name: &'a str,
    /// The git project it works in; empty outside one.
    project: &'a str,
}

/// Which section a tile belongs to in `Sessions: Gallery`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Section {
    Agents,
    Background,
    Floating,
    Terminals,
    Tmux,
}

// ========================================================================
// Overviewed Implementations
// ========================================================================

impl Overviewed {
    /// What there is now: the agents of the project `dir` is in, and this
    /// machine's sessions. Whatever does not answer is left out: outside a
    /// repository there are no managed agents, which is nothing to say.
    pub(super) fn look(dir: &Path) -> Self {
        let sessions = mux_session_infos().unwrap_or_default();
        let names: Vec<String> = sessions.iter().map(|info| info.name.clone()).collect();
        Self {
            agents: list_agents(dir, &names).unwrap_or_default(),
            sessions,
            tmux: tmux_entries(TmuxServer::Local).unwrap_or_default(),
        }
    }
}

// ========================================================================
// Overview Implementations
// ========================================================================

impl Overview {
    /// The overview over `all`, sorted by section and tab position, every one shown.
    fn new(mut all: Vec<OverviewTile>) -> Self {
        all.sort_by_key(|tile| (tile.section.order(), by_place(tile.place)));
        Self {
            shown: (0..all.len()).collect(),
            all,
            cursor: 0,
            query: String::new(),
        }
    }

    /// Take in tmux `tiles` found since it opened, the last section, but for
    /// those it has: the tiles shown stay where they are, the cursor too.
    fn add_tmux(&mut self, tiles: Vec<OverviewTile>) {
        for tile in tiles {
            let is_known = self
                .all
                .iter()
                .any(|known| known.section == Section::Tmux && known.open == tile.open);
            if !is_known {
                self.all.push(tile);
            }
        }
        self.filter();
    }

    /// Show only the tiles holding every word of `query`, in any case.
    fn set_query(&mut self, query: String) {
        self.query = query;
        self.cursor = 0;
        self.filter();
    }

    /// Show the tiles the query lets through.
    fn filter(&mut self) {
        let query = &self.query;
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.shown = (0..self.all.len())
            .filter(|&at| words.iter().all(|word| self.all[at].words.contains(word)))
            .collect();
    }

    /// What is typed into the filter field.
    #[cfg(test)]
    pub(in crate::window) fn query(&self) -> &str {
        &self.query
    }

    /// Put `text` at the end of the filter field, as typing it would.
    pub(in crate::window) fn paste(&mut self, text: &str) {
        let query = format!("{}{text}", self.query);
        self.set_query(query);
    }

    /// The gallery as a layer of the window's view tree: typing filters
    /// it, a chosen tile opens, and Esc puts it away.
    pub(in crate::window) fn layer(&self) -> Layer<'_, App> {
        gallery(TITLE_SESSIONS, self, self.cursor)
            .lines(TILE_LINES)
            .query(&self.query)
            .placeholder(PLACEHOLDER_SESSIONS)
            .on_query(|app: &mut App, query| {
                if let Some(overview) = app.parts.overview_mut() {
                    overview.set_query(query);
                }
            })
            .on_cursor_move(|app: &mut App, place| {
                if let Some(overview) = app.parts.overview_mut() {
                    overview.cursor = place;
                }
            })
            .on_activate(|app: &mut App, place| app.open_gallery_tile(place))
            .on_close(|app: &mut App| app.dismiss_overlay())
            .into()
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

    fn section_before(&self, index: usize) -> Option<&str> {
        let at = *self.shown.get(index)?;
        let section = self.all[at].section;
        let prev = index
            .checked_sub(1)
            .and_then(|prev| self.shown.get(prev))
            .map(|&prev_at| self.all[prev_at].section);
        (prev != Some(section)).then_some(section.heading())
    }
}

// ========================================================================
// Section Implementations
// ========================================================================

impl Section {
    /// Heading shown above this section in `Sessions: Gallery`.
    fn heading(self) -> &'static str {
        match self {
            Self::Agents => SECTION_AGENTS,
            Self::Background => SECTION_BACKGROUND,
            Self::Floating => SECTION_FLOATING,
            Self::Terminals => SECTION_TERMINALS,
            Self::Tmux => SECTION_TMUX,
        }
    }

    /// Display order of this section in `Sessions: Gallery`.
    fn order(self) -> u8 {
        match self {
            Self::Agents => 0,
            Self::Terminals => 1,
            Self::Floating => 2,
            Self::Background => 3,
            Self::Tmux => 4,
        }
    }
}

// ========================================================================
// App: the overview
// ========================================================================

impl App {
    /// `Sessions: Gallery`: read the agents and mux sessions on the agent
    /// thread, then show them together with open terminals as tiles.
    pub(in crate::window) fn open_sessions_overview(&mut self) {
        let dir = self.working_dir();
        self.on_agent_thread(move |inbox| {
            ensure_mux_server(inbox)?;
            Ok(Done::Overviewed(Overviewed::look(&dir)))
        });
    }

    /// Show the collected tiles for `found` over the window.
    pub(in crate::window) fn show_overview(&mut self, found: Overviewed) {
        self.keep_sessions(found.sessions, found.tmux.clone());
        let mut tiles: Vec<OverviewTile> = self
            .agent_rows(found.agents)
            .into_iter()
            .map(tile_of_agent)
            .collect();
        {
            tiles.extend(self.terminal_entries().into_iter().map(|entry| {
                let project = entry
                    .folder
                    .as_deref()
                    .and_then(|folder| project::repository_name(&expand_home(folder)));
                tile_of_terminal(entry, project)
            }));
            tiles.extend(
                self.background_entries()
                    .into_iter()
                    .map(tile_of_background),
            );
            tiles.extend(self.tmux_tiles(found.tmux));
        }
        if tiles.is_empty() {
            self.notify(WindowNotice::NoAgents);
            return;
        }
        let overview = Overview::new(tiles);
        self.open_overlay(Overlay::Gallery(Box::new(overview)));
        self.ask_hosts_for_tmux(Hosts::All);
    }

    /// Keep the mux `sessions` and this machine's `tmux` ones as just found,
    /// and take in every agent nothing has said of yet: one waiting at its
    /// prompt since a reload is an agent here as in the Sessions view.
    pub(super) fn keep_sessions(&mut self, sessions: Vec<SessionInfo>, tmux: Vec<TmuxEntry>) {
        self.runtime.agents.set_sessions(sessions);
        self.runtime.agents.set_local_tmux(tmux);
        self.note_every_agent_presence();
    }

    /// Add what a host said of its tmux sessions to the gallery, if it is
    /// still open.
    pub(super) fn add_tmux_tiles(&mut self, answer: TmuxAnswer) {
        let tiles = match answer.said {
            Ok(entries) => self.tmux_tiles(entries),
            Err(why) => vec![tile_of_silent_host(answer.from, &answer.login.host, &why)],
        };
        if let Some(overview) = self.parts.overview_mut() {
            overview.add_tmux(tiles);
            self.dirty = true;
        }
    }

    /// The tiles of the tmux sessions `entries` no tab was opened for: one
    /// that was has its terminal's tile.
    fn tmux_tiles(&self, entries: Vec<TmuxEntry>) -> Vec<OverviewTile> {
        entries
            .into_iter()
            .filter(|entry| !self.has_tmux_tab(&entry.target))
            .map(tile_of_tmux)
            .collect()
    }

    /// The tiles of `agents`, the managed agents found, and of the agents
    /// started by hand, then of every open terminal, shaped as icons
    /// ([`as_card`]): each with what opening it does, each group in pane and
    /// tab order, a tile in no pane after the rest.
    pub(in crate::window) fn session_tiles(&mut self, agents: Vec<Agent>) -> SessionTiles {
        self.note_every_agent_presence();
        let mut agents: Vec<OverviewTile> = self
            .agent_rows(agents)
            .into_iter()
            .map(|row| {
                let name = row.name.clone();
                let [project, doing, folder] = row.columns.clone();
                let about = Card {
                    doing: &doing,
                    folder: &folder,
                    name: &name,
                    project: &project,
                };
                as_card(tile_of_agent(row), &about)
            })
            .collect();
        let mut terminals: Vec<OverviewTile> = self
            .terminal_entries()
            .into_iter()
            .map(|entry| {
                let project = entry
                    .folder
                    .as_deref()
                    .and_then(|folder| project::repository_name(&expand_home(folder)));
                // A running command is the title already; one that ended is
                // not shown, so the line under it is the folder.
                let name = entry.task.clone();
                let folder = entry.folder.clone().unwrap_or_default();
                let known = project.clone().unwrap_or_default();
                let about = Card {
                    doing: "",
                    folder: &folder,
                    name: &name,
                    project: &known,
                };
                as_card(tile_of_terminal(entry, project), &about)
            })
            .collect();
        let mut floating: Vec<OverviewTile> = terminals
            .extract_if(.., |tile| tile.section == Section::Floating)
            .collect();
        let ordered = |tiles: &mut Vec<OverviewTile>| {
            tiles.sort_by_key(|tile| by_place(tile.place));
            tiles.drain(..).map(|tile| (tile.open, tile.tile)).collect()
        };
        SessionTiles {
            agents: ordered(&mut agents),
            floating: ordered(&mut floating),
            terminals: ordered(&mut terminals),
            tmux: self.tmux_sessions().into_iter().map(card_of_tmux).collect(),
        }
    }

    /// Open the tile shown at `place` of the open gallery, putting the
    /// gallery away.
    fn open_gallery_tile(&mut self, place: usize) {
        let focused = self.layout().focused();
        let outcome = self
            .parts
            .overview_mut()
            .and_then(|overview| overview.outcome(place));
        let Some(outcome) = outcome else {
            return;
        };
        self.dismiss_overlay();
        self.carry_out(outcome, focused);
        self.dirty = true;
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The tile of an agent `row`: its icon, its name and then its project with
/// `pane:tab` at the title's end, a badge saying how it stands, what it is
/// doing, its folder, and a spinner in its tab's color while one
/// turns there (see [`Standing::spinner`]).
fn tile_of_agent(row: AgentRow) -> OverviewTile {
    let badge = match (row.standing, row.unread) {
        (standing @ Standing::Asking(_), _) => (
            standing.asking_symbol().unwrap_or(ASKING_FALLBACK),
            ThemeToken::Warning,
            standing.meaning(),
        ),
        (Standing::Waiting, true) => WAITING_UNSEEN,
        (Standing::Waiting, _) => WAITING,
        (Standing::Background, _) => BACKGROUND,
        (Standing::Working, _) => WORKING,
        (Standing::Running, _) => RUNNING,
        (Standing::Stopped, _) => STOPPED,
    };
    let title = project_title(row.name.as_str(), row.columns[0].as_str());
    let tile = with_state(Tile::styled(title), badge, badge.2);
    let mut tile = match (row.standing.spinner(), row.standing) {
        (Some(color), Standing::Background) => tile.with_calm_spinner(color),
        (Some(color), _) => tile.with_spinner(color),
        (None, _) => tile,
    };
    if let Some(tooltip) = tile_tooltip(row.columns[2].as_str(), row.place) {
        tile = tile.with_tooltip(tooltip);
    }
    if let Some(icon) = icon_of(&row.kind) {
        tile = tile.with_icon(icon);
    }
    // The project is in the title, so the line it took stays empty, the
    // folder kept on the bottom line.
    tile = with_place(
        tile.with_line(row.columns[1].as_str())
            .with_line("")
            .with_line(row.columns[2].as_str()),
        row.place,
    );
    let place_text = place_label(row.place).unwrap_or_default();
    let words = std::iter::once(row.name.as_str())
        .chain(row.columns.iter().map(String::as_str))
        .chain(std::iter::once(place_text.as_str()))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    OverviewTile {
        open: row.open,
        place: row.place,
        section: Section::Agents,
        tile,
        words,
    }
}

/// The tile of an ordinary open terminal `entry` in `project`: its icon, its
/// current task or shell and then its project, as an agent's, a badge for
/// how its command went (none while idle: no symbol already says so),
/// `pane:tab` at the title's end, its workspace (when
/// parked), its last command, and its folder. A Floating
/// Terminal's goes in a section of its own.
fn tile_of_terminal(entry: TerminalEntry, project: Option<String>) -> OverviewTile {
    let state = match entry.ran {
        Ran::Running => Some((TERMINAL_RUNNING, TERMINAL_RUNNING.2.to_string())),
        Ran::Waiting => Some((TERMINAL_WAITING, TERMINAL_WAITING.2.to_string())),
        Ran::Failed(code) => Some((TERMINAL_FAILED, format!("{} {code}", TERMINAL_FAILED.2))),
        Ran::Finished => Some((TERMINAL_DONE, TERMINAL_DONE.2.to_string())),
        Ran::Idle => None,
    };
    let location = entry.workspace.clone().unwrap_or_default();
    let last = entry.last.unwrap_or_default();
    let folder = entry.folder.unwrap_or_default();
    let project = project.unwrap_or_default();
    let title = project_title(entry.task.as_str(), project.as_str());
    let tile = match state {
        Some((badge, name)) => with_state(Tile::styled(title), badge, name),
        None => Tile::styled(title),
    };
    let mut tile = tile.with_busy(entry.ran == Ran::Running);
    if let Some(tooltip) = tile_tooltip(folder.as_str(), entry.place) {
        tile = tile.with_tooltip(tooltip);
    }
    if let Some(icon) = terminal_tile_icon(entry.program.as_deref(), entry.floating, entry.ran) {
        tile = tile.with_icon(icon);
    }
    tile = with_place(
        tile.with_line(location.as_str())
            .with_line(last.as_str())
            .with_line(folder.as_str()),
        entry.place,
    );
    let place_text = place_label(entry.place).unwrap_or_default();
    let words = [
        entry.task.as_str(),
        project.as_str(),
        location.as_str(),
        last.as_str(),
        folder.as_str(),
        place_text.as_str(),
        entry.program.as_deref().unwrap_or_default(),
        FILTER_TERMINAL,
        if entry.floating { FILTER_FLOATING } else { "" },
    ]
    .join(" ")
    .to_lowercase();
    OverviewTile {
        open: WindowOutcome::Agent(AgentRequest::ShowTerminal(entry.terminal)),
        place: entry.place,
        section: match entry.floating {
            true => Section::Floating,
            false => Section::Terminals,
        },
        tile,
        words,
    }
}

/// The tile of a detached mux session `entry`, attached in a new tab when
/// opened.
fn tile_of_background(entry: BackgroundEntry) -> OverviewTile {
    let mut tile = with_state(
        Tile::new(entry.name.as_str()),
        BACKGROUND_BADGE,
        BACKGROUND_BADGE.2,
    )
    .with_line(MUX_SESSION_LABEL)
    .with_line(entry.command.as_str())
    .with_line("");
    if !entry.command.is_empty() {
        tile = tile.with_tooltip(entry.command.as_str());
    }
    if let Some(icon) = symbol_icon(BACKGROUND_SYMBOL, ThemeToken::Muted) {
        tile = tile.with_icon(icon);
    }
    let words = [
        entry.name.as_str(),
        entry.command.as_str(),
        FILTER_BACKGROUND,
    ]
    .join(" ")
    .to_lowercase();
    OverviewTile {
        open: WindowOutcome::Agent(AgentRequest::AttachSession(entry.name)),
        place: None,
        section: Section::Background,
        tile,
        words,
    }
}

/// The tile of a tmux session `entry`, attached in a new tab when opened:
/// its name and then its host, and how many windows and clients it has.
fn tile_of_tmux(entry: TmuxEntry) -> OverviewTile {
    let host = entry.target.server.host().unwrap_or_default();
    let title = project_title(&entry.target.name, host);
    let mut tile = with_state(Tile::styled(title), BACKGROUND_BADGE, BACKGROUND_BADGE.2)
        .with_line(TMUX_SESSION_LABEL)
        .with_line(entry.holds())
        .with_line("");
    if let Some(icon) = symbol_icon(TMUX_SYMBOL, ThemeToken::Muted) {
        tile = tile.with_icon(icon);
    }
    let words = [entry.target.name.as_str(), host, FILTER_TMUX]
        .join(" ")
        .to_lowercase();
    OverviewTile {
        open: WindowOutcome::Agent(AgentRequest::AttachTmux(entry.target)),
        place: None,
        section: Section::Tmux,
        tile,
        words,
    }
}

/// The bottom panel's card of a tmux session `entry`: its name, then its
/// host, over how many windows and clients it has.
fn card_of_tmux(entry: TmuxEntry) -> OpenTile {
    let name = entry.target.name.clone();
    let host = entry.target.server.host().unwrap_or_default().to_string();
    let holds = entry.holds();
    let about = Card {
        doing: &holds,
        folder: "",
        name: &name,
        project: &host,
    };
    let card = as_card(tile_of_tmux(entry), &about);
    (card.open, card.tile)
}

/// The tile of a `host` that did not say what tmux sessions it has, and
/// `why`; opening it shows the terminal logged in there.
fn tile_of_silent_host(terminal: BufferId, host: &str, why: &str) -> OverviewTile {
    let mut tile = with_state(Tile::new(host), HOST_FAILED, HOST_FAILED.2)
        .with_line(TMUX_UNKNOWN_LABEL)
        .with_line(why)
        .with_line("")
        .with_tooltip(why);
    if let Some(icon) = symbol_icon(TMUX_SYMBOL, ThemeToken::Muted) {
        tile = tile.with_icon(icon);
    }
    OverviewTile {
        open: WindowOutcome::Agent(AgentRequest::ShowTerminal(terminal)),
        place: None,
        section: Section::Tmux,
        tile,
        words: format!("{host} {FILTER_TMUX}").to_lowercase(),
    }
}

/// A tile's title: its `name`, then its `project` muted, when known.
fn project_title(name: &str, project: &str) -> StyledText {
    let title = StyledText::plain(name, ThemeToken::Foreground.into());
    match project.is_empty() {
        true => title,
        false => title.with(Span::new(
            format!("{PROJECT_SEPARATOR}{project}"),
            ThemeToken::Muted.into(),
        )),
    }
}

/// `tile` with `pane:tab` at its title's end when the tab sits in the main
/// area, as the bottom panel's card has it, read beside the name it goes to.
fn with_place(tile: Tile, place: Option<TabPlace>) -> Tile {
    match place_label(place) {
        Some(label) => tile.with_corner(label),
        None => tile,
    }
}

/// `tile` shaped as the bottom panel's card, as `about` says: titled with
/// its name then its project muted, as a gallery tile is, its `pane:tab` at
/// the title's end, what it is doing under it (its folder when that says
/// nothing new), and its folder and its place in words in its tooltip.
fn as_card(mut tile: OverviewTile, about: &Card<'_>) -> OverviewTile {
    let card = &mut tile.tile;
    card.title = project_title(about.name, about.project);
    let line = match about.doing.is_empty() || about.doing == about.name {
        true => about.folder,
        false => about.doing,
    };
    card.lines = vec![RowContent::styled(StyledText::plain(
        line,
        ThemeToken::Muted.into(),
    ))];
    card.corner = place_label(tile.place);
    tile
}

/// Short `pane:tab` notation for `place`, shown at a tile's title's end.
fn place_label(place: Option<TabPlace>) -> Option<String> {
    place.map(|place| format!("{}:{}", place.pane, place.tab))
}

/// Tooltip text for a tile: its folder and, when open in the main area, its
/// pane and tab in words to explain the `pane:tab` after its title.
fn tile_tooltip(folder: &str, place: Option<TabPlace>) -> Option<String> {
    let lines: Vec<String> = [
        (!folder.is_empty()).then(|| folder.to_string()),
        place.map(|place| format!("Pane {}, tab {}", place.pane, place.tab)),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// `tile` with the symbol of `badge` at its title line's right, standing for
/// `name`; a state is never told in words on the tile.
fn with_state(tile: Tile, badge: StateBadge, name: impl Into<String>) -> Tile {
    let (symbol, color, _) = badge;
    match symbol_icon(symbol, color) {
        Some(icon) => tile.with_badge_icon(icon, name),
        None => tile,
    }
}

/// The icon of the agent `kind`: its bundled app icon in its own colors,
/// else the robot symbol in the words' color.
fn icon_of(kind: &str) -> Option<AnyIcon> {
    let icon = agent_icon_kind(kind);
    let drawn = AnyIcon::from(icons::name_for(&icon)?);
    Some(match icons::has_program_icon(kind) {
        true => drawn.colored(),
        false => drawn.tinted(ThemeToken::Foreground),
    })
}

/// The icon of a terminal tile: its bundled program icon when recognized,
/// else the terminal symbol tinted by whether a command is running.
fn terminal_tile_icon(program: Option<&str>, floating: bool, ran: Ran) -> Option<AnyIcon> {
    if let Some(program) = program.filter(|name| icons::has_program_icon(name)) {
        let name = icons::name_for(&IconKind::Program {
            name: program.to_string(),
        })?;
        return Some(AnyIcon::from(name).colored());
    }
    let color = match ran {
        Ran::Running | Ran::Waiting => ThemeToken::Foreground,
        Ran::Failed(_) | Ran::Finished | Ran::Idle => ThemeToken::Muted,
    };
    symbol_icon(terminal_symbol(floating), color)
}

/// The symbol of an open terminal: a Floating Terminal's own when `floating`.
pub(in crate::window) fn terminal_symbol(floating: bool) -> &'static str {
    match floating {
        true => FLOATING_SYMBOL,
        false => TERMINAL_SYMBOL,
    }
}

/// The bundled monochrome symbol `symbol` tinted in `color`.
fn symbol_icon(symbol: &'static str, color: ThemeToken) -> Option<AnyIcon> {
    let name = icons::name_for(&IconKind::Symbol { name: symbol })?;
    Some(AnyIcon::from(name).tinted(color))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use misty::widgets::Badge;
    use winter_base::remote::SshLogin;

    use crate::window::agents::tmux::TmuxTarget;
    use crate::window::frame::view_tree::test_support;
    use misty::TextColor;

    fn agent_tile(name: &str, project: &str, standing: Standing) -> OverviewTile {
        agent_tile_at(name, project, standing, None)
    }

    fn agent_tile_at(
        name: &str,
        project: &str,
        standing: Standing,
        place: Option<TabPlace>,
    ) -> OverviewTile {
        tile_of_agent(AgentRow {
            actions: Vec::new(),
            columns: [project.to_string(), String::new(), format!("~/{name}")],
            kind: "claude".to_string(),
            name: name.to_string(),
            open: WindowOutcome::Agent(AgentRequest::ShowTerminal(BufferId(1))),
            place,
            standing,
            unread: false,
        })
    }

    /// What the state symbol at `tile`'s title line stands for; `None` with
    /// no badge, or with one told in words, which no state may be.
    fn state_of(tile: &Tile) -> Option<&str> {
        let badge = tile.badge.as_ref()?;
        matches!(badge.mark, Badge::Icon(_)).then_some(badge.name.as_str())
    }

    /// A window with `overview` open as its gallery, drawn once by its
    /// view tree into a test window: the window, and the words drawn.
    fn gallery_app(overview: Overview) -> (App, misty::testing::TestWindow, Vec<String>) {
        let mut app = App::new();
        app.open_overlay(Overlay::Gallery(Box::new(overview)));
        let window = misty::testing::TestWindow::new(900, 600);
        let drawn = test_support::draw(&mut app, &window);
        (app, window, drawn)
    }

    /// Where the open gallery's cursor is.
    fn cursor(app: &App) -> usize {
        app.parts
            .overview()
            .map_or(usize::MAX, |overview| overview.cursor)
    }

    fn terminal_entry(task: &str, ran: Ran) -> TerminalEntry {
        TerminalEntry {
            floating: false,
            folder: Some("~/proj".to_string()),
            last: Some("cargo test".to_string()),
            place: Some(TabPlace { pane: 1, tab: 2 }),
            program: None,
            ran,
            terminal: BufferId(7),
            task: task.to_string(),
            workspace: None,
        }
    }

    #[test]
    fn test_typing_keeps_the_tiles_holding_every_word_and_back_to_the_first() {
        let mut overview = Overview::new(vec![
            agent_tile("fix-login", "winter", Standing::Working),
            agent_tile("docs", "misty", Standing::Waiting),
            agent_tile("tidy", "winter", Standing::Stopped),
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
        let working = agent_tile("a", "p", Standing::Working).tile;
        assert!(working.busy);
        assert_eq!(state_of(&working), Some("Working"));
        let stopped = agent_tile("b", "p", Standing::Stopped).tile;
        assert!(!stopped.busy);
        // Waiting on its shells, it spins in the color its tab's spinner does.
        let shells = agent_tile("c", "p", Standing::Background).tile;
        assert!(shells.busy);
        assert_eq!(Some(shells.spinner), Standing::Background.spinner());
        assert_ne!(shells.spinner, working.spinner);
        assert!(shells.calm && !working.calm, "background work turns calmly");
        assert_eq!(
            working.lines.len(),
            TILE_LINES,
            "task, a spare line, folder"
        );
        assert!(icon_of("claude").is_some() && icon_of("someone-else").is_some());
    }

    #[test]
    fn test_a_card_shows_its_name_project_place_and_task_and_tips_the_rest() {
        let entry = terminal_entry("cargo build", Ran::Running);
        let about = Card {
            doing: "make test",
            folder: "~/work",
            name: "cargo build",
            project: "winter-term",
        };
        let place = entry.place;
        let card = tile_of_terminal(entry.clone(), Some("winter-term".to_string()));
        let state = card.tile.badge.clone();
        let card = as_card(card, &about).tile;
        let title: String = card
            .title
            .spans()
            .iter()
            .map(|span| span.text.as_str())
            .collect();
        assert_eq!(
            title, "cargo build · winter-term",
            "the project beside the name"
        );
        let muted =
            |text: &str| RowContent::styled(StyledText::plain(text, ThemeToken::Muted.into()));
        assert_eq!(card.lines, [muted("make test")], "what it is doing");
        assert_eq!(card.corner, place_label(place), "its place");
        let tooltip = card.tooltip.expect("a tooltip");
        assert_eq!(
            tooltip, "~/proj\nPane 1, tab 2",
            "the project shown, not tipped"
        );
        assert_eq!(card.badge, state, "its state kept");
        assert!(card.busy);
        let shell = Card {
            doing: "bash",
            name: "bash",
            ..about
        };
        let card = as_card(tile_of_terminal(entry, None), &shell).tile;
        assert_eq!(
            card.lines,
            [muted("~/work")],
            "the folder, not the name again"
        );
    }

    #[test]
    fn test_a_terminal_s_project_follows_its_shell_in_the_title_as_an_agent_s() {
        let entry = terminal_entry("zsh", Ran::Idle);
        let tile = tile_of_terminal(entry, Some("winter-term".to_string()));
        let spans: Vec<(String, TextColor)> = tile
            .tile
            .title
            .spans()
            .iter()
            .map(|span| (span.text.clone(), span.color))
            .collect();
        assert_eq!(
            spans,
            [
                ("zsh".to_string(), ThemeToken::Foreground.into()),
                (" · winter-term".to_string(), ThemeToken::Muted.into()),
            ]
        );
        assert!(tile.words.contains("winter-term"), "found by its project");
        assert!(
            tile.tile.badge.is_none(),
            "idle: no symbol, as nothing says it"
        );
        let homeless = tile_of_terminal(terminal_entry("zsh", Ran::Idle), None);
        assert_eq!(homeless.tile.title.spans().len(), 1, "the shell alone");
    }

    #[test]
    fn test_an_agent_s_project_follows_its_name_in_the_title() {
        let title = |tile: &OverviewTile| -> Vec<(String, TextColor)> {
            let spans = tile.tile.title.spans();
            spans
                .iter()
                .map(|span| (span.text.clone(), span.color))
                .collect()
        };
        let named = agent_tile("claude", "winter-term", Standing::Working);
        assert_eq!(
            title(&named),
            [
                ("claude".to_string(), ThemeToken::Foreground.into()),
                (" · winter-term".to_string(), ThemeToken::Muted.into()),
            ],
            "the project muted after the name"
        );
        let homeless = agent_tile("claude", "", Standing::Working);
        assert_eq!(title(&homeless).len(), 1, "no project, the name alone");
        assert!(
            named.words.contains("winter-term"),
            "the filter still finds it by its project"
        );
    }

    #[test]
    fn test_every_state_badge_names_a_bundled_symbol() {
        let badges = [
            WAITING_UNSEEN,
            WAITING,
            BACKGROUND,
            WORKING,
            RUNNING,
            STOPPED,
            TERMINAL_RUNNING,
            TERMINAL_WAITING,
            TERMINAL_DONE,
            TERMINAL_FAILED,
            BACKGROUND_BADGE,
            HOST_FAILED,
        ];
        for (symbol, color, _) in badges {
            assert!(
                symbol_icon(symbol, color).is_some(),
                "{symbol:?} is bundled"
            );
        }
    }

    #[test]
    fn test_terminal_tiles_show_status_spin_while_running_and_reveal_their_tab() {
        let running = tile_of_terminal(terminal_entry("cargo build", Ran::Running), None);
        assert!(running.tile.busy);
        assert_eq!(state_of(&running.tile), Some("Running"));
        assert_eq!(
            running.open,
            WindowOutcome::Agent(AgentRequest::ShowTerminal(BufferId(7)))
        );
        assert_eq!(running.tile.lines.len(), TILE_LINES);
        assert!(running.tile.icon.is_some());

        let failed = tile_of_terminal(terminal_entry("zsh", Ran::Failed(1)), None);
        assert!(!failed.tile.busy);
        assert_eq!(state_of(&failed.tile), Some("Exited with code 1"));

        let waiting = tile_of_terminal(terminal_entry("sudo apt update", Ran::Waiting), None);
        assert!(!waiting.tile.busy);
        assert_eq!(state_of(&waiting.tile), Some("Waiting for password"));
    }

    /// Regression: the gallery listed an agent that had set no title since
    /// a reload among the terminals, while the Sessions view had it as an
    /// agent.
    #[cfg(target_os = "linux")]
    #[test]
    fn test_the_sessions_gallery_takes_in_an_agent_nothing_has_said_of_yet() {
        use std::time::{Duration, Instant};

        use winter_pty::CommandBuilder;
        use winter_terminal::session::Terminal;

        use crate::config::AgentKind;
        use crate::window::test_support::app_pane_and_id;

        let (mut app, _) = app_pane_and_id();
        app.config.agents.agents = vec![AgentKind {
            command: "sleep".to_string(),
            name: "sleep".to_string(),
            resume: None,
        }];
        let mut shell = CommandBuilder::new("bash");
        shell.args(["--norc", "--noprofile", "-i"]);
        let mut terminal =
            Terminal::with_command(40, 10, shell, 1000).expect("test terminal spawn");
        terminal.write(b"sleep 30\n");
        let tab = app.alloc_tab_id();
        app.open_tabs.insert_terminal(tab, terminal);
        let tab_buffer = app.open_tabs.buffer_of(&tab).expect("a terminal");
        let deadline = Instant::now() + Duration::from_secs(5);
        let running = || {
            app.open_tabs
                .terminal(&tab)
                .is_some_and(|terminal| terminal.title_facts().programs.contains(&"sleep".into()))
        };
        while !running() {
            assert!(Instant::now() < deadline, "the agent never started");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            app.tabs.agents.of(tab_buffer),
            None,
            "nothing has said of it"
        );

        app.show_overview(Overviewed {
            agents: Vec::new(),
            sessions: Vec::new(),
            tmux: Vec::new(),
        });

        assert!(
            app.tabs.agents.of(tab_buffer).is_some(),
            "taken in as an agent"
        );
        assert!(
            app.terminal_entries()
                .iter()
                .all(|entry| entry.terminal != tab_buffer),
            "not among the terminals"
        );
    }

    #[test]
    fn test_background_mux_sessions_appear_as_attachable_filterable_tiles() {
        let mut overview = Overview::new(vec![
            agent_tile("fix-login", "winter", Standing::Waiting),
            tile_of_background(BackgroundEntry {
                command: "npm run dev".to_string(),
                name: "dev-server".to_string(),
            }),
        ]);
        overview.set_query("mux dev".to_string());
        assert_eq!(overview.shown, [1]);
        assert_eq!(
            overview.outcome(0),
            Some(WindowOutcome::Agent(AgentRequest::AttachSession(
                "dev-server".to_string()
            )))
        );
        let tile = overview.tile(0);
        assert_eq!(state_of(&tile), Some("Background"));
        assert_eq!(tile.lines.len(), TILE_LINES);
    }

    #[test]
    fn test_a_host_s_tmux_sessions_join_the_open_gallery_under_the_cursor() {
        let session = |id: &str, name: &str| TmuxEntry {
            clients: 0,
            target: TmuxTarget {
                id: id.to_string(),
                name: name.to_string(),
                server: TmuxServer::Ssh(SshLogin {
                    destination: "me@box".to_string(),
                    dir: None,
                    host: "box".to_string(),
                    options: Vec::new(),
                }),
            },
            windows: 2,
        };
        let answer = |said| TmuxAnswer {
            from: BufferId(1),
            login: SshLogin {
                destination: "me@box".to_string(),
                dir: None,
                host: "box".to_string(),
                options: Vec::new(),
            },
            said,
        };
        let (mut app, ..) = gallery_app(Overview::new(vec![
            agent_tile("fix-login", "winter", Standing::Working),
            agent_tile("docs", "misty", Standing::Waiting),
        ]));
        app.parts.overview_mut().expect("open").cursor = 1;
        let both = vec![session("$0", "work"), session("$1", "logs")];
        app.add_tmux_tiles(answer(Ok(both.clone())));
        app.add_tmux_tiles(answer(Ok(both)));
        app.add_tmux_tiles(answer(Err("needs a key".to_string())));
        let overview = app.parts.overview_mut().expect("open");
        assert_eq!(overview.tile_count(), 5, "a second answer adds nothing");
        assert_eq!(overview.cursor, 1, "where it was");
        assert_eq!(overview.section_before(2), Some(SECTION_TMUX));
        assert_eq!(
            overview.outcome(4),
            Some(WindowOutcome::Agent(AgentRequest::ShowTerminal(BufferId(
                1
            )))),
            "a host that did not say leads to its terminal"
        );
        overview.set_query("box logs".to_string());
        assert_eq!(
            overview.outcome(0),
            Some(WindowOutcome::Agent(AgentRequest::AttachTmux(
                session("$1", "logs").target
            )))
        );
        app.dismiss_overlay();
        app.add_tmux_tiles(answer(Ok(vec![session("$2", "late")])));
        assert!(
            app.parts.overview().is_none(),
            "a late answer opens nothing"
        );
    }

    #[test]
    fn test_gallery_navigation_keys_move_across_agent_tiles() {
        let tiles: Vec<OverviewTile> = (0..6)
            .map(|i| agent_tile(&format!("agent-{i}"), "winter", Standing::Working))
            .collect();
        let (mut app, mut window, _) = gallery_app(Overview::new(tiles));
        let mut step = |spec: &str, at: usize, why: &str| {
            test_support::press(&mut app, &mut window, &[spec]);
            assert_eq!(cursor(&app), at, "{why}");
        };
        step("<right>", 1, "Right moves to next column");
        step("<left>", 0, "Left moves back");
        step("<tab>", 1, "Tab steps forward");
        step("S-<tab>", 0, "Shift+Tab steps back");
        step("M-l", 1, "M-l moves right");
        step("M-h", 0, "M-h moves left");
        step("C-f", 1, "C-f moves right");
        step("C-b", 0, "C-b moves left");
        test_support::press(&mut app, &mut window, &["C-n"]);
        assert!(cursor(&app) > 0, "C-n moves down a row: {}", cursor(&app));
        test_support::press(&mut app, &mut window, &["C-p"]);
        assert_eq!(cursor(&app), 0, "C-p moves back up");
    }

    #[test]
    fn test_typing_into_the_tree_s_gallery_filters_it_and_esc_puts_it_away() {
        let tiles = vec![
            agent_tile("fix-login", "winter", Standing::Working),
            agent_tile("docs", "misty", Standing::Waiting),
        ];
        let (mut app, mut window, drawn) = gallery_app(Overview::new(tiles));
        assert!(drawn.iter().any(|text| text.contains("docs")), "{drawn:?}");
        test_support::type_text(&mut app, &mut window, "misty");
        let shown = app.parts.overview().map(|overview| overview.shown.clone());
        assert_eq!(shown, Some(vec![1]), "only docs is misty's");
        assert!(
            test_support::press(&mut app, &mut window, &["C-S-t"]),
            "no chord gets past the gallery"
        );
        test_support::press(&mut app, &mut window, &["<esc>"]);
        assert!(app.parts.overview().is_none(), "Esc puts it away");
    }

    #[test]
    fn test_floating_terminals_tile_in_their_own_section_after_the_terminals() {
        let mut floating = terminal_entry("make install", Ran::Failed(2));
        floating.floating = true;
        floating.place = None;
        let tiles = vec![
            tile_of_background(BackgroundEntry {
                command: "npm run dev".to_string(),
                name: "dev-server".to_string(),
            }),
            tile_of_terminal(floating, None),
            tile_of_terminal(terminal_entry("cargo build", Ran::Running), None),
        ];
        let mut overview = Overview::new(tiles);
        assert_eq!(overview.section_before(0), Some(SECTION_TERMINALS));
        assert_eq!(overview.section_before(1), Some(SECTION_FLOATING));
        assert_eq!(overview.section_before(2), Some(SECTION_BACKGROUND));
        overview.set_query("floating".to_string());
        assert_eq!(overview.shown.len(), 1, "only the Floating Terminal");
    }

    #[test]
    fn test_sessions_gallery_groups_tiles_into_sections_and_steps_across_them() {
        let tiles = vec![
            agent_tile("fix-login", "winter", Standing::Working),
            tile_of_terminal(terminal_entry("cargo build", Ran::Running), None),
            tile_of_background(BackgroundEntry {
                command: "npm run dev".to_string(),
                name: "dev-server".to_string(),
            }),
        ];
        let overview = Overview::new(tiles);
        assert_eq!(overview.section_before(0), Some(SECTION_AGENTS));
        assert_eq!(overview.section_before(1), Some(SECTION_TERMINALS));
        assert_eq!(overview.section_before(2), Some(SECTION_BACKGROUND));

        let (mut app, mut window, drawn) = gallery_app(overview);
        let text = drawn.join("\n");
        for heading in [SECTION_AGENTS, SECTION_TERMINALS, SECTION_BACKGROUND] {
            assert!(text.contains(heading), "{heading:?} in {text:?}");
        }

        test_support::press(&mut app, &mut window, &["<down>"]);
        assert_eq!(cursor(&app), 1, "Down steps from Agents to Terminals");
        test_support::press(&mut app, &mut window, &["<down>"]);
        assert_eq!(cursor(&app), 2, "Down steps from Terminals to Background");
    }

    #[test]
    fn test_gallery_sorts_tiles_by_pane_and_tab_position_with_unplaced_after() {
        let place = |pane, tab| Some(TabPlace { pane, tab });
        let term = |task: &str, at: Option<TabPlace>| {
            let mut entry = terminal_entry(task, Ran::Idle);
            entry.place = at;
            tile_of_terminal(entry, None)
        };
        let tiles = vec![
            agent_tile_at("stopped", "winter", Standing::Stopped, None),
            agent_tile_at("p2-t1", "winter", Standing::Working, place(2, 1)),
            agent_tile_at("p1-t2", "winter", Standing::Waiting, place(1, 2)),
            agent_tile_at("p1-t1", "winter", Standing::Running, place(1, 1)),
            term("buried", None),
            term("t2-1", place(2, 1)),
            term("t1-1", place(1, 1)),
            tile_of_background(BackgroundEntry {
                command: "npm run dev".to_string(),
                name: "dev-server".to_string(),
            }),
        ];
        let overview = Overview::new(tiles);
        // Each tile by its name, the title's first span, an agent's project
        // after it left out.
        let titles: Vec<String> = (0..overview.tile_count())
            .map(|i| {
                let tile = overview.tile(i);
                tile.title
                    .spans()
                    .first()
                    .map(|span| span.text.clone())
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(
            titles,
            [
                "p1-t1",
                "p1-t2",
                "p2-t1",
                "stopped",
                "t1-1",
                "t2-1",
                "buried",
                "dev-server",
            ]
        );
    }

    #[test]
    fn test_tiles_show_pane_tab_at_the_title_s_end_and_explain_it_in_tooltip() {
        let placed_agent = agent_tile_at(
            "fix-login",
            "winter",
            Standing::Working,
            Some(TabPlace { pane: 2, tab: 3 }),
        );
        assert_eq!(
            placed_agent.tile.tooltip.as_deref(),
            Some("~/fix-login\nPane 2, tab 3")
        );
        assert_eq!(
            placed_agent.tile.corner.as_deref(),
            Some("2:3"),
            "in the title row"
        );
        let unplaced_agent = agent_tile("stopped", "winter", Standing::Stopped);
        assert_eq!(unplaced_agent.tile.tooltip.as_deref(), Some("~/stopped"));
        assert_eq!(
            unplaced_agent.tile.corner, None,
            "no place, nothing at the end"
        );

        let placed_terminal = tile_of_terminal(terminal_entry("cargo build", Ran::Running), None);
        assert_eq!(
            placed_terminal.tile.tooltip.as_deref(),
            Some("~/proj\nPane 1, tab 2")
        );

        let overview = Overview::new(vec![placed_agent, unplaced_agent, placed_terminal]);
        let (_, _, drawn) = gallery_app(overview);
        let text = drawn.join("\n");
        assert!(text.contains("2:3"), "agent pane:tab drawn in {text:?}");
        assert!(text.contains("1:2"), "terminal pane:tab drawn in {text:?}");
    }
}
