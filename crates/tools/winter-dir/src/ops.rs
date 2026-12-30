//! Filesystem operations a listing performs: create, rename, copy, move,
//! delete, and change mode.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use winter_model::editor::{FileOps, FileOpsStep};

// ========================================================================
// Constants
// ========================================================================

/// How often a copy under way reports its bytes at most: each file copied
/// would otherwise wake the window, thousands of times a second over a tree
/// of small files.
const STEP_EVERY: Duration = Duration::from_millis(100);

/// How deep a recursive copy will nest. Symlinks are copied as links rather
/// than followed, so this guards against a pathological tree, not a cycle.
const MAX_COPY_DEPTH: usize = 64;

/// What an entry is called while it waits for another to leave the name it
/// is taking, in a batch of renames that swaps or cycles names.
const PARKED_STEM: &str = ".winter-rename";

// ========================================================================
// Data Structures
// ========================================================================

/// One rename in a batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rename {
    /// How deep the entry sits below the listing's root, which orders the
    /// batch: an entry is renamed before the directory holding it.
    pub depth: usize,
    /// Where the entry is now.
    pub from: PathBuf,
    /// Where it goes.
    pub to: PathBuf,
}

// ========================================================================
// Functions
// ========================================================================

/// Create an empty file at `path`, refusing to truncate an existing one.
pub fn create_file(path: &Path) -> io::Result<()> {
    if path.exists() {
        return Err(already_exists(path));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::File::create(path).map(|_| ())
}

/// Create a directory at `path`, parents included.
pub fn create_dir(path: &Path) -> io::Result<()> {
    if path.exists() {
        return Err(already_exists(path));
    }
    fs::create_dir_all(path)
}

/// Carry out `work` one entry at a time, stopping at the first failure or
/// when `cancel` is set, and say how far it got. `report` hears each entry
/// as it starts, and a copy's bytes as they go.
pub fn run_file_ops(
    work: FileOps,
    cancel: &AtomicBool,
    report: &dyn Fn(&FileOpsStep),
) -> Result<String, String> {
    let mut tally = Tally::new(cancel, report);
    match work {
        FileOps::Copy(pairs) => each(
            pairs,
            "copied",
            &mut tally,
            |(from, _)| from,
            |(from, to), tally| copy_counted(from, to, tally),
        ),
        FileOps::Move(pairs) => each(
            pairs,
            "moved",
            &mut tally,
            |(from, _)| from,
            |(from, to), tally| move_counted(from, to, tally),
        ),
        FileOps::Delete(paths) => each(
            paths,
            "deleted",
            &mut tally,
            |path| path,
            |path, _| remove_entry(path),
        ),
        FileOps::Trash(paths) => each(
            paths,
            "trashed",
            &mut tally,
            |path| path,
            |path, _| super::trash::trash(path),
        ),
    }
}

/// Run `op` on each of `items` in turn, reporting `verb` and the count done.
/// Each entry is reported as it starts, by the path `source` gives. Stops at
/// the first failure, with what was already done reported (carrying on
/// would bury the error under later successes), or once `cancel` is set.
fn each<T>(
    items: Vec<T>,
    verb: &str,
    tally: &mut Tally,
    source: impl Fn(&T) -> &PathBuf,
    op: impl Fn(&T, &mut Tally) -> io::Result<()>,
) -> Result<String, String> {
    tally.step.total = items.len();
    for (done, item) in items.iter().enumerate() {
        if tally.cancelled() {
            return Err(format!("stopped ({verb} {done})"));
        }
        tally.start(done, source(item));
        op(item, tally).map_err(|e| format!("{e} ({done} done)"))?;
    }
    Ok(format!("{verb} {}", items.len()))
}

/// Move `from` to `to`, refusing to overwrite. Falls back to copy-then-delete
/// only when the two are on different filesystems: see [`move_counted`].
pub fn move_entry(from: &Path, to: &Path) -> io::Result<()> {
    let cancel = AtomicBool::new(false);
    move_counted(from, to, &mut Tally::new(&cancel, &|_| {}))
}

/// Move `from` to `to`, refusing to overwrite, counting what a copy across
/// filesystems copies in `tally`. Falls back to copy-then-delete only when
/// the two are on different filesystems, which `rename` cannot cross: any
/// other failure (no permission, busy) is reported as it is, since a copy
/// that then failed partway would leave half a destination behind.
fn move_counted(from: &Path, to: &Path, tally: &mut Tally) -> io::Result<()> {
    match rename_no_replace(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => move_across(from, to, tally),
        Err(e) => Err(e),
    }
}

/// Move `from` to `to` on another filesystem: copied, then deleted. The
/// system says the two are apart before it says `to` is taken, so that is
/// looked for here, before anything is cleaned up as this move's own.
fn move_across(from: &Path, to: &Path, tally: &mut Tally) -> io::Result<()> {
    if is_taken(to) {
        return Err(already_exists(to));
    }
    // A copy that failed partway is taken back: left behind, the half-made
    // destination would refuse every retry as taken.
    if let Err(e) = copy_counted(from, to, tally) {
        if is_taken(to) {
            let _ = remove_entry(to);
        }
        return Err(e);
    }
    remove_entry(from)
}

/// Rename `from` to `to` unless something is at `to`, in one step where the
/// system can: looked for first and renamed after, a file landing at `to`
/// in between was overwritten.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let (from_c, to_c) = (
        CString::new(from.as_os_str().as_bytes())?,
        CString::new(to.as_os_str().as_bytes())?,
    );
    // SAFETY: both are NUL-terminated strings that outlive the call, which
    // only reads them.
    let renamed = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from_c.as_ptr(),
            libc::AT_FDCWD,
            to_c.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if renamed == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::EEXIST) => Err(already_exists(to)),
        // A filesystem or kernel without the flag: looked for, then renamed.
        Some(libc::EINVAL | libc::ENOSYS) => checked_rename(from, to),
        _ => Err(error),
    }
}

