//! The listing's tests.

use super::*;
use keys::{Act, EDIT_KEYS, KEYS, SECTIONS};
use notice::DirNotice;
use sizes::{MAX_KEPT_SIZES, SharedSizes, SizeEntry};
use std::fs;
use winter_model::editor::test_support::{
    assert_catches_up_when_shown, assert_navigates, assert_shows_search,
};
use winter_model::editor::{DirTotal, FileOps, JobRequest, JumpPreview, Nav};
use winter_model::input::KeyCode;
use winter_model::input::table;
use winter_model::modal::EditMode;
use winter_model::paint::{GutterLane, IconKind};

/// A temporary tree that removes itself on drop.
struct TempTree(PathBuf);

impl TempTree {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("winter-dirpage-{tag}-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn dir(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(&path).expect("temp subdir");
        path
    }

    fn touch(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, "x").expect("temp file");
        path
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

fn press(code: KeyCode) -> Key {
    Key {
        alt: false,
        code,
        ctrl: false,
        shift: false,
        sup: false,
    }
}

fn alt(code: KeyCode) -> Key {
    Key {
        alt: true,
        code,
        ctrl: false,
        shift: false,
        sup: false,
    }
}

fn alt_shift(code: KeyCode) -> Key {
    Key {
        shift: true,
        sup: false,
        ..alt(code)
    }
}

fn ctrl(code: KeyCode) -> Key {
    Key {
        alt: false,
        code,
        ctrl: true,
        shift: false,
        sup: false,
    }
}

/// Toggle the name editor: `C-S-e` opens it, and again saves and leaves it.
fn toggle_edit(editor: &mut DirEditor) -> EditorOutcome {
    editor.on_key(&ctrl_shift('e'))
}

/// The listed entries, without `.` and `..`, as most tests read them.
fn listed(editor: &DirEditor) -> Vec<&Row> {
    editor.entries().collect()
}

/// The cursor among the entries, counted past `.` and `..`.
fn entry_cursor(editor: &DirEditor) -> usize {
    let nav = editor.rows.iter().take_while(|row| row.is_nav()).count();
    editor.list.cursor().saturating_sub(nav)
}

/// The name of the row under the cursor, `.` and `..` included.
fn cursor_name(editor: &DirEditor) -> String {
    editor
        .rows
        .get(editor.list.cursor())
        .map(|row| row.entry.name.clone())
        .unwrap_or_default()
}

fn selected_name(editor: &DirEditor) -> String {
    editor
        .selected()
        .map(|row| row.entry.name.clone())
        .unwrap_or_default()
}

#[test]
fn test_every_menu_entry_runs_a_key_the_listing_binds() {
    // The menu offers keys rather than commands of its own, so an entry
    // naming a chord the editor does not match is an entry that silently
    // does nothing when it is chosen. Nothing else checks the two sides
    // against each other.
    let tree = TempTree::new("menu_keys");
    tree.touch("a.txt");
    tree.dir("sub");
    let editor = DirEditor::new(tree.0.clone());

    for item in editor
        .context_items()
        .into_iter()
        .filter(|item| !item.is_separator())
    {
        let mut probe = DirEditor::new(tree.0.clone());
        assert_ne!(
            probe.on_key(&item.keys()[0]),
            EditorOutcome::Ignored,
            "the menu offers {:?}, which the listing does not bind",
            item.label
        );
    }
}

#[test]
fn test_the_menu_offers_a_directory_only_what_a_directory_can_do() {
    // Handing a directory to $EDITOR or to the system handler as if it
    // were a file is the mistake a menu built without looking at the row
    // makes.
    let tree = TempTree::new("menu_rows");
    tree.touch("a.txt");
    tree.dir("sub");
    let mut editor = DirEditor::new(tree.0.clone());

    let labels = |editor: &DirEditor| -> Vec<String> {
        editor
            .context_items()
            .into_iter()
            .map(|item| item.label)
            .collect()
    };

    while selected_name(&editor) != "sub" {
        editor.on_key(&press(KeyCode::Char('j')));
    }
    let open_in_editor = table::menu_entry(&KEYS, Act::OpenInEditor)
        .map(|(_, label)| label.to_string())
        .unwrap_or_default();
    assert!(!labels(&editor).contains(&open_in_editor));

    while selected_name(&editor) != "a.txt" {
        editor.on_key(&press(KeyCode::Char('j')));
    }
    assert!(labels(&editor).contains(&open_in_editor));
}

#[test]
fn test_the_listing_navigates_to_its_ends_and_by_pages() {
    let tree = TempTree::new("navigates");
    for at in 0..60 {
        tree.touch(&format!("{at:02}.txt"));
    }
    let mut editor = DirEditor::new(tree.0.clone());
    editor.content(20, 80, false);
    assert_navigates(&mut editor, |editor| editor.list.cursor());
    editor.navigate(Nav::Bottom);
    assert_eq!(selected_name(&editor), "59.txt");
    editor.navigate(Nav::Top);
    assert_eq!(cursor_name(&editor), ".", "the top is `.`");
}

#[test]
fn test_opening_a_directory_scrolls_its_children_into_a_short_pane() {
    // Unfolding at the bottom of the pane used to leave the children
    // below the fold: the cursor stayed on the directory, which was
    // already visible, so nothing scrolled.
    let tree = TempTree::new("reveal");
    tree.dir("a-first");
    tree.dir("b-second");
    let last = tree.dir("c-last");
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        fs::write(last.join(name), "x").expect("child");
    }
    let mut editor = DirEditor::new(tree.0.clone());

    // A pane with room for the three directories and nothing else, with
    // the cursor on the last of them.
    editor.on_key(&press(KeyCode::Char('j')));
    editor.on_key(&press(KeyCode::Char('j')));
    assert_eq!(
        selected_name(&editor),
        "c-last",
        "sorted after the other two"
    );
    editor.content(4, 80, false);
    editor.on_key(&press(KeyCode::Tab));
    let painted: Vec<String> = editor
        .content(4, 80, false)
        .rows
        .iter()
        .map(row_text)
        .collect();
    assert!(
        painted.iter().any(|row| row.contains("a.txt")),
        "the children the fold opened are on screen, got {painted:?}"
    );
}

#[test]
fn test_the_working_dir_is_the_listing_wherever_the_cursor_is() {
    // A terminal, a split, or the file browser opened from a Dir tab starts
    // in the directory it lists, not in a folder the tree has open.
    let tree = TempTree::new("working-dir");
    tree.dir("sub");
    tree.touch("sub/inner.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.content(10, 80, false);
    while selected_name(&editor) != "sub" {
        editor.on_key(&press(KeyCode::Char('j')));
    }
    assert_eq!(editor.cwd(), Some(tree.0.clone()), "on a folder");
    editor.on_key(&press(KeyCode::Tab));
    editor.on_key(&press(KeyCode::Char('j')));
    assert_eq!(selected_name(&editor), "inner.txt");
    assert_eq!(editor.cwd(), Some(tree.0.clone()), "inside an open folder");
    assert_eq!(
        editor.cursor_entry(),
        Some(tree.path("sub/inner.txt")),
        "the row, for the file browser to start on"
    );
}

#[test]
fn test_cursor_stays_inside_the_listing() {
    let tree = TempTree::new("clamp");
    tree.touch("a.txt");
    tree.touch("b.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    for _ in 0..5 {
        editor.on_key(&press(KeyCode::Char('j')));
    }
    assert_eq!(selected_name(&editor), "b.txt");
    for _ in 0..5 {
        editor.on_key(&press(KeyCode::Char('k')));
    }
    assert_eq!(cursor_name(&editor), ".", "the top is `.`");
}

#[test]
fn test_entering_a_directory_makes_it_the_root() {
    let tree = TempTree::new("descend");
    let nested = tree.dir("nested");
    fs::write(nested.join("inner.txt"), "x").expect("inner file");
    let mut editor = DirEditor::new(tree.0.clone());

    assert_eq!(
        editor.on_key(&press(KeyCode::Enter)),
        EditorOutcome::Consumed
    );
    assert_eq!(editor.root, nested);
    assert_eq!(selected_name(&editor), "inner.txt");
}

#[test]
fn test_root_dir_stays_constant_while_moving_cursor() {
    let tree = TempTree::new("root_dir_check");
    tree.dir("subfolder");
    tree.touch("readme.md");
    let mut editor = DirEditor::new(tree.0.clone());

    assert_eq!(editor.root_dir(), Some(tree.0.clone()));
    editor.on_key(&press(KeyCode::Char('j')));
    assert_eq!(editor.root_dir(), Some(tree.0.clone()));
}

#[test]
fn test_entering_a_file_asks_the_host_to_open_it() {
    let tree = TempTree::new("open");
    let file = tree.touch("readme.md");
    let mut editor = DirEditor::new(tree.0.clone());

    assert_eq!(
        editor.on_key(&press(KeyCode::Enter)),
        EditorOutcome::OpenPath(OpenTarget::file(file))
    );
}

#[test]
fn test_going_up_lands_on_the_directory_just_left() {
    // Stepping up used to reset to the first row, so `l` then `h` walked
    // away from where the user was instead of back to it.
    let tree = TempTree::new("ascend");
    tree.dir("aaa");
    let target = tree.dir("zzz");
    let mut editor = DirEditor::new(target.clone());

    editor.on_key(&press(KeyCode::Char('h')));
    assert_eq!(editor.root, tree.0);
    assert_eq!(selected_name(&editor), "zzz");
}

#[test]
fn test_going_up_from_the_filesystem_root_is_a_no_op() {
    let mut editor = DirEditor::new(PathBuf::from("/"));
    editor.on_key(&press(KeyCode::Char('h')));
    assert_eq!(editor.root, PathBuf::from("/"));
}

#[test]
fn test_the_gutter_is_one_lane_whatever_is_marked_or_changed() {
    // The same one column with nothing to show as with a mark, so the
    // listing's text never moves when the first mark arrives.
    let tree = TempTree::new("gutter-lanes");
    tree.touch("a.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(editor.gutter_lanes(), [GutterLane::Icon]);
    editor.on_key(&press(KeyCode::Char('m')));
    assert_eq!(
        editor.gutter_lanes(),
        [GutterLane::Icon],
        "still the one lane"
    );
    let frame = editor.content(10, 40, false);
    let marked = frame
        .rows
        .iter()
        .flatten()
        .any(|span| span.style == Style::Marked);
    assert!(marked, "the marked row on its band");
}

#[test]
fn test_showing_dotfiles_keeps_the_cursor_on_the_same_entry() {
    // A reload renumbers every row, so a naive toggle leaves the cursor on
    // whatever entry inherited its index.
    let tree = TempTree::new("dotfiles");
    tree.touch(".hidden");
    tree.touch("visible.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(selected_name(&editor), "visible.txt");

    editor.on_key(&press(KeyCode::Char('.')));
    assert_eq!(listed(&editor).len(), 2, "the dotfile joined the listing");
    assert_eq!(selected_name(&editor), "visible.txt");
}

#[test]
fn test_the_palette_command_shows_and_hides_dotfiles() {
    let tree = TempTree::new("dotfiles-command");
    tree.touch(".hidden");
    tree.touch("visible.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(listed(&editor).len(), 1);

    let shown = editor.run_command(winter_model::editor::TOGGLE_HIDDEN);
    assert_eq!(shown, Some(EditorOutcome::Consumed));
    assert_eq!(listed(&editor).len(), 2, "the dotfile joined the listing");
    editor.run_command(winter_model::editor::TOGGLE_HIDDEN);
    assert_eq!(listed(&editor).len(), 1, "and left it again");
}

#[test]
fn test_folding_a_directory_lists_its_children_in_place() {
    let tree = TempTree::new("fold");
    let nested = tree.dir("nested");
    fs::write(nested.join("inner.txt"), "x").expect("inner file");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::Tab));
    assert_eq!(listed(&editor).len(), 2);
    assert_eq!(
        editor.root, tree.0,
        "expanding in place never moves the root"
    );
    assert_eq!(selected_name(&editor), "nested");

    editor.on_key(&press(KeyCode::Tab));
    assert_eq!(listed(&editor).len(), 1);
}

#[test]
fn test_home_and_end_jump_to_the_ends() {
    let tree = TempTree::new("jumps");
    tree.touch("a.txt");
    tree.touch("b.txt");
    tree.touch("c.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::End));
    assert_eq!(selected_name(&editor), "c.txt");
    editor.on_key(&press(KeyCode::Home));
    assert_eq!(cursor_name(&editor), ".", "the top is `.`");
}

#[test]
fn test_a_stray_fold_sequence_is_abandoned_not_left_pending() {
    // A pending `z` that survived an unrelated key would swallow the next
    // keystroke as well.
    let tree = TempTree::new("pending");
    tree.touch("a.txt");
    tree.touch("b.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::Char('z')));
    editor.on_key(&press(KeyCode::Char('!')));
    assert!(editor.pending.is_none());
    editor.on_key(&press(KeyCode::Char('j')));
    assert_eq!(selected_name(&editor), "b.txt");
}

fn tree_with_nested_children(tag: &str) -> (TempTree, PathBuf) {
    let tree = TempTree::new(tag);
    let nested = tree.dir("nested");
    fs::write(nested.join("child-a.txt"), "x").expect("child a");
    fs::write(nested.join("child-b.txt"), "x").expect("child b");
    tree.touch("zzz-sibling.txt");
    (tree, nested)
}

#[test]
fn test_siblings_stay_inside_the_subtree_the_cursor_is_in() {
    // A naive "next row at this depth" scan walks out of an expanded
    // directory and lands in the parent's next entry instead.
    let (tree, _) = tree_with_nested_children("siblings");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Tab));
    editor.on_key(&press(KeyCode::Char('j')));
    assert_eq!(selected_name(&editor), "child-a.txt");

    editor.on_key(&alt(KeyCode::Char('n')));
    assert_eq!(selected_name(&editor), "child-b.txt");
    editor.on_key(&alt(KeyCode::Char('n')));
    assert_eq!(selected_name(&editor), "child-b.txt", "no escape upward");
    editor.on_key(&alt(KeyCode::Char('p')));
    assert_eq!(selected_name(&editor), "child-a.txt");
}

#[test]
fn test_parent_and_first_child_walk_the_tree_vertically() {
    let (tree, _) = tree_with_nested_children("vertical");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Tab));

    editor.on_key(&alt(KeyCode::Char('d')));
    assert_eq!(selected_name(&editor), "child-a.txt");
    editor.on_key(&alt(KeyCode::Char('u')));
    assert_eq!(selected_name(&editor), "nested");
    editor.on_key(&alt(KeyCode::Char('u')));
    assert_eq!(
        selected_name(&editor),
        "nested",
        "the top level has no parent"
    );
}

