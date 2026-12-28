//! The lines of a file under the cursor or a selection, in whichever view
//! shows a diff: the status, a commit, a whole diff, a blame.

use std::ops::RangeInclusive;

use winter_base::bytes_text;
use winter_model::editor::Excerpt;
use winter_model::paint::row_text;

use super::GitEditor;
use super::diff::Hunk;
use super::rows::{FileRow, Item};

// ========================================================================
// Constants
// ========================================================================

/// How a whole diff's lines begin: a file's first, its name on each side,
/// and a hunk's first.
const FILE_START: &str = "diff --git ";
const NEW_NAME: &str = "+++ b/";
const OLD_NAME: &str = "--- a/";
const HUNK_START: &str = "@@ ";

// ========================================================================
// Data Structures
// ========================================================================

/// Where a row of the view is in the repository's files.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Place {
    /// How far into its hunk the row is, nought being the hunk's header;
    /// `None` for a row standing for a whole file.
    in_hunk: Option<usize>,
    /// The line, counting from one, where the row has one.
    line: Option<usize>,
    /// The file, relative to the repository's root.
    path: String,
}

// ========================================================================
// GitEditor: excerpts
// ========================================================================

impl GitEditor {
    /// The lines `selected` covers, screen rows, or without a selection what
    /// the cursor is on: a line, the whole hunk from its header, or a file.
    /// A selection over several files gives the first one's lines.
    pub(super) fn excerpt_of(&self, selected: Option<RangeInclusive<usize>>) -> Option<Excerpt> {
        let (rows, cursor) = self.rows_and_cursor();
        let at_screen = |row: usize| match self.output {
            Some(_) => self.output_row_at_screen(row),
            None => self.row_at_screen(row),
        };
        let (first, mut last) = match &selected {
            Some(screen) => {
                let first = at_screen(*screen.start())?;
                let last = at_screen(*screen.end()).unwrap_or(rows.len().saturating_sub(1));
                (first, last.max(first))
            }
            None => (cursor, cursor),
        };
        // A selection may begin on a heading or a blank line above a file.
        let (first, start) = (first..=last).find_map(|at| Some((at, self.place_at(at)?)))?;
        let same_file = |at: &usize| self.place_at(*at).is_some_and(|it| it.path == start.path);
        if selected.is_none() && start.in_hunk == Some(0) {
            last = (first + 1..rows.len())
                .take_while(|at| {
                    same_file(at) && self.place_at(*at).is_some_and(|it| it.in_hunk != Some(0))
                })
                .last()
                .unwrap_or(first);
        }
        let covered: Vec<usize> = (first..=last).take_while(same_file).collect();
        let text: Vec<String> = covered
            .iter()
            .filter(|at| self.place_at(**at).is_some_and(|it| it.in_hunk.is_some()))
            .map(|at| self.row_line(*at))
            .collect();
        let numbers = covered
            .iter()
            .filter_map(|at| self.place_at(*at)?.line)
            .fold(None, |span: Option<(usize, usize)>, line| {
                Some(span.map_or((line, line), |(low, high)| (low.min(line), high.max(line))))
            });
        let file = match &self.comparison {
            Some(comparison) => {
                let named = comparison.root().join(bytes_text::to_path(&start.path));
                comparison.standing_for(&named)
            }
            None => self
                .repo
                .root
                .clone()
                .unwrap_or_default()
                .join(bytes_text::to_path(&start.path)),
        };
        Some(Excerpt {
            file,
            is_diff: self.output.as_ref().is_none_or(|it| it.blamed.is_none()),
            lines: numbers.map(|(low, high)| low..=high),
            text: text.join("\n"),
        })
    }

    /// Row `at` of the view as text.
    fn row_line(&self, at: usize) -> String {
        let line = self.output.as_ref().and_then(|it| it.lines.get(at));
        match (line, self.rows_and_cursor().0.get(at)) {
            (Some(line), _) => line.clone(),
            (None, Some(row)) => row_text(&row.spans),
            (None, None) => String::new(),
        }
    }

