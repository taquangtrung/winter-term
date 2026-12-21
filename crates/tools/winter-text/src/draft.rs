//! A draft: the text of the Floating Editor, a file of the window's that a
//! card over the window edits for one purpose (a task, an event, a prompt)
//! with every key a text tab has. Its document binds keys of its own as
//! Cherry's host commands, and each way out says how the draft ended:
//!
//! - sent with its text (`C-c C-c`, `C-S-c`, `ZZ`, `:wq`), the file gone;
//! - kept for the next card (`C-c C-k`, `:q`), the file written;
//! - thrown away (`ZQ`, `:q!`), the file gone.

use std::fs;
use std::io;
use std::path::PathBuf;

use cherry::{DocumentId, Mode, ViewOptions};
use misty::Theme;
use winter_model::editor::EditorOutcome;

use super::TextEditor;
use super::git_files::bind;
use super::session::{self, Session};

// ========================================================================
// Constants
// ========================================================================

/// The host commands of a draft.
const DRAFT_SEND: &str = "draft-send";
const DRAFT_KEEP: &str = "draft-keep";

/// The chords of a draft's commands, typed in every mode.
const DRAFT_CHORDS: [(&str, &[&str]); 2] = [
    (DRAFT_SEND, &["C-c C-c", "C-S-c"]),
    (DRAFT_KEEP, &["C-c C-k"]),
];

/// The modes a draft's chords are typed in.
const CHORD_MODES: [Mode; 5] = [
    Mode::Insert,
    Mode::Normal,
    Mode::Visual,
    Mode::VisualBlock,
    Mode::VisualLine,
];

/// How a draft's view differs from a text tab's: its line numbers with no
/// sign column beside them, as a draft carries no signs, and long lines
/// wrapped, as the card is narrow.
const DRAFT_VIEW: ViewOptions = ViewOptions {
    line_numbers: None,
    sign_column: Some(false),
    wrap: Some(true),
};

/// Vim's `ZZ`, which sends a draft whether or not it was changed, where
/// Cherry's would close an unchanged one unsent.
const SEND_LETTERS: &str = "Z Z";

// ========================================================================
// Data Structures
// ========================================================================

/// How a draft ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DraftEnd {
    /// Kept for the next card for its purpose.
    Kept,
    /// Sent, with its text, trailing blank lines left out.
    Sent(String),
    /// Thrown away.
    ThrownAway,
}

// ========================================================================
// Session: drafts
// ========================================================================

impl Session {
    /// Binds a draft's keys in `document` alone.
    fn bind_draft_keys(&mut self, document: DocumentId) {
        for (id, keys) in DRAFT_CHORDS {
            for mode in CHORD_MODES {
                bind(&mut self.editor, document, mode, keys, id);
            }
        }
        bind(
            &mut self.editor,
            document,
            Mode::Normal,
            &[SEND_LETTERS],
            DRAFT_SEND,
        );
    }
}

// ========================================================================
// TextEditor: drafts
// ========================================================================

impl TextEditor {
    /// A draft on the file at `path`, holding `initial` where the file
    /// holds nothing (it is made then), ready to type at its end.
    pub fn draft(path: PathBuf, initial: &str) -> io::Result<Self> {
        let kept = fs::read_to_string(&path).unwrap_or_default();
        if kept.trim().is_empty() {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            fs::write(&path, initial)?;
        }
        let mut editor = Self::new(path, None)?;
        editor.draft = Some(None);
        let view = editor.view_id();
        session::with(|session| {
            session.bind_draft_keys(editor.document);
            session.editor.set_view_options(view, DRAFT_VIEW);
            // `:q` keeps the text, as Keep does, however it changed.
            session.editor.set_autowrite(editor.document, true);
        });
        editor.type_at_end();
        Ok(editor)
    }

    /// How the draft ended, once it has; `None` while it is open, or for
    /// any other file.
    pub fn take_draft_end(&mut self) -> Option<DraftEnd> {
        self.draft.as_mut()?.take()
    }

    /// Keeps the draft for the next card, its file written, unless it has
    /// ended already: for a card put away by the window rather than its
    /// keys, so nothing typed is lost.
    pub fn keep_draft(&mut self) {
        if matches!(self.draft, Some(None)) {
            self.end_draft(DraftEnd::Kept);
        }
    }

    /// `theme` as a draft is drawn in: on the card's color, as a field is,
    /// with no band along the cursor's line; `None` for any other file.
    pub(super) fn draft_look(&self, theme: &Theme) -> Option<Theme> {
        self.holds_draft().then(|| Theme {
            background: theme.raised,
            cursor_line: theme.raised,
            ..theme.clone()
        })
    }

    /// The chords a draft binds in its document alone, in key notation;
    /// none for any other tab.
    pub(super) fn draft_chords(&self) -> Vec<String> {
        let chords = DRAFT_CHORDS
            .iter()
            .flat_map(|(_, keys)| keys.iter().map(|key| key.to_string()));
        match self.holds_draft() {
            true => chords.collect(),
            false => Vec::new(),
        }
    }

    /// Whether the tab holds a draft.
    pub(super) fn holds_draft(&self) -> bool {
        self.draft.is_some()
    }

    /// Runs the draft command `id`: what the window is to do, or `None` for
    /// a command of another's.
    pub(super) fn run_draft_command(&mut self, id: &str) -> Option<EditorOutcome> {
        if !self.holds_draft() {
            return None;
        }
        match id {
            DRAFT_SEND => Some(self.send_draft()),
            DRAFT_KEEP => Some(self.end_draft(DraftEnd::Kept)),
            _ => None,
        }
    }

