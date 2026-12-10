//! The subagents Claude Code runs in the background, read from its own
//! files: they run inside Claude's process, so no process of theirs shows.
//! Claude keeps a folder a project under `~/.claude/projects`, named for the
//! project's path with each character but a letter or a digit as `-`; in
//! it, a folder a session, and in that a `subagents` folder holding each
//! subagent's transcript (`agent-<id>.jsonl`) beside what started it
//! (`agent-<id>.meta.json`, which says `"requestShape":"background"` for one
//! run in the background, and what it was asked to do). A transcript
//! written to lately is a subagent at work.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use winter_base::watch::FileWatch;

use crate::window::editor::buffers::BufferId;

// ========================================================================
// Constants
// ========================================================================

/// The agent `settings.darl` names Claude Code, whose subagents these are.
pub(in crate::window) const CLAUDE: &str = "claude";

/// Where Claude keeps its projects, under the home directory.
const PROJECTS_DIR: &str = ".claude/projects";

/// The folder of a session's subagents, and what their files end with.
const SUBAGENTS_DIR: &str = "subagents";
const META_SUFFIX: &str = ".meta.json";
const TRANSCRIPT_EXTENSION: &str = "jsonl";

/// What a subagent run in the background is started as, and the keys of
/// its meta file.
const BACKGROUND_SHAPE: &str = "background";
const SHAPE_KEY: &str = "requestShape";
const DESCRIPTION_KEY: &str = "description";

/// How long a transcript may go unwritten while its subagent still counts
/// as at work: past it, the subagent has finished.
pub(in crate::window) const QUIET_AFTER: Duration = Duration::from_secs(60);

// ========================================================================
// Data Structures
// ========================================================================

/// The subagents at work in the background in one project.
#[derive(Debug, Default, Eq, PartialEq)]
pub(in crate::window) struct Running {
    /// What each was asked to do.
    pub(in crate::window) descriptions: Vec<String>,
    /// When the last of them counts as finished unless written to again.
    pub(in crate::window) quiet_at: Option<SystemTime>,
}

/// The subagents each agent has at work, by its terminal, kept for every view to show
/// whether or not the Sessions sidebar is open: each agent's folder
/// watched, read again when written to, and once its last subagent at
/// work goes quiet.
#[derive(Default)]
pub(in crate::window) struct Subagents {
    /// When the next subagent at work counts as finished unless written to.
    quiet_at: Option<Instant>,
    /// What each agent's subagents at work were asked to do, by its
    /// terminal.
    running: HashMap<BufferId, Vec<String>>,
    /// The folder Claude keeps each agent's subagents in, by its terminal.
    projects: HashMap<BufferId, PathBuf>,
    /// The watch on each of those folders.
    watches: HashMap<PathBuf, FileWatch>,
}

// ========================================================================
// Subagents
// ========================================================================

impl Subagents {
    /// What the subagents at work of the agent in `terminal` were asked to
    /// do; none for a terminal with none.
    pub(in crate::window) fn of(&self, terminal: BufferId) -> &[String] {
        self.running.get(&terminal).map_or(&[], Vec::as_slice)
    }

