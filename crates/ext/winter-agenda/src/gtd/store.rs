//! File storage and synchronization for GTD Markdown files.

use std::fs;
use std::path::{Path, PathBuf};

use super::model::{GtdKeyword, GtdList, GtdTask};
use super::parser::{parse_project_front_matter, parse_tasks};
use crate::save::save;

// ========================================================================
// Constants
// ========================================================================

const INBOX_FILE: &str = "Inbox.md";
const NEXT_ACTIONS_FILE: &str = "NextActions.md";
const WAITING_FOR_FILE: &str = "WaitingFor.md";
const SOMEDAY_MAYBE_FILE: &str = "SomedayMaybe.md";
const PROJECTS_DIR: &str = "Projects";
const ARCHIVE_DIR: &str = "Archive";

/// What marks a task's due date among its indented lines, lowercased.
const DUE_MARK: &str = "due:";

// ========================================================================
// Data Structures
// ========================================================================

/// Repository managing task files in the GTD directory.
pub struct GtdStore {
    base_dir: PathBuf,
}

// ========================================================================
// GtdStore
// ========================================================================

impl GtdStore {
    /// The folder the lists and projects are in.
    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn new(base_dir: PathBuf) -> Self {
        Self { base_dir }
    }

    /// Loads all tasks from all lists and project files.
    pub fn load_all_tasks(&self) -> Vec<GtdTask> {
        let mut tasks = Vec::new();
        if !self.base_dir.exists() {
            return tasks;
        }

        for filename in [
            INBOX_FILE,
            NEXT_ACTIONS_FILE,
            WAITING_FOR_FILE,
            SOMEDAY_MAYBE_FILE,
        ] {
            let file = self.base_dir.join(filename);
            if file.exists()
                && let Ok(content) = fs::read_to_string(&file)
            {
                tasks.extend(parse_tasks(&content, &file, None));
            }
        }

        let projects_dir = self.base_dir.join(PROJECTS_DIR);
        if projects_dir.is_dir()
            && let Ok(entries) = fs::read_dir(projects_dir)
        {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "md")
                    && let Ok(content) = fs::read_to_string(&path)
                {
                    let proj_name = parse_project_front_matter(&content).unwrap_or_else(|| {
                        path.file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Untitled")
                            .to_string()
                    });
                    tasks.extend(parse_tasks(&content, &path, Some(&proj_name)));
                }
            }
        }

        let archive_dir = self.base_dir.join(ARCHIVE_DIR);
        if archive_dir.is_dir()
            && let Ok(entries) = fs::read_dir(archive_dir)
        {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "md")
                    && let Ok(content) = fs::read_to_string(&path)
                {
                    let origin = parse_project_front_matter(&content).unwrap_or_else(|| {
                        path.file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Archive")
                            .to_string()
                    });
                    tasks.extend(parse_tasks(&content, &path, Some(&origin)));
                }
            }
        }

        tasks
    }

    /// Filters tasks belonging to a specific GTD category list.
    pub fn tasks_for_list<'a>(&self, tasks: &'a [GtdTask], list: GtdList) -> Vec<&'a GtdTask> {
        match list {
            GtdList::Inbox => tasks
                .iter()
                .filter(|t| !t.keyword.is_closed() && t.file_path.ends_with(INBOX_FILE))
                .collect(),
            GtdList::NextActions => tasks
                .iter()
                .filter(|t| !t.keyword.is_closed() && t.keyword == GtdKeyword::Next)
                .collect(),
            GtdList::Projects => tasks
                .iter()
                .filter(|t| !t.keyword.is_closed() && t.project.is_some())
                .collect(),
            GtdList::WaitingFor => tasks
                .iter()
                .filter(|t| !t.keyword.is_closed() && t.keyword == GtdKeyword::Waiting)
                .collect(),
            GtdList::SomedayMaybe => tasks
                .iter()
                .filter(|t| !t.keyword.is_closed() && t.keyword == GtdKeyword::Someday)
                .collect(),
            GtdList::Archive => tasks.iter().filter(|t| t.keyword.is_closed()).collect(),
        }
    }

    /// Toggles a task between done and open in its source Markdown file.
    pub fn toggle_task_done(&self, task: &GtdTask) -> Result<(), std::io::Error> {
        let keyword = match (task.checked, task.keyword) {
            (true, GtdKeyword::Done) => GtdKeyword::Next,
            (true, GtdKeyword::Cancelled) => GtdKeyword::Todo,
            (true, open) => open,
            (false, GtdKeyword::Cancelled) => GtdKeyword::Cancelled,
            (false, _) => GtdKeyword::Done,
        };
        self.set_keyword(task, keyword)
    }

    /// Gives `task` the keyword `keyword` in its file, its box checked when
    /// the keyword closes it and cleared when not: how a card moves on the
    /// board. The rest of its line is left as written.
    pub fn set_keyword(&self, task: &GtdTask, keyword: GtdKeyword) -> Result<(), std::io::Error> {
        let mark = if keyword.is_closed() { 'x' } else { ' ' };
        self.rewrite_task_line(task, |line| {
            let body = line.trim_start();
            let indent = &line[..line.len() - body.len()];
            let rest = body
                .strip_prefix("- [")?
                .get(2..)?
                .trim_start()
                .strip_prefix(task.keyword.as_str())?;
            Some(format!("{indent}- [{mark}] {}{rest}", keyword.as_str()))
        })
    }

    /// Gives `task` the due date `due` (`2026-12-08`) in its file, or takes
    /// its due date away for `None`: its `Due:` line among the indented
    /// lines under it is written over or taken out, or one is put first
    /// under it. The rest of its lines are left as written.
    pub fn set_due(&self, task: &GtdTask, due: Option<&str>) -> Result<(), std::io::Error> {
        let content = fs::read_to_string(&task.file_path)?;
        let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
        let start = line_of(task, &content)?;
        let children = lines[start + 1..]
            .iter()
            .take_while(|line| line.starts_with("    ") || line.starts_with('\t'))
            .count();
        let due_line = (start + 1..=start + children)
            .find(|at| lines[*at].to_ascii_lowercase().contains(DUE_MARK));
        let written = due.map(|day| format!("    + Due: {day}"));
        match (due_line, written) {
            (Some(at), Some(written)) => lines[at] = written,
            (Some(at), None) => {
                lines.remove(at);
            }
            (None, Some(written)) => lines.insert(start + 1, written),
            (None, None) => return Ok(()),
        }
        let mut result = lines.join("\n");
        if content.ends_with('\n') {
            result.push('\n');
        }
        save(&task.file_path, &result)
    }

    /// Whether `task` is in a file under `Archive/`, put away.
    pub fn is_archived(&self, task: &GtdTask) -> bool {
        task.file_path.parent() == Some(self.base_dir.join(ARCHIVE_DIR).as_path())
    }

    /// Writes `task`'s line as `rewrite` makes it from what its file holds;
    /// a task no longer there, or a line `rewrite` cannot read, is an error.
    fn rewrite_task_line(
        &self,
        task: &GtdTask,
        rewrite: impl FnOnce(&str) -> Option<String>,
    ) -> Result<(), std::io::Error> {
        let content = fs::read_to_string(&task.file_path)?;
        let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();
        let line = &mut lines[line_of(task, &content)?];
        *line = rewrite(line).ok_or_else(|| task_moved(task))?;
        let mut result = lines.join("\n");
        if content.ends_with('\n') {
            result.push('\n');
        }
        save(&task.file_path, &result)
    }

    /// Ensures `Inbox.md` exists and returns its path and last line index.
    pub fn ensure_inbox_file(&self) -> Result<(PathBuf, usize), std::io::Error> {
        if !self.base_dir.exists() {
            fs::create_dir_all(&self.base_dir)?;
        }
        let inbox_path = self.base_dir.join(INBOX_FILE);
        if !inbox_path.exists() {
            fs::write(&inbox_path, "# Inbox\n\n")?;
        }
        let content = fs::read_to_string(&inbox_path)?;
        let line_count = content.lines().count().max(1);
        Ok((inbox_path, line_count))
    }

    /// Appends a task to `Inbox.md`, as [`Self::append_task`] does.
    pub fn append_inbox_task(&self, text: &str) -> Result<(), std::io::Error> {
        if !self.base_dir.exists() {
            fs::create_dir_all(&self.base_dir)?;
        }
        let inbox_path = self.base_dir.join(INBOX_FILE);
        if !inbox_path.exists() {
            fs::write(&inbox_path, "# Inbox\n\n")?;
        }
        self.append_task(&inbox_path, text)
    }

    /// Appends a `TODO` to the end of the list or project file `file`: its
    /// title the first line of `text`, and each line after it indented
    /// under it (a due date, steps, notes), blank ones left out.
    pub fn append_task(&self, file: &Path, text: &str) -> Result<(), std::io::Error> {
        let mut content = fs::read_to_string(file)?;
        if !content.ends_with('\n') && !content.is_empty() {
            content.push('\n');
        }
        let mut lines = text.lines();
        let title = lines.next().unwrap_or_default().trim();
        content.push_str(&format!("- [ ] TODO {title}\n"));
        for line in lines.filter(|line| !line.trim().is_empty()) {
            content.push_str(&format!("    {}\n", line.trim_end()));
        }
        save(file, &content)
    }

    /// Moves `task` out of its file to the end of `file`: its line and the
    /// indented lines under it (its dates, steps, and notes). The task is
    /// written to `file` before it leaves its own, so a failure loses
    /// nothing; moving it to the file it is in does nothing.
    pub fn move_task(&self, task: &GtdTask, file: &Path) -> Result<(), std::io::Error> {
        if task.file_path == file {
            return Ok(());
        }
        let content = fs::read_to_string(&task.file_path)?;
        let mut lines: Vec<&str> = content.lines().collect();
        let start = line_of(task, &content)?;
        let children = lines[start + 1..]
            .iter()
            .take_while(|line| line.starts_with("    ") || line.starts_with('\t'))
            .count();
        let block: Vec<&str> = lines.drain(start..=start + children).collect();
        let mut moved = fs::read_to_string(file)?;
        if !moved.ends_with('\n') && !moved.is_empty() {
            moved.push('\n');
        }
        for line in &block {
            moved.push_str(line);
            moved.push('\n');
        }
        save(file, &moved)?;
        let mut left = lines.join("\n");
        if content.ends_with('\n') && !left.is_empty() {
            left.push('\n');
        }
        save(&task.file_path, &left)
    }

    /// Makes a project named `name`: `Projects/<name>.md`, its name in its
    /// front matter, the characters a file name cannot hold left out.
    /// Returns its file, and whether it was made rather than there already.
    pub fn create_project(&self, name: &str) -> Result<(PathBuf, bool), std::io::Error> {
        let stem: String = name
            .chars()
            .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            .collect();
        let stem = stem.trim();
        if stem.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a project needs a name",
            ));
        }
        let dir = self.base_dir.join(PROJECTS_DIR);
        fs::create_dir_all(&dir)?;
        let file = dir.join(format!("{stem}.md"));
        if file.exists() {
            return Ok((file, false));
        }
        fs::write(&file, format!("---\nproject: {}\n---\n\n", name.trim()))?;
        Ok((file, true))
    }

    /// Each project under `Projects/`, by its name (its front matter's,
    /// else its file's) and its file, sorted by name.
    pub fn projects(&self) -> Vec<(String, PathBuf)> {
        let Ok(entries) = fs::read_dir(self.base_dir.join(PROJECTS_DIR)) else {
            return Vec::new();
        };
        let mut projects: Vec<(String, PathBuf)> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
            .map(|path| {
                let name = fs::read_to_string(&path)
                    .ok()
                    .and_then(|content| parse_project_front_matter(&content))
                    .unwrap_or_else(|| {
                        path.file_stem()
                            .and_then(|stem| stem.to_str())
                            .unwrap_or("Untitled")
                            .to_string()
                    });
                (name, path)
            })
            .collect();
        projects.sort();
        projects
    }

    /// Sweeps all completed (DONE/CANCELLED) tasks from active lists into origin-named archive files.
    ///
    /// Active lists swept:
    /// - `Inbox.md`
    /// - `NextActions.md`
    /// - `WaitingFor.md`
    /// - `SomedayMaybe.md`
    /// - `Projects/*.md`
    pub fn archive_completed_tasks(&self) -> Result<usize, std::io::Error> {
        if !self.base_dir.exists() {
            return Ok(0);
        }

        let archive_dir = self.base_dir.join(ARCHIVE_DIR);
        let mut total_archived = 0;

        let flat_lists = [
            (INBOX_FILE, "Inbox"),
            (NEXT_ACTIONS_FILE, "Next Actions"),
            (WAITING_FOR_FILE, "Waiting"),
            (SOMEDAY_MAYBE_FILE, "Someday"),
        ];

        for (filename, origin) in flat_lists {
            let path = self.base_dir.join(filename);
            if path.exists() {
                total_archived += self.archive_file_completed_tasks(&path, origin, &archive_dir)?;
            }
        }

        let projects_dir = self.base_dir.join(PROJECTS_DIR);
        if projects_dir.is_dir()
            && let Ok(entries) = fs::read_dir(&projects_dir)
        {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "md") {
                    let content = fs::read_to_string(&path)?;
                    let origin = parse_project_front_matter(&content).unwrap_or_else(|| {
                        path.file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Untitled")
                            .to_string()
                    });
                    total_archived +=
                        self.archive_file_completed_tasks(&path, &origin, &archive_dir)?;
                }
            }
        }

        Ok(total_archived)
    }

    fn archive_file_completed_tasks(
        &self,
        source_path: &Path,
        origin: &str,
        archive_dir: &Path,
    ) -> Result<usize, std::io::Error> {
        let content = fs::read_to_string(source_path)?;
        let tasks = parse_tasks(&content, source_path, Some(origin));
        let completed: Vec<&GtdTask> = tasks.iter().filter(|t| t.keyword.is_closed()).collect();
        if completed.is_empty() {
            return Ok(0);
        }

        let count = completed.len();
        let mut lines: Vec<String> = content.lines().map(|s| s.to_string()).collect();

        struct Block {
            end: usize,
            start: usize,
            text: String,
        }

        let mut blocks = Vec::new();
        for task in &completed {
            if task.line_number == 0 || task.line_number > lines.len() {
                continue;
            }
            let start = task.line_number - 1;
            let mut end = start + 1;
            while end < lines.len()
                && (lines[end].starts_with("    ") || lines[end].starts_with('\t'))
            {
                end += 1;
            }
            let text = lines[start..end].join("\n");
            blocks.push(Block { end, start, text });
        }

        blocks.sort_by_key(|block| std::cmp::Reverse(block.start));

        if !archive_dir.exists() {
            fs::create_dir_all(archive_dir)?;
        }
        let safe_name = sanitize_archive_name(origin);
        let archive_file = archive_dir.join(format!("{safe_name}.md"));

        let mut archive_content = if archive_file.exists() {
            fs::read_to_string(&archive_file)?
        } else {
            format!("---\nproject: {origin}\n---\n\n")
        };

        for block in blocks.iter().rev() {
            if !archive_content.ends_with('\n') && !archive_content.is_empty() {
                archive_content.push('\n');
            }
            archive_content.push_str(&block.text);
            archive_content.push('\n');
        }
        save(&archive_file, &archive_content)?;

        for block in &blocks {
            lines.drain(block.start..block.end);
        }

        let mut new_source = lines.join("\n");
        if content.ends_with('\n') && !new_source.is_empty() {
            new_source.push('\n');
        }
        save(source_path, &new_source)?;

        Ok(count)
    }
}

