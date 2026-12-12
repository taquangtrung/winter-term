//! An HTML fragment as Markdown, for an HTML block drawn as text: its
//! headings, paragraphs, lists, tables, quotes, code, links, and emphasis,
//! with scripts and styles left out. Read with html5ever's tokenizer, so
//! markup that is not well formed still gives its text.

use std::cell::RefCell;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

// ========================================================================
// Constants
// ========================================================================

/// The elements left out with all they hold: what would run, what styles,
/// and what a page shows only in other places.
const SKIPPED: [&str; 5] = ["noscript", "script", "style", "template", "title"];

/// The elements that stand as blocks of their own, as a paragraph does.
const BLOCKS: [&str; 17] = [
    "address",
    "article",
    "aside",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "header",
    "main",
    "nav",
    "p",
    "section",
    "summary",
];

/// What Markdown gives a meaning to, escaped wherever text holds it.
const SPECIAL: &str = "\\`*_[]<>#|~";

/// What Markdown gives a meaning to only at the start of a line.
const SPECIAL_AT_START: &str = "-+";

/// The marker of an item of a list that is not numbered.
const BULLET: &str = "- ";

/// The fence around preformatted text.
const FENCE: &str = "```";

/// Where a line break (`<br>`) falls in the block being read, written as a
/// hard break when the block ends.
const BREAK: char = '\u{2028}';

// ========================================================================
// Data Structures
// ========================================================================

/// Hears the tokenizer's tokens and writes them as Markdown.
#[derive(Default)]
struct Sink {
    writer: RefCell<Writer>,
}

/// The Markdown written so far, and where in the fragment it is.
#[derive(Default)]
struct Writer {
    /// The inline code spans being read, where nothing is escaped.
    code: usize,
    /// The level of the heading being read.
    heading: Option<usize>,
    /// The targets of the links being read, `None` for one without.
    links: Vec<Option<String>>,
    /// The inline Markdown of the block being read.
    line: String,
    /// The lists being read, the innermost last.
    lists: Vec<List>,
    /// The marker the next line opens with, the first of a list item.
    marker: Option<String>,
    /// The Markdown of the blocks read.
    out: String,
    /// The text of the preformatted block being read.
    pre: Option<String>,
    /// The quotes being read.
    quotes: usize,
    /// The skipped elements being read.
    skipping: usize,
    /// The table being read.
    table: Option<Table>,
}

/// A list being read.
struct List {
    /// The next item's number, when the list is numbered.
    number: Option<u32>,
    /// The width of its items' marker, which their later lines indent by.
    width: usize,
}

/// A table being read: its rows, and the cell being read.
#[derive(Default)]
struct Table {
    cell: Option<String>,
    rows: Vec<Vec<String>>,
}

