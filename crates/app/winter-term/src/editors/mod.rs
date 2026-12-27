//! Editors: the tabs Winter paints itself, peers of the terminal in a pane's
//! strip.
//!
//! One module per kind of editor (with focused views such as [`keys`]), beside
//! the helpers they share. Everything in an editor stays pure and std-only
//! except the modules named for their side effects, so logic is testable
//! without a window, a filesystem, or a repository.
//!
//! The editors, one module per kind of tab Winter paints itself:
//!
//! - compile: a build, its output, and the places it points at, in the
//!   `winter_compile` crate.
//! - diff: texts compared and merged region by region, as Emacs' ediff
//!   does it, in the `winter_text` crate.
//! - dir: a directory listing, in the `winter_dir` crate.
//! - [`extension`]: a tab an extension draws.
//! - git: the working tree's state, in the `winter_git` crate.
//! - [`keys`]: the command list and the chord bound to each command.
//! - [`launcher`]: what a split opens, holding the place for what goes there.
//! - [`list`]: a picker's rows, saved as a buffer of their own.
//! - [`notifications`]: everything the window has said this session.
//! - the built-in tools' pages and file viewers (the machine's monitors, a
//!   file's bytes, a picture, a PDF), registered through `crate::built_ins`.
//! - preview: a Markdown document as it reads rendered, in the
//!   `winter_preview` crate.
//! - text: one file as editable text, in the `winter_text` crate.
//! - [`todo`](mod@todo): the comments across a project holding a todo keyword.
//!
//! The helpers more than one editor here shares (those an editor in a crate of
//! its own needs too live in `winter_model`):
//!
//! - highlight: coloring source, through Cherry's TextMate highlighting and
//!   the theme's scope table, in `winter_syntax`.

pub mod extension;
#[cfg(feature = "wasm-extensions")]
pub mod extensions;
pub mod keys;
pub mod launcher;
pub mod list;
mod notice;
pub mod notifications;
mod preferences;
pub mod settings;
pub mod todo;
mod web_page;

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    #[test]
    fn test_a_file_tab_on_a_file_not_on_disk_is_missing_once_shown() {
        use std::time::Instant;
        use winter_model::editor::Editor;

        use winter_preview::PreviewEditor;

        let gone = |name: &str| {
            std::env::temp_dir().join(format!("winter-gone-{}-{name}", std::process::id()))
        };
        let mut tabs: Vec<(&str, Box<dyn Editor>)> = vec![
            ("Hex", crate::built_ins::open_in("hex", gone("a.bin"))),
            ("Image", crate::built_ins::open_in("image", gone("a.png"))),
            ("Preview", Box::new(PreviewEditor::new(gone("a.md")))),
        ];
        for (name, tab) in &mut tabs {
            let _ = tab.on_shown();
            tab.on_tick(Instant::now());
            assert!(tab.is_missing_on_disk(), "{name}: the file is not there");
        }
    }
}