    /// Follow `agents`, each agent's terminal and the folder Claude keeps its
    /// subagents in, at `now`: watch those folders and no other, and read
    /// again each one new, written to, or due to go quiet. Whether what
    /// runs changed, and when this is next to be called.
    pub(in crate::window) fn follow(
        &mut self,
        agents: HashMap<BufferId, PathBuf>,
        now: Instant,
    ) -> (bool, Option<Instant>) {
        let due = self.quiet_at.is_some_and(|at| at <= now);
        self.watches
            .retain(|project, _| agents.values().any(|wanted| wanted == project));
        let mut fresh: Vec<PathBuf> = Vec::new();
        for project in agents.values() {
            let changed = match self.watches.get_mut(project) {
                Some(watch) => watch.changed(now),
                None => {
                    if let Some(watch) = FileWatch::tree(project) {
                        self.watches.insert(project.clone(), watch);
                    }
                    true
                }
            };
            if (changed || due) && !fresh.contains(project) {
                fresh.push(project.clone());
            }
        }
        let moved = agents != self.projects;
        self.projects = agents;
        if fresh.is_empty() && !moved {
            return (false, self.next_look(now));
        }
        let wall = SystemTime::now();
        let read: HashMap<&PathBuf, Running> = fresh
            .iter()
            .map(|project| (project, running_in(project, wall)))
            .collect();
        let mut running = HashMap::new();
        let mut quiet: Option<SystemTime> = None;
        for (tab, project) in &self.projects {
            let (descriptions, quiet_at) = match read.get(project) {
                Some(found) => (found.descriptions.clone(), found.quiet_at),
                None => (self.of(*tab).to_vec(), None),
            };
            quiet = quiet_at.map_or(quiet, |at| Some(quiet.map_or(at, |q| q.min(at))));
            if !descriptions.is_empty() {
                running.insert(*tab, descriptions);
            }
        }
        if let Some(at) = quiet {
            let left = at.duration_since(wall).unwrap_or_default();
            self.quiet_at = Some(now + left);
        } else if !fresh.is_empty() {
            self.quiet_at = None;
        }
        let changed = running != self.running;
        self.running = running;
        (changed, self.next_look(now))
    }

    /// Note that the agent in `terminal` has subagents at work asked to do
    /// `descriptions`, as reading its folder would, for a test of what the
    /// views show.
    #[cfg(test)]
    pub(in crate::window) fn insert(&mut self, terminal: BufferId, descriptions: Vec<String>) {
        self.running.insert(terminal, descriptions);
    }

