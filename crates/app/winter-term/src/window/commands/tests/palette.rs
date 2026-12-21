//! The command palette over the app's own commands, driven through the
//! window as `M-x` opens it: what it lists, how the query reads, what
//! choosing a command does, and its own history.

use winter_model::input::{Action, KeyContext};

use crate::window::App;
use crate::window::commands::{BUILTIN, COMMANDS_PICKER, GENERAL_SECTION, palette_hint};
use crate::window::editor::EditorKind;
use crate::window::picker::WindowOutcome;

fn palette() -> App {
    let mut app = App::new();
    let focused = app.layout().focused();
    app.handle_action(Action::TogglePalette, focused);
    app.settle_picker();
    app
}

#[test]
fn test_the_palette_lists_every_command_with_its_chord() {
    let app = palette();
    let view = app.parts.picker().expect("the palette is open").view();
    assert_eq!(view.title, "Commands");
    assert!(view.total > 100, "every command: {}", view.total);
    assert!(
        view.rows.iter().any(|row| !row.row.hint.is_empty()),
        "a chord beside a command bound to one"
    );
}

#[test]
fn test_a_query_finds_a_command_by_its_chord_too() {
    let mut app = palette();
    app.press_in_picker("C - S - n");
    let view = app.parts.picker().expect("open").view();
    let first = view.rows.first().expect("a row");
    assert_eq!(first.row.hint, "C-S-n", "{}", first.row.label);
    assert_eq!(first.row.label, "Tab: New Terminal");
}

#[test]
fn test_the_query_takes_emacs_edits_at_its_caret() {
    let mut app = palette();
    app.press_in_picker("n e w SPC t a b");
    app.press_in_picker("C-a M-d");
    assert_eq!(
        app.parts.picker().expect("open").query(),
        " tab",
        "M-d killed the first word"
    );
    app.press_in_picker("C-y");
    assert_eq!(
        app.parts.picker().expect("open").query(),
        "new tab",
        "C-y put it back"
    );
}

#[test]
fn test_choosing_a_command_runs_it_and_remembers_it_for_the_palette_alone() {
    let mut app = palette();
    let before = app.layout().members().len();
    app.press_in_picker("n e w SPC t a b RET");
    assert!(app.parts.picker().is_none());
    assert_eq!(app.layout().members().len(), before + 1, "the tab opened");
    assert_eq!(
        app.recent.last_palette_command,
        Some(WindowOutcome::RunCommand("new_terminal".to_string()))
    );
    assert_eq!(app.pickers.history.of(COMMANDS_PICKER), ["new tab"]);
    assert!(
        app.pickers.history.of("find_project_file").is_empty(),
        "each picker its own"
    );
}

#[test]
fn test_m_p_brings_back_the_palettes_earlier_query() {
    let mut app = palette();
    app.press_in_picker("n e w SPC t a b RET");
    let focused = app.layout().focused();
    app.handle_action(Action::TogglePalette, focused);
    app.settle_picker();
    app.press_in_picker("M-p");
    assert_eq!(app.parts.picker().expect("open").query(), "new tab");
}

#[test]
fn test_m_x_again_closes_the_palette() {
    let mut app = palette();
    let focused = app.layout().focused();
    app.handle_action(Action::TogglePalette, focused);
    assert!(app.parts.picker().is_none());
}

#[test]
fn test_c_m_r_resumes_the_palette_as_it_was_closed() {
    let mut app = palette();
    app.press_in_picker("s p l i t");
    app.press_in_picker("ESC");
    assert!(app.parts.picker().is_none());
    app.resume_picker();
    app.settle_picker();
    let picker = app.parts.picker().expect("resumed");
    assert_eq!(picker.id(), COMMANDS_PICKER);
    assert_eq!(picker.query(), "split");
}

#[test]
fn test_a_command_bound_only_in_a_context_shows_the_key_that_runs_it_there() {
    let app = App::new();
    let editing = |lang: &str| KeyContext {
        focus: "editor".to_string(),
        lang: Some(lang.to_string()),
        ..KeyContext::default()
    };
    let hint = |command: &str, context: &KeyContext| {
        palette_hint(&app.keymap, &app.when_keys, context, command)
    };
    assert_eq!(hint("preview_markdown", &editing("markdown")), "F6");
    assert_eq!(hint("show_in_pdf", &editing("latex")), "F6");
    assert_eq!(
        hint("show_in_pdf_in_other_pane", &editing("bibtex")),
        "S-F6"
    );
    assert_eq!(
        hint("show_in_pdf", &editing("markdown")),
        "",
        "F6 previews there"
    );
    assert_eq!(hint("preview_markdown", &KeyContext::default()), "");
    assert_eq!(
        hint("new_terminal", &editing("markdown")),
        app.keymap.chord_hint("new_terminal"),
        "a key bound everywhere shows as before"
    );
}