    /// A quit in a draft: thrown away when `force`, sent when the same keys
    /// saved it first (`:wq`), else kept. `None` for any other file.
    pub(super) fn quit_draft(&mut self, force: bool, saved: bool) -> Option<EditorOutcome> {
        if !self.holds_draft() {
            return None;
        }
        Some(match (force, saved) {
            (true, _) => self.end_draft(DraftEnd::ThrownAway),
            (false, true) => self.send_draft(),
            (false, false) => self.end_draft(DraftEnd::Kept),
        })
    }

    /// Sends the draft's text.
    fn send_draft(&mut self) -> EditorOutcome {
        let text = self.lines().join("\n").trim_end().to_string();
        self.end_draft(DraftEnd::Sent(text))
    }

    /// Ends the draft as `end`: kept, its file written; else its file gone.
    fn end_draft(&mut self, end: DraftEnd) -> EditorOutcome {
        match end {
            DraftEnd::Kept => {
                if let EditorOutcome::Consumed = self.write() {
                    // The write failed, and said why: the card stays.
                    return EditorOutcome::Consumed;
                }
            }
            DraftEnd::Sent(_) | DraftEnd::ThrownAway => {
                let _ = fs::remove_file(&self.path);
            }
        }
        self.finished = true;
        self.draft = Some(Some(end));
        EditorOutcome::Close
    }

    /// Puts the cursor at the end of the text, in Insert mode.
    fn type_at_end(&mut self) {
        let lines = self.lines();
        let last = lines.len().saturating_sub(1);
        let column = lines.last().map_or(0, |line| line.chars().count());
        self.move_to(last, column);
        let view = self.view_id();
        session::with(|session| {
            let _ = session
                .editor
                .run_command(view, "insert_after_cursor", None);
        });
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Every draft command's id, registered once with the editor.
pub(crate) fn host_commands() -> Vec<String> {
    DRAFT_CHORDS.iter().map(|(id, _)| id.to_string()).collect()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::editor::{Editor as _, Page as _};
    use winter_model::input::{Key, KeyCode};

    use super::*;

    /// `code` pressed, with Ctrl as asked.
    fn press(code: KeyCode, ctrl: bool) -> Key {
        Key {
            alt: false,
            code,
            ctrl,
            shift: false,
            sup: false,
        }
    }

    /// Each character of `typed`, pressed plain.
    fn typed(editor: &mut TextEditor, typed: &str) {
        for c in typed.chars() {
            let code = match c {
                '\n' => KeyCode::Enter,
                c => KeyCode::Char(c),
            };
            editor.on_key(&press(code, false));
        }
    }

    /// `C-c` then `C-c`.
    fn control_c(editor: &mut TextEditor, then: char) -> EditorOutcome {
        editor.on_key(&press(KeyCode::Char('c'), true));
        editor.on_key(&press(KeyCode::Char(then), true))
    }

    /// A draft at a file of its own named for `tag`, holding `initial`.
    fn draft_at(tag: &str, initial: &str) -> (TextEditor, PathBuf) {
        let dir = std::env::temp_dir().join(format!("winter-draft-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("draft.md");
        let editor = TextEditor::draft(path.clone(), initial).expect("opens");
        (editor, path)
    }

    #[test]
    fn test_a_draft_opens_ready_to_type_at_the_end_and_sends_what_was_typed() {
        let (mut editor, path) = draft_at("send", "Call Bob");
        typed(&mut editor, " today\nsteps");
        assert!(matches!(control_c(&mut editor, 'c'), EditorOutcome::Close));
        assert_eq!(
            editor.take_draft_end(),
            Some(DraftEnd::Sent("Call Bob today\nsteps".to_string()))
        );
        assert!(!path.exists(), "a sent draft leaves no file");
    }

    #[test]
    fn test_a_kept_draft_comes_back_in_the_next_card() {
        let (mut editor, path) = draft_at("keep", "");
        typed(&mut editor, "half a thought");
        assert!(matches!(control_c(&mut editor, 'k'), EditorOutcome::Close));
        assert_eq!(editor.take_draft_end(), Some(DraftEnd::Kept));
        editor.on_closed();
        let mut again = TextEditor::draft(path.clone(), "ignored").expect("opens again");
        assert!(matches!(control_c(&mut again, 'c'), EditorOutcome::Close));
        assert_eq!(
            again.take_draft_end(),
            Some(DraftEnd::Sent("half a thought".to_string()))
        );
    }

    #[test]
    fn test_vim_s_ways_out_send_keep_or_throw_away() {
        let ends = [
            ("\u{1b}ZZ", DraftEnd::Sent("note".to_string())),
            ("\u{1b}:wq\n", DraftEnd::Sent("note".to_string())),
            ("\u{1b}:q\n", DraftEnd::Kept),
            ("\u{1b}ZQ", DraftEnd::ThrownAway),
            ("\u{1b}:q!\n", DraftEnd::ThrownAway),
        ];
        for (at, (keys, end)) in ends.into_iter().enumerate() {
            let (mut editor, path) = draft_at(&format!("vim-{at}"), "note");
            for c in keys.chars() {
                let code = match c {
                    '\u{1b}' => KeyCode::Escape,
                    '\n' => KeyCode::Enter,
                    c => KeyCode::Char(c),
                };
                editor.on_key(&press(code, false));
            }
            assert_eq!(editor.take_draft_end(), Some(end.clone()), "{keys:?}");
            assert_eq!(path.exists(), end == DraftEnd::Kept, "{keys:?}");
            editor.on_closed();
        }
    }
}
