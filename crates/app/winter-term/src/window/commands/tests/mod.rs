mod keymap;
mod palette;

use super::*;

use crate::window::editor::EditorKind;
use winter_model::input::Action;

#[test]
fn test_each_command_is_listed_once_and_runs_as_its_kind_says() {
    let mut seen = std::collections::HashSet::new();
    for builtin in all() {
        assert!(seen.insert(builtin.id), "{} is listed twice", builtin.id);
        match builtin.run {
            Run::Action => assert!(
                window_action_by_name(builtin.id).is_some(),
                "{} is no key binding's action",
                builtin.id
            ),
            Run::Open(name) => assert!(
                crate::built_ins::tab(name).is_some(),
                "{} opens {name}, which no built-in tool registers",
                builtin.id
            ),
            Run::Editor | Run::Window(_) => {}
        }
    }
}

/// The words of `title`, lowercase, split at anything but a letter or a
/// digit.
fn title_words(title: &str) -> Vec<String> {
    title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// Whether `part` of an id is a word of `words`, the start of one
/// (`prev`), a run of them written as one (`sexp`, `fullscreen`), or one
/// made plural.
fn in_title(part: &str, words: &[String]) -> bool {
    let singular = part.strip_suffix('s').unwrap_or(part);
    (0..words.len()).any(|start| {
        let run = words[start..].concat();
        run.starts_with(part) || run.starts_with(singular)
    })
}

#[test]
fn test_each_command_id_is_made_of_its_title_s_words() {
    for builtin in BUILTIN {
        assert!(
            !builtin.title.contains('…'),
            "{}: a title has no ellipsis: \"{}\"",
            builtin.id,
            builtin.title
        );
        let words = title_words(builtin.title);
        for part in builtin.id.split('_') {
            assert!(
                in_title(part, &words),
                "{}: `{part}` is not in its title \"{}\"",
                builtin.id,
                builtin.title
            );
        }
    }
}

#[test]
fn test_an_editor_s_command_chosen_in_the_palette_reaches_the_editor_in_front() {
    let dir = std::env::temp_dir().join(format!("winter-commands-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "text\n").expect("file");
    let mut app = App::new();
    let editor = winter_text::TextEditor::new(file, None).expect("opens");
    let tab = app.show_editor(EditorKind::Text, Box::new(editor));
    app.run_command("uppercase_word", tab);
    let text = app
        .open_tabs
        .page(&tab)
        .and_then(|slot| slot.page.as_editor()?.document())
        .map(|(_, text)| text);
    assert_eq!(text.as_deref(), Some("TEXT"), "Cherry's uppercase_word ran");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_repeat_last_command_replays_previous_action() {
    let dir = std::env::temp_dir().join(format!("winter-repeat-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("test.txt");
    std::fs::write(&file, "foo bar\n").expect("file");
    let mut app = App::new();
    let editor = winter_text::TextEditor::new(file, None).expect("opens");
    let tab = app.show_editor(EditorKind::Text, Box::new(editor));

    // With no command to repeat, running it does not panic
    app.run_command("repeat_last_command", tab);

    // Record a command into palette history and repeat it
    app.recent.last_palette_command =
        Some(WindowOutcome::RunPageCommand("uppercase_word".to_string()));
    app.run_command("repeat_last_command", tab);

    let text = app
        .open_tabs
        .page(&tab)
        .and_then(|slot| slot.page.as_editor()?.document())
        .map(|(_, text)| text);
    assert_eq!(text.as_deref(), Some("FOO bar"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_a_command_answers_to_its_id_alone() {
    assert_eq!(
        window_action_by_name("close_tabs_to_left"),
        Some(Action::CloseTabsToLeft)
    );
    assert_eq!(
        find("close_tabs_to_left").map(|b| b.id),
        Some("close_tabs_to_left")
    );
    for retired in [
        "close_tabs_left",
        "live_search",
        "jump",
        "new_tab",
        "list_agents",
        "go_to_pane",
    ] {
        assert_eq!(window_action_by_name(retired), None, "{retired}");
        assert!(find(retired).is_none(), "{retired}");
    }
}

#[test]
fn test_an_outline_with_nothing_in_it_opens_no_picker_and_says_so() {
    let dir = std::env::temp_dir().join(format!("winter-outline-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "plain text\n").expect("file");
    let mut app = App::new();
    let editor = winter_text::TextEditor::new(file, None).expect("opens");
    let tab = app.show_editor(EditorKind::Text, Box::new(editor));
    app.run_command("go_to_file_symbol", tab);
    assert!(app.parts.picker().is_none(), "no empty list");
    assert_eq!(app.parts.notice_text(), Some("nothing to outline here"));
    let _ = std::fs::remove_dir_all(&dir);
}
