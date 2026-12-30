//! The one Cherry editor every text tab shows a view of, on the window's
//! thread: a file open in several tabs is one document, a Buffer, its
//! edits, history, and marks shared, and it is closed when the last tab on
//! it goes. Each document remembers the file it came from: where it is, the
//! layout a write has to keep (line endings, a final newline), and what the
//! file was when last read or written, to tell a write from elsewhere.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cherry::markup::Format;
use cherry::misty::EditorClipboard;
use cherry::{CompletionTicket, DocumentId, Editor, EditorOptions, Position, ViewId};
use misty::SystemClipboard;
use winter_base::remote;
use winter_base::watch::PresenceWatch;
use winter_lsp::ServerId;
use winter_lsp::protocol::{Diagnostic, Range};
use winter_model::text_file::{self, FileShape, FileStamp, LoadedFile};

use super::completing::Asks;
use super::conflict::{self, Conflicts};
use super::debugging::Debugging;
use super::draft;
use super::git_changes::GitBase;
use super::git_files;
use super::keys;
use super::recovery::{Keeper, Recovery};
use super::servers::{Servers, Synced};
use super::sources::Sources;
use super::spelling::Spelling;
use super::swatch::Swatched;
use super::testing::Testing;

// ========================================================================
// Constants
// ========================================================================

/// The most lines pinned at the top of a view, as Winter has always pinned.
const STICKY_ROWS: usize = 3;

/// How long the cursor rests on a word before its occurrences light, so
/// they do not flicker on under every word it passes.
const OCCURRENCE_DELAY: Duration = Duration::from_millis(300);

thread_local! {
    /// The window thread's editor and the files of its documents.
    static SESSION: RefCell<Session> = RefCell::new(Session::new());
    /// The watch on whether the documents' files are there, apart from the
    /// session so that asking it for news makes no session.
    static PRESENCE: RefCell<PresenceWatch> = RefCell::new(PresenceWatch::default());
}

// ========================================================================
// Data Structures
// ========================================================================

/// The editor and the file behind each of its documents.
pub(crate) struct Session {
    /// What the debugger shows in the files.
    pub(crate) debugging: Debugging,
    /// The editor.
    pub(crate) editor: Editor,
    /// The file each document came from, by document.
    pub(crate) files: HashMap<DocumentId, OpenFile>,
    /// What keeps recovery copies of unsaved edits, where the window does.
    pub(crate) keeper: Option<Keeper>,
    /// The language servers running.
    pub(crate) servers: Servers,
    /// The completion tickets of the asks sent to servers, by server and
    /// request id.
    pub(crate) completions: HashMap<(ServerId, u64), CompletionTicket>,
    /// Where checking each prose document's spelling stands.
    pub(crate) spelling: HashMap<DocumentId, Spelling>,
    /// What is known of the files' tests.
    pub(crate) testing: Testing,
    /// Whether the colors files write are drawn on the colors they name.
    pub(crate) swatches_on: bool,
    /// Whether a language server's inlay hints show, in every editor.
    pub(crate) hints_on: bool,
}

/// What a look at a document's file on disk found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DiskChange {
    /// The file changed under unsaved edits, which are kept; said once for
    /// each change on disk.
    ChangedUnderEdits,
    /// The file is gone; the text is kept, for a save to write back. Said
    /// once.
    Gone,
    /// Nothing to say: the file is as it was, or was said of already.
    None,
    /// The file changed and the document, with no unsaved edits, was read
    /// again.
    Reloaded,
}

