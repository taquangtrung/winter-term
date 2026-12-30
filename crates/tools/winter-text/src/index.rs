//! The definitions of a project's files, as their grammars scope them: an
//! index by name of the functions, types, modules, and sections each file
//! defines, without a language server. It is name-based, so a name defined
//! twice is found twice, to pick from.
//!
//! Nothing is read until asked. A file is read once and again only after it
//! changed, each read keeping what it defines, so asking again costs a look
//! at each file's time. One index serves a project, shared by every asker.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use cherry::syntax::DefinedName;
use winter_base::project;

// ========================================================================
// Constants
// ========================================================================

/// The largest file read, in bytes: past it a file is generated or data,
/// not what anyone looks a definition up in.
const LARGEST_FILE: u64 = 1024 * 1024;

/// What starts the scope each kind of definition is scoped with, left out
/// of the kind shown.
const KIND_PREFIX: &str = "entity.name.";

/// The kind every definition in a file of these extensions is, where its
/// grammar's scope would mislead: a BibTeX key is scoped as a type.
const KINDS_BY_EXTENSION: [(&str, &str); 1] = [("bib", "entry")];

/// The most places a name's mentions list, so a common one fills no
/// picker.
const MENTION_LIMIT: usize = 500;

// ========================================================================
// Data Structures
// ========================================================================

/// One place a name is written: where, as a mention of it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Mention {
    /// Its char column, from 1.
    pub column: usize,
    /// Its line, from 1.
    pub line: usize,
    /// The file it is in.
    pub path: PathBuf,
}

/// The places a name is written, as far as they are listed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Mentions {
    /// Whether the name is written in more places than these.
    pub more: bool,
    /// The places, a file at a time.
    pub places: Vec<Mention>,
}

/// What a file defines, and when it was changed as read.
type Read = (SystemTime, Arc<Vec<DefinedName>>);

/// The definitions of one project's files.
#[derive(Debug)]
pub struct Index {
    /// What each file read defines, by its path from the root, and when it
    /// was changed as read.
    files: Mutex<HashMap<String, Read>>,
    root: PathBuf,
}

/// One definition found: what it names, its kind, and where it is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Symbol {
    /// Its char column, from 1.
    pub column: usize,
    /// What it is, shown beside it: `function`, `type`, `section`.
    pub kind: &'static str,
    /// Its line, from 1.
    pub line: usize,
    /// The name, as written.
    pub name: String,
    /// The file it is in.
    pub path: PathBuf,
}

// ========================================================================
// Index
// ========================================================================

impl Index {
    /// The index of the project at `root`, shared with every other asker of
    /// it.
    pub fn of(root: &Path) -> Arc<Self> {
        static INDEXES: OnceLock<Mutex<HashMap<PathBuf, Arc<Index>>>> = OnceLock::new();
        let indexes = INDEXES.get_or_init(Mutex::default);
        let mut indexes = indexes.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(indexes.entry(root.to_path_buf()).or_insert_with(|| {
            Arc::new(Self {
                files: Mutex::default(),
                root: root.to_path_buf(),
            })
        }))
    }

    /// Where the project is.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The definitions of every file of the project, as the file picker
    /// lists them, handed to `each` a file at a time, each file read again
    /// only once changed; `None` when nothing could list the files. Slow
    /// the first time, for a large project: run it off the window's thread.
    pub fn each_file(&self, mut each: impl FnMut(Vec<Symbol>)) -> Option<()> {
        let files = project::files(&self.root)?;
        for relative in &files {
            let symbols = self.symbols_of(relative);
            if !symbols.is_empty() {
                each(symbols);
            }
        }
        self.forget_all_but(&files);
        Some(())
    }

    /// Where `name` is defined in the project: the files that hold it as a
    /// word, searched for it, read for what they define. Quick, a search
    /// and a few files read, for a key to wait on.
    pub fn defining(&self, name: &str) -> Vec<Symbol> {
        project::files_naming(&self.root, name)
            .iter()
            .flat_map(|relative| self.symbols_of(relative))
            .filter(|symbol| symbol.name == name)
            .collect()
    }

    /// Where `name` is written as a whole word across the project, at most
    /// [`MENTION_LIMIT`] places: every use, by name rather than by meaning,
    /// as a search finds them.
    pub fn mentions(&self, name: &str) -> Mentions {
        let mut found = Mentions::default();
        for relative in project::files_naming(&self.root, name) {
            let path = self.root.join(&relative);
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            for (line, row) in text.lines().enumerate() {
                for column in word_columns(row, name) {
                    if found.places.len() == MENTION_LIMIT {
                        found.more = true;
                        return found;
                    }
                    found.places.push(Mention {
                        column: column + 1,
                        line: line + 1,
                        path: path.clone(),
                    });
                }
            }
        }
        found
    }

