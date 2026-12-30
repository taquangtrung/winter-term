//! The `latex` back-end: citation keys inside `\cite{…}`, labels inside
//! `\ref{…}`, environments inside `\begin{…}`, and commands after a `\`.
//! Where the cursor is comes from the LaTeX grammar's scopes ([`PLACES`]),
//! never from reading the text around it; what is offered comes from the
//! project's files: the entries of its `.bib` files, and the labels,
//! environments, and commands its `.tex` files define, the document's own
//! as typed.

use std::path::PathBuf;

use cherry::{
    CompletionAnswer, CompletionItem, CompletionKind, CompletionProvider, CompletionRequest,
    ScopedToken,
};

use super::bib::{self, Entry};
use super::project::{self, Cache};

// ========================================================================
// Constants
// ========================================================================

/// The places the cursor completes in, as the grammar scopes them, the
/// first that fits deciding.
const PLACES: [Place; 4] = [
    Place {
        after: None,
        offers: Offer::Citations,
        opens: &["punctuation.definition.arguments.begin", "meta.citation"],
        replaces: &["constant.other.reference.citation"],
        within: "meta.citation",
    },
    Place {
        after: None,
        offers: Offer::Labels,
        opens: &[
            "punctuation.definition.arguments.begin",
            "meta.reference.label",
        ],
        replaces: &["constant.other.reference.label"],
        within: "meta.reference.label",
    },
    Place {
        after: None,
        offers: Offer::Environments,
        opens: &["punctuation.definition.arguments.begin"],
        replaces: &["variable.parameter.function"],
        within: "meta.function.environment",
    },
    Place {
        after: Some(COMMAND_MARK),
        offers: Offer::Commands,
        opens: &[
            "punctuation.definition.function",
            "punctuation.definition.keyword",
        ],
        replaces: &["support.function", "keyword.control", "storage.type"],
        within: "",
    },
];

/// What starts a command.
const COMMAND_MARK: char = '\\';

/// What is typed that asks for completion at once: a command's start, an
/// argument's, and the next key in a list of them.
const TRIGGERS: [char; 3] = [COMMAND_MARK, '{', ','];

/// The commands that define a command, and an environment.
const DEFINES_COMMAND: [&str; 5] = [
    "newcommand",
    "renewcommand",
    "providecommand",
    "DeclareMathOperator",
    "def",
];
const DEFINES_ENVIRONMENT: [&str; 2] = ["newenvironment", "renewenvironment"];

/// The commands and environments every document has to hand, offered
/// beside a project's own.
const COMMANDS: [&str; 62] = [
    "alpha",
    "author",
    "begin",
    "beta",
    "bibliography",
    "bibliographystyle",
    "caption",
    "centering",
    "chapter",
    "cite",
    "citep",
    "citet",
    "date",
    "delta",
    "documentclass",
    "emph",
    "end",
    "epsilon",
    "eqref",
    "frac",
    "gamma",
    "hline",
    "hspace",
    "includegraphics",
    "input",
    "item",
    "label",
    "lambda",
    "ldots",
    "left",
    "maketitle",
    "mathbb",
    "mathbf",
    "mathcal",
    "mathrm",
    "newcommand",
    "noindent",
    "paragraph",
    "partial",
    "pi",
    "qquad",
    "quad",
    "ref",
    "right",
    "section",
    "sigma",
    "sqrt",
    "subsection",
    "subsubsection",
    "sum",
    "tableofcontents",
    "textbf",
    "textit",
    "texttt",
    "theta",
    "title",
    "today",
    "usepackage",
    "url",
    "vspace",
    "infty",
    "int",
];
const ENVIRONMENTS: [&str; 20] = [
    "abstract",
    "align",
    "align*",
    "center",
    "description",
    "document",
    "enumerate",
    "equation",
    "equation*",
    "figure",
    "figure*",
    "itemize",
    "minipage",
    "proof",
    "quote",
    "table",
    "tabular",
    "theorem",
    "lemma",
    "verbatim",
];

/// The extension of a project's LaTeX files, and of its bibliographies.
const TEX: &str = "tex";
const BIB: &str = "bib";

/// The source the menu names for the back-end's matches.
const SOURCE: &str = "latex";

// ========================================================================
// Data Structures
// ========================================================================

/// The `latex` back-end of a document at `path`.
#[derive(Debug)]
pub(crate) struct Latex {
    bibs: Cache<Vec<Entry>>,
    path: PathBuf,
    texs: Cache<TexFacts>,
}

