//! `Agent: Comment on Selection`: a note on lines of a file or a diff,
//! written in the Floating Editor and sent to an agent with the lines it is
//! on, so a change is reviewed where it is read.

use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use winter_base::project;
use winter_ext_api::{Field, FieldKind};
use winter_model::editor::Excerpt;
use winter_model::layout::TabId;
use winter_model::path::abbreviate_home;

use crate::window::App;
use crate::window::frame::floating_editor::Purpose;
use crate::window::notice::WindowNotice;

// ========================================================================
// Constants
// ========================================================================

/// The draft every comment is written in.
const DRAFT: &str = "agent-comment";

/// The most lines sent of what a comment is on: the agent has the file, and
/// needs only enough to know the place.
const LINES_SENT: usize = 80;

/// What the card's choice of agent is called.
const AGENT_FIELD: &str = "Agent";

/// The mark around quoted lines, made longer where they hold it.
const FENCE: &str = "```";

// ========================================================================
// Data Structures
// ========================================================================

/// A comment being written: what it is on, and who it may go to.
pub(in crate::window) struct Comment {
    /// The agents it may go to, in the order the card lists them.
    agents: Vec<Listener>,
    excerpt: Excerpt,
}

/// An agent running in one of the window's tabs.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Listener {
    /// Where it works, where known.
    folder: Option<PathBuf>,
    /// What its tab is called.
    name: String,
    tab: TabId,
}

// ========================================================================
// App: comments
// ========================================================================

impl App {
    /// Open the card for a comment on what is selected in the tab `tab`, or
    /// at its cursor, to the agent likeliest to have written it.
    pub(in crate::window) fn comment_on_selection(&mut self, tab: TabId) {
        let selected = self.rows_selected_in(tab);
        let Some(excerpt) = self
            .open_tabs
            .page(&tab)
            .and_then(|slot| slot.page.excerpt(selected))
        else {
            return self.notify(WindowNotice::NothingToComment);
        };
        let agents = self.listeners();
        let Some(chosen) = nearest(&agents, &excerpt.file) else {
            return self.notify(WindowNotice::NoAgents);
        };
        let root = excerpt.file.parent().and_then(project::repository_root);
        let place = place_of(&excerpt, root.as_deref());
        // With one agent there is nothing to choose: the title names it.
        let (title, fields) = match &agents[..] {
            [only] => (format!("To {}: {place}", only.name), Vec::new()),
            _ => {
                let options = agents.iter().map(|agent| agent.name.clone()).collect();
                let choice = Field::choice(AGENT_FIELD, options, chosen);
                (format!("Comment on {place}"), vec![choice])
            }
        };
        self.stop_editor_cursor();
        let purpose = Purpose::AgentComment(Comment { agents, excerpt });
        self.open_floating_editor(&title, "", DRAFT, purpose, fields);
    }

    /// Send `note` with the lines `comment` is on to the agent chosen in
    /// `fields`, saying so, since its tab may be out of sight.
    pub(in crate::window) fn send_comment(
        &mut self,
        comment: &Comment,
        fields: &[Field],
        note: &str,
    ) {
        let chosen = fields.iter().find_map(|field| match &field.kind {
            FieldKind::Choice { chosen, .. } => Some(*chosen),
            _ => None,
        });
        let Some(agent) = comment.agents.get(chosen.unwrap_or(0)) else {
            return;
        };
        // An agent that ended while the note was written left a shell,
        // which would run the note as commands.
        if self.tab_standing(agent.tab).is_none() {
            return self.notify(WindowNotice::AgentFailed(format!(
                "{} runs no agent any more: the comment was not sent",
                agent.name
            )));
        }
        let text = message(&comment.excerpt, agent.folder.as_deref(), note);
        self.run_in_terminal(agent.tab, &text);
        self.notify(WindowNotice::AgentDone(format!(
            "comment sent to {}",
            agent.name
        )));
    }

    /// The screen rows selected in the tab `tab`, with the keyboard or the
    /// mouse.
    fn rows_selected_in(&self, tab: TabId) -> Option<RangeInclusive<usize>> {
        let span = self.term.selection.span.as_ref()?;
        (span.tab == tab)
            .then(|| span.start_row.min(span.end_row)..=span.start_row.max(span.end_row))
    }

