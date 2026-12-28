//! Which package and module a file's tests belong to: what a run's output
//! calls them, worked out from where the file is.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde_json::Value;

use crate::find::{Found, Language, rust_text};
use crate::results::{Place, Suite, TestId};

// ========================================================================
// Constants
// ========================================================================

/// The files that make a folder one pytest runs in.
const PYTHON_MARKERS: [&str; 5] = [
    "pyproject.toml",
    "pytest.ini",
    "tox.ini",
    "setup.cfg",
    "setup.py",
];

/// The Python found on the path.
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

/// Where a Python project keeps an interpreter of its own.
const PYTHONS: [&str; 4] = [
    ".venv/bin/python",
    "venv/bin/python",
    ".venv/Scripts/python.exe",
    "venv/Scripts/python.exe",
];

/// How the names of the files Go keeps tests in end.
const GO_TEST_FILE: &str = "_test.go";

// ========================================================================
// Data Structures
// ========================================================================

/// A project whose tests can be run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Project {
    /// A Go module.
    Go(GoModule),
    /// A folder pytest runs in.
    Python(PathBuf),
    /// A Cargo workspace.
    Rust(Workspace),
}

/// A Go module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoModule {
    /// Its folder.
    pub dir: PathBuf,
    /// Its path, as packages are imported by it.
    pub path: String,
}

/// A Cargo workspace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Workspace {
    /// Its folder, which its output names files from.
    pub dir: PathBuf,
    /// Its targets, those of one package together.
    pub targets: Vec<Target>,
}

/// One target of a Cargo package.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    /// Its package's folder.
    pub dir: PathBuf,
    /// Its name.
    pub name: String,
    /// Its package.
    pub package: String,
    /// The arguments that name it to Cargo.
    pub selector: Vec<String>,
    /// Its first file.
    pub source: PathBuf,
}

/// Where a file's tests are.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Located {
    /// What their full names start with, before their names in the file;
    /// `None` where the files do not settle it.
    pub prefix: Option<String>,
    /// Their suite.
    pub suite: Arc<Suite>,
}

// ========================================================================
// GoModule
// ========================================================================

impl GoModule {
    /// The suite of the package in `dir`.
    fn suite_in(&self, dir: &Path) -> Option<Suite> {
        let within = dir.strip_prefix(&self.dir).ok()?;
        let parts = within.components().map(|part| part.as_os_str());
        let mut package = self.path.clone();
        for part in parts {
            package.push('/');
            package.push_str(&part.to_string_lossy());
        }
        Some(Suite {
            dir: dir.to_path_buf(),
            language: Language::Go,
            package,
            selector: Vec::new(),
            source: None,
        })
    }

    /// The suite of the package imported as `package`.
    pub(crate) fn suite(&self, package: &str) -> Arc<Suite> {
        let within = package.strip_prefix(self.path.as_str());
        let within = within.unwrap_or_default().trim_start_matches('/');
        Arc::new(Suite {
            dir: match within {
                "" => self.dir.clone(),
                within => self.dir.join(within),
            },
            language: Language::Go,
            package: package.to_string(),
            selector: Vec::new(),
            source: None,
        })
    }
}

// ========================================================================
// Project
// ========================================================================

impl Project {
    /// The project of `language` that `near` is in, no higher than `root`.
    /// As slow as asking Cargo.
    pub fn open(language: Language, root: &Path, near: &Path) -> Option<Self> {
        match language {
            Language::Go => {
                let dir = nearest(near, "go.mod", root)?;
                let text = fs::read_to_string(dir.join("go.mod")).ok()?;
                let path = text.lines().find_map(|line| line.strip_prefix("module "))?;
                Some(Self::Go(GoModule {
                    path: path.trim().trim_matches('"').to_string(),
                    dir,
                }))
            }
            Language::Python => {
                let dirs = PYTHON_MARKERS
                    .iter()
                    .filter_map(|marker| nearest(near, marker, root));
                // The deepest: one project may sit inside another.
                let dir = dirs.max_by_key(|dir| dir.components().count());
                Some(Self::Python(dir.unwrap_or_else(|| root.to_path_buf())))
            }
            Language::Rust => {
                let dir = nearest(near, "Cargo.toml", root)?;
                Workspace::read(&cargo_metadata(&dir)?).map(Self::Rust)
            }
        }
    }

