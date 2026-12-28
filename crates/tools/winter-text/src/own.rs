//! The text editor's own commands: those that reach past the text Cherry
//! edits, to a terminal, the clipboard, git, a dictionary, the problems
//! checkers found, or how every editor draws. Each is described here once,
//! for the palette to list and `keybindings.darl` to bind.

use std::ops::Range;

use cherry::{CommandInfo, Document, Mode, Position, Utf16Position, View};
use winter_base::project;
use winter_model::editor::{
    CommandRequest, EditorCommand, EditorOutcome, GitViewRequest, JobRequest, PaletteCommand,
    PromptReply, PromptRequest,
};
use winter_model::paint::{Row, Span, Style};
use winter_vcs::exec::{self, Pathspec};

use crate::notice::TextNotice;
use crate::{TextEditor, compare, glyphs, session};

// ========================================================================
// Constants
// ========================================================================

/// The command that leaves a visual mode.
const EXIT_VISUAL: &str = "exit_visual";

/// The dictionary program a word is looked up in.
const DICTIONARY: &str = "goldendict";

/// The tag of a dictionary lookup, whose failure is told.
pub(crate) const TAG_LOOK_UP: &str = "look_up_word";

/// The tag of the question asking for an offset to go to.
const TAG_OFFSET: &str = "offset";

/// How many rows sticky scroll pins when on.
const STICKY_ROWS: usize = 3;

/// The window's command that runs the test the cursor is in, which the text
/// editor's block binds and the editor hands back to the window.
pub(crate) const RUN_TEST: EditorCommand = EditorCommand {
    label: "Test: Run at Cursor",
    name: "run_test_at_cursor",
};

/// What a command runs.
type Run = fn(&mut TextEditor) -> EditorOutcome;

/// Each command: its description and what it runs, by id.
const COMMANDS: &[(CommandInfo, Run)] = &[
    (
        CommandInfo::new("blame_file", "Git: Blame File"),
        blame_file,
    ),
    (
        CommandInfo::new("compare_with_buffer", "Diff: Compare with Buffer"),
        compare::with_buffer,
    ),
    (
        CommandInfo::new("compare_with_clipboard", "Diff: Compare with Clipboard"),
        compare::with_clipboard,
    ),
    (
        CommandInfo::new("compare_with_disk", "Diff: Compare with Disk").keywords(&["saved"]),
        compare::with_disk,
    ),
    (
        CommandInfo::new("compare_with_file", "Diff: Compare with File"),
        compare::with_file,
    ),
    (
        CommandInfo::new("compare_with_revision", "Diff: Compare with Revision")
            .keywords(&["git", "commit"]),
        compare::with_revision,
    ),
    (
        CommandInfo::new("copy_rich_text", "Clipboard: Copy as Rich Text")
            .keywords(&["html", "colors"]),
        copy_rich_text,
    ),
    (
        CommandInfo::new("display_offset", "Editor: Display Offset").keywords(&["position"]),
        display_offset,
    ),
    (
        CommandInfo::new("insert_symbol", "Edit: Insert Symbol")
            .keywords(&["greek", "math", "unicode"]),
        glyphs::ask,
    ),
    (
        CommandInfo::new("look_up_word", "Dictionary: Look Up Word")
            .keywords(&["define", "goldendict"]),
        look_up_word,
    ),
    (
        CommandInfo::new("merge_file", "Merge: Merge File").keywords(&["ediff"]),
        compare::merge_file,
    ),
    (
        CommandInfo::new("navigate_to_offset", "Navigate: To Offset").keywords(&["goto char"]),
        ask_offset,
    ),
    (
        CommandInfo::new("next_problem_in_file", "Problems: Next Problem in File")
            .keywords(&["diagnostic", "error"]),
        |editor| step_problem(editor, true),
    ),
    (
        CommandInfo::new("prev_problem_in_file", "Problems: Previous Problem in File")
            .keywords(&["diagnostic", "error"]),
        |editor| step_problem(editor, false),
    ),
    (
        CommandInfo::new("recover_unsaved_edits", "File: Recover Unsaved Edits")
            .keywords(&["crash", "restore", "backup"]),
        recover_unsaved_edits,
    ),
    (
        CommandInfo::new(
            "resolve_conflicts_in_diff",
            "Merge: Resolve Conflicts in Diff",
        )
        .keywords(&["3-way", "three-way", "ediff"]),
        compare::resolve_conflicts,
    ),
    (
        CommandInfo::new("send_to_terminal", "Editor: Send to Terminal").keywords(&["repl", "run"]),
        send_to_terminal,
    ),
    (
        CommandInfo::new("toggle_inlay_hints", "Editor: Toggle Inlay Hints"),
        toggle_inlay_hints,
    ),
    (
        CommandInfo::new(
            "toggle_occurrence_highlights",
            "Editor: Toggle Occurrence Highlights",
        ),
        toggle_occurrence_highlights,
    ),
    (
        CommandInfo::new("toggle_sticky_scroll", "Editor: Toggle Sticky Scroll"),
        toggle_sticky_scroll,
    ),
    (
        CommandInfo::new("toggle_swatches", "Editor: Toggle Color Swatches"),
        toggle_swatches,
    ),
];

