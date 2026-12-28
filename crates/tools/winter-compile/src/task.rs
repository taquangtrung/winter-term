//! What can be built, and how: the tasks a project names in
//! `.winter/tasks.darl`, the ones its files make obvious (a `Cargo.toml`
//! builds with cargo, a `Makefile` with make, a LaTeX document with
//! latexmk), and the command last run there.
//!
//! The project file is a list of named shell commands, each run in the
//! project's root or in the directory `cwd` names. `default = true` marks
//! the one a project builds with until another is chosen, `on-save = true`
//! one run whenever a file of the project is saved in Winter, and `env`
//! sets variables for it:
//!
//! ```text
//! tasks = [
//!   { name = "build", command = "cargo build --workspace", default = true }
//!   { name = "check", command = "cargo check", on-save = true }
//!   { name = "docs", command = "make html", cwd = "docs", env = { SPHINXOPTS = "-W" } }
//! ]
//! ```
//!
//! Beside them, `tests` says what the command that runs the project's
//! tests is given more of:
//!
//! ```text
//! tests = { args = ["--config", ".cargo/local.toml"], env = { RUST_BACKTRACE = 1 } }
//! ```

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};

use winter_model::darl_file;

use super::tex::latex_command;
use winter_model::editor::BuildStart;
use winter_test::Options;

// ========================================================================
// Constants
// ========================================================================

/// The project's own task list, under its root.
pub const PROJECT_TASKS: &str = ".winter/tasks.darl";

/// The makefiles GNU make reads, in its order.
const MAKEFILES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];

/// The `package.json` scripts offered as tasks, where a project has them.
const NPM_SCRIPTS: [&str; 3] = ["build", "test", "lint"];

/// Each project kind's fixer, by the files that make a project one, the
/// first found winning. Cargo's fixes go in over edits not yet committed.
const FIXERS: [(&[&str], &str); 3] = [
    (&["Cargo.toml"], "cargo fix --allow-dirty --allow-staged"),
    (&["go.mod"], "go fix ./..."),
    (
        &["pyproject.toml", "ruff.toml", ".ruff.toml"],
        "ruff check --fix .",
    ),
];

/// The shell a task's command line is handed to.
#[cfg(unix)]
const SHELL: (&str, &str) = ("sh", "-c");
#[cfg(windows)]
const SHELL: (&str, &str) = ("cmd", "/C");

// ========================================================================
// Data Structures
// ========================================================================

/// A project's task list as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskFile {
    #[serde(default)]
    tasks: Vec<TaskEntry>,
    #[serde(default)]
    tests: TestsEntry,
}

/// What running the tests is given, as written.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TestsEntry {
    args: Vec<String>,
    env: Env,
}

/// One task of the list as written.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct TaskEntry {
    command: String,
    cwd: Option<String>,
    #[serde(default)]
    default: bool,
    #[serde(default)]
    env: Env,
    name: String,
    #[serde(default)]
    on_save: bool,
}

/// A task's environment variables, in the order the list writes them.
#[derive(Default)]
struct Env(Vec<(String, EnvValue)>);

/// Reads an [`Env`]'s entries in order.
struct EnvEntries;

/// An environment variable's value: text, or a number or switch written
/// as itself.
#[derive(Deserialize)]
#[serde(untagged)]
enum EnvValue {
    Text(String),
    Number(i64),
    Switch(bool),
}

/// One command a build can be run with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Task {
    /// The shell command line.
    pub command: String,
    /// Whether the project builds with it until another is chosen.
    pub default: bool,
    /// Where it runs.
    pub dir: PathBuf,
    /// The LaTeX document it builds, whose log is read once it is done and
    /// whose PDF it makes.
    pub document: Option<PathBuf>,
    /// Variables set for it over Winter's own environment.
    pub env: Vec<(String, String)>,
    /// What the task is called in a list of them.
    pub name: String,
    /// Whether saving a file of the project runs it.
    pub on_save: bool,
    /// Whether it runs tests, whose results are read out of its output: how
    /// it ended is told by them, and no failure is jumped to.
    pub tests: bool,
}

// ========================================================================
// Task
// ========================================================================

