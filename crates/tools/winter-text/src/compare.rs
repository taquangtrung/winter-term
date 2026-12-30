//! Comparing the file with another text in the diff tool, as Emacs' ediff
//! does: the file on disk, the clipboard, another open file, any file, or a
//! revision; merging another file into it; and resolving its merge
//! conflicts with each side whole. The file's own text is always the last
//! of the texts compared, written back to the file.

use std::path::{Path, PathBuf};

use winter_model::editor::{
    CommandRequest, DiffMerge, DiffRequest, DiffText, EditorOutcome, JobRequest, PickPlacement,
    PickRequest, PromptReply, PromptRequest,
};
use winter_model::text_file;

use crate::conflict::{self, Resolution};
use crate::notice::TextNotice;
use crate::{TextEditor, session};

// ========================================================================
// Constants
// ========================================================================

/// The tags of the questions the comparisons ask.
const ASK_BUFFER: &str = "compare_buffer";
const ASK_FILE: &str = "compare_file";
const ASK_MERGE: &str = "merge_file";
const ASK_REVISION: &str = "compare_revision";

/// The tag of the read of a revision of the file.
pub(crate) const TAG_REVISION: &str = "compare_revision";

/// The revision the question asking for one starts with.
const HEAD: &str = "HEAD";

// ========================================================================
// Data Structures
// ========================================================================

/// What a comparison waits on before it can open.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum Waiting {
    /// The clipboard's text, which a paste hands over.
    Clipboard,
    /// Nothing.
    #[default]
    Nothing,
    /// The read of the file as this revision has it.
    Revision(String),
}

// ========================================================================
// Functions
// ========================================================================

/// `compare_with_disk`: the file as saved against its text.
pub(crate) fn with_disk(editor: &mut TextEditor) -> EditorOutcome {
    let path = editor.path.clone();
    match file_text(&path, format!("{} (on disk)", label(&path))) {
        Some(disk) => compare(editor, disk, None),
        None => failed(editor, &path),
    }
}

/// `compare_with_clipboard`: the clipboard's text against the file's,
/// once the host hands it over as a paste.
pub(crate) fn with_clipboard(editor: &mut TextEditor) -> EditorOutcome {
    editor.compare = Waiting::Clipboard;
    EditorOutcome::Paste
}

/// `compare_with_buffer`: asks which other open file to compare with.
pub(crate) fn with_buffer(editor: &mut TextEditor) -> EditorOutcome {
    let others: Vec<String> = session::with(|session| {
        let mut paths: Vec<String> = session
            .files
            .iter()
            .filter(|(document, _)| **document != editor.document)
            .map(|(_, file)| file.path.to_string_lossy().into_owned())
            .collect();
        paths.sort();
        paths
    });
    if others.is_empty() {
        editor.notice = Some(TextNotice::NoneFound("other open file"));
        return EditorOutcome::Consumed;
    }
    EditorOutcome::Pick(PickRequest {
        icons: Vec::new(),
        items: others,
        label: "Compare with".into(),
        placeholder: String::new(),
        placement: PickPlacement::Centered,
        tag: ASK_BUFFER,
    })
}

/// `compare_with_file`: asks for the file to compare with.
pub(crate) fn with_file(_: &mut TextEditor) -> EditorOutcome {
    ask_path("Compare with file", ASK_FILE)
}

/// `merge_file`: asks for the file to merge into this one.
pub(crate) fn merge_file(_: &mut TextEditor) -> EditorOutcome {
    ask_path("Merge file", ASK_MERGE)
}

/// `compare_with_revision`: asks for the revision to compare with.
pub(crate) fn with_revision(_: &mut TextEditor) -> EditorOutcome {
    EditorOutcome::Prompt(PromptRequest {
        initial: HEAD.into(),
        label: "Compare with revision".into(),
        mode: Default::default(),
        tag: ASK_REVISION,
    })
}