// ========================================================================
// Sink Implementations
// ========================================================================

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _line_number: u64) -> TokenSinkResult<()> {
        let mut writer = self.writer.borrow_mut();
        match token {
            Token::TagToken(tag) => return writer.tag(&tag),
            Token::CharacterTokens(text) => writer.text(&text),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

// ========================================================================
// Writer Implementations
// ========================================================================

impl Writer {
    /// Takes in `tag`, and tells the tokenizer how to read what follows a
    /// skipped one whose content is not markup.
    fn tag(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let name = &*tag.name;
        let start = tag.kind == TagKind::StartTag;
        if SKIPPED.contains(&name) {
            return self.skip(name, start && !tag.self_closing);
        }
        if self.skipping > 0 {
            return TokenSinkResult::Continue;
        }
        if self.pre.is_some() {
            match (name, start) {
                ("pre", false) => self.end_pre(),
                ("br", true) => {
                    if let Some(pre) = &mut self.pre {
                        pre.push('\n');
                    }
                }
                _ => {}
            }
            return TokenSinkResult::Continue;
        }
        match start {
            true => self.open(tag),
            false => self.close(name),
        }
        TokenSinkResult::Continue
    }

    /// Steps into or out of the skipped element `name`, reading what a
    /// script, a style, or a title holds as text rather than markup.
    fn skip(&mut self, name: &str, start: bool) -> TokenSinkResult<()> {
        if !start {
            self.skipping = self.skipping.saturating_sub(1);
            return TokenSinkResult::Continue;
        }
        self.skipping += 1;
        match name {
            "script" => TokenSinkResult::RawData(RawKind::ScriptData),
            "style" => TokenSinkResult::RawData(RawKind::Rawtext),
            "title" => TokenSinkResult::RawData(RawKind::Rcdata),
            _ => TokenSinkResult::Continue,
        }
    }

    /// Takes in the start tag `tag`.
    fn open(&mut self, tag: &Tag) {
        let name = &*tag.name;
        if let Some(level) = heading_level(name) {
            self.end_block();
            self.heading = Some(level);
            return;
        }
        if BLOCKS.contains(&name) {
            self.end_block();
            return;
        }
        match name {
            "a" => {
                let href = attribute(tag, "href").filter(|href| !href.is_empty());
                if href.is_some() {
                    self.push("[");
                }
                self.links.push(href);
            }
            "b" | "strong" => self.push("**"),
            "blockquote" => {
                self.end_block();
                self.quotes += 1;
            }
            "br" => self.push(&BREAK.to_string()),
            "code" | "kbd" | "samp" => {
                self.code += 1;
                self.push("`");
            }
            "del" | "s" | "strike" => self.push("~~"),
            "em" | "i" => self.push("*"),
            "hr" => {
                self.end_block();
                self.write_line("---");
                self.blank();
            }
            "img" => {
                let alt = attribute(tag, "alt").unwrap_or_default();
                match attribute(tag, "src") {
                    Some(src) => self.push(&format!("![{}]({src})", escaped(&alt))),
                    None => self.text(&alt),
                }
            }
            "li" => {
                self.end_block();
                if self.lists.is_empty() {
                    self.lists.push(List::new(false));
                }
                self.marker = self.lists.last_mut().map(List::next_marker);
            }
            "ol" | "ul" => {
                self.end_block();
                self.lists.push(List::new(name == "ol"));
            }
            "pre" => {
                self.end_block();
                self.pre = Some(String::new());
            }
            "table" => {
                self.end_block();
                self.table = Some(Table::default());
            }
            "td" | "th" => {
                if let Some(table) = &mut self.table {
                    table.cell = Some(String::new());
                }
            }
            "tr" => {
                if let Some(table) = &mut self.table {
                    table.rows.push(Vec::new());
                }
            }
            _ => {}
        }
    }

    /// Takes in the end tag of `name`.
    fn close(&mut self, name: &str) {
        if heading_level(name).is_some() || BLOCKS.contains(&name) {
            self.end_block();
            if self.lists.is_empty() {
                self.blank();
            }
            return;
        }
        match name {
            "a" => {
                if let Some(Some(href)) = self.links.pop() {
                    self.push(&format!("]({href})"));
                }
            }
            "b" | "strong" => self.push("**"),
            "blockquote" => {
                self.end_block();
                self.drop_blank();
                self.quotes = self.quotes.saturating_sub(1);
                self.blank();
            }
            "code" | "kbd" | "samp" => {
                self.code = self.code.saturating_sub(1);
                self.push("`");
            }
            "del" | "s" | "strike" => self.push("~~"),
            "em" | "i" => self.push("*"),
            "li" => self.end_block(),
            "ol" | "ul" => {
                self.end_block();
                self.lists.pop();
                if self.lists.is_empty() {
                    self.blank();
                }
            }
            "table" => self.end_table(),
            "td" | "th" => {
                if let Some(table) = &mut self.table
                    && let Some(cell) = table.cell.take()
                {
                    match table.rows.last_mut() {
                        Some(row) => row.push(cell.trim().to_string()),
                        None => table.rows.push(vec![cell.trim().to_string()]),
                    }
                }
            }
            _ => {}
        }
    }

    /// Takes in `text`: as it is in preformatted text, its runs of white
    /// space made one space elsewhere, and what Markdown would read as
    /// markup escaped.
    fn text(&mut self, text: &str) {
        if self.skipping > 0 {
            return;
        }
        if let Some(pre) = &mut self.pre {
            pre.push_str(text);
            return;
        }
        let in_code = self.code > 0;
        let target = self.target();
        for c in text.chars() {
            if c.is_whitespace() {
                if !target.is_empty() && !target.ends_with([' ', BREAK]) {
                    target.push(' ');
                }
                continue;
            }
            let at_start = target.is_empty() || target.ends_with(BREAK);
            let special = SPECIAL.contains(c) || (at_start && SPECIAL_AT_START.contains(c));
            if special && !in_code {
                target.push('\\');
            }
            target.push(c);
        }
    }

    /// Adds `markdown` to the block or cell being read, as it is; a line
    /// break in a cell is a space.
    fn push(&mut self, markdown: &str) {
        let in_cell = self.in_cell();
        let target = self.target();
        match in_cell {
            true => target.push_str(&markdown.replace(BREAK, " ")),
            false => target.push_str(markdown),
        }
    }

    /// Whether a table cell is being read.
    fn in_cell(&self) -> bool {
        self.table
            .as_ref()
            .is_some_and(|table| table.cell.is_some())
    }

    /// Where inline text goes: the cell being read, or the block.
    fn target(&mut self) -> &mut String {
        match self.table.as_mut().and_then(|table| table.cell.as_mut()) {
            Some(cell) => cell,
            None => &mut self.line,
        }
    }

    /// Writes the block being read out, its lines under the quotes and
    /// lists it is in, the first with its heading or list marker, each but
    /// the last ending in a hard break.
    fn end_block(&mut self) {
        let line = std::mem::take(&mut self.line);
        let heading = self.heading.take();
        let lines: Vec<&str> = line
            .split(BREAK)
            .map(str::trim)
            .skip_while(|line| line.is_empty())
            .collect();
        let Some(last) = lines.iter().rposition(|line| !line.is_empty()) else {
            return;
        };
        let first = match heading {
            Some(level) => format!("{} ", "#".repeat(level)),
            None => String::new(),
        };
        for (index, line) in lines[..=last].iter().enumerate() {
            let lead = if index == 0 { first.as_str() } else { "" };
            let hard_break = if index < last { "\\" } else { "" };
            self.write_line(&format!("{lead}{line}{hard_break}"));
        }
    }

    /// Writes the preformatted block read, fenced.
    fn end_pre(&mut self) {
        let Some(pre) = self.pre.take() else {
            return;
        };
        let pre = pre.strip_prefix('\n').unwrap_or(&pre).trim_end();
        self.write_line(FENCE);
        for line in pre.lines() {
            self.write_line(line);
        }
        self.write_line(FENCE);
        if self.lists.is_empty() {
            self.blank();
        }
    }

    /// Writes the table read as a pipe table, its first row the header.
    fn end_table(&mut self) {
        let Some(table) = self.table.take() else {
            return;
        };
        self.end_block();
        let rows: Vec<Vec<String>> = table
            .rows
            .into_iter()
            .filter(|row| !row.is_empty())
            .collect();
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        for (index, row) in rows.iter().enumerate() {
            let cells: Vec<&str> = (0..columns)
                .map(|column| row.get(column).map_or("", String::as_str))
                .collect();
            self.write_line(&format!("| {} |", cells.join(" | ")));
            if index == 0 {
                self.write_line(&format!("|{}", " --- |".repeat(columns)));
            }
        }
        self.blank();
    }

    /// Writes `line` under the quotes and lists being read: with the list
    /// marker waiting, else indented to the items' text.
    fn write_line(&mut self, line: &str) {
        let quote = "> ".repeat(self.quotes);
        let lead = match self.marker.take() {
            Some(marker) => {
                let outer: usize = self.lists.iter().rev().skip(1).map(|list| list.width).sum();
                format!("{}{marker}", " ".repeat(outer))
            }
            None => " ".repeat(self.lists.iter().map(|list| list.width).sum()),
        };
        let line = format!("{quote}{lead}{line}");
        self.out.push_str(line.trim_end());
        self.out.push('\n');
    }

    /// Ends the blocks written with a blank line, once, kept in the quotes
    /// being read.
    fn blank(&mut self) {
        let blank = self.quoted_blank();
        if self.out.is_empty() || self.out.ends_with(&format!("\n{blank}")) {
            return;
        }
        self.out.push_str(&blank);
    }

    /// Takes back the blank line last written in the quotes being read,
    /// as the quote around it ends.
    fn drop_blank(&mut self) {
        let blank = self.quoted_blank();
        if self.quotes > 0 && self.out.ends_with(&format!("\n{blank}")) {
            self.out.truncate(self.out.len() - blank.len());
        }
    }

    /// A blank line in the quotes being read: `>` for each.
    fn quoted_blank(&self) -> String {
        format!("{}\n", "> ".repeat(self.quotes).trim_end())
    }

    /// The Markdown written.
    fn finish(mut self) -> String {
        self.end_pre();
        self.end_table();
        self.end_block();
        self.out.trim_end().to_string()
    }
}

// ========================================================================
// List Implementations
// ========================================================================

impl List {
    /// A list numbered from 1 when `numbered`, else bulleted.
    fn new(numbered: bool) -> Self {
        Self {
            number: numbered.then_some(1),
            width: BULLET.len(),
        }
    }

    /// The next item's marker, which sets the width its lines indent by.
    fn next_marker(&mut self) -> String {
        let marker = match &mut self.number {
            Some(number) => {
                let marker = format!("{number}. ");
                *number += 1;
                marker
            }
            None => BULLET.to_string(),
        };
        self.width = marker.len();
        marker
    }
}

// ========================================================================
// Functions
// ========================================================================

/// `html` as Markdown.
pub(super) fn to_markdown(html: &str) -> String {
    let tokenizer = Tokenizer::new(Sink::default(), TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(StrTendril::from(html));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    tokenizer.sink.writer.into_inner().finish()
}

/// The level of the heading element `name`, `h1` to `h6`.
fn heading_level(name: &str) -> Option<usize> {
    let level = name.strip_prefix('h')?.parse().ok()?;
    (1..=6).contains(&level).then_some(level)
}

/// The value of `tag`'s attribute `name`.
fn attribute(tag: &Tag, name: &str) -> Option<String> {
    tag.attrs
        .iter()
        .find(|attribute| &*attribute.name.local == name)
        .map(|attribute| attribute.value.to_string())
}

/// `text` with what Markdown would read as markup escaped.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if SPECIAL.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_headings_tables_and_paragraphs_keep_their_structure_and_scripts_go() {
        let markdown = to_markdown(
            "<h2>Report</h2><script>if (a < b) { steal() }</script><style>p{}</style>\
             <p>First   line\n of text.</p>\
             <table><tr><th>Name</th><th>Age</th></tr><tr><td>Alice</td><td>30</td></tr></table>",
        );
        assert_eq!(
            markdown,
            "## Report\n\nFirst line of text.\n\n| Name | Age |\n| --- | --- |\n| Alice | 30 |"
        );
    }

    #[test]
    fn test_nested_lists_indent_under_their_item_s_text() {
        let markdown =
            to_markdown("<ol><li>One<ul><li>a</li><li>b</li></ul></li><li>Two</li></ol>");
        assert_eq!(markdown, "1. One\n   - a\n   - b\n2. Two");
    }

    #[test]
    fn test_inline_markup_becomes_markdown_s() {
        let markdown = to_markdown(
            "<p>See <a href=\"https://example.com\">the <b>docs</b></a>, <em>run</em> \
             <code>make</code>, <img src=\"x.png\" alt=\"logo\"> <a>plain</a></p>",
        );
        assert_eq!(
            markdown,
            "See [the **docs**](https://example.com), *run* `make`, ![logo](x.png) plain"
        );
    }

    #[test]
    fn test_text_markdown_would_read_as_markup_is_escaped_and_entities_decoded() {
        let markdown = to_markdown("<p>2 * 3 &lt; 7 &amp; a_b</p><p>- not a list</p>");
        assert_eq!(markdown, "2 \\* 3 \\< 7 & a\\_b\n\n\\- not a list");
    }

    #[test]
    fn test_preformatted_text_keeps_its_lines_in_a_fence() {
        let markdown =
            to_markdown("<pre><code>fn main() {\n    *x = 1;\n}</code></pre><p>after</p>");
        assert_eq!(markdown, "```\nfn main() {\n    *x = 1;\n}\n```\n\nafter");
    }

    #[test]
    fn test_a_line_break_is_a_hard_break_but_not_at_a_block_s_end_or_in_a_cell() {
        let markdown = to_markdown(
            "<ul><li>Two<br>lines<br></li></ul><table><tr><td>a<br>b</td></tr></table>",
        );
        assert_eq!(markdown, "- Two\\\n  lines\n\n| a b |\n| --- |");
    }

    #[test]
    fn test_a_quote_marks_each_of_its_lines() {
        let markdown = to_markdown("<blockquote><p>one</p><p>two</p></blockquote><p>out</p>");
        assert_eq!(markdown, "> one\n>\n> two\n\nout");
    }
}