impl Task {
    /// A shell command run in `dir`, named for itself.
    pub fn shell(command: impl Into<String>, dir: PathBuf) -> Self {
        let command = command.into();
        Self {
            name: command.clone(),
            command,
            default: false,
            dir,
            document: None,
            env: Vec::new(),
            on_save: false,
            tests: false,
        }
    }

    /// The build of the LaTeX document `root`, run beside it with
    /// `command`.
    pub fn latex(command: &str, root: &Path) -> Self {
        let dir = root.parent().map_or_else(PathBuf::new, Path::to_path_buf);
        let name = root
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().to_string());
        Self {
            command: latex_command(command, root),
            default: false,
            dir,
            document: Some(root.to_path_buf()),
            env: Vec::new(),
            name: format!("LaTeX: {name}"),
            on_save: false,
            tests: false,
        }
    }

    /// The same task with another command line, as typed over it, in the
    /// same directory and environment. A typed command that no longer runs
    /// the document's build is a plain shell command.
    pub fn with_command(&self, command: String) -> Self {
        if command == self.command {
            return self.clone();
        }
        Self {
            env: self.env.clone(),
            ..Self::shell(command, self.dir.clone())
        }
    }

    /// The build as the host knows it, in the project at `root`.
    pub fn build_start(&self, root: &Path) -> BuildStart {
        BuildStart {
            command: self.command.clone(),
            dir: self.dir.clone(),
            root: root.to_path_buf(),
        }
    }

    /// The program and its arguments: the shell, handed the command line.
    pub fn argv(&self) -> (String, Vec<String>) {
        (
            SHELL.0.to_string(),
            vec![SHELL.1.to_string(), self.command.clone()],
        )
    }
}

// ========================================================================
// Env
// ========================================================================

impl Env {
    /// Each variable and its value as text.
    fn values(self) -> Vec<(String, String)> {
        let text = |(name, value)| {
            let value = match value {
                EnvValue::Text(text) => text,
                EnvValue::Number(number) => number.to_string(),
                EnvValue::Switch(on) => on.to_string(),
            };
            (name, value)
        };
        self.0.into_iter().map(text).collect()
    }
}

impl<'de> Deserialize<'de> for Env {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(EnvEntries)
    }
}

