//! Parser for GTD tasks in Markdown documents.

use std::path::Path;

use super::model::{GtdKeyword, GtdPriority, GtdSubtask, GtdTask};

// ========================================================================
// Constants
// ========================================================================

/// How long a date is written (`2026-12-08`).
const DATE_BYTES: usize = 10;

// ========================================================================
// Functions
// ========================================================================

/// Parses the project name from front matter `project: <name>`, if present.
pub fn parse_project_front_matter(content: &str) -> Option<String> {
    if !content.starts_with("---") {
        return None;
    }
    let mut in_front_matter = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "---" {
            if in_front_matter {
                break;
            } else {
                in_front_matter = true;
                continue;
            }
        }
        if in_front_matter && let Some(val) = trimmed.strip_prefix("project:") {
            let name = val.trim().trim_matches('"').trim_matches('\'').trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// Parses all tasks from the lines of a Markdown file.
pub fn parse_tasks(content: &str, file_path: &Path, default_project: Option<&str>) -> Vec<GtdTask> {
    let mut tasks = Vec::new();
    let mut current_task: Option<GtdTask> = None;

    for (index, raw_line) in content.lines().enumerate() {
        let line_num = index + 1;
        let trimmed = raw_line.trim_start();

        if trimmed.starts_with("- [") {
            if let Some(task) = current_task.take() {
                tasks.push(task);
            }
            if let Some(mut task) = parse_main_task_line(raw_line, file_path, line_num) {
                if task.project.is_none() && default_project.is_some() {
                    task.project = default_project.map(|s| s.to_string());
                }
                current_task = Some(task);
            }
        } else if let Some(ref mut task) = current_task {
            if raw_line.starts_with("    ") || raw_line.starts_with('\t') {
                parse_task_child_line(trimmed, task);
            } else if trimmed.is_empty() {
                // Keep task open on empty line within block
            } else {
                tasks.push(current_task.take().unwrap());
            }
        }
    }

    if let Some(task) = current_task {
        tasks.push(task);
    }

    tasks
}

/// Parses the primary bullet line of a GTD task: `- [ ] KEYWORD [#P] Title ...`
fn parse_main_task_line(line: &str, file_path: &Path, line_num: usize) -> Option<GtdTask> {
    let trimmed = line.trim();
    if !trimmed.starts_with("- [") {
        return None;
    }

    let check_char = trimmed.chars().nth(3)?;
    if check_char != ' ' && check_char != 'x' && check_char != 'X' {
        return None;
    }
    let checked = check_char == 'x' || check_char == 'X';

    let after_check = trimmed.get(5..trimmed.len())?;
    let mut tokens = after_check.split_whitespace();
    let keyword_str = tokens.next()?;
    let keyword = GtdKeyword::from_keyword(keyword_str)?;

    let mut priority = None;
    let mut rest_tokens = Vec::new();

    for token in tokens {
        if token.starts_with("[#") && token.ends_with(']') && token.len() == 4 {
            let p_char = token.chars().nth(2).unwrap();
            priority = GtdPriority::from_char(p_char);
        } else {
            rest_tokens.push(token);
        }
    }

    let mut contexts = Vec::new();
    let mut project = None;
    let mut title_words = Vec::new();

    for token in rest_tokens {
        if let Some(ctx) = token.strip_prefix('@') {
            if !ctx.is_empty() {
                contexts.push(ctx.to_string());
            }
        } else if let Some(proj) = token.strip_prefix('+') {
            if !proj.is_empty() && project.is_none() {
                project = Some(proj.to_string());
            }
        } else {
            title_words.push(token);
        }
    }

    let title = title_words.join(" ");

    Some(GtdTask {
        checked,
        contexts,
        created: None,
        details: Vec::new(),
        due: None,
        file_path: file_path.to_path_buf(),
        keyword,
        line_number: line_num,
        priority,
        project,
        subtasks: Vec::new(),
        title,
    })
}

/// Parses indented metadata, timestamps, or subtasks.
fn parse_task_child_line(trimmed: &str, task: &mut GtdTask) {
    if let Some(rest) = trimmed
        .strip_prefix("+ [")
        .or_else(|| trimmed.strip_prefix("- ["))
        && rest.len() >= 3
        && (rest.starts_with(" ] ") || rest.starts_with("x] ") || rest.starts_with("X] "))
    {
        let checked = rest.starts_with('x') || rest.starts_with('X');
        let sub_title = rest[3..].trim().to_string();
        task.subtasks.push(GtdSubtask {
            checked,
            title: sub_title,
        });
        return;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("due:") {
        if let Some(idx) = lower.find("due:") {
            let date_str = trimmed[idx + 4..].trim();
            let first_word = date_str.split_whitespace().next().unwrap_or("");
            if let Some(date) = first_word.get(..DATE_BYTES) {
                task.due = Some(date.to_string());
            }
        }
    } else if lower.contains("created:") {
        if let Some(idx) = lower.find("created:") {
            let date_str = trimmed[idx + 8..].trim();
            let first_word = date_str.split_whitespace().next().unwrap_or("");
            if let Some(date) = first_word.get(..DATE_BYTES) {
                task.created = Some(date.to_string());
            }
        }
    } else {
        task.details.push(trimmed.to_string());
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: a date was cut by its bytes, which panicked inside a
    /// character.
    #[test]
    fn test_a_date_in_another_script_is_no_date_and_no_panic() {
        let content = "- [ ] TODO Pay\n    + Due: 2026年12月27日\n    + Created: 2026年12月1日\n";
        let tasks = parse_tasks(content, Path::new("test.md"), None);
        assert_eq!((&tasks[0].due, &tasks[0].created), (&None, &None));
    }

    #[test]
    fn test_parse_task_line_with_priority_and_tags() {
        let content = "- [ ] NEXT [#A] Review pull request @dev +winter\n    + Due: 2026-11-05\n    + [ ] First step\n";
        let tasks = parse_tasks(content, Path::new("test.md"), None);
        assert_eq!(tasks.len(), 1);
        let task = &tasks[0];
        assert_eq!(task.keyword, GtdKeyword::Next);
        assert_eq!(task.priority, Some(GtdPriority::A));
        assert_eq!(task.title, "Review pull request");
        assert_eq!(task.contexts, vec!["dev".to_string()]);
        assert_eq!(task.project.as_deref(), Some("winter"));
        assert_eq!(task.due.as_deref(), Some("2026-11-05"));
        assert_eq!(task.subtasks.len(), 1);
        assert_eq!(task.subtasks[0].title, "First step");
    }

    #[test]
    fn test_parse_project_front_matter() {
        let content = "---\nproject: Winter Term\n---\n- [ ] TODO Build feature\n";
        let proj = parse_project_front_matter(content);
        assert_eq!(proj.as_deref(), Some("Winter Term"));

        let tasks = parse_tasks(content, Path::new("Winter Term.md"), proj.as_deref());
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].project.as_deref(), Some("Winter Term"));
    }
}
