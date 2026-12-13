//! Winter spelling: checks English prose against a bundled Hunspell
//! dictionary, suggests corrections, and keeps the user's own word list.
//!
//! The dictionaries are compiled in, so nothing is read at runtime but the
//! user's and the projects' word lists. Text offsets are byte offsets into
//! the text given.
//!
//! - `affix`: the prefix and suffix rules of a Hunspell `.aff` file
//! - `dictionary`: bundled dictionaries and word checks
//! - `extract`: the prose of LaTeX, BibTeX, Markdown, and code comments
//! - `line_cache`: each line's findings kept, so a check skips lines unchanged
//! - `suggest`: corrections by edit distance and compound splits
//! - `tokenizer`: prose to the words worth checking
//! - `user_words`: the user's word list file
//! - [`shared`]: the one dictionary every editor checks against, with the
//!   user's, each project's, and this session's words over it

#![forbid(unsafe_code)]
#![deny(missing_docs)]

// Checking
mod affix;
mod dictionary;
mod extract;
mod line_cache;
mod suggest;
mod tokenizer;

// Persistence
pub mod shared;
mod user_words;

pub use dictionary::{DICTIONARY_LICENSE, Dictionary, DictionaryId, UnknownDictionaryId};
pub use extract::{Prose, Segment, extract_prose, prose_for_extension};
pub use line_cache::LineCache;
pub use suggest::DEFAULT_SUGGESTION_LIMIT;
pub use tokenizer::{
    MAX_UNCHECKED_ACRONYM_LENGTH, MIN_CHECKABLE_WORD_LENGTH, WordToken, should_check_token,
    tokenize,
};
pub use user_words::{UserWords, default_user_words_path};
