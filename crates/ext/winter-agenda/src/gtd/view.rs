//! Interactive GTD view rendered inside a Winter tab: the tasks as the GTD
//! lists, one at a time, or as a board of the states they go through.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use winter_ext_api::{
    HeaderItem, Host, Line, PickItem, Styled, Tone, View, ViewHeader, ViewKey, ask_date, pick,
};

use super::board::{self, BoardCursor, COLUMNS};
use super::capture::choose_project;
use super::model::{GtdKeyword, GtdList, GtdPriority, GtdTask};
use super::page::{ListPage, PageIcon, badge, marked, span};
use super::selection::{SelectionState, list_keys, render_separator, render_tabs};
use super::store::GtdStore;

// ========================================================================
// Constants
// ========================================================================

/// The lists, each with the action a click on its tab runs, showing it.
const ALL_LISTS: [(GtdList, &str); 6] = [
    (GtdList::Inbox, "list_inbox"),
    (GtdList::NextActions, "list_next_actions"),
    (GtdList::Projects, "list_projects"),
    (GtdList::WaitingFor, "list_waiting_for"),
    (GtdList::SomedayMaybe, "list_someday_maybe"),
    (GtdList::Archive, "list_archive"),
];

/// Rows above the first task: the title, the lists, and a rule.
const HEADER_ROWS: usize = 3;

/// Sets the header's project control apart from its layouts.
const GROUP_SEPARATOR: &str = "\u{2502}";

/// What the project control and the project picker call every project.
const ALL_PROJECTS: &str = "All Projects";

/// What the picker of projects to show is headed by.
const PROJECT_PICKER_TITLE: &str = "Show a Project";

/// What a column with no cards says.
const NO_CARDS: &str = "None";

/// The keys switching the layout and choosing the project.
const LAYOUT_KEY: &str = "b";
const PROJECT_KEY: &str = "p";

/// The key setting the selected task's due date, and what its picker asks.
const DUE_KEY: &str = "t";
const DUE_TITLE: &str = "Due date";

// ========================================================================
// Data Structures
// ========================================================================

/// How the view lays the tasks out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Layout {
    /// A column for each state, every open task a card in one.
    Board,
    /// One GTD list at a time, chosen by the tabs.
    List,
}

pub struct GtdView {
    active_list_index: usize,
    board: BoardCursor,
    layout: Layout,
    /// The project whose tasks are shown, `None` for every task's: set
    /// from a picker, which reaches the view only through this.
    project: Arc<Mutex<Option<String>>>,
    /// Whether the tasks are to be read again before the view is next
    /// drawn: at first, and after a task is moved from a picker, which
    /// reaches the view only through this.
    stale: Arc<AtomicBool>,
    selection: SelectionState,
    store: GtdStore,
    tasks: Vec<GtdTask>,
}

// ========================================================================
// GtdView
// ========================================================================

impl GtdView {
    /// The keys the view answers, each an action it does.
    pub fn keys() -> Vec<ViewKey> {
        let mut keys = list_keys("Open the task");
        keys.extend([
            ViewKey::new("next_list", "Next list or column", &["l", "<right>", "TAB"]),
            ViewKey::new(
                "previous_list",
                "Previous list or column",
                &["h", "<left>", "S-TAB"],
            ),
            ViewKey::new("toggle", "Mark done or not", &["SPC"]),
            ViewKey::new("move", "Move to a project", &["m"]),
            ViewKey::new("set_due", "Set the due date", &[DUE_KEY]),
            ViewKey::new("move_on", "Move to the next column", &["L"]),
            ViewKey::new("move_back", "Move to the previous column", &["H"]),
            ViewKey::new("toggle_board", "Show as a board or a list", &[LAYOUT_KEY]),
            ViewKey::new("show_board", "Show as a board", &[]),
            ViewKey::new("show_list", "Show as a list", &[]),
            ViewKey::new("choose_project", "Show one project", &[PROJECT_KEY]),
        ]);
        // What a click on a list's tab or a column's title runs.
        keys.extend(
            ALL_LISTS
                .iter()
                .map(|(list, action)| ViewKey::new(action, &format!("Show {}", list.title()), &[])),
        );
        keys.extend(
            COLUMNS
                .iter()
                .map(|(title, _, action)| ViewKey::new(action, &format!("Go to {title}"), &[])),
        );
        keys.extend(crate::places::keys());
        keys
    }