// ========================================================================
// Helper Functions
// ========================================================================

/// The line of `content`, its file read now, that `task` is on, from zero:
/// where it was read, or where it went since, as lines above it came and
/// went. An error when it is gone, or when it moved and several like it
/// leave no telling which is it, rather than another task's line.
fn line_of(task: &GtdTask, content: &str) -> Result<usize, std::io::Error> {
    let same: Vec<usize> = parse_tasks(content, &task.file_path, None)
        .iter()
        .filter(|found| is_same_task(found, task))
        .map(|found| found.line_number)
        .collect();
    let line = match same.as_slice() {
        lines if lines.contains(&task.line_number) => task.line_number,
        [only] => *only,
        _ => return Err(task_moved(task)),
    };
    Ok(line - 1)
}

/// Whether two tasks were read from the same line, their projects aside: a
/// project's file names it for the tasks that do not.
fn is_same_task(one: &GtdTask, other: &GtdTask) -> bool {
    one.checked == other.checked
        && one.contexts == other.contexts
        && one.keyword == other.keyword
        && one.priority == other.priority
        && one.title == other.title
}

/// Why nothing was written: `task` is not where it was read.
fn task_moved(task: &GtdTask) -> std::io::Error {
    let file = task.file_path.file_name().unwrap_or_default();
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!(
            "it changed in {} since it was read; try again",
            file.to_string_lossy()
        ),
    )
}

