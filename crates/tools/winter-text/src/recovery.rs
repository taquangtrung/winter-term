//! Recovery copies: the text of a file with unsaved edits, written to
//! Winter's own folder a few seconds after it changed, so a crash or a power
//! cut costs no more than those seconds. A copy goes once its edits are
//! saved or given up; one left behind by a window that ended is offered the
//! next time its file is shown.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError, channel, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cherry::{DocumentId, Edit, ViewId};
use winter_base::persist::write_atomic;
use winter_base::remote;

use crate::session::{self, Session};

// ========================================================================
// Constants
// ========================================================================

/// How long edits go uncopied: long enough that typing writes the disk once
/// in a while, short enough that little is lost.
const COPY_DELAY: Duration = Duration::from_secs(3);

/// How long a copy nobody asked for is kept.
const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// How many writes may wait on the disk before the next edits wait too.
const MOST_WAITING: usize = 16;

/// How long quitting waits for the copies to go.
const QUIT_PATIENCE: Duration = Duration::from_secs(1);

/// What a copy's file name ends with.
const COPY_EXTENSION: &str = "txt";

/// What the name of the file a window holds locked while it runs ends with.
const LOCK_EXTENSION: &str = "lock";

// ========================================================================
// Data Structures
// ========================================================================

/// Where the window keeps recovery copies, and the thread writing them, so
/// a slow disk never holds the window up.
pub(crate) struct Keeper {
    folder: PathBuf,
    /// This window's name among those that keep copies here, its own even
    /// after a reload, which keeps the process.
    window: String,
    work: SyncSender<Work>,
}

/// One change to the copies, made in the order asked.
enum Work {
    /// Tell when everything asked before is done.
    Answer(Sender<()>),
    /// Write a copy.
    Keep(Copy),
    /// Remove the copy at a path.
    Remove(PathBuf),
}

/// A copy to write.
struct Copy {
    at: PathBuf,
    /// The file it is of.
    file: PathBuf,
    text: String,
}

/// A copy an earlier window left of a file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LeftBehind {
    at: PathBuf,
    text: String,
}

/// Where the recovery copy of one open file stands.
#[derive(Clone, Debug, Default)]
pub(crate) struct Recovery {
    /// The version of the text the copy holds, while there is a copy.
    copied: Option<u64>,
    /// When the copy is next to be brought up to date.
    due: Option<Instant>,
    /// What an earlier window left, once looked for.
    left: Option<LeftBehind>,
    /// Whether what an earlier window left was looked for.
    looked: bool,
}

// ========================================================================
// Keeper Implementations
// ========================================================================

impl Keeper {
    /// Copies kept in `folder`, which is made with the first of them.
    pub(crate) fn new(folder: PathBuf) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let window = format!(
            "{}-{}",
            std::process::id(),
            now.unwrap_or_default().as_nanos()
        );
        let (work, asked) = sync_channel(MOST_WAITING);
        let lock = folder.join(&window).with_extension(LOCK_EXTENSION);
        let kept_in = folder.clone();
        std::thread::spawn(move || carry_out(&kept_in, &lock, &asked));
        Self {
            folder,
            window,
            work,
        }
    }

    /// Where this window's copy of `file` is.
    fn copy_of(&self, file: &Path) -> PathBuf {
        let name = format!("{}{}.{COPY_EXTENSION}", prefix_of(file), self.window);
        self.folder.join(name)
    }

    /// Has `work` done, unless too much waits already.
    fn ask(&self, work: Work) -> bool {
        !matches!(self.work.try_send(work), Err(TrySendError::Full(_)))
    }

    /// The newest copy of `file` left by a window that has ended.
    fn left_of(&self, file: &Path) -> Option<LeftBehind> {
        let prefix = prefix_of(file);
        let mut copies: Vec<(SystemTime, PathBuf)> = fs::read_dir(&self.folder)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let window = name
                    .strip_prefix(&prefix)?
                    .strip_suffix(COPY_EXTENSION)?
                    .strip_suffix('.')?;
                let ended = window != self.window && !is_running(&self.folder, window);
                let written = entry.metadata().and_then(|meta| meta.modified()).ok()?;
                ended.then(|| (written, entry.path()))
            })
            .collect();
        copies.sort();
        copies.into_iter().rev().find_map(|(_, at)| {
            let whole = fs::read_to_string(&at).ok()?;
            let (named, text) = whole.split_once('\n')?;
            (named == name_line(file)).then(|| LeftBehind {
                text: text.to_string(),
                at,
            })
        })
    }

    /// Waits until everything asked is done, for as long as a quit may take.
    fn settle(&self) {
        let (done, told) = channel();
        if self.ask(Work::Answer(done)) {
            let _ = told.recv_timeout(QUIT_PATIENCE);
        }
    }
}