    /// The language of the project at `root`, as its files say.
    pub fn language_of(root: &Path) -> Option<Language> {
        let has = |name: &str| root.join(name).is_file();
        if has("Cargo.toml") {
            Some(Language::Rust)
        } else if has("go.mod") {
            Some(Language::Go)
        } else {
            let is_python = PYTHON_MARKERS.iter().any(|marker| has(marker));
            is_python.then_some(Language::Python)
        }
    }

    /// Where its tests are run.
    pub fn dir(&self) -> &Path {
        match self {
            Self::Go(module) => &module.dir,
            Self::Python(dir) => dir,
            Self::Rust(workspace) => &workspace.dir,
        }
    }

    /// What it is written in.
    pub fn language(&self) -> Language {
        match self {
            Self::Go(_) => Language::Go,
            Self::Python(_) => Language::Python,
            Self::Rust(_) => Language::Rust,
        }
    }

    /// Where the tests of `file` are. Reads the files that lead to it.
    pub fn locate(&self, file: &Path) -> Option<Located> {
        if Language::of(file) != Some(self.language()) {
            return None;
        }
        match self {
            Self::Go(module) => Some(Located {
                prefix: Some(String::new()),
                suite: Arc::new(module.suite_in(file.parent()?)?),
            }),
            Self::Python(dir) => Some(Located {
                prefix: Some(String::new()),
                suite: Arc::new(python_suite(dir, file)),
            }),
            Self::Rust(workspace) => {
                let target = workspace.target_of(file)?;
                Some(Located {
                    prefix: module_prefix(&target.source, file),
                    suite: Arc::new(target.suite()),
                })
            }
        }
    }
}

// ========================================================================
// Target
// ========================================================================

impl Target {
    /// Its tests.
    pub fn suite(&self) -> Suite {
        Suite {
            dir: self.dir.clone(),
            language: Language::Rust,
            package: self.package.clone(),
            selector: self.selector.clone(),
            source: Some(self.source.clone()),
        }
    }

    /// Whether it is its package's library.
    pub fn is_library(&self) -> bool {
        self.selector.len() == 1
    }
}

// ========================================================================
// TestId
// ========================================================================

impl TestId {
    /// The line that names it, looked for in its project's files.
    pub fn find(&self) -> Option<Place> {
        let named = |path: PathBuf, name: &str| {
            let text = fs::read_to_string(&path).ok()?;
            let found = self.suite.language.tests_in(&text);
            let found = found.iter().find(|found| is_named(found, name))?;
            Some(Place {
                line: found.line,
                path,
            })
        };
        match self.suite.language {
            Language::Go => {
                let files = fs::read_dir(&self.suite.dir).ok()?;
                let mut files: Vec<PathBuf> = files
                    .filter_map(|entry| Some(entry.ok()?.path()))
                    .filter(|path| path.to_string_lossy().ends_with(GO_TEST_FILE))
                    .collect();
                files.sort();
                files.into_iter().find_map(|path| named(path, &self.name))
            }
            Language::Python => named(self.suite.source.clone()?, &self.name),
            Language::Rust if self.suite.is_documentation() => {
                documented_at(&self.name, &self.suite.dir)
            }
            Language::Rust => {
                let source = self.suite.source.as_ref()?;
                // The deepest file its name can be in first.
                let parts: Vec<&str> = self.name.split("::").collect();
                (0..parts.len()).rev().find_map(|modules| {
                    let file = module_file(source, &parts[..modules])?;
                    named(file, &parts[modules..].join("::"))
                })
            }
        }
    }
}

// ========================================================================
// Workspace
// ========================================================================

impl Workspace {
    /// The workspace Cargo's `metadata` tells of.
    fn read(metadata: &Value) -> Option<Self> {
        let text = |value: &Value, name: &str| Some(value.get(name)?.as_str()?.to_string());
        let mut targets = Vec::new();
        for package in members(metadata.get("packages")) {
            let manifest = PathBuf::from(text(package, "manifest_path")?);
            for target in members(package.get("targets")) {
                let name = text(target, "name")?;
                let is = |kind: &str| members(target.get("kind")).any(|it| it == kind);
                let kinds = ["bin", "test", "example", "bench"];
                if is("custom-build") {
                    continue;
                }
                let selector = match kinds.into_iter().find(|kind| is(kind)) {
                    Some(kind) => vec![format!("--{kind}"), name.clone()],
                    None => vec!["--lib".to_string()],
                };
                targets.push(Target {
                    dir: manifest.parent()?.to_path_buf(),
                    name,
                    package: text(package, "name")?,
                    selector,
                    source: PathBuf::from(text(target, "src_path")?),
                });
            }
        }
        Some(Self {
            dir: PathBuf::from(text(metadata, "workspace_root")?),
            targets,
        })
    }