// ========================================================================
// Functions
// ========================================================================

/// The commands, as the keymap knows them.
pub fn commands() -> impl Iterator<Item = EditorCommand> {
    let own = COMMANDS.iter().map(|(info, _)| EditorCommand {
        label: info.title,
        name: info.id,
    });
    own.chain([RUN_TEST])
}

/// The commands the palette lists for a file in `language`.
pub(crate) fn palette(language: &str) -> impl Iterator<Item = PaletteCommand> {
    COMMANDS
        .iter()
        .map(|(info, _)| info)
        .filter(move |info| info.works_in(language))
        .map(|info| PaletteCommand {
            id: info.id,
            keys: None,
            keywords: info.keywords,
            title: info.title,
        })
}

/// Runs the command `id` in `editor`; `None` for none of these.
pub(crate) fn run(editor: &mut TextEditor, id: &str) -> Option<EditorOutcome> {
    let (_, run) = COMMANDS.iter().find(|(info, _)| info.id == id)?;
    Some(run(editor))
}

/// Takes the answer to the question asking for an offset: the cursor goes
/// to that char; `None` for an answer to another question.
pub(crate) fn on_prompt(editor: &mut TextEditor, reply: &PromptReply) -> Option<EditorOutcome> {
    if reply.tag != TAG_OFFSET {
        return None;
    }
    let offset = reply
        .answer
        .as_deref()
        .map(str::trim)
        .map(str::parse::<usize>);
    match offset {
        Some(Ok(offset)) => {
            let view = editor.view_id();
            session::with(|session| {
                let len = session
                    .editor
                    .document(editor.document)
                    .map_or(0, Document::len_chars);
                session.editor.set_cursor(view, offset.min(len));
            });
        }
        Some(Err(_)) => {
            editor.notice = Some(TextNotice::CommandFailed("Not an offset".into()));
        }
        None => {}
    }
    Some(EditorOutcome::Consumed)
}

/// `recover_unsaved_edits`: the edits an earlier window left unsaved, put in
/// the text for the user to save, or to undo.
fn recover_unsaved_edits(editor: &mut TextEditor) -> EditorOutcome {
    let view = editor.view_id();
    if !session::with(|session| session.recover(editor.document, view)) {
        editor.notice = Some(TextNotice::NoneLeftBehind);
    }
    EditorOutcome::Consumed
}