/// `resolve_conflicts_in_diff`: the file with every conflict kept as ours
/// against it with every conflict kept as theirs, merged into the file,
/// against the ancestor's where each conflict carries it.
pub(crate) fn resolve_conflicts(editor: &mut TextEditor) -> EditorOutcome {
    let lines = session::with(|session| session.lines(editor.document));
    let side = |resolution| conflict::resolve_all(&lines, resolution);
    let (Some(ours), Some(theirs)) = (side(Resolution::Ours), side(Resolution::Theirs)) else {
        editor.notice = Some(TextNotice::NoConflicts);
        return EditorOutcome::Consumed;
    };
    let text = |name: &str, lines| DiffText {
        label: format!("{} ({name})", label(&editor.path)),
        lines,
        path: None,
        shape: None,
        stamp: None,
    };
    EditorOutcome::Diff(DiffRequest {
        ancestor: side(Resolution::Base).map(|lines| text("ancestor", lines)),
        merge: Some(DiffMerge {
            output: Some(editor.path.clone()),
        }),
        texts: vec![text("ours", ours), text("theirs", theirs)],
    })
}

/// Takes the clipboard's text, when a comparison waits on it: `None`
/// otherwise, for the paste to type it.
pub(crate) fn on_paste(editor: &mut TextEditor, text: &str) -> Option<EditorOutcome> {
    if editor.compare != Waiting::Clipboard {
        return None;
    }
    editor.compare = Waiting::Nothing;
    let clipboard = DiffText {
        label: "Clipboard".into(),
        lines: text.lines().map(str::to_owned).collect(),
        path: None,
        shape: None,
        stamp: None,
    };
    Some(compare(editor, clipboard, None))
}

/// Takes the answer to a question a comparison asked; `None` for an
/// answer to another.
pub(crate) fn on_prompt(editor: &mut TextEditor, reply: &PromptReply) -> Option<EditorOutcome> {
    if ![ASK_BUFFER, ASK_FILE, ASK_MERGE, ASK_REVISION].contains(&reply.tag) {
        return None;
    }
    let Some(answer) = reply
        .answer
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    else {
        return Some(EditorOutcome::Consumed);
    };
    if reply.tag == ASK_REVISION {
        return Some(read_revision(editor, answer));
    }
    let path = editor
        .path
        .parent()
        .map_or_else(|| PathBuf::from(answer), |dir| dir.join(answer));
    let other = match reply.tag == ASK_BUFFER {
        true => open_text(&path),
        false => file_text(&path, label(&path)),
    };
    let Some(other) = other else {
        return Some(failed(editor, &path));
    };
    let merge = (reply.tag == ASK_MERGE).then(|| DiffMerge {
        output: Some(editor.path.clone()),
    });
    Some(compare(editor, other, merge))
}

/// Takes the read of a revision of the file, when one was asked for:
/// `None` for another job's answer.
pub(crate) fn on_revision(
    editor: &mut TextEditor,
    output: &winter_model::editor::CommandOutput,
) -> Option<EditorOutcome> {
    if output.tag != TAG_REVISION {
        return None;
    }
    let Waiting::Revision(revision) = std::mem::take(&mut editor.compare) else {
        return Some(EditorOutcome::Consumed);
    };
    if !winter_vcs::exec::succeeded(output) {
        let failed = format!("No {revision} of the file: {}", output.failure());
        editor.notice = Some(TextNotice::CommandFailed(failed));
        return Some(EditorOutcome::Consumed);
    }
    let text = DiffText {
        label: format!("{revision}:{}", label(&editor.path)),
        lines: output.stdout.lines().map(str::to_owned).collect(),
        path: None,
        shape: None,
        stamp: None,
    };
    Some(compare(editor, text, None))
}

/// Reads the file as `revision` has it, for [`on_revision`] to compare.
fn read_revision(editor: &mut TextEditor, revision: &str) -> EditorOutcome {
    let (Some(dir), Some(name)) = (editor.path.parent(), editor.path.file_name()) else {
        return EditorOutcome::Consumed;
    };
    editor.compare = Waiting::Revision(revision.to_owned());
    EditorOutcome::Job(JobRequest::Command(CommandRequest {
        args: vec![
            "show".into(),
            format!("{revision}:./{}", name.to_string_lossy()),
        ],
        cwd: dir.to_path_buf(),
        env: Vec::new(),
        id: 0,
        program: "git".into(),
        stdin: None,
        tag: TAG_REVISION,
    }))
}

/// `other` against the file's text, merged into `merge` where given.
fn compare(editor: &TextEditor, other: DiffText, merge: Option<DiffMerge>) -> EditorOutcome {
    let lines = session::with(|session| session.lines(editor.document));
    let (shape, stamp) = session::with(|session| {
        (
            session.shape_of(editor.document),
            session.stamp_of(editor.document),
        )
    });
    let own = DiffText {
        label: label(&editor.path),
        lines,
        path: Some(editor.path.clone()),
        shape,
        stamp,
    };
    EditorOutcome::Diff(DiffRequest {
        ancestor: None,
        merge,
        texts: vec![other, own],
    })
}