#[test]
fn test_h_collapses_then_steps_out_then_leaves_the_root() {
    // One key covering three cases: each must be tried in this order, or
    // collapsing a directory would also move the cursor off it.
    let (tree, _) = tree_with_nested_children("stepout");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Tab));
    editor.on_key(&press(KeyCode::Char('j')));
    assert_eq!(selected_name(&editor), "child-a.txt");

    editor.on_key(&press(KeyCode::Char('h')));
    assert_eq!(
        selected_name(&editor),
        "nested",
        "steps out to the parent row"
    );
    editor.on_key(&press(KeyCode::Char('h')));
    assert_eq!(selected_name(&editor), "nested", "collapses, staying put");
    assert_eq!(listed(&editor).len(), 2, "the children are gone");

    editor.on_key(&press(KeyCode::Char('h')));
    assert_eq!(
        editor.root,
        tree.0.parent().expect("a parent").to_path_buf()
    );
}

#[test]
fn test_history_walks_back_and_forward_through_visited_directories() {
    let (tree, nested) = tree_with_nested_children("history");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::Enter));
    assert_eq!(editor.root, nested);

    editor.on_key(&alt_shift(KeyCode::Char('b')));
    assert_eq!(editor.root, tree.0, "back returns to where it came from");
    editor.on_key(&alt_shift(KeyCode::Char('f')));
    assert_eq!(editor.root, nested, "forward undoes the step back");
}

#[test]
fn test_history_at_either_end_is_a_no_op() {
    let (tree, _) = tree_with_nested_children("history-ends");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&alt_shift(KeyCode::Char('b')));
    assert_eq!(editor.root, tree.0);
    editor.on_key(&alt_shift(KeyCode::Char('f')));
    assert_eq!(editor.root, tree.0);
}

#[test]
fn test_moving_somewhere_new_drops_the_forward_history() {
    // Otherwise `forward` points at a branch the user has left, and
    // C-i teleports somewhere unrelated.
    let (tree, nested) = tree_with_nested_children("history-branch");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Enter));
    editor.on_key(&alt_shift(KeyCode::Char('b')));
    assert!(!editor.forward.is_empty());

    editor.on_key(&press(KeyCode::Backspace));
    assert!(editor.forward.is_empty());
    editor.on_key(&alt_shift(KeyCode::Char('f')));
    assert_ne!(editor.root, nested);
}

#[test]
fn test_za_opens_one_level_then_closes_everything() {
    // One key that always does what the listing is not already showing:
    // open when shut, shut when anything is open.
    let tree = TempTree::new("fold-all");
    let nested = tree.dir("nested");
    fs::create_dir_all(nested.join("deeper")).expect("deeper dir");
    let mut editor = DirEditor::new(tree.0.clone());

    assert_eq!(listed(&editor).len(), 1);
    editor.on_key(&press(KeyCode::Char('z')));
    editor.on_key(&press(KeyCode::Char('a')));
    assert_eq!(listed(&editor).len(), 2, "nested is open, deeper is not");

    editor.on_key(&press(KeyCode::Char('z')));
    editor.on_key(&press(KeyCode::Char('a')));
    assert_eq!(listed(&editor).len(), 1, "and closed again");
}

#[test]
fn test_the_depth_keys_open_exactly_that_many_levels() {
    // Reading the whole tree to show two levels is the mistake; each depth
    // must read only as far as it shows.
    let tree = TempTree::new("depth");
    let nested = tree.dir("nested");
    fs::create_dir_all(nested.join("deeper")).expect("deeper dir");
    fs::write(nested.join("deeper").join("leaf.txt"), "x").expect("leaf");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&ctrl(KeyCode::Char('c')));
    editor.on_key(&press(KeyCode::Char('1')));
    assert_eq!(listed(&editor).len(), 2, "nested opens, deeper stays shut");

    editor.on_key(&ctrl(KeyCode::Char('c')));
    editor.on_key(&press(KeyCode::Char('2')));
    assert_eq!(listed(&editor).len(), 3, "deeper opens, showing its leaf");

    editor.on_key(&ctrl(KeyCode::Char('c')));
    editor.on_key(&press(KeyCode::Char('0')));
    assert_eq!(listed(&editor).len(), 1, "depth zero is everything closed");
}

#[test]
fn test_zu_opens_a_whole_subtree_and_zf_shuts_it() {
    let tree = TempTree::new("subtree");
    let nested = tree.dir("nested");
    fs::create_dir_all(nested.join("deeper")).expect("deeper dir");
    fs::write(nested.join("deeper").join("leaf.txt"), "x").expect("leaf");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::Char('z')));
    editor.on_key(&press(KeyCode::Char('u')));
    assert_eq!(listed(&editor).len(), 3, "the whole subtree, in one key");

    editor.on_key(&press(KeyCode::Char('z')));
    editor.on_key(&press(KeyCode::Char('f')));
    assert_eq!(listed(&editor).len(), 1, "and shut, children included");
}

#[test]
fn test_l_expands_and_is_not_a_toggle() {
    // `l` on an open directory must leave it open: it opens, and `h` is
    // what closes, so holding either never flaps the tree.
    let (tree, _) = tree_with_nested_children("expand-key");
    let mut editor = DirEditor::new(tree.0.clone());

    for _ in 0..2 {
        editor.on_key(&press(KeyCode::Char('l')));
    }
    assert_eq!(listed(&editor).len(), 4, "still expanded");

    editor.on_key(&press(KeyCode::Char('h')));
    assert_eq!(listed(&editor).len(), 2, "closed, cursor still on it");
    assert_eq!(selected_name(&editor), "nested");
}

#[test]
fn test_zc_collapses_everything() {
    let (tree, _) = tree_with_nested_children("zm");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Tab));
    assert_eq!(listed(&editor).len(), 4);

    editor.on_key(&press(KeyCode::Char('z')));
    editor.on_key(&press(KeyCode::Char('c')));
    assert_eq!(listed(&editor).len(), 2);
}

#[test]
fn test_o_hands_the_entry_to_the_system_handler() {
    let tree = TempTree::new("external");
    let file = tree.touch("photo.png");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(
        editor.on_key(&press(KeyCode::Char('&'))),
        EditorOutcome::OpenExternal(file)
    );
}

/// Answer whichever way the question was asked: a destination for several
/// entries is a folder chosen in the browser, everything else a prompt,
/// and both are answered under the same tag; a confirmation is answered
/// yes.
fn answer(editor: &mut DirEditor, outcome: EditorOutcome, text: &str) {
    if let EditorOutcome::Confirm(_) = outcome {
        let outcome = editor.on_confirm(true);
        settle(editor, outcome);
        return;
    }
    let tag = match outcome {
        EditorOutcome::Prompt(request) => request.tag,
        EditorOutcome::Pick(request) => request.tag,
        EditorOutcome::ChooseFolder(request) => request.tag,
        other => panic!("expected a question, got {other:?}"),
    };
    let outcome = editor.on_prompt(PromptReply {
        answer: Some(text.to_string()),
        tag,
    });
    settle(editor, outcome);
}

/// Run the file job a copy, move, delete, or trash came back as, the way
/// the host would, and hand the editor its report.
fn settle(editor: &mut DirEditor, outcome: EditorOutcome) {
    if let EditorOutcome::Job(JobRequest::FileOps(work)) = outcome {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let report = ops::run_file_ops(work, &cancel, &|_| {});
        editor.on_job(JobReply::FileOps(report));
    }
}

#[test]
fn test_the_entry_file_work_is_on_wears_the_spinner_until_it_answers() {
    use winter_model::editor::FileOpsStep;
    let tree = TempTree::new("file-work-spinner");
    let path = tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    let step = FileOpsStep {
        at: path.clone(),
        bytes: 0,
        done: 0,
        total: 1,
    };
    let outcome = editor.on_job(JobReply::FileOpsStep(step));
    assert_eq!(outcome, EditorOutcome::Consumed);
    assert_eq!(editor.working_on.as_ref(), Some(&path));
    editor.on_job(JobReply::FileOps(Ok("trashed 1".to_string())));
    assert_eq!(editor.working_on, None, "the answer ends it");
}