/// `send_to_terminal`: the selection, or the cursor's line, typed into a
/// terminal beside the editor and run; with nothing selected the cursor
/// goes on to the next line, so pressing it again walks through a script.
fn send_to_terminal(editor: &mut TextEditor) -> EditorOutcome {
    let view = editor.view_id();
    let sent = session::with(|session| {
        let state = session.editor.view(view)?;
        let document = session.editor.document(editor.document)?;
        if let Some(range) = selected(state, document) {
            return Some((document.slice(range), None));
        }
        let line = document.char_to_position(state.cursor())?.line;
        let next = document.position_to_char(Position {
            column: 0,
            line: line + 1,
        });
        Some((document.line_text(line)?, Some(next)))
    });
    let Some((text, next)) = sent else {
        return EditorOutcome::Consumed;
    };
    session::with(|session| match next {
        Some(Some(next)) => session.editor.set_cursor(view, next),
        Some(None) => {}
        // The command exists in every editing style, so it runs.
        None => drop(session.editor.run_command(view, EXIT_VISUAL, None)),
    });
    EditorOutcome::SendToTerminal(text)
}

/// `copy_rich_text`: the lines the selection covers, or every line, onto
/// the clipboard in their syntax colors, as HTML beside the plain text.
fn copy_rich_text(editor: &mut TextEditor) -> EditorOutcome {
    let view = editor.view_id();
    let picked = session::with(|session| {
        let state = session.editor.view(view)?;
        let document = session.editor.document(editor.document)?;
        let lines = session.lines(editor.document);
        let covered = match selected(state, document) {
            Some(range) => {
                let first = document.char_to_position(range.start)?.line;
                let last = document
                    .char_to_position(range.end.max(range.start + 1) - 1)?
                    .line;
                first..last + 1
            }
            None => 0..lines.len(),
        };
        Some((lines, covered))
    });
    let Some((lines, covered)) = picked else {
        return EditorOutcome::Consumed;
    };
    let mut highlighter = lines
        .first()
        .and_then(|first| winter_syntax::lines_of(&editor.path, first));
    let rows: Vec<Row> = lines
        .iter()
        .take(covered.end)
        .map(|line| {
            let styles = match highlighter.as_mut() {
                Some(highlighter) => winter_syntax::line_styles(highlighter, line),
                None => vec![Style::Normal; line.chars().count()],
            };
            runs(line, &styles)
        })
        .skip(covered.start)
        .collect();
    let text = lines[covered].join("\n");
    EditorOutcome::CopyStyled { rows, text }
}

/// `blame_file`: who last changed each line of the file, in a git view.
fn blame_file(editor: &mut TextEditor) -> EditorOutcome {
    let root = editor.path.parent().and_then(project::repository_root);
    let relative = root
        .as_deref()
        .and_then(|root| editor.path.strip_prefix(root).ok())
        .map(|path| path.to_string_lossy().into_owned());
    let (Some(root), Some(relative)) = (root, relative) else {
        editor.notice = Some(TextNotice::CommandFailed(
            "The file is in no git repository".into(),
        ));
        return EditorOutcome::Consumed;
    };
    EditorOutcome::GitView(GitViewRequest {
        git_dir: None,
        request: exec::blame(&root, &Pathspec::new(relative)),
        root,
    })
}

/// `look_up_word`: the word at the cursor, looked up in GoldenDict.
fn look_up_word(editor: &mut TextEditor) -> EditorOutcome {
    let word = editor.word_here();
    if word.is_empty() {
        editor.notice = Some(TextNotice::NoneFound("word at the cursor"));
        return EditorOutcome::Consumed;
    }
    let cwd = editor.path.parent().map(Into::into).unwrap_or_default();
    EditorOutcome::Job(JobRequest::Command(CommandRequest {
        args: vec![word],
        cwd,
        env: Vec::new(),
        id: 0,
        program: DICTIONARY.to_owned(),
        stdin: None,
        tag: TAG_LOOK_UP,
    }))
}

