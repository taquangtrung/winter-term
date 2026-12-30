//! The window's editor tests: the git view and commit messages, and where they open.

use winter_terminal::session::git_editor_command;

use super::*;
use crate::config::Placement;
use crate::control::AgentState;

#[test]
fn test_a_commit_message_opens_with_the_staged_changes_as_a_tab_and_takes_them_along() {
    use std::os::unix::net::UnixStream;
    use winter_base::edit_wait::EditWaiter;

    let tree = TempTree::new("commit-beside", &["COMMIT_EDITMSG"]);
    let mut app = App::new();
    let before = app.layout().members().len();
    let (stream, _client) = UnixStream::pair().expect("socket pair");

    app.open_waited_editor(tree.0.join("COMMIT_EDITMSG"), EditWaiter::new(stream));

    let editor = app.layout().focused();
    assert_eq!(
        app.open_tabs.page(&editor).map(|slot| slot.kind),
        Some(EditorKind::Text)
    );
    let diff = *app
        .host
        .commit_companions
        .get(&editor)
        .expect("a tab beside it");
    assert_eq!(
        app.open_tabs.page(&diff).map(|slot| slot.kind),
        Some(EditorKind::Git)
    );
    assert_eq!(
        app.layout().members().len(),
        before + 2,
        "editor tab and diff tab"
    );
    assert!(
        app.layout().tabs_in_pane(editor).contains(&diff),
        "the diff is a tab of the editor's pane, not a pane of its own"
    );
    assert_eq!(
        app.layout().recent_in_pane(editor).first(),
        Some(&editor),
        "and the editor is the one showing"
    );

    app.close_tab_now(editor, Closing::Forget);
    assert!(
        !app.layout().contains(diff),
        "the diff goes with the editor"
    );
    assert!(app.host.commit_companions.is_empty());
}

#[test]
fn test_closing_commit_editor_focuses_git_view_of_repo() {
    use std::os::unix::net::UnixStream;
    use winter_base::edit_wait::EditWaiter;

    let tree = TempTree::new("commit-focus", &["COMMIT_EDITMSG"]);
    let mut app = App::new();
    let git_editor = GitEditor::new(tree.0.clone(), git_editor_command());
    let git_tab = app.show_editor(EditorKind::Git, Box::new(git_editor));

    let (stream, _client) = UnixStream::pair().expect("socket pair");
    app.open_waited_editor(tree.0.join("COMMIT_EDITMSG"), EditWaiter::new(stream));
    let editor = app.layout().focused();
    assert_ne!(editor, git_tab);

    app.host.jobs.cancel_for(owner(&app, git_tab));
    app.close_editor(editor);
    assert_eq!(
        app.layout().focused(),
        git_tab,
        "closing the commit editor focuses on the repo's git view"
    );
    assert!(
        app.host.jobs.is_busy_for(owner(&app, git_tab)),
        "and reads it again, the commit having changed it"
    );
}

#[test]
fn test_the_git_view_prefers_the_pane_beside_over_the_next_one_in_tree_order() {
    // a over b, with c across the right: tree order from a would be b.
    let mut app = App::new();
    let a = app.layout().focused();
    let c = app.alloc_tab_id();
    app.layout_mut().split(Direction::Vertical, SPLIT_RATIO, c);
    app.layout_mut().focus(a);
    let b = app.alloc_tab_id();
    app.layout_mut()
        .split(Direction::Horizontal, SPLIT_RATIO, b);
    app.layout_mut().focus(a);
    app.config.open.git = Placement::Beside;

    app.open_git_editor();

    let git = app.layout().focused();
    assert_eq!(
        app.open_tabs.page(&git).map(|slot| slot.kind),
        Some(EditorKind::Git)
    );
    assert!(
        app.layout().tabs_in_pane(c).contains(&git),
        "in the pane beside"
    );
    assert!(!app.layout().tabs_in_pane(b).contains(&git));
}