    /// A view of the tasks under `gtd_dir`, read once it is first drawn.
    pub fn new(gtd_dir: PathBuf) -> Self {
        Self {
            active_list_index: 0,
            board: BoardCursor::default(),
            layout: Layout::List,
            project: Arc::new(Mutex::new(None)),
            stale: Arc::new(AtomicBool::new(true)),
            selection: SelectionState::new(),
            store: GtdStore::new(gtd_dir),
            tasks: Vec::new(),
        }
    }

    /// Read the tasks, the first time the view is drawn and after a move.
    fn load(&mut self) {
        if self.stale.swap(false, Ordering::Relaxed) {
            self.reload();
        }
    }

    fn active_list(&self) -> GtdList {
        ALL_LISTS[self.active_list_index].0
    }

    /// The project shown, if one is.
    fn project(&self) -> Option<String> {
        self.project.lock().ok().and_then(|project| project.clone())
    }

    /// The tasks of the list shown, in the project shown; the Projects
    /// list's sorted by project, each project's in their files' order.
    fn current_tasks(&self) -> Vec<&GtdTask> {
        let project = self.project();
        let mut tasks = self.store.tasks_for_list(&self.tasks, self.active_list());
        tasks.retain(|task| in_project(task, project.as_deref()));
        if self.by_project() {
            tasks.sort_by(|a, b| a.project.cmp(&b.project));
        }
        tasks
    }

    /// Whether the list shown is grouped by project: the Projects list,
    /// while every project is shown.
    fn by_project(&self) -> bool {
        self.active_list() == GtdList::Projects && self.project().is_none()
    }

    /// The board's columns: every task not archived, in the project shown.
    fn board_columns(&self) -> [Vec<&GtdTask>; COLUMNS.len()] {
        let project = self.project();
        let tasks: Vec<&GtdTask> = self
            .tasks
            .iter()
            .filter(|task| !self.store.is_archived(task) && in_project(task, project.as_deref()))
            .collect();
        board::columns(&tasks)
    }

    /// The task the cursor is on, in either layout.
    fn selected_task(&self) -> Option<&GtdTask> {
        match self.layout {
            Layout::Board => self.board_columns()[self.board.column]
                .get(self.board.row())
                .copied(),
            Layout::List => self.current_tasks().get(self.selection.selected).copied(),
        }
    }

    fn reload(&mut self) {
        self.stale.store(false, Ordering::Relaxed);
        self.tasks = self.store.load_all_tasks();
        let total = self.current_tasks().len();
        self.selection.clamp(total);
        let counts = self.board_columns().map(|column| column.len());
        self.board.clamp(counts);
    }

    fn next_list(&mut self) {
        self.active_list_index = (self.active_list_index + 1) % ALL_LISTS.len();
        self.selection.move_first();
    }

    fn prev_list(&mut self) {
        if self.active_list_index == 0 {
            self.active_list_index = ALL_LISTS.len() - 1;
        } else {
            self.active_list_index -= 1;
        }
        self.selection.move_first();
    }

    /// Ask which project the selected task goes to, then move it there:
    /// how a task captured to the inbox is filed during a review.
    fn move_selected(&mut self, host: &mut dyn Host) {
        let Some(task) = self.selected_task().cloned() else {
            return;
        };
        let store = GtdStore::new(self.store.base_dir().to_path_buf());
        let stale = Arc::clone(&self.stale);
        choose_project(
            host,
            self.store.base_dir(),
            move |host, project, file| match store.move_task(&task, &file) {
                Ok(()) => {
                    stale.store(true, Ordering::Relaxed);
                    host.notify(&format!("Moved to {project}: {}", task.title));
                }
                Err(err) => {
                    stale.store(true, Ordering::Relaxed);
                    host.notify(&format!("Failed to move the task: {err}"));
                }
            },
        );
    }