#[test]
fn test_a_new_file_opens_for_writing_and_the_listing_lands_on_it() {
    // A file is created to be written in. Leaving it as one more row in
    // the listing means finding it again before anything can go in it.
    let tree = TempTree::new("new-file");
    tree.touch("other.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_key(&press(KeyCode::Char('_')));
    let EditorOutcome::Prompt(request) = outcome else {
        panic!("expected a question, got {outcome:?}");
    };
    let opened = editor.on_prompt(PromptReply {
        answer: Some("notes.md".to_string()),
        tag: request.tag,
    });

    let path = tree.0.join("notes.md");
    assert!(path.exists(), "the file was created");
    assert_eq!(
        opened,
        EditorOutcome::OpenPath(OpenTarget::file(path.clone()))
    );
    assert_eq!(
        editor.selected().map(|row| row.entry.path.clone()),
        Some(path),
        "and the listing is on it for when the editor closes"
    );
}

#[test]
fn test_a_new_directory_is_not_opened_for_writing() {
    // Handing a directory to the editor would report a read failure at a
    // moment nothing went wrong.
    let tree = TempTree::new("new-dir");
    let mut editor = DirEditor::new(tree.0.clone());
    let outcome = editor.on_key(&press(KeyCode::Char('+')));
    let EditorOutcome::Prompt(request) = outcome else {
        panic!("expected a question, got {outcome:?}");
    };
    assert_eq!(
        editor.on_prompt(PromptReply {
            answer: Some("src".to_string()),
            tag: request.tag,
        }),
        EditorOutcome::Consumed
    );
    assert!(tree.0.join("src").is_dir());
}

#[test]
fn test_a_name_that_could_not_be_created_opens_nothing() {
    // The failure is reported in the header; opening the file that was
    // never made would report a second, more confusing one.
    let tree = TempTree::new("new-file-clash");
    tree.touch("taken.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    let outcome = editor.on_key(&press(KeyCode::Char('_')));
    let EditorOutcome::Prompt(request) = outcome else {
        panic!("expected a question, got {outcome:?}");
    };
    assert_eq!(
        editor.on_prompt(PromptReply {
            answer: Some("taken.txt".to_string()),
            tag: request.tag,
        }),
        EditorOutcome::Consumed
    );
}

#[test]
fn test_marking_moves_on_so_a_run_of_marks_is_one_key_each() {
    let tree = TempTree::new("mark-run");
    tree.touch("a.txt");
    tree.touch("b.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::Char('m')));
    editor.on_key(&press(KeyCode::Char('m')));
    assert_eq!(editor.marks.len(), 2);
    assert_eq!(editor.targets().len(), 2);
}

#[test]
fn test_an_operation_acts_on_the_marks_not_the_cursor() {
    // The cursor sits on an unmarked entry: deleting must leave it alone.
    let tree = TempTree::new("mark-target");
    tree.touch("marked.txt");
    tree.touch("untouched.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::Char('m')));
    assert_eq!(selected_name(&editor), "untouched.txt");
    let outcome = editor.on_key(&press(KeyCode::Char('X')));
    answer(&mut editor, outcome, "y");

    assert!(!tree.path("marked.txt").exists());
    assert!(tree.path("untouched.txt").exists());
}

#[test]
fn test_a_delete_prompt_says_how_many_it_will_take() {
    let tree = TempTree::new("delete-count");
    tree.touch("a.txt");
    tree.touch("b.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Char('m')));
    editor.on_key(&press(KeyCode::Char('m')));

    let EditorOutcome::Confirm(request) = editor.on_key(&press(KeyCode::Char('x'))) else {
        panic!("expected a confirmation");
    };
    assert!(
        request.message().contains('2'),
        "got {:?}",
        request.message()
    );
}

#[test]
fn test_declining_a_delete_keeps_the_files() {
    let tree = TempTree::new("delete-no");
    tree.touch("keep.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    let EditorOutcome::Confirm(_) = editor.on_key(&press(KeyCode::Char('x'))) else {
        panic!("expected a confirmation");
    };
    editor.on_confirm(false);
    assert!(tree.path("keep.txt").exists());
}

#[test]
fn test_create_rename_and_delete_walk_the_listing_along() {
    let tree = TempTree::new("crud");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_key(&press(KeyCode::Char('_')));
    answer(&mut editor, outcome, "notes.txt");
    assert!(tree.path("notes.txt").exists());
    assert_eq!(selected_name(&editor), "notes.txt", "the cursor follows it");

    let outcome = editor.on_key(&press(KeyCode::Char('R')));
    answer(&mut editor, outcome, "renamed.md");
    assert!(tree.path("renamed.md").exists());
    assert!(!tree.path("notes.txt").exists());

    let outcome = editor.on_key(&press(KeyCode::Char('x')));
    answer(&mut editor, outcome, "y");
    assert!(!tree.path("renamed.md").exists(), "trashed");
    assert!(listed(&editor).is_empty());
}

#[test]
fn test_a_new_directory_joins_the_listing() {
    let tree = TempTree::new("mkdir");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_key(&press(KeyCode::Char('+')));
    answer(&mut editor, outcome, "sub");
    assert!(tree.path("sub").is_dir());
}

#[test]
fn test_marked_entries_are_transferred_into_a_folder_chosen_in_the_browser() {
    // The browser every path is chosen in, opened where the entries are,
    // with no listing beside this one to start in instead.
    let tree = TempTree::new("destinations");
    tree.touch("a.txt");
    tree.touch("b.txt");
    let nested = tree.dir("nested");
    let mut editor = DirEditor::new(tree.0.clone());
    // The directory sorts first, so mark the two files after it.
    editor.on_key(&press(KeyCode::Char('j')));
    editor.on_key(&press(KeyCode::Char('m')));
    editor.on_key(&press(KeyCode::Char('m')));

    let EditorOutcome::ChooseFolder(request) = editor.on_key(&press(KeyCode::Char('C'))) else {
        panic!("expected a folder to choose");
    };
    assert_eq!(request.title, "Copy 2 entries into");
    assert_eq!(request.start, tree.0, "where the entries are");

    // The folder chosen, its whole path, lands as the answer.
    let outcome = editor.on_prompt(PromptReply {
        answer: Some(nested.display().to_string()),
        tag: request.tag,
    });
    settle(&mut editor, outcome);
    assert!(nested.join("a.txt").exists(), "the copy went there");
}

#[test]
fn test_one_entry_is_still_asked_for_by_name() {
    // A single transfer takes the new name to give it, which is nothing
    // a list could offer.
    let tree = TempTree::new("single");
    tree.touch("a.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_key(&press(KeyCode::Char('C')));
    assert!(
        matches!(outcome, EditorOutcome::Prompt(_)),
        "got {outcome:?}"
    );
}

#[test]
fn test_copy_and_move_of_a_single_entry_use_the_answer_as_its_name() {
    let tree = TempTree::new("transfer");
    tree.touch("original.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_key(&press(KeyCode::Char('C')));
    answer(&mut editor, outcome, "copy.txt");
    assert!(tree.path("copy.txt").exists());
    assert!(
        tree.path("original.txt").exists(),
        "a copy leaves the source"
    );

    let outcome = editor.on_key(&alt(KeyCode::Char('m')));
    answer(&mut editor, outcome, "moved.txt");
    assert!(tree.path("moved.txt").exists());
}

#[test]
fn test_several_marked_entries_transfer_into_a_directory() {
    let tree = TempTree::new("transfer-many");
    tree.touch("one.txt");
    tree.touch("two.txt");
    tree.dir("target");
    let mut editor = DirEditor::new(tree.0.clone());

    // The directory sorts first, so mark the two files after it.
    editor.on_key(&press(KeyCode::Char('j')));
    editor.on_key(&press(KeyCode::Char('m')));
    editor.on_key(&press(KeyCode::Char('m')));
    assert_eq!(editor.marks.len(), 2);

    let outcome = editor.on_key(&alt(KeyCode::Char('m')));
    answer(&mut editor, outcome, "target");
    assert!(tree.path("target").join("one.txt").exists());
    assert!(tree.path("target").join("two.txt").exists());
}

#[test]
fn test_an_operation_reports_a_failure_instead_of_pretending() {
    // A name that is not a name must be refused visibly, and must not be
    // reported as a success.
    let tree = TempTree::new("bad-name");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_key(&press(KeyCode::Char('_')));
    answer(&mut editor, outcome, "../escape.txt");
    assert!(
        matches!(editor.notice.take(), Some(DirNotice::Failed(_))),
        "the name leaving the folder is refused"
    );
    assert!(!tree.0.parent().expect("parent").join("escape.txt").exists());
}

#[test]
fn test_an_operation_clears_the_marks_it_consumed() {
    // Marks left behind would silently widen the next operation.
    let tree = TempTree::new("marks-cleared");
    tree.touch("a.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Char('m')));

    let outcome = editor.on_key(&press(KeyCode::Char('C')));
    answer(&mut editor, outcome, "b.txt");
    assert!(editor.marks.is_empty());
}

#[test]
fn test_moving_the_root_clears_the_marks() {
    // A mark that survived into a different listing would be counted by the
    // next operation without ever being visible in it.
    let (tree, nested) = tree_with_nested_children("marks-root");
    let mut editor = DirEditor::new(tree.0.clone());
    // Marking steps the cursor on, so come back to the directory to enter.
    editor.on_key(&press(KeyCode::Char('m')));
    assert_eq!(editor.marks.len(), 1);
    editor.on_key(&press(KeyCode::Char('k')));

    editor.on_key(&press(KeyCode::Enter));
    assert_eq!(editor.root, nested);
    assert!(editor.marks.is_empty());
}

#[test]
fn test_escape_leaves_the_sizes_and_the_details_shown() {
    let tree = TempTree::new("sizes-escape");
    tree.dir("aaa");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&alt_shift(KeyCode::Char('s')));
    editor.on_key(&press(KeyCode::Char(',')));
    let details = editor.show_details;
    editor.on_key(&press(KeyCode::Escape));
    assert!(editor.show_sizes, "the sizes stay shown");
    assert_eq!(
        editor.show_details, details,
        "the details stay as they were"
    );
}

#[test]
fn test_toggling_sizes_asks_for_one_directory_at_a_time() {
    // Asking for every directory at once starts as many walks as there are
    // rows; each answer is what asks for the next.
    let tree = TempTree::new("sizes");
    let first = tree.dir("aaa");
    let second = tree.dir("bbb");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_key(&alt_shift(KeyCode::Char('s')));
    assert_eq!(
        outcome,
        EditorOutcome::Job(JobRequest::DirSize(first.clone()))
    );

    let next = editor.on_job(JobReply::DirSize {
        bytes: 10,
        inner: Vec::new(),
        path: first,
    });
    assert_eq!(
        next,
        EditorOutcome::Job(JobRequest::DirSize(second.clone()))
    );

    let done = editor.on_job(JobReply::DirSize {
        bytes: 20,
        inner: Vec::new(),
        path: second,
    });
    assert_eq!(done, EditorOutcome::Consumed, "nothing left to walk");
}

#[test]
fn test_turning_sizes_off_leaves_the_tab_s_other_work_running() {
    // It cancelled every job of the tab, so a move under way stopped half
    // done, and its answer, the reload, and the notice never came.
    let tree = TempTree::new("sizes-off");
    tree.dir("aaa");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&alt_shift(KeyCode::Char('s')));
    assert_eq!(
        editor.on_key(&alt_shift(KeyCode::Char('s'))),
        EditorOutcome::Consumed
    );
    assert!(editor.sizing.is_none(), "no walk is waited on");
}

#[test]
fn test_an_answer_arriving_after_sizes_were_turned_off_asks_for_nothing() {
    // The walk was cancelled, but one already in flight still reports back;
    // it must not restart the chain.
    let tree = TempTree::new("sizes-late");
    let dir = tree.dir("aaa");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&alt_shift(KeyCode::Char('s')));
    editor.on_key(&alt_shift(KeyCode::Char('s')));

    let outcome = editor.on_job(JobReply::DirSize {
        bytes: 1,
        inner: Vec::new(),
        path: dir,
    });
    assert_eq!(outcome, EditorOutcome::Consumed);
}

#[test]
fn test_a_walked_total_survives_a_reload_and_a_round_trip_through_another_root() {
    // Re-walking on every keystroke, or on every step back into a
    // directory, is the expensive mistake: the total shows at once and asks
    // for no new walk.
    let (tree, nested) = tree_with_nested_children("sizes-cache");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&alt_shift(KeyCode::Char('s')));
    editor.on_job(JobReply::DirSize {
        bytes: 64,
        inner: Vec::new(),
        path: nested.clone(),
    });

    editor.on_key(&ctrl(KeyCode::Char('r')));
    assert_eq!(
        editor.sizes.lock().get(&nested).map(|entry| entry.bytes),
        Some(64)
    );
    // A reload is how a folder shown closed, which no watch reaches, catches up.
    assert_eq!(editor.next_unsized(), Some(nested.clone()), "walked again");
    // The first answer is to the walk started before the reload, so the
    // total stays marked until the walk it asks for lands.
    for _ in 0..2 {
        editor.on_job(JobReply::DirSize {
            bytes: 65,
            inner: Vec::new(),
            path: nested.clone(),
        });
    }

    editor.on_key(&press(KeyCode::Backspace));
    editor.go_back();
    assert_eq!(editor.root, tree.0);
    let row = editor
        .entries()
        .find(|row| row.entry.path == nested)
        .expect("the directory is listed again");
    assert_eq!(editor.dir_size(row), Some(65), "shown from the last walk");
    assert_eq!(editor.next_unsized(), None, "and not walked again");
}

#[test]
fn test_entering_a_walked_directory_shows_its_children_s_totals_at_once() {
    // The walk of a directory summed each child on its way; walking them
    // again on entering it would keep the rows blank for nothing.
    let (tree, nested) = tree_with_nested_children("sizes-inner");
    let child = nested.join("child-dir");
    fs::create_dir_all(&child).expect("child dir");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&alt_shift(KeyCode::Char('s')));
    editor.on_job(JobReply::DirSize {
        bytes: 9,
        inner: vec![DirTotal {
            bytes: 7,
            path: child.clone(),
        }],
        path: nested.clone(),
    });

    editor.move_root_to(nested);
    let row = editor
        .entries()
        .find(|row| row.entry.path == child)
        .expect("the child is listed");
    assert_eq!(editor.dir_size(row), Some(7));
    assert_eq!(editor.next_unsized(), None);
}

#[test]
fn test_a_tab_opened_after_another_closed_shows_the_totals_it_walked() {
    // Walking a large tree again for every new Dir tab is the waste the
    // shared totals save.
    let tree = TempTree::new("sizes-shared");
    let walked = tree.dir("aaa");
    let shared = SharedSizes::default();
    let mut first = DirEditor::new(tree.0.clone());
    first.sizes = shared.clone();
    first.record_sizes(walked.clone(), 42, Vec::new());
    drop(first);

    let mut second = DirEditor::new(tree.0.clone());
    second.sizes = shared;
    second.on_key(&alt_shift(KeyCode::Char('s')));
    let row = second
        .entries()
        .find(|row| row.entry.path == walked)
        .expect("listed");
    assert_eq!(second.dir_size(row), Some(42), "shown at once");
    assert_ne!(
        second.next_unsized(),
        Some(walked),
        "not walked again until something says it changed"
    );
}

#[test]
fn test_a_changed_total_is_walked_again_after_the_unwalked_ones() {
    // A blank row is worse than an old number: the directories never walked
    // fill in first, and an old total shows until its new walk lands.
    let tree = TempTree::new("sizes-stale");
    let old = tree.dir("aaa");
    let unwalked = tree.dir("bbb");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.sizes.lock().insert(
        old.clone(),
        SizeEntry {
            bytes: 5,
            changed_at: Some(Instant::now()),
        },
    );

    assert_eq!(editor.next_unsized(), Some(unwalked.clone()));
    editor.record_sizes(unwalked, 1, Vec::new());
    assert_eq!(editor.next_unsized(), Some(old.clone()));
    editor.record_sizes(old, 6, Vec::new());
    assert_eq!(editor.next_unsized(), None);
}

#[test]
fn test_files_winter_deleted_re_walk_the_folders_over_them_at_once() {
    // A delete from any tab reached the totals only once a watch settled,
    // and never inside a folder shown closed.
    let tree = TempTree::new("sizes-deleted");
    let gone = tree.dir("aaa");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&alt_shift(KeyCode::Char('s')));
    editor.record_sizes(gone.clone(), 1, Vec::new());
    editor.record_sizes(tree.0.clone(), 1, Vec::new());
    editor.sizing = None;
    editor.sizes_due = false;

    editor.paths_changed(&[gone.join("deep").join("old.bin")]);

    assert!(editor.sizes.lock()[&gone].changed_at.is_some());
    assert!(
        editor.sizes.lock()[&tree.0].changed_at.is_some(),
        "and every folder above"
    );
    assert!(editor.sizes_due, "walked again at once");
}

#[test]
fn test_a_settled_change_re_walks_only_the_directories_holding_it() {
    // Walking every directory on screen for one saved file is the waste;
    // leaving the one holding it unwalked keeps a wrong total for good.
    let tree = TempTree::new("sizes-changed");
    let changed = tree.dir("aaa");
    let untouched = tree.dir("bbb");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&alt_shift(KeyCode::Char('s')));
    editor.record_sizes(changed.clone(), 1, Vec::new());
    editor.record_sizes(untouched.clone(), 1, Vec::new());
    editor.record_sizes(tree.0.clone(), 2, Vec::new());
    editor.sizing = None;

    editor.mark_sizes_changed(&[changed.join("inner").join("file.txt")]);
    assert!(editor.sizes.lock()[&changed].changed_at.is_some());
    assert!(
        editor.sizes.lock()[&tree.0].changed_at.is_some(),
        "the root holds it too"
    );
    assert!(editor.sizes.lock()[&untouched].changed_at.is_none());
    assert_eq!(editor.next_unsized(), Some(changed.clone()));
    assert_eq!(
        editor.request_next_size(),
        EditorOutcome::Job(JobRequest::DirSize(changed))
    );
    let row = editor
        .entries()
        .find(|row| row.entry.path == untouched)
        .expect("listed");
    assert_eq!(editor.dir_size(row), Some(1));
}

#[test]
fn test_past_the_cap_a_new_root_keeps_only_the_totals_on_its_way() {
    // Browsing a large tree for a day must not keep every total it saw, but
    // the way back up keeps its sizes.
    let (tree, nested) = tree_with_nested_children("sizes-trim");
    let mut editor = DirEditor::new(tree.0.clone());
    let sibling = tree.0.join("sibling");
    let far = PathBuf::from("/far/away");
    editor.record_sizes(nested.clone(), 1, Vec::new());
    editor.record_sizes(sibling.clone(), 1, Vec::new());
    editor.record_sizes(far.clone(), 1, Vec::new());
    for index in 0..MAX_KEPT_SIZES {
        editor.record_sizes(far.join(index.to_string()), 1, Vec::new());
    }

    editor.trim_sizes_around(&nested);
    assert!(editor.sizes.lock().contains_key(&nested), "the root itself");
    assert!(
        editor.sizes.lock().contains_key(&sibling),
        "a row of its parent"
    );
    assert!(
        !editor.sizes.lock().contains_key(&far),
        "a directory elsewhere"
    );
    assert_eq!(editor.sizes.lock().len(), 2);
}

#[test]
fn test_only_the_directory_being_walked_spins() {
    // The rest are waiting their turn, and a spinner on each would claim a
    // walk that is not running.
    let tree = TempTree::new("sizes-spin");
    tree.dir("aaa");
    tree.dir("bbb");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&alt_shift(KeyCode::Char('s')));

    let frame = editor.content(10, 80, false);
    let row_of = |name: &str| {
        frame
            .rows
            .iter()
            .position(|row| winter_model::paint::row_text(row).contains(name))
            .expect("the row is painted")
    };
    let spins = |row: usize| {
        frame
            .icons
            .iter()
            .any(|icon| icon.row == row && icon.kind == IconKind::Spinner)
    };
    // The spinner is drawn by the host as a busy tab's is, never as a
    // braille cell, whose dots the grid draws large.
    let walked = winter_model::paint::row_text(&frame.rows[row_of("aaa/")]);
    assert!(spins(row_of("aaa/")), "walked");
    assert!(!walked.contains(|c| ('⠀'..='⣿').contains(&c)), "{walked:?}");
    assert!(!spins(row_of("bbb/")));
    let queued = winter_model::paint::row_text(&frame.rows[row_of("bbb/")]);
    assert!(queued.trim_end().ends_with('…'), "queued: {queued:?}");
    // The window turns the spinner while it shows; the listing asks for
    // nothing while its walk runs.
    editor.on_tick(Instant::now());
    assert_eq!(editor.next_tick(), None, "the answer wakes it");
}

#[test]
fn test_a_new_root_asks_for_its_own_sizes_once_listed() {
    // The chain had run dry in the old root, so no answer was coming to ask
    // for the new one's directories, which stayed unsized for good.
    let (tree, nested) = tree_with_nested_children("sizes-new-root");
    let mut editor = DirEditor::new(nested.clone());
    editor.on_key(&alt_shift(KeyCode::Char('s')));
    let listed: Vec<PathBuf> = editor.entries().map(|row| row.entry.path.clone()).collect();
    for path in listed {
        editor.on_job(JobReply::DirSize {
            bytes: 1,
            inner: Vec::new(),
            path,
        });
    }

    editor.on_key(&press(KeyCode::Backspace));
    // The first tick asks git where the repository is; the next one sizes.
    editor.on_tick(Instant::now());
    let outcome = editor.on_tick(Instant::now());
    let first = editor
        .next_unsized()
        .expect("the parent has an unsized dir");
    assert_eq!(outcome, EditorOutcome::Job(JobRequest::DirSize(first)));
    assert_eq!(editor.root, tree.0);
}