// ========================================================================
// Session: recovery copies
// ========================================================================

impl Session {
    /// When the recovery copy of `document` is next to be brought up to
    /// date; `None` while it is.
    pub(crate) fn recovery_due(&mut self, document: DocumentId) -> Option<Instant> {
        let behind = self.is_copy_behind(document);
        let recovery = &mut self.files.get_mut(&document)?.recovery;
        if !behind {
            recovery.due = None;
            return None;
        }
        Some(
            *recovery
                .due
                .get_or_insert_with(|| Instant::now() + COPY_DELAY),
        )
    }

    /// Brings the recovery copy of `document` up to date where that is due
    /// by `now`.
    pub(crate) fn tick_recovery(&mut self, document: DocumentId, now: Instant) {
        let due = self
            .files
            .get(&document)
            .and_then(|file| file.recovery.due)
            .is_some_and(|due| due <= now);
        if due {
            self.copy_now(document);
        }
    }

    /// Brings the recovery copy of `document` up to date: written where it
    /// has unsaved edits, removed where it has none.
    pub(crate) fn copy_now(&mut self, document: DocumentId) {
        if !self.is_copy_behind(document) {
            return;
        }
        let wanted = self.wanted_copy(document);
        let text = wanted.is_some().then(|| self.lines(document).join("\n"));
        let (Some(keeper), Some(file)) = (&self.keeper, self.files.get_mut(&document)) else {
            return;
        };
        let at = keeper.copy_of(&file.path);
        let work = match text {
            Some(text) => Work::Keep(Copy {
                at,
                file: file.path.clone(),
                text,
            }),
            None => Work::Remove(at),
        };
        file.recovery.due = None;
        if keeper.ask(work) {
            file.recovery.copied = wanted;
        }
    }

    /// Removes the recovery copy of the file at `path`, closed with `recovery`
    /// where it stood: its edits were saved or given up.
    pub(crate) fn drop_copy(&self, path: &Path, recovery: &Recovery) {
        if let Some(keeper) = &self.keeper
            && recovery.copied.is_some()
        {
            keeper.ask(Work::Remove(keeper.copy_of(path)));
        }
    }

    /// Looks, the first time only, for edits of `document` an earlier window
    /// left behind. Whether there are any.
    pub(crate) fn find_left_behind(&mut self, document: DocumentId) -> bool {
        let is_large = self.is_large(document);
        let (Some(keeper), Some(file)) = (&self.keeper, self.files.get_mut(&document)) else {
            return false;
        };
        if std::mem::replace(&mut file.recovery.looked, true)
            || is_large
            || remote::parse(&file.path).is_some()
        {
            return false;
        }
        let Some(left) = keeper.left_of(&file.path) else {
            return false;
        };
        if self.lines(document).join("\n") == left.text {
            // Saved after all: nothing was lost.
            if let Some(keeper) = &self.keeper {
                keeper.ask(Work::Remove(left.at));
            }
            return false;
        }
        if let Some(file) = self.files.get_mut(&document) {
            file.recovery.left = Some(left);
        }
        true
    }

    /// Puts the edits an earlier window left of `document` in its text, as
    /// one step an undo takes back. Whether there were any.
    pub(crate) fn recover(&mut self, document: DocumentId, view: ViewId) -> bool {
        let Some(left) = self
            .files
            .get_mut(&document)
            .and_then(|file| file.recovery.left.take())
        else {
            return false;
        };
        let Some(text) = self.editor.document(document) else {
            return false;
        };
        let whole = 0..text.len_chars();
        let line = self
            .editor
            .view(view)
            .and_then(|view| text.char_to_position(view.cursor()))
            .map_or(0, |at| at.line);
        self.editor
            .apply_edits(view, vec![Edit::new(whole, left.text)]);
        let at = self.offset_of(document, line, 0);
        self.editor.set_cursor(view, at);
        // This window's copy first, then the one it takes the place of.
        self.copy_now(document);
        let copied = self
            .files
            .get(&document)
            .is_some_and(|file| file.recovery.copied.is_some());
        if let Some(keeper) = self.keeper.as_ref().filter(|_| copied) {
            keeper.ask(Work::Remove(left.at));
        }
        true
    }

    /// Whether the recovery copy of `document` does not hold its text.
    fn is_copy_behind(&self, document: DocumentId) -> bool {
        self.keeper.is_some()
            && self
                .files
                .get(&document)
                .is_some_and(|file| file.recovery.copied != self.wanted_copy(document))
    }

