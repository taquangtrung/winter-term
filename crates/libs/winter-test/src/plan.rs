//! The command that runs what is asked for: one shell line, as could be
//! typed in the project's folder.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::find::{Found, Language};
use crate::project::{Located, Project, python};
use crate::results::{Covers, Selection, Suite};

// ========================================================================
// Constants
// ========================================================================

/// What runs pytest: every test on a line of its own, whatever the
/// project's own options quiet, in pytest's own words.
const PYTEST: [&str; 5] = ["-m", "pytest", "-vv", "-p", "no:sugar"];

/// How long a command's names may be together: past it their whole suites
/// are run, since a shell takes only so long a line.
const MAX_NAMES: usize = 60_000;

/// The marks a pattern of Go's gives a meaning to.
const PATTERN_MARKS: &str = r"\.+*?()|[]{}^$";

// ========================================================================
// Data Structures
// ========================================================================

/// What is asked to run.
#[derive(Clone, Debug)]
pub enum Scope {
    /// The project's tests, in the language of the file in front.
    All(Option<PathBuf>),
    /// The test at a line.
    At(At),
    /// A file's tests.
    File(FileText),
    /// Tests known from an earlier run.
    These(Vec<Selection>),
}

/// A line of a file open for editing.
#[derive(Clone, Debug)]
pub struct At {
    /// The file.
    pub file: FileText,
    /// The line, from 1.
    pub line: u32,
}

/// A file open for editing, and its text there.
#[derive(Clone, Debug)]
pub struct FileText {
    /// Its path.
    pub path: PathBuf,
    /// Its text.
    pub text: String,
}

/// What a project wants its test command to have.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Options {
    /// More arguments.
    pub args: Vec<String>,
    /// Variables set for it.
    pub env: Vec<(String, String)>,
}

/// A run ready to be started.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The shell command line.
    pub command: String,
    /// What it takes in.
    pub covers: Covers,
    /// Variables set for it.
    pub env: Vec<(String, String)>,
    /// The project it is of, in whose folder it runs.
    pub project: Project,
}

/// Why there is nothing to run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// The cursor is in no test.
    NoTestHere,
    /// The file holds no tests.
    NoTestsInFile,
    /// Nothing says how the project is tested.
    NotAProject,
    /// The file's language is not one whose tests can be run.
    UnknownLanguage,
}

// ========================================================================
// Plan
// ========================================================================

impl Plan {
    /// How to run `scope` in the project at `root`, which wants `options`.
    /// As slow as asking Cargo what the workspace holds.
    pub fn new(root: &Path, scope: Scope, options: &Options) -> Result<Self, Refusal> {
        let (project, covers) = match scope {
            Scope::All(front) => {
                let of_front = front.as_deref().and_then(Language::of);
                let language = of_front.or_else(|| Project::language_of(root));
                let language = language.ok_or(Refusal::NotAProject)?;
                let near = front.as_deref().and_then(Path::parent).unwrap_or(root);
                let project = Project::open(language, root, root)
                    .or_else(|| Project::open(language, root, near));
                (project, Covers::All(language))
            }
            Scope::At(At { file, line }) => {
                let language = Language::of(&file.path).ok_or(Refusal::UnknownLanguage)?;
                let found = language.test_at(&file.text, line);
                let found = found.ok_or(Refusal::NoTestHere)?;
                in_file(root, language, &file.path, &[found])?
            }
            Scope::File(file) => {
                let language = Language::of(&file.path).ok_or(Refusal::UnknownLanguage)?;
                let found = language.tests_in(&file.text);
                if found.is_empty() {
                    return Err(Refusal::NoTestsInFile);
                }
                in_file(root, language, &file.path, &found)?
            }
            Scope::These(mut selections) => {
                let first = selections.first().ok_or(Refusal::NoTestHere)?;
                let (language, near) = (first.suite.language, first.suite.dir.clone());
                selections.retain(|selection| selection.suite.language == language);
                let project = Project::open(language, root, &near);
                (project, Covers::These(selections))
            }
        };
        let project = project.ok_or(Refusal::NotAProject)?;
        let covers = expressible(covers);
        // The options are for what the project is written in, not for a
        // tool beside it.
        let own = Project::language_of(root).is_none_or(|own| own == project.language());
        let options = match own {
            true => options.clone(),
            false => Options::default(),
        };
        Ok(Self {
            command: command(&project, root, &covers, &options.args),
            covers,
            env: options.env,
            project,
        })
    }
}

