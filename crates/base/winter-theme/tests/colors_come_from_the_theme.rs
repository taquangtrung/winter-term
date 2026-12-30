//! Every color a tool draws comes from the theme, which a theme file and
//! `settings.darl` can change: this scans the workspace for a color written
//! in a tool's code instead, outside this crate and outside tests.
//!
//! A color that is not a theme's to choose is allowed by name below, with
//! why.

use std::fs;
use std::path::{Path, PathBuf};

// ========================================================================
// Constants
// ========================================================================

/// The colors allowed in code, by the file and a piece of the line that
/// writes them, and why each is not the theme's.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "app/winter-term/src/icons/map.rs",
        "(\"#",
        "the icon artwork's own colors, and their counterparts on a light theme",
    ),
    (
        "app/winter-term/src/icons/mod.rs",
        "SYMBOL_COLOR",
        "the gray a symbol's artwork is written in, replaced by a theme's color",
    ),
    (
        "tools/winter-pdf/src/lib.rs",
        "BLANK_",
        "a page not drawn yet is white paper, or black while inverted",
    ),
    (
        "tools/winter-text/src/swatch.rs",
        "_TEXT: Rgb",
        "black or white text on a color swatch, picked for contrast",
    ),
    (
        "tools/winter-terminal/src/sixel.rs",
        "DEFAULT_PALETTE",
        "the palette the sixel format defines",
    ),
    (
        "tools/winter-terminal/src/chart/mod.rs",
        "\"#",
        "Vega-Lite's default series palette, so a chart reads as it does elsewhere",
    ),
];

/// What starts a file's tests, after which the scan stops: colors in tests
/// stand for what a theme would give.
const TEST_START: &str = "#[cfg(test)]";

// ========================================================================
// Tests
// ========================================================================

#[test]
fn test_no_tool_writes_a_color_the_theme_should_give() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // Packaged on its own, the crate has no workspace around it to scan.
    if !crates.join("base/winter-theme").is_dir() {
        return;
    }
    let mut found = Vec::new();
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
            if code.starts_with("//") || !writes_a_color(code) || is_allowed(&relative, code) {
                continue;
            }
            found.push(format!("{relative}:{}: {code}", number + 1));
        }
    }
    assert!(
        found.is_empty(),
        "colors written in code rather than read from the theme; add each to both \
         built-in themes and read it from `Theme`:\n{}",
        found.join("\n")
    );
}

#[test]
fn test_the_scan_knows_a_color_when_it_sees_one() {
    for color in [
        "const CARET: [u8; 4] = [29, 78, 216, 255];",
        "const TINTS: [[u8; 4]; 4] = [",
        "let red = Rgb::new(255, 0, 0);",
        "let blue = Rgb::new(0x22, 0x57, 0xa0);",
        "accent: \"#2257a0\",",
        "accent: \"#2257a080\",",
    ] {
        assert!(writes_a_color(color), "{color}");
    }
    for not_a_color in [
        "const UNSET: [u8; 4] = [0; 4];",
        "let rgb = Rgb::new(r, g, b);",
        "let issue = \"#123\";",
        "let tag = \"#heading\";",
    ] {
        assert!(!writes_a_color(not_a_color), "{not_a_color}");
    }
}

// ========================================================================
// Functions
// ========================================================================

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

/// Whether `code` writes a color: bytes of one (`[u8; 4] = [29, …`), a table
/// of them, an `Rgb::new` of numbers, or a `"#rrggbb"` string.
fn writes_a_color(code: &str) -> bool {
    let bytes = ["[u8; 3] = [", "[u8; 4] = ["].iter().any(|start| {
        code.split_once(start).is_some_and(|(_, rest)| {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            !digits.is_empty() && rest[digits.len()..].trim_start().starts_with(',')
        })
    });
    let table =
        (code.contains("[[u8; 3];") || code.contains("[[u8; 4];")) && code.contains("] = [");
    let rgb = code
        .split_once("Rgb::new(")
        .is_some_and(|(_, rest)| rest.trim_start().starts_with(|c: char| c.is_ascii_digit()));
    bytes || table || rgb || has_hex_string(code)
}

/// Whether `code` holds a string that is only a hex color, `"#rrggbb"` or
/// `"#rrggbbaa"`.
fn has_hex_string(code: &str) -> bool {
    code.match_indices("\"#").any(|(at, _)| {
        let rest = &code[at + 2..];
        let digits = rest.chars().take_while(char::is_ascii_hexdigit).count();
        matches!(digits, 6 | 8) && rest[digits..].starts_with('"')
    })
}

/// Whether the color `code` writes in the file at `relative` is one of the
/// [`ALLOWED`].
fn is_allowed(relative: &str, code: &str) -> bool {
    ALLOWED
        .iter()
        .any(|(file, piece, _why)| relative == *file && code.contains(piece))
}
