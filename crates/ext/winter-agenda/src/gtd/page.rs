//! The pieces every view's page is built of, under the header Winter draws
//! for it: tabs, a list of rows
//! with the selected one lit (a thin accent border, as every active item
//! on a page has) and kept in view, badges, and an empty state, in one look drawn
//! from the theme Winter hands every page (`--fg`, `--accent`, `--muted`,
//! `--border`, `--info`, `--success`, `--warning`, `--error`).

use std::fmt::Write;

// ========================================================================
// Constants
// ========================================================================

/// The look every list page shares.
const LIST_STYLE: &str = "<style>
:root { --hue: var(--fg); }
.tabs { display: flex; gap: 6px; margin-bottom: 10px; }
.tab { padding: 3px 12px; border-radius: 13px; color: var(--muted); border: 1px solid var(--border); }
.tab.on { color: var(--bg); background: var(--accent); border-color: var(--accent);
  font-weight: 600; }
.rows { display: flex; flex-direction: column; gap: 2px; }
.row { display: flex; align-items: center; gap: 8px; padding: 5px 10px; border-radius: 6px;
  border: 1px solid transparent; white-space: nowrap; overflow: hidden; }
.row.selected { background: color-mix(in srgb, var(--accent) 14%, var(--bg));
  border-color: var(--accent); }
.row > * { flex-shrink: 0; }
.lead { display: flex; align-items: center; gap: 8px; min-width: 176px; }
.group { color: var(--accent); font-size: 0.9em; font-weight: 600; padding: 12px 10px 3px; }
.group:first-child { padding-top: 0; }
.muted { --hue: var(--muted); color: var(--muted); }
.accent { --hue: var(--accent); color: var(--accent); }
.info { --hue: var(--info); color: var(--info); }
.success { --hue: var(--success); color: var(--success); }
.warning { --hue: var(--warning); color: var(--warning); }
.error { --hue: var(--error); color: var(--error); }
.badge { padding: 1px 8px; border-radius: 9px; font-size: 0.85em; font-weight: 600;
  color: color-mix(in srgb, var(--hue) 70%, var(--fg));
  background: color-mix(in srgb, var(--hue) 22%, var(--bg)); }
.icon { display: flex; width: 1.1em; height: 1.1em; }
.fact { display: flex; align-items: center; gap: 4px; }
.done { color: var(--muted); text-decoration: line-through; }
.mono { font-family: monospace; }
.empty { color: var(--muted); padding: 24px 10px; }
</style>";

/// The look a board adds: its columns side by side, their cards wrapping.
const BOARD_STYLE: &str = "<style>
.board { display: flex; gap: 10px; align-items: flex-start; }
.column { flex: 1 1 0; min-width: 0; display: flex; flex-direction: column; gap: 6px;
  padding: 6px; border-radius: 8px; border: 1px solid var(--border);
  background: color-mix(in srgb, var(--fg) 3%, var(--bg)); }
.column-head { display: flex; gap: 6px; padding: 2px 4px; color: var(--muted); }
.column.on .column-head { color: var(--accent); }
.card { display: flex; flex-direction: column; gap: 4px; padding: 8px 10px;
  border-radius: 6px; border: 1px solid var(--border); }
.card.selected { background: color-mix(in srgb, var(--accent) 14%, var(--bg));
  border-color: var(--accent); }
.card .title { display: flex; gap: 6px; align-items: baseline; }
.card .meta { display: flex; flex-wrap: wrap; gap: 4px 8px; font-size: 0.85em; color: var(--muted); }
.column .empty { padding: 6px 4px; }
</style>";

// ========================================================================
// Data Structures
// ========================================================================

/// A list page being built: its tabs, then its rows.
pub struct ListPage {
    html: String,
}

/// An icon a page draws, in the color of the words beside it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageIcon {
    /// A task that is cancelled.
    Cancelled,
    /// A task, or a task's parts, done.
    Checked,
    /// The day a task is due.
    Due,
    /// A task still open.
    Unchecked,
}

// ========================================================================
// PageIcon
// ========================================================================

impl PageIcon {
    /// What it says to a screen reader.
    fn name(self) -> &'static str {
        match self {
            Self::Cancelled => "Cancelled",
            Self::Checked => "Done",
            Self::Due => "Due",
            Self::Unchecked => "Open",
        }
    }

    /// Its shapes, in a square 24 wide.
    fn shapes(self) -> &'static str {
        match self {
            Self::Cancelled => "<path d=\"M6 6l12 12M18 6L6 18\"/>",
            Self::Checked => {
                "<rect width=\"16\" height=\"16\" x=\"4\" y=\"4\" rx=\"2.5\"/>\
                 <path d=\"M8.5 12.5l2.5 2.5l4.5-5.5\"/>"
            }
            Self::Due => "<path d=\"M5 3v18M5 4h13l-2.5 4.5L18 13H5\"/>",
            Self::Unchecked => "<rect width=\"16\" height=\"16\" x=\"4\" y=\"4\" rx=\"2.5\"/>",
        }
    }
}

// ========================================================================
// ListPage
// ========================================================================

impl ListPage {
    /// An empty page.
    pub fn new() -> Self {
        Self {
            html: String::from(LIST_STYLE),
        }
    }