#[test]
fn test_a_walk_landing_after_a_delete_keeps_its_folder_marked_changed() {
    // A big folder's walk was still running when something in it was
    // deleted: its answer, counting what was deleted, cleared the mark, and
    // the folder kept the old total for good.
    let tree = TempTree::new("sizes-walk-race");
    let outer = tree.dir("outer");
    let gone = tree.dir("outer/gone");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&alt_shift(KeyCode::Char('s')));
    editor.sizing = None;
    editor.record_sizes(outer.clone(), 10, Vec::new());
    editor.mark_sizes_changed(std::slice::from_ref(&gone));
    assert_eq!(
        editor.request_next_size(),
        EditorOutcome::Job(JobRequest::DirSize(outer.clone()))
    );

    editor.paths_changed(std::slice::from_ref(&gone));
    editor.on_job(JobReply::DirSize {
        bytes: 10,
        inner: vec![DirTotal {
            bytes: 5,
            path: gone.clone(),
        }],
        path: outer.clone(),
    });

    assert!(editor.sizes.lock()[&outer].changed_at.is_some());
    assert_eq!(editor.sizing, Some(outer), "walked again");
}

#[test]
fn test_a_restored_tab_asks_for_its_sizes_on_the_next_tick() {
    // Restored with sizes shown but nothing asked for, the column stayed
    // blank until a key was pressed.
    let tree = TempTree::new("sizes-restored");
    let child = tree.dir("child");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.restore_session_state("sizes");

    assert!(editor.next_tick().is_some());
    let asked: Vec<EditorOutcome> = (0..2).map(|_| editor.on_tick(Instant::now())).collect();
    assert!(
        asked.contains(&EditorOutcome::Job(JobRequest::DirSize(child))),
        "{asked:?}"
    );
}

#[test]
fn test_a_kept_total_reads_back_as_written() {
    let dir = Path::new("/home/me/a\tb");
    let line = sizes::kept_line(dir, 42).expect("kept");
    assert_eq!(
        sizes::parse_kept_line(line.trim_end_matches('\n')),
        Some((dir.to_path_buf(), 42))
    );
    assert_eq!(
        sizes::kept_line(Path::new("/a\nb"), 1),
        None,
        "a line break"
    );
}

#[test]
fn test_a_listing_longer_than_the_pane_scrolls_with_the_cursor() {
    // Without a window the rows past the pane's last line are painted and
    // clipped, so the cursor walks off into content nobody can see.
    let tree = TempTree::new("scroll");
    for i in 0..20 {
        tree.touch(&format!("file{i:02}.txt"));
    }
    let mut editor = DirEditor::new(tree.0.clone());
    let pane_rows = 6;

    let visible = editor.content(pane_rows, 80, false).rows.len();
    assert_eq!(visible, pane_rows, "the pane is filled, not overrun");

    for _ in 0..19 {
        editor.on_key(&press(KeyCode::Char('j')));
    }
    let content = editor.content(pane_rows, 80, false);
    assert_eq!(
        content.cursor_line,
        Some(pane_rows - 1),
        "the cursor rides the last visible row"
    );
    assert_eq!(content.rows.len(), pane_rows);

    editor.on_key(&press(KeyCode::Home));
    assert_eq!(
        editor.content(pane_rows, 80, false).cursor_line,
        Some(0),
        "and returns to the top when the cursor does"
    );
}

#[test]
fn test_an_empty_directory_lists_only_its_way_out_with_the_cursor_on_it() {
    let tree = TempTree::new("empty");
    let mut editor = DirEditor::new(tree.0.clone());
    assert!(listed(&editor).is_empty());
    assert_eq!(cursor_name(&editor), "..");
    assert_eq!(editor.content(20, 80, false).cursor_line, Some(1));
}

#[test]
fn test_a_search_moves_the_cursor_to_the_matching_entry() {
    let tree = TempTree::new("search");
    tree.touch("alpha.txt");
    tree.touch("zeta.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_key(&press(KeyCode::Char('/')));
    answer(&mut editor, outcome, "zet");
    assert_eq!(selected_name(&editor), "zeta.txt");
    assert_shows_search(&mut editor, "zet", |editor| {
        editor.on_key(&press(KeyCode::Char('n')));
    });
}

#[test]
fn test_a_search_leaves_the_marks_and_the_listing_alone() {
    // Answering a search down the same path as an operation would clear the
    // marks, losing what the next operation was aimed at.
    let tree = TempTree::new("search-marks");
    tree.touch("alpha.txt");
    tree.touch("zeta.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::Char('m')));
    let outcome = editor.on_key(&press(KeyCode::Char('/')));
    answer(&mut editor, outcome, "zeta");
    assert_eq!(editor.marks.len(), 1);
}

#[test]
fn test_the_repeat_keys_step_through_the_matches_in_both_directions() {
    let tree = TempTree::new("search-repeat");
    tree.touch("alpha.txt");
    tree.touch("also.txt");
    tree.touch("zeta.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_key(&press(KeyCode::Char('/')));
    answer(&mut editor, outcome, "al");
    assert_eq!(selected_name(&editor), "also.txt");

    editor.on_key(&press(KeyCode::Char('n')));
    assert_eq!(
        selected_name(&editor),
        "alpha.txt",
        "and wraps rather than stopping at the last match"
    );

    editor.on_key(&press(KeyCode::Char('N')));
    assert_eq!(selected_name(&editor), "also.txt");
}

#[test]
fn test_a_search_with_nothing_to_find_reports_it() {
    let tree = TempTree::new("search-miss");
    tree.touch("alpha.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::Char('n')));
    assert!(editor.take_notice().is_some(), "no search to repeat");

    let outcome = editor.on_key(&press(KeyCode::Char('/')));
    answer(&mut editor, outcome, "absent");
    assert!(editor.take_notice().is_some(), "the miss is reported");
    assert_eq!(selected_name(&editor), "alpha.txt");
}

#[test]
fn test_editing_a_name_and_pressing_c_x_c_q_renames_the_file() {
    let tree = TempTree::new("edit-apply");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));
    for ch in "renamed.md".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    assert!(editor.edit.is_some(), "typing alone renames nothing");

    toggle_edit(&mut editor);
    assert!(editor.edit.is_none());
    assert!(tree.path("renamed.md").exists());
    assert!(!tree.path("notes.txt").exists());
    assert_eq!(selected_name(&editor), "renamed.md");
}

#[test]
fn test_coming_back_to_a_listing_mid_edit_renames_only_the_file_edited() {
    // The edits are matched to rows by position, so a reload that put a
    // new file above the edited one renamed the new file instead.
    let tree = TempTree::new("edit-resume");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));
    for ch in "renamed.md".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    tree.touch("aaa.txt");
    editor.on_resume();
    toggle_edit(&mut editor);
    assert!(tree.path("renamed.md").exists());
    assert!(
        tree.path("aaa.txt").exists(),
        "the file that arrived meanwhile is untouched"
    );
    assert!(!tree.path("notes.txt").exists());
}

#[test]
fn test_enter_with_nothing_changed_leaves_edit_mode_quietly() {
    let tree = TempTree::new("edit-none");
    tree.touch("same.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);

    toggle_edit(&mut editor);
    assert!(editor.edit.is_none());
    assert_eq!(editor.notice.take(), Some(DirNotice::NoChanges));
    assert!(tree.path("same.txt").exists());
}

#[test]
fn test_escape_throws_the_edits_away_without_touching_the_disk() {
    let tree = TempTree::new("edit-discard");
    tree.touch("keep.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));
    editor.on_key(&press(KeyCode::Char('x')));

    // Escape only leaves Insert for Normal; `ZQ` is what quits the edit.
    editor.on_key(&press(KeyCode::Escape));
    assert!(editor.edit.is_some(), "Escape returns to Normal mode");
    editor.on_key(&press(KeyCode::Char('Z')));
    editor.on_key(&press(KeyCode::Char('Q')));
    assert!(editor.edit.is_none());
    assert_eq!(editor.notice.take(), Some(DirNotice::Discarded(1)));
    assert!(tree.path("keep.txt").exists());
    assert!(!tree.path("x").exists());
    assert_eq!(selected_name(&editor), "keep.txt");
}

/// `C-S-<c>` as the window reports it: the capital, with Shift held.
fn ctrl_shift(c: char) -> Key {
    Key {
        ctrl: true,
        shift: true,
        ..press(KeyCode::Char(c.to_ascii_uppercase()))
    }
}

#[test]
fn test_save_applies_and_cancel_throws_away_the_renames_mid_typing() {
    let tree = TempTree::new("edit-ctrl-shift");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));
    for ch in "kept.md".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    // `C-c C-k`, as the Git tool's message editor cancels.
    editor.on_key(&ctrl(KeyCode::Char('c')));
    editor.on_key(&ctrl(KeyCode::Char('k')));
    assert!(editor.edit.is_none(), "thrown away while still typing");
    assert!(tree.path("notes.txt").exists() && !tree.path("kept.md").exists());

    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));
    for ch in "renamed.md".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    // `C-S-s`, as a file is saved.
    editor.on_key(&ctrl_shift('s'));
    assert!(editor.edit.is_none());
    assert!(tree.path("renamed.md").exists() && !tree.path("notes.txt").exists());

    // `C-c C-c` and `C-S-c` no longer save.
    toggle_edit(&mut editor);
    editor.on_key(&ctrl(KeyCode::Char('c')));
    editor.on_key(&ctrl(KeyCode::Char('c')));
    editor.on_key(&ctrl_shift('c'));
    assert!(editor.edit.is_some(), "still editing");
}

#[test]
fn test_zz_applies_the_renames_as_vim_writes_and_quits() {
    let tree = TempTree::new("edit-zz");
    tree.touch("old.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));
    for ch in "new.txt".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    editor.on_key(&press(KeyCode::Escape));
    editor.on_key(&press(KeyCode::Char('Z')));
    editor.on_key(&press(KeyCode::Char('Z')));
    assert!(editor.edit.is_none());
    assert!(tree.path("new.txt").exists() && !tree.path("old.txt").exists());
}

#[test]
fn test_q_types_into_a_name_like_any_letter() {
    // `q` types into a name like any other letter: quitting the edit is
    // Escape's job, because a filename may hold a `q`.
    let tree = TempTree::new("edit-q");
    tree.touch("stay.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));

    for ch in "quick.json".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    toggle_edit(&mut editor);
    assert!(tree.path("quick.json").exists(), "every letter typed");
}

#[test]
fn test_a_name_emptied_by_editing_is_refused_at_apply() {
    // An empty name is not a name, and the refusal stays in edit mode so
    // the mistake can be fixed rather than started over.
    let tree = TempTree::new("edit-empty");
    tree.touch("gone.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));

    toggle_edit(&mut editor);
    assert!(editor.edit.is_some(), "still editing, so it can be fixed");
    assert_eq!(
        editor.notice.take(),
        Some(DirNotice::NotAName(String::new())),
        "the empty name is refused"
    );
    assert!(tree.path("gone.txt").exists());

    for ch in "back.txt".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    toggle_edit(&mut editor);
    assert!(editor.edit.is_none());
    assert!(tree.path("back.txt").exists());
    assert!(!tree.path("gone.txt").exists());
}

#[test]
fn test_edits_apply_to_children_before_the_directory_that_holds_them() {
    // Renaming the directory first would strand the file's pending path:
    // both renames come from the snapshot, so the deeper one must run
    // first, exactly as wdir sorts by path depth before applying.
    let tree = TempTree::new("edit-order");
    let nested = tree.dir("nested");
    fs::write(nested.join("leaf.txt"), "x").expect("leaf");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Tab));

    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));
    for ch in "outer".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    editor.on_key(&press(KeyCode::Escape));
    editor.on_key(&press(KeyCode::Char('j')));
    editor.on_key(&press(KeyCode::Char('S')));
    for ch in "sprout.txt".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    // Two renames are a batch, which is listed for a yes first.
    let outcome = toggle_edit(&mut editor);
    assert!(editor.edit.is_some(), "nothing renamed before the yes");
    answer(&mut editor, outcome, "y");

    assert!(tree.path("outer").join("sprout.txt").exists());
    assert!(!tree.path("nested").exists());
}

