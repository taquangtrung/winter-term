//! Reading the Darl 0.0 files Winter wrote before Darl 0.1, which writes
//! an entry's value after `=` where 0.0 wrote it after `:`, and reads 0.0
//! files no more. The change is that one sign, so an old file is brought
//! up to date by rewriting it, every comment kept.

use darl::syntax::{ENTRY_SIGN, parse};
use darl::value::{Format, Source, SourceMap, is_ident_char, is_ident_start};

// ========================================================================
// Constants
// ========================================================================

/// The sign that wrote an entry's value in Darl 0.0.
const OLD_ENTRY_SIGN: char = ':';

/// The header naming the version a file is written for, and the versions
/// it named before and names after.
const VERSION_DIRECTIVE: &str = "#:darl";
const OLD_VERSION: &str = "0.0";
const NEW_VERSION: &str = "0.1";

/// What opens and closes a multi-line string.
const MULTILINE_QUOTE: &str = "\"\"\"";

/// What opens a hole, `${name}`, closed by `}`.
const HOLE_OPEN: &str = "${";

// ========================================================================
// Functions
// ========================================================================

/// `text`, a Darl 0.0 document, written as Darl 0.1. `None` when it reads
/// as 0.1 already, or reads in neither, so a file that is wrong for any
/// other reason is left as it was, for its error to be shown.
pub(crate) fn upgrade(text: &str) -> Option<String> {
    if reads(text) {
        return None;
    }
    let upgraded = rewrite(text);
    reads(&upgraded).then_some(upgraded)
}

/// Whether `text` parses as Darl.
fn reads(text: &str) -> bool {
    let mut sources = SourceMap::new();
    let id = sources.add(Source::new("upgraded", Format::Darl, text));
    parse(id, text).is_ok()
}

/// `text` with every entry sign outside strings and comments written as
/// 0.1 writes it, and a version header naming 0.0 naming 0.1. Words are
/// read as Darl's lexer reads them, so a `:` inside a value (a time, an
/// unquoted address) is left alone.
fn rewrite(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let taken = match c {
            '#' => directive_or_comment(rest),
            '"' if rest.starts_with(MULTILINE_QUOTE) => multiline_string(rest),
            '"' => string(rest),
            'r' if is_raw_string(rest) => raw_string(rest),
            '$' if rest.starts_with(HOLE_OPEN) => hole(rest),
            '+' | '-' if rest[1..].starts_with(|c: char| c.is_ascii_digit()) => {
                rest.len() - rest[1..].trim_start_matches(is_literal_char).len()
            }
            c if c.is_ascii_digit() => rest.len() - rest.trim_start_matches(is_literal_char).len(),
            c if is_ident_start(c) => rest.len() - rest.trim_start_matches(is_ident_char).len(),
            OLD_ENTRY_SIGN => {
                if !out.ends_with(|c: char| c.is_whitespace()) {
                    out.push(' ');
                }
                out.push(ENTRY_SIGN);
                rest = &rest[1..];
                continue;
            }
            c => c.len_utf8(),
        };
        let (token, after) = rest.split_at(taken);
        match token.strip_prefix(VERSION_DIRECTIVE) {
            Some(version) if version.trim() == OLD_VERSION => {
                out.push_str(&format!("{VERSION_DIRECTIVE} {NEW_VERSION}"));
            }
            _ => out.push_str(token),
        }
        rest = after;
    }
    out
}

/// The length of the comment or directive opening `rest`: to its line's end.
fn directive_or_comment(rest: &str) -> usize {
    rest.find('\n').unwrap_or(rest.len())
}

/// The length of the one-line string opening `rest`, escapes skipped; an
/// unfinished one runs to its line's end.
fn string(rest: &str) -> usize {
    let mut chars = rest.char_indices().skip(1);
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '"' => return at + 1,
            '\n' => return at,
            _ => {}
        }
    }
    rest.len()
}

/// The length of the multi-line string opening `rest`, to its closing
/// quotes.
fn multiline_string(rest: &str) -> usize {
    let body = &rest[MULTILINE_QUOTE.len()..];
    body.find(MULTILINE_QUOTE)
        .map_or(rest.len(), |end| 2 * MULTILINE_QUOTE.len() + end)
}

/// Whether `rest` opens a raw string, `r"…"` or `r#"…"#`.
fn is_raw_string(rest: &str) -> bool {
    rest[1..].trim_start_matches('#').starts_with('"')
}

/// The length of the raw string opening `rest`, to its closing quote and
/// as many `#` as opened it.
fn raw_string(rest: &str) -> usize {
    let hashes = rest[1..].len() - rest[1..].trim_start_matches('#').len();
    let open = 1 + hashes + 1;
    let closing = format!("\"{}", "#".repeat(hashes));
    rest[open..]
        .find(&closing)
        .map_or(rest.len(), |end| open + end + closing.len())
}

/// The length of the hole opening `rest`, to its `}` outside quotes.
fn hole(rest: &str) -> usize {
    let mut is_in_quotes = false;
    let mut chars = rest.char_indices().skip(HOLE_OPEN.len());
    while let Some((at, c)) = chars.next() {
        match c {
            '}' if !is_in_quotes => return at + 1,
            '"' => is_in_quotes = !is_in_quotes,
            '\\' if is_in_quotes => {
                chars.next();
            }
            '\n' => return at,
            _ => {}
        }
    }
    rest.len()
}

/// Whether `c` may continue a literal word, as Darl's lexer reads one: it
/// takes in `:` so that an unquoted time or address stays one word.
fn is_literal_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '+' | '-' | '/' | '%')
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_an_old_file_is_written_with_its_values_after_equals() {
        let old = r##"#:darl 0.0
# A comment: kept as written.
font-size: 13 # points: too
shell: "/bin/zsh -c \"a: b\""
raw: r#"x: "y""#
note: """
  line: one
  """
bindings: [
  { command: split_down, keys: "M-S--" }
]
lsp {
  server.pyright {
    languages: ["python"]
  }
}
"##;
        let new = upgrade(old).expect("upgraded");
        assert_eq!(
            new,
            r##"#:darl 0.1
# A comment: kept as written.
font-size = 13 # points: too
shell = "/bin/zsh -c \"a: b\""
raw = r#"x: "y""#
note = """
  line: one
  """
bindings = [
  { command = split_down, keys = "M-S--" }
]
lsp {
  server.pyright {
    languages = ["python"]
  }
}
"##
        );
    }

    #[test]
    fn test_a_file_already_new_or_wrong_either_way_is_left_alone() {
        assert_eq!(upgrade("font-size = 13\n"), None);
        assert_eq!(upgrade("font-size: [\n"), None);
    }
}