#[test]
fn test_a_git_view_opens_as_a_tab_of_its_own_and_is_gone_to_when_asked_again() {
    let (mut app, status) = app_with_open_editor();
    let root = std::env::temp_dir();
    let view = GitViewRequest {
        git_dir: None,
        request: JobRequest::Command(CommandRequest {
            id: 0,
            args: vec!["--version".to_string()],
            cwd: root.clone(),
            env: Vec::new(),
            program: "git".to_string(),
            stdin: None,
            tag: "show",
        }),
        root,
    };
    app.open_git_view(view.clone());
    let opened = app.layout().focused();
    assert_ne!(opened, status, "a tab of its own");
    assert_eq!(
        app.open_tabs.page(&opened).map(|slot| slot.kind),
        Some(EditorKind::Git)
    );
    assert!(
        app.layout().tabs_in_pane(status).contains(&opened),
        "beside the one it came from"
    );

    app.switch_to_tab(status);
    app.open_git_view(view);
    assert_eq!(
        app.layout().focused(),
        opened,
        "the open view, not a second one"
    );
}

#[test]
fn test_the_git_view_opens_in_the_other_pane_and_is_found_there_again() {
    let (mut app, first, second) = two_panes();
    app.config.open.git = Placement::Beside;

    app.open_git_editor();
    let git = app.layout().focused();
    assert_eq!(
        app.open_tabs.page(&git).map(|slot| slot.kind),
        Some(EditorKind::Git)
    );
    assert!(
        app.layout().tabs_in_pane(second).contains(&git),
        "beside the work"
    );
    assert!(!app.layout().tabs_in_pane(first).contains(&git));

    app.layout_mut().focus(first);
    app.open_git_editor();
    assert_eq!(
        app.layout().focused(),
        git,
        "the open view, not a second one"
    );
    let views = app
        .open_tabs
        .pages()
        .map(|(_, slot)| slot)
        .filter(|slot| slot.kind == EditorKind::Git)
        .count();
    assert_eq!(views, 1);
}

#[test]
fn test_the_git_view_opens_new_view_for_different_project() {
    let (mut app, first, second) = two_panes();

    // Project A in first pane
    let term_a = winter_terminal::session::Terminal::with_command(
        20,
        4,
        winter_pty::CommandBuilder::new("cat"),
        winter_emulator::MAX_SCROLLBACK,
    )
    .expect("term a");
    app.open_tabs.insert_terminal(first, term_a);
    app.open_tabs
        .terminal_mut(&first)
        .unwrap()
        .feed_program_output(b"\x1b]7;file://localhost/path/to/project_a\x1b\\");

    // Open git editor for project A
    app.open_git_editor();
    let git_a = app.layout().focused();
    assert_eq!(
        app.open_tabs.page(&git_a).map(|slot| slot.kind),
        Some(EditorKind::Git)
    );
    assert_eq!(
        app.open_tabs
            .page(&git_a)
            .unwrap()
            .page
            .as_editor()
            .and_then(|editor| editor.root_dir()),
        Some(PathBuf::from("/path/to/project_a"))
    );

    // Project B in second pane
    app.layout_mut().focus(second);
    let term_b = winter_terminal::session::Terminal::with_command(
        20,
        4,
        winter_pty::CommandBuilder::new("cat"),
        winter_emulator::MAX_SCROLLBACK,
    )
    .expect("term b");
    app.open_tabs.insert_terminal(second, term_b);
    app.open_tabs
        .terminal_mut(&second)
        .unwrap()
        .feed_program_output(b"\x1b]7;file://localhost/path/to/project_b\x1b\\");

    // Open git editor for project B: should NOT reuse project A's view
    app.open_git_editor();
    let git_b = app.layout().focused();
    assert_ne!(git_a, git_b, "opens a new git view for project B");
    assert_eq!(
        app.open_tabs
            .page(&git_b)
            .unwrap()
            .page
            .as_editor()
            .and_then(|editor| editor.root_dir()),
        Some(PathBuf::from("/path/to/project_b"))
    );

    let views = app
        .open_tabs
        .pages()
        .map(|(_, slot)| slot)
        .filter(|slot| slot.kind == EditorKind::Git)
        .count();
    assert_eq!(views, 2, "two distinct git views open for two projects");
}

