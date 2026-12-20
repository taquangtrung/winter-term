//! What the preview tells the user, kept typed until the window takes it, so
//! the wording is decided in one `match`.

use winter_model::editor::Notice;

// ========================================================================
// Data Structures
// ========================================================================

/// What the Markdown preview says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PreviewNotice {
    /// Following the source was turned on (`true`) or off.
    Following(bool),
    /// A search found no match, by the query.
    NoMatch(String),
    /// A link names no file beside this one.
    NoSuchFile(String),
}

// ========================================================================
// PreviewNotice
// ========================================================================

impl PreviewNotice {
    /// The notice the status bar shows.
    pub(crate) fn into_notice(self) -> Notice {
        match self {
            Self::Following(on) => {
                let state = if on { "on" } else { "off" };
                Notice::info(format!("following the source {state}")).unlogged()
            }
            Self::NoMatch(query) => Notice::info(format!("no match for {query}")).unlogged(),
            Self::NoSuchFile(local) => Notice::warning(format!("no such file: {local}")),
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
        let every = [
            PreviewNotice::Following(true),
            PreviewNotice::NoMatch("x".to_string()),
            PreviewNotice::NoSuchFile("b.md".to_string()),
        ];
        for notice in every.map(PreviewNotice::into_notice) {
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