/// The file a document came from.
#[derive(Clone, Debug)]
pub(crate) struct OpenFile {
    /// The asks its completion provider noted, for its tab to send.
    pub(crate) asks: Asks,
    /// The server completing it, once one is.
    pub(crate) completing: Option<ServerId>,
    /// The merge conflicts found in it.
    pub(crate) conflicts: Conflicts,
    /// The document's version and the markup format its markers were
    /// found for.
    pub(crate) concealed: Option<(u64, Option<Format>)>,
    /// What each extension server handed it last had of it, by server.
    pub(crate) extension_synced: HashMap<ServerId, Synced>,
    /// Its text as last committed, and the marks of what changed since.
    pub(crate) git: GitBase,
    /// Whether its file was not on disk when last looked at: read, written,
    /// checked, or told of by the presence watch.
    missing: bool,
    /// Where it is.
    pub(crate) path: PathBuf,
    /// What the file on disk was when a change there was last said of
    /// (`None` for a file gone), so it is said once; cleared by a read or a
    /// write.
    noted: Option<Option<FileStamp>>,
    /// What its checkers last found wrong in it, as laid on its text.
    pub(crate) problems: Vec<Diagnostic>,
    /// The word spelled wrong that is being typed, left off its text until
    /// the cursor leaves it or Insert mode ends.
    pub(crate) typed_word: Option<Range>,
    /// The name of the server completing it and what typed asks it at
    /// once, once one does.
    pub(crate) server: Option<(String, Vec<char>)>,
    /// Where the recovery copy of its unsaved edits stands.
    pub(crate) recovery: Recovery,
    /// The layout a write keeps.
    shape: FileShape,
    /// What its completion providers are made from, once the settings
    /// said; until then it completes from its server alone.
    pub(crate) sources: Option<Sources>,
    /// What the file was when last read or written.
    stamp: FileStamp,
    /// The document's version its summary was marked past its width in,
    /// where it is a message.
    pub(crate) summary_marked: Option<u64>,
    /// The color swatches laid on it, once they are.
    pub(crate) swatched: Option<Swatched>,
    /// What the server serving it last had of it.
    pub(crate) synced: Option<Synced>,
    /// The views showing the document, oldest first.
    views: Vec<ViewId>,
}

// ========================================================================
// Session Implementations
// ========================================================================

impl Session {
    /// An editor with Winter's choices, no document open, its unnamed
    /// register the system clipboard.
    fn new() -> Self {
        // `h` and `l` cross lines, search is literal, and `j` and `k` go by
        // screen rows until the settings say otherwise.
        let base = EditorOptions {
            line_crossing_char_motions: true,
            literal_search: true,
            display_line_motions: true,
            ..EditorOptions::default()
        };
        let mut editor = Editor::new(options(&base));
        editor.set_clipboard(EditorClipboard::new(SystemClipboard::new()));
        for id in git_files::host_commands()
            .into_iter()
            .chain(conflict::host_commands())
            .chain(draft::host_commands())
        {
            let registered = editor.register_host_command(id.as_str());
            debug_assert!(registered.is_ok(), "{id}: {registered:?}");
        }
        // Writing Markdown and LaTeX, sorting BibTeX, and the styles,
        // links, and word count of every markup, for the palette's commands
        // to run.
        let markup = cherry::markup::register_markdown_commands(&mut editor)
            .and_then(|()| cherry::markup::register_latex_commands(&mut editor))
            .and_then(|()| cherry::markup::register_bibtex_commands(&mut editor))
            .and_then(|()| cherry::markup::register_style_commands(&mut editor));
        debug_assert!(markup.is_ok(), "{markup:?}");
        keys::yield_nav_keys(&mut editor);
        Self {
            editor,
            debugging: Debugging::default(),
            files: HashMap::new(),
            keeper: None,
            servers: Servers::default(),
            completions: HashMap::new(),
            spelling: HashMap::new(),
            testing: Testing::default(),
            swatches_on: true,
            hints_on: true,
        }
    }

    /// A new view of the file at `path`: of the document a tab has it open
    /// in already, else of a document read from it, colored by its grammar.
    pub(crate) fn open_view(&mut self, path: &Path) -> io::Result<(DocumentId, ViewId)> {
        let document = match self.document_of(path) {
            Some(document) => document,
            None => self.read(path)?,
        };
        self.view_of(document)
    }

    /// [`Self::open_view`] over `loaded`, the file at `path` read already
    /// (off the window's thread, as a remote file is), rather than read now.
    pub(crate) fn open_view_loaded(
        &mut self,
        path: &Path,
        loaded: LoadedFile,
    ) -> io::Result<(DocumentId, ViewId)> {
        let document = match self.document_of(path) {
            Some(document) => document,
            None => self.install(path, Some(loaded)),
        };
        self.view_of(document)
    }