/// The palette opened over a text editor on a Markdown file, with the
/// file's path, to remove once done.
fn palette_over_markdown(text: &str) -> (App, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("winter-palette-md-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("notes.md");
    std::fs::write(&file, text).expect("file");
    let mut app = App::new();
    let editor = winter_text::TextEditor::new(file, None).expect("opens");
    let tab = app.show_editor(EditorKind::Text, Box::new(editor));
    app.handle_action(Action::TogglePalette, tab);
    app.settle_picker();
    (app, dir)
}

/// The labels of the palette's rows.
fn labels(app: &App) -> Vec<String> {
    let view = app.parts.picker().expect("the palette is open").view();
    view.rows.iter().map(|row| row.row.label.clone()).collect()
}

/// The sections of every row the palette lists, in order, each once.
fn sections(app: &App) -> Vec<Option<String>> {
    use misty::picker::{Feed, Source};
    let Feed::Fixed(rows) = app.command_palette().feed("") else {
        panic!("the palette lists its rows at once");
    };
    let mut sections: Vec<_> = rows.into_iter().map(|row| row.section).collect();
    sections.dedup();
    sections
}

#[test]
fn test_a_page_s_commands_come_first_under_its_name_then_the_general_ones() {
    let (mut app, dir) = palette_over_markdown("one two\n");
    let page = app.layout().focused();
    let title = app.open_tabs.page(&page).expect("the page").kind().title();
    assert_eq!(
        sections(&app),
        [Some(title.to_string()), Some(GENERAL_SECTION.to_string())]
    );
    app.press_in_picker("s w a p SPC w o r d s RET");
    assert_eq!(
        app.recent.last_palette_command,
        Some(WindowOutcome::RunPageCommand("swap_words".to_string())),
        "a page's row runs in the page"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_with_no_commands_of_the_page_s_own_the_palette_is_one_list() {
    let app = palette();
    assert_eq!(sections(&app), [None]);
}

#[test]
fn test_a_text_editor_lists_its_commands_under_their_own_titles() {
    let (mut app, dir) = palette_over_markdown("one two\n");
    app.press_in_picker("t o g g l e SPC t a s k");
    assert!(labels(&app).contains(&"Markdown: Toggle Task Box".to_string()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_a_query_finds_a_command_by_another_editor_s_name_for_it() {
    let (mut app, dir) = palette_over_markdown("one two\n");
    app.press_in_picker("t r a n s p o s e");
    assert!(
        labels(&app).contains(&"Edit: Swap Words".to_string()),
        "transpose finds Swap Words: {:?}",
        labels(&app)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_an_editor_s_command_takes_the_place_of_winter_s_of_the_same_id() {
    let (mut app, dir) = palette_over_markdown("one two\n");
    app.press_in_picker("t o g g l e SPC f o l d");
    let labels = labels(&app);
    assert!(
        labels.contains(&"Fold: Toggle Fold".to_string()),
        "{labels:?}"
    );
    assert!(
        !labels.contains(&"Block: Toggle Fold".to_string()),
        "{labels:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_every_command_listed_has_one_id_made_of_its_title_s_words() {
    let dir = std::env::temp_dir().join(format!("winter-palette-ids-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("notes.md");
    std::fs::write(&file, "text\n").expect("file");
    let mut app = App::new();
    let editor = winter_text::TextEditor::new(file, None).expect("opens");
    let tab = app.show_editor(EditorKind::Text, Box::new(editor));
    let page = app
        .open_tabs
        .page(&tab)
        .map(|slot| slot.page.palette_commands())
        .unwrap_or_default();
    assert!(page.len() > 100, "Cherry's commands: {}", page.len());
    // Winter's terminal block commands share their ids with an editor's
    // text commands: each runs the one for the tab in front.
    let by_focus = ["next_block", "prev_block", "toggle_fold"];
    for command in &page {
        let shared = BUILTIN.iter().any(|builtin| builtin.id == command.id);
        assert!(
            !shared || by_focus.contains(&command.id),
            "{} is both Winter's and the editor's",
            command.id
        );
        let words = super::title_words(command.title);
        for part in command.id.split('_') {
            assert!(
                super::in_title(part, &words),
                "{}: `{part}` is not in its title \"{}\"",
                command.id,
                command.title
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