    /// Ask in Winter's date picker for the selected task's due date, on the
    /// one it has, then write it under the task, or take it away when none
    /// is chosen.
    fn set_due_selected(&mut self, host: &mut dyn Host) {
        let Some(task) = self.selected_task().cloned() else {
            return;
        };
        let store = GtdStore::new(self.store.base_dir().to_path_buf());
        let stale = Arc::clone(&self.stale);
        let due = task.due.clone();
        ask_date(
            host,
            DUE_TITLE,
            due.as_deref(),
            move |host, day| match store.set_due(&task, day.as_deref()) {
                Ok(()) => {
                    stale.store(true, Ordering::Relaxed);
                    let said = match &day {
                        Some(day) => format!("Due {day}: {}", task.title),
                        None => format!("No due date: {}", task.title),
                    };
                    host.notify(&said);
                }
                Err(err) => {
                    stale.store(true, Ordering::Relaxed);
                    host.notify(&format!("Failed to set the due date: {err}"));
                }
            },
        );
    }

    /// Move the selected task `step` columns on, giving it that column's
    /// keyword; on the board, the cursor follows its card.
    fn move_state(&mut self, host: &mut dyn Host, step: isize) {
        let Some(task) = self.selected_task().cloned() else {
            return;
        };
        let Some(keyword) = board::moved(task.keyword, step) else {
            return;
        };
        if let Err(err) = self.store.set_keyword(&task, keyword) {
            host.notify(&format!("Failed to move the task: {err}"));
            self.reload();
            return;
        }
        self.reload();
        if self.layout == Layout::Board {
            let column = board::column_of(keyword);
            let cards = &self.board_columns()[column];
            let same =
                |card: &&GtdTask| card.file_path == task.file_path && card.title == task.title;
            // By its line first, as titles repeat; by its title alone where
            // the file changed since and its line moved.
            let row = cards
                .iter()
                .position(|card| same(card) && card.line_number == task.line_number)
                .or_else(|| cards.iter().position(same));
            self.board.column = column;
            self.board.rows[column] = row.unwrap_or_default();
        }
    }

    /// Ask which project to show, of those the tasks name, or every one.
    fn choose_shown_project(&mut self, host: &mut dyn Host) {
        let names: BTreeSet<&str> = self
            .tasks
            .iter()
            .filter(|task| !self.store.is_archived(task))
            .filter_map(|task| task.project.as_deref())
            .collect();
        let choices = std::iter::once((PickItem::new(ALL_PROJECTS), None))
            .chain(
                names
                    .into_iter()
                    .map(|name| (PickItem::new(name), Some(name.to_string()))),
            )
            .collect();
        let project = Arc::clone(&self.project);
        let stale = Arc::clone(&self.stale);
        pick(host, PROJECT_PICKER_TITLE, choices, move |_, chosen| {
            if let Ok(mut shown) = project.lock() {
                *shown = chosen;
            }
            stale.store(true, Ordering::Relaxed);
        });
    }

    /// The lines of the list shown.
    fn render_list(&mut self, rows: usize, columns: usize) -> Vec<Line> {
        let mut lines = Vec::new();
        let tabs: Vec<(&str, bool)> = ALL_LISTS
            .iter()
            .enumerate()
            .map(|(i, (l, _))| (l.title(), i == self.active_list_index))
            .collect();
        lines.push(render_tabs(&tabs));
        lines.push(render_separator(columns));

        let visible_task_rows = rows.saturating_sub(HEADER_ROWS).max(1);
        self.selection.fit(visible_task_rows);
        let current = self.current_tasks();
        if current.is_empty() {
            lines.push(vec![Styled::new(Tone::Dim, "   No tasks in this list.")]);
            return lines;
        }
        let start = self.selection.scroll;
        let end = (start + visible_task_rows).min(current.len());
        for (idx, task) in current[start..end].iter().enumerate() {
            lines.push(task_line(task, start + idx == self.selection.selected));
        }
        lines
    }

    /// The lines of the board: each column's title, then its cards.
    fn render_board(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        for (at, cards) in self.board_columns().iter().enumerate() {
            let on = at == self.board.column;
            let tone = if on { Tone::Accent } else { Tone::Heading };
            let title = format!(" {} ({})", COLUMNS[at].0, cards.len());
            lines.push(vec![Styled::new(tone, title)]);
            for (row, card) in cards.iter().enumerate() {
                lines.push(task_line(card, on && row == self.board.row()));
            }
        }
        lines
    }
}

// ========================================================================
// View Implementation
// ========================================================================

