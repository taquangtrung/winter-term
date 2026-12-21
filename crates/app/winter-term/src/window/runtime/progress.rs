//! Long work under way as the notifier's progress tasks: a program an editor
//! runs long enough to mention, one task for each tab it runs for, and the
//! language servers' work. The status bar names the oldest; a click on it
//! shows them as cards. Cancel on a card, or the status bar's stop button,
//! stops a tab's programs as its stop key does, or asks a language server
//! to cancel work it said may be. A task that ends leaves its last words on the status bar for an
//! info notice's while, so they do not vanish with it.

use std::collections::HashMap;
use std::time::Instant;

use misty::{Notice, Progress, ProgressId};

use crate::window::App;
use crate::window::editor::buffers::Owner;
use crate::window::notice::{EndedTask, WindowNotice};

// ========================================================================
// Constants
// ========================================================================

/// How many percent a whole piece of a language server's work is.
const FULL_PERCENT: f32 = 100.0;

// ========================================================================
// Data Structures
// ========================================================================

/// The notifier's tasks standing for Winter's long work.
#[derive(Debug, Default)]
pub(in crate::window) struct ProgressTasks {
    /// The task of each buffer or page with a long program running.
    jobs: HashMap<Owner, ProgressId>,
    /// The language servers' task while one works, and the work it is.
    lsp: Option<(ProgressId, String)>,
}

// ========================================================================
// App: progress
// ========================================================================

impl App {
    /// Bring the notifier's tasks in step with the long work under way:
    /// start a task for each tab whose program has run long enough, give it
    /// the program's latest step, and finish the tasks whose work ended.
    /// Whether anything changed.
    pub(in crate::window) fn sync_progress(&mut self) -> bool {
        let now = Instant::now();
        let long = self.host.jobs.long_jobs();
        let mut changed = false;
        let ended: Vec<Owner> = self
            .progress
            .jobs
            .keys()
            .filter(|owner| !long.iter().any(|(running, _)| running == *owner))
            .copied()
            .collect();
        for owner in ended {
            if let Some(task) = self.progress.jobs.remove(&owner) {
                let words = self.last_words(task);
                changed |= self.parts.notifier.finish(task, words, now, 0);
            }
        }
        for (owner, label) in long {
            let task = match self.progress.jobs.get(&owner) {
                Some(task) => *task,
                None => {
                    let source = self.owner_full_name(owner);
                    let progress = Progress::new(label).from_source(source).cancellable();
                    let task = self.parts.notifier.start(progress, now);
                    self.progress.jobs.insert(owner, task);
                    changed = true;
                    task
                }
            };
            let step = self.host.jobs.progress_for(owner);
            let before = self.task_step(task);
            if before != step {
                self.parts.notifier.set_step(task, step);
                changed = true;
            }
            let fraction = self.host.jobs.fraction_for(owner);
            if self.task_fraction(task) != fraction {
                self.parts.notifier.set_fraction(task, fraction);
                changed = true;
            }
        }
        changed | self.sync_lsp_progress(now)
    }

    /// Bring the language servers' task in step with what the busiest says
    /// it is doing: its work as the title, what it is on as the step, and
    /// how far it has come. A new piece of work is a new task. Whether
    /// anything changed.
    fn sync_lsp_progress(&mut self, now: Instant) -> bool {
        let busy = self.host.lsp.busy();
        let running = self.progress.lsp.as_ref().and_then(|(task, title)| {
            let same = busy.as_ref().is_some_and(|busy| busy.work.title == *title);
            same.then_some(*task)
        });
        let ended = self
            .progress
            .lsp
            .as_ref()
            .filter(|_| running.is_none())
            .map(|(task, _)| *task);
        let mut changed = false;
        if let Some(task) = ended {
            self.progress.lsp = None;
            let words = self.last_words(task);
            changed |= self.parts.notifier.finish(task, words, now, 0);
        }
        let Some(busy) = busy else {
            return changed;
        };
        let task = match running {
            Some(task) => task,
            None => {
                let progress = Progress::new(busy.work.title.clone()).from_source(busy.server);
                let progress = match busy.work.cancel_token.is_some() {
                    true => progress.cancellable(),
                    false => progress,
                };
                let task = self.parts.notifier.start(progress, now);
                self.progress.lsp = Some((task, busy.work.title.clone()));
                changed = true;
                task
            }
        };
        if self.task_step(task) != busy.work.message {
            self.parts.notifier.set_step(task, busy.work.message);
            changed = true;
        }
        let fraction = busy
            .work
            .percentage
            .map(|percent| f32::from(percent) / FULL_PERCENT);
        if self.task_fraction(task) != fraction {
            self.parts.notifier.set_fraction(task, fraction);
            changed = true;
        }
        changed
    }

    /// What task `task` showed last, as the status bar showed it, for a
    /// notice to keep up once it ends; `None` when it is not running.
    fn last_words(&self, task: ProgressId) -> Option<Notice> {
        let running = self
            .parts
            .notifier
            .tasks()
            .iter()
            .find(|running| running.id() == task)?;
        let shown = self.config.status_bar.progress_details;
        let ended = EndedTask {
            step: running.step().filter(|_| shown).map(str::to_owned),
            title: running.title().to_owned(),
        };
        Some(Notice::from(WindowNotice::TaskEnded(ended)))
    }

    /// How far task `task` has come, as the notifier has it.
    fn task_fraction(&self, task: ProgressId) -> Option<f32> {
        self.parts
            .notifier
            .tasks()
            .iter()
            .find(|running| running.id() == task)
            .and_then(|running| running.fraction())
    }

    /// The step task `task` is on, as the notifier has it.
    /// Whether task `task` stands for a tab's programs, which its stop key
    /// stops.
    pub(in crate::window) fn is_job_task(&self, task: ProgressId) -> bool {
        self.progress.jobs.values().any(|job| *job == task)
    }

    fn task_step(&self, task: ProgressId) -> Option<String> {
        self.parts
            .notifier
            .tasks()
            .iter()
            .find(|running| running.id() == task)
            .and_then(|running| running.step().map(str::to_owned))
    }

    /// Cancel was pressed on task `task`'s card, or the status bar's stop
    /// button: ask the language server to cancel its work, or stop the
    /// programs of the buffer or page it stands for.
    pub(in crate::window) fn cancel_task(&mut self, task: ProgressId) {
        if self
            .progress
            .lsp
            .as_ref()
            .is_some_and(|(lsp, _)| *lsp == task)
        {
            self.host.lsp.cancel_busy();
            return;
        }
        let owner = self
            .progress
            .jobs
            .iter()
            .find(|(_, running)| **running == task)
            .map(|(owner, _)| *owner);
        if let Some(owner) = owner {
            self.stop_tasks(owner);
            self.dirty = true;
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_an_ended_task_leaves_its_last_words_on_the_status_bar() {
        let mut app = App::new();
        app.config.status_bar.progress_details = true;
        let now = Instant::now();
        let task = app.parts.notifier.start(Progress::new("Indexing"), now);
        app.parts.notifier.set_step(task, Some("3/10".to_owned()));
        app.progress.lsp = Some((task, "Indexing".to_owned()));

        assert!(app.sync_progress(), "no server is busy, so the task ends");

        assert!(app.parts.notifier.tasks().is_empty());
        let message = app
            .parts
            .notifier
            .status_message()
            .map(|toast| toast.text());
        assert_eq!(message, Some("Indexing \u{00b7} 3/10"));
        assert_eq!(app.parts.notifier.log().iter().count(), 0, "not logged");
    }
}
