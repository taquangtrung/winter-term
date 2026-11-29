//! What the back-ends read from a document's project: its root, its files
//! of a kind, and what each says, read again only once the file changed.
//! Nothing is read until a back-end is asked, so a project no completion
//! reaches into costs nothing.

use std::collections::HashMap;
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

/// How deep under the root files are looked for, and how many are read at
/// most, so a document opened in a home folder reads no whole disk.
const SCAN_DEPTH: usize = 4;
const SCAN_LIMIT: usize = 500;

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
pub(super) fn root_of(path: &Path) -> PathBuf {
    let folder = path.parent().unwrap_or(Path::new("."));
    folder
        .ancestors()
        .take(ROOT_SEARCH_DEPTH + 1)
        .find(|dir| ROOT_MARKERS.iter().any(|marker| dir.join(marker).exists()))
        .unwrap_or(folder)
        .to_path_buf()
}

/// The files under `root` whose extension is `extension`, in name order,
/// leaving out hidden folders and built ones.
pub(super) fn files_with(root: &Path, extension: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(root, extension, SCAN_DEPTH, &mut found);
    found.sort();
    found
}

/// Adds the files under `dir` ending in `extension` to `found`, `depth`
/// folders deep at most.
fn walk(dir: &Path, extension: &str, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if found.len() >= SCAN_LIMIT {
            return;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                if depth > 0 && !SKIPPED_DIRS.contains(&name.as_ref()) {
                    walk(&path, extension, depth - 1, found);
                }
            }
            Ok(_) if path.extension().is_some_and(|found| found == extension) => {
                found.push(path);
            }
            _ => {}
        }
    }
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
        assert_eq!(files_with(&dir, "bib"), [dir.join("refs/a.bib")]);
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
