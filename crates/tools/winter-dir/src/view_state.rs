//! How a Dir tab is set to show its listing, as the session keeps it across
//! restarts: a few words, such as `details sizes sort:size`.

use super::listing::SortKey;

// ========================================================================
// Constants
// ========================================================================

/// The word for the details columns shown.
const DETAILS: &str = "details";

/// The word for hidden entries shown.
const HIDDEN: &str = "hidden";

/// The word for directory sizes shown.
const SIZES: &str = "sizes";

/// What comes before the sort key's word.
const SORT_PREFIX: &str = "sort:";

// ========================================================================
// Data Structures
// ========================================================================

/// The settings of a listing that a restart keeps.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct ViewState {
    pub(super) show_details: bool,
    pub(super) show_hidden: bool,
    pub(super) show_sizes: bool,
    pub(super) sort: SortKey,
}

// ========================================================================
// ViewState
// ========================================================================

impl ViewState {
    /// The words for these settings, or `None` while each is its default.
    pub(super) fn to_words(self) -> Option<String> {
        let sort = match self.sort {
            SortKey::Modified => Some("modified"),
            SortKey::Name => None,
            SortKey::Size => Some("size"),
        };
        let words: Vec<String> = [
            self.show_details.then(|| DETAILS.to_string()),
            self.show_hidden.then(|| HIDDEN.to_string()),
            self.show_sizes.then(|| SIZES.to_string()),
            sort.map(|key| format!("{SORT_PREFIX}{key}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!words.is_empty()).then(|| words.join(" "))
    }

    /// The settings `words` name; a word not known is left out, so a session
    /// a later Winter wrote still restores what this one knows.
    pub(super) fn from_words(words: &str) -> Self {
        let mut state = Self::default();
        for word in words.split_whitespace() {
            match word {
                DETAILS => state.show_details = true,
                HIDDEN => state.show_hidden = true,
                SIZES => state.show_sizes = true,
                _ => match word.strip_prefix(SORT_PREFIX) {
                    Some("modified") => state.sort = SortKey::Modified,
                    Some("size") => state.sort = SortKey::Size,
                    _ => {}
                },
            }
        }
        state
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_every_setting_comes_back_as_it_was_written() {
        let state = ViewState {
            show_details: true,
            show_hidden: true,
            show_sizes: true,
            sort: SortKey::Modified,
        };
        let words = state.to_words().expect("not the defaults");
        assert_eq!(ViewState::from_words(&words), state);
        let by_size = ViewState {
            sort: SortKey::Size,
            ..ViewState::default()
        };
        assert_eq!(
            ViewState::from_words(&by_size.to_words().expect("sorted")),
            by_size
        );
    }

    #[test]
    fn test_the_defaults_write_nothing_and_unknown_words_are_skipped() {
        assert_eq!(ViewState::default().to_words(), None);
        assert_eq!(
            ViewState::from_words("columns:wide sizes sort:color"),
            ViewState {
                show_sizes: true,
                ..ViewState::default()
            }
        );
    }
}