/// `display_offset`: which char the cursor is on, of how many.
fn display_offset(editor: &mut TextEditor) -> EditorOutcome {
    let view = editor.view_id();
    let place = session::with(|session| {
        let cursor = session.editor.view(view)?.cursor();
        let len = session.editor.document(editor.document)?.len_chars();
        Some((cursor, len))
    });
    if let Some((cursor, len)) = place {
        editor.notice = Some(TextNotice::Offset(cursor, len));
    }
    EditorOutcome::Consumed
}

/// `navigate_to_offset`: asks for the char to go to.
fn ask_offset(_: &mut TextEditor) -> EditorOutcome {
    EditorOutcome::Prompt(PromptRequest {
        initial: String::new(),
        label: "Go to offset".into(),
        mode: Default::default(),
        tag: TAG_OFFSET,
    })
}

/// Moves the cursor to the start of the next (`forward`) or previous
/// problem checkers found in the file; nothing past the last or first.
fn step_problem(editor: &mut TextEditor, forward: bool) -> EditorOutcome {
    let view = editor.view_id();
    let moved = session::with(|session| {
        let problems = session.files.get(&editor.document)?.problems.clone();
        let document = session.editor.document(editor.document)?;
        let cursor = session.editor.view(view)?.cursor();
        let starts = problems.iter().filter_map(|problem| {
            document.utf16_position_to_char(Utf16Position {
                column: problem.range.start.character as usize,
                line: problem.range.start.line as usize,
            })
        });
        let target = match forward {
            true => starts.filter(|start| *start > cursor).min(),
            false => starts.filter(|start| *start < cursor).max(),
        }?;
        session.editor.set_cursor(view, target);
        Some(())
    });
    if moved.is_none() {
        editor.notice = Some(TextNotice::NoneFound("problem"));
    }
    EditorOutcome::Consumed
}

/// `toggle_inlay_hints`: a language server's hints shown in every editor,
/// or hidden.
fn toggle_inlay_hints(editor: &mut TextEditor) -> EditorOutcome {
    let on = editor.toggle_hints();
    editor.notice = Some(TextNotice::Toggled("Inlay hints", on));
    EditorOutcome::Consumed
}

/// `toggle_occurrence_highlights`: the other places of the word at the
/// cursor lit, or not.
fn toggle_occurrence_highlights(editor: &mut TextEditor) -> EditorOutcome {
    let on = toggle_option(|options| {
        options.light_occurrences = !options.light_occurrences;
        options.light_occurrences
    });
    editor.notice = Some(TextNotice::Toggled("Occurrence highlights", on));
    EditorOutcome::Consumed
}

/// `toggle_sticky_scroll`: the function or heading the top line is in
/// pinned over the text, or not.
fn toggle_sticky_scroll(editor: &mut TextEditor) -> EditorOutcome {
    let on = toggle_option(|options| {
        options.sticky_scroll = match options.sticky_scroll {
            0 => STICKY_ROWS,
            _ => 0,
        };
        options.sticky_scroll > 0
    });
    editor.notice = Some(TextNotice::Toggled("Sticky scroll", on));
    EditorOutcome::Consumed
}

/// `toggle_swatches`: a color written in the text drawn on that color, or
/// not.
fn toggle_swatches(editor: &mut TextEditor) -> EditorOutcome {
    let on = session::with(session::Session::toggle_swatches);
    editor.notice = Some(TextNotice::Toggled("Color swatches", on));
    EditorOutcome::Consumed
}

/// Changes the options of every editor as `change` does, returning what
/// it returns: whether what it toggled is now on.
fn toggle_option(change: impl FnOnce(&mut cherry::EditorOptions) -> bool) -> bool {
    session::with(|session| {
        let mut options = *session.editor.options();
        let on = change(&mut options);
        session.editor.set_options(options);
        on
    })
}

