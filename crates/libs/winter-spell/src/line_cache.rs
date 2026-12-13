//! Checking a document again as it changes without checking again what
//! did not: the words spelled wrong on each line of its prose, kept from
//! one check to the next.
//!
//! What is prose is still read from the whole document each time, since a
//! code fence or an environment opened above a line decides what the line
//! is. A line's words depend only on its prose and on whether a sentence is
//! open where it starts (a capitalized word mid-sentence is taken for a
//! name), so a line seen before with both the same is not tokenized or
//! looked up again.

use std::collections::HashMap;

use super::dictionary::Dictionary;
use super::extract::{Prose, extract_prose_text};
use super::tokenizer::{WordToken, sentence_starts_after};

// ========================================================================
// Data Structures
// ========================================================================

/// The words spelled wrong on each line of prose a document held when last
/// checked, by the line. Only the lines of the last check are kept.
#[derive(Debug, Default)]
pub struct LineCache {
    /// The dictionary's generation the words were looked up in.
    generation: Option<u64>,
    /// Each line's words spelled wrong, their offsets into the line.
    lines: HashMap<LineKey, Vec<WordToken>>,
}

/// What a line's words depend on.
#[derive(Debug, Eq, Hash, PartialEq)]
struct LineKey {
    /// Whether a sentence is open where the line starts.
    starts_sentence: bool,
    /// The line's prose.
    text: String,
}

// ========================================================================
// LineCache
// ========================================================================

impl LineCache {
    /// A cache holding nothing yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// How many lines it holds, for a test to see what it keeps.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether it holds no line.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

// ========================================================================
// Dictionary
// ========================================================================

impl Dictionary {
    /// [`Dictionary::misspellings_in`], each line of prose seen in the last
    /// check taken from `cache` rather than checked again. `generation`
    /// names this dictionary's words: a cache filled under another is
    /// emptied first, since a word added since may make a line right.
    pub fn misspellings_in_cached(
        &self,
        text: &str,
        prose: Prose,
        generation: u64,
        cache: &mut LineCache,
    ) -> Vec<WordToken> {
        if cache.generation != Some(generation) {
            cache.lines.clear();
            cache.generation = Some(generation);
        }
        let extracted = extract_prose_text(text, prose);
        let mut before = std::mem::take(&mut cache.lines);
        let mut found = Vec::new();
        let mut line_start = 0;
        let mut starts_sentence = true;
        for line in extracted.text().split('\n') {
            let key = LineKey {
                starts_sentence,
                text: line.to_string(),
            };
            let words = match before.remove(&key) {
                Some(words) => words,
                // A line repeated in this check is checked once.
                None => match cache.lines.get(&key) {
                    Some(words) => words.clone(),
                    None => self.misspellings_from(line, starts_sentence),
                },
            };
            found.extend(words.iter().map(|word| {
                let original =
                    extracted.original_range(line_start + word.start..line_start + word.end);
                WordToken {
                    end: original.end,
                    start: original.start,
                    word: word.word.clone(),
                }
            }));
            cache.lines.insert(key, words);
            starts_sentence = sentence_starts_after(line, starts_sentence);
            line_start += line.len() + 1;
        }
        found
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictionary::DictionaryId;

    /// Documents of each kind, then each edited a step at a time, as typing
    /// would: a word fixed, a fence or environment opened above prose, a
    /// sentence ended so the capitalized word after it is checked.
    const EDITS: [(Prose, &[&str]); 3] = [
        (
            Prose::Markdown,
            &[
                "Teh first line.\nSecond wrold here\n\nMore txet.",
                "The first line.\nSecond wrold here\n\nMore txet.",
                "The first line.\n```\nSecond wrold here\n\nMore txet.",
                "The first line.\n```\nSecond wrold here\n```\nMore txet.",
                "The first line.\nSecond wrold here\nMore txet.\nMore txet.",
            ],
        ),
        (
            Prose::Latex,
            &[
                "Some tetx.\n\\begin{verbatim}\nwrold\n\\end{verbatim}\nAfter it",
                "Some tetx.\n\nwrold\n\\end{verbatim}\nAfter it",
                "Some tetx. \\emph{wrold}\nAfter it",
            ],
        ),
        (
            Prose::PlainText,
            &[
                "the line ends here\nZorblat starts the next",
                "the line ends here.\nZorblat starts the next",
                "the line ends here\n\n\nZorblat after blank lines",
                "the line ends here.\n\n\nZorblat after blank lines",
            ],
        ),
    ];

    #[test]
    fn test_a_cached_check_finds_what_a_whole_check_does_edit_after_edit() {
        let dictionary = Dictionary::bundled(DictionaryId::EnUs);
        for (prose, versions) in EDITS {
            let mut cache = LineCache::new();
            for text in versions {
                assert_eq!(
                    dictionary.misspellings_in_cached(text, prose, 0, &mut cache),
                    dictionary.misspellings_in(text, prose),
                    "{prose:?}: {text:?}"
                );
            }
        }
    }

    #[test]
    fn test_only_the_last_check_s_lines_are_kept_and_a_new_word_list_empties_it() {
        let mut dictionary = Dictionary::bundled(DictionaryId::EnUs);
        let mut cache = LineCache::new();
        dictionary.misspellings_in_cached("one wrold\ntwo\nthree", Prose::PlainText, 0, &mut cache);
        dictionary.misspellings_in_cached("one wrold\ntwo", Prose::PlainText, 0, &mut cache);
        assert_eq!(cache.len(), 2, "the line gone is dropped");
        dictionary.add_word("wrold");
        let found =
            dictionary.misspellings_in_cached("one wrold\ntwo", Prose::PlainText, 1, &mut cache);
        assert!(
            found.is_empty(),
            "a word added since is spelled right: {found:?}"
        );
    }
}