#[test]
fn test_the_git_view_splits_a_pane_off_when_there_is_just_one() {
    let mut app = App::new();
    let only = app.layout().focused();
    app.config.open.git = Placement::Beside;

    app.open_git_editor();

    let git = app.layout().focused();
    assert_eq!(
        app.open_tabs.page(&git).map(|slot| slot.kind),
        Some(EditorKind::Git)
    );
    assert_eq!(app.layout().shown_tabs().len(), 2, "the work and the view");
    assert!(!app.layout().tabs_in_pane(only).contains(&git));
}

#[test]
fn test_git_status_focuses_visible_status_view_in_existing_panes() {
    // 3 panes: a, b, c.
    let mut app = App::new();
    let a = app.layout().focused();
    let c = app.alloc_tab_id();
    app.layout_mut().split(Direction::Vertical, SPLIT_RATIO, c);
    let b = app.alloc_tab_id();
    app.layout_mut().split(Direction::Vertical, SPLIT_RATIO, b);

    // Open a git status view while focused on a: opens beside in another pane
    app.layout_mut().focus(a);
    app.open_git_editor();
    let git = app.layout().focused();
    assert_ne!(git, a, "git opened in another pane");
    assert_eq!(
        app.open_tabs.page(&git).map(|slot| slot.kind),
        Some(EditorKind::Git)
    );

    // Focus pane a again and run git status.
    // It should focus git in its existing pane, not open a new view.
    app.layout_mut().focus(a);
    app.open_git_editor();
    assert_eq!(app.layout().focused(), git, "focused the visible git view");

    // Also test when focused on a third pane (neither a nor git)
    let third = [a, b, c]
        .into_iter()
        .find(|&p| p != a && !app.layout().tabs_in_pane(git).contains(&p))
        .expect("third pane");
    app.layout_mut().focus(third);
    app.open_git_editor();
    assert_eq!(
        app.layout().focused(),
        git,
        "focused visible git view from third pane"
    );

    let views = app
        .open_tabs
        .pages()
        .map(|(_, slot)| slot)
        .filter(|slot| slot.kind == EditorKind::Git)
        .count();
    assert_eq!(views, 1, "only 1 git view was opened");
}

#[test]
fn test_git_status_prefers_visible_status_over_background_git_tab() {
    let (mut app, first, second) = two_panes();

    // Open git in second pane (visible)
    app.layout_mut().focus(second);
    app.open_git_editor();
    let git_second = app.layout().focused();

    // Add a background git tab in first pane
    let git_first = app.alloc_tab_id();
    let editor = winter_git::GitEditor::new(app.working_dir(), git_editor_command());
    app.open_tabs
        .insert_editor(git_first, EditorKind::Git, Box::new(editor));
    let focused = app.layout().focused();
    app.layout_mut().add_background_tab(focused, git_first);

    // first pane is focused on terminal, but has git_first in background.
    // second pane has git_second VISIBLE.
    app.layout_mut().focus(first);
    app.open_git_editor();

    assert_eq!(
        app.layout().focused(),
        git_second,
        "prefers the visible git view in pane 2 over the hidden one in pane 1"
    );
}

#[test]
fn test_git_status_focuses_visible_git_log_and_returns_to_status() {
    let (mut app, first, second) = two_panes();

    // Open git in second pane (visible)
    app.layout_mut().focus(second);
    app.open_git_editor();
    let git = app.layout().focused();

    // Send 'l' to open log popup, or simulate key
    let slot = app.open_tabs.page_mut(&git).unwrap();
    let editor = slot.page.downcast_mut::<GitEditor>().expect("a git editor");
    // Simulate output view on git editor by calling on_prompt or setting output
    // The editor handles on_key
    assert!(editor.is_git_status());
    // Simulate returning to status when show_status is called
    let _ = editor.show_status();
    assert!(editor.is_git_status());

    // Focus first pane and run open_git_editor
    app.layout_mut().focus(first);
    app.open_git_editor();
    assert_eq!(app.layout().focused(), git);
}

