//! An extension's completion back-end, named by its full id in a
//! language's back-ends (`example.markers`): asked with the cursor's line
//! and column, as the extension API has it, its answer put in Cherry's
//! terms.

use std::fmt;
use std::path::PathBuf;

use cherry::{CompletionAnswer, CompletionItem, CompletionProvider, CompletionRequest};
use winter_ext_api::{Completer, CompletionRequest as Asked};

use super::paths::line_start;

// ========================================================================
// Data Structures
// ========================================================================

/// An extension's back-end, as the window hands it to the editor: its full
/// id, and what answers it.
#[derive(Clone)]
pub struct ExtensionCompleter {
    /// What answers it, kept by the extensions for as long as Winter runs.
    pub complete: &'static Completer,
    /// Its full id, `extension.name`.
    pub id: String,
}

/// One document's provider over an extension's back-end.
pub(super) struct Extension {
    pub(super) completer: ExtensionCompleter,
    pub(super) language: String,
    pub(super) path: PathBuf,
}

// ========================================================================
// ExtensionCompleter
// ========================================================================

impl fmt::Debug for ExtensionCompleter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExtensionCompleter")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Two are the same back-end when their ids are: an extension's answers
/// stay its own for as long as Winter runs.
impl PartialEq for ExtensionCompleter {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for ExtensionCompleter {}

// ========================================================================
// Extension
// ========================================================================

impl fmt::Debug for Extension {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Extension")
            .field("id", &self.completer.id)
            .finish_non_exhaustive()
    }
}

impl CompletionProvider for Extension {
    fn complete(&self, request: &CompletionRequest<'_>) -> CompletionAnswer {
        let none = CompletionAnswer::Items(Vec::new());
        let (Some(start), Some(position)) = (
            line_start(request),
            request.document.char_to_position(request.offset),
        ) else {
            return none;
        };
        let line = request
            .document
            .line_text(position.line)
            .unwrap_or_default();
        let column = utf16_len(line.chars().take(position.column));
        let row = u32::try_from(position.line).unwrap_or(u32::MAX);
        let asked = Asked::new(&self.path, &self.language, &line, (row, column));
        let Some(offered) = (self.completer.complete)(&asked) else {
            return none;
        };
        let items = offered
            .items
            .into_iter()
            .map(|item| {
                let found = CompletionItem::new(item.insert).with_label(item.label);
                match item.detail {
                    Some(detail) => found.with_detail(detail),
                    None => found,
                }
            })
            .collect();
        CompletionAnswer::Replacing {
            items,
            start: start + chars_before(&line, offered.start),
        }
    }

    fn source(&self) -> Option<&str> {
        Some(&self.completer.id)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// How many UTF-16 units `chars` take, as the extension API counts columns.
fn utf16_len(chars: impl Iterator<Item = char>) -> u32 {
    let units: usize = chars.map(char::len_utf16).sum();
    u32::try_from(units).unwrap_or(u32::MAX)
}

/// How many chars of `line` come before its UTF-16 column `column`.
fn chars_before(line: &str, column: u32) -> usize {
    let mut units = 0;
    line.chars()
        .take_while(|c| {
            units += c.len_utf16() as u32;
            units <= column
        })
        .count()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_columns_count_utf16_units_as_the_extension_api_does() {
        assert_eq!(utf16_len("a😀b".chars()), 4);
        assert_eq!(chars_before("a😀b", 3), 2, "past the emoji's two units");
        assert_eq!(chars_before("a😀b", 1), 1);
    }
}