    /// The same, with `tabs` under the header, each its name, whether it is
    /// the one on, lit, and the action a click on it runs.
    pub fn tabs(mut self, tabs: &[(&str, bool, &str)]) -> Self {
        self.html.push_str("<div class=\"tabs\">");
        for (name, on, action) in tabs {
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
        self,
        items: &[T],
        selected: usize,
        empty: &str,
        row: impl Fn(&T) -> String,
    ) -> Self {
        self.grouped_rows(items, selected, empty, |_| None, row)
    }

    /// The same as `rows`, with a heading over each run of items `group`
    /// names alike; an item it names nothing gets none.
    pub fn grouped_rows<T>(
        mut self,
        items: &[T],
        selected: usize,
        empty: &str,
        group: impl Fn(&T) -> Option<&str>,
        row: impl Fn(&T) -> String,
    ) -> Self {
        if items.is_empty() {
            let _ = write!(self.html, "<div class=\"empty\">{}</div>", escape(empty));
            return self;
        }
        self.html.push_str("<div class=\"rows\">");
        let mut last = None;
        for (at, item) in items.iter().enumerate() {
            let name = group(item);
            if let Some(heading) = name.filter(|_| name != last) {
                let _ = write!(self.html, "<div class=\"group\">{}</div>", escape(heading));
            }
            last = name;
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

/// A board of `columns`, each a title, the action a click on its title
/// runs, and its items drawn by `card` as the inside of their cards; the
/// column at `on` lit, and its card at `row` lit and kept in view. A column
/// with no items says `empty`.
pub fn board<T>(
    columns: &[(&str, &str, Vec<T>)],
    (on, row): (usize, usize),
    empty: &str,
    card: impl Fn(&T) -> String,
) -> String {
    let mut html = format!("{LIST_STYLE}{BOARD_STYLE}<div class=\"board\">");
    for (at, (title, action, items)) in columns.iter().enumerate() {
        let class = if at == on { "column on" } else { "column" };
        let _ = write!(
            html,
            "<div class=\"{class}\"><div class=\"column-head\" data-action=\"{action}\">{}{}</div>",
            span("main", title),
            badge("muted", &items.len().to_string())
        );
        if items.is_empty() {
            let _ = write!(html, "<div class=\"empty\">{}</div>", escape(empty));
        }
        for (index, item) in items.iter().enumerate() {
            let attributes = match at == on && index == row {
                true => "class=\"card selected\" data-current",
                false => "class=\"card\"",
            };
            let _ = write!(html, "<div {attributes}>{}</div>", card(item));
        }
        html.push_str("</div>");
    }
    html.push_str("</div>");
    html
}

/// `text` in a span of `class`, as text, its markup escaped.
pub fn span(class: &str, text: &str) -> String {
    format!("<span class=\"{class}\">{}</span>", escape(text))
}

/// `icon` in `class`'s color, `text` after it, if any.
pub fn marked(class: &str, icon: PageIcon, text: &str) -> String {
    let icon = format!(
        "<svg class=\"icon\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" \
         fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" \
         stroke-linejoin=\"round\" role=\"img\" aria-label=\"{}\">{}</svg>",
        icon.name(),
        icon.shapes()
    );
    let text = match text {
        "" => String::new(),
        text => format!("<span>{}</span>", escape(text)),
    };
    format!("<span class=\"fact {class}\">{icon}{text}</span>")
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
        let page = ListPage::new()
            .rows(&items, 21, "none", |item| format!("item {item}"))
            .finish();
        assert!(page.contains(">item 0<") && page.contains(">item 39<"));
        assert_eq!(page.matches("data-current").count(), 1);
        assert!(page.contains("<div class=\"row selected\" data-current>item 21</div>"));
    }

    #[test]
    fn test_text_from_the_files_is_never_read_as_markup() {
        let page = ListPage::new()
            .rows(&["<b>bold</b>"], 0, "none", |text| escape(text))
            .finish();
        assert!(page.contains("&lt;b&gt;bold&lt;/b&gt;"));
        assert_eq!(
            span("muted", "a & b"),
            "<span class=\"muted\">a &amp; b</span>"
        );
    }

    #[test]
    fn test_a_board_lights_one_card_in_the_column_it_is_on() {
        let columns = [
            ("A", "a", vec![1, 2]),
            ("B", "b", vec![3, 4]),
            ("C", "c", Vec::new()),
        ];
        let page = board(&columns, (1, 1), "None", |item| format!("card {item}"));
        assert_eq!(page.matches("data-current").count(), 1);
        assert!(page.contains("<div class=\"card selected\" data-current>card 4</div>"));
        assert_eq!(page.matches("class=\"column on\"").count(), 1);
        assert!(page.contains("None"), "the empty column says so");
        assert!(
            page.contains("data-action=\"b\""),
            "a column's title chooses it"
        );
    }

    #[test]
    fn test_grouped_rows_head_each_run_once() {
        let items = [("a", 1), ("a", 2), ("b", 3)];
        let page = ListPage::new()
            .grouped_rows(
                &items,
                0,
                "none",
                |item| Some(item.0),
                |item| item.1.to_string(),
            )
            .finish();
        assert_eq!(page.matches("class=\"group\"").count(), 2);
        let (a, b) = (page.find(">a<"), page.find(">b<"));
        assert!(a < page.find(">2<") && page.find(">2<") < b && b < page.find(">3<"));
    }

    #[test]
    fn test_an_empty_list_says_so() {
        let page = ListPage::new()
            .rows::<usize>(&[], 0, "Nothing here", |_| String::new())
            .finish();
        assert!(page.contains("Nothing here"));
    }
}
