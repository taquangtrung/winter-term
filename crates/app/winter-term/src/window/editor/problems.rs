//! Stepping through the problems checkers found across the focused
//! project, as Emacs' next-error does through a build's: every problem,
//! the errors alone, or the writing issues (misspellings), each opened
//! in an editor in turn, in path and line order.

use std::path::PathBuf;

use winter_base::project;
use winter_lsp::diagnostics::{self, Found};
use winter_lsp::protocol::Severity;
use winter_model::editor::OpenTarget;
use winter_model::layout::TabId;

use crate::window::App;
use crate::window::notice::{ProblemStep, WindowNotice};

// ========================================================================
// Data Structures
// ========================================================================

/// Which problems a walk steps through.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum ProblemKind {
    /// What a language server or an extension found.
    Any,
    /// Of those, the errors.
    Error,
    /// What the spelling found.
    Writing,
}

/// Where a step goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Step {
    /// The first problem.
    First,
    /// The one after the last step's.
    Next,
    /// The one before it.
    Previous,
}

/// Where a walk has got to: which problems, and the place last opened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct ProblemWalk {
    /// Which problems it steps through.
    kind: ProblemKind,
    /// The place last opened.
    place: Place,
}

/// A problem's place: its file, line, and column, from 0.
type Place = (PathBuf, usize, usize);

// ========================================================================
// ProblemKind Implementations
// ========================================================================

impl ProblemKind {
    /// Whether `found` is one of these.
    fn holds(self, found: &Found) -> bool {
        match self {
            Self::Any => !found.backend.is_writing(),
            Self::Error => {
                !found.backend.is_writing() && found.diagnostic.severity == Severity::Error
            }
            Self::Writing => found.backend.is_writing(),
        }
    }

    /// What one of these is called, for a notice.
    fn noun(self) -> &'static str {
        match self {
            Self::Any => "problem",
            Self::Error => "error",
            Self::Writing => "writing issue",
        }
    }
}

// ========================================================================
// App: stepping through the project's problems
// ========================================================================

impl App {
    /// Opens the problem of `kind` that `step` names in the focused
    /// project, saying which of how many it is; at either end, says so and
    /// stays.
    pub(in crate::window) fn step_problem(&mut self, _: TabId, kind: ProblemKind, step: Step) {
        let root = project::root(&self.focused_start_dir());
        let mut places: Vec<Place> = diagnostics::under(&root)
            .into_iter()
            .filter(|found| kind.holds(found))
            .map(|found| {
                let start = found.diagnostic.range.start;
                (found.path, start.line as usize, start.character as usize)
            })
            .collect();
        places.sort();
        places.dedup();
        let noun = kind.noun();
        if places.is_empty() {
            self.notify(WindowNotice::NoProblems(noun));
            return;
        }
        let last = self
            .host
            .problem_walk
            .as_ref()
            .filter(|walk| walk.kind == kind)
            .map(|walk| &walk.place);
        let Some(at) = target(&places, last, step) else {
            self.notify(WindowNotice::NoMoreProblems(noun));
            return;
        };
        let place = places[at].clone();
        self.host.problem_walk = Some(ProblemWalk {
            kind,
            place: place.clone(),
        });
        let (path, line, column) = place;
        self.open_path_editor(OpenTarget::at(path, line + 1, Some(column + 1)));
        let count = places.len();
        self.notify(WindowNotice::ProblemStep(ProblemStep {
            at: at + 1,
            count,
            noun,
        }));
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Which of `places`, sorted and not empty, `step` goes to from `last`,
/// the place the walk opened last; `None` past either end.
fn target(places: &[Place], last: Option<&Place>, step: Step) -> Option<usize> {
    match (step, last) {
        (Step::First, _) | (Step::Next, None) => Some(0),
        (Step::Previous, None) => Some(places.len() - 1),
        (Step::Next, Some(last)) => places.iter().position(|place| place > last),
        (Step::Previous, Some(last)) => places.iter().rposition(|place| place < last),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn place(path: &str, line: usize) -> Place {
        (PathBuf::from(path), line, 0)
    }

    #[test]
    fn test_steps_go_from_the_last_place_and_stop_at_the_ends() {
        let places = [place("a.rs", 3), place("a.rs", 9), place("b.rs", 1)];
        assert_eq!(target(&places, None, Step::Next), Some(0));
        assert_eq!(target(&places, None, Step::Previous), Some(2));
        assert_eq!(target(&places, Some(&places[0]), Step::Next), Some(1));
        assert_eq!(
            target(&places, Some(&places[2]), Step::Next),
            None,
            "no wrap"
        );
        assert_eq!(target(&places, Some(&places[1]), Step::First), Some(0));
        let fixed = place("a.rs", 5);
        assert_eq!(
            target(&places, Some(&fixed), Step::Previous),
            Some(0),
            "from a place since fixed, the one before it"
        );
    }
}
