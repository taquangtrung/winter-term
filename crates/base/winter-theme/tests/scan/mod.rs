//! Reads the code of every tool in the workspace for the tests that hold a
//! rule over all of it, outside this crate and outside tests.

use std::fs;
use std::path::{Path, PathBuf};

// ========================================================================
// Constants
// ========================================================================

/// What starts a file's tests, after which the scan stops: what tests write
/// stands for what a theme would give.
const TEST_START: &str = "#[cfg(test)]";

// ========================================================================
// Functions
// ========================================================================

/// The lines of code `is_fault` picks, given each one's file under `crates/`
/// and its text, as `file:line: code`.
pub fn faults(is_fault: impl Fn(&str, &str) -> bool) -> Vec<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    // Packaged on its own, the crate has no workspace around it to scan.
    if !crates.join("base/winter-theme").is_dir() {
        return found;
    }
    for file in rust_files(&crates) {
        let relative = file
            .strip_prefix(&crates)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        for (number, line) in text.lines().enumerate() {
            let code = line.trim();
            if code.starts_with(TEST_START) {
                break;
            }
            if !code.starts_with("//") && is_fault(&relative, code) {
                found.push(format!("{relative}:{}: {code}", number + 1));
            }
        }
    }
    found
}

/// Every Rust file under `dir`, but this crate's, build output's, and the
/// test folders'.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(name.as_str(), "winter-theme" | "target" | "tests") {
                files.extend(rust_files(&path));
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            files.push(path);
        }
    }
    files
}