    /// A new view of `document`, open already, as its tab's.
    fn view_of(&mut self, document: DocumentId) -> io::Result<(DocumentId, ViewId)> {
        let view = self
            .editor
            .new_view(document)
            .ok_or_else(|| io::Error::other("the document closed as it opened"))?;
        if let Some(file) = self.files.get_mut(&document) {
            file.views.push(view);
        }
        Ok((document, view))
    }

    /// A new view of `document`, open already, starting where its last
    /// view left its cursor.
    pub(crate) fn add_view(&mut self, document: DocumentId) -> ViewId {
        let view = self
            .editor
            .new_view(document)
            .expect("a tab's document stays open while the tab does");
        if let Some(file) = self.files.get_mut(&document) {
            file.views.push(view);
        }
        view
    }

    /// Drops `view`, and its document with it when no other view shows it,
    /// its server told.
    pub(crate) fn close_view(&mut self, document: DocumentId, view: ViewId) {
        self.editor.close_view(view);
        let Some(file) = self.files.get_mut(&document) else {
            return;
        };
        file.views.retain(|shown| *shown != view);
        if !file.views.is_empty() {
            return;
        }
        self.tell_closed(document);
        self.stop_spelling(document);
        if self.editor.close_document(document)
            && let Some(file) = self.files.remove(&document)
        {
            PRESENCE.with(|presence| presence.borrow_mut().unwatch(&file.path));
            self.drop_copy(&file.path, &file.recovery);
        }
    }

    /// Writes `document` to its file, laid out as the file was, and counts
    /// it saved. Where it is.
    pub(crate) fn save(&mut self, document: DocumentId) -> io::Result<PathBuf> {
        let path = self
            .files
            .get(&document)
            .map(|file| file.path.clone())
            .ok_or_else(|| io::Error::other("the document has no file"))?;
        self.save_to(document, &path)?;
        Ok(path)
    }

    /// Writes `document` to `target`, another name for its file (its
    /// `sudo://` URI, for a save as root), and counts it saved.
    pub(crate) fn save_to(&mut self, document: DocumentId, target: &Path) -> io::Result<()> {
        let shape = self
            .files
            .get(&document)
            .map(|file| file.shape)
            .ok_or_else(|| io::Error::other("the document has no file"))?;
        let stamp = text_file::save(target, &self.lines(document), shape)?;
        self.files.entry(document).and_modify(|open| {
            open.missing = false;
            open.stamp = stamp;
            open.noted = None;
        });
        self.editor.mark_saved(document);
        self.tell_saved(document);
        Ok(())
    }

    /// Looks at `document`'s file on disk: read again where it changed and
    /// the document has no unsaved edits, only said of where it has them or
    /// the file is gone, so nothing typed is ever lost to another program.
    pub(crate) fn check_disk(&mut self, document: DocumentId) -> DiskChange {
        let Some(file) = self.files.get(&document) else {
            return DiskChange::None;
        };
        // A remote file is looked at only by a save: no watch tells of its
        // changes, and asking the far side would hold the window up.
        if remote::parse(&file.path).is_some() {
            return DiskChange::None;
        }
        let on_disk = match text_file::stamp_of(&file.path) {
            Ok(stamp) => Some(stamp),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return DiskChange::None,
        };
        let missing = on_disk.is_none();
        if let Some(file) = self.files.get_mut(&document) {
            file.missing = missing;
        }
        let Some(file) = self.files.get(&document) else {
            return DiskChange::None;
        };
        let never_read = file.stamp == FileStamp::default();
        if on_disk.as_ref() == Some(&file.stamp) || (on_disk.is_none() && never_read) {
            return DiskChange::None;
        }
        if file.noted.as_ref() == Some(&on_disk) {
            return DiskChange::None;
        }
        if on_disk.is_none() {
            self.note(document, None);
            return DiskChange::Gone;
        }
        if self.editor.is_modified(document) {
            self.note(document, on_disk);
            return DiskChange::ChangedUnderEdits;
        }
        if self.read_again(document).is_err() {
            // Unreadable as text now (binary, or too large): left as shown.
            self.note(document, on_disk);
            return DiskChange::None;
        }
        DiskChange::Reloaded
    }

    /// Whether `document`'s file was not on disk when last looked at.
    pub(crate) fn is_missing(&self, document: DocumentId) -> bool {
        self.files.get(&document).is_some_and(|file| file.missing)
    }

