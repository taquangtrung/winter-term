//! Lines of a file a reader points at, to say something about: what a
//! comment to an agent is written on.

use std::ops::RangeInclusive;
use std::path::PathBuf;

// ========================================================================
// Constants
// ========================================================================

/// The window's command that writes to an agent about an [`Excerpt`].
pub const COMMENT_ON_SELECTION: &str = "comment_on_selection";

/// What a page's menu calls it.
pub const COMMENT_LABEL: &str = "Comment to an Agent\u{2026}";

// ========================================================================
// Data Structures
// ========================================================================

/// Lines of one file, as a page shows them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Excerpt {
    /// The file, by its whole path.
    pub file: PathBuf,
    /// Whether the text is lines of a diff, each led by its marker.
    pub is_diff: bool,
    /// Which lines of the file, counting from one; `None` for the whole
    /// file.
    pub lines: Option<RangeInclusive<usize>>,
    /// The lines themselves, empty for the whole file.
    pub text: String,
}