/// Rename `from` to `to` unless something is at `to`, looked for first.
#[cfg(not(target_os = "linux"))]
fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    checked_rename(from, to)
}

/// Rename `from` to `to`, refused where something is at `to` already.
fn checked_rename(from: &Path, to: &Path) -> io::Result<()> {
    if is_taken(to) {
        return Err(already_exists(to));
    }
    fs::rename(from, to)
}

/// Copy `from` to `to`, recursing into a directory. Refuses to overwrite, and
/// refuses to copy a directory into itself.
pub fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    let cancel = AtomicBool::new(false);
    copy_counted(from, to, &mut Tally::new(&cancel, &|_| {}))
}

/// [`copy_entry`], counting each file's bytes in `tally` as it lands and
/// stopping between files once the work is cancelled.
fn copy_counted(from: &Path, to: &Path, tally: &mut Tally) -> io::Result<()> {
    if is_taken(to) {
        return Err(already_exists(to));
    }
    if is_inside(to, from) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is inside {}", to.display(), from.display()),
        ));
    }
    copy_at(from, to, 0, tally)
}

/// Delete `path`, recursing into a directory.
pub fn remove_entry(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    // A symlinked directory is unlinked, never walked: removing its target's
    // contents is not what deleting a link means.
    if meta.is_dir() && !meta.file_type().is_symlink() {
        return fs::remove_dir_all(path);
    }
    fs::remove_file(path)
}

/// Whether `renames` can all be carried out without one landing on an entry
/// that stays: two taking the same name, or one taking the name of an entry
/// the batch is not moving. Checked before any of them runs, so a refused
/// batch has changed nothing.
pub fn check_renames(renames: &[Rename]) -> Result<(), String> {
    for (at, rename) in renames.iter().enumerate() {
        if renames[..at].iter().any(|other| other.to == rename.to) {
            return Err(format!("two entries renamed to {}", rename.to.display()));
        }
        let leaving = renames.iter().any(|other| other.from == rename.to);
        if is_taken(&rename.to) && !leaving {
            return Err(format!("{} exists", rename.to.display()));
        }
    }
    Ok(())
}

