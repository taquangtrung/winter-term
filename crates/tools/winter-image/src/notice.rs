//! What the image viewer tells the user, kept typed until the window takes
//! it, so the wording is decided in one `match`.

use std::path::PathBuf;

use winter_model::editor::Notice;

// ========================================================================
// Data Structures
// ========================================================================

/// What the image viewer says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ImageNotice {
    /// The picture and where the view is, as the viewer describes them.
    Described(String),
    /// No picture lies that way in the folder: `true` past the last.
    FolderEnd(bool),
    /// The picture could not be read.
    Unreadable(FileFailure),
}

/// A file that could not be read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FileFailure {
    /// The system's error.
    pub(crate) error: String,
    /// The file.
    pub(crate) path: PathBuf,
}

// ========================================================================
// ImageNotice
// ========================================================================

impl ImageNotice {
    /// The notice the status bar shows.
    pub(crate) fn into_notice(self) -> Notice {
        match self {
            Self::Described(description) => Notice::info(description).until_input(),
            Self::FolderEnd(true) => Notice::info("the last image in the folder"),
            Self::FolderEnd(false) => Notice::info("the first image in the folder"),
            Self::Unreadable(FileFailure { error, path }) => {
                Notice::error(format!("{}: {error}", path.display()))
            }
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_notice_keeps_winter_s_wording_rules() {
        let failure = FileFailure {
            error: "denied".to_string(),
            path: PathBuf::from("a.png"),
        };
        let every = [
            ImageNotice::Described("a.png, fitted".to_string()),
            ImageNotice::FolderEnd(true),
            ImageNotice::FolderEnd(false),
            ImageNotice::Unreadable(failure),
        ];
        for notice in every.map(ImageNotice::into_notice) {
            let text = &notice.text;
            assert!(!text.is_empty(), "{notice:?} says nothing");
            assert!(
                !text.contains("..."),
                "{notice:?} writes `...`, not `…`: {text}"
            );
            assert!(!text.ends_with('.'), "{notice:?} ends in a period: {text}");
        }
    }
}