    /// What the file at `relative` defines, read again only once changed.
    fn symbols_of(&self, relative: &str) -> Vec<Symbol> {
        let path = self.root.join(relative);
        let Ok(meta) = fs::metadata(&path) else {
            return Vec::new();
        };
        let changed = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let kept = self
            .files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(relative)
            .filter(|(seen, _)| *seen == changed)
            .map(|(_, names)| Arc::clone(names));
        let names = kept.unwrap_or_else(|| {
            let names = match meta.len() <= LARGEST_FILE {
                true => read_names(&path),
                false => Vec::new(),
            };
            let names = Arc::new(names);
            self.files
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(relative.to_string(), (changed, Arc::clone(&names)));
            names
        });
        let file_kind = path.extension().and_then(|extension| {
            KINDS_BY_EXTENSION
                .iter()
                .find(|(known, _)| extension == *known)
                .map(|(_, kind)| *kind)
        });
        names
            .iter()
            .map(|defined| Symbol {
                column: defined.column + 1,
                kind: file_kind.unwrap_or_else(|| {
                    defined
                        .kind
                        .strip_prefix(KIND_PREFIX)
                        .unwrap_or(defined.kind)
                }),
                line: defined.line + 1,
                name: defined.name.clone(),
                path: path.clone(),
            })
            .collect()
    }

    /// Forgets the files read that the project no longer has.
    fn forget_all_but(&self, files: &[String]) {
        let mut kept = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|relative, _| files.binary_search(relative).is_ok());
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The char columns, from 0, where `name` stands as a whole word in `row`:
/// no letter, digit, or underscore on either side.
fn word_columns(row: &str, name: &str) -> Vec<usize> {
    let named = |c: char| c.is_alphanumeric() || c == '_';
    row.match_indices(name)
        .filter(|(at, _)| {
            let before = row[..*at].chars().next_back();
            let after = row[at + name.len()..].chars().next();
            !before.is_some_and(named) && !after.is_some_and(named)
        })
        .map(|(at, _)| row[..at].chars().count())
        .collect()
}

/// What the file at `path` defines; nothing for one that is not text, or
/// in no language with a grammar.
fn read_names(path: &Path) -> Vec<DefinedName> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    winter_syntax::grammars()
        .names(path, &text)
        .unwrap_or_default()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A project of its own for the test `name`: a repository holding
    /// `files`, each its path and its text.
    fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("winter-index-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("made");
        for (path, text) in files {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().expect("a folder")).expect("made");
            fs::write(path, text).expect("written");
        }
        let init = winter_base::process::command("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status();
        assert!(init.is_ok_and(|status| status.success()), "git init");
        dir
    }

    #[test]
    fn test_a_name_s_mentions_are_its_whole_words_only() {
        assert_eq!(word_columns("parse(parser, é parse)", "parse"), [0, 16]);
        let dir = project("mentions", &[("a.rs", "fn parse() {}\nlet x = parse();\n")]);
        let found = Index::of(&dir).mentions("parse");
        let places: Vec<(usize, usize)> =
            found.places.iter().map(|at| (at.line, at.column)).collect();
        assert_eq!(places, [(1, 4), (2, 9)]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_mentions_past_the_limit_are_said_to_be_left_out() {
        let full = "parse\n".repeat(MENTION_LIMIT);
        let over = "other\n".repeat(MENTION_LIMIT + 1);
        let dir = project("many-mentions", &[("a.rs", &full), ("b.rs", &over)]);
        let index = Index::of(&dir);
        let (all, cut) = (index.mentions("parse"), index.mentions("other"));
        assert_eq!((all.places.len(), all.more), (MENTION_LIMIT, false));
        assert_eq!((cut.places.len(), cut.more), (MENTION_LIMIT, true));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_name_is_found_where_it_is_defined_not_where_it_is_used() {
        let dir = project(
            "defining",
            &[
                ("src/a.rs", "pub fn parse() {}\n"),
                ("src/b.rs", "fn other() {\n    parse();\n}\n"),
                ("notes.md", "# Parse\n"),
                ("refs.bib", "@article{parse-2020,}\n"),
            ],
        );
        let index = Index::of(&dir);
        let found = index.defining("parse");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].path, dir.join("src/a.rs"));
        assert_eq!((found[0].line, found[0].column), (1, 8));
        assert_eq!(found[0].kind, "function");
        let mut all = Vec::new();
        index
            .each_file(|symbols| all.extend(symbols))
            .expect("listed");
        let names: Vec<&str> = all.iter().map(|symbol| symbol.name.as_str()).collect();
        assert!(
            names.contains(&"other") && names.contains(&"parse"),
            "{names:?}"
        );
        let entry = all.iter().find(|symbol| symbol.name == "parse-2020");
        assert_eq!(entry.map(|symbol| symbol.kind), Some("entry"));
        let _ = fs::remove_dir_all(&dir);
    }
}