impl<'de> Visitor<'de> for EnvEntries {
    type Value = Env;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("variables and their values")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Env, A::Error> {
        let mut entries = Vec::new();
        while let Some(entry) = map.next_entry()? {
            entries.push(entry);
        }
        Ok(Env(entries))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The tasks a build could start with in `root`, most likely first: the
/// LaTeX document `file` belongs to, the project's own list, then the ones
/// its files make obvious. A task list that cannot be read is reported
/// beside what could be found.
pub fn tasks_for(root: &Path, file: Option<&Path>, latex: &str) -> (Vec<Task>, Option<String>) {
    let mut tasks = Vec::new();
    if let Some(file) = file.filter(|file| winter_synctex::is_tex(file)) {
        tasks.push(Task::latex(latex, &winter_synctex::root_of(file)));
    }
    let problem = match project_tasks(root) {
        Ok(listed) => {
            tasks.extend(listed);
            None
        }
        Err(problem) => Some(problem),
    };
    for task in detected_tasks(root) {
        if !tasks
            .iter()
            .any(|known| known.command == task.command && known.dir == task.dir)
        {
            tasks.push(task);
        }
    }
    (tasks, problem)
}

/// The tasks `root`'s `.winter/tasks.darl` lists, none where it has no such
/// file, and why not where the file cannot be read.
pub fn project_tasks(root: &Path) -> Result<Vec<Task>, String> {
    let Some(file) = task_file(root)? else {
        return Ok(Vec::new());
    };
    Ok(file
        .tasks
        .into_iter()
        .map(|entry| listed_task(entry, root))
        .collect())
}

/// What `root`'s `.winter/tasks.darl` has the tests run with, and why not
/// where the file cannot be read.
pub fn test_options(root: &Path) -> Result<Options, String> {
    let tests = task_file(root)?.map(|file| file.tests).unwrap_or_default();
    Ok(Options {
        args: tests.args,
        env: tests.env.values(),
    })
}

/// `root`'s `.winter/tasks.darl`, where it has one.
fn task_file(root: &Path) -> Result<Option<TaskFile>, String> {
    let path = root.join(PROJECT_TASKS);
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok(None);
    };
    let said = |problem: darl_file::ConfigProblem| {
        format!(
            "{}: line {}: {}",
            path.display(),
            problem.line,
            problem.message
        )
    };
    let root_value = darl_file::read(&text).map_err(said)?;
    darl_file::deserialize(&root_value, &text)
        .map(Some)
        .map_err(said)
}

/// A task as the list writes it.
fn listed_task(entry: TaskEntry, root: &Path) -> Task {
    let env = entry.env.values();
    Task {
        command: entry.command,
        default: entry.default,
        dir: entry
            .cwd
            .map_or_else(|| root.to_path_buf(), |cwd| root.join(cwd)),
        document: None,
        env,
        name: entry.name,
        on_save: entry.on_save,
        tests: false,
    }
}

/// The builds `root`'s files make obvious.
pub fn detected_tasks(root: &Path) -> Vec<Task> {
    let has = |name: &str| root.join(name).is_file();
    let mut tasks = Vec::new();
    let mut add = |command: &str| tasks.push(Task::shell(command, root.to_path_buf()));
    if has("Cargo.toml") {
        add("cargo build");
        add("cargo test");
        add("cargo clippy --all-targets");
    }
    if MAKEFILES.iter().any(|name| has(name)) {
        add("make -k");
    }
    if has("go.mod") {
        add("go build ./...");
        add("go test ./...");
    }
    for script in npm_scripts(root) {
        add(&format!("npm run {script}"));
    }
    if has("latexmkrc") || has(".latexmkrc") {
        add("latexmk");
    }
    tasks
}

/// What fixes in place the problems `root`'s own tools know how to fix, as
/// its files make obvious: the compiler's suggestions for Rust and Go, the
/// linter's for Python. `None` for a project with no such tool.
pub fn fixer(root: &Path) -> Option<Task> {
    let has = |name: &str| root.join(name).is_file();
    let command = FIXERS
        .iter()
        .find(|(files, _)| files.iter().any(|name| has(name)))
        .map(|(_, command)| *command)?;
    Some(Task::shell(command, root.to_path_buf()))
}

/// Which of [`NPM_SCRIPTS`] `root`'s `package.json` defines.
fn npm_scripts(root: &Path) -> Vec<&'static str> {
    let Ok(text) = fs::read_to_string(root.join("package.json")) else {
        return Vec::new();
    };
    let Ok(package) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let scripts = &package["scripts"];
    NPM_SCRIPTS
        .into_iter()
        .filter(|script| scripts.get(script).is_some())
        .collect()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("winter-task-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("creates the directory");
        dir
    }

    #[test]
    fn test_a_project_s_files_choose_its_fixer_and_others_have_none() {
        let command = |files: &[&str]| {
            let root = scratch(&format!("fixer-{}", files.join("-")));
            for file in files {
                fs::write(root.join(file), "").expect("writes the file");
            }
            fixer(&root).map(|task| task.command)
        };
        assert_eq!(
            command(&["Cargo.toml"]).as_deref(),
            Some("cargo fix --allow-dirty --allow-staged")
        );
        assert_eq!(command(&["go.mod"]).as_deref(), Some("go fix ./..."));
        assert_eq!(
            command(&["ruff.toml"]).as_deref(),
            Some("ruff check --fix .")
        );
        assert_eq!(command(&["Makefile"]), None, "make knows of no fixes");
    }

    #[test]
    fn test_a_projects_tests_run_with_the_arguments_and_variables_it_names() {
        let root = scratch("test-options");
        assert_eq!(test_options(&root), Ok(Options::default()), "no list");
        fs::create_dir_all(root.join(".winter")).expect("creates .winter");
        let write = |text: &str| fs::write(root.join(PROJECT_TASKS), text).expect("writes it");
        write("tests = { args = [\"--features\", \"slow\"], env = { LEVEL = \"debug\" } }\n");
        let named = Options {
            args: vec!["--features".to_string(), "slow".to_string()],
            env: vec![("LEVEL".to_string(), "debug".to_string())],
        };
        assert_eq!(test_options(&root), Ok(named));
        write("tests = [\n");
        assert!(test_options(&root).is_err(), "a broken list is said");
    }

