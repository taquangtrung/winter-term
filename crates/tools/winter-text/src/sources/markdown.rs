//! The `markdown` back-end: a link's target, inside `[text](…)`, as the
//! Markdown grammar scopes it: the files beside the document, or, after a
//! `#`, the anchors of the document's own headings.

use std::path::PathBuf;

use cherry::{
    CompletionAnswer, CompletionItem, CompletionKind, CompletionProvider, CompletionRequest,
};

use super::paths;

// ========================================================================
// Constants
// ========================================================================

/// The scope a link's target is within, its own scope, and that of the
/// `(` it opens with, after which nothing is typed yet.
const LINK: &str = "meta.link.inline";
const TARGET: &str = "markup.underline.link";
const OPENS: &str = "punctuation.definition.metadata";

/// What a heading's anchor is written after.
const ANCHOR: char = '#';

/// What asks for completion at once: a target's start, a folder's end, and
/// an anchor's start.
const TRIGGERS: [char; 3] = ['(', '/', ANCHOR];

/// What fences a block of code, whose lines are no headings.
const FENCES: [&str; 2] = ["```", "~~~"];

// ========================================================================
// Data Structures
// ========================================================================

/// The `markdown` back-end of a document in `folder`.
#[derive(Debug)]
pub(crate) struct Markdown {
    pub(crate) folder: PathBuf,
}

// ========================================================================
// Markdown
// ========================================================================

impl CompletionProvider for Markdown {
    fn complete(&self, request: &CompletionRequest<'_>) -> CompletionAnswer {
        let none = CompletionAnswer::Items(Vec::new());
        let Some(token) = request.token else {
            return none;
        };
        let names = |wanted: &str, scope: &str| {
            scope
                .strip_prefix(wanted)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        };
        if !token.scopes.iter().any(|scope| names(LINK, scope)) {
            return none;
        }
        let innermost = token.scopes.first().map(String::as_str).unwrap_or_default();
        let start = match () {
            _ if names(TARGET, innermost) => token.range.start,
            _ if names(OPENS, innermost) => request.offset,
            _ => return none,
        };
        let typed = request.document.slice(start..request.offset);
        if let Some(anchor) = typed.strip_prefix(ANCHOR) {
            let text = request.document.slice(0..request.document.len_chars());
            let items = anchors(&text)
                .into_iter()
                .filter(|slug| slug.starts_with(anchor) && slug != anchor)
                .map(|slug| CompletionItem::new(slug).with_kind(CompletionKind::Constant))
                .collect();
            return CompletionAnswer::Replacing {
                items,
                start: start + 1,
            };
        }
        match paths::entries(&self.folder, &typed) {
            Some((name, items)) => CompletionAnswer::Replacing {
                items,
                start: request.offset - name.chars().count(),
            },
            None => none,
        }
    }

    fn source(&self) -> Option<&str> {
        Some("markdown")
    }

    fn trigger_characters(&self) -> &[char] {
        &TRIGGERS
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The anchors of the headings of the Markdown `text`, as GitHub makes
/// them: lowercase, spaces as `-`, other marks dropped; a repeated one
/// numbered after the first (`-1`, `-2`). Headings in fenced code are none.
fn anchors(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if FENCES.iter().any(|fence| trimmed.starts_with(fence)) {
            fenced = !fenced;
            continue;
        }
        let Some(title) = trimmed.strip_prefix('#').filter(|_| !fenced) else {
            continue;
        };
        let title = title.trim_start_matches('#');
        if !title.starts_with(' ') {
            continue;
        }
        let slug: String = title
            .trim()
            .to_lowercase()
            .chars()
            .filter_map(|c| match c {
                ' ' => Some('-'),
                c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
                _ => None,
            })
            .collect();
        let repeats = found
            .iter()
            .filter(|seen| {
                **seen == slug
                    || seen.strip_prefix(&slug).is_some_and(|rest| {
                        rest.starts_with('-') && rest[1..].parse::<u32>().is_ok()
                    })
            })
            .count();
        found.push(match repeats {
            0 => slug,
            n => format!("{slug}-{n}"),
        });
    }
    found
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_headings_anchor_as_github_makes_them_outside_fenced_code() {
        let text = "# Getting Started\n## Keys & Mouse\n```\n# not a heading\n```\n## Keys & Mouse\n#hashtag\n";
        assert_eq!(
            anchors(text),
            ["getting-started", "keys--mouse", "keys--mouse-1"]
        );
    }
}
