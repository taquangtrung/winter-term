//! Editing the listed names in place, in the manner of Emacs' `wdired`, and
//! the renames an edit session comes to.

use winter_field::Rows;
use winter_model::editor::EditorOutcome;
use winter_model::input::table::{self, TableMatch};
use winter_model::input::{Key, KeyCode, Mods};
use winter_model::modal::{EditMode, EditOutcome};

use super::keys::{Act, EDIT_KEYS};
use super::notice::DirConfirmation;
use super::notice::DirNotice;
use super::tree::Row;
use super::{DirEditor, name_of, ops, rows};

// ========================================================================
// Constants
// ========================================================================

/// How many renames a batch's confirmation names before it just counts.
const RENAMES_LISTED: usize = 3;

// ========================================================================
// DirEditor: editing the names
// ========================================================================

impl DirEditor {
    /// Toggle editing mode: enter edit mode if browsing, or save and leave
    /// edit mode if already editing.
    pub(super) fn toggle_edit(&mut self) -> EditorOutcome {
        if self.edit.is_some() {
            self.apply_edits()
        } else {
            self.enter_edit(EditMode::Normal);
            EditorOutcome::Consumed
        }
    }

    /// Turn every listed name into editable text, starting in `mode`, the
    /// caret parked at the end of the name under the cursor, where a rename
    /// usually begins.
    pub(super) fn enter_edit(&mut self, mode: EditMode) {
        // The names of the entries alone: `.` and `..` are no names to edit,
        // and a line command shifting one onto them must have nowhere to go.
        let names: Vec<String> = self.entries().map(|row| row.entry.name.clone()).collect();
        if names.is_empty() {
            return;
        }
        let line = self.list.cursor().saturating_sub(self.nav_count());
        self.edit = Some(Rows::new(names, line, mode));
    }

    /// Keys while the names are editable text, as the Git tool's message
    /// editor takes them: `C-c C-c` or `C-S-c` saves the renames and leaves
    /// edit mode, `C-c C-k` throws them away, and so does `q` with nothing
    /// part-typed; everything else goes to the modal keys, whose lines are
    /// the listing's rows, so the cursor follows the line.
    pub(super) fn on_edit_key(&mut self, key: &Key) -> EditorOutcome {
        if let Some(first) = self.pending.take() {
            match table::lookup(&EDIT_KEYS, &[first, *key]) {
                TableMatch::Exact(Act::Edit) => return self.apply_edits(),
                TableMatch::Exact(Act::ThrowAway) => self.discard_edit(),
                _ => {}
            }
            return EditorOutcome::Consumed;
        }
        if table::lookup(&EDIT_KEYS, std::slice::from_ref(key)) == TableMatch::Prefix {
            self.pending = Some(*key);
            return EditorOutcome::Consumed;
        }
        let Some(edit) = self.edit.as_mut() else {
            return EditorOutcome::Ignored;
        };
        // `q` throws the renames away only with nothing part-typed, since
        // it may be a name's letter; the chords never are.
        match table::find(&EDIT_KEYS, key) {
            Some(Act::Edit) => return self.apply_edits(),
            Some(Act::ThrowAway) => {
                self.discard_edit();
                return EditorOutcome::Consumed;
            }
            Some(Act::Discard) if edit.is_idle() => {
                self.discard_edit();
                return EditorOutcome::Consumed;
            }
            Some(_) | None => {}
        }
        let nav = self.nav_count();
        let Some(edit) = self.edit.as_mut() else {
            return EditorOutcome::Ignored;
        };
        // The names are the entries' rows, one each, after `.` and `..`.
        edit.move_to_row(self.list.cursor().saturating_sub(nav));
        let outcome = edit.on_key(key);
        self.list.set_cursor(edit.row() + nav);
        if let Some(notice) = edit.take_notice() {
            self.notice = Some(DirNotice::Field(notice));
        }
        match outcome {
            EditOutcome::Submit => {
                if self.list.cursor() + 1 < self.rows.len() {
                    self.list.set_cursor(self.list.cursor() + 1);
                    if let Some(edit) = self.edit.as_mut() {
                        edit.move_to_row(self.list.cursor() - nav);
                    }
                }
                EditorOutcome::Consumed
            }
            EditOutcome::Quit { save: false } | EditOutcome::Cancel => {
                self.discard_edit();
                EditorOutcome::Consumed
            }
            EditOutcome::Yank(text) => EditorOutcome::Yank(text),
            EditOutcome::Cut(text) => EditorOutcome::Cut(text),
            EditOutcome::Paste => EditorOutcome::Paste,
            EditOutcome::Place(place) => {
                self.list.view_mut().request(place);
                EditorOutcome::Consumed
            }
            // A second `Esc` in Normal is inert rather than the window's, so
            // mashing it cannot close the listing over unapplied edits.
            EditOutcome::Ignored if key.chord() == (Mods::NONE, KeyCode::Escape) => {
                EditorOutcome::Consumed
            }
            EditOutcome::Ignored => EditorOutcome::Ignored,
            // The listing has no other files, searches, or fuller editor for
            // the names, so these are spent with nothing to do.
            EditOutcome::Consumed
            | EditOutcome::Escalate
            | EditOutcome::ListBuffers
            | EditOutcome::Quit { save: true }
            | EditOutcome::Save
            | EditOutcome::Search { .. }
            | EditOutcome::StepBuffer { .. }
            | EditOutcome::Macro(_) => EditorOutcome::Consumed,
        }
    }

