//! Text is set at full size, or at the one small size of labels: this scans
//! the workspace for any other smaller size written in a tool's code,
//! outside this crate and outside tests.

mod scan;

// ========================================================================
// Constants
// ========================================================================

/// The small size, as a share of full size.
const SMALL: f32 = 0.9;

/// The constants that scale something other than text, by their file and
/// name.
const ALLOWED: &[(&str, &str)] = &[("tools/winter-pdf/src/lib.rs", "MIN_SCALE")];

/// What a size is written after: a style sheet's in `em`, an element's or a
/// span's scale, and a constant naming one.
const SIZE_STARTS: &[&str] = &[
    "font-size: ",
    ".scale(",
    "TextSize::Scale(",
    "_SCALE: f32 = ",
];

// ========================================================================
// Tests
// ========================================================================

#[test]
fn test_no_tool_sets_text_at_a_smaller_size_of_its_own() {
    let found = scan::faults(|relative, code| {
        let allowed = ALLOWED
            .iter()
            .any(|(file, name)| relative == *file && code.contains(name));
        !allowed && sets_its_own_size(code)
    });
    assert!(
        found.is_empty(),
        "text set smaller than full size but not at {SMALL}; set what is read at full \
         size, and labels at `SMALL_TEXT_SCALE` or `{SMALL}em`:\n{}",
        found.join("\n")
    );
}

#[test]
fn test_the_scan_knows_a_size_when_it_sees_one() {
    for own in [
        ".ev { flex: none; font-size: 0.85em; line-height: 1.4; }",
        ".a { font-size: 0.9em; } .b { font-size: 0.8em; }",
        "text(path).muted().scale(0.95)",
        "span.size(TextSize::Scale(0.5))",
        "const DETAIL_SCALE: f32 = 0.88;",
    ] {
        assert!(sets_its_own_size(own), "{own}");
    }
    for shared in [
        ".wd { font-size: 0.9em; }",
        "h1 {{ font-size: 2em; }}",
        "body { font-size: 14px; }",
        "text(path).scale(SMALL_TEXT_SCALE)",
        "const SMALL_TEXT_SCALE: f32 = 0.9;",
        "const TITLE_SCALE: f32 = 1.25;",
    ] {
        assert!(!sets_its_own_size(shared), "{shared}");
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether `code` sets text smaller than full size at a size other than the
/// small one.
fn sets_its_own_size(code: &str) -> bool {
    SIZE_STARTS.iter().any(|start| {
        code.match_indices(start).any(|(at, _)| {
            let rest = &code[at + start.len()..];
            let end = rest
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(rest.len());
            rest[..end]
                .parse::<f32>()
                .is_ok_and(|size| size < 1.0 && size != SMALL)
        })
    })
}