/// One place a match completes in: what scope the cursor is within, the
/// scopes of the token a match replaces, those of a token after which
/// nothing is typed yet (an argument's `{`, a list's `,`), the char a
/// replaced token must follow, and what is offered there.
struct Place {
    after: Option<char>,
    offers: Offer,
    opens: &'static [&'static str],
    replaces: &'static [&'static str],
    within: &'static str,
}

/// What a place offers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Offer {
    Citations,
    Commands,
    Environments,
    Labels,
}

/// What one LaTeX file defines and names.
#[derive(Debug, Default, PartialEq)]
struct TexFacts {
    commands: Vec<String>,
    environments: Vec<String>,
    labels: Vec<String>,
}

// ========================================================================
// Latex
// ========================================================================

impl Latex {
    /// The back-end of the document at `path`, reading nothing yet.
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            bibs: Cache::default(),
            path,
            texs: Cache::default(),
        }
    }

    /// The matches `offer` makes, the document's own text `text` read as
    /// typed.
    fn offered(&self, offer: Offer, text: &str) -> Vec<CompletionItem> {
        let root = project::root_of(&self.path);
        if offer == Offer::Citations {
            let bibs = self
                .bibs
                .each(&project::files_with(&root, BIB).paths, bib::entries);
            return bibs
                .iter()
                .flat_map(|entries| entries.iter())
                .map(citation)
                .collect();
        }
        let mut facts = self
            .texs
            .each(&project::files_with(&root, TEX).paths, tex_facts);
        facts.insert(0, std::sync::Arc::new(tex_facts(text)));
        let (names, builtin, kind): (Vec<&String>, &[&str], _) = match offer {
            Offer::Labels => (
                facts.iter().flat_map(|f| &f.labels).collect(),
                &[],
                CompletionKind::Constant,
            ),
            Offer::Environments => (
                facts.iter().flat_map(|f| &f.environments).collect(),
                &ENVIRONMENTS,
                CompletionKind::Module,
            ),
            Offer::Commands => (
                facts.iter().flat_map(|f| &f.commands).collect(),
                &COMMANDS,
                CompletionKind::Function,
            ),
            Offer::Citations => unreachable!("answered above"),
        };
        let mut seen: Vec<&str> = Vec::new();
        for name in names
            .iter()
            .map(|name| name.as_str())
            .chain(builtin.iter().copied())
        {
            if !seen.contains(&name) {
                seen.push(name);
            }
        }
        seen.into_iter()
            .map(|name| CompletionItem::new(name).with_kind(kind))
            .collect()
    }
}

impl CompletionProvider for Latex {
    fn complete(&self, request: &CompletionRequest<'_>) -> CompletionAnswer {
        let Some(token) = request.token else {
            return CompletionAnswer::Items(Vec::new());
        };
        let before = |at: usize| {
            at.checked_sub(1)
                .and_then(|at| request.document.slice(at..at + 1).chars().next())
        };
        let Some((offer, start)) = place_of(token, request.offset, before) else {
            return CompletionAnswer::Items(Vec::new());
        };
        let typed = request.document.slice(start..request.offset);
        let text = request.document.slice(0..request.document.len_chars());
        let items = self
            .offered(offer, &text)
            .into_iter()
            .filter(|item| item.text.starts_with(&typed) && item.text != typed)
            .collect();
        CompletionAnswer::Replacing { items, start }
    }

    fn source(&self) -> Option<&str> {
        Some(SOURCE)
    }