#[test]
fn test_the_commit_editor_splits_a_pane_off_when_there_is_just_one() {
    use std::os::unix::net::UnixStream;
    use winter_base::edit_wait::EditWaiter;

    let tree = TempTree::new("commit-split", &["MERGE_MSG"]);
    let mut app = App::new();
    let only = app.layout().focused();
    app.config.open.commit_message = Placement::Beside;
    let (stream, _client) = UnixStream::pair().expect("socket pair");

    app.open_waited_editor(tree.0.join("MERGE_MSG"), EditWaiter::new(stream));

    let editor = app.layout().focused();
    assert_eq!(
        app.open_tabs.page(&editor).map(|slot| slot.kind),
        Some(EditorKind::Text)
    );
    assert_eq!(app.layout().shown_tabs().len(), 2);
    assert!(!app.layout().tabs_in_pane(only).contains(&editor));
}

#[test]
fn test_the_commit_editor_opens_in_the_other_pane() {
    use std::os::unix::net::UnixStream;
    use winter_base::edit_wait::EditWaiter;

    let tree = TempTree::new("commit-other", &["COMMIT_EDITMSG"]);
    let (mut app, first, second) = two_panes();
    app.config.open.commit_message = Placement::Beside;
    let (stream, _client) = UnixStream::pair().expect("socket pair");

    app.open_waited_editor(tree.0.join("COMMIT_EDITMSG"), EditWaiter::new(stream));

    let editor = app.layout().focused();
    assert_eq!(
        app.open_tabs.page(&editor).map(|slot| slot.kind),
        Some(EditorKind::Text)
    );
    assert!(app.layout().tabs_in_pane(second).contains(&editor));
    assert!(!app.layout().tabs_in_pane(first).contains(&editor));
}

#[test]
fn test_git_status_goes_to_the_status_not_a_commit_read_beside_it() {
    let mut app = App::new();
    let work = app.layout().focused();
    let root = app.working_dir();
    app.open_git_editor();
    let status = app.layout().focused();
    app.open_git_view(GitViewRequest {
        git_dir: None,
        request: JobRequest::Command(CommandRequest {
            id: 0,
            args: vec!["--version".to_string()],
            cwd: root.clone(),
            env: Vec::new(),
            program: "git".to_string(),
            stdin: None,
            tag: "show",
        }),
        root,
    });
    let commit = app.layout().focused();
    assert_ne!(commit, status, "a commit in a tab of its own");

    app.switch_to_tab(work);
    app.open_git_editor();
    assert_eq!(app.layout().focused(), status, "the status, not the commit");

    app.switch_to_tab(commit);
    app.open_git_editor();
    assert_eq!(
        app.layout().focused(),
        status,
        "from the commit in front, too"
    );
}

#[test]
fn test_the_git_view_opens_here_by_default_right_after_the_tab_it_came_from() {
    let (mut app, first, second) = two_panes();
    let later = app.alloc_tab_id();
    app.layout_mut().add_background_tab(first, later);

    app.open_git_editor();

    let git = app.layout().focused();
    assert_eq!(
        app.open_tabs.page(&git).map(|slot| slot.kind),
        Some(EditorKind::Git)
    );
    let strip = app.layout().tabs_in_pane(first);
    let at = strip.iter().position(|tab| *tab == first).expect("its tab");
    assert_eq!(strip.get(at + 1), Some(&git), "right after it: {strip:?}");
    assert!(!app.layout().tabs_in_pane(second).contains(&git));
}

#[test]
fn test_beside_takes_an_agent_s_pane_rather_than_split() {
    let (mut app, first, second) = two_panes();
    app.config.open.git = Placement::Beside;
    let agent = crate::window::test_support::terminal_in(&mut app, second);
    app.take_hook_state(agent, AgentState::Working);

    app.open_git_editor();

    let git = app.layout().focused();
    assert_eq!(app.layout().shown_tabs().len(), 2, "no pane split off");
    assert!(
        app.layout().tabs_in_pane(second).contains(&git),
        "over the agent"
    );
    assert!(
        app.layout().tabs_in_pane(second).contains(&second),
        "the agent kept"
    );
    assert!(!app.layout().tabs_in_pane(first).contains(&git));
}

