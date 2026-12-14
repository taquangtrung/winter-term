//! The window's editor tests: prompts, lists, and the close and quit questions.

use super::*;
use misty::Confirmation;

use crate::window::editor::prompt::ActionMenuCard;
use crate::window::input::overlay::Asker;
use crate::window::input::overlay::Owner;
use winter_model::editor::Nav;

#[test]
fn test_closing_a_pane_buries_its_editors_and_asks_nothing_about_them() {
    let mut app = App::new();
    let tab = app.show_editor(EditorKind::Text, Box::new(UnsavedEditor("main.rs")));
    let sibling = app.alloc_tab_id();
    app.layout_mut()
        .split(Direction::Vertical, SPLIT_RATIO, sibling);
    let buffer = buffer_of(&app, tab);

    app.close_pane(tab);
    assert!(
        app.parts.confirm_prompt().is_none(),
        "unsaved text is not lost"
    );
    assert_eq!(app.layout().shown_tabs(), vec![sibling], "the pane closed");
    assert!(app.open_tabs.buried().contains(&buffer));
    assert!(
        app.open_tabs
            .buffer_page(buffer)
            .unwrap()
            .page
            .as_editor()
            .is_some_and(|editor| editor.is_dirty())
    );
}

#[test]
fn test_kill_buffer_asks_about_unsaved_text_then_lets_it_go() {
    let mut app = App::new();
    let tab = app.show_editor(EditorKind::Text, Box::new(UnsavedEditor("main.rs")));
    let buffer = buffer_of(&app, tab);

    app.kill_buffer(buffer);
    let asked = app.parts.confirm_prompt().expect("the question is up");
    assert!(
        asked.asked.message().contains("main.rs"),
        "naming it: {}",
        asked.asked.message()
    );
    let view = app.input_view().expect("input view is up");
    assert_eq!(view.kind, Some(crate::render::NoticeKind::Warning));
    assert_eq!(view.title.as_deref(), Some("Discard Unsaved Changes?"));
    assert_eq!(
        asked.asked.message(),
        "Not saved: main.rs. Closing the buffer loses the edits."
    );
    assert_eq!(
        asked.buttons.focused(),
        0,
        "Enter gives what was asked for, as every confirmation does"
    );
    app.handle_confirm_key(&press(KeyCode::Char('n')));
    assert!(app.layout().contains(tab), "no leaves it be");

    app.kill_buffer(buffer);
    app.handle_confirm_key(&press(KeyCode::Char('y')));
    assert!(!app.layout().contains(tab));
    assert!(!app.open_tabs.is_page(&tab), "and yes lets it go");
    assert!(app.open_tabs.buried().is_empty(), "rather than burying it");
}

#[test]
fn test_quitting_asks_about_unsaved_text_in_a_buried_buffer() {
    let mut app = App::new();
    let tab = app.show_editor(EditorKind::Text, Box::new(UnsavedEditor("main.rs")));
    app.close_editor(tab);
    assert!(
        app.ask_before_quitting(),
        "the buried edits are asked about"
    );
    let asked = app.parts.confirm_prompt().expect("the question is up");
    assert!(
        asked.asked.message().contains("main.rs"),
        "naming it: {}",
        asked.asked.message()
    );
}

#[test]
fn test_closing_a_tab_with_a_program_running_asks_first_and_yes_ends_it() {
    let mut idle = App::new();
    let tab = terminal_buffer(&mut idle, false);
    assert!(
        !idle.ask_before_closing_tab(tab),
        "a shell at its prompt just closes"
    );
    assert!(!idle.buries(tab, Closing::Keep), "having nothing to keep");

    let (mut app, _, other) = two_panes();
    let tab = terminal_buffer(&mut app, true);
    assert!(
        !app.buries(tab, Closing::Keep),
        "a program in no mux session of its own ends with its tab"
    );
    app.close_tab(tab);
    assert!(app.layout().contains(tab), "asked, not closed");
    let asked = app.parts.confirm_prompt().expect("asked");
    assert!(
        asked.asked.message().starts_with("Still running: "),
        "naming the program: {}",
        asked.asked.message()
    );
    assert_eq!(asked.then, Asker::Window(PendingClose::Tab(tab)));
    app.handle_confirm_key(&press(KeyCode::Char('n')));
    assert!(app.layout().contains(tab), "no leaves it be");

    app.close_tab(tab);
    app.handle_confirm_key(&press(KeyCode::Char('y')));
    assert!(app.open_tabs.terminal(&tab).is_none(), "yes ends it");
    assert!(app.open_tabs.buried().is_empty(), "rather than burying it");
    assert_eq!(app.layout().members(), [other]);

    let mut busy = App::new();
    let tab = terminal_buffer(&mut busy, true);
    let tab = buffer_of(&busy, tab);
    busy.kill_buffer(tab);
    let label = busy
        .parts
        .confirm_prompt()
        .expect("asked")
        .asked
        .message()
        .to_string();
    assert!(label.starts_with("Still running: "), "label: {label}");
    assert!(
        label.ends_with("Closing the terminal stops it."),
        "label: {label}"
    );
    let title = busy.input_view().and_then(|view| view.title);
    assert_eq!(
        title.as_deref(),
        Some("Stop Running Program?"),
        "a program, not unsaved edits"
    );
    let yes = busy
        .input_view()
        .and_then(|view| view.buttons.first().map(|button| button.text.clone()));
    assert_eq!(
        yes.as_deref(),
        Some("Stop"),
        "the yes button says what it does"
    );
    let focused = busy
        .parts
        .confirm_prompt()
        .map(|prompt| prompt.buttons.focused());
    assert_eq!(
        focused,
        Some(0),
        "Enter stops it: stopping it is what killing the terminal asks"
    );
    assert_eq!(
        busy.parts
            .confirm_prompt()
            .map(|prompt| prompt.then.clone()),
        Some(Asker::Window(PendingClose::Kill(tab)))
    );
}