    /// Whether `document`'s file is missing and was read or written before:
    /// gone since, not a new file yet to be written.
    pub(crate) fn is_deleted(&self, document: DocumentId) -> bool {
        self.files
            .get(&document)
            .is_some_and(|file| file.missing && file.stamp != FileStamp::default())
    }

    /// Looks at the files of `paths`, which the presence watch told of, and
    /// notes which are there; whether any open file came or went.
    fn look_at_presence(&mut self, paths: &[PathBuf]) -> bool {
        let mut changed = false;
        for file in self.files.values_mut() {
            if paths.contains(&file.path) {
                let missing = !file.path.exists();
                changed |= file.missing != missing;
                file.missing = missing;
            }
        }
        changed
    }

    /// Reads `document` from its file again, over any unsaved edits, which
    /// an undo brings back: the text as it is on disk, counted saved.
    pub(crate) fn read_again(&mut self, document: DocumentId) -> io::Result<()> {
        let file = self
            .files
            .get(&document)
            .ok_or_else(|| io::Error::other("the document has no file"))?;
        let loaded = text_file::load(&file.path)?;
        self.editor
            .reload_document(document, &loaded.lines.join("\n"));
        self.files.entry(document).and_modify(|open| {
            open.missing = false;
            open.shape = loaded.shape;
            open.stamp = loaded.stamp;
            open.noted = None;
        });
        Ok(())
    }

    /// Records that the file of `document`, as `on_disk`, has been said of.
    fn note(&mut self, document: DocumentId, on_disk: Option<FileStamp>) {
        if let Some(file) = self.files.get_mut(&document) {
            file.noted = Some(on_disk);
        }
    }

    /// Whether `document` can be written without a question first: its
    /// file not changed on disk since it was read or written. A save that
    /// cannot ask (as the keyboard leaves the window) skips the rest.
    pub(crate) fn writes_unasked(&self, document: DocumentId) -> bool {
        self.files
            .get(&document)
            .is_some_and(|file| !text_file::is_stale(&file.path, &file.stamp))
    }

    /// How `document`'s file lays its lines out, which a write keeps.
    pub(crate) fn shape_of(&self, document: DocumentId) -> Option<FileShape> {
        Some(self.files.get(&document)?.shape)
    }

    /// What `document`'s file looked like as last read or written; `None`
    /// for one not on disk yet.
    pub(crate) fn stamp_of(&self, document: DocumentId) -> Option<FileStamp> {
        let stamp = &self.files.get(&document)?.stamp;
        (*stamp != FileStamp::default()).then(|| stamp.clone())
    }

    /// The lines of `document`, without their breaks.
    pub(crate) fn lines(&self, document: DocumentId) -> Vec<String> {
        let Some(text) = self.editor.document(document) else {
            return Vec::new();
        };
        // One copy split at its breaks, `\n` the only one the text holds:
        // a line looked up at a time costs seconds over a large file.
        let whole = text.slice(0..text.len_chars());
        whole.split('\n').map(str::to_owned).collect()
    }

    /// Whether `document` is a large file's text (see
    /// [`text_file::LARGE_BYTES`]), spared the passes over all of it.
    pub(crate) fn is_large(&self, document: DocumentId) -> bool {
        self.editor
            .document(document)
            .is_some_and(|text| text.len_bytes() as u64 > text_file::LARGE_BYTES)
    }

    /// The char offset of `line` and `column` (both from 0, the column in
    /// chars) in `document`, each clamped to the text.
    pub(crate) fn offset_of(&self, document: DocumentId, line: usize, column: usize) -> usize {
        let Some(text) = self.editor.document(document) else {
            return 0;
        };
        let line = line.min(text.len_lines().saturating_sub(1));
        let length = text.line_text(line).map_or(0, |text| text.chars().count());
        text.position_to_char(Position {
            column: column.min(length),
            line,
        })
        .unwrap_or(0)
    }

    /// The document a tab has the file at `path` open in.
    pub(crate) fn document_of(&self, path: &Path) -> Option<DocumentId> {
        let key = key_of(path);
        self.files
            .iter()
            .find(|(_, file)| key_of(&file.path) == key)
            .map(|(document, _)| *document)
    }

