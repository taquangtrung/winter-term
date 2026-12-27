//! Where programs are to stop: lines of files, functions by name, and
//! kinds of exception. They are the user's, not a program's: kept on disk
//! between runs of Winter, and set in each program as it starts.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use winter_base::persist::{read_json_or_set_aside, write_atomic};

// ========================================================================
// Constants
// ========================================================================

/// The most files with breakpoints kept, so files long gone do not pile up.
const MAX_FILES: usize = 500;

// ========================================================================
// Data Structures
// ========================================================================

/// A line the program is to stop at.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Breakpoint {
    /// The expression that must hold for it to stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// Whether it is off, kept for later.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// How many times it is passed before it stops, as the adapter reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hits: Option<String>,
    /// The line, from 1.
    pub line: u32,
    /// What it writes to the console instead of stopping.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
}

/// A function the program is to stop at the start of.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct FunctionBreakpoint {
    /// Whether it is off, kept for later.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// The function's name, as its language writes it.
    pub name: String,
}

/// Every breakpoint, and the count of changes to them.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Breakpoints {
    /// The exceptions stopped at, by the adapter that names them, once the
    /// user chose for it.
    exceptions: BTreeMap<String, Vec<String>>,
    files: BTreeMap<PathBuf, Vec<Breakpoint>>,
    functions: Vec<FunctionBreakpoint>,
    #[serde(skip)]
    generation: u64,
}

// ========================================================================
// Breakpoint Implementations
// ========================================================================

impl Breakpoint {
    /// A plain breakpoint at `line`.
    pub fn at(line: u32) -> Self {
        Self {
            line,
            ..Self::default()
        }
    }

    /// Whether it does more than stop.
    pub fn is_plain(&self) -> bool {
        self.condition.is_none() && self.hits.is_none() && self.log.is_none()
    }

