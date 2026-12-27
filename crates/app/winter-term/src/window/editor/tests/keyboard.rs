//! The window's editor tests: keys an editor takes or leaves to the window, and saving on leaving.

use std::ops::RangeInclusive;

use super::*;

#[test]
fn test_the_stop_key_stops_a_busy_editor_and_is_the_editor_s_own_when_idle() {
    let (mut app, tab) = app_with_open_editor();
    // Idle: nothing to stop, so the key is offered to the editor, which
    // declines it.
    assert!(!app.offer_key_to_editor(tab, &STOP_TASKS_KEY));
    app.host.jobs.spawn(
        owner(&app, tab),
        JobRequest::Command(CommandRequest {
            id: 0,
            args: vec!["30".to_string()],
            cwd: PathBuf::from("."),
            env: Vec::new(),
            program: "sleep".to_string(),
            stdin: None,
            tag: "test",
        }),
    );
    assert!(app.offer_key_to_editor(tab, &STOP_TASKS_KEY));
    let notice = app.parts.notice_text();
    assert_eq!(notice, Some("stopping sleep 30"));
    assert!(
        app.host.jobs.long_jobs().is_empty(),
        "too new to mention yet"
    );
}

#[test]
fn test_an_editor_chord_stays_on_the_editor_and_returns_to_it_from_elsewhere() {
    // The chord that opened an editor does nothing while the editor is in
    // front, and from another tab goes to the same editor again, which keeps
    // what it was showing rather than starting over.
    let mut app = App::new();
    let terminal = app.layout().focused();
    app.open_keys_editor();
    let keys = app.layout().focused();
    assert_ne!(keys, terminal);
    app.open_keys_editor();
    assert_eq!(app.layout().focused(), keys, "stays on the editor");
    app.show_tab(terminal);
    app.open_keys_editor();
    assert_eq!(app.layout().focused(), keys, "and to the same tab again");
    assert_eq!(app.open_tabs.pages().count(), 1, "never a second one");
    assert!(app.open_tabs.buried().is_empty(), "nothing was buried");
}

#[test]
fn test_f1_h_lists_the_focused_editor_s_own_keys() {
    let mut app = App::new();
    let tab = show_resource_monitor(&mut app);
    app.open_shortcut_keys(tab);
    assert!(app.parts.picker().is_none(), "a list to read, not a picker");
    let view = app.key_hint_popup(tab).expect("the dialog shows the keys");
    assert_eq!(view.title, "Shortcut Keys: Resource Monitor");
    let refresh = view
        .items
        .iter()
        .find(|(_, label)| label == "Read Again")
        .expect("the editor's own key is listed");
    assert_eq!(refresh.0, "r / C-r");
}

#[test]
fn test_the_tab_s_key_list_turns_pages_and_q_puts_it_away() {
    let mut app = App::new();
    let tab = show_resource_monitor(&mut app);
    app.open_shortcut_keys(tab);
    app.parts.last_frame.key_hint = app.key_hint_popup(tab);
    app.route_key(true, Key::plain(KeyCode::Char('j')));
    assert!(
        app.parts.key_help.is_some(),
        "another key is the list's own"
    );
    app.route_key(true, Key::plain(KeyCode::Char('q')));
    assert!(app.parts.key_help.is_none());
    assert!(app.key_hint_popup(tab).is_none(), "put away");
}

#[test]
fn test_ctrl_shift_slash_opens_the_tab_s_key_list() {
    // Ctrl-Shift-/ reaches the window as the glyph it types, with Shift held.
    let mut app = App::new();
    let tab = show_resource_monitor(&mut app);
    app.route_key(true, Key::with_ctrl_shift(KeyCode::Char('?')));
    let view = app.key_hint_popup(tab).expect("the list");
    assert_eq!(view.title, "Shortcut Keys: Resource Monitor");

    let mut app = App::new();
    app.route_key(true, Key::with_ctrl_shift(KeyCode::Char('?')));
    assert!(
        app.parts.key_help.is_some(),
        "the window's keys, no page in front"
    );
}