#[test]
fn test_editing_moves_the_caret_between_names() {
    let tree = TempTree::new("edit-caret");
    tree.touch("a.txt");
    tree.touch("bb.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::End));

    toggle_edit(&mut editor);
    assert_eq!(
        editor.edit.as_ref().expect("editing").col(),
        5,
        "on the last character, where `a` appends"
    );

    editor.on_key(&press(KeyCode::Char('k')));
    assert_eq!(selected_name(&editor), "a.txt");
    assert_eq!(
        editor.edit.as_ref().expect("editing").col(),
        4,
        "clipped to the shorter line's last character"
    );

    editor.on_key(&press(KeyCode::Char('0')));
    assert_eq!(editor.edit.as_ref().expect("editing").col(), 0);
    editor.on_key(&press(KeyCode::Char('l')));
    assert_eq!(editor.edit.as_ref().expect("editing").col(), 1);
    editor.on_key(&press(KeyCode::Char('$')));
    assert_eq!(
        editor.edit.as_ref().expect("editing").col(),
        4,
        "on the last character"
    );
}

#[test]
fn test_the_edited_row_paints_the_name_whole_with_the_caret_on_it() {
    let tree = TempTree::new("edit-paint");
    tree.touch("name.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('0')));

    let content = editor.content(10, 80, false);
    let cursor = content.cursor_line.expect("a cursor row");
    let line = winter_model::paint::row_text(&content.rows[cursor]);
    let caret = editor.caret().expect("a caret");
    assert_eq!(
        line.chars().skip(caret.col).collect::<String>().trim_end(),
        "name.txt",
        "got {line:?}"
    );
}

#[test]
fn test_entering_edit_mode_flags_no_name_as_changed() {
    let tree = TempTree::new("edit-unchanged");
    tree.touch("a.txt");
    tree.touch("b.txt");
    tree.touch("c.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);

    for (index, row) in editor.rows.iter().enumerate() {
        if let Some(edited) = editor.edited_name(index, row) {
            assert_eq!(edited.text, row.entry.name, "row {index}");
            assert!(!edited.changed, "row {index} flagged as changed");
        }
    }
}

#[test]
fn test_applying_edits_clears_marks_pointing_at_old_paths() {
    // A mark aimed at a path the rename has just left behind would count
    // toward an operation aimed at nothing.
    let tree = TempTree::new("edit-marks");
    tree.touch("before.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Char('m')));

    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));
    for ch in "after.txt".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    toggle_edit(&mut editor);
    assert!(editor.marks.is_empty());
}

#[test]
fn test_the_toggle_chord_leaves_the_edit_and_saves() {
    // The same chord that opens the session closes and saves it.
    let tree = TempTree::new("edit-toggle-off");
    tree.touch("keep.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('S')));
    editor.on_key(&press(KeyCode::Char('x')));
    assert!(editor.edit.is_some(), "fixture: an unsaved edit");

    toggle_edit(&mut editor);
    assert!(editor.edit.is_none());
    assert!(tree.path("x").exists());
    assert!(!tree.path("keep.txt").exists());
}

#[test]
fn test_dir_run_command_toggle_edit() {
    let tree = TempTree::new("dir-command-toggle");
    tree.touch("file.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert!(editor.edit.is_none());

    assert_eq!(
        editor.run_command("toggle_edit"),
        Some(EditorOutcome::Consumed)
    );
    assert!(editor.edit.is_some());

    assert_eq!(
        editor.run_command("toggle_edit"),
        Some(EditorOutcome::Consumed)
    );
    assert!(editor.edit.is_none());
}

#[test]
fn test_dir_toggle_executable() {
    let tree = TempTree::new("dir-toggle-exec");
    let file = tree.touch("script.sh");
    let mut editor = DirEditor::new(tree.0.clone());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode_before = std::fs::metadata(&file).unwrap().permissions().mode();
        editor.run_command(winter_model::editor::TOGGLE_EXECUTABLE);
        let mode_after = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_ne!(mode_before & 0o111, mode_after & 0o111);
        // Toggle again
        editor.run_command(winter_model::editor::TOGGLE_EXECUTABLE);
        let mode_final = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode_before & 0o111, mode_final & 0o111);
    }
}

#[test]
fn test_a_stray_follow_key_abandons_the_chord_instead_of_leaking() {
    // `C-c` followed by anything but `x` must not leave the
    // leader pending, swallowing the next keystroke.
    let tree = TempTree::new("edit-stray-chord");
    tree.touch("a.txt");
    tree.touch("b.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&ctrl(KeyCode::Char('c')));
    editor.on_key(&press(KeyCode::Char('!')));
    assert!(editor.pending.is_none());
    editor.on_key(&press(KeyCode::Char('j')));
    assert_eq!(selected_name(&editor), "b.txt");
}

#[test]
fn test_escape_leaves_insert_for_normal_and_never_discards() {
    // A vim pair: Escape steps out of Insert; a second Escape is inert in
    // Normal, so mashing it cannot throw the edits away.
    let tree = TempTree::new("edit-escape-pair");
    tree.touch("base.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    editor.on_key(&press(KeyCode::Char('A')));
    editor.on_key(&press(KeyCode::Char('2')));
    assert_eq!(
        editor.edit.as_ref().expect("editing").mode(),
        EditMode::Insert,
        "fixture: typing keeps Insert"
    );

    editor.on_key(&press(KeyCode::Escape));
    editor.on_key(&press(KeyCode::Escape));
    assert_eq!(
        editor.edit.as_ref().expect("editing").mode(),
        EditMode::Normal,
        "the first Escape steps out"
    );
    editor.on_key(&press(KeyCode::Escape));
    assert!(editor.edit.is_some(), "the second is inert");
    assert_eq!(
        editor
            .edit
            .as_ref()
            .and_then(|e| e.lines().first().cloned()),
        Some("base.txt2".to_string())
    );
}

#[test]
fn test_a_copy_offers_the_listing_beside_it_and_lands_there() {
    let tree = TempTree::new("copy-beside");
    tree.touch("report.txt");
    let beside = tree.dir("beside");
    let mut editor = DirEditor::new(tree.0.clone());
    while selected_name(&editor) != "report.txt" {
        editor.on_key(&press(KeyCode::Char('j')));
    }
    editor.set_neighbors(vec![beside.clone(), tree.0.clone()]);

    let outcome = editor.on_key(&press(KeyCode::Char('C')));
    let EditorOutcome::Prompt(request) = &outcome else {
        panic!("expected a prompt, got {outcome:?}");
    };
    assert_eq!(
        request.initial,
        format!("{}/", beside.display()),
        "the pane beside, not this one"
    );
    answer(&mut editor, outcome.clone(), &request.initial.clone());
    assert!(
        beside.join("report.txt").exists(),
        "copied into it under its own name"
    );
    assert!(tree.path("report.txt").exists());
}

#[test]
fn test_swapping_two_names_in_the_edit_renames_both() {
    let tree = TempTree::new("edit-swap");
    fs::write(tree.path("left.txt"), "L").expect("write");
    fs::write(tree.path("right.txt"), "R").expect("write");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    for keys in ["Sright.txt", "jSleft.txt"] {
        for ch in keys.chars() {
            editor.on_key(&press(KeyCode::Char(ch)));
        }
        editor.on_key(&press(KeyCode::Escape));
    }
    let outcome = toggle_edit(&mut editor);
    answer(&mut editor, outcome, "y");
    assert_eq!(
        fs::read_to_string(tree.path("left.txt")).expect("read"),
        "R"
    );
    assert_eq!(
        fs::read_to_string(tree.path("right.txt")).expect("read"),
        "L"
    );
}

#[test]
fn test_line_commands_never_shift_one_name_onto_another_entry() {
    // The names are lines of text, so a delete or a join that moved the
    // lines below up would rename every later entry to its neighbor's.
    let tree = TempTree::new("edit-fixed-rows");
    tree.touch("a.txt");
    tree.touch("b.txt");
    tree.touch("c.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    for c in "ddJjo".chars() {
        editor.on_key(&press(KeyCode::Char(c)));
    }
    editor.on_key(&press(KeyCode::Escape));
    let names = editor.edit.as_ref().expect("editing").lines().to_vec();
    assert_eq!(names, ["", "b.txt", "c.txt"]);
}

#[test]
fn test_a_marked_row_s_gutter_mark_says_it_is_marked() {
    let tree = TempTree::new("gutter-marked");
    tree.touch("name.txt");
    tree.touch("other.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    // Under `.` and `..`, the first file is on the third row.
    assert_eq!(editor.gutter_tooltip(2), None, "no mark yet");
    // Drawn first, as the window does, so the rows have a viewport.
    editor.content(10, 80, false);
    editor.on_key(&press(KeyCode::Char('m')));
    assert_eq!(editor.gutter_tooltip(2).as_deref(), Some(MARKED_ABOUT));
    assert_eq!(editor.gutter_tooltip(9), None, "past the rows");
}

#[test]
fn test_an_edited_row_s_pencil_names_the_name_it_had() {
    let tree = TempTree::new("gutter-edited");
    tree.touch("name.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.content(10, 80, false);
    toggle_edit(&mut editor);
    assert_eq!(editor.gutter_tooltip(2), None, "nothing changed yet");
    editor.on_key(&press(KeyCode::Char('S')));
    for ch in "new.txt".chars() {
        editor.on_key(&press(KeyCode::Char(ch)));
    }
    assert_eq!(
        editor.gutter_tooltip(2).as_deref(),
        Some("Renamed from name.txt, not saved yet")
    );
}

#[test]
fn test_the_status_names_the_mode_the_editor_is_in_and_what_is_marked() {
    let empty = TempTree::new("edit-header-empty");
    let empty_editor = DirEditor::new(empty.0.clone());
    assert_eq!(empty_editor.status().segments, ["Entry 0/0"]);

    let tree = TempTree::new("edit-header-mode");
    tree.touch("name.txt");
    tree.touch("other.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(
        editor.status().mode,
        Some(EditMode::Normal),
        "a listing defaults to Normal mode"
    );
    assert_eq!(editor.status().segments, ["Entry 1/2"]);
    assert_eq!(editor.status_short("Entry 1/2").as_deref(), Some("1/2"));

    editor.on_key(&press(KeyCode::Char('m')));
    assert_eq!(editor.status().segments, ["Entry 2/2", "1 marked"]);

    toggle_edit(&mut editor);
    assert_eq!(editor.status().mode, Some(EditMode::Normal));
    editor.on_key(&press(KeyCode::Char('A')));
    assert_eq!(editor.status().mode, Some(EditMode::Insert));
    editor.on_key(&press(KeyCode::Escape));
    assert_eq!(editor.status().mode, Some(EditMode::Normal));

    // Leaving edit mode discards edits and returns to the listing in Normal mode
    editor.on_key(&press(KeyCode::Char('Z')));
    editor.on_key(&press(KeyCode::Char('Q')));
    assert_eq!(editor.status().mode, Some(EditMode::Normal));
}

#[test]
fn test_a_folder_holding_a_repository_is_told_from_a_plain_one() {
    let tree = TempTree::new("repository-mark");
    tree.dir("cloned/.git");
    tree.dir("worktree");
    tree.dir("plain");
    // A linked worktree's `.git` is a file.
    tree.touch("worktree/.git");
    let editor = DirEditor::new(tree.0.clone());
    let about = |name: &str| {
        let at = editor.rows.iter().position(|row| row.entry.name == name);
        editor.gutter_tooltip(at.expect("listed"))
    };
    assert_eq!(about("cloned").as_deref(), Some(REPOSITORY_ABOUT));
    assert_eq!(about("worktree").as_deref(), Some(REPOSITORY_ABOUT));
    assert_eq!(about("plain"), None);
}

/// A listing whose tree gives the word motions something to step over:
/// an expanded directory with two children, another directory, two files.
fn wordy_tree(tag: &str) -> (TempTree, PathBuf) {
    let tree = TempTree::new(tag);
    let nested = tree.dir("nested");
    fs::write(nested.join("child-a.txt"), "x").expect("child a");
    fs::write(nested.join("child-b.txt"), "x").expect("child b");
    tree.dir("other");
    tree.touch("file1.txt");
    tree.touch("file2.txt");
    (tree, nested)
}

#[test]
fn test_the_motions_along_a_row_are_left_to_the_window_s_column_cursor() {
    // `w`, `b`, `e`, `0`, and `$` move along the row the cursor is on,
    // which the window does for every editor: the listing declines them
    // and its cursor stays on its entry.
    let (tree, _) = wordy_tree("word-row");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Tab));
    let before = selected_name(&editor);
    for key in ['w', 'b', 'e', 'W', 'B', 'E', '0', '$', '^'] {
        assert_eq!(
            editor.on_key(&press(KeyCode::Char(key))),
            EditorOutcome::Ignored,
            "{key}"
        );
    }
    assert_eq!(selected_name(&editor), before);
}

#[test]
fn test_the_braces_jump_between_directories() {
    // Directories sort first and so head every group: they are the
    // paragraphs of a listing.
    let (tree, _) = wordy_tree("word-braces");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Tab));

    editor.on_key(&press(KeyCode::Char('}')));
    assert_eq!(selected_name(&editor), "other");
    editor.on_key(&press(KeyCode::Char('}')));
    assert_eq!(
        selected_name(&editor),
        "other",
        "no directory after the last one"
    );

    editor.on_key(&press(KeyCode::Char('{')));
    assert_eq!(selected_name(&editor), "nested");
    editor.on_key(&press(KeyCode::Char('{')));
    assert_eq!(
        selected_name(&editor),
        "nested",
        "no directory before the first"
    );
}

#[test]
fn test_end_and_gg_reach_the_ends() {
    let (tree, _) = wordy_tree("word-ends");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Tab));

    editor.on_key(&press(KeyCode::End));
    assert_eq!(selected_name(&editor), "file2.txt");
    editor.on_key(&press(KeyCode::Char('g')));
    editor.on_key(&press(KeyCode::Char('g')));
    assert_eq!(cursor_name(&editor), ".", "the top is `.`");
}

#[test]
fn test_the_half_page_motions_move_half_the_pane() {
    let (tree, _) = wordy_tree("word-halfpage");
    let mut editor = DirEditor::new(tree.0.clone());
    for i in 0..20 {
        tree.touch(&format!("pad{i:02}.txt"));
    }
    editor.reload();
    editor.on_key(&press(KeyCode::Tab));
    editor.on_key(&press(KeyCode::Home));

    // The pane holds 9 rows: half of nine is four.
    editor.content(9, 80, false);
    editor.on_key(&ctrl(KeyCode::Char('d')));
    // Rows of the listing, `.` and `..` among them: Home is on `.`.
    assert_eq!(editor.list.cursor(), 4, "half a viewport down");
    editor.on_key(&ctrl(KeyCode::Char('u')));
    assert_eq!(editor.list.cursor(), 0, "and back up, clamped at the top");
}

#[test]
fn test_editing_an_empty_listing_is_a_no_op() {
    let tree = TempTree::new("edit-empty-listing");
    let mut editor = DirEditor::new(tree.0.clone());
    toggle_edit(&mut editor);
    assert!(editor.edit.is_none());
}

