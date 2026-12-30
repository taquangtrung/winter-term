//! The `paths` back-end: the files and folders of the one a path being
//! typed names, after its last `/`, read from the disk when asked. A path
//! is taken as relative to the document's folder, or to the home folder
//! after a `~`.

use std::fs;
use std::path::{Path, PathBuf};

use cherry::{
    CompletionAnswer, CompletionItem, CompletionKind, CompletionProvider, CompletionRequest,
};

// ========================================================================
// Constants
// ========================================================================

/// What ends the path being typed, read back from the cursor: a space, or
/// what a path is quoted or bracketed in.
const PATH_ENDS: [char; 9] = [' ', '\t', '"', '\'', '`', '(', '<', '=', '['];

/// The most entries a folder offers, the first in order, so a huge one
/// fills no menu.
const ENTRY_LIMIT: usize = 200;

/// What a folder's name is offered ending with, to go on into it.
const SEPARATOR: char = '/';

// ========================================================================
// Data Structures
// ========================================================================

/// The `paths` back-end of a document in `folder`.
#[derive(Debug)]
pub(crate) struct Paths {
    pub(crate) folder: PathBuf,
}

// ========================================================================
// Paths
// ========================================================================

impl CompletionProvider for Paths {
    fn complete(&self, request: &CompletionRequest<'_>) -> CompletionAnswer {
        let Some(line_start) = line_start(request) else {
            return CompletionAnswer::Items(Vec::new());
        };
        let before = request.document.slice(line_start..request.offset);
        let typed = before
            .rsplit(|c| PATH_ENDS.contains(&c))
            .next()
            .unwrap_or_default();
        if !typed.contains(SEPARATOR) {
            return CompletionAnswer::Items(Vec::new());
        }
        match entries(&self.folder, typed) {
            Some((name, items)) => CompletionAnswer::Replacing {
                items,
                start: request.offset - name.chars().count(),
            },
            None => CompletionAnswer::Items(Vec::new()),
        }
    }

    fn source(&self) -> Option<&str> {
        Some("paths")
    }

    fn trigger_characters(&self) -> &[char] {
        &[SEPARATOR]
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The char offset where the request's line starts.
pub(super) fn line_start(request: &CompletionRequest<'_>) -> Option<usize> {
    let position = request.document.char_to_position(request.offset)?;
    Some(request.offset - position.column)
}

/// The entries of the folder `typed` names up to its last `/`, relative to
/// `folder`, whose names start with what follows it: that name, and the
/// entries as matches, folders first, each folder's name ending in `/`.
/// Hidden entries only once a `.` is typed. `None` for no such folder.
pub(super) fn entries(folder: &Path, typed: &str) -> Option<(String, Vec<CompletionItem>)> {
    let (dir, name) = match typed.rfind(SEPARATOR) {
        Some(at) => (&typed[..=at], &typed[at + 1..]),
        None => ("", typed),
    };
    let dir = resolve(folder, dir)?;
    let read = fs::read_dir(dir).ok()?;
    let mut found: Vec<(bool, String)> = read
        .flatten()
        .filter_map(|entry| {
            let entry_name = entry.file_name().to_string_lossy().into_owned();
            let shown = !entry_name.starts_with('.') || name.starts_with('.');
            let fits = entry_name.starts_with(name) && entry_name != name;
            let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            (shown && fits).then_some((!folder, entry_name))
        })
        .collect();
    // Cut only once in order: the disk lists a folder in no order at all.
    found.sort();
    found.truncate(ENTRY_LIMIT);
    let items = found
        .into_iter()
        .map(|(file, entry)| match file {
            true => CompletionItem::new(entry).with_kind(CompletionKind::File),
            false => {
                CompletionItem::new(format!("{entry}{SEPARATOR}")).with_kind(CompletionKind::File)
            }
        })
        .collect();
    Some((name.to_string(), items))
}

/// The folder `dir` names, as typed: under the home folder after `~/`,
/// from the root after `/`, else under `folder`.
fn resolve(folder: &Path, dir: &str) -> Option<PathBuf> {
    if let Some(rest) = dir.strip_prefix("~/") {
        return Some(winter_base::paths::home_dir()?.join(rest));
    }
    match Path::new(dir).is_absolute() {
        true => Some(PathBuf::from(dir)),
        false => Some(folder.join(dir)),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_folder_s_entries_are_offered_after_its_slash_folders_first() {
        let dir = std::env::temp_dir().join(format!("winter-paths-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("docs/guide")).expect("made");
        fs::write(dir.join("docs/guide.md"), "").expect("written");
        fs::write(dir.join("docs/.hidden"), "").expect("written");
        let (name, items) = entries(&dir, "docs/gu").expect("a folder");
        assert_eq!(name, "gu");
        let texts: Vec<_> = items.iter().map(|item| item.text.as_str()).collect();
        assert_eq!(texts, ["guide/", "guide.md"]);
        let (_, hidden) = entries(&dir, "docs/.").expect("a folder");
        assert_eq!(hidden.len(), 1, "hidden once a dot is typed");
        assert!(entries(&dir, "nowhere/a").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Regression: the entries were cut as the disk listed them, then
    /// sorted, so which ones were offered was up to the disk.
    #[test]
    fn test_a_huge_folder_offers_its_first_entries_in_order() {
        let dir = std::env::temp_dir().join(format!("winter-paths-many-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("zoo")).expect("made");
        let names: Vec<String> = (0..ENTRY_LIMIT * 2).map(|at| format!("f{at:04}")).collect();
        for name in names.iter().rev() {
            fs::write(dir.join(name), "").expect("written");
        }
        let (_, items) = entries(&dir, "./").expect("a folder");
        let texts: Vec<_> = items.iter().map(|item| item.text.as_str()).collect();
        assert_eq!(texts[0], "zoo/", "a folder is never cut for files");
        assert_eq!(texts[1..], names[..ENTRY_LIMIT - 1]);
        let _ = fs::remove_dir_all(&dir);
    }
}
