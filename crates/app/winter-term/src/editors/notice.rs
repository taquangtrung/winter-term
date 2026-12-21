//! What Winter's own pages tell the user, kept typed until the window takes
//! it: one enum per page, each turned into a misty [`Notice`] only in the
//! page's `take_notice`, and what a page asks before an action, as a misty
//! [`Confirmation`], so the wording and severity are decided here and tests
//! compare variants rather than sentences.
//!
//! What the system or a program said (an error reading a file, a build's
//! end) travels as a variant's data.

use winter_model::editor::{Confirmation, Notice};
use winter_model::notice::SearchMiss;

// ========================================================================
// Data Structures
// ========================================================================

/// What an extension's view says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ExtensionViewNotice {
    /// The extension panicked and was stopped, by its name.
    Stopped(String),
}

/// What the Extensions page asks before an action.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(not(feature = "wasm-extensions"), allow(dead_code))]
pub(crate) enum ExtensionsConfirmation {
    /// Removing the extension with this id, and what it was granted.
    Remove(String),
}

/// What the Extensions page says.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(not(feature = "wasm-extensions"), allow(dead_code))]
pub(crate) enum ExtensionsNotice {
    /// A change went through, as it reported itself; it takes effect after
    /// a restart.
    Changed(String),
    /// Reading or changing what is installed failed, with why.
    Failed(String),
}

/// What the Keys page says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum KeysNotice {
    /// The binding is already the built-in one.
    AlreadyBuiltIn,
    /// Vim's motions are built in and cannot be rebound.
    BuiltIn,
    /// A key capture ended with no keys pressed.
    NoKeysPressed,
    /// The command runs only in an editor of this kind.
    RunsIn(String),
}

/// What a saved list says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ListNotice {
    /// The line under the cursor names no place on this machine.
    NoPath,
    /// A search over the lines that moved nowhere.
    Search(SearchMiss),
}

// ========================================================================
// ExtensionViewNotice
// ========================================================================

impl ExtensionViewNotice {
    /// The notice the status bar shows.
    pub(crate) fn into_notice(self) -> Notice {
        match self {
            Self::Stopped(extension) => Notice::error(super::extension::failure(&extension)),
        }
    }
}

// ========================================================================
// ExtensionsConfirmation
// ========================================================================

#[cfg_attr(not(feature = "wasm-extensions"), allow(dead_code))]
impl ExtensionsConfirmation {
    /// The question the window asks: the one place its wording is decided.
    pub(crate) fn to_confirmation(&self) -> Confirmation {
        match self {
            Self::Remove(id) => Confirmation::destructive(
                "Remove Extension?",
                format!("{id} is removed, and what it was granted is forgotten."),
                "Remove",
            ),
        }
    }
}

// ========================================================================
// ExtensionsNotice
// ========================================================================

#[cfg_attr(not(feature = "wasm-extensions"), allow(dead_code))]
impl ExtensionsNotice {
    /// The notice the status bar shows.
    pub(crate) fn into_notice(self) -> Notice {
        match self {
            Self::Changed(said) => {
                Notice::info(format!("{said}: restart Winter for it to take effect"))
            }
            Self::Failed(why) => Notice::error(why),
        }
    }
}

// ========================================================================
// KeysNotice
// ========================================================================

impl KeysNotice {
    /// The notice the status bar shows.
    pub(crate) fn into_notice(self) -> Notice {
        match self {
            Self::AlreadyBuiltIn => Notice::info("already the built-in binding"),
            Self::BuiltIn => Notice::info(super::keys::BUILT_IN),
            Self::NoKeysPressed => Notice::info("no keys pressed, so the binding is unchanged"),
            Self::RunsIn(editor) => Notice::info(format!("runs in a {editor} tab")),
        }
    }
}

// ========================================================================
// ListNotice
// ========================================================================

impl ListNotice {
    /// The notice the status bar shows.
    pub(crate) fn into_notice(self) -> Notice {
        match self {
            Self::NoPath => Notice::refusal("no path on this line"),
            Self::Search(miss) => miss.into_notice(),
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// Every page's notices, so a wording rule is checked against them all.
    fn every_notice() -> Vec<Notice> {
        let keys = [
            KeysNotice::AlreadyBuiltIn,
            KeysNotice::BuiltIn,
            KeysNotice::NoKeysPressed,
            KeysNotice::RunsIn("text editor".to_string()),
        ];
        let mut every: Vec<Notice> = Vec::new();
        every.extend(keys.into_iter().map(KeysNotice::into_notice));
        every.push(ExtensionViewNotice::Stopped("docker".to_string()).into_notice());
        every.push(ExtensionsNotice::Changed("installed docker".to_string()).into_notice());
        every.push(ListNotice::NoPath.into_notice());
        every
    }

    #[test]
    fn test_every_notice_keeps_winter_s_wording_rules() {
        for notice in every_notice() {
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