impl View for GtdView {
    fn render(&mut self, rows: usize, columns: usize) -> Vec<Line> {
        self.load();
        let mut lines = vec![vec![
            Styled::new(Tone::Heading, " GTD Tasks "),
            Styled::new(Tone::Dim, format!("({} total tasks)", self.tasks.len())),
        ]];
        lines.extend(match self.layout {
            Layout::Board => self.render_board(),
            Layout::List => self.render_list(rows, columns),
        });
        lines
    }

    fn page(&mut self) -> Option<String> {
        self.load();
        if self.layout == Layout::Board {
            let columns: Vec<(&str, &str, Vec<&GtdTask>)> = COLUMNS
                .iter()
                .zip(self.board_columns())
                .map(|((title, _, action), cards)| (*title, *action, cards))
                .collect();
            let cursor = (self.board.column, self.board.row());
            // A project shown names every card's; it is said once, in the header.
            let named = self.project().is_none();
            return Some(super::page::board(&columns, cursor, NO_CARDS, |task| {
                card_html(task, named)
            }));
        }
        let tabs: Vec<(&str, bool, &str)> = ALL_LISTS
            .iter()
            .enumerate()
            .map(|(i, (list, action))| (list.title(), i == self.active_list_index, *action))
            .collect();
        let current = self.current_tasks();
        let selected = self.selection.selected;
        // Grouped, a row's project is said once, in its group's heading.
        let grouped = self.by_project();
        let page = ListPage::new().tabs(&tabs).grouped_rows(
            &current,
            selected,
            "No tasks in this list.",
            |task| task.project.as_deref().filter(|_| grouped),
            |task| task_html(task, !grouped),
        );
        Some(page.finish())
    }

    fn header(&mut self) -> Option<ViewHeader> {
        let count = HeaderItem::label(format!("{} tasks", self.tasks.len()), Tone::Dim);
        let project = self.project();
        let controls = vec![
            HeaderItem::button(
                project.as_deref().unwrap_or(ALL_PROJECTS),
                "choose_project",
                format!("Show a Project ({PROJECT_KEY})"),
            ),
            HeaderItem::label(GROUP_SEPARATOR, Tone::Dim),
            HeaderItem::choice(
                "List",
                self.layout == Layout::List,
                "show_list",
                format!("List ({LAYOUT_KEY})"),
            ),
            HeaderItem::choice(
                "Board",
                self.layout == Layout::Board,
                "show_board",
                format!("Board ({LAYOUT_KEY})"),
            ),
        ];
        let path = crate::places::path(crate::places::GTD_VIEW);
        Some(ViewHeader::new(path, vec![count], controls))
    }

