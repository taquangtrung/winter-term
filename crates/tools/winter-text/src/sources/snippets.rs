//! The `snippets` back-end: the user's snippets for a language, one file a
//! snippet in `snippets/<language>/` beside `settings.darl`, offered by the
//! file's name and typed as its text, with places to fill in (`${1:name}`).
//! The folder is read when first asked, and again once it or a file in it
//! changed.

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use cherry::{
    CompletionAnswer, CompletionItem, CompletionKind, CompletionProvider, CompletionRequest,
};

// ========================================================================
// Data Structures
// ========================================================================

/// A snippet: its name, and its text.
type Snippet = (String, String);

/// The `snippets` back-end of a language whose snippets are in `folder`.
#[derive(Debug)]
pub(crate) struct Snippets {
    pub(crate) folder: PathBuf,
    /// The snippets as last read, by name, and when the folder or a file in
    /// it was last changed then.
    read: Mutex<Option<(SystemTime, Vec<Snippet>)>>,
}

// ========================================================================
// Snippets
// ========================================================================

impl Snippets {
    /// The snippets in `folder`, read when first asked.
    pub(crate) fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            read: Mutex::new(None),
        }
    }

    /// Every snippet, by its name, read again once the folder changed.
    fn all(&self) -> Vec<(String, String)> {
        let Some(changed) = last_changed(&self.folder) else {
            return Vec::new();
        };
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((seen, snippets)) = read.as_ref()
            && *seen == changed
        {
            return snippets.clone();
        }
        let snippets = read_folder(&self.folder);
        *read = Some((changed, snippets.clone()));
        snippets
    }
}

impl CompletionProvider for Snippets {
    fn complete(&self, request: &CompletionRequest<'_>) -> CompletionAnswer {
        if request.prefix.is_empty() {
            return CompletionAnswer::Items(Vec::new());
        }
        let items = self
            .all()
            .into_iter()
            .filter(|(name, _)| name.starts_with(request.prefix))
            .map(|(name, body)| {
                let first = body.lines().next().unwrap_or_default().to_string();
                CompletionItem::new(body)
                    .with_snippet()
                    .with_label(name)
                    .with_kind(CompletionKind::Snippet)
                    .with_detail(first)
            })
            .collect();
        CompletionAnswer::Items(items)
    }

    fn source(&self) -> Option<&str> {
        Some("snippets")
    }
}

// ========================================================================
// Functions
// ========================================================================

/// When `folder` or a file in it was last changed; `None` for no folder.
fn last_changed(folder: &std::path::Path) -> Option<SystemTime> {
    let own = fs::metadata(folder).and_then(|meta| meta.modified()).ok()?;
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let newest = files
        .filter_map(|entry| entry.metadata().and_then(|meta| meta.modified()).ok())
        .max();
    Some(newest.map_or(own, |newest| newest.max(own)))
}

/// The snippets in `folder`: each file's name without its extension, and
/// its text without the line break it ends in; in name order.
fn read_folder(folder: &std::path::Path) -> Vec<(String, String)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut snippets: Vec<(String, String)> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_stem()?.to_string_lossy().into_owned();
            let body = fs::read_to_string(&path).ok()?;
            Some((name, body.trim_end_matches(['\n', '\r']).to_string()))
        })
        .filter(|(name, _)| !name.starts_with('.'))
        .collect();
    snippets.sort();
    snippets
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_snippet_is_a_file_named_for_it_its_text_without_the_last_break() {
        let dir = std::env::temp_dir().join(format!("winter-snippets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("made");
        fs::write(
            dir.join("fig.tex"),
            "\\begin{figure}\n  $0\n\\end{figure}\n",
        )
        .expect("written");
        fs::write(dir.join(".swp"), "").expect("written");
        let snippets = Snippets::new(dir.clone());
        assert_eq!(
            snippets.all(),
            [(
                "fig".to_string(),
                "\\begin{figure}\n  $0\n\\end{figure}".to_string()
            )]
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