    /// The version of `document` a recovery copy is to hold: none for one
    /// with no unsaved edits, a large one, or one on another machine.
    fn wanted_copy(&self, document: DocumentId) -> Option<u64> {
        let file = self.files.get(&document)?;
        let copied = self.editor.is_modified(document)
            && !self.is_large(document)
            && remote::parse(&file.path).is_none();
        copied
            .then(|| self.editor.document_version(document))
            .flatten()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Keeps recovery copies of unsaved edits in `folder` from here on. Called
/// once, on the window's thread, before any file is opened.
pub fn keep_recovery_copies(folder: PathBuf) {
    session::with(|session| session.keeper = Some(Keeper::new(folder)));
}

/// Removes this window's recovery copies: it is quitting, whatever was
/// unsaved given up by the user's own word.
pub fn drop_recovery_copies() {
    session::with(|session| {
        let Some(keeper) = &session.keeper else {
            return;
        };
        let copied = session
            .files
            .values()
            .filter(|file| file.recovery.copied.is_some());
        for file in copied {
            keeper.ask(Work::Remove(keeper.copy_of(&file.path)));
        }
        keeper.settle();
    });
}

/// Does the work asked, one after another. This window's lock is held from
/// the first copy until the process ends, however it ends.
fn carry_out(folder: &Path, lock: &Path, asked: &Receiver<Work>) {
    let mut held: Option<File> = None;
    for work in asked {
        match work {
            Work::Answer(done) => drop(done.send(())),
            Work::Keep(copy) => {
                if held.is_none() {
                    remove_old(folder);
                    held = hold(lock).ok();
                }
                let whole = format!("{}\n{}", name_line(&copy.file), copy.text);
                if let Err(error) = write_atomic(&copy.at, whole) {
                    eprintln!(
                        "winter: no recovery copy of {}: {error}",
                        copy.file.display()
                    );
                }
            }
            Work::Remove(at) => drop(fs::remove_file(at)),
        }
    }
}

/// Makes and locks the file at `lock`.
fn hold(lock: &Path) -> io::Result<File> {
    if let Some(folder) = lock.parent() {
        fs::create_dir_all(folder)?;
    }
    let file = File::create(lock)?;
    file.lock()?;
    Ok(file)
}

/// Whether the window named `window` still runs: it holds its lock.
fn is_running(folder: &Path, window: &str) -> bool {
    let lock = folder.join(window).with_extension(LOCK_EXTENSION);
    OpenOptions::new()
        .write(true)
        .open(lock)
        .is_ok_and(|file| file.try_lock().is_err())
}

/// Removes from `folder` the copies nobody asked for in all the time they
/// are kept, and the locks of windows that ended and left none.
fn remove_old(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut locks = Vec::new();
    let mut windows = HashSet::new();
    for path in entries.flatten().map(|entry| entry.path()) {
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let window = stem.split_once('-').map_or(stem, |(_, window)| window);
        if path
            .extension()
            .is_some_and(|extension| extension == LOCK_EXTENSION)
        {
            locks.push((stem.to_string(), path));
            continue;
        }
        let old = fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .is_ok_and(|written| written.elapsed().is_ok_and(|age| age > KEPT_FOR));
        if old && !is_running(folder, window) {
            let _ = fs::remove_file(&path);
        } else {
            windows.insert(window.to_string());
        }
    }
    for (window, path) in locks {
        if !windows.contains(&window) && !is_running(folder, &window) {
            let _ = fs::remove_file(path);
        }
    }
}

/// What the names of every copy of `file` start with.
fn prefix_of(file: &Path) -> String {
    format!("{:016x}-", hash_of(name_line(file).as_bytes()))
}

/// A copy's first line, naming the file it is of. Quoted, so a path holding
/// a line break stays on it.
fn name_line(file: &Path) -> String {
    format!("{file:?}")
}

/// `bytes` as one number (64-bit FNV-1a), the same in every build, as a
/// copy is looked for by a later one.
fn hash_of(bytes: &[u8]) -> u64 {
    const BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    bytes.iter().fold(BASIS, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(PRIME)
    })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::editor::{Editor, EditorOutcome, Page};

    use super::*;
    use crate::TextEditor;

    /// A folder of its own for the test `name`, with a file in it, and
    /// recovery copies kept beside.
    fn folder(name: &str) -> (PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("winter-recovery-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("made");
        let file = dir.join("a.txt");
        fs::write(&file, "one\n").expect("written");
        keep_recovery_copies(dir.join("copies"));
        (dir, file)
    }

    /// The recovery copies in `dir`, once every write asked is done.
    fn copies(dir: &Path) -> Vec<PathBuf> {
        session::with(|session| session.keeper.as_ref().expect("a keeper").settle());
        fs::read_dir(dir.join("copies"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == COPY_EXTENSION))
            .collect()
    }

    /// Types `text` at the start of `editor` and lets its copy come due.
    fn edit(editor: &mut TextEditor, text: &str) {
        let _ = editor.on_paste(text.to_string());
        let due = session::with(|session| session.recovery_due(editor.document));
        let _ = editor.on_tick(due.expect("a copy is due"));
    }

    /// The window dies: its editor forgotten with nothing closed, and its
    /// keeper's thread ended, which lets go of the lock.
    fn die(editor: TextEditor, dir: &Path) {
        copies(dir);
        std::mem::forget(editor);
        session::with(|session| {
            session.files.clear();
            session.keeper = None;
        });
        let locks = || {
            let entries = fs::read_dir(dir.join("copies")).expect("a folder");
            entries.flatten().any(|entry| {
                let name = entry.file_name().into_string().expect("a name");
                name.strip_suffix(".lock")
                    .is_some_and(|window| is_running(&dir.join("copies"), window))
            })
        };
        while locks() {
            std::thread::sleep(Duration::from_millis(1));
        }
        keep_recovery_copies(dir.join("copies"));
    }

    fn text_of(editor: &TextEditor) -> String {
        session::with(|session| session.lines(editor.document)).join("\n")
    }

    #[test]
    fn test_unsaved_edits_come_back_after_a_window_that_died() {
        let (dir, file) = folder("back");
        let mut editor = TextEditor::new(file.clone(), None).expect("opens");
        let _ = editor.on_shown();
        edit(&mut editor, "typed ");
        assert_eq!(copies(&dir).len(), 1);
        die(editor, &dir);

        let mut editor = TextEditor::new(file.clone(), None).expect("opens");
        let _ = editor.on_shown();
        let told = editor.take_notice().expect("a notice");
        assert!(told.text.contains("Recover Unsaved Edits"), "{told:?}");
        assert_eq!(text_of(&editor), "one", "the file as it is, until asked");
        assert!(matches!(
            editor.run_command("recover_unsaved_edits"),
            Some(EditorOutcome::Consumed)
        ));
        assert_eq!(text_of(&editor), "typed one");
        assert!(editor.is_dirty(), "still to be saved");
        assert_eq!(copies(&dir).len(), 1, "this window's, in place of the old");
        let _ = editor.write();
        assert_eq!(fs::read_to_string(&file).expect("read"), "typed one\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_copy_goes_with_the_edits_saved_or_given_up() {
        let (dir, file) = folder("goes");
        let mut editor = TextEditor::new(file.clone(), None).expect("opens");
        let due =
            |editor: &TextEditor| session::with(|session| session.recovery_due(editor.document));
        assert_eq!(due(&editor), None, "nothing edited: no tick");
        edit(&mut editor, "a");
        assert_eq!(due(&editor), None, "copied: no tick");
        let _ = editor.write();
        let _ = editor.on_tick(due(&editor).expect("the copy is to go"));
        assert!(copies(&dir).is_empty(), "saved");
        edit(&mut editor, "b");
        assert_eq!(copies(&dir).len(), 1);
        editor.on_closed();
        assert!(copies(&dir).is_empty(), "closed without saving");

        let mut editor = TextEditor::new(file, None).expect("opens");
        edit(&mut editor, "c");
        drop_recovery_copies();
        assert!(copies(&dir).is_empty(), "quit without saving");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Another window's copy is of edits still open in it, not lost.
    #[test]
    fn test_a_running_window_s_edits_are_not_offered() {
        let (dir, file) = folder("running");
        let mut editor = TextEditor::new(file.clone(), None).expect("opens");
        edit(&mut editor, "theirs ");
        assert_eq!(copies(&dir).len(), 1);
        let ours = Keeper::new(dir.join("copies"));
        assert_eq!(ours.left_of(&file), None);
        die(editor, &dir);
        assert!(ours.left_of(&file).is_some(), "until it ends");
        assert_eq!(ours.left_of(&dir.join("b.txt")), None, "another file");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_only_old_copies_are_cleared_away() {
        let (dir, _) = folder("old");
        let copies_dir = dir.join("copies");
        fs::create_dir_all(&copies_dir).expect("made");
        let (old, new) = (copies_dir.join("0a-1-1.txt"), copies_dir.join("0b-1-2.txt"));
        let (idle, needed) = (copies_dir.join("1-1.lock"), copies_dir.join("1-2.lock"));
        for path in [&old, &new, &idle, &needed] {
            fs::write(path, "").expect("written");
        }
        File::options()
            .write(true)
            .open(&old)
            .and_then(|file| file.set_modified(SystemTime::now() - KEPT_FOR * 2))
            .expect("aged");
        remove_old(&copies_dir);
        let there = [&old, &new, &idle, &needed].map(|path| path.exists());
        assert_eq!(there, [false, true, false, true]);
        let _ = fs::remove_dir_all(&dir);
    }
}