/// The text of the file at `path` as read from disk, called `label`.
fn file_text(path: &Path, label: String) -> Option<DiffText> {
    let loaded = text_file::load(path).ok()?;
    Some(DiffText {
        label,
        lines: loaded.lines,
        path: None,
        shape: Some(loaded.shape),
        stamp: Some(loaded.stamp),
    })
}

/// The text of the file at `path` as a tab holds it, edits included.
fn open_text(path: &Path) -> Option<DiffText> {
    session::with(|session| {
        let document = session.document_of(path)?;
        Some(DiffText {
            label: label(path),
            lines: session.lines(document),
            path: Some(path.to_path_buf()),
            shape: session.shape_of(document),
            stamp: session.stamp_of(document),
        })
    })
}

/// Asks for a path, from the file's folder, under `label` and `tag`.
fn ask_path(label: &str, tag: &'static str) -> EditorOutcome {
    EditorOutcome::Prompt(PromptRequest {
        initial: String::new(),
        label: label.into(),
        mode: Default::default(),
        tag,
    })
}

/// Says the file at `path` could not be read.
fn failed(editor: &mut TextEditor, path: &Path) -> EditorOutcome {
    let failed = format!("Could not read {}", path.display());
    editor.notice = Some(TextNotice::CommandFailed(failed));
    EditorOutcome::Consumed
}

/// What a text read from `path` is called.
fn label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::editor::Page as _;

    use super::*;

    /// A text editor on a file of its own holding `text`, named for the
    /// test `name`, its text then changed to `edited`.
    fn editor(name: &str, text: &str, edited: &str) -> TextEditor {
        let dir =
            std::env::temp_dir().join(format!("winter-compare-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let file = dir.join("notes.txt");
        std::fs::write(&file, text).expect("written");
        let editor = TextEditor::new(file, None).expect("opens");
        let view = editor.view_id();
        session::with(|session| {
            let len = session
                .editor
                .document(editor.document)
                .map_or(0, cherry::Document::len_chars);
            session
                .editor
                .apply_edits(view, vec![cherry::Edit::new(0..len, edited)]);
        });
        editor
    }

    /// The texts a diff compares, each its label and lines.
    fn texts(outcome: Option<EditorOutcome>) -> Vec<(String, Vec<String>)> {
        let Some(EditorOutcome::Diff(request)) = outcome else {
            panic!("a diff: {outcome:?}");
        };
        request
            .texts
            .into_iter()
            .map(|text| (text.label, text.lines))
            .collect()
    }

    #[test]
    fn test_the_file_on_disk_is_compared_with_its_unsaved_text() {
        let mut editor = editor("disk", "a\nb\n", "a\nc");
        let compared = texts(editor.run_command("compare_with_disk"));
        assert_eq!(
            compared[0],
            ("notes.txt (on disk)".into(), vec!["a".into(), "b".into()])
        );
        assert_eq!(compared[1].1, ["a", "c"]);
    }

    #[test]
    fn test_the_clipboard_is_compared_once_the_paste_hands_it_over() {
        let mut editor = editor("clipboard", "x\n", "x\n");
        assert_eq!(
            editor.run_command("compare_with_clipboard"),
            Some(EditorOutcome::Paste)
        );
        let compared = texts(Some(editor.on_paste("y".into())));
        assert_eq!(compared[0], ("Clipboard".into(), vec!["y".into()]));
        let typed = editor.on_paste("z".into());
        assert!(
            !matches!(typed, EditorOutcome::Diff(_)),
            "a later paste types"
        );
    }

    #[test]
    fn test_conflicts_resolve_in_the_diff_from_each_side_whole() {
        let text = "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> b\nz\n";
        let mut editor = editor("conflicts", text, text.trim_end());
        let Some(EditorOutcome::Diff(request)) = editor.run_command("resolve_conflicts_in_diff")
        else {
            panic!("a merge");
        };
        assert_eq!(request.texts[0].lines, ["a", "ours", "z"]);
        assert_eq!(request.texts[1].lines, ["a", "theirs", "z"]);
        assert!(request.ancestor.is_none(), "no diff3 ancestor");
        assert!(request.merge.is_some_and(|merge| merge.output.is_some()));
    }
}