    /// Every agent in a tab of this window, in the order of their tabs'
    /// making.
    fn listeners(&self) -> Vec<Listener> {
        let mut agents: Vec<Listener> = self
            .open_tabs
            .terminals()
            .filter_map(|(buffer, terminal)| {
                self.terminal_standing(buffer)?;
                let tab = self.open_tabs.tab_of(buffer)?;
                Some(Listener {
                    folder: terminal.title_facts().cwd.map(PathBuf::from),
                    name: self.tab_title(tab),
                    tab,
                })
            })
            .collect();
        agents.sort_by_key(|agent| agent.tab);
        agents
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Which of `agents` likeliest wrote `file`: the one in the deepest folder
/// around it, else one in its repository, else the first; `None` for no
/// agents.
fn nearest(agents: &[Listener], file: &Path) -> Option<usize> {
    let around = |agent: &Listener| {
        let folder = agent.folder.as_deref()?;
        file.starts_with(folder)
            .then(|| folder.components().count())
    };
    // The first of several as deep, so the choice does not depend on how
    // many there are.
    let deepest = (0..agents.len())
        .rev()
        .filter_map(|at| Some((around(&agents[at])?, at)))
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, at)| at);
    let repository = || {
        let root = project::repository_root(file.parent()?)?;
        agents.iter().position(|agent| {
            agent
                .folder
                .as_deref()
                .is_some_and(|folder| folder.starts_with(&root))
        })
    };
    deepest
        .or_else(repository)
        .or_else(|| (!agents.is_empty()).then_some(0))
}

/// What `excerpt` is of: `src/a.rs:12-18`, its path from `folder` where the
/// file is under it.
fn place_of(excerpt: &Excerpt, folder: Option<&Path>) -> String {
    let path = match folder.and_then(|folder| excerpt.file.strip_prefix(folder).ok()) {
        Some(inside) => inside.display().to_string(),
        None => match folder {
            Some(_) => excerpt.file.display().to_string(),
            None => abbreviate_home(&excerpt.file),
        },
    };
    match &excerpt.lines {
        Some(lines) if lines.start() == lines.end() => format!("{path}:{}", lines.start()),
        Some(lines) => format!("{path}:{}-{}", lines.start(), lines.end()),
        None => path,
    }
}

/// What the agent in `folder` is sent: the place, the lines, and `note`.
fn message(excerpt: &Excerpt, folder: Option<&Path>, note: &str) -> String {
    let place = place_of(excerpt, folder.or(Some(Path::new(""))));
    let note = note.trim_end();
    if excerpt.text.is_empty() {
        return format!("{place}\n\n{note}");
    }
    let count = excerpt.text.lines().count();
    let mut quoted: Vec<&str> = excerpt.text.lines().take(LINES_SENT).collect();
    let left = count.saturating_sub(LINES_SENT);
    let more = format!("[{left} more lines]");
    if left > 0 {
        quoted.push(&more);
    }
    let mut fence = FENCE.to_string();
    while excerpt.text.contains(&fence) {
        fence.push('`');
    }
    let language = if excerpt.is_diff { "diff" } else { "" };
    let quoted = quoted.join("\n");
    format!("{place}\n{fence}{language}\n{quoted}\n{fence}\n\n{note}")
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn excerpt(text: &str) -> Excerpt {
        Excerpt {
            file: PathBuf::from("/work/app/src/a.rs"),
            is_diff: true,
            lines: Some(12..=13),
            text: text.to_string(),
        }
    }

    fn agent(tab: u64, folder: &str) -> Listener {
        Listener {
            folder: Some(PathBuf::from(folder)),
            name: folder.to_string(),
            tab: TabId(tab),
        }
    }

    #[test]
    fn test_a_comment_names_its_place_from_where_the_agent_works_and_quotes_the_lines() {
        let on = excerpt("-old\n+new");
        let inside = message(&on, Some(Path::new("/work/app")), "why?\n");
        assert_eq!(inside, "src/a.rs:12-13\n```diff\n-old\n+new\n```\n\nwhy?");
        let elsewhere = message(&on, Some(Path::new("/other")), "why?");
        assert!(
            elsewhere.starts_with("/work/app/src/a.rs:12-13\n"),
            "{elsewhere}"
        );
        let fenced = message(&excerpt("+```rust"), None, "x");
        assert!(fenced.contains("\n````diff\n+```rust\n````\n"), "{fenced}");
        let long = message(&excerpt(&"+x\n".repeat(LINES_SENT + 5)), None, "x");
        assert!(long.contains("+x\n[5 more lines]\n```"), "{long}");
    }

    #[test]
    fn test_a_comment_goes_first_to_the_agent_whose_folder_holds_the_file() {
        let file = Path::new("/work/app/src/a.rs");
        let agents = [
            agent(1, "/other"),
            agent(2, "/work"),
            agent(3, "/work/app"),
            agent(4, "/work/app"),
        ];
        assert_eq!(nearest(&agents, file), Some(2), "the deepest, the first");
        assert_eq!(nearest(&agents[..1], file), Some(0), "else any");
        assert_eq!(nearest(&[], file), None);
    }
}
