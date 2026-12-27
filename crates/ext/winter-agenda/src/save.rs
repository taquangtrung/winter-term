//! Saving the user's Markdown files so nothing is lost when a save fails.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

// ========================================================================
// Constants
// ========================================================================

/// What the copy kept beside a file while it is written is named with.
const COPY_SUFFIX: &str = ".saving";

// ========================================================================
// Functions
// ========================================================================

/// Writes `text` over the file at `path`, first beside it: a full disk is
/// met before the file is touched, and a write cut short leaves the whole
/// text in the copy. The file is written in place, not replaced, as an
/// extension cannot give a new file the old one's mode.
pub(crate) fn save(path: &Path, text: &str) -> io::Result<()> {
    let copy = copy_beside(path);
    if let Err(error) = write_synced(&copy, text) {
        let _ = fs::remove_file(&copy);
        return Err(error);
    }
    write_synced(path, text).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("{error}; the text is kept in {}", copy.display()),
        )
    })?;
    // Left behind, it is only written over by the next save.
    let _ = fs::remove_file(&copy);
    Ok(())
}

/// Writes `text` to `path` and waits until the disk has it.
fn write_synced(path: &Path, text: &str) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

/// Where the copy of the file at `path` goes, hidden and no Markdown file.
fn copy_beside(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}{COPY_SUFFIX}"))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_save_that_cannot_keep_a_copy_leaves_the_file_as_it_was() {
        let dir = std::env::temp_dir().join(format!("agenda-save-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("the folder");
        let file = dir.join("Inbox.md");
        save(&file, "one\n").expect("saves");
        assert_eq!(
            fs::read_dir(&dir).expect("the folder").count(),
            1,
            "no copy left"
        );

        // A folder where the copy goes stands in for a full disk.
        fs::create_dir(copy_beside(&file)).expect("the folder");
        assert!(save(&file, "two\n").is_err());
        assert_eq!(fs::read_to_string(&file).expect("reads"), "one\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
