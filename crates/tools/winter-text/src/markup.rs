//! Markup hidden, as the `editor-hide-markup` setting asks:
//! Markdown's `**` and `_`, its backticks, a heading's `#`s, and a link's
//! `[` and `](url)`, and LaTeX's `\textbf{…}`, `\section{…}`, and the
//! backslash of `\%`, found by `cherry::markup` and concealed by Cherry. The
//! hidden characters stay in the text: the cursor walks over them, and
//! they take no cell on screen. Each Markdown heading shows its number
//! (`1.2.`) before its text, where its `#`s were, in its own color.

use cherry::markup::Format;
use cherry::{ConcealMode, DocumentId, Inlay};
use winter_model::paint::HideMarkup;

use super::session::Session;

// ========================================================================
// Constants
// ========================================================================

/// The owner of the concealed markers.
pub(crate) const MARKERS: &str = "markup";

/// The owner of the headings' numbers.
const NUMBERS: &str = "heading-numbers";

// ========================================================================
// Session: markup
// ========================================================================

impl Session {
    /// Hides the markers of `document`, written in the markup `format`, as
    /// its text now reads; worked out again only once the text or its format
    /// changed. Markdown's and LaTeX's markers hide: a file in another, or
    /// one whose language was set to another, hides none.
    pub(crate) fn conceal_markup(&mut self, document: DocumentId, format: Option<Format>) {
        // A large file shows its markup: finding it reads all the text
        // again on each change.
        let format = format.filter(|_| !self.is_large(document));
        let Some(version) = self.editor.document_version(document) else {
            return;
        };
        let Some(file) = self.files.get_mut(&document) else {
            return;
        };
        let key = Some((version, format));
        if file.concealed == key {
            return;
        }
        let hid = file.concealed.is_some_and(|(_, was)| hides_markup(was));
        file.concealed = key;
        // Nothing hid, and nothing is to: a file in another format costs no
        // work each time it changes.
        if !hides_markup(format) && !hid {
            return;
        }
        let (hidden, numbers) = match format {
            Some(Format::Markdown) => {
                let lines = self.lines(document);
                let text = lines.join("\n");
                let numbers = heading_numbers(&lines, &text);
                (cherry::markup::markdown_conceals(&text), numbers)
            }
            Some(Format::Latex) => {
                let text = self.lines(document).join("\n");
                (cherry::markup::latex_conceals(&text), Vec::new())
            }
            _ => (Vec::new(), Vec::new()),
        };
        self.editor.set_conceals(document, MARKERS, hidden);
        self.editor.set_inlays(document, NUMBERS, numbers);
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether a file in the markup `format` has markers to hide.
fn hides_markup(format: Option<Format>) -> bool {
    matches!(format, Some(Format::Markdown | Format::Latex))
}

/// The number of each heading of Markdown `text`, its `lines`, as an inlay
/// before the heading's text, past its `#`s and blank, colored as the text.
fn heading_numbers(lines: &[String], text: &str) -> Vec<Inlay> {
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0;
    for line in lines {
        starts.push(at);
        at += line.chars().count() + 1;
    }
    cherry::markup::heading_numbers(text)
        .into_iter()
        .filter_map(|heading| {
            let offset = starts.get(heading.line)? + heading.level + 1;
            let level = format!("heading.{}.markdown", heading.level);
            let style = crate::syntax::scoped(&[
                "text.html.markdown",
                "markup.heading.markdown",
                &level,
                "entity.name.section.markdown",
            ]);
            let inlay = Inlay::new(offset, format!("{} ", heading.number));
            Some(inlay.with_highlight(crate::syntax::highlight_id(style)))
        })
        .collect()
}

/// How Cherry conceals for the setting's `hide`.
pub(crate) fn conceal_mode(hide: HideMarkup) -> ConcealMode {
    match hide {
        HideMarkup::Always => ConcealMode::Hide,
        HideMarkup::ExceptAtCursor => ConcealMode::RevealCursorLine,
        HideMarkup::Never => ConcealMode::Show,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use cherry::markup::Format;

    use crate::TextEditor;
    use crate::session;

    /// A file named `name` in a folder of its own for `test`, holding `text`.
    fn written(test: &str, name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("winter-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join(name);
        std::fs::write(&path, text).expect("written");
        path
    }

    #[test]
    fn test_markdown_s_markers_are_concealed_and_other_files_keep_theirs() {
        let dir = std::env::temp_dir().join(format!("winter-markup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let (notes, code) = (dir.join("notes.md"), dir.join("main.rs"));
        std::fs::write(&notes, "a **b**\n").expect("written");
        std::fs::write(&code, "a **b**\n").expect("written");
        session::with(|session| {
            let (markdown, _) = session.open_view(&notes).expect("opens");
            let (rust, _) = session.open_view(&code).expect("opens");
            session.conceal_markup(markdown, Some(Format::Markdown));
            session.conceal_markup(rust, None);
            assert_eq!(
                session.editor.conceals(markdown, super::MARKERS),
                [2..4, 5..7]
            );
            assert!(session.editor.conceals(rust, super::MARKERS).is_empty());
        });
    }

    #[test]
    fn test_latex_s_markup_is_concealed_too() {
        let paper = written("markup-latex", "paper.tex", "\\section{One} \\emph{a}\n");
        session::with(|session| {
            let (document, _) = session.open_view(&paper).expect("opens");
            session.conceal_markup(document, Some(Format::Latex));
            assert_eq!(
                session.editor.conceals(document, super::MARKERS),
                [0..9, 12..13, 14..20, 21..22]
            );
        });
    }

    #[test]
    fn test_a_heading_s_number_shows_before_its_text() {
        let dir = std::env::temp_dir().join(format!("winter-numbers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let notes = dir.join("notes.md");
        std::fs::write(&notes, "# Title\n## One\n## Two\n").expect("written");
        session::with(|session| {
            let (document, _) = session.open_view(&notes).expect("opens");
            session.conceal_markup(document, Some(Format::Markdown));
            let shown: Vec<(usize, String)> = session
                .editor
                .inlays(document, super::NUMBERS)
                .iter()
                .map(|inlay| (inlay.offset, inlay.text.clone()))
                .collect();
            assert_eq!(shown, [(11, "1. ".to_owned()), (18, "2. ".to_owned())]);
        });
    }

    #[test]
    fn test_markers_hide_by_the_file_s_markup_format_not_a_list_of_extensions() {
        let format = |name: &str| {
            let path = written("markup-format", name, "a **b**\n");
            TextEditor::new(path, None).expect("opens").markup_format()
        };
        assert_eq!(format("notes.md"), Some(Format::Markdown));
        assert_eq!(
            format("page.mdx"),
            Some(Format::Markdown),
            "MDX is Markdown"
        );
        assert_eq!(format("paper.tex"), Some(Format::Latex));
        assert_eq!(format("main.rs"), None);
    }

    #[test]
    fn test_a_file_whose_format_is_no_longer_markdown_shows_its_markers_again() {
        let notes = written("markup-unhidden", "notes.md", "# Title\na **b**\n");
        session::with(|session| {
            let (document, _) = session.open_view(&notes).expect("opens");
            session.conceal_markup(document, Some(Format::Markdown));
            assert!(!session.editor.conceals(document, super::MARKERS).is_empty());
            // As a file is set to another language, the text unchanged.
            session.conceal_markup(document, Some(Format::Html));
            assert!(session.editor.conceals(document, super::MARKERS).is_empty());
            assert!(session.editor.inlays(document, super::NUMBERS).is_empty());
        });
    }
}
