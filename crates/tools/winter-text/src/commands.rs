//! Which Cherry command each of Winter's editor commands runs. Winter's ids
//! follow its palette's titles (`next_heading`) and Cherry's its own words
//! (`markdown-next-heading`), so the ones that differ are named here; any
//! other runs Cherry's command of its words joined by hyphens
//! (`toggle_bold` runs `toggle-bold`).

use winter_model::editor::{
    DEMOTE_HEADING, MERGE_NEXT, MERGE_PREV, MERGE_RESOLVE, NEXT_HEADING, PREV_HEADING,
    PROMOTE_HEADING, RENUMBER_LIST, TOGGLE_LATEX_EMPH, TOGGLE_LATEX_SANS, TOGGLE_LATEX_SMALL_CAPS,
    TOGGLE_MARKDOWN_TASK,
};

use crate::conflict;

// ========================================================================
// Constants
// ========================================================================

/// Each Winter command whose Cherry command has other words, and that
/// command's id.
const CHERRY_IDS: [(&str, &str); 12] = [
    (DEMOTE_HEADING, "markdown-demote"),
    (MERGE_NEXT, conflict::NEXT),
    (MERGE_PREV, conflict::PREVIOUS),
    (MERGE_RESOLVE, conflict::MENU),
    (NEXT_HEADING, "markdown-next-heading"),
    (PREV_HEADING, "markdown-previous-heading"),
    (PROMOTE_HEADING, "markdown-promote"),
    (RENUMBER_LIST, "markdown-renumber"),
    (TOGGLE_LATEX_EMPH, "latex-toggle-emphasis"),
    (TOGGLE_LATEX_SANS, "latex-toggle-sans-serif"),
    (TOGGLE_LATEX_SMALL_CAPS, "latex-toggle-small-caps"),
    (TOGGLE_MARKDOWN_TASK, "markdown-toggle-task"),
];

// ========================================================================
// Functions
// ========================================================================

/// The id of the Cherry command Winter's editor command `name` runs.
pub(crate) fn cherry_id(name: &str) -> String {
    CHERRY_IDS
        .iter()
        .find(|(winter, _)| *winter == name)
        .map_or_else(|| name.replace('_', "-"), |(_, cherry)| cherry.to_string())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use cherry::CommandError;
    use winter_model::editor::{
        INSERT_LINK, TOGGLE_BOLD, TOGGLE_CODE, TOGGLE_ITALIC, TOGGLE_MATH, TOGGLE_STRIKETHROUGH,
        WORD_COUNT, WRITING_COMMANDS,
    };

    use super::*;
    use crate::session;

    /// The markup commands named the same in Winter and Cherry.
    const SAME_WORDS: [&str; 7] = [
        INSERT_LINK,
        TOGGLE_BOLD,
        TOGGLE_CODE,
        TOGGLE_ITALIC,
        TOGGLE_MATH,
        TOGGLE_STRIKETHROUGH,
        WORD_COUNT,
    ];

    #[test]
    fn test_each_named_command_runs_a_command_the_editor_has() {
        let named = CHERRY_IDS.iter().map(|(winter, _)| *winter);
        let unknown: Vec<String> = session::with(|session| {
            let document = session.editor.open_document("");
            session.editor.set_document_name(document, Some("a.md"));
            let view = session.editor.new_view(document).expect("a view");
            let unknown = named
                .chain(SAME_WORDS)
                .filter(|name| {
                    let ran = session.editor.run_command(view, &cherry_id(name), None);
                    matches!(ran, Err(CommandError::UnknownId(_)))
                })
                .map(str::to_string)
                .collect();
            session.editor.take_requests();
            session.editor.close_view(view);
            session.editor.close_document(document);
            unknown
        });
        assert!(unknown.is_empty(), "no Cherry command for {unknown:?}");
    }

    #[test]
    fn test_the_markup_commands_are_the_ones_the_palette_forwards() {
        for name in SAME_WORDS {
            assert!(WRITING_COMMANDS.contains(&name), "{name}");
        }
    }
}