    /// When to look again: the next subagent going quiet, or a watch with
    /// news.
    fn next_look(&self, now: Instant) -> Option<Instant> {
        let watched = self
            .watches
            .values()
            .filter_map(|watch| watch.next_look(now));
        watched.chain(self.quiet_at).min()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The home directory Claude's folders are under: the user's own, except
/// in this crate's tests, which look in a folder of their own, so no test
/// reads the user's sessions.
pub(in crate::window) fn home() -> Option<PathBuf> {
    #[cfg(test)]
    {
        Some(std::env::temp_dir().join(format!("winter-term-test-home-{}", std::process::id())))
    }
    #[cfg(not(test))]
    {
        winter_base::paths::home_dir()
    }
}

/// Claude's folder for the project at `folder`, under `home`.
pub(in crate::window) fn project_dir(home: &Path, folder: &Path) -> PathBuf {
    let name: String = folder
        .to_string_lossy()
        .chars()
        .map(|ch| match ch.is_ascii_alphanumeric() {
            true => ch,
            false => '-',
        })
        .collect();
    home.join(PROJECTS_DIR).join(name)
}

/// The subagents at work in the background in Claude's project folder
/// `project` at `now`, across its sessions.
pub(in crate::window) fn running_in(project: &Path, now: SystemTime) -> Running {
    let mut running = Running::default();
    let Ok(sessions) = fs::read_dir(project) else {
        return running;
    };
    let metas = sessions
        .flatten()
        .filter_map(|session| fs::read_dir(session.path().join(SUBAGENTS_DIR)).ok())
        .flat_map(|subagents| subagents.flatten().map(|entry| entry.path()))
        .filter(|path| path.to_string_lossy().ends_with(META_SUFFIX));
    for meta in metas {
        let Some(description) = background_description(&meta) else {
            continue;
        };
        let Some(written) = transcript_of(&meta).and_then(|path| modified(&path)) else {
            continue;
        };
        let quiet_at = written + QUIET_AFTER;
        if quiet_at <= now {
            continue;
        }
        running.descriptions.push(description);
        running.quiet_at = running.quiet_at.max(Some(quiet_at));
    }
    running.descriptions.sort();
    running
}

/// What the subagent `meta` stands for was asked to do, if it runs in the
/// background.
fn background_description(meta: &Path) -> Option<String> {
    let text = fs::read_to_string(meta).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    if value.get(SHAPE_KEY)?.as_str()? != BACKGROUND_SHAPE {
        return None;
    }
    let description = value.get(DESCRIPTION_KEY).and_then(|value| value.as_str());
    Some(description.unwrap_or_default().to_string())
}

/// The transcript beside the meta file `meta`.
fn transcript_of(meta: &Path) -> Option<PathBuf> {
    let name = meta.file_name()?.to_string_lossy();
    let stem = name.strip_suffix(META_SUFFIX)?;
    Some(meta.with_file_name(format!("{stem}.{TRANSCRIPT_EXTENSION}")))
}

/// When `path` was last written.
fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_project_s_folder_is_its_path_with_every_other_character_a_dash() {
        let home = Path::new("/home/u");
        assert_eq!(
            project_dir(home, Path::new("/home/u/Workspace/apps/winter-term")),
            PathBuf::from("/home/u/.claude/projects/-home-u-Workspace-apps-winter-term")
        );
        assert_eq!(
            project_dir(home, Path::new("/srv/my.app")),
            PathBuf::from("/home/u/.claude/projects/-srv-my-app")
        );
    }

    #[test]
    fn test_only_background_subagents_written_to_lately_are_at_work() {
        let project = std::env::temp_dir().join(format!("winter-subagents-{}", std::process::id()));
        let subagents = project.join("session-1").join(SUBAGENTS_DIR);
        fs::create_dir_all(&subagents).expect("the folders");
        let agent = |id: &str, shape: &str, description: &str| {
            let meta = format!(r#"{{"description":"{description}","requestShape":"{shape}"}}"#);
            fs::write(subagents.join(format!("agent-{id}{META_SUFFIX}")), meta).expect("meta");
            fs::write(
                subagents.join(format!("agent-{id}.{TRANSCRIPT_EXTENSION}")),
                "{}",
            )
            .expect("transcript");
        };
        agent("a", BACKGROUND_SHAPE, "Draft the spec");
        agent("b", "foreground", "Read the code");
        let now = SystemTime::now();

        let running = running_in(&project, now);
        assert_eq!(
            running.descriptions,
            ["Draft the spec"],
            "background ones only"
        );
        assert!(running.quiet_at.is_some_and(|at| at > now));

        let later = now + QUIET_AFTER * 2;
        assert_eq!(
            running_in(&project, later),
            Running::default(),
            "gone quiet: finished"
        );
        assert_eq!(running_in(&project.join("none"), now), Running::default());
        let _ = fs::remove_dir_all(project);
    }

    #[test]
    fn test_an_agent_tab_s_subagents_are_kept_from_its_folder_until_it_goes() {
        let project =
            std::env::temp_dir().join(format!("winter-subagents-follow-{}", std::process::id()));
        let subagents = project.join("session-1").join(SUBAGENTS_DIR);
        fs::create_dir_all(&subagents).expect("the folders");
        let meta =
            format!(r#"{{"description":"Draft the spec","requestShape":"{BACKGROUND_SHAPE}"}}"#);
        fs::write(subagents.join(format!("agent-a{META_SUFFIX}")), meta).expect("meta");
        fs::write(
            subagents.join(format!("agent-a.{TRANSCRIPT_EXTENSION}")),
            "{}",
        )
        .expect("transcript");
        let mut kept = Subagents::default();
        let tab = BufferId(7);
        let now = Instant::now();
        let (changed, next) = kept.follow(HashMap::from([(tab, project.clone())]), now);
        assert!(changed);
        assert_eq!(kept.of(tab), ["Draft the spec"]);
        assert!(next.is_some(), "looked at again once it goes quiet");
        let (changed, _) = kept.follow(HashMap::new(), now);
        assert!(
            changed && kept.of(tab).is_empty(),
            "its tab gone, so are they"
        );
        let _ = fs::remove_dir_all(project);
    }
}