    #[test]
    fn test_the_project_list_comes_before_what_its_files_suggest() {
        let root = scratch("list");
        fs::create_dir_all(root.join(".winter")).expect("creates .winter");
        fs::write(
            root.join(PROJECT_TASKS),
            "tasks = [\n  { name = \"all\", command = \"cargo build --workspace\" }\n  { name = \"docs\", command = \"make html\", cwd = \"docs\" }\n]\n",
        )
        .expect("writes the list");
        fs::write(root.join("Cargo.toml"), "").expect("writes Cargo.toml");
        let (tasks, problem) = tasks_for(&root, None, "latexmk");
        assert_eq!(problem, None);
        let names: Vec<&str> = tasks.iter().map(|task| task.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "all",
                "docs",
                "cargo build",
                "cargo test",
                "cargo clippy --all-targets"
            ]
        );
        assert_eq!(tasks[1].dir, root.join("docs"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_a_listed_task_carries_its_flags_and_its_environment() {
        let root = scratch("flags");
        fs::create_dir_all(root.join(".winter")).expect("creates .winter");
        fs::write(
            root.join(PROJECT_TASKS),
            "tasks = [\n  { name = \"check\", command = \"cargo check\", default = true, on-save = true, env = { RUST_LOG = \"debug\", LEVEL = 3 } }\n  { name = \"plain\", command = \"true\" }\n]\n",
        )
        .expect("writes the list");
        let tasks = project_tasks(&root).expect("reads the list");
        assert!(tasks[0].default && tasks[0].on_save);
        assert_eq!(
            tasks[0].env,
            [
                ("RUST_LOG".to_string(), "debug".to_string()),
                ("LEVEL".to_string(), "3".to_string())
            ]
        );
        assert!(!tasks[1].default && !tasks[1].on_save && tasks[1].env.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_a_list_that_does_not_parse_is_reported_and_detection_still_offers() {
        let root = scratch("broken");
        fs::create_dir_all(root.join(".winter")).expect("creates .winter");
        fs::write(
            root.join(PROJECT_TASKS),
            "tasks = [{ name = \"only a name\" }]\n",
        )
        .expect("writes the list");
        fs::write(root.join("Makefile"), "").expect("writes Makefile");
        let (tasks, problem) = tasks_for(&root, None, "latexmk");
        assert!(problem.is_some_and(|p| p.contains("line 1") && p.contains("command")));
        assert_eq!(tasks, [Task::shell("make -k", root.clone())]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_a_tex_file_offers_its_documents_build_first() {
        let root = scratch("tex");
        fs::create_dir_all(root.join("sections")).expect("creates sections");
        fs::write(root.join("main.tex"), "\\documentclass{article}\n").expect("writes the root");
        let section = root.join("sections").join("intro.tex");
        fs::write(&section, "Intro.\n").expect("writes the section");
        let (tasks, _) = tasks_for(&root, Some(&section), "latexmk -pdf");
        assert_eq!(tasks[0].command, "latexmk -pdf main.tex");
        assert_eq!(tasks[0].dir, root);
        assert_eq!(tasks[0].document, Some(root.join("main.tex")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_retyping_a_documents_command_keeps_it_a_document_build_only_unchanged() {
        let task = Task::latex("latexmk", Path::new("/doc/main.tex"));
        assert!(task.with_command(task.command.clone()).document.is_some());
        assert!(task.with_command("make".into()).document.is_none());
    }

    #[test]
    fn test_only_the_npm_scripts_a_package_defines_are_offered() {
        let root = scratch("npm");
        fs::write(
            root.join("package.json"),
            r#"{"scripts": {"test": "jest", "start": "node ."}}"#,
        )
        .expect("writes package.json");
        let commands: Vec<String> = detected_tasks(&root)
            .into_iter()
            .map(|t| t.command)
            .collect();
        assert_eq!(commands, ["npm run test"]);
        let _ = fs::remove_dir_all(&root);
    }
}