#[test]
fn test_a_buried_program_runs_on_comes_back_and_is_killed_from_burial() {
    let (mut app, _, other) = two_panes();
    let tab = terminal_buffer(&mut app, true);
    let buffer = buffer_of(&app, tab);

    // Put aside as a workspace switch puts it.
    app.close_tab_now(tab, Closing::Park);
    assert!(!app.layout().contains(tab), "the tab closed");
    assert_eq!(app.open_tabs.buried(), [buffer]);
    assert!(
        app.open_tabs
            .terminal_of_mut(buffer)
            .is_some_and(|terminal| terminal.is_alive()),
        "its program runs on"
    );

    app.show_buffer(buffer);
    assert_eq!(
        focused_buffer(&app),
        Some(buffer),
        "back from the buffer list"
    );
    assert!(app.open_tabs.buried().is_empty());

    let tab = app.layout().focused();
    app.close_tab_now(tab, Closing::Park);
    app.kill_buffer(buffer);
    app.handle_confirm_key(&Key::plain(KeyCode::Char('y')));
    assert!(app.open_tabs.terminal_of(buffer).is_none(), "killed");
    assert!(app.open_tabs.buried().is_empty());
    assert_eq!(app.layout().members(), [other]);
}

#[test]
fn test_a_buried_terminal_whose_shell_exits_goes() {
    // Regression: the reaper took a dead tab no pane shows for one in a
    // workspace put aside, found none, and left it to be reaped every frame.
    let (mut app, _, _) = two_panes();
    let tab = app.layout().focused();
    let mut terminal = winter_terminal::session::Terminal::with_command(
        20,
        4,
        winter_pty::CommandBuilder::new("true"),
        winter_emulator::MAX_SCROLLBACK,
    )
    .expect("test pane spawn");
    terminal.feed_program_output(b"\x1b[?1049h");
    app.open_tabs.insert_terminal(tab, terminal);
    let buffer = buffer_of(&app, tab);
    app.close_tab_now(tab, Closing::Park);
    assert_eq!(app.open_tabs.buried(), [buffer]);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app
        .open_tabs
        .terminal_of_mut(buffer)
        .is_some_and(|terminal| terminal.is_alive())
    {
        assert!(std::time::Instant::now() < deadline, "`true` exits");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.reap_dead_panes();
    assert!(
        app.open_tabs.terminal_of(buffer).is_none(),
        "the dead buffer goes"
    );
    assert!(app.open_tabs.buried().is_empty());
}

#[test]
fn test_quitting_with_a_program_running_asks_and_a_yes_goes_through_without_asking_again() {
    let mut app = App::new();
    terminal_buffer(&mut app, true);

    assert!(app.ask_before_quitting());
    assert_eq!(
        app.parts.confirm_prompt().map(|prompt| prompt.then.clone()),
        Some(Asker::Window(PendingClose::Quit))
    );
    assert!(!app.runtime.exit.requested, "nothing has been closed yet");

    app.handle_confirm_key(&Key::plain(KeyCode::Char('y')));

    assert!(app.runtime.exit.requested);
    assert!(
        app.runtime.exit.quit_confirmed,
        "the quit that follows is not asked about again"
    );
}

#[test]
fn test_quitting_asks_about_a_program_running_in_a_floating_terminal() {
    let mut app = App::new();
    let mut terminal = winter_terminal::session::Terminal::with_command(
        20,
        4,
        winter_pty::CommandBuilder::new("cat"),
        winter_emulator::MAX_SCROLLBACK,
    )
    .expect("test terminal spawn");
    terminal.feed_program_output(b"\x1b[?1049h");
    app.show_floating_for(None, terminal);
    app.hide_floating_terminal();
    assert!(
        app.ask_before_quitting(),
        "its program would end with the window"
    );
}

#[test]
fn test_quitting_declined_keeps_the_window() {
    let mut app = App::new();
    terminal_buffer(&mut app, true);
    app.ask_before_quitting();

    app.handle_confirm_key(&Key::plain(KeyCode::Char('n')));

    assert!(!app.runtime.exit.requested);
    assert!(!app.runtime.exit.quit_confirmed);
    assert!(app.parts.confirm_prompt().is_none());
}

#[test]
fn test_quitting_an_idle_window_asks_nothing() {
    let mut app = App::new();
    terminal_buffer(&mut app, false);
    assert!(!app.ask_before_quitting());
}

#[test]
fn test_the_last_shell_exiting_with_unsaved_edits_keeps_the_window() {
    // The dead last tab asked to quit, the quit asked about the buried
    // edits, and declining left the dead tab to ask again every frame.
    let mut app = crate::window::test_support::app_with_tabs(1);
    let shell = app.layout().shown_tabs()[0];
    let unsaved = app.show_editor(EditorKind::Text, Box::new(UnsavedEditor("notes")));
    let buffer = buffer_of(&app, unsaved);
    app.close_tab_now(unsaved, Closing::Keep);
    assert_eq!(
        app.open_tabs.buried(),
        [buffer],
        "the edits are buried, not lost"
    );
    crate::window::test_support::insert_dead_pane(&mut app, shell);
    app.reap_dead_panes();
    assert!(!app.runtime.exit.requested, "no quit to ask about");
    let members = app.layout().members();
    assert_eq!(members.len(), 1);
    assert_ne!(members[0], shell, "a fresh shell took the dead one's place");
    assert!(app.open_tabs.terminal(&members[0]).is_some());
}

#[test]
fn test_saying_yes_to_closing_the_last_tab_still_asks_about_buried_edits() {
    // The yes about the tab was taken as a yes to the quit, so buried
    // edits went with the window unasked.
    let mut app = crate::window::test_support::app_with_tabs(1);
    let unsaved = app.show_editor(EditorKind::Text, Box::new(UnsavedEditor("notes")));
    app.close_tab_now(unsaved, Closing::Keep);
    let last = app.layout().shown_tabs()[0];
    app.answer_close_prompt(PendingClose::Tab(last), true);
    assert!(app.runtime.exit.requested, "the last tab closing quits");
    assert!(
        !app.runtime.exit.quit_confirmed,
        "but the quit is still asked about"
    );
}

#[test]
fn test_a_close_question_goes_with_the_tab_it_was_about() {
    // Regression: the question went when its tab did, but what it would
    // close stayed pending, and the next editor question answered was
    // taken as the answer to it.
    let (mut app, asking, heard) = app_asking();
    app.parts.overlay = None;
    let unsaved = app.show_editor(EditorKind::Text, Box::new(WaitedEditor));
    assert!(app.ask_before_closing_tab(unsaved));
    app.close_tab_now(unsaved, Closing::Keep);
    assert!(
        app.parts.confirm_prompt().is_none(),
        "nothing left to ask about"
    );

    app.offer_key_to_editor(asking, &press(KeyCode::Char('x')));
    answer(&mut app, "y");
    assert_eq!(heard.borrow().as_slice(), [Some("seedy".to_string())]);
    assert!(!app.runtime.exit.requested);
}

#[test]
fn test_an_editor_question_cannot_hide_the_hosts_close_question() {
    let (mut app, asking, heard) = app_asking();
    app.parts.overlay = None;
    let unsaved = app.show_editor(EditorKind::Text, Box::new(WaitedEditor));
    assert!(app.ask_before_closing_tab(unsaved));

    app.offer_key_to_editor(asking, &press(KeyCode::Char('x')));
    assert!(
        app.parts.confirm_prompt().is_some(),
        "the host's question stays up"
    );
    assert_eq!(
        heard.borrow().as_slice(),
        [None],
        "and the editor hears that its own went unanswered"
    );
}

#[test]
fn test_the_hosts_question_waits_for_the_editor_question_it_finds_open() {
    // The editor's question stays up until it is answered, and is never
    // dropped for the close question, which opens after it.
    let (mut app, _, heard) = app_asking();
    let unsaved = app.show_editor(EditorKind::Text, Box::new(WaitedEditor));
    assert!(app.ask_before_closing_tab(unsaved));
    assert!(
        app.parts.editor_prompt().is_some(),
        "the editor's question stays"
    );
    assert!(heard.borrow().is_empty(), "and is not answered for it");
    app.handle_prompt_key(&press(KeyCode::Escape));
    app.open_held_dialog();
    assert!(
        app.parts.confirm_prompt().is_some(),
        "the close question follows"
    );
}

#[test]
fn test_a_reload_over_unsaved_edits_asks_first_and_a_yes_carries_it_out() {
    // Regression: a reload, from the palette or another process, dropped
    // edits on no disk without asking.
    let mut app = App::new();
    assert!(
        !app.ask_before_reloading(),
        "nothing to lose, nothing asked"
    );
    app.show_editor(EditorKind::Text, Box::new(UnsavedEditor("main.rs")));
    assert!(app.ask_before_reloading());
    let label = app
        .parts
        .confirm_prompt()
        .expect("asked")
        .asked
        .message()
        .to_string();
    assert!(label.contains("main.rs"), "label: {label}");

    app.handle_confirm_key(&press(KeyCode::Char('y')));
    assert!(app.runtime.exit.reload_pending, "the reload goes ahead");
    assert!(app.runtime.exit.reload_confirmed, "without asking again");
}

#[test]
fn test_turning_an_extension_off_offers_a_reload_once_and_never_reloads_alone() {
    let mut app = App::new();
    app.config.extensions = vec![("probe".to_string(), false)];
    app.offer_reload_for_extensions();
    assert!(app.parts.confirm_prompt().is_some(), "offered");
    assert!(!app.runtime.exit.reload_pending, "not reloaded alone");
    app.handle_confirm_key(&press(KeyCode::Escape));
    assert!(!app.runtime.exit.reload_pending, "later");
    app.offer_reload_for_extensions();
    assert!(
        app.parts.confirm_prompt().is_none(),
        "the same change offered once"
    );

    app.config.extensions = vec![("probe".to_string(), true)];
    app.offer_reload_for_extensions();
    assert!(app.parts.confirm_prompt().is_none(), "back as it runs");
    app.config.extensions = vec![("probe".to_string(), false)];
    app.offer_reload_for_extensions();
    app.handle_confirm_key(&press(KeyCode::Char('y')));
    assert!(app.runtime.exit.reload_pending, "reloaded once asked");
    assert!(
        !app.runtime.exit.reload_confirmed,
        "asking about what it would lose"
    );
}

#[test]
fn test_a_prompt_starts_holding_its_initial_text() {
    let (app, _, _) = app_asking();
    let view = app.input_view().expect("a dialog");
    assert_eq!(view.input.as_deref(), Some("seed"));
    assert_eq!(view.label, "Name", "the label's separator is the layout's");
}

#[test]
fn test_a_question_answered_by_one_key_offers_no_line_to_type_on() {
    // A caret on a line that cannot be typed into invites typing into it.
    let text = input_dialog("Name: ", "seed", 4, PromptMode::Text, Vec::new());
    assert_eq!(text.input.as_deref(), Some("seed"));

    let (mut app, pane, _) = app_asking();
    let asked = Confirmation::destructive("Delete Entries?", "Deletes 3 entries.", "Delete");
    app.act_on_editor_outcome(pane, EditorOutcome::Confirm(asked.clone()));
    let confirm = app.input_view().expect("the confirmation");
    assert_eq!(confirm.input, None);
    assert_eq!(confirm.confirmation, Some(asked), "drawn as misty's own");
    assert_eq!(confirm.buttons.len(), 2, "its yes and Cancel");
    assert!(confirm.buttons[0].focused, "the yes is focused");
}

#[test]
fn test_typing_edits_the_prompt_and_enter_delivers_the_answer() {
    let (mut app, pane, heard) = app_asking();
    app.handle_prompt_key(&press(KeyCode::Backspace));
    app.handle_prompt_key(&press(KeyCode::Char('!')));
    assert_eq!(
        app.input_view().and_then(|view| view.input).as_deref(),
        Some("see!")
    );

    app.handle_prompt_key(&press(KeyCode::Enter));
    assert!(
        app.parts.editor_prompt().is_none(),
        "the prompt closes on Enter"
    );
    assert!(app.open_tabs.is_page(&pane), "and the page stays open");
    assert_eq!(heard.borrow().as_slice(), [Some("see!".to_string())]);
}

#[test]
fn test_a_prompt_answer_takes_the_emacs_editing_keys() {
    let (mut app, _pane, heard) = app_asking();
    let ctrl = |c| Key {
        ctrl: true,
        ..press(KeyCode::Char(c))
    };
    app.handle_prompt_key(&ctrl('a'));
    app.handle_prompt_key(&press(KeyCode::Char('>')));
    assert_eq!(
        app.input_view().map(|view| view.caret),
        Some(1),
        "the caret is mid-line"
    );
    app.handle_prompt_key(&ctrl('k'));
    app.handle_prompt_key(&ctrl('y'));
    app.handle_prompt_key(&press(KeyCode::Enter));
    assert_eq!(heard.borrow().as_slice(), [Some(">seed".to_string())]);
}

#[test]
fn test_confirmation_prompt_tab_switches_buttons_and_enter_submits_focused() {
    let (mut app, pane, heard) = app_asking();
    let asked = Confirmation::destructive("Delete File?", "It is lost.", "Delete");
    app.act_on_editor_outcome(pane, EditorOutcome::Confirm(asked));
    heard.borrow_mut().clear();
    let view = app.input_view().expect("confirmation dialog");
    assert_eq!(view.buttons.len(), 2);
    assert!(view.buttons[0].focused, "the yes starts focused");

    // Tab moves focus to Cancel
    app.handle_confirm_key(&press(KeyCode::Tab));
    let view = app.input_view().expect("still open");
    assert!(!view.buttons[0].focused);
    assert!(view.buttons[1].focused, "Cancel is now focused");

    // Enter submits the focused button: Cancel, a no
    app.handle_confirm_key(&press(KeyCode::Enter));
    assert!(app.input_view().is_none(), "dialog closed");
    assert_eq!(heard.borrow().as_slice(), [None], "declined via Cancel");

    // Its letter answers at once, and the editor hears the yes
    app.act_on_editor_outcome(
        pane,
        EditorOutcome::Confirm(Confirmation::new("Rename?", "", "Rename")),
    );
    app.handle_confirm_key(&press(KeyCode::Char('r')));
    assert_eq!(heard.borrow().as_slice(), [None, Some("y".to_string())]);
}

#[test]
fn test_a_confirmation_put_away_unanswered_tells_its_editor_no() {
    // Esc via the window's own dismissal, or the tab's question asked
    // again, leaves no editor waiting on an answer that never comes.
    let (mut app, pane, heard) = app_asking();
    let asked = Confirmation::new("Go?", "", "Go");
    app.act_on_editor_outcome(pane, EditorOutcome::Confirm(asked));
    heard.borrow_mut().clear();
    app.dismiss_overlay();
    assert_eq!(heard.borrow().as_slice(), [None]);
}

#[test]
fn test_close_prompt_tab_switches_buttons_and_enter_submits_focused() {
    let mut app = App::new();
    let tab = app.show_editor(EditorKind::Text, Box::new(WaitedEditor));
    app.close_pane(tab);
    assert!(app.parts.confirm_prompt().is_some());
    let view = app.input_view().expect("dialog open");
    assert!(
        view.buttons[0].focused,
        "the yes starts focused, as every confirmation's does"
    );

    // Tab moves to Cancel
    app.handle_confirm_key(&press(KeyCode::Tab));
    let view = app.input_view().expect("dialog stays open");
    assert!(view.buttons[1].focused, "Cancel is now focused");

    // Enter on Cancel cancels the close
    app.handle_confirm_key(&press(KeyCode::Enter));
    assert!(app.parts.confirm_prompt().is_none(), "dialog closed");
    assert_eq!(app.layout().shown_tabs().len(), 1, "pane was not closed");
}

#[test]
fn test_close_prompt_mouse_click() {
    let mut app = App::new();
    let tab = app.show_editor(EditorKind::Text, Box::new(WaitedEditor));
    let sibling = app.alloc_tab_id();
    app.layout_mut()
        .split(Direction::Vertical, SPLIT_RATIO, sibling);

    app.close_pane(tab);
    assert!(app.parts.confirm_prompt().is_some());
    let view = app.input_view().expect("dialog open");
    assert!(view.buttons[0].focused, "the yes starts focused");

    // Click button 1 (No) cancels the close
    app.click_dialog_button(1);
    assert!(
        app.parts.confirm_prompt().is_none(),
        "dialog closed on click"
    );
    assert_eq!(app.layout().shown_tabs().len(), 2, "pane was kept");

    // Try again with click button 0 (Yes)
    app.close_pane(tab);
    assert!(app.parts.confirm_prompt().is_some());
    app.click_dialog_button(0);
    assert!(
        app.parts.confirm_prompt().is_none(),
        "dialog closed on Yes click"
    );
    assert_eq!(app.layout().shown_tabs(), vec![sibling], "pane was closed");
}

#[test]
fn test_up_brings_back_the_last_answer_to_the_same_question() {
    let (mut app, pane, heard) = app_asking();
    app.handle_prompt_key(&press(KeyCode::Char('!')));
    app.handle_prompt_key(&press(KeyCode::Enter));
    let asked = || winter_model::editor::PromptRequest {
        initial: String::new(),
        label: "Name: ".to_string(),
        mode: PromptMode::Text,
        tag: "ask",
    };
    app.act_on_editor_outcome(pane, EditorOutcome::Prompt(asked()));
    app.handle_prompt_key(&press(KeyCode::Up));
    assert_eq!(
        app.input_view().and_then(|view| view.input).as_deref(),
        Some("seed!")
    );
    app.handle_prompt_key(&press(KeyCode::Down));
    assert_eq!(
        app.input_view().and_then(|view| view.input).as_deref(),
        Some("")
    );
    app.handle_prompt_key(&press(KeyCode::Up));
    app.handle_prompt_key(&press(KeyCode::Enter));
    assert_eq!(heard.borrow().len(), 2);
}

#[test]
fn test_up_in_the_tree_s_field_brings_back_the_last_answer() {
    use crate::window::frame::view_tree::test_support;
    let (mut app, pane, heard) = app_asking();
    answer(&mut app, "!");
    let asked = winter_model::editor::PromptRequest {
        initial: String::new(),
        label: "Name: ".to_string(),
        mode: PromptMode::Text,
        tag: "ask",
    };
    app.act_on_editor_outcome(pane, EditorOutcome::Prompt(asked));
    let mut window = misty::testing::TestWindow::new(1000, 700);
    test_support::press(&mut app, &mut window, &["<up>"]);
    let drawn = test_support::draw(&mut app, &window);
    assert!(drawn.iter().any(|text| text.contains("seed!")), "{drawn:?}");
    test_support::press(&mut app, &mut window, &["RET"]);
    assert_eq!(heard.borrow().last(), Some(&Some("seed!".to_string())));
}

#[test]
fn test_a_secret_prompt_shows_dots_and_is_never_recalled() {
    let (mut app, pane, heard) = app_asking();
    app.handle_prompt_key(&press(KeyCode::Escape));
    let secret = || winter_model::editor::PromptRequest {
        initial: String::new(),
        label: "Password: ".to_string(),
        mode: PromptMode::Secret,
        tag: "ask",
    };
    app.act_on_editor_outcome(pane, EditorOutcome::Prompt(secret()));
    for c in "pw".chars() {
        app.handle_prompt_key(&press(KeyCode::Char(c)));
    }
    assert_eq!(
        app.input_view().and_then(|view| view.input).as_deref(),
        Some("••"),
        "how much is typed shows, never what"
    );
    app.handle_prompt_key(&press(KeyCode::Enter));
    assert_eq!(heard.borrow().last(), Some(&Some("pw".to_string())));

    // The same question asked in the open finds nothing to bring back.
    let text = winter_model::editor::PromptRequest {
        mode: PromptMode::Text,
        ..secret()
    };
    app.act_on_editor_outcome(pane, EditorOutcome::Prompt(text));
    app.handle_prompt_key(&press(KeyCode::Up));
    assert_eq!(
        app.input_view().and_then(|view| view.input).as_deref(),
        Some(""),
        "a password is not kept to be brought back"
    );
}

#[test]
fn test_the_space_bar_types_a_space_into_a_prompt() {
    // Regression: it has a key code of its own, which the prompt did not
    // match, so a search or a name could not hold a space.
    let (mut app, _pane, _heard) = app_asking();
    app.handle_prompt_key(&press(KeyCode::Space));
    app.handle_prompt_key(&press(KeyCode::Char('x')));
    assert_eq!(
        app.input_view().and_then(|view| view.input).as_deref(),
        Some("seed x")
    );
}

#[test]
fn test_a_list_answers_the_editor_the_way_a_prompt_does() {
    // The palette stands in for the prompt when the answer is one of a
    // known set: what is chosen comes back under the same tag.
    let (mut app, pane, heard) = app_asking();
    app.parts.overlay = None;
    app.act_on_editor_outcome(
        pane,
        EditorOutcome::Pick(winter_model::editor::PickRequest {
            icons: Vec::new(),
            items: vec!["main".to_string(), "feature".to_string()],
            label: "Checkout".to_string(),
            placeholder: String::new(),
            placement: winter_model::editor::PickPlacement::Centered,
            tag: "ask",
        }),
    );
    assert!(app.parts.picker().is_some(), "the list is showing");
    assert_eq!(
        app.parts.picker().map(|picker| picker.view().title),
        Some("Checkout".to_string()),
        "and it says what it is a list of"
    );

    app.answer_editor_pick(Some("feature".to_string()));
    assert!(
        app.parts.editor_pick().is_none(),
        "the question is answered"
    );
    assert_eq!(heard.borrow().as_slice(), [Some("feature".to_string())]);
}

#[test]
fn test_a_list_an_action_menu_asked_for_is_drawn_on_its_card() {
    let (mut app, pane, _heard) = app_asking();
    app.parts.overlay = None;
    let card = (260.0, 180.0, 480.0, 360.0);
    app.parts.action_menu_card = Some(ActionMenuCard {
        rect: card,
        tab: pane,
    });
    app.act_on_editor_outcome(pane, EditorOutcome::Pick(checkout_pick()));
    assert_eq!(
        app.parts.picker_owner(),
        Some(Owner::Card(ActionMenuCard {
            rect: card,
            tab: pane
        }))
    );
    assert!(
        app.parts.action_menu_card.is_none(),
        "the card is spent on the one list"
    );
}

#[test]
fn test_a_question_an_action_menu_asked_opens_on_its_card() {
    let (mut app, pane, _heard) = app_asking();
    app.parts.overlay = None;
    let card = (260.0, 180.0, 480.0, 360.0);
    app.parts.action_menu_card = Some(ActionMenuCard {
        rect: card,
        tab: pane,
    });
    app.act_on_editor_outcome(
        pane,
        EditorOutcome::Prompt(PromptRequest {
            initial: String::new(),
            label: "Create and checkout: ".to_string(),
            mode: PromptMode::Text,
            tag: "ask",
        }),
    );
    assert_eq!(app.input_view().and_then(|view| view.card), Some(card));
    assert!(
        app.parts.action_menu_card.is_none(),
        "spent, so a list asked after the answer opens where lists open"
    );
}

#[test]
fn test_another_editors_action_menu_card_is_not_taken() {
    let (mut app, pane, _heard) = app_asking();
    app.parts.overlay = None;
    let other = app.alloc_tab_id();
    app.parts.action_menu_card = Some(ActionMenuCard {
        rect: (260.0, 180.0, 480.0, 360.0),
        tab: other,
    });
    app.act_on_editor_outcome(pane, EditorOutcome::Pick(checkout_pick()));
    assert_eq!(app.parts.editor_pick().and_then(|pick| pick.origin), None);
}

#[test]
fn test_a_dropdown_hangs_under_the_header_part_pressed_and_only_a_dropdown() {
    let (mut app, pane, _heard) = app_asking();
    app.parts.overlay = None;
    let part = (600.0, 30.0, 52.0);
    app.input.pointer.pressed_header_part = Some(part);
    let dropdown = winter_model::editor::PickRequest {
        placement: winter_model::editor::PickPlacement::HeaderPart,
        ..checkout_pick()
    };
    app.act_on_editor_outcome(pane, EditorOutcome::Pick(dropdown));
    assert_eq!(
        app.parts.editor_pick().and_then(|pick| pick.header_part),
        Some(part)
    );
    assert!(app.input.pointer.pressed_header_part.is_none(), "spent");

    app.answer_editor_pick(None);
    app.input.pointer.pressed_header_part = Some(part);
    app.act_on_editor_outcome(pane, EditorOutcome::Pick(checkout_pick()));
    assert_eq!(
        app.parts.editor_pick().and_then(|pick| pick.header_part),
        None,
        "a centred list hangs from nothing"
    );
}

/// A list of branches to check out, as the git editor asks for one.
fn checkout_pick() -> winter_model::editor::PickRequest {
    winter_model::editor::PickRequest {
        icons: Vec::new(),
        items: vec!["main".to_string(), "feature".to_string()],
        label: "Checkout".to_string(),
        placeholder: String::new(),
        placement: winter_model::editor::PickPlacement::Centered,
        tag: "ask",
    }
}

#[test]
fn test_a_list_closed_without_choosing_says_so() {
    let (mut app, pane, heard) = app_asking();
    app.parts.overlay = None;
    app.act_on_editor_outcome(
        pane,
        EditorOutcome::Pick(winter_model::editor::PickRequest {
            icons: Vec::new(),
            items: vec!["main".to_string()],
            label: "Checkout".to_string(),
            placeholder: String::new(),
            placement: winter_model::editor::PickPlacement::Centered,
            tag: "ask",
        }),
    );
    app.answer_editor_pick(None);
    assert_eq!(heard.borrow().as_slice(), [None]);
}

#[test]
fn test_escape_cancels_a_prompt_and_says_so() {
    // The editor has to hear the cancellation, not just stop hearing: an
    // operation waiting on an answer would otherwise stay half-started.
    let (mut app, _, heard) = app_asking();
    app.handle_prompt_key(&press(KeyCode::Escape));
    assert!(app.parts.editor_prompt().is_none());
    assert_eq!(heard.borrow().as_slice(), [None]);
}

#[test]
fn test_closing_the_editor_takes_its_question_with_it() {
    // A prompt left behind would deliver its answer to an editor that is gone,
    // or worse, to whatever editor opened next in that pane.
    let (mut app, pane, heard) = app_asking();
    assert!(app.parts.editor_prompt().is_some());
    app.close_editor(pane);
    assert!(app.parts.editor_prompt().is_none());
    assert!(heard.borrow().is_empty(), "and answers nothing");
}

#[test]
fn test_a_window_command_a_file_s_editor_asks_for_leaves_it_open() {
    // A file's editor opening its preview or building its document is not
    // done with the file, as the command list is once a command is picked.
    let mut app = App::new();
    let dir = std::env::temp_dir().join(format!("winter-run-here-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("a.md");
    std::fs::write(&file, "# hi\n").expect("file");
    let editor = winter_text::TextEditor::new(file, None).expect("opens");
    let tab = app.show_editor(EditorKind::Text, Box::new(editor));
    app.act_on_editor_outcome(
        tab,
        EditorOutcome::RunActionHere("preview_markdown".to_string()),
    );
    assert!(app.open_tabs.is_page(&tab), "the file's tab is still open");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_a_page_s_path_shows_a_sibling_page_in_its_own_tab() {
    let mut app = App::new();
    app.open_proc_editor();
    let processes = app.page_tab(EditorKind::Proc).expect("the Process Monitor");
    let place = app
        .layout()
        .members()
        .iter()
        .position(|tab| *tab == processes);
    let tabs = app.layout().members().len();
    app.act_on_editor_outcome(
        processes,
        EditorOutcome::RunActionInPlace("ports_monitor".to_string()),
    );
    let ports = app.page_tab(EditorKind::Ports).expect("the Port Monitor");
    assert_eq!(
        app.page_tab(EditorKind::Proc),
        None,
        "the one it came from closed"
    );
    assert_eq!(app.layout().members().len(), tabs, "no tab more");
    assert_eq!(
        app.layout().members().iter().position(|tab| *tab == ports),
        place,
        "in its place"
    );
    assert_eq!(app.layout().focused(), ports);
}

#[test]
fn test_a_sibling_page_open_elsewhere_comes_into_the_tab_its_path_left() {
    let mut app = App::new();
    app.open_ports_editor();
    let ports = app.page_tab(EditorKind::Ports).expect("the Port Monitor");
    app.open_proc_editor();
    let processes = app.page_tab(EditorKind::Proc).expect("the Process Monitor");
    let tabs = app.layout().members().len();
    app.act_on_editor_outcome(
        processes,
        EditorOutcome::RunActionInPlace("ports_monitor".to_string()),
    );
    assert_eq!(
        app.page_tab(EditorKind::Ports),
        Some(ports),
        "the same tab, no copy"
    );
    assert_eq!(app.page_tab(EditorKind::Proc), None);
    assert_eq!(app.layout().members().len(), tabs - 1);
    assert_eq!(app.layout().focused(), ports, "shown where the user was");
}

#[test]
fn test_a_dialog_stays_up_when_another_editor_asks_something() {
    let mut app = App::new();
    let tab = app.show_editor(EditorKind::Text, Box::new(UnsavedEditor("main.rs")));
    let other = app.show_editor(EditorKind::Text, Box::new(UnsavedEditor("notes")));
    let ask = |title: &str| EditorOutcome::Confirm(Confirmation::new(title, "", "Go"));
    app.act_on_editor_outcome(tab, ask("First?"));
    app.act_on_editor_outcome(other, ask("Second?"));
    let title = app
        .parts
        .confirm_prompt()
        .map(|prompt| prompt.asked.title().to_string());
    assert_eq!(
        title.as_deref(),
        Some("First?"),
        "the first question is still up"
    );
}

#[test]
fn test_a_dialog_of_the_window_s_own_waits_for_the_open_one() {
    let mut app = App::new();
    let tab = app.show_editor(EditorKind::Text, Box::new(UnsavedEditor("main.rs")));
    app.kill_buffer(buffer_of(&app, tab));
    assert!(app.parts.confirm_prompt().is_some());
    app.open_overlay(crate::window::Overlay::ThemeName(
        winter_field::Field::line(""),
    ));
    assert!(
        app.parts.confirm_prompt().is_some(),
        "the open dialog stays"
    );
    app.handle_confirm_key(&press(KeyCode::Char('c')));
    assert!(app.parts.confirm_prompt().is_none(), "c cancels");
    app.open_held_dialog();
    assert!(
        app.parts.theme_name_input().is_some(),
        "the held one opens after"
    );
}

/// An editor asking a query replace's question, sharing each answer it hears.
struct QueryingEditor {
    heard: Rc<RefCell<Vec<Option<String>>>>,
}

impl Page for QueryingEditor {
    fn navigate(&mut self, _nav: Nav) -> EditorOutcome {
        EditorOutcome::Ignored
    }

    fn title(&self) -> String {
        "Querying".to_string()
    }

    fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
        Frame::new(vec![vec![Span::plain("querying")]])
    }

    fn on_key(&mut self, _key: &Key) -> EditorOutcome {
        EditorOutcome::Prompt(PromptRequest {
            initial: String::new(),
            label: "Replace this one? ".to_string(),
            mode: PromptMode::QueryReplace,
            tag: "query",
        })
    }

    fn on_prompt(&mut self, reply: PromptReply) -> EditorOutcome {
        self.heard.borrow_mut().push(reply.answer);
        EditorOutcome::Consumed
    }
}

impl Editor for QueryingEditor {}

#[test]
fn test_a_click_on_a_query_replace_button_answers_as_its_key_does() {
    // Regression: only a yes/no confirmation's buttons took a click, so a
    // query replace's Yes, No, All, and Stop were drawn but did nothing.
    let mut app = App::new();
    let heard: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
    let tab = app.show_editor(
        EditorKind::List,
        Box::new(QueryingEditor {
            heard: Rc::clone(&heard),
        }),
    );
    for (button, answer) in [(0, "y"), (1, "n"), (2, "!"), (3, "q")] {
        app.offer_key_to_editor(tab, &press(KeyCode::Char('x')));
        assert!(app.parts.dialog_open(), "the question is up");
        app.click_dialog_button(button);
        assert!(!app.parts.dialog_open(), "a click answers it");
        assert_eq!(heard.borrow().last(), Some(&Some(answer.to_string())));
    }
}