/// Carry out a checked batch, deepest entries first. At each depth, an entry
/// whose new name another entry still holds is parked under a temporary name
/// first, so a swap (`a` to `b`, `b` to `a`) or a longer cycle goes through
/// rather than failing on its first rename. Reports how many were renamed,
/// and why it stopped where it did.
pub fn rename_all(renames: &[Rename]) -> (usize, Option<String>) {
    let mut ordered = renames.to_vec();
    ordered.sort_by_key(|rename| std::cmp::Reverse(rename.depth));
    let mut done = 0;
    // Entries under a parked name, and the names they had: a batch that stops
    // partway puts them back, or they would be left as hidden dotfiles.
    let mut parked_names: Vec<(PathBuf, PathBuf)> = Vec::new();
    let stop = |done: usize, e: io::Error, parked_names: &[(PathBuf, PathBuf)]| {
        for (parked, original) in parked_names {
            if is_taken(parked) && !is_taken(original) {
                let _ = fs::rename(parked, original);
            }
        }
        (done, Some(format!("{e} ({done} done)")))
    };
    for level in ordered.chunk_by_mut(|one, other| one.depth == other.depth) {
        // Which renames take a name another entry of the batch still holds,
        // decided before anything moves: those wait under a parked name.
        let waits: Vec<bool> = level
            .iter()
            .map(|rename| level.iter().any(|other| other.from == rename.to))
            .collect();
        for (index, rename) in level.iter_mut().enumerate() {
            if !waits[index] {
                continue;
            }
            let parked = rename
                .from
                .with_file_name(format!("{PARKED_STEM}-{}-{index}", std::process::id()));
            if let Err(e) = fs::rename(&rename.from, &parked) {
                return stop(done, e, &parked_names);
            }
            parked_names.push((parked.clone(), rename.from.clone()));
            rename.from = parked;
        }
        // The ones taking a free name go first, which frees the names the
        // parked ones are waiting for.
        let order = (0..level.len())
            .filter(|i| !waits[*i])
            .chain((0..level.len()).filter(|i| waits[*i]));
        for index in order {
            let rename = &level[index];
            if let Err(e) = move_entry(&rename.from, &rename.to) {
                return stop(done, e, &parked_names);
            }
            done += 1;
        }
    }
    (done, None)
}

/// Replace `path`'s permission bits with `mode`.
#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// Changing mode bits needs a platform that has them.
#[cfg(not(unix))]
pub fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "permission bits are a unix concept",
    ))
}

/// Toggle the executable permission bits on `path`, returning whether it is now executable.
#[cfg(unix)]
pub fn toggle_executable(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::metadata(path)?;
    let mode = meta.permissions().mode();
    let has_exec = (mode & 0o111) != 0;
    let new_mode = if has_exec {
        mode & !0o111
    } else {
        mode | 0o111
    };
    fs::set_permissions(path, fs::Permissions::from_mode(new_mode))?;
    Ok(!has_exec)
}

/// Toggling executable bits needs a platform that has them.
#[cfg(not(unix))]
pub fn toggle_executable(_path: &Path) -> io::Result<bool> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "permission bits are a unix concept",
    ))
}

/// Parse an octal mode such as `755` or `0644`.
pub fn parse_mode(text: &str) -> Option<u32> {
    let digits = text.trim();
    if digits.is_empty() || !digits.chars().all(|c| ('0'..='7').contains(&c)) {
        return None;
    }
    u32::from_str_radix(digits, 8).ok()
}

/// Where `name` resolves to, relative to `dir`. A name with a separator in it
/// is rejected rather than quietly writing outside the listed directory.
pub fn resolve_name(dir: &Path, name: &str) -> Option<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    if name.contains('/') || name.contains('\\') {
        return None;
    }
    Some(dir.join(name))
}

fn copy_at(from: &Path, to: &Path, depth: usize, tally: &mut Tally) -> io::Result<()> {
    if depth >= MAX_COPY_DEPTH {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "directory nests too deeply to copy",
        ));
    }
    let meta = fs::symlink_metadata(from)?;
    // A link is copied as the link it is: `fs::copy` would follow it, copying
    // a file's contents in its place, failing outright on a link to a
    // directory or to nothing, and walking into a cycle a link closes.
    if meta.file_type().is_symlink() {
        return copy_link(from, to);
    }
    // A pipe or a device is no file to copy: reading one blocks for good or
    // never ends, where nothing can cancel it.
    if !meta.is_dir() && !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a file or a directory", from.display()),
        ));
    }
    if tally.cancelled() {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "stopped"));
    }
    if !meta.is_dir() {
        let bytes = fs::copy(from, to)?;
        tally.copied(bytes);
        return Ok(());
    }
    fs::create_dir_all(to)?;
    for child in fs::read_dir(from)? {
        // An entry that cannot be read fails the copy: passed over, a move
        // would go on to delete what it never copied.
        let child = child?;
        copy_at(&child.path(), &to.join(child.file_name()), depth + 1, tally)?;
    }
    Ok(())
}

