//! What the back-ends read from a document's project: its root, its files
//! of a kind, and what each says, read again only once the file changed.
//! Nothing is read until a back-end is asked, so a project no completion
//! reaches into costs nothing.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

// ========================================================================
// Constants
// ========================================================================

/// What marks a project's root, looked for above a document.
const ROOT_MARKERS: [&str; 4] = [".git", ".latexmkrc", "latexmkrc", "Tectonic.toml"];

/// How many folders above a document its root is looked for in.
const ROOT_SEARCH_DEPTH: usize = 4;

/// How many folders files are looked for in, and how many files are taken,
/// at most, so a document opened in a home folder reads no whole disk.
const FOLDER_LIMIT: usize = 2_000;
const FILE_LIMIT: usize = 500;

/// Folders never looked in: built or fetched files, not a project's own.
const SKIPPED_DIRS: [&str; 4] = ["node_modules", "target", "build", "_build"];

// ========================================================================
// Data Structures
// ========================================================================

/// The files of one kind read so far, each with when it was last changed
/// as read and what was found in it, so an unchanged one is not read again.
#[derive(Debug)]
pub(super) struct Cache<T> {
    files: Mutex<HashMap<PathBuf, (SystemTime, Arc<T>)>>,
}

/// The files of one kind in a project, as far as they were looked for.
#[derive(Debug, Default)]
pub(crate) struct FilesFound {
    /// Whether a limit stopped the look before it had seen every folder.
    pub(crate) cut: bool,
    /// The files, in name order.
    pub(crate) paths: Vec<PathBuf>,
}

// ========================================================================
// Cache
// ========================================================================

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self {
            files: Mutex::default(),
        }
    }
}

impl<T> Cache<T> {
    /// What `read` finds in each of `paths`, read again only for a file
    /// changed since, dropping those gone.
    pub(super) fn each(&self, paths: &[PathBuf], read: impl Fn(&str) -> T) -> Vec<Arc<T>> {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        files.retain(|path, _| paths.contains(path));
        let mut found = Vec::new();
        for path in paths {
            let Ok(changed) = fs::metadata(path).and_then(|meta| meta.modified()) else {
                continue;
            };
            if let Some((seen, facts)) = files.get(path)
                && *seen == changed
            {
                found.push(Arc::clone(facts));
                continue;
            }
            let Ok(text) = fs::read_to_string(path) else {
                continue;
            };
            let facts = Arc::new(read(&text));
            files.insert(path.clone(), (changed, Arc::clone(&facts)));
            found.push(facts);
        }
        found
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The root of the project the file at `path` is in: the nearest folder
/// above it holding a repository or a LaTeX build's settings, else the
/// file's own folder.
pub(crate) fn root_of(path: &Path) -> PathBuf {
    let folder = path.parent().unwrap_or(Path::new("."));
    folder
        .ancestors()
        .take(ROOT_SEARCH_DEPTH + 1)
        .find(|dir| ROOT_MARKERS.iter().any(|marker| dir.join(marker).exists()))
        .unwrap_or(folder)
        .to_path_buf()
}

/// The files under `root` whose extension is `extension`, leaving out hidden
/// folders and built ones. The folders nearest the root are looked in first,
/// in name order, so what a limit leaves out is the farthest, and the same
/// each time.
pub(crate) fn files_with(root: &Path, extension: &str) -> FilesFound {
    let mut found = FilesFound::default();
    let mut folders = VecDeque::from([root.to_path_buf()]);
    let mut looked_in = 0;
    while let Some(folder) = folders.pop_front() {
        if looked_in == FOLDER_LIMIT {
            found.cut = true;
            break;
        }
        looked_in += 1;
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        let mut entries: Vec<fs::DirEntry> = entries.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if !SKIPPED_DIRS.contains(&name.as_ref()) {
                    folders.push_back(path);
                }
            } else if path.extension().is_some_and(|found| found == extension) {
                found.paths.push(path);
            }
        }
        if found.paths.len() > FILE_LIMIT {
            found.paths.truncate(FILE_LIMIT);
            found.cut = true;
            break;
        }
    }
    found.paths.sort();
    found
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for the test `name`, emptied.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("winter-project-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("made");
        dir
    }

    #[test]
    fn test_the_root_is_the_nearest_folder_with_a_marker_else_the_file_s() {
        let dir = scratch("root");
        fs::create_dir_all(dir.join("paper/chapters")).expect("made");
        fs::write(dir.join("paper/.latexmkrc"), "").expect("written");
        let chapter = dir.join("paper/chapters/one.tex");
        assert_eq!(root_of(&chapter), dir.join("paper"));
        let loose = dir.join("notes.tex");
        assert_eq!(root_of(&loose), dir);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_files_of_a_kind_are_found_outside_hidden_and_built_folders() {
        let dir = scratch("files");
        for folder in ["refs", ".hidden", "node_modules"] {
            fs::create_dir_all(dir.join(folder)).expect("made");
            fs::write(dir.join(folder).join("a.bib"), "").expect("written");
        }
        fs::write(dir.join("main.tex"), "").expect("written");
        let found = files_with(&dir, "bib");
        assert_eq!(found.paths, [dir.join("refs/a.bib")]);
        assert!(!found.cut);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Regression: files more than four folders down were left out unsaid.
    #[test]
    fn test_a_file_far_down_is_found() {
        let dir = scratch("deep");
        let folder = dir.join("a/b/c/d/e/f");
        fs::create_dir_all(&folder).expect("made");
        fs::write(folder.join("a.bib"), "").expect("written");
        assert_eq!(files_with(&dir, "bib").paths, [folder.join("a.bib")]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_files_past_the_limit_are_the_farthest_and_said_to_be_cut() {
        let dir = scratch("many");
        fs::create_dir_all(dir.join("a")).expect("made");
        fs::write(dir.join("a/far.bib"), "").expect("written");
        for at in 0..FILE_LIMIT {
            fs::write(dir.join(format!("near{at}.bib")), "").expect("written");
        }
        let found = files_with(&dir, "bib");
        assert!(found.cut);
        assert_eq!(found.paths.len(), FILE_LIMIT);
        assert!(!found.paths.contains(&dir.join("a/far.bib")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_file_is_read_again_only_once_it_changed() {
        let dir = scratch("cache");
        let file = dir.join("a.bib");
        fs::write(&file, "one").expect("written");
        let cache = Cache::default();
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let read = |text: &str| {
            reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            text.to_string()
        };
        let paths = [file.clone()];
        assert_eq!(*cache.each(&paths, read)[0], "one");
        assert_eq!(*cache.each(&paths, read)[0], "one");
        assert_eq!(
            reads.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "read once"
        );
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        fs::write(&file, "two").expect("written");
        fs::File::options()
            .write(true)
            .open(&file)
            .and_then(|handle| handle.set_modified(later))
            .expect("touched");
        assert_eq!(*cache.each(&paths, read)[0], "two");
        let _ = fs::remove_dir_all(&dir);
    }
}
