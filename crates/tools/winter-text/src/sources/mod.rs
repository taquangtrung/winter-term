//! The text editor's own completion back-ends, handed to Cherry as its
//! completion providers in the order the `completion { backends { … } }`
//! setting names them for a file's language, the language server's among
//! them where `lsp` is:
//!
//! - [`paths`]: the files of the folder a path being typed names.
//! - [`snippets`]: the user's snippets for the language.
//! - [`latex`]: citation keys, labels, environments, and commands.
//! - [`markdown`]: a link's target, a file or a heading's anchor.
//! - [`extension`]: an extension's back-end, named by its full id.
//!
//! The words of the open documents are Cherry's own, offered after every
//! back-end's matches. Where the cursor is (inside a citation, a link's
//! target) comes from the grammar's scopes, which Cherry hands each
//! request.

pub(crate) mod bib;
mod extension;
mod latex;
mod markdown;
mod paths;
pub(crate) mod project;
mod snippets;

use std::path::{Path, PathBuf};

use cherry::{CompletionProvider, DocumentId};

use super::completing;
use super::session::Session;
use super::settings::CompletionConfig;

pub use self::extension::ExtensionCompleter;

// ========================================================================
// Constants
// ========================================================================

/// The back-ends a language asks when the settings name none for it: its
/// own first where it has one, then the language server, the snippets,
/// and the paths.
const LATEX_DEFAULTS: [&str; 4] = [LATEX, LSP, SNIPPETS, PATHS];
const MARKDOWN_DEFAULTS: [&str; 4] = [MARKDOWN, LSP, SNIPPETS, PATHS];
const DEFAULTS: [&str; 3] = [LSP, SNIPPETS, PATHS];

/// The back-ends' names, as settings give them.
const LATEX: &str = "latex";
const LSP: &str = "lsp";
const MARKDOWN: &str = "markdown";
const PATHS: &str = "paths";
const SNIPPETS: &str = "snippets";

/// The languages with a back-end of their own, as settings name them.
const LATEX_LANGUAGES: [&str; 2] = ["latex", "bibtex"];
const MARKDOWN_LANGUAGE: &str = "markdown";

// ========================================================================
// Data Structures
// ========================================================================

/// What a document's providers are made from: the back-ends asked, in
/// order, and where the language's snippets are.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Sources {
    backends: Vec<String>,
    /// The extensions' back-ends the language asks, of those running.
    extensions: Vec<ExtensionCompleter>,
    language: String,
    snippets: Option<PathBuf>,
}

// ========================================================================
// Sources
// ========================================================================

impl Sources {
    /// The back-ends `config` asks for `language`, its defaults where it
    /// names none, the snippets in `language`'s folder of `snippets_dir`,
    /// and those of `completers`, the extensions', it names.
    pub(crate) fn for_language(
        language: &str,
        config: &CompletionConfig,
        snippets_dir: Option<&Path>,
        completers: &[ExtensionCompleter],
    ) -> Self {
        let defaults: &[&str] = match language {
            _ if LATEX_LANGUAGES.contains(&language) => &LATEX_DEFAULTS,
            MARKDOWN_LANGUAGE => &MARKDOWN_DEFAULTS,
            _ => &DEFAULTS,
        };
        let backends = match config.backends.get(language) {
            Some(named) => named.clone(),
            None => defaults.iter().map(|name| name.to_string()).collect(),
        };
        let extensions = completers
            .iter()
            .filter(|completer| backends.contains(&completer.id))
            .cloned()
            .collect();
        Self {
            backends,
            extensions,
            language: language.to_string(),
            snippets: snippets_dir.map(|dir| dir.join(language)),
        }
    }
}

// ========================================================================
// Session: sources
// ========================================================================

impl Session {
    /// Has `document` completed from `sources`, its providers made again
    /// only when they differ from what it has.
    pub(crate) fn complete_from(&mut self, document: DocumentId, sources: Sources) {
        let Some(file) = self.files.get_mut(&document) else {
            return;
        };
        if file.sources.as_ref() == Some(&sources) {
            return;
        }
        file.sources = Some(sources);
        self.install_providers(document);
    }

    /// Hands Cherry `document`'s providers: its back-ends, in order, the
    /// language server's where `lsp` is, once a server completes it.
    pub(crate) fn install_providers(&mut self, document: DocumentId) {
        let Some(file) = self.files.get(&document) else {
            return;
        };
        let only_server = Sources {
            backends: vec![LSP.to_string()],
            ..Sources::default()
        };
        let sources = file.sources.as_ref().unwrap_or(&only_server);
        let folder = file.path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let mut providers: Vec<Box<dyn CompletionProvider>> = Vec::new();
        for name in &sources.backends {
            match name.as_str() {
                LSP => providers.extend(file.server.as_ref().map(|(name, triggers)| {
                    completing::server_provider(&file.asks, name, triggers)
                })),
                PATHS => providers.push(Box::new(paths::Paths {
                    folder: folder.clone(),
                })),
                SNIPPETS => providers.extend(sources.snippets.clone().map(|dir| {
                    Box::new(snippets::Snippets::new(dir)) as Box<dyn CompletionProvider>
                })),
                LATEX => providers.push(Box::new(latex::Latex::new(file.path.clone()))),
                MARKDOWN => providers.push(Box::new(markdown::Markdown {
                    folder: folder.clone(),
                })),
                // The open documents' words are Cherry's, always last; a
                // name no back-end answers to offers nothing.
                id => providers.extend(
                    sources
                        .extensions
                        .iter()
                        .find(|completer| completer.id == id)
                        .map(|completer| {
                            Box::new(extension::Extension {
                                completer: completer.clone(),
                                language: sources.language.clone(),
                                path: file.path.clone(),
                            }) as Box<dyn CompletionProvider>
                        }),
                ),
            }
        }
        self.editor.set_completion_providers(document, providers);
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn test_a_language_asks_the_back_ends_settings_name_else_its_defaults() {
        let config = CompletionConfig {
            backends: BTreeMap::from([("rust".to_string(), vec!["words".to_string()])]),
            ..CompletionConfig::default()
        };
        let dir = Path::new("/config/snippets");
        let rust = Sources::for_language("rust", &config, Some(dir), &[]);
        assert_eq!(rust.backends, ["words"]);
        assert_eq!(
            rust.snippets.as_deref(),
            Some(Path::new("/config/snippets/rust"))
        );
        let latex = Sources::for_language("latex", &config, None, &[]);
        assert_eq!(latex.backends, LATEX_DEFAULTS);
        assert_eq!(
            Sources::for_language("python", &config, None, &[]).backends,
            DEFAULTS
        );
    }
}