// ========================================================================
// Refusal
// ========================================================================

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoTestHere => "the cursor is in no test",
            Self::NoTestsInFile => "this file holds no tests",
            Self::NotAProject => "found no Cargo.toml, go.mod, or Python project to test",
            Self::UnknownLanguage => "tests are run in Rust, Python, and Go files",
        })
    }
}

// ========================================================================
// What a run takes in
// ========================================================================

/// The project `file` is in and `found` of its tests.
fn in_file(
    root: &Path,
    language: Language,
    file: &Path,
    found: &[Found],
) -> Result<(Option<Project>, Covers), Refusal> {
    let near = file.parent().unwrap_or(root);
    let project = Project::open(language, root, near).ok_or(Refusal::NotAProject)?;
    let located = project.locate(file).ok_or(Refusal::NotAProject)?;
    let selection = located.select(found);
    Ok((Some(project), Covers::These(vec![selection])))
}

/// `covers` as one command can say it: names apply to every suite the
/// command runs, so all of one means all of each.
fn expressible(mut covers: Covers) -> Covers {
    let Covers::These(selections) = &mut covers else {
        return covers;
    };
    let named: usize = selections
        .iter()
        .flat_map(|selection| &selection.names)
        .map(|name| name.len() + 1)
        .sum();
    let any_whole = selections.iter().any(|one| one.names.is_empty());
    // Python names each test with its file, so there both can be said.
    let separate = selections
        .iter()
        .all(|one| one.suite.language == Language::Python);
    // A documentation test's name has blanks, which Cargo splits it at:
    // the file it starts with is as near as can be asked for.
    let documentation = selections
        .iter()
        .filter(|one| one.suite.is_documentation())
        .count();
    let mixed = documentation > 0 && documentation < selections.len();
    if documentation == selections.len() {
        for selection in &mut *selections {
            selection.exact = false;
            for name in &mut selection.names {
                *name = name.split(" - ").next().unwrap_or(name).to_string();
            }
            selection.names.dedup();
        }
    }
    if named > MAX_NAMES || mixed || (any_whole && !separate) {
        for selection in selections {
            selection.names.clear();
        }
    }
    covers
}

impl Located {
    /// `found` of the file's tests, by their full names. Where a name is
    /// not settled, or stands for several tests, all it is part of are
    /// taken.
    pub fn select(&self, found: &[Found]) -> Selection {
        let prefix = self.prefix.as_deref();
        let exact = prefix.is_some() && !found.iter().any(|found| found.many);
        let names = found
            .iter()
            .map(|found| format!("{}{}", prefix.unwrap_or_default(), found.name))
            .collect();
        Selection {
            exact,
            names,
            suite: self.suite.clone(),
        }
    }
}

// ========================================================================
// Command lines
// ========================================================================

/// The command line that runs `covers` of `project`, with `args` more.
fn command(project: &Project, root: &Path, covers: &Covers, args: &[String]) -> String {
    let selections = match covers {
        Covers::All(_) => &[],
        Covers::These(selections) => selections.as_slice(),
    };
    let words = match project {
        Project::Go(module) => go_words(&module.dir, selections, args),
        Project::Python(dir) => python_words(dir, root, selections, args),
        Project::Rust(_) => cargo_words(selections, args),
    };
    let words: Vec<String> = words.iter().map(|word| shell_word(word)).collect();
    words.join(" ")
}