    /// Leave edit mode without renaming anything.
    pub(super) fn discard_edit(&mut self) {
        let pending = self.pending_edits().len();
        self.edit = None;
        // Names snapping back to the disk's can read as the edits having been
        // applied; saying they were not is one line of insurance.
        self.notice = (pending > 0).then_some(DirNotice::Discarded(pending));
    }

    /// Apply the edited names as renames. Every name, and every collision,
    /// is checked before any rename runs, so one bad name cannot leave the
    /// batch half-applied; a swap or a cycle of names goes through. One rename
    /// runs at once; a batch of several is listed for a yes first, since
    /// renaming a column of names is easy to get subtly wrong.
    pub(super) fn apply_edits(&mut self) -> EditorOutcome {
        let pending = self.pending_edits();
        if pending.is_empty() {
            self.edit = None;
            self.notice = Some(DirNotice::NoChanges);
            return EditorOutcome::Consumed;
        }
        let mut renames: Vec<ops::Rename> = Vec::new();
        for (index, name) in &pending {
            let from = self.rows[*index].entry.path.clone();
            let Some(to) = from
                .parent()
                .and_then(|dir| ops::resolve_name(dir, name.as_str()))
            else {
                // Stay in edit mode: the name is still on screen, still
                // editable, and now flagged as the problem.
                self.notice = Some(DirNotice::NotAName(name.to_string()));
                return EditorOutcome::Consumed;
            };
            renames.push(ops::Rename {
                depth: self.rows[*index].depth,
                from,
                to,
            });
        }
        if let Err(problem) = ops::check_renames(&renames) {
            self.notice = Some(DirNotice::Failed(problem.to_string()));
            return EditorOutcome::Consumed;
        }
        if renames.len() == 1 {
            return self.run_renames(renames);
        }
        let asked = DirConfirmation::RenameEntries {
            count: renames.len(),
            summary: rename_summary(&renames),
        };
        self.rename_plan = Some(renames);
        self.confirm(asked)
    }

    /// Carry out a checked batch of renames and leave edit mode.
    pub(super) fn run_renames(&mut self, renames: Vec<ops::Rename>) -> EditorOutcome {
        self.edit = None;
        let (done, failure) = ops::rename_all(&renames);
        self.notice = Some(match failure {
            Some(report) => DirNotice::Failed(report),
            None => DirNotice::Renamed(done),
        });
        self.marks.clear();
        self.reload();
        EditorOutcome::Consumed
    }

    /// The rows whose edited name no longer matches the entry on disk.
    pub(super) fn pending_edits(&self) -> Vec<(usize, String)> {
        let Some(edit) = self.edit.as_ref() else {
            return Vec::new();
        };
        let nav = self.nav_count();
        let names = edit.lines();
        self.rows
            .iter()
            .enumerate()
            .skip(nav)
            .filter_map(|(index, row)| {
                let name = names.get(index - nav)?;
                (*name != row.entry.name).then(|| (index, name.clone()))
            })
            .collect()
    }

    /// How `index`'s name is drawn while editing: the edited text, a caret on
    /// the cursor's row, and whether the edit has drifted from the disk.
    /// `.` and `..` have no edited name: the lines start at the first entry.
    pub(super) fn edited_name(&self, index: usize, row: &Row) -> Option<rows::EditedName> {
        let edit = self.edit.as_ref()?;
        let text = edit
            .lines()
            .get(index.checked_sub(self.nav_count())?)?
            .clone();
        Some(rows::EditedName {
            changed: text != row.entry.name,
            text,
        })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// A batch of renames as a confirmation names it: the first few as
/// `old -> new`, and how many more there are.
fn rename_summary(renames: &[ops::Rename]) -> String {
    let mut listed: Vec<String> = renames
        .iter()
        .take(RENAMES_LISTED)
        .map(|rename| format!("{} -> {}", name_of(&rename.from), name_of(&rename.to)))
        .collect();
    if renames.len() > RENAMES_LISTED {
        listed.push(format!("{} more", renames.len() - RENAMES_LISTED));
    }
    listed.join(", ")
}
