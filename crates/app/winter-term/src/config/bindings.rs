//! Setting one command's keys in `keybindings.darl`, as the Keys view does
//! when a binding is assigned there. Only the command's own records change:
//! every other record of the file, its comments and layout too, is kept as
//! it was written, since the file is the user's to edit by hand as well.

use std::io::ErrorKind;

use darl_core::value::Path;
use winter_base::persist::write_atomic;
use winter_model::input::{
    BINDINGS_LIST, BindingRecord, CONTEXT_FIELD, Keys, PLATFORM_FIELD, read_records,
};

use super::config_dir;
use super::schema::{darl_key, darl_string};

// ========================================================================
// Constants
// ========================================================================

/// The file the user's keybindings live in, in the config directory.
pub(crate) const KEYBINDINGS_FILE: &str = "keybindings.darl";

// ========================================================================
// Functions
// ========================================================================

/// Bind `command` in `block` to `chords` in the user's `keybindings.darl`,
/// replacing whatever the file bound it to there, on `platform` alone where
/// one is named; with no `chords`, take the file's binding of it away, so the
/// built-in one is in force again. The config watcher then puts the change in
/// force.
pub(crate) fn save_command_binding(
    block: &str,
    command: &str,
    chords: &[String],
    platform: Option<&str>,
) -> Result<(), String> {
    let path = config_dir().join(KEYBINDINGS_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let written = bind_command(&text, block, command, chords, platform)?;
    write_atomic(&path, written).map_err(|error| format!("{}: {error}", path.display()))
}

/// `text`, a `keybindings.darl`, with `command` in `block` bound to `chords`
/// alone on `platform` (every platform where `None`): every record binding
/// it there on that platform, or on every platform, is gone, and, unless
/// `chords` is empty, one record at the end of the `bindings` list binds it
/// now, the list added where the file has none. A record kept to another
/// platform stays. An error where `text` does not read, which leaves the
/// file to the user to mend.
fn bind_command(
    text: &str,
    block: &str,
    command: &str,
    chords: &[String],
    platform: Option<&str>,
) -> Result<String, String> {
    let left = |error: String| {
        format!("{KEYBINDINGS_FILE} does not read, so it was left as it is: {error}")
    };
    let records = match text.trim().is_empty() {
        true => Vec::new(),
        false => read_records(text).map_err(left)?,
    };
    let mut text = text.to_string();
    for (at, record) in records.iter().enumerate().rev() {
        let binds_it = record.command == command
            && record.block() == block
            && record.platform.as_deref() == platform;
        if binds_it {
            text =
                darl_core::syntax::edit::remove(&text, &path(&format!("{BINDINGS_LIST}[{at}]")))
                    .map_err(|error| left(error.to_string()))?;
        }
    }
    if chords.is_empty() {
        return Ok(text);
    }
    let record = record_text(block, command, chords, platform);
    darl_core::syntax::edit::push(&text, &path(BINDINGS_LIST), &record)
        .map_err(|error| left(error.to_string()))
}

/// The record binding `command` in `block` to `chords` on `platform`, as
/// the file's own records are written: its block named only where it is
/// not the one the command binds in by itself.
fn record_text(block: &str, command: &str, chords: &[String], platform: Option<&str>) -> String {
    let keys = match chords {
        [one] => darl_string(one),
        _ => format!(
            "[{}]",
            chords
                .iter()
                .map(|chord| darl_string(chord))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let mut fields = vec![
        format!("command: {}", darl_key(command)),
        format!("keys: {keys}"),
    ];
    let own = BindingRecord {
        command: command.to_string(),
        context: None,
        keys: Keys::Many(Vec::new()),
        platform: None,
        when: None,
    };
    if own.block() != block {
        fields.push(format!("{CONTEXT_FIELD}: {}", darl_key(block)));
    }
    if let Some(platform) = platform {
        fields.push(format!("{PLATFORM_FIELD}: {}", darl_key(platform)));
    }
    format!("{{ {} }}", fields.join(", "))
}

/// The path `text` names, which every caller writes well formed.
fn path(text: &str) -> Path {
    text.parse().expect("a well-formed path")
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::schema::{WINDOW_BLOCK, parse_keys};

    const FILE: &str = r#"# My keys.
bindings: [
  { command: split_down, keys: "M-S--" } # the one I use most
  { command: "example.word_count", keys: ["C-S-t", "F10"] }
  { command: "example.flag_todos", keys: "C-S-c" }
  { command: new_terminal, keys: "s-t", platform: macos }
]
"#;

    fn chords(chords: &[&str]) -> Vec<String> {
        chords.iter().map(|chord| chord.to_string()).collect()
    }

    fn bound(text: &str, block: &str, chord: &str) -> Option<String> {
        parse_keys(text).unwrap().get(block)?.get(chord).cloned()
    }

    #[test]
    fn test_a_platform_s_binding_replaces_only_that_platform_s_line() {
        let written = bind_command(
            FILE,
            WINDOW_BLOCK,
            "new_terminal",
            &chords(&["s-n"]),
            Some("macos"),
        )
        .unwrap();
        assert!(
            written.contains("keys: \"s-n\", platform: macos"),
            "{written}"
        );
        assert!(
            !written.contains("\"s-t\""),
            "the old macOS line is gone: {written}"
        );
        let everywhere = bind_command(
            &written,
            WINDOW_BLOCK,
            "new_terminal",
            &chords(&["C-S-n"]),
            None,
        )
        .unwrap();
        assert!(
            everywhere.contains("platform: macos"),
            "kept by an every-platform binding"
        );
    }

    #[test]
    fn test_a_new_binding_joins_the_list_and_every_other_line_is_kept() {
        let written = bind_command(
            FILE,
            WINDOW_BLOCK,
            "new_terminal",
            &chords(&["C-S-n"]),
            None,
        )
        .unwrap();
        assert_eq!(
            bound(&written, WINDOW_BLOCK, "C-S-n").as_deref(),
            Some("new_terminal")
        );
        for kept in FILE.lines().filter(|line| *line != "]") {
            assert!(written.contains(kept), "{kept:?} kept in:\n{written}");
        }
        assert!(
            written.contains("  { command: new_terminal, keys: \"C-S-n\" }\n"),
            "written and indented as the list's records are:\n{written}"
        );
    }

    #[test]
    fn test_rebinding_a_command_replaces_every_line_that_bound_it() {
        let written = bind_command(
            FILE,
            WINDOW_BLOCK,
            "example.word_count",
            &chords(&["C-S-g"]),
            None,
        )
        .unwrap();
        assert_eq!(
            bound(&written, WINDOW_BLOCK, "C-S-g").as_deref(),
            Some("example.word_count")
        );
        assert_eq!(
            bound(&written, WINDOW_BLOCK, "C-S-t"),
            None,
            "its old chords are gone"
        );
        assert_eq!(bound(&written, WINDOW_BLOCK, "F10"), None);
    }

    #[test]
    fn test_no_chords_takes_the_files_binding_away() {
        let written = bind_command(FILE, WINDOW_BLOCK, "example.flag_todos", &[], None).unwrap();
        assert_eq!(bound(&written, WINDOW_BLOCK, "C-S-c"), None);
        assert_eq!(
            bound(&written, WINDOW_BLOCK, "C-S-t").as_deref(),
            Some("example.word_count"),
            "others stay"
        );
    }

    #[test]
    fn test_a_platform_s_line_survives_a_rebinding() {
        let written = bind_command(
            FILE,
            WINDOW_BLOCK,
            "new_terminal",
            &chords(&["C-S-n"]),
            None,
        )
        .unwrap();
        assert!(
            written.contains("{ command: new_terminal, keys: \"s-t\", platform: macos }"),
            "{written}"
        );
    }

    #[test]
    fn test_an_editors_command_is_bound_with_its_block_named() {
        let written = bind_command(FILE, "git", "open_remote", &chords(&["M-g o"]), None).unwrap();
        assert_eq!(
            bound(&written, "git", "M-g o").as_deref(),
            Some("open_remote")
        );
        assert_eq!(
            bound(&written, WINDOW_BLOCK, "M-g o"),
            None,
            "not the window's"
        );
        assert!(written.contains("context: git"), "{written}");
        // Rebinding it takes that line away.
        let rebound =
            bind_command(&written, "git", "open_remote", &chords(&["M-o"]), None).unwrap();
        assert_eq!(bound(&rebound, "git", "M-g o"), None);
    }

    #[test]
    fn test_an_empty_file_gets_a_bindings_list() {
        let written =
            bind_command("", WINDOW_BLOCK, "new_terminal", &chords(&["C-S-n"]), None).unwrap();
        assert_eq!(
            bound(&written, WINDOW_BLOCK, "C-S-n").as_deref(),
            Some("new_terminal")
        );
    }

    #[test]
    fn test_a_file_that_does_not_parse_is_left_alone() {
        let error = bind_command(
            "bindings: [",
            WINDOW_BLOCK,
            "new_terminal",
            &chords(&["C-S-n"]),
            None,
        )
        .unwrap_err();
        assert!(error.contains("left as it is"), "{error}");
    }
}
