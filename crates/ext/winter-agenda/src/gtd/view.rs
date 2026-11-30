//! Interactive GTD view rendered inside a Winter tab.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use winter_ext_api::{HeaderItem, Host, Line, Styled, Tone, View, ViewHeader, ViewKey};

use super::capture::choose_project;
use super::model::{GtdKeyword, GtdList, GtdPriority, GtdTask};
use super::page::{ListPage, badge, span};
use super::selection::{SelectionState, list_keys, render_separator, render_tabs};
use super::store::GtdStore;

// ========================================================================
// Constants
// ========================================================================

const ALL_LISTS: [GtdList; 6] = [
    GtdList::Inbox,
    GtdList::NextActions,
    GtdList::Projects,
    GtdList::WaitingFor,
    GtdList::SomedayMaybe,
    GtdList::Archive,
];

/// Rows above the first task: the title, the lists, and a rule.
const HEADER_ROWS: usize = 3;

// ========================================================================
// Data Structures
// ========================================================================

pub struct GtdView {
    active_list_index: usize,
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
            ViewKey::new("next_list", "Next list", &["l", "<right>", "TAB"]),
            ViewKey::new("previous_list", "Previous list", &["h", "<left>", "S-TAB"]),
            ViewKey::new("toggle", "Mark done or not", &["SPC"]),
            ViewKey::new("move", "Move to a project", &["m"]),
        ]);
        keys.extend(crate::places::keys());
        keys
    }

    /// A view of the tasks under `gtd_dir`, read once it is first drawn.
    pub fn new(gtd_dir: PathBuf) -> Self {
        Self {
            active_list_index: 0,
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
        ALL_LISTS[self.active_list_index]
    }

    fn current_tasks(&self) -> Vec<&GtdTask> {
        self.store.tasks_for_list(&self.tasks, self.active_list())
    }

    fn reload(&mut self) {
        self.stale.store(false, Ordering::Relaxed);
        self.tasks = self.store.load_all_tasks();
        let total = self.current_tasks().len();
        self.selection.clamp(total);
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
        let Some(task) = self
            .current_tasks()
            .get(self.selection.selected)
            .map(|task| (*task).clone())
        else {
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
                Err(err) => host.notify(&format!("Failed to move the task: {err}")),
            },
        );
    }
}

// ========================================================================
// View Implementation
// ========================================================================

impl View for GtdView {
    fn render(&mut self, rows: usize, columns: usize) -> Vec<Line> {
        self.load();
        let mut lines = Vec::new();

        // 1. Title bar
        lines.push(vec![
            Styled::new(Tone::Heading, " GTD Tasks "),
            Styled::new(Tone::Dim, format!("({} total tasks)", self.tasks.len())),
        ]);

        // 2. Tab bar
        let tabs: Vec<(&str, bool)> = ALL_LISTS
            .iter()
            .enumerate()
            .map(|(i, l)| (l.title(), i == self.active_list_index))
            .collect();
        lines.push(render_tabs(&tabs));
        lines.push(render_separator(columns));

        // 3. Task list
        let visible_task_rows = rows.saturating_sub(HEADER_ROWS).max(1);
        self.selection.fit(visible_task_rows);
        let current = self.current_tasks();

        if current.is_empty() {
            lines.push(vec![Styled::new(Tone::Dim, "   No tasks in this list.")]);
        } else {
            let start = self.selection.scroll;
            let end = (start + visible_task_rows).min(current.len());

            for (idx, task) in current[start..end].iter().enumerate() {
                let actual_index = start + idx;
                let is_selected = actual_index == self.selection.selected;
                let pointer = if is_selected { " ▶ " } else { "   " };

                let check = if task.checked { "[✓] " } else { "[ ] " };
                let keyword_str = format!("{:7} ", task.keyword.as_str());

                let mut task_line = Vec::new();
                task_line.push(Styled::new(
                    if is_selected {
                        Tone::Accent
                    } else {
                        Tone::Normal
                    },
                    pointer,
                ));
                task_line.push(Styled::new(
                    if task.checked {
                        Tone::Dim
                    } else {
                        Tone::Normal
                    },
                    check,
                ));

                let kw_tone = match task.keyword {
                    GtdKeyword::Next => Tone::Accent,
                    GtdKeyword::Todo => Tone::Normal,
                    GtdKeyword::Waiting => Tone::Warning,
                    GtdKeyword::Someday => Tone::Dim,
                    GtdKeyword::Done => Tone::Dim,
                    GtdKeyword::Cancelled => Tone::Dim,
                };
                task_line.push(Styled::new(kw_tone, keyword_str));

                if let Some(priority) = task.priority {
                    let p_str = format!("[#{}] ", priority.as_str());
                    let p_tone = match priority {
                        GtdPriority::A => Tone::Error,
                        GtdPriority::B => Tone::Warning,
                        GtdPriority::C => Tone::Info,
                    };
                    task_line.push(Styled::new(p_tone, p_str));
                }

                task_line.push(Styled::new(
                    if task.checked {
                        Tone::Dim
                    } else {
                        Tone::Normal
                    },
                    task.title.clone(),
                ));

                for ctx in &task.contexts {
                    task_line.push(Styled::new(Tone::Dim, format!(" @{ctx}")));
                }

                if let Some(ref proj) = task.project {
                    task_line.push(Styled::new(Tone::Info, format!(" +{proj}")));
                }

                if let Some(ref due) = task.due {
                    task_line.push(Styled::new(Tone::Warning, format!(" ⚑ due:{due}")));
                }

                if !task.subtasks.is_empty() {
                    let done_subs = task.subtasks.iter().filter(|s| s.checked).count();
                    task_line.push(Styled::new(
                        Tone::Dim,
                        format!(" [{}/{}]", done_subs, task.subtasks.len()),
                    ));
                }

                lines.push(task_line);
            }
        }

        lines
    }