#[test]
fn test_a_terminal_s_key_list_holds_the_keys_bound_for_its_context() {
    let mut app = App::new();
    let tab = app.layout().focused();
    let terminal = crate::window::test_support::terminal_in(&mut app, tab);
    let keys_in = |app: &mut App| {
        app.open_shortcut_keys(tab);
        let view = app.key_hint_popup(tab).expect("the list");
        let keys: Vec<String> = view.items.iter().map(|(keys, _)| keys.clone()).collect();
        let groups: Vec<String> = view.headings.into_iter().map(|(_, group)| group).collect();
        (view.title, keys, groups)
    };
    let (title, keys, groups) = keys_in(&mut app);
    assert_eq!(title, "Shortcut Keys: Terminal");
    assert!(
        keys.contains(&"C-M-j".to_string()),
        "to the Floating Terminal"
    );
    assert!(
        !keys.contains(&"C-S-e".to_string()),
        "an agent's alone: {keys:?}"
    );
    assert_eq!(groups, ["In Context", "Window"]);

    app.take_hook_state(terminal, crate::control::AgentState::Working);
    let (title, keys, _) = keys_in(&mut app);
    assert_eq!(title, "Shortcut Keys: Agent");
    assert!(
        keys.contains(&"C-S-e".to_string()),
        "writes a prompt: {keys:?}"
    );
    let once = keys.iter().filter(|key| *key == "C-M-j").count();
    assert_eq!(once, 1, "a key is listed for what it runs, once");
}

#[test]
fn test_the_tab_s_key_list_is_grouped_and_slash_filters_it_until_esc() {
    use crate::window::frame::view_tree::test_support::draw;
    let mut app = App::new();
    let window = misty::testing::TestWindow::new(1200, 800);
    let tab = show_resource_monitor(&mut app);
    app.open_shortcut_keys(tab);
    let view = app.key_hint_popup(tab).expect("the list");
    assert_eq!(view.headings[0], (0, "Resource Monitor".to_string()));
    assert!(view.headings.len() > 1, "the motions under their own");
    app.parts.last_frame.key_hint = Some(view);
    let drawn = draw(&mut app, &window);
    assert!(drawn.iter().any(|text| text == "Vim Motions"), "{drawn:?}");

    for typed in "/read".chars() {
        app.route_key(true, Key::plain(KeyCode::Char(typed)));
    }
    app.route_key(true, Key::plain(KeyCode::Enter));
    let drawn = draw(&mut app, &window);
    assert!(drawn.iter().any(|text| text == "Read Again"), "{drawn:?}");
    assert!(!drawn.iter().any(|text| text == "Vim Motions"), "{drawn:?}");
    assert!(
        drawn.iter().any(|text| text.starts_with("/read")),
        "{drawn:?}"
    );

    app.route_key(true, Key::plain(KeyCode::Escape));
    assert!(app.parts.key_help.is_some(), "Esc clears the filter first");
    let drawn = draw(&mut app, &window);
    assert!(drawn.iter().any(|text| text == "Vim Motions"), "{drawn:?}");
    app.route_key(true, Key::plain(KeyCode::Escape));
    assert!(app.parts.key_help.is_none(), "then puts the list away");
}

#[test]
fn test_the_browser_chord_pressed_twice_puts_it_away() {
    let mut app = App::new();
    app.open_file_browser();
    assert!(app.parts.picker().is_some());
    app.open_file_browser();
    assert!(
        app.parts.picker().is_none(),
        "the same chord toggles it off"
    );
}

#[test]
fn test_a_super_chord_and_a_shifted_enter_are_not_the_plain_keys_to_an_editor() {
    let (mut app, pane) = app_with_open_editor();
    let super_x = Key {
        sup: true,
        ..press(KeyCode::Char('x'))
    };
    assert!(!app.offer_key_to_editor(pane, &super_x), "s-x is not x");
    let shifted_enter = Key {
        shift: true,
        ..press(KeyCode::Enter)
    };
    assert!(!app.offer_key_to_editor(pane, &shifted_enter));
    assert!(app.offer_key_to_editor(pane, &press(KeyCode::Char('x'))));
}

#[test]
fn test_declined_key_falls_through_to_the_host() {
    let (mut app, pane) = app_with_open_editor();
    assert!(app.offer_key_to_editor(pane, &press(KeyCode::Char('x'))));
    assert!(!app.offer_key_to_editor(pane, &press(KeyCode::Char('z'))));
}