// ========================================================================
// Tally
// ========================================================================

/// How far file work has come, told to its `report` as each entry starts
/// and, at most every [`STEP_EVERY`], as a copy's bytes land.
struct Tally<'a> {
    cancel: &'a AtomicBool,
    report: &'a dyn Fn(&FileOpsStep),
    /// When the bytes were last told.
    reported: Instant,
    step: FileOpsStep,
}

impl<'a> Tally<'a> {
    fn new(cancel: &'a AtomicBool, report: &'a dyn Fn(&FileOpsStep)) -> Self {
        Self {
            cancel,
            report,
            reported: Instant::now(),
            step: FileOpsStep {
                at: PathBuf::new(),
                bytes: 0,
                done: 0,
                total: 0,
            },
        }
    }

    /// Whether the work was asked to stop.
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Entry `at` starts, with `done` before it: told at once.
    fn start(&mut self, done: usize, at: &Path) {
        self.step.done = done;
        self.step.at = at.to_path_buf();
        self.tell();
    }

    /// A file of `bytes` landed: told once a while has passed.
    fn copied(&mut self, bytes: u64) {
        self.step.bytes += bytes;
        if self.reported.elapsed() >= STEP_EVERY {
            self.tell();
        }
    }

    fn tell(&mut self) {
        self.reported = Instant::now();
        (self.report)(&self.step);
    }
}

/// Whether `to` is `from` or somewhere under it, by name and by where the
/// names lead, so a link into the tree being copied is caught too.
fn is_inside(to: &Path, from: &Path) -> bool {
    if to.starts_with(from) {
        return true;
    }
    let real_from = fs::canonicalize(from);
    let real_parent = to.parent().map(fs::canonicalize);
    matches!((real_from, real_parent), (Ok(from), Some(Ok(parent))) if parent.starts_with(&from))
}

/// Whether something is at `path`, a link pointing nowhere included: renaming
/// over one would replace it without a word, where `exists` says it is free.
pub fn is_taken(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Make `to` a link pointing where the link `from` points.
#[cfg(unix)]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

/// Copy what the link `from` points at, on a platform where making a link
/// needs to know whether it is a directory's.
#[cfg(not(unix))]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to).map(|_| ())
}

