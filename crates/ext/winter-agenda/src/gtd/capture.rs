//! Adding a task to the GTD inbox from anywhere ("New GTD Task"): Winter's
//! picker asks for its title, and the one row it shows adds it.

use std::path::{Path, PathBuf};

use winter_ext_api::{Host, PickerEvent, PickerRow, PickerSpec, open_picker};

use super::store::GtdStore;

// ========================================================================
// Constants
// ========================================================================

/// What the picker asking for the title is headed by.
const PICKER_TITLE: &str = "New GTD Task";

// ========================================================================
// Functions
// ========================================================================

/// Ask for a task's title in Winter's picker, then add it to the inbox
/// under `gtd_dir` as a `TODO`.
pub fn new_task(host: &mut dyn Host, gtd_dir: PathBuf) {
    let spec = PickerSpec::new(PICKER_TITLE).hearing_query();
    let mut title = String::new();
    open_picker(
        host,
        spec,
        Box::new(move |host, picker, event| match event {
            PickerEvent::Query(query) => {
                title = query.trim().to_string();
                host.push_rows(picker, rows_for(&title), true);
            }
            PickerEvent::Chosen(_) => add(host, &gtd_dir, &title),
            _ => {}
        }),
    );
}

/// The one row offered for `title`, saying what `Enter` adds; none while
/// nothing is typed.
fn rows_for(title: &str) -> Vec<PickerRow> {
    match title.is_empty() {
        true => Vec::new(),
        false => vec![PickerRow::new(format!("Add to Inbox: {title}"))],
    }
}

/// Add `title` to the inbox under `gtd_dir`, and say how it went.
fn add(host: &mut dyn Host, gtd_dir: &Path, title: &str) {
    if title.is_empty() {
        return;
    }
    match GtdStore::new(gtd_dir.to_path_buf()).append_inbox_task(title) {
        Ok(()) => host.notify(&format!("Added to the GTD inbox: {title}")),
        Err(err) => host.notify(&format!("Failed to add the task: {err}")),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_only_a_typed_title_is_offered() {
        assert!(rows_for("").is_empty());
        let rows = rows_for("Call Bob");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "Add to Inbox: Call Bob");
    }
}