    /// Where row `at` of the view is: `None` for one of no file, a heading
    /// or a commit's message.
    fn place_at(&self, at: usize) -> Option<Place> {
        if let Some(output) = &self.output {
            if let Some(path) = &output.blamed {
                return Some(Place {
                    in_hunk: Some(at + 1),
                    line: Some(at + 1),
                    path: path.clone(),
                });
            }
            if output.is_whole_diff {
                return place_in_diff(&output.lines, at);
            }
        }
        let rows = self.rows_and_cursor().0;
        let item = &rows.get(at)?.item;
        let offset = || {
            rows[..at]
                .iter()
                .rev()
                .take_while(|row| &row.item == item)
                .count()
        };
        let whole = |path: &str| Place {
            in_hunk: None,
            line: None,
            path: path.to_string(),
        };
        let inside = |path: &str, hunk: Option<&Hunk>| Place {
            in_hunk: Some(offset()),
            line: hunk.and_then(|hunk| hunk.new_line_at(offset())),
            path: path.to_string(),
        };
        match item {
            Item::File(file) => Some(whole(&file.path)),
            Item::Hunk(hunk) => {
                let file = FileRow {
                    path: hunk.path.clone(),
                    section: hunk.section,
                };
                let read = self.repo.diffs.get(&file)?;
                Some(inside(&hunk.path, read.diff.hunks.get(hunk.index)))
            }
            Item::CommitFile(index) => Some(whole(&self.commit_file(*index)?.path)),
            Item::CommitHunk(file, hunk) => {
                let file = self.commit_file(*file)?;
                Some(inside(&file.path, file.hunks.get(*hunk)))
            }
            Item::Commit(_)
            | Item::CommitChanges
            | Item::Heading(_)
            | Item::MoreFiles(_)
            | Item::None
            | Item::RecentHeading
            | Item::Ref(_)
            | Item::Stash(_)
            | Item::StashHeading
            | Item::UnpulledHeading => None,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Where line `at` of the whole diff `lines` is, read from the lines above
/// it: its hunk's header, and its file's.
fn place_in_diff(lines: &[String], at: usize) -> Option<Place> {
    let upto = lines.get(..=at)?;
    let file = upto.iter().rposition(|line| line.starts_with(FILE_START))?;
    // The file's name is on lines of its header, which may be below `at`.
    let header = lines[file..]
        .iter()
        .take_while(|line| !line.starts_with(HUNK_START));
    let named = |mark: &str| header.clone().find_map(|line| line.strip_prefix(mark));
    let path = named(NEW_NAME)
        .or_else(|| named(OLD_NAME))
        .or_else(|| lines[file].rsplit_once(" b/").map(|(_, path)| path))?
        .to_string();
    let hunk = upto[file..]
        .iter()
        .rposition(|line| line.starts_with(HUNK_START))
        .map(|start| file + start);
    let Some(start) = hunk else {
        return Some(Place {
            in_hunk: None,
            line: None,
            path,
        });
    };
    let hunk = Hunk {
        header: lines[start].clone(),
        lines: upto[start + 1..].to_vec(),
    };
    Some(Place {
        in_hunk: Some(at - start),
        line: hunk.new_line_at(at - start),
        path,
    })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "\
diff --git a/src/a.rs b/src/a.rs
index 1..2 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -10,3 +10,3 @@ fn a() {
 kept
-old
+new
diff --git a/gone.rs b/gone.rs
deleted file mode 100644
--- a/gone.rs
+++ /dev/null
@@ -1,1 +0,0 @@
-all of it";

    #[test]
    fn test_a_line_of_a_whole_diff_is_placed_by_the_headers_above_it() {
        let lines: Vec<String> = DIFF.lines().map(str::to_string).collect();
        let placed = |at: usize| {
            let place = place_in_diff(&lines, at).expect("placed");
            (place.path, place.in_hunk, place.line)
        };
        let a = || "src/a.rs".to_string();
        assert_eq!(placed(0), (a(), None, None), "the file's own first line");
        assert_eq!(placed(4), (a(), Some(0), Some(10)));
        assert_eq!(placed(7), (a(), Some(3), Some(11)), "the added line");
        let gone = "gone.rs".to_string();
        assert_eq!(placed(9), (gone.clone(), None, None), "the next file's");
        assert_eq!(
            placed(13),
            (gone, Some(1), Some(1)),
            "named by its old side"
        );
        assert_eq!(place_in_diff(&lines, 99), None);
    }
}