/// Cargo's command for `selections`, or for the whole workspace.
fn cargo_words(selections: &[Selection], args: &[String]) -> Vec<String> {
    let mut words = vec!["cargo".to_string(), "test".to_string()];
    words.extend(args.iter().cloned());
    words.push("--no-fail-fast".to_string());
    if selections.is_empty() {
        words.push("--workspace".to_string());
        return words;
    }
    let suites: Vec<&Suite> = selections.iter().map(|one| &*one.suite).collect();
    for suite in &suites {
        push_once(&mut words, &["--package", &suite.package]);
    }
    // Cargo runs documentation tests alone, or with everything else.
    let documentation = suites
        .iter()
        .filter(|suite| suite.is_documentation())
        .count();
    if documentation == 0 || documentation == suites.len() {
        for suite in &suites {
            let selector: Vec<&str> = suite.selector.iter().map(String::as_str).collect();
            push_once(&mut words, &selector);
        }
    }
    let mut names: Vec<String> = selections
        .iter()
        .flat_map(|one| one.names.clone())
        .collect();
    names.sort();
    names.dedup();
    if !names.is_empty() {
        words.push("--".to_string());
        if selections.iter().all(|one| one.exact) {
            words.push("--exact".to_string());
        }
        words.extend(names);
    }
    words
}

/// Add `more` to `words` unless it is there.
fn push_once(words: &mut Vec<String>, more: &[&str]) {
    if !words.windows(more.len()).any(|held| held == more) {
        words.extend(more.iter().map(ToString::to_string));
    }
}

/// Go's command for `selections`, or for the module at `dir`.
fn go_words(dir: &Path, selections: &[Selection], args: &[String]) -> Vec<String> {
    let mut words: Vec<String> = ["go", "test", "-v"].map(str::to_string).to_vec();
    words.extend(args.iter().cloned());
    if selections.is_empty() {
        words.push("./...".to_string());
        return words;
    }
    let names: Vec<&str> = selections
        .iter()
        .flat_map(|one| one.names.iter().map(String::as_str))
        .collect();
    if !names.is_empty() {
        let pattern = match names.as_slice() {
            // One subtest is asked for by each part of its name.
            [name] => {
                let parts: Vec<String> = name
                    .split('/')
                    .map(|part| format!("^{}$", literal(part)))
                    .collect();
                parts.join("/")
            }
            names => {
                let mut tests: Vec<&str> = names
                    .iter()
                    .filter_map(|name| name.split('/').next())
                    .collect();
                tests.sort_unstable();
                tests.dedup();
                format!("^({})$", tests.join("|"))
            }
        };
        words.extend(["-run".to_string(), pattern]);
    }
    for selection in selections {
        let within = selection.suite.dir.strip_prefix(dir).unwrap_or(dir);
        let within = within.to_string_lossy().replace('\\', "/");
        words.push(match within.as_str() {
            "" => ".".to_string(),
            within => format!("./{within}"),
        });
    }
    words
}

