//! Adding a task from anywhere ("New GTD Task"): Winter's picker asks for
//! its title, and `Enter` puts it in the inbox, as capturing goes in GTD;
//! the row's other action, "Add to a Project…", asks which project in a
//! picker of its own. [`choose_project`] is that picker, which the GTD view
//! moves a task with too.

use std::path::{Path, PathBuf};

use winter_ext_api::{Host, PickItem, PickerEvent, PickerRow, PickerSpec, open_picker, pick};

use super::store::GtdStore;

// ========================================================================
// Constants
// ========================================================================

/// What the picker asking for the title is headed by.
const PICKER_TITLE: &str = "New GTD Task";

/// What the picker asking for a new project's name is headed by.
const NEW_PROJECT_TITLE: &str = "New GTD Project";

/// What the picker of projects is headed by.
const PROJECT_PICKER_TITLE: &str = "Add to a Project";

/// The row's actions: into the inbox (`Enter`), or into a project chosen.
const TO_INBOX: &str = "inbox";
const TO_PROJECT: &str = "project";

// ========================================================================
// Functions
// ========================================================================

/// Ask for a task's title in Winter's picker, then add it as a `TODO` to
/// the inbox under `gtd_dir`, or to a project the row's other action asks
/// for.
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
            PickerEvent::Chosen(_) if title.is_empty() => {}
            PickerEvent::Chosen(choice) if choice.action == TO_PROJECT => {
                let title = title.clone();
                let store = GtdStore::new(gtd_dir.clone());
                choose_project(host, &gtd_dir, move |host, project, file| {
                    let added = store.append_task(&file, &title);
                    tell(host, added, &project, &title);
                });
            }
            PickerEvent::Chosen(_) => {
                let added = GtdStore::new(gtd_dir.clone()).append_inbox_task(&title);
                tell(host, added, "Inbox", &title);
            }
            _ => {}
        }),
    );
}

/// Ask for a new project's name in Winter's picker, then make its file
/// under `gtd_dir` and open it, ready for its tasks; a project of that name
/// already there is opened instead.
pub fn new_project(host: &mut dyn Host, gtd_dir: PathBuf) {
    let spec = PickerSpec::new(NEW_PROJECT_TITLE).hearing_query();
    let mut name = String::new();
    open_picker(
        host,
        spec,
        Box::new(move |host, picker, event| match event {
            PickerEvent::Query(query) => {
                name = query.trim().to_string();
                host.push_rows(picker, project_rows_for(&name), true);
            }
            PickerEvent::Chosen(_) if !name.is_empty() => {
                match GtdStore::new(gtd_dir.clone()).create_project(&name) {
                    Ok((file, made)) => {
                        if !made {
                            host.notify(&format!("{name} is a project already"));
                        }
                        host.open_file(&file, None);
                    }
                    Err(err) => host.notify(&format!("Failed to make the project: {err}")),
                }
            }
            _ => {}
        }),
    );
}

/// The one row offered for a new project named `name`; none while
/// nothing is typed.
fn project_rows_for(name: &str) -> Vec<PickerRow> {
    match name.is_empty() {
        true => Vec::new(),
        false => vec![PickerRow::new(name).with_description("Enter: make the project")],
    }
}

/// The one row offered for `title`: `Enter` adds it to the inbox, and the
/// action menu offers a project instead; none while nothing is typed.
fn rows_for(title: &str) -> Vec<PickerRow> {
    match title.is_empty() {
        true => Vec::new(),
        false => vec![
            PickerRow::new(title)
                .with_description("Enter: to the Inbox")
                .with_action(TO_INBOX, "Add to the Inbox")
                .with_action(TO_PROJECT, "Add to a Project…"),
        ],
    }
}

/// Ask which of the projects under `gtd_dir` in a picker of their own,
/// filtered by what is typed, then `chosen` with its name and its file;
/// with no project, say so instead.
pub fn choose_project(
    host: &mut dyn Host,
    gtd_dir: &Path,
    chosen: impl FnOnce(&mut dyn Host, String, PathBuf) + Send + 'static,
) {
    let projects = GtdStore::new(gtd_dir.to_path_buf()).projects();
    if projects.is_empty() {
        host.notify("No projects yet: Agenda: New GTD Project makes one");
        return;
    }
    let choices = projects
        .into_iter()
        .map(|(name, file)| (PickItem::new(name.clone()), (name, file)))
        .collect();
    pick(
        host,
        PROJECT_PICKER_TITLE,
        choices,
        move |host, (name, file)| {
            chosen(host, name, file);
        },
    );
}

/// Say whether adding `title` to `place` went through.
fn tell(host: &mut dyn Host, added: std::io::Result<()>, place: &str, title: &str) {
    match added {
        Ok(()) => host.notify(&format!("Added to {place}: {title}")),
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
    fn test_a_typed_title_is_one_row_that_goes_to_the_inbox_or_a_project() {
        assert!(rows_for("").is_empty(), "nothing typed");
        let rows = rows_for("Call Bob");
        assert_eq!(rows.len(), 1, "one row, however many projects");
        assert_eq!(rows[0].label, "Call Bob", "the title alone");
        let actions: Vec<&str> = rows[0]
            .actions
            .iter()
            .map(|action| action.id.as_str())
            .collect();
        assert_eq!(actions, [TO_INBOX, TO_PROJECT], "the inbox on Enter");
    }
}
