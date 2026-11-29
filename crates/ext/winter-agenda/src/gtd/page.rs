//! The pieces every view's page is built of: a header, tabs, a list of rows
//! with the selected one lit (a thin accent border, as every active item
//! on a page has) and kept in view, badges, and an empty state, in one look drawn
//! from the theme Winter hands every page (`--fg`, `--accent`, `--muted`,
//! `--tint`, `--border`, `--info`, `--warning`, `--error`).

use std::fmt::Write;

// ========================================================================
// Constants
// ========================================================================

/// The look every list page shares.
const LIST_STYLE: &str = "<style>
.head { display: flex; align-items: baseline; gap: 10px; margin-bottom: 10px; }
.head .title { font-size: 1.35em; font-weight: 600; }
.head .detail { color: var(--muted); }
.tabs { display: flex; gap: 6px; margin-bottom: 10px; }
.tab { padding: 3px 12px; border-radius: 12px; color: var(--muted); border: 1px solid var(--border); }
.tab.on { color: var(--bg); background: var(--accent); border-color: var(--accent); }
.rows { display: flex; flex-direction: column; gap: 2px; }
.row { display: flex; align-items: center; gap: 8px; padding: 5px 10px; border-radius: 6px;
  border: 1px solid transparent; white-space: nowrap; overflow: hidden; }
.row.selected { background: var(--tint); border-color: var(--accent); }
.row > * { flex-shrink: 0; }
.badge { padding: 0 7px; border-radius: 9px; font-size: 0.8em; background: var(--tint); }
.muted { color: var(--muted); }
.accent { color: var(--accent); }
.info { color: var(--info); }
.warning { color: var(--warning); }
.error { color: var(--error); }
.done { color: var(--muted); text-decoration: line-through; }
.mono { font-family: monospace; }
.empty { color: var(--muted); padding: 24px 10px; }
</style>";

// ========================================================================
// Data Structures
// ========================================================================

/// A list page being built: its header, then its tabs, then its rows.
pub struct ListPage {
    html: String,
}

// ========================================================================
// ListPage
// ========================================================================

impl ListPage {
    /// A page headed by `title`, `detail` dim beside it.
    pub fn new(title: &str, detail: &str) -> Self {
        let mut html = String::from(LIST_STYLE);
        let _ = write!(
            html,
            "<div class=\"head\"><span class=\"title\">{}</span>\
             <span class=\"detail\">{}</span></div>",
            escape(title),
            escape(detail)
        );
        Self { html }
    }

    /// The same, with `tabs` under the header, the one on lit; a click on
    /// any runs `action`, the view's step to the next tab.
    pub fn tabs(mut self, tabs: &[(&str, bool)], action: &str) -> Self {
        self.html.push_str("<div class=\"tabs\">");
        for (name, on) in tabs {
            let class = if *on { "tab on" } else { "tab" };
            let _ = write!(
                self.html,
                "<span class=\"{class}\" data-action=\"{action}\">{}</span>",
                escape(name)
            );
        }
        self.html.push_str("</div>");
        self
    }

    /// The same, with `items`, each drawn by `row` as the inside of its
    /// line, the one at `selected` lit and kept in view as the page
    /// scrolls; `empty` said when there are none.
    pub fn rows<T>(
        mut self,
        items: &[T],
        selected: usize,
        empty: &str,
        row: impl Fn(&T) -> String,
    ) -> Self {
        if items.is_empty() {
            let _ = write!(self.html, "<div class=\"empty\">{}</div>", escape(empty));
            return self;
        }
        self.html.push_str("<div class=\"rows\">");
        for (at, item) in items.iter().enumerate() {
            let attributes = match at == selected {
                true => "class=\"row selected\" data-current",
                false => "class=\"row\"",
            };
            let _ = write!(self.html, "<div {attributes}>{}</div>", row(item));
        }
        self.html.push_str("</div>");
        self
    }

    /// The page, whole.
    pub fn finish(self) -> String {
        self.html
    }
}

// ========================================================================
// Functions
// ========================================================================

/// `text` in a span of `class`, as text, its markup escaped.
pub fn span(class: &str, text: &str) -> String {
    format!("<span class=\"{class}\">{}</span>", escape(text))
}

/// `text` as a badge in `class`'s color.
pub fn badge(class: &str, text: &str) -> String {
    format!("<span class=\"badge {class}\">{}</span>", escape(text))
}

/// `text` safe to put in a page as text: its markup characters written as
/// entities.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_list_page_shows_every_row_and_marks_the_selected_one_current() {
        let items: Vec<usize> = (0..40).collect();
        let page = ListPage::new("Items", "40")
            .rows(&items, 21, "none", |item| format!("item {item}"))
            .finish();
        assert!(page.contains(">item 0<") && page.contains(">item 39<"));
        assert_eq!(page.matches("data-current").count(), 1);
        assert!(page.contains("<div class=\"row selected\" data-current>item 21</div>"));
    }

    #[test]
    fn test_text_from_the_files_is_never_read_as_markup() {
        let page = ListPage::new("<b>bold</b>", "").finish();
        assert!(page.contains("&lt;b&gt;bold&lt;/b&gt;"));
        assert_eq!(
            span("muted", "a & b"),
            "<span class=\"muted\">a &amp; b</span>"
        );
    }

    #[test]
    fn test_an_empty_list_says_so() {
        let page = ListPage::new("Items", "")
            .rows::<usize>(&[], 0, "Nothing here", |_| String::new())
            .finish();
        assert!(page.contains("Nothing here"));
    }
}
