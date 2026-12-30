//! What the hex viewer tells the user, kept typed until the window takes it,
//! so the wording is decided in one `match`.

use std::path::Path;

use winter_model::editor::{Confirmation, Notice};

// ========================================================================
// Data Structures
// ========================================================================

/// What the Hex page says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum HexNotice {
    /// The bytes were copied, this many.
    Copied(usize),
    /// Editing was turned on (`true`) or off.
    Editing(bool),
    /// The file could not be read or written, with the system's error.
    Failed(String),
    /// The file was never read, so a save has nothing to write.
    NeverRead,
    /// The offset typed is not in the file.
    NoSuchOffset,
    /// `n` or `N` with no search to repeat.
    NothingSearched,
    /// Redo found nothing to make again.
    NothingToRedo,
    /// Undo found nothing to take back.
    NothingToTakeBack,
    /// A key that edits, pressed with editing off.
    NotEditing,
    /// A search found nothing, for what it looked for.
    NotFound(String),
    /// What was copied was written over the bytes, this many.
    Pasted(usize),
    /// What was copied was written over the bytes as far as the file's
    /// end, this many, and the rest left out.
    PastedToEnd(usize),
    /// The file is too large to show.
    TooLarge,
    /// The bytes were written back, this many.
    Wrote(usize),
}

// ========================================================================
// HexNotice
// ========================================================================

impl HexNotice {
    /// The notice the status bar shows.
    pub(crate) fn into_notice(self) -> Notice {
        match self {
            Self::Copied(bytes) => Notice::info(format!("copied {bytes} bytes")).unlogged(),
            Self::Editing(on) => {
                let state = if on { "on" } else { "off" };
                Notice::info(format!("editing {state}")).unlogged()
            }
            Self::Failed(error) => Notice::error(format!("hex: {error}")),
            Self::NeverRead => {
                Notice::refusal("hex: the file was never read, so there is nothing to write")
            }
            Self::NoSuchOffset => Notice::info("no such offset").unlogged(),
            Self::NothingSearched => Notice::info("no search to repeat").unlogged(),
            Self::NothingToRedo => Notice::info("nothing to redo").unlogged(),
            Self::NotEditing => Notice::info("editing is off; i turns it on").unlogged(),
            Self::Pasted(bytes) => Notice::info(format!("pasted {bytes} bytes")).unlogged(),
            Self::PastedToEnd(bytes) => Notice::refusal(format!(
                "pasted {bytes} bytes, up to the end of the file; the rest left out"
            )),
            Self::NothingToTakeBack => Notice::info("nothing to take back").unlogged(),
            Self::NotFound(query) => Notice::info(format!("not found: {query}")).unlogged(),
            Self::TooLarge => Notice::refusal("hex: the file is too large to show"),
            Self::Wrote(bytes) => Notice::info(format!("wrote {bytes} bytes")),
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Asks before the file at `path`, changed by another program since it was
/// read, is written over.
pub(crate) fn overwrite_question(path: &Path) -> Confirmation {
    Confirmation::destructive(
        "Overwrite the File on Disk?",
        format!(
            "Another program changed {} since it was read. Saving replaces that.",
            path.display()
        ),
        "Overwrite",
    )
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_notice_keeps_winter_s_wording_rules() {
        let every = [
            HexNotice::Copied(4),
            HexNotice::Editing(true),
            HexNotice::Failed("denied".to_string()),
            HexNotice::NeverRead,
            HexNotice::NoSuchOffset,
            HexNotice::NothingSearched,
            HexNotice::NothingToRedo,
            HexNotice::NotEditing,
            HexNotice::Pasted(4),
            HexNotice::PastedToEnd(2),
            HexNotice::NothingToTakeBack,
            HexNotice::NotFound("de ad".to_string()),
            HexNotice::TooLarge,
            HexNotice::Wrote(16),
        ];
        for notice in every.map(HexNotice::into_notice) {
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