    fn page(&mut self) -> Option<String> {
        self.load();
        let tabs: Vec<(&str, bool)> = ALL_LISTS
            .iter()
            .enumerate()
            .map(|(i, list)| (list.title(), i == self.active_list_index))
            .collect();
        let current = self.current_tasks();
        let selected = self.selection.selected;
        let page = ListPage::new().tabs(&tabs, "next_list").rows(
            &current,
            selected,
            "No tasks in this list.",
            |task| {
                let mut row = span("muted", if task.checked { "☑" } else { "☐" });
                let keyword = match task.keyword {
                    GtdKeyword::Next => "accent",
                    GtdKeyword::Todo => "",
                    GtdKeyword::Waiting => "warning",
                    GtdKeyword::Someday | GtdKeyword::Done | GtdKeyword::Cancelled => "muted",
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
                if let Some(project) = &task.project {
                    row.push_str(&span("info", &format!("+{project}")));
                }
                if let Some(due) = &task.due {
                    row.push_str(&span("warning", &format!("⚑ {due}")));
                }
                if !task.subtasks.is_empty() {
                    let done = task.subtasks.iter().filter(|sub| sub.checked).count();
                    row.push_str(&span("muted", &format!("{done}/{}", task.subtasks.len())));
                }
                row
            },
        );
        Some(page.finish())
    }

    fn header(&mut self) -> Option<ViewHeader> {
        let count = HeaderItem::label(format!("{} tasks", self.tasks.len()), Tone::Dim);
        let path = crate::places::path(crate::places::GTD_VIEW);
        Some(ViewHeader::new(path, vec![count], Vec::new()))
    }

    fn on_action(&mut self, host: &mut dyn Host, action: &str) {
        if crate::places::go(host, action) {
            return;
        }
        let current = self.current_tasks();
        let count = current.len();

        match action {
            "down" => {
                self.selection.move_down(count);
            }
            "up" => {
                self.selection.move_up();
            }
            "next_list" => self.next_list(),
            "previous_list" => self.prev_list(),
            "toggle" => {
                let current = self.current_tasks();
                if let Some(task) = current.get(self.selection.selected) {
                    if let Err(err) = self.store.toggle_task_done(task) {
                        host.notify(&format!("Failed to toggle task: {err}"));
                    } else {
                        self.reload();
                    }
                }
            }
            "open" => {
                let current = self.current_tasks();
                if let Some(task) = current.get(self.selection.selected) {
                    host.open_file(&task.file_path, Some(task.line_number));
                }
            }
            "reload" => {
                self.reload();
                host.notify("Tasks read again");
            }
            "move" => self.move_selected(host),
            _ => {}
        }
    }
}