#[test]
fn test_a_pane_with_no_editor_is_never_offered_an_editor_key() {
    // Keys for an uncovered pane must reach its terminal, so the lookup has
    // to miss rather than find some other pane's editor.
    let (mut app, covered) = app_with_open_editor();
    let other = TabId(covered.0 + 1);
    assert!(!app.offer_key_to_editor(other, &press(KeyCode::Char('x'))));
}

#[test]
fn test_alt_z_toggles_wrapping_without_reaching_the_editor() {
    // Wrapping belongs to the pane rather than any one editor, so the host
    // spends the toggle itself: the key is claimed rather than declined,
    // which would otherwise hand it to the ordinary keymap.
    let (mut app, pane) = app_with_open_editor();
    let mut key = press(KeyCode::Char('z'));
    key.alt = true;
    let wraps = |app: &App| app.open_tabs.page(&pane).expect("the editor").view.wrap;
    assert!(wraps(&app), "wrapping is on to begin with");
    assert!(app.offer_key_to_editor(pane, &key), "the toggle is spent");
    assert!(!wraps(&app), "for this tab");
    assert!(app.offer_key_to_editor(pane, &key));
    assert!(wraps(&app));
}

#[test]
fn test_alt_z_in_a_text_editor_toggles_its_own_wrap_and_leaves_the_panes() {
    // The text editor wraps its own text; the pane's wrap does nothing to
    // it, so the toggle went nowhere while the host spent it first.
    let dir = std::env::temp_dir().join(format!("winter-alt-z-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("long.txt");
    std::fs::write(&file, "x".repeat(400)).expect("file");
    let mut app = App::new();
    let editor = winter_text::TextEditor::new(file, None).expect("opens");
    let tab = app.show_editor(EditorKind::Text, Box::new(editor));
    let mut key = press(KeyCode::Char('z'));
    key.alt = true;
    let pane_wraps = |app: &App| app.open_tabs.page(&tab).expect("the editor").view.wrap;
    let before = pane_wraps(&app);
    assert!(
        app.offer_key_to_editor(tab, &key),
        "the text editor takes it"
    );
    assert_eq!(pane_wraps(&app), before, "the pane's wrap is left alone");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_a_key_the_editor_takes_over_a_selection_acts_on_its_rows_and_ends_it() {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let mut app = App::new();
    let tab = app.show_editor(
        EditorKind::Git,
        Box::new(SelectingEditor(Rc::clone(&heard))),
    );
    app.start_editor_cursor(tab);
    assert!(app.handle_editor_cursor_key(&press(KeyCode::Char('s'))));
    assert_eq!(heard.borrow().as_slice(), [RangeInclusive::new(0, 0)]);
    assert!(app.host.editor_cursor.is_none(), "the selection is over");
}

#[test]
fn test_an_editor_the_keyboard_leaves_for_another_pane_saves_and_keeps_its_mode() {
    let (mut app, editing, beside, file) = app_editing_beside_another("save-pane");
    let mode = mode_of(&mut app, editing);
    assert_eq!(
        std::fs::read_to_string(&file).expect("read"),
        "one\n",
        "not saved while typing"
    );
    app.set_focus(beside);
    assert_eq!(
        std::fs::read_to_string(&file).expect("read"),
        "zone\n",
        "saved on leaving"
    );
    assert!(
        !app.open_tabs
            .page_mut(&editing)
            .expect("an editor")
            .page
            .as_editor()
            .is_some_and(|editor| editor.is_dirty())
    );
    assert_eq!(
        mode_of(&mut app, editing),
        mode,
        "still in the mode it was typed in"
    );
    let _ = std::fs::remove_dir_all(file.parent().expect("dir"));
}

#[test]
fn test_an_editor_the_keyboard_comes_back_to_is_in_normal_mode() {
    use winter_model::modal::EditMode;

    let (mut app, editing, beside, file) = app_editing_beside_another("normal-back");
    assert_eq!(mode_of(&mut app, editing), Some(EditMode::Insert));
    app.set_focus(beside);
    app.set_focus(editing);
    assert_eq!(
        mode_of(&mut app, editing),
        Some(EditMode::Normal),
        "back from a pane"
    );
    app.open_tabs
        .page_mut(&editing)
        .expect("an editor")
        .page
        .on_key(&press(KeyCode::Char('i')));
    app.input.focus.window = false;
    app.sync_focus_reports();
    app.input.focus.window = true;
    app.sync_focus_reports();
    assert_eq!(
        mode_of(&mut app, editing),
        Some(EditMode::Normal),
        "back from a window"
    );
    let _ = std::fs::remove_dir_all(file.parent().expect("dir"));
}

#[test]
fn test_an_editor_saves_when_the_window_loses_the_keyboard() {
    let (mut app, _, _, file) = app_editing_beside_another("save-window");
    app.input.focus.window = false;
    app.sync_focus_reports();
    assert_eq!(std::fs::read_to_string(&file).expect("read"), "zone\n");
    let _ = std::fs::remove_dir_all(file.parent().expect("dir"));
}

#[test]
fn test_a_file_changed_on_disk_is_not_saved_over_on_leaving() {
    let (mut app, editing, beside, file) = app_editing_beside_another("save-stale");
    // Something else writes the file; the stamp moves on.
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&file, "theirs, longer\n").expect("write");
    app.set_focus(beside);
    assert_eq!(
        std::fs::read_to_string(&file).expect("read"),
        "theirs, longer\n",
        "left for a save that asks"
    );
    assert!(
        app.open_tabs
            .page_mut(&editing)
            .expect("an editor")
            .page
            .as_editor()
            .is_some_and(|editor| editor.is_dirty())
    );
    let _ = std::fs::remove_dir_all(file.parent().expect("dir"));
}

#[test]
fn test_a_deadline_an_editor_calls_off_is_no_longer_waited_on() {
    let (waited, _, later) = waited_on_after_deferring(true);
    assert_eq!(waited, Some(later), "the called-off deadline is dropped");
    let (waited, first, _) = waited_on_after_deferring(false);
    assert_eq!(waited, Some(first), "one not called off is kept, as before");
}

#[test]
fn test_ctrl_shift_k_in_a_text_editor_deletes_the_line_and_keeps_the_tab() {
    let dir = std::env::temp_dir().join(format!("winter-delete-lines-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "one\ntwo\nthree\n").expect("file");
    let mut app = App::new();
    let editor = winter_text::TextEditor::new(file, None).expect("opens");
    let tab = app.show_editor(EditorKind::Text, Box::new(editor));
    let chord = Key {
        ctrl: true,
        shift: true,
        ..press(KeyCode::Char('k'))
    };
    app.route_key(true, chord);
    app.route_key(false, chord);
    let text = app
        .open_tabs
        .page(&tab)
        .and_then(|slot| slot.page.as_editor()?.document())
        .map(|(_, text)| text);
    assert_eq!(text.as_deref(), Some("two\nthree"), "the line, not the tab");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_ctrl_backspace_deletes_a_word_in_insert_mode_through_the_window() {
    let dir = std::env::temp_dir().join(format!("winter-c-bs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("cbs.txt");
    std::fs::write(&file, "one two three\n").expect("file");
    let mut app = App::new();
    let editor = winter_text::TextEditor::new(file, None).expect("opens");
    let tab = app.show_editor(EditorKind::Text, Box::new(editor));
    // Enter Insert mode by typing, then kill a word back with C-Backspace.
    app.route_key(true, Key::plain(KeyCode::Char('A')));
    app.route_key(true, Key::with_ctrl(KeyCode::Backspace));
    let text = app
        .open_tabs
        .page(&tab)
        .and_then(|slot| slot.page.as_editor()?.document())
        .map(|(_, text)| text);
    // `A` appends at the end of the line, so the text is "one two threeA\n";
    // killing a word back takes "threeA" with the newline it ran into.
    assert_eq!(text.as_deref(), Some("one two "), "the word before went");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_the_settings_filter_leaves_the_tab_keys_to_the_window() {
    use crate::editors::settings::SettingsEditor;
    use misty::testing::TestWindow;
    use misty::{Input, Key as MistyKey, KeyCode as MistyCode, Mods};
    let mut app = App::new();
    let terminal = app.layout().focused();
    app.open_settings();
    let settings = app.layout().focused();
    assert_ne!(settings, terminal);
    let mut window = TestWindow::new(1200, 800);
    let slot = app.open_tabs.page_mut(&settings).expect("the page");
    slot.page.with_kind_mut(|page: &mut SettingsEditor| {
        let slash = Input::Key(MistyKey::new(MistyCode::Char('/'), Mods::NONE));
        page.handle(&slash, &mut window.cx());
    });
    assert_eq!(
        app.open_tabs
            .page(&settings)
            .map(|slot| slot.page.status().mode),
        Some(Some(winter_model::modal::EditMode::Insert)),
        "typing into the filter"
    );
    let ctrl = |c| Key {
        ctrl: true,
        ..press(KeyCode::Char(c))
    };
    app.route_key(true, ctrl('['));
    assert_eq!(app.layout().focused(), terminal, "C-[ to the tab before");
    app.route_key(true, ctrl(']'));
    assert_eq!(app.layout().focused(), settings, "C-] back");
}

#[test]
fn test_window_keys_stay_the_window_s_even_while_typing_in_an_editor() {
    let dir = std::env::temp_dir().join(format!("winter-pane-key-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("a.txt");
    std::fs::write(&file, "ABC DEF\n").expect("file");
    let mut app = App::new();
    let left = app.layout().focused();
    app.layout_mut()
        .split(Direction::Vertical, SPLIT_RATIO, TabId(77));
    app.layout_mut().focus(left);
    app.open_path_editor(OpenTarget::file(file));
    let editor = app.layout().focused();
    let hit = |app: &mut App, key: Key| {
        app.route_key(true, key);
        app.route_key(false, key);
    };
    hit(&mut app, press(KeyCode::Char('i')));
    // `M-l` lowercases a word in Cherry's Emacs keys, and moves to the
    // pane on the right in Winter's.
    hit(
        &mut app,
        Key {
            alt: true,
            ..press(KeyCode::Char('l'))
        },
    );
    assert_ne!(
        app.layout().focused(),
        editor,
        "on to the pane on the right"
    );
    assert!(
        !app.open_tabs
            .editor_buffers()
            .any(|(_, held)| held.editor.borrow().is_dirty()),
        "the word left as it was"
    );
    // `C-j` breaks the line in Cherry's, and shows the Floating Terminal in
    // Winter's.
    app.layout_mut().focus(editor);
    hit(
        &mut app,
        Key {
            ctrl: true,
            ..press(KeyCode::Char('j'))
        },
    );
    assert!(
        app.floating_terminal_shown().is_some(),
        "the Floating Terminal shown"
    );
    assert!(
        !app.open_tabs
            .editor_buffers()
            .any(|(_, held)| held.editor.borrow().is_dirty()),
        "no line broken"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page that counts how often it is asked to read again.
struct ReadsAgain(std::rc::Rc<std::cell::Cell<usize>>);

impl Page for ReadsAgain {
    fn on_shown(&mut self) -> EditorOutcome {
        EditorOutcome::Consumed
    }

    fn navigate(&mut self, _nav: Nav) -> EditorOutcome {
        EditorOutcome::Ignored
    }

    fn title(&self) -> String {
        "reads".to_string()
    }

    fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
        Frame::default()
    }

    fn on_key(&mut self, _key: &Key) -> EditorOutcome {
        EditorOutcome::Ignored
    }

    fn read_again(&mut self) -> Option<EditorOutcome> {
        self.0.set(self.0.get() + 1);
        Some(EditorOutcome::Consumed)
    }
}

#[test]
fn test_m_s_r_reads_a_page_again_but_not_in_a_terminal() {
    let alt_shift_r = winter_model::input::table::keys("M-S-r").expect("a chord")[0];
    let mut app = App::new();
    let terminal_tab = app.layout().focused();
    crate::window::test_support::terminal_in(&mut app, terminal_tab);
    let read = std::rc::Rc::new(std::cell::Cell::new(0));
    app.show_page(
        EditorKind::BuiltIn("sys"),
        Box::new(ReadsAgain(std::rc::Rc::clone(&read))),
    );
    app.route_key(true, alt_shift_r);
    assert_eq!(read.get(), 1, "the page in front reads again");
    app.layout_mut().focus(terminal_tab);
    app.route_key(true, alt_shift_r);
    assert_eq!(read.get(), 1, "a terminal's program keeps the key");
}

/// Show the Resource Monitor, a built-in tool's page, and say its tab.
fn show_resource_monitor(app: &mut App) -> TabId {
    let kind = EditorKind::BuiltIn("sys");
    let page = app.built_page(kind).expect("the Resource Monitor");
    app.show_page(kind, page)
}