fn already_exists(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("{} exists", path.display()),
    )
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary tree that removes itself on drop.
    struct TempTree(PathBuf);

    impl TempTree {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("winter-dirops-{tag}-{}", std::process::id()));
            fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        fn touch(&self, name: &str) -> PathBuf {
            let path = self.path(name);
            fs::write(&path, "contents").expect("temp file");
            path
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    #[test]
    fn test_a_move_to_another_filesystem_leaves_what_is_already_there() {
        // Regression: the copy refused the taken name, and its clean-up then
        // deleted the file that held it.
        let tree = TempTree::new("move-across");
        let (from, to) = (tree.touch("from"), tree.path("to"));
        fs::write(&to, "already here").expect("taken");
        let cancel = AtomicBool::new(false);
        let refused = move_across(&from, &to, &mut Tally::new(&cancel, &|_| {}));
        assert_eq!(
            refused.expect_err("taken").kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(&to).expect("kept"), "already here");
        assert!(from.exists(), "nothing moved");
        fs::remove_file(&to).expect("cleared");
        move_across(&from, &to, &mut Tally::new(&cancel, &|_| {})).expect("moves");
        assert!(!from.exists() && to.exists());
    }

    #[test]
    fn test_a_copy_tells_each_entry_as_it_starts_with_the_bytes_so_far() {
        let tree = TempTree::new("copy-steps");
        let (one, two) = (tree.touch("one"), tree.touch("two"));
        let work = FileOps::Copy(vec![
            (one.clone(), tree.path("one copy")),
            (two.clone(), tree.path("two copy")),
        ]);
        let steps = std::cell::RefCell::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let done = run_file_ops(work, &cancel, &|step| steps.borrow_mut().push(step.clone()));
        assert_eq!(done, Ok("copied 2".to_string()));
        let starts: Vec<_> = steps
            .into_inner()
            .into_iter()
            .filter(|step| step.at == one || step.at == two)
            .map(|step| (step.at, step.done, step.total))
            .collect();
        assert_eq!(starts.first(), Some(&(one, 0, 2)));
        assert_eq!(starts.last(), Some(&(two, 1, 2)));
    }

    #[test]
    fn test_a_copy_counts_the_bytes_it_has_landed() {
        let tree = TempTree::new("copy-bytes");
        let (one, two) = (tree.touch("one"), tree.touch("two"));
        let work = FileOps::Copy(vec![
            (one, tree.path("one copy")),
            (two.clone(), tree.path("two copy")),
        ]);
        let steps = std::cell::RefCell::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let _ = run_file_ops(work, &cancel, &|step| steps.borrow_mut().push(step.clone()));
        let second = steps
            .into_inner()
            .into_iter()
            .find(|step| step.at == two)
            .expect("the second entry starts");
        assert_eq!(
            second.bytes,
            "contents".len() as u64,
            "the first one's bytes"
        );
    }

    #[test]
    fn test_a_rename_batch_that_stops_puts_parked_entries_back() {
        // A swap parks both names first; when the batch then failed, the
        // parked entries were left as hidden `.winter-rename-*` files.
        let tree = TempTree::new("rename-rollback");
        let a = tree.touch("a");
        let b = tree.touch("b");
        let x = tree.touch("x");
        let renames = [
            Rename {
                depth: 0,
                from: a.clone(),
                to: b.clone(),
            },
            Rename {
                depth: 0,
                from: b.clone(),
                to: a.clone(),
            },
            Rename {
                depth: 0,
                from: x,
                to: tree.path("missing/y"),
            },
        ];
        let (_, failure) = rename_all(&renames);
        assert!(failure.is_some());
        assert!(a.exists() && b.exists(), "both names are back");
        let leftovers = fs::read_dir(&tree.0)
            .expect("listing")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(PARKED_STEM))
            .count();
        assert_eq!(leftovers, 0);
    }

    #[cfg(unix)]
    #[test]
    fn test_a_named_pipe_is_refused_rather_than_read_for_good() {
        // `fs::copy` on a pipe blocks until something writes to it, which a
        // copy job nothing can cancel would wait out for ever.
        let tree = TempTree::new("fifo");
        let pipe = tree.path("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        assert!(copy_entry(&pipe, &tree.path("copy")).is_err());
    }

    #[test]
    fn test_create_refuses_to_truncate_an_existing_file() {
        // `File::create` truncates, so creating over a file the user forgot
        // about would silently destroy it.
        let tree = TempTree::new("create");
        let file = tree.touch("notes.txt");
        assert_eq!(
            create_file(&file).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(&file).expect("still there"), "contents");
    }

    #[test]
    fn test_copy_recurses_into_a_directory() {
        let tree = TempTree::new("copy");
        let src = tree.path("src");
        fs::create_dir_all(src.join("inner")).expect("nested dirs");
        fs::write(src.join("inner").join("leaf.txt"), "leaf").expect("leaf");

        copy_entry(&src, &tree.path("dst")).expect("copy");
        assert_eq!(
            fs::read_to_string(tree.path("dst").join("inner").join("leaf.txt")).expect("copied"),
            "leaf"
        );
    }

    #[test]
    fn test_copy_refuses_a_destination_inside_the_source() {
        // Copying `src` into `src/backup` walks what it is writing, forever.
        let tree = TempTree::new("copy-into-self");
        let src = tree.path("src");
        fs::create_dir_all(&src).expect("src");
        assert_eq!(
            copy_entry(&src, &src.join("backup")).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_copy_keeps_links_as_links_whatever_they_point_at() {
        use std::os::unix::fs::symlink;
        let tree = TempTree::new("copy-links");
        let src = tree.path("src");
        fs::create_dir_all(src.join("real-dir")).expect("dir");
        fs::write(src.join("real.txt"), "body").expect("file");
        symlink("real.txt", src.join("to-file")).expect("link to file");
        symlink("real-dir", src.join("to-dir")).expect("link to dir");
        symlink("nowhere", src.join("dangling")).expect("dangling link");
        // A link back up the tree, which a copy following links never leaves.
        symlink("..", src.join("real-dir").join("up")).expect("cycle");
        copy_entry(&src, &tree.path("dst")).expect("copies");
        for name in ["to-file", "to-dir", "dangling", "real-dir/up"] {
            let copied = tree.path("dst").join(name);
            let meta = fs::symlink_metadata(&copied).expect("copied");
            assert!(meta.file_type().is_symlink(), "{name} is still a link");
            assert_eq!(
                fs::read_link(&copied).expect("target"),
                fs::read_link(src.join(name)).expect("target"),
                "{name} points where it did"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_a_link_pointing_nowhere_still_holds_its_name() {
        let tree = TempTree::new("dangling-target");
        let from = tree.touch("from.txt");
        std::os::unix::fs::symlink("nowhere", tree.path("to.txt")).expect("link");
        assert!(move_entry(&from, &tree.path("to.txt")).is_err());
        assert!(copy_entry(&from, &tree.path("to.txt")).is_err());
        assert!(from.exists(), "nothing moved");
    }

    #[cfg(unix)]
    #[test]
    fn test_copy_refuses_a_destination_reached_through_a_link_into_the_source() {
        let tree = TempTree::new("copy-into-self-link");
        let src = tree.path("src");
        fs::create_dir_all(&src).expect("src");
        std::os::unix::fs::symlink(&src, tree.path("alias")).expect("link");
        assert!(copy_entry(&src, &tree.path("alias").join("backup")).is_err());
    }

    #[test]
    fn test_move_refuses_to_overwrite() {
        let tree = TempTree::new("move");
        let from = tree.touch("from.txt");
        let onto = tree.touch("onto.txt");
        assert_eq!(
            move_entry(&from, &onto).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(from.exists(), "the source survives a refused move");
    }

    fn rename(tree: &TempTree, from: &str, to: &str) -> Rename {
        Rename {
            depth: 0,
            from: tree.path(from),
            to: tree.path(to),
        }
    }

    #[test]
    fn test_a_batch_swaps_and_cycles_names_without_losing_an_entry() {
        let tree = TempTree::new("rename-cycle");
        for (name, body) in [("a", "A"), ("b", "B"), ("c", "C"), ("d", "D")] {
            fs::write(tree.path(name), body).expect("write");
        }
        let batch = [
            rename(&tree, "a", "b"),
            rename(&tree, "b", "a"),
            rename(&tree, "c", "d"),
            rename(&tree, "d", "e"),
        ];
        assert_eq!(check_renames(&batch), Ok(()));
        assert_eq!(rename_all(&batch), (4, None));
        let read = |name| fs::read_to_string(tree.path(name)).expect("read");
        assert_eq!(
            (read("a"), read("b"), read("d"), read("e")),
            ("B".into(), "A".into(), "C".into(), "D".into())
        );
        assert!(!tree.path("c").exists());
    }

    #[test]
    fn test_a_batch_landing_on_an_entry_that_stays_is_refused_before_anything_moves() {
        let tree = TempTree::new("rename-collide");
        tree.touch("a");
        tree.touch("b");
        tree.touch("keep");
        let onto_kept = [rename(&tree, "a", "keep")];
        assert!(check_renames(&onto_kept).is_err());
        let doubled = [rename(&tree, "a", "x"), rename(&tree, "b", "x")];
        assert!(check_renames(&doubled).is_err());
        assert!(tree.path("a").exists() && tree.path("b").exists());
    }

    #[test]
    fn test_parse_mode_takes_octal_and_rejects_the_rest() {
        assert_eq!(parse_mode("755"), Some(0o755));
        assert_eq!(parse_mode(" 0644 "), Some(0o644));
        assert_eq!(parse_mode("799"), None, "8 and 9 are not octal digits");
        assert_eq!(parse_mode("rwx"), None);
        assert_eq!(parse_mode(""), None);
    }

    #[test]
    fn test_resolve_name_rejects_anything_that_leaves_the_directory() {
        // A name is a name: `../etc/passwd` typed into a rename prompt must not
        // reach outside the listing.
        let dir = Path::new("/tmp/listing");
        assert_eq!(
            resolve_name(dir, "notes.txt"),
            Some(PathBuf::from("/tmp/listing/notes.txt"))
        );
        assert_eq!(resolve_name(dir, "../escape"), None);
        assert_eq!(resolve_name(dir, "sub/file"), None);
        assert_eq!(resolve_name(dir, ".."), None);
        assert_eq!(resolve_name(dir, "  "), None);
    }
}