fn sanitize_archive_name(name: &str) -> String {
    name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_")
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: a task was written by the line it was read on alone, so
    /// one added above it since had the change land on the task before it.
    #[test]
    fn test_a_task_is_found_where_it_went_since_it_was_read() {
        let dir = std::env::temp_dir().join(format!("gtd-moved-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("the folder");
        let store = GtdStore::new(dir.clone());
        let (inbox, other) = (dir.join(INBOX_FILE), dir.join(NEXT_ACTIONS_FILE));
        let read = "- [ ] TODO Mine\n- [ ] TODO Other\n";
        let grown = format!("- [ ] TODO New\n{read}");
        let after = |change: &dyn Fn(&GtdTask) -> Result<(), std::io::Error>, now: &str| {
            fs::write(&other, "").expect("the other list");
            fs::write(&inbox, read).expect("the inbox");
            let task = store.load_all_tasks().remove(0);
            fs::write(&inbox, now).expect("the inbox");
            let changed = change(&task).is_ok();
            (changed, fs::read_to_string(&inbox).expect("reads"))
        };

        let (_, toggled) = after(&|task| store.toggle_task_done(task), &grown);
        assert_eq!(
            toggled,
            "- [ ] TODO New\n- [x] DONE Mine\n- [ ] TODO Other\n"
        );
        let (_, due) = after(&|task| store.set_due(task, Some("2026-12-30")), &grown);
        assert_eq!(
            due,
            "- [ ] TODO New\n- [ ] TODO Mine\n    + Due: 2026-12-30\n- [ ] TODO Other\n"
        );
        let (_, left) = after(&|task| store.move_task(task, &other), &grown);
        assert_eq!(left, "- [ ] TODO New\n- [ ] TODO Other\n");

        let gone = "- [ ] TODO New\n- [ ] TODO Other\n";
        assert_eq!(
            after(&|task| store.toggle_task_done(task), gone),
            (false, gone.to_string()),
            "one that is gone changes nothing, and says so"
        );
        let twice = format!("- [ ] TODO New\n- [ ] TODO Mine\n{read}");
        let (_, first) = after(&|task| store.toggle_task_done(task), &twice[15..]);
        assert_eq!(
            first,
            "- [x] DONE Mine\n- [ ] TODO Mine\n- [ ] TODO Other\n"
        );
        assert!(
            !after(&|task| store.toggle_task_done(task), &twice).0,
            "two alike, neither where it was, leave no telling"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Regression: marking a task done rewrote keywords in its title too.
    #[test]
    fn test_marking_a_task_done_leaves_its_title_alone() {
        let dir = std::env::temp_dir().join(format!("gtd-title-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("the folder");
        let store = GtdStore::new(dir.clone());
        let inbox = dir.join(INBOX_FILE);
        let line = "- [ ] NEXT Sort the TODO list\n";
        fs::write(&inbox, line).expect("the inbox");
        let toggle = || {
            let task = store.load_all_tasks().remove(0);
            store.toggle_task_done(&task).expect("toggles");
            fs::read_to_string(&inbox).expect("reads")
        };
        assert_eq!(toggle(), "- [x] DONE Sort the TODO list\n");
        assert_eq!(toggle(), line);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_due_date_is_added_changed_and_taken_away_under_its_task() {
        let dir = std::env::temp_dir().join(format!("gtd-due-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("the folder");
        let store = GtdStore::new(dir.clone());
        let inbox = dir.join(INBOX_FILE);
        fs::write(
            &inbox,
            "- [ ] TODO Write it\n    + [ ] A step\n- [ ] TODO Other\n",
        )
        .expect("the inbox");
        let first = || store.load_all_tasks().into_iter().next().expect("a task");
        store.set_due(&first(), Some("2026-12-08")).expect("added");
        assert_eq!(first().due.as_deref(), Some("2026-12-08"));
        store
            .set_due(&first(), Some("2026-12-10"))
            .expect("changed");
        assert_eq!(
            fs::read_to_string(&inbox).expect("read"),
            "- [ ] TODO Write it\n    + Due: 2026-12-10\n    + [ ] A step\n- [ ] TODO Other\n",
            "one Due line, the step and the next task left as they were"
        );
        store.set_due(&first(), None).expect("taken away");
        assert_eq!(first().due, None);
        assert!(
            fs::read_to_string(&inbox)
                .expect("read")
                .contains("    + [ ] A step")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_ensure_inbox_file_creates_file_and_returns_line() {
        let temp_dir = std::env::temp_dir().join(format!("gtd-inbox-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        let store = GtdStore::new(temp_dir.clone());

        let (path, line) = store.ensure_inbox_file().expect("ensure inbox");
        assert!(path.exists());
        assert_eq!(path, temp_dir.join(INBOX_FILE));
        assert!(line >= 1);

        let content = fs::read_to_string(&path).expect("read inbox");
        assert!(content.contains("# Inbox"));

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_projects_are_named_by_front_matter_or_file_and_take_a_task() {
        let temp_dir =
            std::env::temp_dir().join(format!("gtd-projects-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(temp_dir.join(PROJECTS_DIR)).expect("create projects dir");
        let app = temp_dir.join(PROJECTS_DIR).join("App.md");
        fs::write(&app, "---\nproject: Mobile App\n---\n\n- [ ] NEXT Log in\n").expect("write");
        let garden = temp_dir.join(PROJECTS_DIR).join("Garden.md");
        fs::write(&garden, "- [ ] TODO Dig").expect("write");
        fs::write(temp_dir.join(PROJECTS_DIR).join("notes.txt"), "").expect("write");
        let store = GtdStore::new(temp_dir.clone());

        assert_eq!(
            store.projects(),
            [
                ("Garden".to_string(), garden.clone()),
                ("Mobile App".to_string(), app)
            ],
            "by name, Markdown files only"
        );
        store.append_task(&garden, "Plant").expect("append");
        assert_eq!(
            fs::read_to_string(&garden).expect("read"),
            "- [ ] TODO Dig\n- [ ] TODO Plant\n",
            "on a line of its own"
        );
        store
            .append_task(&garden, "Water\n+ Due: 2026-12-20\n\n  + [ ] Fill the can")
            .expect("append");
        assert!(
            fs::read_to_string(&garden)
                .expect("read")
                .ends_with("- [ ] TODO Water\n    + Due: 2026-12-20\n      + [ ] Fill the can\n"),
            "the lines under the title under the task, blank ones left out"
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_a_new_project_is_a_file_named_for_it_and_made_once() {
        let temp_dir =
            std::env::temp_dir().join(format!("gtd-new-project-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        let store = GtdStore::new(temp_dir.clone());

        let (file, made) = store.create_project("Mobile App: v2").expect("make");
        assert!(made);
        assert_eq!(file, temp_dir.join(PROJECTS_DIR).join("Mobile App v2.md"));
        assert_eq!(
            fs::read_to_string(&file).expect("read"),
            "---\nproject: Mobile App: v2\n---\n\n",
            "its name as typed"
        );
        assert_eq!(
            store.projects(),
            [("Mobile App: v2".to_string(), file.clone())]
        );
        assert_eq!(
            store.create_project("Mobile App: v2").expect("again"),
            (file, false)
        );
        assert!(store.create_project(" / ").is_err(), "no name left");

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_a_task_moves_to_a_project_with_its_indented_lines() {
        let temp_dir = std::env::temp_dir().join(format!("gtd-move-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(temp_dir.join(PROJECTS_DIR)).expect("create projects dir");
        let inbox = temp_dir.join(INBOX_FILE);
        fs::write(
            &inbox,
            "# Inbox\n\n- [ ] TODO Call Bob\n    - [ ] Find his number\n- [ ] TODO Buy milk\n",
        )
        .expect("write inbox");
        let project = temp_dir.join(PROJECTS_DIR).join("Garden.md");
        fs::write(&project, "- [ ] TODO Dig\n").expect("write project");
        let store = GtdStore::new(temp_dir.clone());
        let tasks = store.load_all_tasks();
        let call = tasks
            .iter()
            .find(|task| task.title == "Call Bob")
            .expect("the task");

        store.move_task(call, &project).expect("move");

        assert_eq!(
            fs::read_to_string(&project).expect("read project"),
            "- [ ] TODO Dig\n- [ ] TODO Call Bob\n    - [ ] Find his number\n",
            "with its step"
        );
        assert_eq!(
            fs::read_to_string(&inbox).expect("read inbox"),
            "# Inbox\n\n- [ ] TODO Buy milk\n",
            "the next task stays"
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_archive_completed_tasks_moves_done_and_cancelled_tasks() {
        let temp_dir =
            std::env::temp_dir().join(format!("gtd-archive-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        let store = GtdStore::new(temp_dir.clone());

        fs::create_dir_all(temp_dir.join(PROJECTS_DIR)).expect("create projects dir");

        let inbox_path = temp_dir.join(INBOX_FILE);
        let inbox_content = "# Inbox\n\n- [ ] TODO Buy milk\n- [x] DONE Send invoice\n    + Closed: 2026-11-01\n- [ ] NEXT Call dentist\n";
        fs::write(&inbox_path, inbox_content).expect("write inbox");

        let project_path = temp_dir.join(PROJECTS_DIR).join("App.md");
        let project_content = "---\nproject: Mobile App\n---\n\n- [X] CANCELLED Obsolete feature\n- [ ] NEXT Implement login\n";
        fs::write(&project_path, project_content).expect("write project");

        let archived_count = store.archive_completed_tasks().expect("archive tasks");
        assert_eq!(archived_count, 2);

        // Check Inbox.md
        let inbox_after = fs::read_to_string(&inbox_path).expect("read inbox after");
        assert!(inbox_after.contains("# Inbox"));
        assert!(inbox_after.contains("- [ ] TODO Buy milk"));
        assert!(inbox_after.contains("- [ ] NEXT Call dentist"));
        assert!(!inbox_after.contains("DONE Send invoice"));
        assert!(!inbox_after.contains("Closed: 2026-11-01"));

        // Check Project
        let project_after = fs::read_to_string(&project_path).expect("read project after");
        assert!(project_after.contains("project: Mobile App"));
        assert!(project_after.contains("- [ ] NEXT Implement login"));
        assert!(!project_after.contains("CANCELLED Obsolete feature"));

        // Check Archive/Inbox.md
        let archive_inbox = temp_dir.join(ARCHIVE_DIR).join("Inbox.md");
        assert!(archive_inbox.exists());
        let archive_inbox_content = fs::read_to_string(&archive_inbox).expect("read archive inbox");
        assert!(archive_inbox_content.contains("- [x] DONE Send invoice"));
        assert!(archive_inbox_content.contains("+ Closed: 2026-11-01"));

        // Check Archive/Mobile App.md
        let archive_app = temp_dir.join(ARCHIVE_DIR).join("Mobile App.md");
        assert!(archive_app.exists());
        let archive_app_content = fs::read_to_string(&archive_app).expect("read archive app");
        assert!(archive_app_content.contains("project: Mobile App"));
        assert!(archive_app_content.contains("- [X] CANCELLED Obsolete feature"));

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