/// `text` as a pattern that stands for itself.
fn literal(text: &str) -> String {
    let mut pattern = String::new();
    for c in text.chars() {
        if PATTERN_MARKS.contains(c) {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern
}

/// pytest's command for `selections`, or for the project at `dir`.
fn python_words(dir: &Path, root: &Path, selections: &[Selection], args: &[String]) -> Vec<String> {
    let mut python = python(dir);
    if !python.is_absolute() {
        python = self::python(root);
    }
    let python = python.strip_prefix(dir).unwrap_or(&python);
    let mut words = vec![python.to_string_lossy().into_owned()];
    words.extend(PYTEST.map(str::to_string));
    words.extend(args.iter().cloned());
    for selection in selections {
        let file = &selection.suite.package;
        match selection.names.as_slice() {
            [] => words.push(file.clone()),
            names => words.extend(names.iter().map(|name| format!("{file}::{name}"))),
        }
    }
    words
}

/// `text` as one word of the shell's.
fn shell_word(text: &str) -> String {
    let is_plain = |c: char| c.is_alphanumeric() || "_-./:=,+@%".contains(c);
    if !text.is_empty() && text.chars().all(is_plain) {
        text.to_string()
    } else if cfg!(windows) {
        format!("\"{}\"", text.replace('"', "\\\""))
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// `names` of the suite of `package` that `selector` names.
    fn selection(language: Language, package: &str, selector: &str, names: &[&str]) -> Selection {
        Selection {
            exact: true,
            names: names.iter().map(ToString::to_string).collect(),
            suite: Arc::new(Suite {
                dir: Path::new("/w").join(package),
                language,
                package: package.to_string(),
                selector: selector.split_whitespace().map(str::to_string).collect(),
                source: None,
            }),
        }
    }

    /// The line that runs `selections` under Cargo.
    fn cargo(selections: &[Selection]) -> String {
        cargo_words(selections, &[]).join(" ")
    }

    #[test]
    fn test_cargo_is_told_the_suites_and_whole_names() {
        let rust = |package, selector, names| selection(Language::Rust, package, selector, names);
        assert_eq!(cargo(&[]), "cargo test --no-fail-fast --workspace");
        assert_eq!(
            cargo(&[rust("a", "--lib", &["m::one"])]),
            "cargo test --no-fail-fast --package a --lib -- --exact m::one"
        );
        let several = [
            rust("a", "--lib", &["m::one", "m::two"]),
            rust("a", "--test it", &["three"]),
            rust("b", "--lib", &["m::one"]),
        ];
        assert_eq!(
            cargo(&several),
            "cargo test --no-fail-fast --package a --package b --lib --test it \
             -- --exact m::one m::two three"
        );
        let mixed = [
            rust("a", "--lib", &["m::one"]),
            rust("a", "--doc", &["src/lib.rs - f (line 3)"]),
        ];
        assert!(!cargo(&mixed).contains("--doc"), "{}", cargo(&mixed));
    }

    #[test]
    fn test_a_whole_suite_beside_names_makes_all_of_them_whole() {
        let covers = |language| {
            expressible(Covers::These(vec![
                selection(language, "a", "", &[]),
                selection(language, "b", "", &["one"]),
            ]))
        };
        let names = |covers| match covers {
            Covers::These(selections) => selections[1].names.len(),
            Covers::All(_) => panic!("some, not all"),
        };
        assert_eq!(names(covers(Language::Rust)), 0);
        assert_eq!(names(covers(Language::Python)), 1);
    }

    #[test]
    fn test_documentation_tests_are_asked_for_by_their_file() {
        let doc = selection(
            Language::Rust,
            "a",
            "--doc",
            &["src/lib.rs - f (line 3)", "src/lib.rs - f (line 9)"],
        );
        let unit = selection(Language::Rust, "a", "--lib", &["m::one"]);
        let line = |selections| match expressible(Covers::These(selections)) {
            Covers::These(selections) => cargo(&selections),
            Covers::All(_) => panic!("some, not all"),
        };
        assert_eq!(
            line(vec![doc.clone()]),
            "cargo test --no-fail-fast --package a --doc -- src/lib.rs"
        );
        assert_eq!(
            line(vec![unit, doc]),
            "cargo test --no-fail-fast --package a",
            "one command cannot name both"
        );
    }

    #[test]
    fn test_go_is_told_the_tests_as_a_pattern_and_the_packages_as_folders() {
        let go = |package, names| selection(Language::Go, package, "", names);
        let line = |selections: &[Selection]| go_words(Path::new("/w"), selections, &[]).join(" ");
        assert_eq!(line(&[]), "go test -v ./...");
        assert_eq!(
            line(&[go("sub", &["TestA/x.y"])]),
            r"go test -v -run ^TestA$/^x\.y$ ./sub"
        );
        assert_eq!(
            line(&[
                go("", &["TestB", "TestA", "TestA/x"]),
                go("sub", &["TestB"])
            ]),
            "go test -v -run ^(TestA|TestB)$ . ./sub"
        );
    }

    #[test]
    fn test_a_word_with_marks_of_the_shell_s_is_quoted() {
        assert_eq!(shell_word("a::b-c.py"), "a::b-c.py");
        if cfg!(unix) {
            assert_eq!(shell_word("t[it's]"), r"'t[it'\''s]'");
        }
    }
}