#[test]
fn test_dir_jump_targets_preview_confirm_and_cancel() {
    let tree = TempTree::new("dir-jump");
    tree.touch("apple.txt");
    tree.touch("banana.txt");
    tree.touch("cherry.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    let targets = editor.jump_targets().expect("targets");
    assert_eq!(targets.len(), 3);
    assert_eq!(
        editor.jump_cursor(),
        Some(targets[0].target),
        "on the first entry"
    );
    assert_eq!(
        targets[0].icon,
        Some(IconKind::File {
            name: "apple.txt".to_string()
        })
    );

    // Preview to the third entry, by the row its target names
    editor.list.view_mut().set_rows(10);
    let third = targets[2].target;
    editor.on_jump(JumpStep::Preview(JumpPreview::new(third)));
    assert_eq!(entry_cursor(&editor), 2);
    assert_eq!(editor.list.view().scroll(), third.saturating_sub(10 / 2));

    // Cancel restores to 0 and original scroll
    editor.on_jump(JumpStep::Cancel);
    assert_eq!(entry_cursor(&editor), 0);
    assert_eq!(editor.list.view().scroll(), 0);

    // Preview to the second entry and confirm
    let second = targets[1].target;
    editor.on_jump(JumpStep::Preview(JumpPreview::new(second)));
    editor.on_jump(JumpStep::Confirm(second));
    assert_eq!(entry_cursor(&editor), 1);
    assert_eq!(editor.list.view().scroll(), second.saturating_sub(10 / 2));
    assert!(!editor.list.is_jumping());
}

#[test]
fn test_dir_jump_targets_includes_icons_and_depth() {
    let tree = TempTree::new("dir-jump-icons");
    tree.dir("sub");
    tree.touch("sub/child.rs");
    tree.touch("main.rs");
    let mut editor = DirEditor::new(tree.0.clone());
    let sub_idx = editor
        .rows
        .iter()
        .position(|r| r.entry.name == "sub")
        .expect("sub folder");
    editor.list.set_cursor(sub_idx);
    editor.toggle_fold();

    let targets = editor.jump_targets().expect("targets");
    assert_eq!(targets.len(), 3);

    // The folder was just opened, so its icon is the open one, as the
    // listing draws it; a jump list that drew it shut would disagree with
    // the row it jumps to.
    let sub = targets
        .iter()
        .find(|target| target.target == sub_idx)
        .expect("sub is a target");
    assert_eq!(
        sub.icon,
        Some(IconKind::Dir {
            expanded: true,
            name: "sub".to_string()
        })
    );
    for target in &targets {
        let row = &editor.rows[target.target];
        if row.depth > 0 {
            let indent = "  ".repeat(row.depth);
            assert!(
                target
                    .label
                    .contains(&format!("  {indent}{}", row.entry.name)),
                "target label '{}' should indent the name by '{indent}'",
                target.label
            );
        }
    }
}

#[test]
fn test_the_header_s_path_names_the_root_and_every_folder_above_it() {
    let tree = TempTree::new("dir-path");
    let sub = tree.dir("child");
    let mut editor = DirEditor::new(sub.clone());
    let path: Vec<String> = editor
        .header()
        .path()
        .iter()
        .map(|part| part.name.clone())
        .collect();
    assert_eq!(path.first().map(String::as_str), Some("/"));
    assert_eq!(path.last().map(String::as_str), Some("child"));
    let depth = sub.ancestors().count();
    assert_eq!(path.len(), depth, "one to a folder: {path:?}");

    // A press on the part above goes there, the folder it came up from
    // selected.
    assert_eq!(editor.on_path_part(depth - 2), EditorOutcome::Consumed);
    assert_eq!(editor.root_dir(), Some(tree.0.clone()));
    assert_eq!(
        editor.on_path_part(depth),
        EditorOutcome::Ignored,
        "past the last"
    );
}

#[test]
fn test_the_column_names_follow_the_columns_shown() {
    let tree = TempTree::new("dir-columns");
    tree.touch("a.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    let names = |editor: &DirEditor| -> Vec<(String, std::ops::Range<usize>)> {
        editor
            .header()
            .columns()
            .iter()
            .map(|name| (name.text.clone(), name.cols.clone()))
            .collect()
    };
    assert!(names(&editor).is_empty(), "no columns, no names");
    // The columns end at the pane's right edge, wherever the names end.
    let width = 80;
    editor.content(10, width, false);

    editor.show_sizes = true;
    let sizes = names(&editor);
    assert_eq!(sizes.len(), 1, "{sizes:?}");
    assert_eq!(sizes[0].1.end, width, "the size alone at the edge");
    editor.show_sizes = false;

    // Each name spans its column as an entry paints it.
    editor.show_details = true;
    let details = names(&editor);
    let texts: Vec<&str> = details.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(texts, ["Size", "Age", "Permissions"]);
    assert_eq!(details[2].1.end, width, "the permissions at the edge");
    let first = editor.nav_count();
    let text = row_text(&editor.paint_row(first, std::time::SystemTime::now()).0);
    let chars: Vec<char> = text.chars().collect();
    let cell = |range: &std::ops::Range<usize>| -> String { chars[range.clone()].iter().collect() };
    assert!(cell(&details[0].1).trim_start().ends_with('B'), "{text:?}");
    assert!(cell(&details[2].1).starts_with(['r', '-']), "{text:?}");
}

#[test]
fn test_a_press_on_size_or_age_sorts_by_it_and_again_sorts_by_name() {
    let tree = TempTree::new("dir-column-sort");
    tree.touch("a.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.show_details = true;
    editor.content(10, 80, false);
    let names = |editor: &DirEditor| -> Vec<(String, Option<u16>, Option<String>)> {
        editor
            .header()
            .columns()
            .iter()
            .map(|name| (name.text.clone(), name.action, name.tooltip.clone()))
            .collect()
    };
    let shown = names(&editor);
    assert_eq!(
        shown[0],
        (
            "Size".to_string(),
            Some(rows::SORT_SIZE_ACTION),
            Some("Sort by Size".to_string())
        )
    );
    assert_eq!(shown[1].1, Some(rows::SORT_AGE_ACTION));
    assert_eq!(shown[2].1, None, "permissions sort nothing");

    assert_eq!(
        editor.on_header_part(rows::SORT_SIZE_ACTION),
        EditorOutcome::Consumed
    );
    assert_eq!(editor.sort, SortKey::Size);
    let sorted = names(&editor);
    let marked: Vec<bool> = editor
        .header()
        .columns()
        .iter()
        .map(|name| name.is_sorted)
        .collect();
    assert_eq!(marked, [true, false, false], "the sort's column marked");
    assert_eq!(sorted[0].2.as_deref(), Some("Sort by Name"));

    editor.on_header_part(rows::SORT_AGE_ACTION);
    assert_eq!(editor.sort, SortKey::Modified, "another column sorts by it");
    editor.on_header_part(rows::SORT_AGE_ACTION);
    assert_eq!(editor.sort, SortKey::Name, "the same one again, by name");
    assert_eq!(editor.on_header_part(9), EditorOutcome::Ignored);
}

#[test]
fn test_dir_editor_reads_entries_even_with_leading_slash_on_windows_path() {
    let tree = TempTree::new("dir-osc7-path");
    tree.touch("file.txt");
    let raw = tree.0.to_string_lossy();
    let uri_style_path = if raw.starts_with('/') {
        tree.0.clone()
    } else {
        PathBuf::from(format!("/{raw}"))
    };
    let editor = DirEditor::new(uri_style_path);
    assert_eq!(listed(&editor).len(), 1);
    assert_eq!(listed(&editor)[0].entry.name, "file.txt");
}

/// A listing of `a.txt`, `b.txt`, and `c.txt`, after `.` and `..`.
fn three_files(tag: &str) -> (TempTree, DirEditor) {
    let tree = TempTree::new(tag);
    for name in ["a.txt", "b.txt", "c.txt"] {
        tree.touch(name);
    }
    let editor = DirEditor::new(tree.0.clone());
    (tree, editor)
}

/// The screen row of the entry named `name`.
fn screen_row(editor: &DirEditor, name: &str) -> usize {
    let at = editor
        .rows
        .iter()
        .position(|row| row.entry.name == name)
        .expect("listed");
    at - editor.list.view().scroll()
}

#[test]
fn test_an_operator_over_a_selection_acts_on_the_entries_it_covers() {
    let (tree, mut editor) = three_files("visual-trash");
    // A mark elsewhere, and the cursor elsewhere: the selection wins.
    editor.marks.insert(&tree.path("c.txt"));
    let rows = 0..=screen_row(&editor, "b.txt");
    let outcome = editor.on_selected_rows_key(&press(KeyCode::Char('x')), rows);
    assert!(
        matches!(outcome, Some(EditorOutcome::Confirm(_))),
        "{outcome:?}"
    );
    let outcome = editor.on_confirm(true);
    let EditorOutcome::Job(JobRequest::FileOps(FileOps::Trash(paths))) = outcome else {
        panic!("expected the trash job, got {outcome:?}");
    };
    assert_eq!(
        paths,
        [tree.path("a.txt"), tree.path("b.txt")],
        "`.` and `..` left out"
    );
    assert_eq!(editor.selection, None, "the operation took it");
}

#[test]
fn test_m_over_a_selection_marks_every_entry_it_covers() {
    let (_tree, mut editor) = three_files("visual-mark");
    let rows = screen_row(&editor, "a.txt")..=screen_row(&editor, "c.txt");
    let outcome = editor.on_selected_rows_key(&press(KeyCode::Char('m')), rows.clone());
    assert_eq!(outcome, Some(EditorOutcome::Consumed));
    assert_eq!(editor.marks.len(), 3);
    editor.on_selected_rows_key(&press(KeyCode::Char('u')), rows);
    assert!(editor.marks.is_empty(), "u unmarks them");
}

#[test]
fn test_a_motion_over_a_selection_is_left_to_the_selection() {
    let (_tree, mut editor) = three_files("visual-motion");
    let rows = 0..=screen_row(&editor, "c.txt");
    assert_eq!(
        editor.on_selected_rows_key(&press(KeyCode::Char('j')), rows),
        None
    );
}

#[test]
fn test_the_actions_menu_opened_over_a_selection_acts_on_it() {
    let (tree, mut editor) = three_files("visual-actions");
    let rows = screen_row(&editor, "b.txt")..=screen_row(&editor, "c.txt");
    editor.on_selected_rows_key(&press(KeyCode::Char('a')), rows);
    assert!(editor.actions_menu, "the menu opens");
    let outcome = editor.on_key(&press(KeyCode::Char('d')));
    assert!(matches!(outcome, EditorOutcome::Confirm(_)), "{outcome:?}");
    let EditorOutcome::Job(JobRequest::FileOps(FileOps::Trash(paths))) = editor.on_confirm(true)
    else {
        panic!("expected the trash job");
    };
    assert_eq!(paths, [tree.path("b.txt"), tree.path("c.txt")]);
    assert_eq!(editor.selection, None);
}

#[test]
fn test_a_delete_runs_as_a_job_and_reports_when_it_lands() {
    // A large tree takes long to delete: the window hands it off rather
    // than doing it on its own thread.
    let tree = TempTree::new("delete-job");
    tree.touch("gone.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    let EditorOutcome::Confirm(request) = editor.on_key(&press(KeyCode::Char('X'))) else {
        panic!("expected the delete question");
    };
    assert!(request.is_destructive(), "a delete for good warns");
    let outcome = editor.on_confirm(true);
    assert!(
        matches!(
            outcome,
            EditorOutcome::Job(JobRequest::FileOps(FileOps::Delete(_)))
        ),
        "{outcome:?}"
    );
    assert!(
        tree.path("gone.txt").exists(),
        "not done on the window's thread"
    );
    settle(&mut editor, outcome);
    assert!(!tree.path("gone.txt").exists());
    assert_eq!(
        editor.notice.take(),
        Some(DirNotice::Done("deleted 1".to_string()))
    );
}

fn select(editor: &mut DirEditor, name: &str) {
    let index = editor
        .rows
        .iter()
        .position(|row| row.entry.name == name)
        .unwrap_or_else(|| panic!("no row {name}"));
    editor.list.set_cursor(index);
}

#[test]
fn test_renaming_an_entry_inside_an_open_directory_keeps_it_there() {
    // The listing's root is not where a nested entry lives: renaming
    // `nested/inner.txt` must not move it up beside `nested`.
    let tree = TempTree::new("rename-nested");
    let nested = tree.dir("nested");
    fs::write(nested.join("inner.txt"), "x").expect("inner");
    let mut editor = DirEditor::new(tree.0.clone());
    select(&mut editor, "nested");
    editor.on_key(&press(KeyCode::Tab));
    select(&mut editor, "inner.txt");
    let outcome = editor.on_key(&press(KeyCode::Char('R')));
    answer(&mut editor, outcome, "renamed.txt");
    assert!(nested.join("renamed.txt").exists(), "renamed where it was");
    assert!(!tree.path("renamed.txt").exists(), "not moved to the root");
}

#[cfg(unix)]
#[test]
fn test_enter_on_a_link_to_a_directory_goes_into_it() {
    let tree = TempTree::new("enter-link");
    let real = tree.dir("real");
    fs::write(real.join("inside.txt"), "x").expect("inside");
    std::os::unix::fs::symlink(&real, tree.path("alias")).expect("link");
    let mut editor = DirEditor::new(tree.0.clone());
    select(&mut editor, "alias");
    let outcome = editor.on_key(&press(KeyCode::Enter));
    assert_eq!(outcome, EditorOutcome::Consumed, "not opened as a file");
    assert_eq!(editor.root, tree.path("alias"));
    assert_eq!(listed(&editor)[0].entry.name, "inside.txt");
}

#[test]
fn test_a_delete_acts_on_what_its_question_named() {
    // The cursor may land elsewhere while the question is open (a re-read
    // moving the rows); the yes is about the entry it named.
    let tree = TempTree::new("delete-asked");
    tree.touch("a");
    tree.touch("b");
    let mut editor = DirEditor::new(tree.0.clone());
    select(&mut editor, "a");
    let EditorOutcome::Confirm(_) = editor.on_key(&press(KeyCode::Char('X'))) else {
        panic!("expected a confirmation");
    };
    select(&mut editor, "b");
    let outcome = editor.on_confirm(true);
    assert_eq!(
        outcome,
        EditorOutcome::Job(JobRequest::FileOps(FileOps::Delete(vec![tree.path("a")])))
    );
}

#[test]
fn test_a_slow_read_leaves_the_listing_up_and_lands_on_a_later_tick() {
    let tree = TempTree::new("slow-read");
    tree.touch("first");
    let mut editor = DirEditor::new(tree.0.clone());
    tree.touch("second");
    // A read that does not finish inside the wait leaves the rows as they
    // were and the window free; the tick takes it once it has finished.
    editor.listing_wait = Duration::ZERO;
    editor.reload();
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&editor).len() < 2 && Instant::now() < deadline {
        assert!(
            editor.next_tick().is_some(),
            "a tick is asked for while reading"
        );
        std::thread::sleep(Duration::from_millis(5));
        editor.on_tick(Instant::now());
    }
    let names: Vec<&str> = listed(&editor)
        .iter()
        .map(|row| row.entry.name.as_str())
        .collect();
    assert_eq!(names, ["first", "second"]);
    assert!(!editor.is_reading());
}

#[test]
fn test_a_newer_read_replaces_one_still_running() {
    let tree = TempTree::new("newer-read");
    tree.touch("a");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.listing_wait = Duration::ZERO;
    editor.reload();
    editor.listing_wait = Duration::from_secs(10);
    tree.touch("b");
    editor.reload();
    assert!(
        !editor.is_reading(),
        "the older read went with the newer one"
    );
    assert_eq!(listed(&editor).len(), 2);
}

#[test]
fn test_the_cursor_stays_on_its_entry_when_one_appears_above_it() {
    let tree = TempTree::new("keep-cursor");
    tree.touch("m");
    tree.touch("z");
    let mut editor = DirEditor::new(tree.0.clone());
    select(&mut editor, "m");
    tree.touch("a");
    editor.on_resume();
    assert_eq!(
        editor.selected().map(|row| row.entry.name.as_str()),
        Some("m")
    );
}

#[test]
fn test_copying_a_reference_takes_the_marks_or_else_the_cursors_directory() {
    let tree = TempTree::new("copy-reference");
    let sub = tree.dir("sub");
    tree.touch("sub/child.rs");
    tree.touch("main.rs");
    let mut editor = DirEditor::new(tree.0.clone());
    let reference = |editor: &DirEditor| editor.file_reference().expect("a reference");
    let at = |editor: &DirEditor, name: &str| {
        editor
            .rows
            .iter()
            .position(|row| row.entry.name == name)
            .expect("listed")
    };

    // Nothing marked: the directory the entry is in, not the entry itself.
    editor.list.set_cursor(at(&editor, "main.rs"));
    assert_eq!(reference(&editor), tree.0.to_string_lossy());

    // Inside an expanded folder, that folder.
    editor.list.set_cursor(at(&editor, "sub"));
    editor.toggle_fold();
    editor.list.set_cursor(at(&editor, "child.rs"));
    assert_eq!(reference(&editor), sub.to_string_lossy());

    // Marked entries: every one of them, in listing order, whatever the
    // cursor is on.
    let main = tree.0.join("main.rs");
    let child = sub.join("child.rs");
    editor.marks.toggle(&main);
    editor.marks.toggle(&child);
    assert_eq!(
        reference(&editor),
        format!("{}\n{}", child.display(), main.display())
    );
}

#[test]
fn test_the_motion_keys_mean_their_vim_motions_in_the_listing() {
    // `G` used to reload and `M` to mark everything, so the bottom and the
    // middle of the screen were the two motions a listing could not reach.
    let tree = TempTree::new("vim-motions");
    for name in ["a.txt", "b.txt", "c.txt"] {
        tree.touch(name);
    }
    let mut editor = DirEditor::new(tree.0.clone());

    editor.on_key(&press(KeyCode::Char('G')));
    assert_eq!(selected_name(&editor), "c.txt", "G is the last entry");
    assert!(editor.marks.is_empty(), "and nothing was marked");

    editor.on_key(&press(KeyCode::Char('t')));
    assert_eq!(editor.marks.len(), 3, "t marks every entry");
}

#[test]
fn test_every_key_of_the_listing_is_spelled_right() {
    assert_eq!(table::invalid_specs(&KEYS), Vec::<&str>::new());
    assert_eq!(table::invalid_specs(&EDIT_KEYS), Vec::<&str>::new());
}

#[test]
fn test_the_palette_lists_the_listing_s_commands_and_each_runs() {
    use keys::{EDIT_PALETTE, PALETTE};
    use winter_model::editor::test_support::assert_palette_commands_run;
    assert_eq!(table::unknown_ids(&KEYS, &PALETTE), Vec::<&str>::new());
    assert_eq!(
        table::unknown_ids(&EDIT_KEYS, &EDIT_PALETTE),
        Vec::<&str>::new()
    );
    let tree = TempTree::new("dir-palette");
    tree.touch("notes.txt");
    let listing = || DirEditor::new(tree.0.clone());
    assert_eq!(listing().palette_commands().len(), PALETTE.len());
    assert_palette_commands_run(listing);
    let editing = || {
        let mut editor = listing();
        let _ = editor.toggle_edit();
        editor
    };
    let titles: Vec<_> = editing()
        .palette_commands()
        .iter()
        .map(|c| c.title)
        .collect();
    assert_eq!(titles, ["Dir: Save Renames", "Dir: Throw Renames Away"]);
    assert_palette_commands_run(editing);
}

#[test]
fn test_the_key_list_groups_the_listing_s_own_keys_first_in_sections() {
    assert_eq!(
        table::unknown_ids(&KEYS, &SECTIONS),
        Vec::<&str>::new(),
        "each section starts at an entry"
    );
    let tree = TempTree::new("dir-sections");
    let editor = DirEditor::new(tree.0.clone());
    let mut groups: Vec<String> = editor.keys().into_iter().map(|row| row.group).collect();
    groups.dedup();
    let titles: Vec<&str> = SECTIONS.iter().map(|(_, title)| *title).collect();
    assert_eq!(groups[..titles.len()], titles, "{groups:?}");
}

#[test]
fn test_dir_show_scopes_inspects_entry() {
    let tree = TempTree::new("dir-scopes");
    tree.touch("file.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert!(editor.token_inspect().is_none());

    let outcome = editor.run_command(SHOW_SCOPES);
    assert_eq!(outcome, Some(EditorOutcome::Consumed));

    let data = editor.token_inspect().expect("inspect data active");
    assert_eq!(data.language, "Directory");
    assert!(data.scopes.contains(&"source.dir".to_string()));
    // Line three of the listing, under `.` and `..`.
    assert_eq!(data.position, "ln 3, col 1");

    // Escape dismisses inspection
    let esc = editor.on_key(&winter_model::input::Key::plain(KeyCode::Escape));
    assert_eq!(esc, EditorOutcome::Consumed);
    assert!(editor.token_inspect().is_none());
}

#[test]
fn test_equals_compares_the_two_marked_entries_and_asks_for_two() {
    let tree = TempTree::new("compare-marked");
    tree.touch("a.txt");
    tree.touch("b.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(
        editor.on_key(&press(KeyCode::Char('='))),
        EditorOutcome::Consumed,
        "one entry is not two"
    );
    editor.on_key(&press(KeyCode::Char('m')));
    editor.on_key(&press(KeyCode::Char('m')));
    // Read off the window's thread: the diff opens once the files land.
    assert_eq!(
        editor.on_key(&press(KeyCode::Char('='))),
        EditorOutcome::Consumed
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    let request = loop {
        if let EditorOutcome::Diff(request) = editor.on_tick(Instant::now()) {
            break request;
        }
        assert!(Instant::now() < deadline, "two files open in the diff tool");
        std::thread::sleep(Duration::from_millis(5));
    };
    let paths: Vec<_> = request.texts.iter().map(|text| text.path.clone()).collect();
    assert_eq!(
        paths,
        [Some(tree.path("a.txt")), Some(tree.path("b.txt"))],
        "each written back"
    );
}

#[test]
fn test_filesystem_change_reloads_listing_on_tick() {
    let tree = TempTree::new("watch-reload");
    tree.touch("a.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(listed(&editor).len(), 1);
    editor.on_tick(Instant::now());
    assert!(editor.next_tick().is_none(), "idle after initial read");

    // Create a new file on disk
    tree.touch("b.txt");

    // Give inotify a moment to deliver the event to the channel
    let start = Instant::now();
    let mut due = None;
    while start.elapsed() < Duration::from_millis(500) {
        std::thread::sleep(Duration::from_millis(10));
        if let Some(next) = editor.next_tick() {
            due = Some(next);
            break;
        }
    }
    let due = due.expect("watch should notice the new file");

    // First tick when news arrives drains the event channel into a burst
    editor.on_tick(due);
    // Second tick at the burst's due time executes the reload
    let burst_due = editor.next_tick().expect("burst due deadline scheduled");
    editor.on_tick(burst_due + Duration::from_millis(10));
    assert_eq!(
        listed(&editor).len(),
        2,
        "listing must reload to show b.txt"
    );
}

#[test]
fn test_a_change_under_names_being_edited_waits_without_spinning() {
    // Regression: the reload put off stayed past due, and `next_tick` named
    // that moment for as long as the names were edited: a core at full use.
    let tree = TempTree::new("watch-edit");
    tree.touch("a.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_tick(Instant::now());
    editor.enter_edit(EditMode::Normal);
    assert!(editor.edit.is_some(), "editing names");
    tree.touch("b.txt");
    let start = Instant::now();
    while editor.next_tick().is_none() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    // Take the change in, and let its sizes settle.
    let later = Instant::now() + Duration::from_secs(60);
    editor.on_tick(Instant::now());
    editor.on_tick(later);
    editor.repo.due = None;
    editor.sizes_due = false;
    assert_eq!(listed(&editor).len(), 1, "held back while editing");
    assert_eq!(editor.next_tick(), None);
    editor.edit = None;
    assert!(editor.next_tick().is_some(), "read once the edit is over");
}

#[test]
fn test_what_git_says_of_the_directory_left_marks_nothing_here() {
    // Regression: an answer landing after a move marked the new directory
    // by the old one's repository.
    let tree = TempTree::new("git-late");
    let inner = tree.dir("inner");
    let mut editor = DirEditor::new(tree.0.clone());
    let asked = editor.repo.id();
    editor.set_root(inner);
    let reply = |id| {
        JobReply::Command(winter_model::editor::CommandOutput {
            code: Some(0),
            id,
            stdout: format!("{0}\n{0}/.git\n", tree.0.display()),
            tag: vcs::TAG_ROOT,
            ..Default::default()
        })
    };
    editor.on_job(reply(asked));
    assert_eq!(editor.repo.top, None);
    let now = editor.repo.id();
    editor.on_job(reply(now));
    assert_eq!(editor.repo.top, Some(tree.0.clone()));
}

#[test]
fn test_mouse_click_selects_row() {
    let tree = TempTree::new("mouse-select");
    let _f1 = tree.touch("a.txt");
    let _f2 = tree.touch("b.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(entry_cursor(&editor), 0);

    // Rows 0 and 1 are `.` and `..`, row 2 is a.txt, row 3 is b.txt.
    let outcome = editor.on_mouse(Point {
        col: 5,
        drag: false,
        row: 3,
    });
    assert_eq!(outcome, EditorOutcome::Consumed);
    assert_eq!(entry_cursor(&editor), 1);
}

#[test]
fn test_mouse_click_fold_arrow_toggles_directory() {
    let tree = TempTree::new("mouse-fold");
    let sub = tree.dir("sub");
    fs::write(sub.join("nested.txt"), "hello").unwrap();
    let mut editor = DirEditor::new(tree.0.clone());

    assert_eq!(listed(&editor).len(), 1);
    assert!(!listed(&editor)[0].expanded);

    // Clicking on the fold arrow (row 2, past `.` and `..`, col 0)
    // expands the directory
    let outcome = editor.on_mouse(Point {
        col: 0,
        drag: false,
        row: 2,
    });
    assert_eq!(outcome, EditorOutcome::Consumed);
    assert!(listed(&editor)[0].expanded);
    assert_eq!(listed(&editor).len(), 2);
}

#[test]
fn test_mouse_double_click_opens_file() {
    let tree = TempTree::new("mouse-open");
    let file = tree.touch("readme.md");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_double_click(Point {
        col: 6,
        drag: false,
        row: 2,
    });
    assert_eq!(outcome, EditorOutcome::OpenPath(OpenTarget::file(file)));
}

#[test]
fn test_mouse_drag_is_ignored() {
    let tree = TempTree::new("mouse-drag");
    tree.touch("a.txt");
    let mut editor = DirEditor::new(tree.0.clone());

    let outcome = editor.on_mouse(Point {
        col: 5,
        drag: true,
        row: 1,
    });
    assert_eq!(outcome, EditorOutcome::Ignored);
}

#[test]
fn test_dir_editor_h_opens_in_hex_editor() {
    let tree = TempTree::new("open-hex");
    let file = tree.touch("data.bin");
    let mut editor = DirEditor::new(tree.0.clone());
    let at = editor
        .rows
        .iter()
        .position(|row| row.entry.name == "data.bin")
        .expect("listed");
    editor.list.set_cursor(at);

    let outcome = editor.on_key(&press(KeyCode::Char('H')));
    assert_eq!(outcome, EditorOutcome::OpenHex(file));
}

#[test]
fn test_the_caret_in_an_edited_name_is_the_windows_and_takes_the_modes_shape() {
    // Regression: the name drew a `│` of its own a column wide, and with no
    // caret reported the window put its one-cell block on the row too, so
    // the cursor never took the typing shape.
    let tree = TempTree::new("edit-caret-shape");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(editor.caret(), None, "browsing, the row is the cursor");
    toggle_edit(&mut editor);
    let row = &editor.rows[editor.list.cursor()];
    let name_col = rows::name_col(row);
    let caret = editor.caret().expect("a caret while editing");
    assert!(!caret.insert, "a block in Normal mode");
    assert!(caret.col >= name_col && caret.col < name_col + "notes.txt".len());
    editor.on_key(&press(KeyCode::Char('I')));
    assert_eq!(
        editor.caret(),
        Some(Caret {
            col: name_col,
            insert: true
        }),
        "the typing shape, at the name's start"
    );
}

/// The keys the open actions menu lists.
fn offered_keys(editor: &DirEditor) -> Vec<String> {
    let menu = editor.action_menu().expect("the menu is open");
    menu.commands
        .into_iter()
        .map(|command| command.key)
        .collect()
}

#[test]
fn test_the_actions_menu_offers_what_applies_and_runs_the_letter_pressed() {
    let tree = TempTree::new("actions-menu");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    assert_eq!(editor.action_menu(), None);
    editor.on_key(&press(KeyCode::Char('a')));
    let menu = editor
        .action_menu()
        .expect("the menu shows at once, as an action menu");
    assert_eq!(menu.title, "Dir: Actions");
    let keys = offered_keys(&editor);
    for key in ["o", "e", "h", "r", "c", "m", "d", "D", "p", "z"] {
        assert!(keys.contains(&key.to_string()), "{key} offered: {keys:?}");
    }
    assert!(!keys.contains(&"u".to_string()), "no archive to extract");
    assert!(
        !keys.contains(&"=".to_string()),
        "nothing marked to compare"
    );
    // A key the menu does not offer leaves it open, and says so.
    editor.on_key(&press(KeyCode::Char('q')));
    assert!(editor.action_menu().is_some());
    assert_eq!(editor.notice.take(), Some(DirNotice::NoSuchAction));
    // A letter offered runs its action and closes the menu.
    assert!(matches!(
        editor.on_key(&press(KeyCode::Char('r'))),
        EditorOutcome::Prompt(_)
    ));
    assert_eq!(editor.action_menu(), None);
}

#[test]
fn test_turning_down_a_question_the_actions_menu_asked_goes_back_to_it() {
    let tree = TempTree::new("actions-back");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Char('a')));
    let EditorOutcome::Prompt(request) = editor.on_key(&press(KeyCode::Char('r'))) else {
        panic!("expected the rename question");
    };
    editor.on_prompt(PromptReply {
        answer: None,
        tag: request.tag,
    });
    assert!(editor.action_menu().is_some(), "the actions menu is back");
}

#[test]
fn test_escape_closes_the_actions_menu_doing_nothing() {
    let tree = TempTree::new("actions-escape");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Char('a')));
    assert_eq!(
        editor.on_key(&press(KeyCode::Escape)),
        EditorOutcome::Consumed
    );
    assert_eq!(editor.action_menu(), None);
    assert!(std::path::Path::new(&tree.0).join("notes.txt").exists());
}

#[test]
fn test_the_actions_menu_offers_comparing_two_marked_files_but_not_opening_them() {
    let tree = TempTree::new("actions-marked");
    tree.touch("a.txt");
    tree.touch("b.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Char('m')));
    editor.on_key(&press(KeyCode::Char('m')));
    editor.on_key(&press(KeyCode::Char('a')));
    let keys = offered_keys(&editor);
    assert!(keys.contains(&"=".to_string()), "{keys:?}");
    assert!(
        !keys.contains(&"o".to_string()) && !keys.contains(&"h".to_string()),
        "{keys:?}"
    );
}

#[test]
fn test_the_git_actions_are_offered_only_inside_a_repository() {
    let tree = TempTree::new("actions-git");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Char('a')));
    let keys = offered_keys(&editor);
    assert!(
        !keys.contains(&"M".to_string()) && !keys.contains(&"a".to_string()),
        "no repository: {keys:?}"
    );
    editor.on_key(&press(KeyCode::Escape));
    editor.repo.top = Some(tree.0.clone());
    editor.on_key(&press(KeyCode::Char('a')));
    let keys = offered_keys(&editor);
    assert!(
        keys.contains(&"M".to_string()) && keys.contains(&"a".to_string()),
        "{keys:?}"
    );
}

#[test]
fn test_git_add_f_and_git_mv_run_git_on_the_targets() {
    let tree = TempTree::new("actions-git-run");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.repo.top = Some(tree.0.clone());
    let notes = tree.0.join("notes.txt").display().to_string();
    editor.on_key(&press(KeyCode::Char('a')));
    let EditorOutcome::Job(JobRequest::Command(add)) = editor.on_key(&press(KeyCode::Char('a')))
    else {
        panic!("git add -f runs as a job");
    };
    assert_eq!(add.program, "git");
    assert!(
        add.args.windows(2).any(|pair| pair == ["add", "-f"]),
        "{:?}",
        add.args
    );
    assert!(
        add.args.iter().any(|arg| arg.ends_with(&notes)),
        "{:?}",
        add.args
    );
    // `M` asks where to, then moves through git.
    editor.on_key(&press(KeyCode::Char('a')));
    let EditorOutcome::Prompt(ask) = editor.on_key(&Key {
        shift: true,
        ..press(KeyCode::Char('M'))
    }) else {
        panic!("git mv asks where to");
    };
    let EditorOutcome::Job(JobRequest::Command(mv)) = editor.on_prompt(PromptReply {
        answer: Some("moved.txt".to_string()),
        tag: ask.tag,
    }) else {
        panic!("git mv runs as a job");
    };
    assert!(mv.args.contains(&"mv".to_string()), "{:?}", mv.args);
    let ends = &mv.args[mv.args.len() - 2..];
    assert_eq!(
        (ends[0].as_str(), ends[1].ends_with("moved.txt")),
        (notes.as_str(), true),
        "{:?}",
        mv.args
    );
}

#[test]
fn test_the_repository_root_and_gits_own_directory_are_read_apart() {
    let (root, git_dir) = vcs::parse_root("/work/w\n/main/.git/worktrees/w\n").expect("both");
    assert_eq!(
        (root.as_path(), git_dir.as_path()),
        (
            std::path::Path::new("/work/w"),
            std::path::Path::new("/main/.git/worktrees/w")
        )
    );
    assert_eq!(vcs::parse_root("/work/w\n"), None, "both are needed");
}

#[test]
fn test_a_change_under_a_folded_directory_sends_for_the_git_marks_again() {
    // Regression: the marks were read again only with the listing, so a
    // stage, a commit, or an edit inside a folded directory left them stale.
    let tree = TempTree::new("repo-watch");
    tree.dir("src");
    tree.dir(".git/refs");
    let mut editor = DirEditor::new(tree.0.clone());
    let reply = format!("{}\n{}\n", tree.0.display(), tree.0.join(".git").display());
    editor.repo.on_reply(vcs::TAG_ROOT, true, &reply);
    assert!(
        editor.repo.watch.is_starting(),
        "the repository is followed"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while editor.repo.watch.get().is_none() && Instant::now() < deadline {
        editor.on_tick(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(editor.repo.watch.get().is_some(), "the watch was set up");
    editor.repo.due = None;
    std::fs::write(tree.0.join("src").join("lib.rs"), "// changed").expect("a change");
    while editor.repo.due.is_none() && Instant::now() < deadline {
        editor.repo.look(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(editor.repo.due.is_some(), "the marks are sent for again");
    // Outside any repository, nothing is followed.
    editor.repo.on_reply(vcs::TAG_ROOT, false, "");
    assert!(!editor.repo.watch.is_watching());
}

/// Unfold the directory listed as `name`.
fn unfold(editor: &mut DirEditor, name: &str) {
    let at = editor.rows.iter().position(|row| row.entry.name == name);
    editor.list.set_cursor(at.expect("listed"));
    editor.on_key(&press(KeyCode::Char('l')));
}

/// What git prints for the root of the repository at `top`.
fn root_reply(top: &Path) -> String {
    format!("{0}\n{0}/.git\n", top.display())
}

/// A listing with the repository `inner` unfolded, inside one ignoring it.
fn inner_repo_unfolded(tree: &TempTree) -> DirEditor {
    tree.dir("inner/.git/refs");
    tree.dir("target/debug");
    let mut editor = DirEditor::new(tree.0.clone());
    unfold(&mut editor, "target");
    unfold(&mut editor, "inner");
    editor
        .repo
        .on_reply(vcs::TAG_ROOT, true, &root_reply(&tree.0));
    editor
        .repo
        .on_reply(vcs::TAG_STATUS, true, "! inner/\0! target/\0");
    editor
}

#[test]
fn test_files_of_an_unfolded_repository_are_marked_by_it_and_not_the_one_around() {
    // Regression: a home directory under git ignores each project in it, and
    // every file of a project unfolded there was marked ignored.
    let tree = TempTree::new("repo-nested");
    let mut editor = inner_repo_unfolded(&tree);
    let status = |editor: &DirEditor, path: &str| editor.git_status(&tree.0.join(path));
    assert_eq!(status(&editor, "inner/a.rs"), None, "not yet answered");
    assert_eq!(status(&editor, "inner"), Some(GitStatus::Ignored));
    assert_eq!(status(&editor, "target/debug"), Some(GitStatus::Ignored));

    let id = editor.inner_repos[0].id();
    let reply = |tag, stdout: String| {
        JobReply::Command(winter_model::editor::CommandOutput {
            code: Some(0),
            id,
            stdout,
            tag,
            ..Default::default()
        })
    };
    let asked = editor.on_job(reply(vcs::TAG_ROOT, root_reply(&tree.0.join("inner"))));
    let EditorOutcome::Job(JobRequest::Command(asked)) = asked else {
        panic!("the status is sent for: {asked:?}");
    };
    assert_eq!((asked.cwd, asked.id), (tree.0.join("inner"), id));
    let changed = "1 .M N... 100644 100644 100644 a a a.rs\0";
    editor.on_job(reply(vcs::TAG_STATUS, changed.to_string()));
    assert_eq!(status(&editor, "inner/a.rs"), Some(GitStatus::Modified));
    assert_eq!(status(&editor, "inner/b.rs"), None, "clean there");
    assert_eq!(status(&editor, "target/debug"), Some(GitStatus::Ignored));
}

#[test]
fn test_an_unfolded_repository_is_asked_once_and_let_go_when_folded() {
    let tree = TempTree::new("repo-nested-fold");
    let mut editor = inner_repo_unfolded(&tree);
    let inner = tree.0.join("inner");
    let asked: Vec<PathBuf> = (0..4)
        .filter_map(|_| match editor.on_tick(Instant::now()) {
            EditorOutcome::Job(JobRequest::Command(asked)) => Some(asked.cwd),
            _ => None,
        })
        .collect();
    assert_eq!(asked, [tree.0.clone(), inner], "each in its own place");
    assert!(
        editor.inner_repos[0].next_look(Instant::now()).is_none(),
        "nothing more until it changes"
    );

    editor.on_key(&press(KeyCode::Char('h')));
    assert!(editor.inner_repos.is_empty(), "folded, not followed");
}

#[test]
fn test_an_unfolded_repository_is_unwatched_while_hidden_and_read_when_shown() {
    let tree = TempTree::new("repo-nested-hidden");
    let mut editor = inner_repo_unfolded(&tree);
    let top = root_reply(&tree.0.join("inner"));
    editor.inner_repos[0].on_reply(vcs::TAG_ROOT, true, &top);
    editor.inner_repos[0].due = None;
    assert!(editor.inner_repos[0].watch.is_watching());

    editor.on_hidden();
    let now = Instant::now();
    assert!(!editor.inner_repos[0].watch.is_watching());
    assert_eq!(editor.inner_repos[0].next_look(now), None, "no work unseen");

    let _ = editor.on_shown();
    assert!(editor.inner_repos[0].due.is_some(), "read what was missed");
}

#[test]
fn test_a_failed_status_keeps_the_watch_and_the_marks_and_asks_again() {
    // Git part-way through a rebase or a checkout fails a status: the
    // listing keeps following the repository, rather than going quiet for
    // good, and asks again a little later, then later still.
    let tree = TempTree::new("repo-retry");
    tree.dir(".git/refs");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    let root = format!("{}\n{}\n", tree.0.display(), tree.0.join(".git").display());
    editor.repo.on_reply(vcs::TAG_ROOT, true, &root);
    editor.repo.on_reply(
        vcs::TAG_STATUS,
        true,
        "1 .M N... 100644 100644 100644 a a notes.txt\0",
    );
    let marks = editor.repo.marks.clone();
    assert!(!marks.is_empty(), "a change marked");

    editor.repo.due = None;
    let before = Instant::now();
    editor.repo.on_reply(vcs::TAG_STATUS, false, "");
    assert!(editor.repo.watch.is_watching());
    assert_eq!(editor.repo.marks, marks, "the marks stay until git answers");
    let first = editor.repo.due.expect("asked again").duration_since(before);

    editor.repo.due = None;
    let before = Instant::now();
    editor.repo.on_reply(vcs::TAG_STATUS, false, "");
    let second = editor.repo.due.expect("asked again").duration_since(before);
    assert!(
        second > first,
        "a second failure waits longer: {first:?} then {second:?}"
    );

    editor.repo.on_reply(vcs::TAG_STATUS, true, "");
    assert_eq!(editor.repo.failures, 0, "an answer starts the waits over");
}

#[test]
fn test_the_window_taking_the_keyboard_back_reads_the_marks_again() {
    // Another app may have run git while Winter was away, whether or not
    // the watch saw it.
    let tree = TempTree::new("repo-focus");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.repo.due = None;
    editor.on_window_focus();
    assert!(editor.repo.due.is_some_and(|due| due <= Instant::now()));
}

#[test]
fn test_the_actions_menu_is_walked_with_the_arrows_and_enter_runs_the_one_selected() {
    let tree = TempTree::new("actions-walk");
    tree.touch("notes.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.on_key(&press(KeyCode::Char('a')));
    assert_eq!(editor.action_menu().expect("open").selected, 0);
    editor.on_key(&press(KeyCode::Up));
    assert_eq!(
        editor.action_menu().expect("open").selected,
        0,
        "held at the first"
    );
    // Down past open, open externally, and the hex editor, to the rename.
    for _ in 0..3 {
        editor.on_key(&press(KeyCode::Down));
    }
    let menu = editor.action_menu().expect("open");
    assert_eq!(menu.commands[menu.selected].key, "r");
    assert!(
        matches!(
            editor.on_key(&press(KeyCode::Enter)),
            EditorOutcome::Prompt(_)
        ),
        "the rename asks for a name"
    );
    assert_eq!(editor.action_menu(), None);
}

#[test]
fn test_dot_and_dot_dot_lead_out_and_are_never_acted_on() {
    let tree = TempTree::new("nav-rows");
    let inner = tree.dir("inner");
    std::fs::write(inner.join("a.txt"), "").expect("written");
    let mut editor = DirEditor::new(inner.clone());
    let names: Vec<&str> = editor
        .rows
        .iter()
        .map(|row| row.entry.name.as_str())
        .collect();
    assert_eq!(names, [".", "..", "a.txt"]);
    assert_eq!(
        selected_name(&editor),
        "a.txt",
        "a directory opens on its first entry"
    );

    editor.list.set_cursor(1);
    assert!(
        editor.targets().is_empty(),
        "`..` is no target, nor its directory"
    );
    editor.mark_all();
    assert_eq!(
        editor.targets(),
        [inner.join("a.txt")],
        "marking all leaves them out"
    );
    editor.marks.clear();

    editor.list.set_cursor(1);
    editor.on_key(&press(KeyCode::Enter));
    assert_eq!(editor.root, tree.0, "`..` goes up");
    assert_eq!(selected_name(&editor), "inner", "onto the directory left");
}

#[test]
fn test_j_and_k_step_through_a_wrapped_entry_by_screen_rows() {
    let tree = TempTree::new("screen-rows");
    let long = tree.touch(&format!("{}.txt", "n".repeat(60)));
    tree.touch("z.txt");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.content(20, 30, true);
    assert!(editor.list.select(&long), "the long name is listed");
    winter_model::list::test_support::assert_steps_screen_rows(&mut editor, 20, 30);
}

#[test]
fn test_a_folder_moved_in_while_the_listing_was_out_of_sight_shows_once_shown() {
    let tree = TempTree::new("moved-in-hidden");
    let elsewhere = TempTree::new("moved-in-source");
    let moved = elsewhere.dir("rsolver");
    let mut editor = DirEditor::new(tree.0.clone());
    let into = tree.path("rsolver");
    assert_catches_up_when_shown(
        &mut editor,
        || fs::rename(&moved, &into).expect("moved in"),
        |editor, _| {
            let wait = Instant::now() + Duration::from_secs(5);
            let has =
                |editor: &DirEditor| listed(editor).iter().any(|row| row.entry.name == "rsolver");
            while !has(editor) && Instant::now() < wait {
                editor.on_tick(Instant::now());
                std::thread::sleep(Duration::from_millis(10));
            }
            has(editor)
        },
    );
}

#[test]
fn test_a_folder_not_on_disk_is_missing_and_one_there_is_not() {
    let tree = TempTree::new("missing");
    let mut here = DirEditor::new(tree.0.clone());
    let _ = here.on_shown();
    assert!(!here.is_missing_on_disk(), "the folder is there");
    let mut gone = DirEditor::new(tree.path("never-made"));
    let _ = gone.on_shown();
    assert!(gone.is_missing_on_disk(), "the folder is not there");
}

#[test]
fn test_sorting_by_size_orders_folders_by_the_totals_they_show() {
    // The listing was ordered by each folder's own entry, the same few
    // bytes for every folder, so their walked totals never moved them.
    let tree = TempTree::new("sort-size");
    let small = tree.dir("aaa");
    let big = tree.dir("bbb");
    tree.dir("ccc");
    fs::write(tree.path("short.txt"), "x").expect("a file");
    fs::write(tree.path("long.txt"), "x".repeat(100)).expect("a file");
    let mut editor = DirEditor::new(tree.0.clone());
    editor.show_sizes = true;
    editor.sort = SortKey::Size;
    editor.reload();
    let names = |editor: &DirEditor| -> Vec<String> {
        listed(editor)
            .iter()
            .map(|row| row.entry.name.clone())
            .collect()
    };
    assert_eq!(
        names(&editor),
        ["aaa", "bbb", "ccc", "long.txt", "short.txt"],
        "folders by name until walked, files by length"
    );
    editor.list.select(&small);
    editor.on_job(JobReply::DirSize {
        bytes: 10,
        inner: Vec::new(),
        path: small.clone(),
    });
    editor.on_job(JobReply::DirSize {
        bytes: 500,
        inner: Vec::new(),
        path: big,
    });
    assert_eq!(
        names(&editor),
        ["bbb", "aaa", "ccc", "long.txt", "short.txt"],
        "the larger total first, the folder not walked yet after both"
    );
    assert_eq!(
        editor.rows[editor.list.cursor()].entry.path,
        small,
        "the cursor stays on its folder as it moves"
    );
}