    /// A document read from the file at `path`, an empty one for a file not
    /// made yet, colored by the file's grammar.
    fn read(&mut self, path: &Path) -> io::Result<DocumentId> {
        let loaded = match text_file::load(path) {
            Ok(loaded) => Some(loaded),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(self.install(path, loaded))
    }

    /// A document holding `loaded`, the file at `path` as read, or an empty
    /// one for a file not made yet, colored by the file's grammar.
    fn install(&mut self, path: &Path, loaded: Option<LoadedFile>) -> DocumentId {
        let missing = loaded.is_none();
        let (lines, shape, stamp) = match loaded {
            Some(loaded) => (loaded.lines, loaded.shape, loaded.stamp),
            None => (Vec::new(), FileShape::default(), FileStamp::default()),
        };
        PRESENCE.with(|presence| presence.borrow_mut().watch(path));
        let document = self.editor.open_document(&lines.join("\n"));
        // The file's language by its name, its extension, or its first
        // line (a `#!`, a modeline): colored by the theme's scope table,
        // and given the comment markers `gc` writes and the pairs typing
        // closes. A file in no language with a grammar takes its comment
        // markers from its extension.
        if !winter_syntax::grammars().configure(&mut self.editor, document, path) {
            let extension = path.extension().map(|ext| ext.to_string_lossy());
            let extension = extension.as_deref().unwrap_or_default();
            self.editor
                .set_comment_token(document, cherry::comment_token_for_extension(extension));
            self.editor.set_block_comment_tokens(
                document,
                cherry::block_comment_tokens_for_extension(extension),
            );
        }
        let name = path.file_name().map(|name| name.to_string_lossy());
        self.editor.set_document_name(document, name.as_deref());
        self.files.insert(
            document,
            OpenFile {
                asks: Asks::default(),
                completing: None,
                conflicts: Conflicts::default(),
                concealed: None,
                extension_synced: HashMap::new(),
                git: GitBase::default(),
                missing,
                noted: None,
                path: path.to_path_buf(),
                problems: Vec::new(),
                typed_word: None,
                recovery: Recovery::default(),
                server: None,
                shape,
                sources: None,
                stamp,
                summary_marked: None,
                swatched: None,
                synced: None,
                views: Vec::new(),
            },
        );
        self.spell_from_the_start(document, path);
        self.bind_git_keys(document, path);
        document
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether an open file came onto disk or went from it since last asked, as
/// the presence watch told: the window draws its tabs again when it did.
/// Cheap while nothing happened, and it makes no session.
pub fn take_presence_news() -> bool {
    let paths = PRESENCE.with(|presence| presence.borrow_mut().take_news());
    !paths.is_empty() && with(|session| session.look_at_presence(&paths))
}

/// `act` on the window thread's session.
pub(crate) fn with<R>(act: impl FnOnce(&mut Session) -> R) -> R {
    SESSION.with(|session| act(&mut session.borrow_mut()))
}

/// The editor's options for `settings`'s choices: Winter's own on top,
/// as the window has always edited.
pub(crate) fn options(base: &EditorOptions) -> EditorOptions {
    EditorOptions {
        auto_indent: true,
        escape_drops_prefix: true,
        light_occurrences: true,
        line_numbers: true,
        match_brackets: true,
        occurrence_delay: OCCURRENCE_DELAY,
        sign_column: true,
        sticky_scroll: STICKY_ROWS,
        unnamed_clipboard: true,
        // Long lines wrap unless a view turns it off (`toggle_wrap`).
        wrap: true,
        ..*base
    }
}

/// Writes `lines` to the file at `path` through the document a tab has it
/// open in, laid out as that file is: every tab on it then shows what was
/// written, saved. `None` where no tab has the file open, for the caller to
/// write it itself.
pub fn save_through(path: &Path, lines: &[String]) -> Option<io::Result<FileStamp>> {
    with(|session| {
        let document = session.document_of(path)?;
        let shape = session.files.get(&document)?.shape;
        Some(text_file::save(path, lines, shape).inspect(|stamp| {
            session.editor.reload_document(document, &lines.join("\n"));
            session.files.entry(document).and_modify(|open| {
                open.stamp = stamp.clone();
                open.noted = None;
            });
        }))
    })
}

/// What a file is known by: where it really is, through every symlink.
fn key_of(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}
