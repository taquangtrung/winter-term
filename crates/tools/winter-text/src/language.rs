//! What a file is written in: the grammar it is colored with, by its name
//! or its first line, and the language settings name it by (the key of a
//! completion back-end's list, of a language server's settings).

use std::collections::BTreeMap;
use std::path::Path;

// ========================================================================
// Constants
// ========================================================================

/// The names of languages whose ids are not their names in capitals, by
/// id.
const NAMES: &[(&str, &str)] = &[
    ("bat", "Batch"),
    ("bibtex", "BibTeX"),
    ("cmake", "CMake"),
    ("coffeescript", "CoffeeScript"),
    ("cpp", "C++"),
    ("csharp", "C#"),
    ("css", "CSS"),
    ("cuda-cpp", "CUDA C++"),
    ("dotenv", ".env"),
    ("emacs-lisp", "Emacs Lisp"),
    ("fsharp", "F#"),
    ("graphql", "GraphQL"),
    ("hlsl", "HLSL"),
    ("html", "HTML"),
    ("html-eex", "HTML (EEx)"),
    ("ini", "INI"),
    ("javascript", "JavaScript"),
    ("javascriptreact", "JavaScript React"),
    ("json", "JSON"),
    ("jsonc", "JSON with Comments"),
    ("jsonl", "JSON Lines"),
    ("kdl", "KDL"),
    ("latex", "LaTeX"),
    ("objective-c", "Objective-C"),
    ("objective-cpp", "Objective-C++"),
    ("ocaml", "OCaml"),
    ("ocaml.interface", "OCaml Interface"),
    ("php", "PHP"),
    ("powershell", "PowerShell"),
    ("restructuredtext", "reStructuredText"),
    ("scss", "SCSS"),
    ("shaderlab", "ShaderLab"),
    ("shell", "Shell Script"),
    ("sql", "SQL"),
    ("ssh-config", "SSH Config"),
    ("sshd-config", "SSH Daemon Config"),
    ("toml", "TOML"),
    ("typescript", "TypeScript"),
    ("typescriptreact", "TypeScript React"),
    ("vb", "Visual Basic"),
    ("vim", "Vim Script"),
    ("wat", "WebAssembly Text"),
    ("wit", "WIT"),
    ("xml", "XML"),
    ("yaml", "YAML"),
];

/// Each file extension and the language settings name it by.
const LANGUAGES: &[(&str, &str)] = &[
    ("bash", "shell"),
    ("bib", "bibtex"),
    ("c", "c"),
    ("cc", "cpp"),
    ("cjs", "javascript"),
    ("cls", "latex"),
    ("cpp", "cpp"),
    ("cxx", "cpp"),
    ("darl", "darl"),
    ("go", "go"),
    ("h", "c"),
    ("hpp", "cpp"),
    ("js", "javascript"),
    ("json", "json"),
    ("jsx", "javascript"),
    ("kdl", "kdl"),
    ("ltx", "latex"),
    ("markdown", "markdown"),
    ("md", "markdown"),
    ("mdx", "markdown"),
    ("mjs", "javascript"),
    ("py", "python"),
    ("rs", "rust"),
    ("sh", "shell"),
    ("sty", "latex"),
    ("tex", "latex"),
    ("toml", "toml"),
    ("ts", "typescript"),
    ("tsx", "typescript"),
    ("yaml", "yaml"),
    ("yml", "yaml"),
    ("zsh", "shell"),
    ("ml", "ocaml"),
    ("mli", "ocaml"),
    ("lua", "lua"),
    ("hs", "haskell"),
    ("zig", "zig"),
    ("nix", "nix"),
    ("wit", "wit"),
];

/// The file git opens an editor on for a commit's message.
const COMMIT_MESSAGE: &str = "COMMIT_EDITMSG";

/// The file git opens an editor on for a merge commit's message.
pub(super) const MERGE_MESSAGE: &str = "MERGE_MSG";

/// The file git opens an editor on for an annotated tag's message.
pub(super) const TAG_MESSAGE: &str = "TAG_EDITMSG";

/// Files git opens an editor on for a message, read with the commit
/// message grammar.
pub(super) const MESSAGE_FILES: [&str; 3] = [COMMIT_MESSAGE, MERGE_MESSAGE, TAG_MESSAGE];

/// The file git opens an editor on for an interactive rebase's plan.
pub(super) const REBASE_TODO: &str = "git-rebase-todo";

// ========================================================================
// Functions
// ========================================================================

/// Whether the file at `path` is the message of a commit being made, as
/// opposed to a merge's or a tag's.
pub(super) fn is_commit_message(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()) == Some(COMMIT_MESSAGE)
}

/// The id of the language the file at `path` is in, by its name (git's
/// message and rebase files by theirs) or its extension; `None` for one
/// syntactic knows nothing of.
pub(super) fn language_id(path: &Path) -> Option<String> {
    crate::syntax::grammars()
        .language_id(path, "")
        .map(str::to_string)
}

/// The name of the language settings know as `id`, as people write it:
/// `rust` is `Rust`, `json` is `JSON`, `common-lisp` is `Common Lisp`.
pub(super) fn language_name(id: &str) -> String {
    if let Some((_, name)) = NAMES.iter().find(|(known, _)| *known == id) {
        return name.to_string();
    }
    id.split('-')
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every language the editor knows by its files, as settings name them, in
/// alphabetical order.
pub fn known_languages() -> Vec<&'static str> {
    let mut languages: Vec<&'static str> =
        LANGUAGES.iter().map(|(_, language)| *language).collect();
    languages.sort_unstable();
    languages.dedup();
    languages
}

/// The language a file at `path`, read with `grammar`, is written in, as
/// settings name it: by its extension, the ones settings add (`added`)
/// first, else by its grammar's name.
pub(super) fn language_of(
    path: &Path,
    detected: Option<String>,
    added: &BTreeMap<String, String>,
) -> String {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    extension
        .and_then(|extension| {
            if let Some(language) = added.get(&extension) {
                return Some(language.clone());
            }
            LANGUAGES
                .iter()
                .find(|(known, _)| *known == extension)
                .map(|(_, language)| language.to_string())
        })
        .or(detected)
        .unwrap_or_else(|| "text".to_string())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_language_is_named_as_people_write_it() {
        assert_eq!(language_name("rust"), "Rust");
        assert_eq!(language_name("json"), "JSON");
        assert_eq!(language_name("common-lisp"), "Common Lisp");
        assert_eq!(language_name("cpp"), "C++");
    }
}