    /// What it does beyond stopping, in a few words.
    pub fn note(&self) -> Option<String> {
        let parts: Vec<String> = [
            self.condition.as_ref().map(|when| format!("if {when}")),
            self.hits.as_ref().map(|hits| format!("hit {hits}")),
            self.log.as_ref().map(|log| format!("log {log}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

// ========================================================================
// Breakpoints Implementations
// ========================================================================

impl Breakpoints {
    /// The ones kept at `path`.
    pub fn load(path: &Path) -> Self {
        read_json_or_set_aside(path)
    }

    /// Keep them at `path`.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        write_atomic(path, serde_json::to_string(self).map_err(io::Error::other)?)
    }

    /// Moves with every change.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether there are none on any line or function.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.functions.is_empty()
    }

    /// The files with breakpoints, and theirs by line.
    pub fn files(&self) -> impl Iterator<Item = (&Path, &[Breakpoint])> {
        self.files
            .iter()
            .map(|(path, lines)| (path.as_path(), lines.as_slice()))
    }

    /// The breakpoints of `path`, by line.
    pub fn of(&self, path: &Path) -> &[Breakpoint] {
        self.files.get(path).map_or(&[], Vec::as_slice)
    }

    /// The breakpoint at `line` of `path`.
    pub fn at(&self, path: &Path, line: u32) -> Option<&Breakpoint> {
        self.of(path).iter().find(|kept| kept.line == line)
    }

    /// Put `breakpoint` in `path`, in place of any on its line.
    pub fn set(&mut self, path: &Path, breakpoint: Breakpoint) {
        let lines = self.files.entry(path.to_path_buf()).or_default();
        lines.retain(|kept| kept.line != breakpoint.line);
        lines.push(breakpoint);
        lines.sort_by_key(|kept| kept.line);
        self.generation += 1;
    }

    /// Take away the breakpoint at `line` of `path`. Whether there was one.
    pub fn remove(&mut self, path: &Path, line: u32) -> bool {
        let Some(lines) = self.files.get_mut(path) else {
            return false;
        };
        let before = lines.len();
        lines.retain(|kept| kept.line != line);
        let removed = lines.len() != before;
        if lines.is_empty() {
            self.files.remove(path);
        }
        if removed {
            self.generation += 1;
        }
        removed
    }

    /// Put a breakpoint at `line` of `path`, or take away the one there.
    /// Whether there is one now.
    pub fn toggle(&mut self, path: &Path, line: u32) -> bool {
        if self.remove(path, line) {
            return false;
        }
        self.set(path, Breakpoint::at(line));
        true
    }

    /// Turn the breakpoint at `line` of `path` off, or on again.
    pub fn toggle_enabled(&mut self, path: &Path, line: u32) {
        let found = self
            .files
            .get_mut(path)
            .and_then(|lines| lines.iter_mut().find(|kept| kept.line == line));
        if let Some(kept) = found {
            kept.disabled = !kept.disabled;
            self.generation += 1;
        }
    }

    /// Edits moved the breakpoints of `path` from the lines they are on to
    /// `lines`, in the same order. Two come to one line leave the first.
    pub fn moved(&mut self, path: &Path, lines: &[u32]) {
        let Some(kept) = self.files.get_mut(path) else {
            return;
        };
        if kept.len() != lines.len() || kept.iter().map(|one| one.line).eq(lines.iter().copied()) {
            return;
        }
        for (one, line) in kept.iter_mut().zip(lines) {
            one.line = *line;
        }
        kept.sort_by_key(|one| one.line);
        kept.dedup_by_key(|one| one.line);
        self.generation += 1;
    }

    /// The functions stopped at.
    pub fn functions(&self) -> &[FunctionBreakpoint] {
        &self.functions
    }

    /// Stop at the start of `name`, where that is not asked already.
    pub fn add_function(&mut self, name: &str) {
        if self.functions.iter().any(|kept| kept.name == name) {
            return;
        }
        self.functions.push(FunctionBreakpoint {
            disabled: false,
            name: name.to_string(),
        });
        self.generation += 1;
    }

    /// Stop no more at the start of `name`.
    pub fn remove_function(&mut self, name: &str) {
        self.functions.retain(|kept| kept.name != name);
        self.generation += 1;
    }

    /// Turn the breakpoint on the function `name` off, or on again.
    pub fn toggle_function(&mut self, name: &str) {
        for kept in self.functions.iter_mut().filter(|kept| kept.name == name) {
            kept.disabled = !kept.disabled;
        }
        self.generation += 1;
    }

    /// Turn every breakpoint off, or all on where all are off.
    pub fn toggle_all(&mut self) {
        let lines = || self.files.values().flatten().map(|one| one.disabled);
        let functions = || self.functions.iter().map(|one| one.disabled);
        let disabled = !lines().chain(functions()).all(|disabled| disabled);
        for one in self.files.values_mut().flatten() {
            one.disabled = disabled;
        }
        for one in &mut self.functions {
            one.disabled = disabled;
        }
        self.generation += 1;
    }

    /// Take every breakpoint away.
    pub fn clear(&mut self) {
        self.files.clear();
        self.functions.clear();
        self.generation += 1;
    }

    /// The exceptions stopped at under `adapter`, where the user chose.
    pub fn exceptions(&self, adapter: &str) -> Option<&[String]> {
        self.exceptions.get(adapter).map(Vec::as_slice)
    }

    /// Stop at `filters` alone of the exceptions `adapter` names.
    pub fn set_exceptions(&mut self, adapter: &str, filters: Vec<String>) {
        self.exceptions.insert(adapter.to_string(), filters);
        self.generation += 1;
    }

    /// Forget the breakpoints of files that are gone, once there are too
    /// many files to keep.
    pub fn prune(&mut self) {
        if self.files.len() > MAX_FILES {
            self.files.retain(|path, _| path.exists());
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
    fn test_edits_carry_breakpoints_and_two_on_one_line_become_one() {
        let path = Path::new("/a.rs");
        let mut kept = Breakpoints::default();
        for line in [9, 3, 5] {
            kept.toggle(path, line);
        }
        let lines = |kept: &Breakpoints| kept.of(path).iter().map(|b| b.line).collect::<Vec<_>>();
        assert_eq!(lines(&kept), [3, 5, 9], "by line");
        let before = kept.generation();
        kept.moved(path, &[3, 5, 9]);
        assert_eq!(kept.generation(), before, "nothing moved");
        kept.moved(path, &[4, 4, 8]);
        assert_eq!(lines(&kept), [4, 8]);
        kept.moved(path, &[1]);
        assert_eq!(lines(&kept), [4, 8], "not theirs");
    }

    #[test]
    fn test_all_go_off_together_and_come_back_once_all_are_off() {
        let path = Path::new("/a.rs");
        let mut kept = Breakpoints::default();
        kept.toggle(path, 1);
        kept.toggle(path, 2);
        kept.toggle_enabled(path, 1);
        kept.toggle_all();
        assert!(kept.of(path).iter().all(|one| one.disabled));
        kept.toggle_all();
        assert!(kept.of(path).iter().all(|one| !one.disabled));
    }

    #[test]
    fn test_breakpoints_are_there_again_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("winter-breakpoints-{}", std::process::id()));
        let file = dir.join("breakpoints.json");
        let mut kept = Breakpoints::default();
        let breakpoint = Breakpoint {
            condition: Some("n > 2".to_string()),
            ..Breakpoint::at(7)
        };
        kept.set(Path::new("/a.rs"), breakpoint.clone());
        kept.add_function("main");
        kept.save(&file).expect("saved");
        let read = Breakpoints::load(&file);
        assert_eq!(read.at(Path::new("/a.rs"), 7), Some(&breakpoint));
        assert_eq!(read.functions().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
