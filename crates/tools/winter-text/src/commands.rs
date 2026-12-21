//! The commands the palette lists while a text editor is in front: each
//! command Cherry describes that runs from the palette and works in the
//! file's language, under Cherry's own id, title, and search words.

use winter_model::editor::PaletteCommand;

use crate::session;

// ========================================================================
// Functions
// ========================================================================

/// The commands the palette lists for a file in `language`.
pub(crate) fn palette(language: &str) -> Vec<PaletteCommand> {
    session::with(|session| {
        session
            .editor
            .commands()
            .iter()
            .filter(|info| !info.keys_only && info.works_in(language))
            .map(|info| PaletteCommand {
                id: info.id,
                keys: None,
                keywords: info.keywords,
                title: info.title,
            })
            .collect()
    })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the palette lists `id` for a file in `language`.
    fn lists(language: &str, id: &str) -> bool {
        palette(language).iter().any(|command| command.id == id)
    }

    #[test]
    fn test_a_language_s_commands_are_listed_in_its_files_alone() {
        assert!(lists("markdown", "toggle_markdown_task"));
        assert!(!lists("rust", "toggle_markdown_task"), "Markdown's own");
        assert!(lists("latex", "toggle_bold") && lists("markdown", "toggle_bold"));
        assert!(!lists("rust", "toggle_bold"), "markup's own");
        assert!(lists("rust", "swap_words"), "every language's");
        assert!(lists("rust", "select_all"), "every language's");
    }

    #[test]
    fn test_a_command_run_by_a_key_alone_is_never_listed() {
        assert!(!lists("rust", "inside_word"), "a text object");
        assert!(!lists("rust", "delete_operator"), "an operator");
    }

    #[test]
    fn test_a_command_is_found_by_another_editor_s_name_for_it() {
        let swap = palette("rust")
            .into_iter()
            .find(|command| command.id == "swap_words")
            .expect("listed");
        assert_eq!(swap.title, "Edit: Swap Words");
        assert!(swap.keywords.contains(&"transpose"));
    }
}
