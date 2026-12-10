//! Next-error: the `path:line` references a command printed (a compiler's
//! errors, a test runner's failures, a linter's findings), opened one after
//! another in the editor, the way Emacs' `next-error` walks a compilation.
//!
//! Winter already records each command's output and where it ran, so nothing
//! has to be re-run under a special runner: the walk reads the last command
//! that printed any reference to a file that exists. A build run in a
//! Compile tab is walked by the tab itself, which has already read its
//! places with the formats each tool prints.

use std::path::PathBuf;

use winter_model::editor::OpenTarget;
use winter_model::layout::TabId;

use super::navigation::resolve_existing_path;
use crate::window::App;
use crate::window::editor::buffers::BufferId;
use crate::window::terminal::notice::{ErrorStep, TerminalNotice};

// ========================================================================
// Constants
// ========================================================================

/// A file reference as editors print one: a path, a line, and maybe a column,
/// with no blanks, quotes, or brackets in the path.
const REFERENCE: &str = r#"([^\s:'"()\[\]<>]+):(\d+)(?::\d+)?"#;

// ========================================================================
// Data Structures
// ========================================================================

/// Where a walk through one command's references has got to.
#[derive(Debug)]
pub(in crate::window) struct ErrorWalk {
    /// Which reference was opened last.
    at: usize,
    /// The command block the references came from.
    block: usize,
    /// The terminal that printed them, which the walk keeps reading from while
    /// the editor it opens has the focus, or after its tab closed.
    terminal: BufferId,
    targets: Vec<OpenTarget>,
}

// ========================================================================
// ErrorWalk Implementations
// ========================================================================

impl ErrorWalk {
    /// Whether the walk reads terminal `terminal`'s output.
    pub(in crate::window) fn is_in(&self, terminal: BufferId) -> bool {
        self.terminal == terminal
    }
}

// ========================================================================
// App: next-error
// ========================================================================

impl App {
    /// Open the next reference the last command printed (`forward`), or the
    /// one before, starting a fresh walk whenever there is newer output.
    pub(in crate::window) fn step_error(&mut self, focused: TabId, forward: bool) {
        // A Compile tab walks its own build's places: the one focused, else
        // the one whose build was asked for last, unless a terminal is
        // focused, whose own output is what is meant.
        let shown = self.open_tabs.buffer_of(&focused);
        if shown.is_some_and(|run| self.step_compile_error(run, forward)) {
            return;
        }
        match self.open_tabs.is_terminal(&focused) {
            true => self.host.compile.newest = None,
            false => {
                if let Some(run) = self.newest_build() {
                    self.step_compile_error(run, forward);
                    return;
                }
            }
        }
        let terminal = match shown.filter(|_| self.open_tabs.is_terminal(&focused)) {
            Some(terminal) => terminal,
            None => match &self.term.error_walk {
                Some(walk) => walk.terminal,
                None => {
                    self.notify(TerminalNotice::NoErrorOutput);
                    return;
                }
            },
        };
        let Some((block, targets)) = self.latest_references(terminal) else {
            self.notify(TerminalNotice::NoReferences);
            return;
        };
        let at = match self.term.error_walk.take() {
            Some(walk)
                if walk.terminal == terminal && walk.block == block && walk.targets == targets =>
            {
                let count = targets.len();
                match forward {
                    true => (walk.at + 1) % count,
                    false => (walk.at + count - 1) % count,
                }
            }
            _ if forward => 0,
            _ => targets.len() - 1,
        };
        let target = targets[at].clone();
        let step = ErrorStep {
            at,
            count: targets.len(),
            line: target.line,
            path: target.path.clone(),
        };
        self.term.error_walk = Some(ErrorWalk {
            at,
            block,
            targets,
            terminal,
        });
        self.open_path_editor(target);
        self.notify(TerminalNotice::ErrorStep(step));
    }

    /// The newest command block in `terminal` that printed a reference to a
    /// file that exists, with every such reference in it.
    fn latest_references(&self, terminal: BufferId) -> Option<(usize, Vec<OpenTarget>)> {
        let terminal = self.open_tabs.terminal_of(terminal)?;
        let blocks = terminal.scrollback().blocks();
        blocks.iter().enumerate().rev().find_map(|(index, block)| {
            let targets = references(&block.plain_text(), block.cwd.as_deref());
            (!targets.is_empty()).then_some((index, targets))
        })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Every `path:line[:col]` in `text` naming a file that exists, resolved
/// against `cwd`, each once, in the order printed.
pub(in crate::window) fn references(text: &str, cwd: Option<&str>) -> Vec<OpenTarget> {
    let Ok(pattern) = regex::Regex::new(REFERENCE) else {
        return Vec::new();
    };
    let mut found: Vec<OpenTarget> = Vec::new();
    for caps in pattern.captures_iter(text) {
        let (Some(path), Some(line)) = (caps.get(1), caps.get(2)) else {
            continue;
        };
        let Some(path): Option<PathBuf> = resolve_existing_path(path.as_str(), cwd) else {
            continue;
        };
        if path.is_dir() {
            continue;
        }
        let target = OpenTarget {
            column: None,
            line: line.as_str().parse().ok(),
            path,
        };
        if !found.contains(&target) {
            found.push(target);
        }
    }
    found
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_references_are_the_existing_files_an_editor_printed_each_once() {
        let dir = std::env::temp_dir().join(format!("winter-errors-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).expect("temp dir");
        std::fs::write(dir.join("src/lib.rs"), "x").expect("write");
        let output = "\
error[E0425]: cannot find value `x`
  --> src/lib.rs:12:5
warning: unused at src/lib.rs:3
note: see src/lib.rs:12:5 again, and gone.rs:4 which does not exist
";
        let found = references(output, dir.to_str());
        let lines: Vec<Option<usize>> = found.iter().map(|target| target.line).collect();
        assert_eq!(
            lines,
            [Some(12), Some(3)],
            "in order, each once, only what exists"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
