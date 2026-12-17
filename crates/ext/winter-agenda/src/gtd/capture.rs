//! Adding a task from anywhere ("New GTD Task"): Winter's Floating Editor
//! takes its title, and the lines under it (a due date, steps, notes), and
//! its Project field which project it goes to, the inbox unless changed.
//! [`choose_project`] picks among the projects alone, as the GTD view moves
//! a task.

use std::path::{Path, PathBuf};

use winter_ext_api::{
    Field, Host, PickItem, PickerEvent, PickerRow, PickerSpec, ask_form, open_picker, pick,
};

use super::store::GtdStore;

// ========================================================================
// Constants
// ========================================================================

/// What the Floating Editor taking the task is headed by.
const EDITOR_TITLE: &str = "New GTD Task";

/// What the picker asking for a new project's name is headed by.
const NEW_PROJECT_TITLE: &str = "New GTD Project";

/// What the card's field choosing the project is called.
const PROJECT_FIELD: &str = "Project";

/// What the picker of projects is headed by.
const PROJECT_PICKER_TITLE: &str = "Add to a Project";

/// What the inbox is called, first among the places a new task can go.
const INBOX: &str = "Inbox";

// ========================================================================
// Functions
// ========================================================================

/// Ask for a task in Winter's Floating Editor, its title on the first
/// line and what goes under it after, and the project under `gtd_dir` it
/// goes to, the inbox first, then add it there as a `TODO`.
pub fn new_task(host: &mut dyn Host, gtd_dir: PathBuf) {
    let store = GtdStore::new(gtd_dir);
    let projects = store.projects();
    let places = std::iter::once(INBOX.to_string())
        .chain(projects.iter().map(|(name, _)| name.clone()))
        .collect();
    let fields = vec![Field::choice(PROJECT_FIELD, places, 0)];
    ask_form(host, EDITOR_TITLE, "", fields, move |host, text, values| {
        if text.trim().is_empty() {
            return;
        }
        let chosen = values.first().map(String::as_str).unwrap_or(INBOX);
        let project = projects.into_iter().find(|(name, _)| name == chosen);
        let (place, added) = match project {
            Some((name, file)) => (name, store.append_task(&file, &text)),
            None => (INBOX.to_string(), store.append_inbox_task(&text)),
        };
        let title = text.lines().next().unwrap_or_default().trim();
        tell(host, added, &place, title);
    });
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
    use std::fs;

    use winter_ext_api::testing::Recorder;

    use super::*;

    #[test]
    fn test_a_new_task_written_in_the_card_goes_to_the_project_chosen() {
        let dir = std::env::temp_dir().join(format!("gtd-capture-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = GtdStore::new(dir.clone());
        let (file, _) = store.create_project("web").expect("make the project");
        let mut host = Recorder::default()
            .writing("Call Bob\n+ Due: 2026-12-20")
            .with_values(&["web"]);
        new_task(&mut host, dir.clone());
        assert_eq!(host.texts, [(EDITOR_TITLE.to_string(), String::new())]);
        let places = vec![INBOX.to_string(), "web".to_string()];
        assert_eq!(
            host.fields,
            [vec![Field::choice(PROJECT_FIELD, places, 0)]],
            "the inbox first, chosen"
        );
        let content = fs::read_to_string(&file).expect("read the project");
        assert!(
            content.ends_with("- [ ] TODO Call Bob\n    + Due: 2026-12-20\n"),
            "{content}"
        );
        assert_eq!(host.said, ["Added to web: Call Bob"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_new_task_left_on_the_first_place_goes_to_the_inbox() {
        let dir = std::env::temp_dir().join(format!("gtd-inbox-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = GtdStore::new(dir.clone());
        let (file, _) = store.create_project("web").expect("make the project");
        let mut host = Recorder::default()
            .writing("Call Ann")
            .with_values(&[INBOX]);
        new_task(&mut host, dir.clone());
        let project = fs::read_to_string(&file).expect("read the project");
        assert!(!project.contains("Call Ann"), "{project}");
        assert_eq!(host.said, ["Added to Inbox: Call Ann"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
