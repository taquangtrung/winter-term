//! The project a directory belongs to: the one root every project-wide
//! command (the file picker, search, the Todo list, a build) works from.

use std::path::{Path, PathBuf};

use crate::process;

// ========================================================================
// Constants
// ========================================================================

/// What a repository's working tree holds at its root: a directory, or a
/// file in a worktree or a submodule.
const REPOSITORY_MARKER: &str = ".git";

/// What a project's root holds, nearest first: a task list of Winter's
/// own, else a repository.
const ROOT_MARKERS: [&str; 2] = [".winter", REPOSITORY_MARKER];

// ========================================================================
// Functions
// ========================================================================

/// The root of the project `start` is in: the nearest directory at or
/// above it with a task list or a repository, else `start` itself.
///
/// The markers are looked for rather than git asked, so a root is known
/// without starting a program, and a worktree or a submodule, whose `.git`
/// is a file, is a root of its own as git would say.
pub fn root(start: &Path) -> PathBuf {
    marked_root(start).unwrap_or_else(|| start.to_path_buf())
}

/// The nearest directory at or above `start` with a task list or a
/// repository, or `None` where `start` is in no project at all.
pub fn marked_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|dir| ROOT_MARKERS.iter().any(|marker| dir.join(marker).exists()))
        .map(Path::to_path_buf)
}

/// The working tree's root of the repository `start` is in: the nearest
/// directory at or above it with a `.git`, else `start` itself. A
/// repository inside another, as a project inside a home directory kept
/// under git, is its own.
pub fn repository(start: &Path) -> PathBuf {
    start
        .ancestors()
        .find(|dir| dir.join(REPOSITORY_MARKER).exists())
        .unwrap_or(start)
        .to_path_buf()
}

/// The files under `root`, as `/`-separated paths from it, sorted: git's
/// list where `root` is a repository, else ripgrep's. `None` when neither
/// could list it.
pub fn files(root: &Path) -> Option<Vec<String>> {
    let git = [
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ];
    let rg = ["--files", "--null"];
    let listing = output_in(root, "git", &git).or_else(|| output_in(root, "rg", &rg))?;
    Some(parse_listing(&listing))
}

/// The paths in a NUL-separated listing, once each, sorted.
fn parse_listing(listing: &str) -> Vec<String> {
    let mut files: Vec<String> = listing
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(|path| path.replace('\\', "/"))
        .collect();
    files.sort();
    // A file both tracked and changed is listed twice by `git ls-files`.
    files.dedup();
    files
}

/// The files under `root` that hold `word` as a whole word, as
/// `/`-separated paths from it, sorted: git's search where `root` is a
/// repository, its ignored files left out, else ripgrep's. Empty where none
/// does, or neither could search.
pub fn files_naming(root: &Path, word: &str) -> Vec<String> {
    let git = [
        "grep",
        "-l",
        "-z",
        "-w",
        "-F",
        "--untracked",
        "--exclude-standard",
        "-e",
        word,
    ];
    let rg = ["-l", "-w", "-F", "--null", "-e", word];
    output_in(root, "git", &git)
        .or_else(|| output_in(root, "rg", &rg))
        .map(|listing| parse_listing(&listing))
        .unwrap_or_default()
}

/// What `program` prints when run in `dir`, when it succeeds.
fn output_in(dir: &Path, program: &str, args: &[&str]) -> Option<String> {
    let output = process::command(program)
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_listing_is_read_once_each_in_path_order() {
        let files = parse_listing("b.rs\0a.rs\0b.rs\0src\\c.rs\0");
        assert_eq!(files, ["a.rs", "b.rs", "src/c.rs"]);
    }

    use std::fs;

    /// A directory of its own under the system's temporary one, gone once
    /// the test is.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("winter-project-{tag}-{}", std::process::id()));
            fs::create_dir_all(&dir).expect("creates the scratch dir");
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_the_nearest_repository_above_is_the_root() {
        let tree = Scratch::new("repo");
        let deep = tree.0.join("a").join("b");
        fs::create_dir_all(&deep).expect("creates the tree");
        assert_eq!(root(&deep), deep, "under no marker, its own root");
        fs::create_dir_all(tree.0.join(".git")).expect("creates .git");
        assert_eq!(root(&deep), tree.0);
    }

    #[test]
    fn test_a_task_list_nearer_than_the_repository_wins() {
        let tree = Scratch::new("nearer");
        let sub = tree.0.join("sub");
        fs::create_dir_all(tree.0.join(".git")).expect("creates .git");
        fs::create_dir_all(sub.join(".winter")).expect("creates .winter");
        fs::create_dir_all(sub.join("x")).expect("creates sub/x");
        assert_eq!(root(&sub.join("x")), sub);
    }

    #[test]
    fn test_a_repository_inside_another_is_its_own() {
        let tree = Scratch::new("nested");
        let inner = tree.0.join("work").join("app");
        fs::create_dir_all(tree.0.join(".git")).expect("creates the outer .git");
        fs::create_dir_all(inner.join(".git")).expect("creates the inner .git");
        fs::create_dir_all(inner.join("src")).expect("creates app/src");
        fs::create_dir_all(tree.0.join(".winter")).expect("creates .winter");
        assert_eq!(repository(&inner.join("src")), inner);
        assert_eq!(repository(&tree.0.join("work")), tree.0);
    }
}
