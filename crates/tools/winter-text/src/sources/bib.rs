//! Reading a BibTeX file's entries: each one's key, and the title, authors,
//! and year that tell it apart in a menu. `@string`, `@preamble`, and
//! `@comment` are no entries; a field's braces and quotes are dropped.

// ========================================================================
// Constants
// ========================================================================

/// The kinds of `@` block that are no entry.
const NOT_ENTRIES: [&str; 3] = ["string", "preamble", "comment"];

// ========================================================================
// Data Structures
// ========================================================================

/// One entry of a BibTeX file.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Entry {
    pub(crate) author: Option<String>,
    pub(crate) key: String,
    pub(crate) title: Option<String>,
    pub(crate) year: Option<String>,
}

// ========================================================================
// Functions
// ========================================================================

/// The entries of the BibTeX `text`, in the order it has them.
pub(crate) fn entries(text: &str) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        rest = &rest[at + 1..];
        let Some(open) = rest.find(['{', '(']) else {
            break;
        };
        let kind = rest[..open].trim().to_ascii_lowercase();
        let body_start = open + 1;
        let body_end = closing(&rest[body_start..]).map_or(rest.len(), |end| body_start + end);
        let body = &rest[body_start..body_end];
        rest = &rest[body_end..];
        if kind.is_empty()
            || !kind.chars().all(|c| c.is_ascii_alphabetic())
            || NOT_ENTRIES.contains(&kind.as_str())
        {
            continue;
        }
        let (key, fields) = body.split_once(',').unwrap_or((body, ""));
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        let mut entry = Entry {
            key: key.to_string(),
            ..Entry::default()
        };
        for (name, value) in fields_of(fields) {
            match name.as_str() {
                "author" => entry.author = Some(value),
                "title" => entry.title = Some(value),
                "year" => entry.year = Some(value),
                _ => {}
            }
        }
        found.push(entry);
    }
    found
}

/// Where the block `text` is the inside of closes: the byte of the brace
/// that balances the one before it; `None` when none does.
fn closing(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in text.char_indices() {
        match c {
            '{' | '(' => depth += 1,
            '}' | ')' if depth == 0 => return Some(at),
            '}' | ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The fields of an entry's `text` after its key, each its lowercase name
/// and its value, braces, quotes, and runs of spaces dropped.
fn fields_of(text: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let mut rest = text;
    while let Some(equals) = rest.find('=') {
        let name = rest[..equals]
            .trim()
            .trim_start_matches(',')
            .trim()
            .to_ascii_lowercase();
        let after = rest[equals + 1..].trim_start();
        let (value, used) = value_of(after);
        rest = &after[used..];
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if !name.is_empty() {
            fields.push((name, value));
        }
    }
    fields
}

/// The value `text` starts with, braced, quoted, or bare up to the next
/// comma, without its delimiters, and how many bytes it took.
fn value_of(text: &str) -> (String, usize) {
    let mut value = String::new();
    let mut depth = 0usize;
    let mut quoted = false;
    for (at, c) in text.char_indices() {
        match c {
            '{' => {
                depth += 1;
                continue;
            }
            '}' if depth > 0 => {
                depth -= 1;
                continue;
            }
            '"' if depth == 0 => {
                quoted = !quoted;
                continue;
            }
            ',' if depth == 0 && !quoted => return (value.trim().to_string(), at + 1),
            _ => {}
        }
        value.push(c);
    }
    (value.trim().to_string(), text.len())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_entries_are_read_with_their_keys_titles_authors_and_years() {
        let text = r#"
@string{jacm = "Journal of the ACM"}
@Article{smith-2020:x,
  title  = {A {Study} of
            Things},
  author = "Smith, Jane and Doe, John",
  year   = 2020,
  journal = jacm
}
% a remark
@comment{not an entry}
@inproceedings(lee21, title={Short})
"#;
        let found = entries(text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].key, "smith-2020:x");
        assert_eq!(found[0].title.as_deref(), Some("A Study of Things"));
        assert_eq!(
            found[0].author.as_deref(),
            Some("Smith, Jane and Doe, John")
        );
        assert_eq!(found[0].year.as_deref(), Some("2020"));
        assert_eq!(found[1].key, "lee21");
        assert_eq!(found[1].title.as_deref(), Some("Short"));
    }
}