    fn on_action(&mut self, host: &mut dyn Host, action: &str) {
        if crate::places::go(host, action) {
            return;
        }
        if let Some(at) = ALL_LISTS.iter().position(|(_, shows)| *shows == action) {
            self.active_list_index = at;
            self.selection.move_first();
            return;
        }
        if let Some(at) = COLUMNS.iter().position(|(_, _, goes)| *goes == action) {
            self.board.column = at;
            return;
        }
        let board = self.layout == Layout::Board;
        match action {
            "down" if board => {
                let count = self.board_columns()[self.board.column].len();
                self.board.step_row(1, count);
            }
            "up" if board => self.board.step_row(-1, 0),
            "next_list" if board => self.board.step_column(1),
            "previous_list" if board => self.board.step_column(-1),
            "down" => {
                let count = self.current_tasks().len();
                self.selection.move_down(count);
            }
            "up" => self.selection.move_up(),
            "next_list" => self.next_list(),
            "previous_list" => self.prev_list(),
            "toggle" => {
                if let Some(task) = self.selected_task() {
                    if let Err(err) = self.store.toggle_task_done(task) {
                        host.notify(&format!("Failed to toggle task: {err}"));
                    }
                    self.reload();
                }
            }
            "open" => {
                if let Some(task) = self.selected_task() {
                    host.open_file(&task.file_path, Some(task.line_number));
                }
            }
            "reload" => {
                self.reload();
                host.notify("Tasks read again");
            }
            "move" => self.move_selected(host),
            "set_due" => self.set_due_selected(host),
            "move_on" => self.move_state(host, 1),
            "move_back" => self.move_state(host, -1),
            "toggle_board" => {
                self.layout = if board { Layout::List } else { Layout::Board };
            }
            "show_board" => self.layout = Layout::Board,
            "show_list" => self.layout = Layout::List,
            "choose_project" => self.choose_shown_project(host),
            _ => {}
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether `task` is in `project`, any task being in `None`.
fn in_project(task: &GtdTask, project: Option<&str>) -> bool {
    project.is_none_or(|project| task.project.as_deref() == Some(project))
}

/// `task` as a line of the view's lines, pointed at when `selected`.
fn task_line(task: &GtdTask, selected: bool) -> Line {
    let pointer = if selected { " ▶ " } else { "   " };
    let check = if task.checked { "[✓] " } else { "[ ] " };
    let text = if task.checked {
        Tone::Dim
    } else {
        Tone::Normal
    };
    let keyword_tone = match task.keyword {
        GtdKeyword::Next => Tone::Accent,
        GtdKeyword::Todo => Tone::Normal,
        GtdKeyword::Waiting => Tone::Warning,
        GtdKeyword::Someday | GtdKeyword::Done | GtdKeyword::Cancelled => Tone::Dim,
    };

    let mut line = vec![
        Styled::new(if selected { Tone::Accent } else { Tone::Normal }, pointer),
        Styled::new(text, check),
        Styled::new(keyword_tone, format!("{:7} ", task.keyword.as_str())),
    ];
    if let Some(priority) = task.priority {
        let tone = match priority {
            GtdPriority::A => Tone::Error,
            GtdPriority::B => Tone::Warning,
            GtdPriority::C => Tone::Info,
        };
        line.push(Styled::new(tone, format!("[#{}] ", priority.as_str())));
    }
    line.push(Styled::new(text, task.title.clone()));
    for ctx in &task.contexts {
        line.push(Styled::new(Tone::Dim, format!(" @{ctx}")));
    }
    if let Some(ref proj) = task.project {
        line.push(Styled::new(Tone::Info, format!(" +{proj}")));
    }
    if let Some(ref due) = task.due {
        line.push(Styled::new(Tone::Warning, format!(" ⚑ due:{due}")));
    }
    if !task.subtasks.is_empty() {
        let done_subs = task.subtasks.iter().filter(|s| s.checked).count();
        line.push(Styled::new(
            Tone::Dim,
            format!(" [{}/{}]", done_subs, task.subtasks.len()),
        ));
    }
    line
}

/// `task` as the inside of a card of the board: its title, then what
/// else it says, small, its project only when `named`. The column says its
/// state, so a card names it only to tell a cancelled task from a done one.
fn card_html(task: &GtdTask, named: bool) -> String {
    let mut title = String::from("<div class=\"title\">");
    if task.keyword == GtdKeyword::Cancelled {
        title.push_str(&marked("muted", PageIcon::Cancelled, ""));
    }
    if let Some(priority) = task.priority {
        let class = match priority {
            GtdPriority::A => "error",
            GtdPriority::B => "warning",
            GtdPriority::C => "info",
        };
        title.push_str(&badge(class, &format!("#{}", priority.as_str())));
    }
    let class = if task.checked { "main done" } else { "main" };
    title.push_str(&span(class, &task.title));
    title.push_str("</div>");

    let mut meta = Vec::new();
    if let Some(project) = task.project.as_ref().filter(|_| named) {
        meta.push(span("info", &format!("+{project}")));
    }
    for context in &task.contexts {
        meta.push(span("muted", &format!("@{context}")));
    }
    if let Some(due) = &task.due {
        meta.push(marked("warning", PageIcon::Due, due));
    }
    if !task.subtasks.is_empty() {
        let done = task.subtasks.iter().filter(|sub| sub.checked).count();
        let count = format!("{done}/{}", task.subtasks.len());
        meta.push(marked("muted", PageIcon::Checked, &count));
    }
    if !meta.is_empty() {
        title.push_str("<div class=\"meta\">");
        title.push_str(&meta.concat());
        title.push_str("</div>");
    }
    title
}

/// `task` as the inside of a row of the view's list, its project only when
/// `named`.
fn task_html(task: &GtdTask, named: bool) -> String {
    let check = match task.checked {
        true => PageIcon::Checked,
        false => PageIcon::Unchecked,
    };
    let mut row = marked("muted", check, "");
    let keyword = match task.keyword {
        GtdKeyword::Next => "accent",
        GtdKeyword::Todo => "",
        GtdKeyword::Waiting => "warning",
        GtdKeyword::Done => "success",
        GtdKeyword::Someday | GtdKeyword::Cancelled => "muted",
    };
    row.push_str(&badge(keyword, task.keyword.as_str()));
    if let Some(priority) = task.priority {
        let class = match priority {
            GtdPriority::A => "error",
            GtdPriority::B => "warning",
            GtdPriority::C => "info",
        };
        row.push_str(&badge(class, &format!("#{}", priority.as_str())));
    }
    let title = if task.checked { "main done" } else { "main" };
    row.push_str(&span(title, &task.title));
    for context in &task.contexts {
        row.push_str(&span("muted", &format!("@{context}")));
    }
    if let Some(project) = task.project.as_ref().filter(|_| named) {
        row.push_str(&span("info", &format!("+{project}")));
    }
    if let Some(due) = &task.due {
        row.push_str(&marked("warning", PageIcon::Due, due));
    }
    if !task.subtasks.is_empty() {
        let done = task.subtasks.iter().filter(|sub| sub.checked).count();
        row.push_str(&span("muted", &format!("{done}/{}", task.subtasks.len())));
    }
    row
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use winter_ext_api::testing::Recorder;

    use super::*;

    /// A GTD folder named `name` under the system's temporary folder: an
    /// open task in a project, one in the next actions, and one archived.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gtd-board-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Archive")).expect("create the folder");
        fs::write(
            dir.join("NextActions.md"),
            "- [ ] TODO Write it +app\n- [ ] NEXT Ship it\n",
        )
        .expect("write the next actions");
        fs::write(dir.join("Archive").join("Old.md"), "- [x] DONE Gone\n")
            .expect("write the archive");
        dir
    }

    fn line(dir: &Path, at: usize) -> String {
        let content = fs::read_to_string(dir.join("NextActions.md")).expect("read the tasks");
        content.lines().nth(at).unwrap_or_default().to_string()
    }

    fn board_view(dir: &Path) -> GtdView {
        let mut view = GtdView::new(dir.to_path_buf());
        view.on_action(&mut Recorder::default(), "toggle_board");
        view.load();
        view
    }

    #[test]
    fn test_the_board_shows_every_open_task_in_its_column_and_none_archived() {
        let dir = folder("columns");
        let mut view = board_view(&dir);
        let columns = view.board_columns();
        let titles: Vec<Vec<&str>> = columns
            .iter()
            .map(|cards| cards.iter().map(|card| card.title.as_str()).collect())
            .collect();
        assert_eq!(titles[1], ["Write it"]);
        assert_eq!(titles[2], ["Ship it"]);
        let page = view.page().expect("a page");
        assert!(!page.contains("Gone"), "an archived task is put away");
        assert_eq!(
            page.matches("data-current").count(),
            0,
            "the cursor's column is empty"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_moving_a_card_rewrites_its_keyword_and_the_cursor_follows_it() {
        let dir = folder("move");
        let mut view = board_view(&dir);
        let mut host = Recorder::default();
        view.on_action(&mut host, "next_list");
        view.on_action(&mut host, "move_on");
        assert_eq!(line(&dir, 0), "- [ ] NEXT Write it +app");
        assert_eq!(view.board.column, 2);
        let selected = view.selected_task().map(|task| task.title.clone());
        assert_eq!(
            selected.as_deref(),
            Some("Write it"),
            "not Ship it, above it"
        );

        view.on_action(&mut host, "move_on");
        view.on_action(&mut host, "move_on");
        assert_eq!(
            line(&dir, 0),
            "- [x] DONE Write it +app",
            "done checks its box"
        );
        view.on_action(&mut host, "move_on");
        assert_eq!(
            line(&dir, 0),
            "- [x] DONE Write it +app",
            "the board ends at Done"
        );
        view.on_action(&mut host, "move_back");
        assert_eq!(
            line(&dir, 0),
            "- [ ] WAITING Write it +app",
            "and leaving it clears it"
        );
        assert!(host.said.is_empty(), "{:?}", host.said);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_choosing_a_project_shows_only_its_tasks() {
        let dir = folder("project");
        let mut view = board_view(&dir);
        let mut host = Recorder::default().choosing("open");
        view.on_action(&mut host, "choose_project");
        let page = view.page().expect("a page");
        assert!(page.contains("Write it") && !page.contains("Ship it"));
        let header = view.header().expect("a header");
        assert_eq!(header.controls[0].text, "app");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_the_projects_list_groups_its_tasks_by_project() {
        let dir = folder("grouped");
        fs::write(
            dir.join("Inbox.md"),
            "- [ ] TODO Plan it +web\n- [ ] TODO Test it +app\n",
        )
        .expect("write the inbox");
        let mut view = GtdView::new(dir.clone());
        view.on_action(&mut Recorder::default(), "list_projects");
        view.load();
        let titles: Vec<&str> = view
            .current_tasks()
            .iter()
            .map(|t| t.title.as_str())
            .collect();
        let app = titles.iter().position(|title| *title != "Plan it");
        assert_eq!(app, Some(0), "app's tasks before web's: {titles:?}");
        assert_eq!(titles.last(), Some(&"Plan it"));
        let page = view.page().expect("a page");
        assert_eq!(page.matches("class=\"group\"").count(), 2);
        assert!(!page.contains("+app"), "the heading names the project");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_click_on_a_tab_or_a_column_s_title_goes_to_it() {
        let dir = folder("click");
        let mut view = GtdView::new(dir.clone());
        let mut host = Recorder::default();
        view.on_action(&mut host, "list_waiting_for");
        assert_eq!(
            view.active_list(),
            GtdList::WaitingFor,
            "not only the next tab"
        );
        view.on_action(&mut host, "show_board");
        view.on_action(&mut host, "column_waiting");
        assert_eq!(view.board.column, 3);
        let declared: Vec<String> = GtdView::keys().into_iter().map(|key| key.id).collect();
        for action in ALL_LISTS
            .map(|(_, action)| action)
            .into_iter()
            .chain(COLUMNS.map(|c| c.2))
        {
            assert!(
                declared.iter().any(|id| id == action),
                "{action} is declared"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_card_leaves_its_state_to_its_column_and_its_project_to_the_header() {
        let dir = folder("card");
        let mut view = board_view(&dir);
        let page = view.page().expect("a page");
        assert!(
            !page.contains(">TODO<") && !page.contains(">NEXT<"),
            "no keyword badge"
        );
        assert!(
            page.contains("+app"),
            "every project shown, so each card names its own"
        );
        view.on_action(&mut Recorder::default().choosing("open"), "choose_project");
        let page = view.page().expect("a page");
        assert!(page.contains("Write it") && !page.contains("+app"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_due_date_chosen_in_the_picker_is_written_under_the_task() {
        let dir = folder("due");
        let mut view = board_view(&dir);
        let mut host = Recorder::default().choosing_date("2026-12-08");
        view.on_action(&mut host, "next_list");
        view.on_action(&mut host, "set_due");
        assert_eq!(
            host.dates,
            [(DUE_TITLE.to_string(), None)],
            "asked, on no day yet"
        );
        assert_eq!(line(&dir, 1), "    + Due: 2026-12-08");
        let mut clearing = Recorder::default().choosing_date("");
        view.load();
        view.on_action(&mut clearing, "set_due");
        assert_eq!(
            clearing.dates[0].1.as_deref(),
            Some("2026-12-08"),
            "opened on its day"
        );
        assert_eq!(line(&dir, 1), "- [ ] NEXT Ship it", "taken away");
    }

    #[test]
    fn test_the_header_lights_the_layout_shown() {
        let dir = folder("header");
        let mut view = GtdView::new(dir.clone());
        let lit = |view: &mut GtdView| -> Vec<String> {
            let header = view.header().expect("a header");
            header
                .controls
                .into_iter()
                .filter(|control| control.chosen == Some(true))
                .map(|control| control.text)
                .collect()
        };
        assert_eq!(lit(&mut view), ["List"]);
        view.on_action(&mut Recorder::default(), "show_board");
        assert_eq!(lit(&mut view), ["Board"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