    /// The target whose tests `file` holds: the one it is the first file
    /// of, else the one whose first file sits nearest over it, a library
    /// before a program.
    pub fn target_of(&self, file: &Path) -> Option<&Target> {
        // The deepest package over the file: one may sit inside another.
        let dir = self
            .targets
            .iter()
            .map(|target| target.dir.as_path())
            .filter(|dir| file.starts_with(dir))
            .max_by_key(|dir| dir.components().count())?;
        self.targets
            .iter()
            .filter(|target| target.dir == dir)
            .filter_map(|target| {
                let over = target.source.parent()?;
                file.starts_with(over).then(|| {
                    let deep = over.components().count();
                    let rank = (target.source == file, deep, target.is_library());
                    (rank, target)
                })
            })
            .max_by_key(|(rank, _)| *rank)
            .map(|(_, target)| target)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What Cargo says of the workspace `dir` is in.
pub fn cargo_metadata(dir: &Path) -> Option<Value> {
    let output = Command::new("cargo")
        .args(["metadata", "--no-deps", "--offline", "--format-version=1"])
        .current_dir(dir)
        .env_remove("RUSTUP_TOOLCHAIN")
        .output()
        .ok()?;
    serde_json::from_slice(&output.stdout).ok()
}

/// The members of the list `value`, if it is one.
pub fn members(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

/// The nearest folder at or over `dir` with `marker`, no higher than
/// `root` where `dir` is in it.
pub fn nearest(dir: &Path, marker: &str, root: &Path) -> Option<PathBuf> {
    let from = match dir.starts_with(root) {
        true => dir,
        false => root,
    };
    from.ancestors()
        .take_while(|dir| dir.starts_with(root))
        .find(|dir| dir.join(marker).is_file())
        .map(Path::to_path_buf)
}

/// The Python that runs the project at `root`: its own, else the one
/// Winter was started under, else whichever is on the path.
pub fn python(root: &Path) -> PathBuf {
    let own = PYTHONS.iter().map(|python| root.join(python));
    let active = std::env::var_os("VIRTUAL_ENV")
        .into_iter()
        .map(|dir| Path::new(&dir).join("bin/python"));
    own.chain(active)
        .find(|python| python.is_file())
        .unwrap_or_else(|| PathBuf::from(PYTHON))
}

/// The suite of the Python file `file` of the project at `dir`.
pub(crate) fn python_suite(dir: &Path, file: &Path) -> Suite {
    let within = file.strip_prefix(dir).unwrap_or(file);
    Suite {
        dir: dir.to_path_buf(),
        language: Language::Python,
        package: within.to_string_lossy().replace('\\', "/"),
        selector: Vec::new(),
        source: Some(file.to_path_buf()),
    }
}

/// Whether the test a run calls `name` is `found`, or a case of it.
fn is_named(found: &Found, name: &str) -> bool {
    let plain = name.split(['[', '/']).next().unwrap_or(name);
    let case = plain.strip_prefix(found.name.as_str());
    case.is_some_and(|rest| rest.is_empty() || (found.many && rest.starts_with("::")))
}

/// The line a documentation test's `name` gives, in the package at `dir`.
fn documented_at(name: &str, dir: &Path) -> Option<Place> {
    let (file, rest) = name.split_once(" - ")?;
    let line = rest.rsplit_once("(line ")?.1.split(')').next()?;
    // The name counts from the workspace, which is at or over the package.
    let path = dir.ancestors().map(|over| over.join(file));
    Some(Place {
        line: line.parse().ok()?,
        path: path.into_iter().find(|path| path.is_file())?,
    })
}

/// What the names of the tests of `file` start with, in the target whose
/// first file is `source`; `None` where a module on the way is not simply
/// declared, so its name cannot be told from its file's.
fn module_prefix(source: &Path, file: &Path) -> Option<String> {
    if source == file {
        return Some(String::new());
    }
    let within = file.strip_prefix(source.parent()?).ok()?.with_extension("");
    let mut modules: Vec<String> = within
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    if modules.last().is_some_and(|last| last == "mod") {
        modules.pop();
    }
    let names: Vec<&str> = modules.iter().map(String::as_str).collect();
    for at in 0..names.len() {
        let text = fs::read_to_string(module_file(source, &names[..at])?).ok()?;
        let declared = rust_text(&text).modules;
        let mut declared = declared.iter().filter(|module| module.name == names[at]);
        if declared.next().is_none_or(|module| module.placed) {
            return None;
        }
    }
    Some(names.iter().map(|name| format!("{name}::")).collect())
}

/// The file of the module `modules` leads to from the crate whose first
/// file is `source`.
fn module_file(source: &Path, modules: &[&str]) -> Option<PathBuf> {
    let Some((last, over)) = modules.split_last() else {
        return Some(source.to_path_buf());
    };
    let dir = over
        .iter()
        .fold(source.parent()?.to_path_buf(), |dir, name| dir.join(name));
    [
        dir.join(format!("{last}.rs")),
        dir.join(last).join("mod.rs"),
    ]
    .into_iter()
    .find(|file| file.is_file())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The files of a crate, written to a folder of `test`'s own.
    fn written(test: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("winter-test-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (path, text) in files {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().expect("in a folder")).expect("made");
            fs::write(path, text).expect("written");
        }
        dir
    }

    /// The workspace at `dir` with a library, a program, and a test.
    fn workspace(dir: &Path) -> Workspace {
        let source = |path: &str| dir.join(path);
        let metadata = json!({"workspace_root": dir, "packages": [{
            "name": "p-q", "manifest_path": dir.join("Cargo.toml"), "targets": [
                {"name": "p-q", "kind": ["bin"], "src_path": source("src/main.rs")},
                {"name": "p_q", "kind": ["lib"], "src_path": source("src/lib.rs")},
                {"name": "it", "kind": ["test"], "src_path": source("tests/it.rs")},
                {"name": "build", "kind": ["custom-build"], "src_path": source("build.rs")},
            ],
        }]});
        Workspace::read(&metadata).expect("reads")
    }

    #[test]
    fn test_a_file_s_tests_are_in_the_nearest_target_over_it() {
        let workspace = workspace(Path::new("/w/p"));
        let of = |file: &str| {
            let target = workspace.target_of(Path::new(file)).expect("found");
            target.selector.join(" ")
        };
        assert_eq!(of("/w/p/src/a/b.rs"), "--lib");
        assert_eq!(of("/w/p/src/main.rs"), "--bin p-q");
        assert_eq!(of("/w/p/tests/it.rs"), "--test it");
        assert_eq!(workspace.target_of(Path::new("/w/other/a.rs")), None);
    }

    #[test]
    fn test_a_file_s_module_is_known_only_where_it_is_simply_declared() {
        let test = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn test_it() {}\n}\n";
        let dir = written(
            "modules",
            &[
                ("src/lib.rs", "mod a;\n#[path = \"odd.rs\"]\nmod named;\n"),
                ("src/a/mod.rs", "pub mod b;\n"),
                ("src/a/b.rs", test),
                ("src/odd.rs", test),
            ],
        );
        let project = Project::Rust(workspace(&dir));
        let prefix = |file: &str| project.locate(&dir.join(file)).expect("found").prefix;
        assert_eq!(prefix("src/lib.rs").as_deref(), Some(""));
        assert_eq!(prefix("src/a/mod.rs").as_deref(), Some("a::"));
        assert_eq!(prefix("src/a/b.rs").as_deref(), Some("a::b::"));
        assert_eq!(prefix("src/odd.rs"), None, "its name is not its file's");

        let located = project.locate(&dir.join("src/a/b.rs")).expect("found");
        let id = TestId {
            name: "a::b::tests::test_it".to_string(),
            suite: located.suite,
        };
        let place = id.find().expect("found");
        assert_eq!((place.path, place.line), (dir.join("src/a/b.rs"), 4));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_a_case_is_found_at_the_test_it_is_of() {
        let dir = written(
            "cases",
            &[
                ("a_test.go", "package a\n\nfunc TestTable(t *T) {\n}\n"),
                ("t.py", "def test_words(word):\n    pass\n"),
            ],
        );
        let module = GoModule {
            dir: dir.clone(),
            path: "x.com/a".to_string(),
        };
        let line = |suite: Arc<Suite>, name: &str| {
            let id = TestId {
                name: name.to_string(),
                suite,
            };
            id.find().map(|place| place.line)
        };
        assert_eq!(line(module.suite("x.com/a"), "TestTable/one"), Some(3));
        let python = Arc::new(python_suite(&dir, &dir.join("t.py")));
        assert_eq!(line(python, "test_words[a b]"), Some(1));
        let _ = fs::remove_dir_all(dir);
    }
}