/// The chars a visual mode in `view` selects: from the first to past the
/// last, whole lines in Visual Line mode; `None` outside the visual modes.
pub(crate) fn selected(view: &View, document: &Document) -> Option<Range<usize>> {
    let anchor = view.visual_anchor()?;
    let (start, end) = (anchor.min(view.cursor()), anchor.max(view.cursor()));
    match view.mode() {
        Mode::Visual => Some(start..document.next_grapheme_boundary(end)),
        Mode::VisualLine | Mode::VisualBlock => {
            let first = document.char_to_position(start)?.line;
            let last = document.char_to_position(end)?.line;
            let from = document.position_to_char(Position {
                column: 0,
                line: first,
            })?;
            let to = document.position_to_char(Position {
                column: 0,
                line: last,
            })?;
            Some(from..to + document.line_text(last)?.chars().count())
        }
        _ => None,
    }
}

/// `line` in runs of one style, as it is painted.
fn runs(line: &str, styles: &[Style]) -> Row {
    let mut row: Row = Vec::new();
    for (c, style) in line.chars().zip(styles.iter().copied()) {
        match row.last_mut() {
            Some(last) if last.style == style => last.text.push(c),
            _ => row.push(Span::new(style, c.to_string())),
        }
    }
    row
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::editor::Page as _;
    use winter_model::input::{Key, KeyCode};

    use super::*;

    /// A text editor on a file of its own holding `text`, named for the
    /// test `name`.
    fn editor(name: &str, text: &str) -> TextEditor {
        let dir = std::env::temp_dir().join(format!("winter-own-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let file = dir.join("script.sh");
        std::fs::write(&file, text).expect("written");
        TextEditor::new(file, None).expect("opens")
    }

    /// The char the cursor of `editor` is on.
    fn cursor(editor: &TextEditor) -> usize {
        let view = editor.view_id();
        session::with(|session| session.editor.view(view).map_or(0, View::cursor))
    }

    #[test]
    fn test_an_excerpt_is_the_whole_lines_a_selection_touches_or_the_cursor_s() {
        let mut editor = editor("excerpt", "one\ntwo\nthree\n");
        let got = |editor: &TextEditor| {
            let excerpt = editor.excerpt(None).expect("lines");
            (excerpt.text, excerpt.lines)
        };
        assert_eq!(got(&editor), ("one".to_string(), Some(1..=1)));
        for c in "lvj".chars() {
            editor.on_key(&Key::plain(KeyCode::Char(c)));
        }
        assert_eq!(got(&editor), ("one\ntwo".to_string(), Some(1..=2)));
    }

    #[test]
    fn test_sending_a_line_sends_it_and_steps_to_the_next() {
        let mut editor = editor("send", "echo a\necho b\n");
        let sent = editor.run_command("send_to_terminal");
        assert_eq!(sent, Some(EditorOutcome::SendToTerminal("echo a".into())));
        assert_eq!(cursor(&editor), 7, "on the next line");
    }

    #[test]
    fn test_going_to_an_offset_takes_the_typed_char_clamped_to_the_text() {
        let mut editor = editor("offset", "abcdef");
        let asked = editor.run_command("navigate_to_offset");
        assert!(matches!(asked, Some(EditorOutcome::Prompt(_))));
        let reply = |answer: &str| PromptReply {
            answer: Some(answer.into()),
            tag: TAG_OFFSET,
        };
        editor.on_prompt(reply("3"));
        assert_eq!(cursor(&editor), 3);
        editor.on_prompt(reply("99"));
        assert_eq!(cursor(&editor), 6, "the end");
    }

    #[test]
    fn test_every_command_is_run_by_its_id_and_listed() {
        let mut editor = editor("listed", "x");
        for (info, _) in COMMANDS {
            assert!(palette("shell").any(|row| row.id == info.id), "{}", info.id);
        }
        assert!(run(&mut editor, "no_such_command").is_none());
    }

    #[test]
    fn test_runs_join_chars_of_one_style() {
        let row = runs(
            "ab c",
            &[Style::Accent, Style::Accent, Style::Normal, Style::Normal],
        );
        let texts: Vec<&str> = row.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(texts, ["ab", " c"]);
    }
}