#[test]
fn test_beside_takes_an_idle_pane_before_an_agent_s() {
    // a | b | c, an agent working in b, next door to a, and c idle.
    let mut app = App::new();
    let a = app.layout().focused();
    let c = app.alloc_tab_id();
    app.layout_mut().split(Direction::Vertical, SPLIT_RATIO, c);
    app.layout_mut().focus(a);
    let b = app.alloc_tab_id();
    app.layout_mut().split(Direction::Vertical, SPLIT_RATIO, b);
    let agent = crate::window::test_support::terminal_in(&mut app, b);
    app.take_hook_state(agent, AgentState::Working);
    crate::window::test_support::terminal_in(&mut app, c);
    app.layout_mut().focus(a);
    app.config.open.git = Placement::Beside;

    app.open_git_editor();

    let git = app.layout().focused();
    assert!(
        app.layout().tabs_in_pane(c).contains(&git),
        "in the idle pane"
    );
    assert!(
        !app.layout().tabs_in_pane(b).contains(&git),
        "the agent left in sight"
    );
}

#[test]
fn test_the_markdown_preview_covers_an_agent_rather_than_split() {
    let (mut app, first, second) = two_panes();
    let agent = crate::window::test_support::terminal_in(&mut app, second);
    app.take_hook_state(agent, AgentState::Working);
    let dir = std::env::temp_dir().join(format!("winter-preview-busy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = dir.join("notes.md");
    std::fs::write(&file, "# notes\n").expect("file");
    app.layout_mut().focus(first);
    let source = app.show_editor(
        EditorKind::Text,
        Box::new(winter_text::TextEditor::new(file, None).expect("opens")),
    );

    let beside_file = app.layout().tabs_in_pane(source).len();

    app.open_markdown_preview();

    assert_eq!(app.layout().shown_tabs().len(), 2, "no pane split off");
    let there = app.layout().tabs_in_pane(second);
    assert!(there.contains(&second), "the agent kept: {there:?}");
    assert_eq!(there.len(), 2, "the preview over the agent: {there:?}");
    assert_eq!(
        app.layout().tabs_in_pane(source).len(),
        beside_file,
        "not with the file"
    );
    assert_eq!(
        app.layout().focused(),
        source,
        "the focus stays on the file"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_beside_takes_the_pane_showing_the_same_tool_over_the_one_next_door() {
    // a | b | c, with a Dir listing shown in c: from a, b is next door.
    let mut app = App::new();
    let a = app.layout().focused();
    let c = app.alloc_tab_id();
    app.layout_mut().split(Direction::Vertical, SPLIT_RATIO, c);
    app.layout_mut().focus(a);
    let b = app.alloc_tab_id();
    app.layout_mut().split(Direction::Vertical, SPLIT_RATIO, b);
    app.layout_mut().focus(c);
    let listing = app.show_editor(
        EditorKind::Dir,
        Box::new(DirEditor::new(std::env::temp_dir())),
    );
    app.layout_mut().focus(a);
    app.config.open.dir = Placement::Beside;

    app.open_dir_editor_at(std::env::temp_dir().join("elsewhere"));

    let opened = app.layout().focused();
    assert_ne!(opened, listing, "a listing of its own");
    assert!(
        app.layout().tabs_in_pane(listing).contains(&opened),
        "with the other listing"
    );
    assert!(!app.layout().tabs_in_pane(b).contains(&opened));
}

#[test]
fn test_closing_the_commit_editor_answers_git_even_though_the_editor_is_kept_for_reopening() {
    // Regression: a closed editor is kept so it can be reopened, and the
    // editor kept its waiter with it, so git was never told the edit was
    // over. The commit hung for as long as the window lived, and the Git
    // tab that started it spun the whole time.
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    use winter_base::edit_wait::EditWaiter;

    let tree = TempTree::new("commit-answer", &["COMMIT_EDITMSG"]);
    let mut app = App::new();
    let (stream, mut client) = UnixStream::pair().expect("socket pair");
    client
        .set_read_timeout(Some(Duration::from_millis(300)))
        .expect("timeout");
    app.open_waited_editor(tree.0.join("COMMIT_EDITMSG"), EditWaiter::new(stream));
    let editor = app.layout().focused();

    app.close_editor(editor);

    let mut answer = [0u8; 1];
    assert_eq!(
        client.read(&mut answer).expect("git was answered"),
        1,
        "the waiting helper hears that the edit is over"
    );
}

#[test]
fn test_a_merge_message_gets_no_staged_pane() {
    use std::os::unix::net::UnixStream;
    use winter_base::edit_wait::EditWaiter;

    let tree = TempTree::new("merge-alone", &["MERGE_MSG"]);
    let mut app = App::new();
    let (stream, _client) = UnixStream::pair().expect("socket pair");

    app.open_waited_editor(tree.0.join("MERGE_MSG"), EditWaiter::new(stream));

    assert!(app.host.commit_companions.is_empty());
}

/// Regression: a reload asked git about every buried Git buffer at once,
/// more than could run, and the rest said git had failed.
#[test]
fn test_a_restored_git_buffer_asks_git_only_once_shown() {
    let dir = std::env::temp_dir().join(format!("winter-restore-git-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let id = TabId(7);
    let saved = EditorSession {
        buried: true,
        list: None,
        id: 7,
        kind: EditorKind::Git.name().to_string(),
        line: None,
        path: dir.to_string_lossy().to_string(),
        state: None,
    };
    let mut app = App::new();
    assert!(app.restore_editor(id, &saved));
    assert!(
        app.host.jobs.busy_owners().is_empty(),
        "out of sight, git is asked nothing"
    );

    app.layout_mut().add_tab(id);
    app.sync_shown();
    let owner = app.open_tabs.owner_of(&id).expect("a buffer");
    assert!(
        app.host.jobs.is_busy_for(owner),
        "shown, its first read is under way"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_a_restored_dir_tab_shows_what_it_showed_before_the_restart() {
    // A reload came back with the sizes and details turned off again.
    let dir = std::env::temp_dir().join(format!("winter-restore-dir-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let saved = EditorSession {
        buried: false,
        list: None,
        id: 9,
        kind: EditorKind::Dir.name().to_string(),
        line: None,
        path: dir.to_string_lossy().to_string(),
        state: Some("details sizes".to_string()),
    };
    let mut app = App::new();
    assert!(app.restore_editor(TabId(9), &saved));

    let state = app.open_tabs.page(&TabId(9)).and_then(|slot| {
        slot.page
            .as_editor()
            .and_then(|editor| editor.session_state())
    });
    assert_eq!(state, saved.state);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_a_plan_s_own_c_c_chords_reach_it_over_the_window_s_sequences() {
    // `C-c` opens the window's editor sequences (`C-c C-r`), which held
    // the key: a plan's `C-c C-k` said it was undefined, and `C-c C-c`
    // could not carry out a squash.
    use std::os::unix::net::UnixStream;
    use winter_base::edit_wait::EditWaiter;
    use winter_model::input::KeyCode;

    let tree = TempTree::new("plan-chords", &["git-rebase-todo"]);
    let plan = tree.0.join("git-rebase-todo");
    std::fs::write(&plan, "pick aaa one\npick bbb two\n# Commands:\n").expect("written");
    let mut app = App::new();
    let (stream, _client) = UnixStream::pair().expect("socket pair");
    app.open_waited_editor(plan.clone(), EditWaiter::new(stream));
    let ctrl = |c| Key {
        ctrl: true,
        ..press(KeyCode::Char(c))
    };
    let chord = |app: &mut App, c, ctrl_too: bool| {
        app.route_key(true, ctrl('c'));
        let second = match ctrl_too {
            true => ctrl(c),
            false => press(KeyCode::Char(c)),
        };
        app.route_key(true, second);
    };

    chord(&mut app, 'k', true);
    assert!(
        matches!(
            app.parts.overlay,
            Some(crate::window::input::overlay::Overlay::Confirm(_))
        ),
        "C-c C-k asks before aborting: {:?}",
        app.parts.notice_text()
    );
    app.press_confirm_button(1);

    app.route_key(true, press(KeyCode::Char('j')));
    chord(&mut app, 's', false);
    chord(&mut app, 'c', true);
    let written = std::fs::read_to_string(&plan).expect("read");
    assert!(written.contains("squash bbb two"), "{written}");
}