    fn trigger_characters(&self) -> &[char] {
        &TRIGGERS
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What is offered at the cursor `offset`, just after `token`, and where
/// a match starts: at the token where it is one a match replaces, else at
/// the cursor where nothing is typed yet. `before` reads the char before
/// an offset.
fn place_of(
    token: &ScopedToken,
    offset: usize,
    before: impl Fn(usize) -> Option<char>,
) -> Option<(Offer, usize)> {
    let innermost = token.scopes.first()?;
    let names = |wanted: &str, scope: &str| {
        scope
            .strip_prefix(wanted)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    PLACES.iter().find_map(|place| {
        let within =
            place.within.is_empty() || token.scopes.iter().any(|scope| names(place.within, scope));
        if !within {
            return None;
        }
        if place.replaces.iter().any(|wanted| names(wanted, innermost))
            && place
                .after
                .is_none_or(|mark| before(token.range.start) == Some(mark))
        {
            return Some((place.offers, token.range.start));
        }
        let opened = place.opens.iter().any(|wanted| names(wanted, innermost));
        opened.then_some((place.offers, offset))
    })
}

/// An entry as a match: its key, its title beside it, its authors and
/// year as its documentation.
fn citation(entry: &Entry) -> CompletionItem {
    let item = CompletionItem::new(&entry.key).with_kind(CompletionKind::Constant);
    let item = match &entry.title {
        Some(title) => item.with_detail(title),
        None => item,
    };
    let about: Vec<&str> = [entry.author.as_deref(), entry.year.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    match about.is_empty() {
        true => item,
        false => item.with_documentation(about.join(", ")),
    }
}

/// What the LaTeX `text` defines and names: its labels, the environments
/// it defines or begins, and the commands it defines.
fn tex_facts(text: &str) -> TexFacts {
    let mut facts = TexFacts::default();
    let mut rest = text;
    while let Some(at) = rest.find(COMMAND_MARK) {
        rest = &rest[at + 1..];
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphabetic() || *c == '@')
            .collect();
        let after = &rest[name.len()..];
        let argument = || braced(after);
        match name.as_str() {
            "label" => facts.labels.extend(argument()),
            "begin" => facts.environments.extend(argument()),
            defines if DEFINES_ENVIRONMENT.contains(&defines) => {
                facts.environments.extend(argument())
            }
            defines if DEFINES_COMMAND.contains(&defines) => {
                let defined = after.trim_start().trim_start_matches('{').trim_start();
                if let Some(command) = defined.strip_prefix(COMMAND_MARK) {
                    let command: String = command
                        .chars()
                        .take_while(|c| c.is_ascii_alphabetic() || *c == '@')
                        .collect();
                    if !command.is_empty() {
                        facts.commands.push(command);
                    }
                }
            }
            _ => {}
        }
    }
    for list in [
        &mut facts.labels,
        &mut facts.environments,
        &mut facts.commands,
    ] {
        let mut seen = Vec::new();
        list.retain(|name| {
            !seen.contains(name) && {
                seen.push(name.clone());
                true
            }
        });
    }
    facts
}

/// The argument `text` opens with in braces, trimmed; `None` for none, or
/// an empty one.
fn braced(text: &str) -> Option<String> {
    let inside = text.trim_start().strip_prefix('{')?;
    let end = inside.find(['}', '\n'])?;
    let argument = inside[..end].trim();
    (!argument.is_empty()).then(|| argument.to_string())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text_range: std::ops::Range<usize>, scopes: &[&str]) -> ScopedToken {
        ScopedToken {
            range: text_range,
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
        }
    }

    #[test]
    fn test_the_grammar_s_scopes_say_what_is_offered_and_where_it_starts() {
        let no_char = |_| None;
        let key = token(
            10..14,
            &[
                "constant.other.reference.citation.latex",
                "meta.citation.latex",
            ],
        );
        assert_eq!(place_of(&key, 14, no_char), Some((Offer::Citations, 10)));
        let open = token(
            9..10,
            &[
                "punctuation.definition.arguments.begin.latex",
                "meta.citation.latex",
            ],
        );
        assert_eq!(
            place_of(&open, 10, no_char),
            Some((Offer::Citations, 10)),
            "nothing typed yet"
        );
        let comma = token(11..12, &["meta.citation.latex", "text.tex.latex"]);
        assert_eq!(place_of(&comma, 12, no_char), Some((Offer::Citations, 12)));
        let cite = token(5..9, &["keyword.control.cite.latex", "meta.citation.latex"]);
        assert_eq!(
            place_of(&cite, 9, |_| Some('\\')),
            Some((Offer::Commands, 5)),
            "the command's name is a command, not a key"
        );
        let label = token(
            5..8,
            &[
                "constant.other.reference.label.latex",
                "meta.reference.label.latex",
            ],
        );
        assert_eq!(place_of(&label, 8, no_char), Some((Offer::Labels, 5)));
        let environment = token(
            7..10,
            &[
                "variable.parameter.function.latex",
                "meta.function.environment.general.latex",
            ],
        );
        assert_eq!(
            place_of(&environment, 10, no_char),
            Some((Offer::Environments, 7))
        );
        let plain = token(0..4, &["text.tex.latex"]);
        assert_eq!(place_of(&plain, 4, no_char), None);
        let unmarked = token(0..3, &["support.function.general.tex"]);
        assert_eq!(
            place_of(&unmarked, 3, |_| Some('x')),
            None,
            "a command follows a backslash"
        );
    }

    #[test]
    fn test_a_file_s_labels_environments_and_defined_commands_are_found() {
        let text = "\\newcommand{\\R}{\\mathbb{R}}\n\\def\\eps{\\epsilon}\n\
                    \\newenvironment{claim}{}{}\n\\begin{figure}\\label{fig:a}\\end{figure}\n\
                    \\label{fig:a}\\label{}";
        let facts = tex_facts(text);
        assert_eq!(facts.labels, ["fig:a"]);
        assert_eq!(facts.environments, ["claim", "figure"]);
        assert_eq!(facts.commands, ["R", "eps"]);
    }
}
