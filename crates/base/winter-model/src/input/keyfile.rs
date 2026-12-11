//! Reading a `keybindings.darl` into [`Blocks`]: the built-in file and the
//! user's go through the same reading, so what one may say the other may too.
//!
//! A file is one list, `bindings`, of records, each naming a command and its
//! keys, one chord sequence or a list of them:
//!
//! ```text
//! bindings = [
//!   { command = new_terminal, keys = "C-S-t" }
//!   { command = new_terminal, keys = "s-t", platform = macos }
//!   { command = open_remote, keys = "M-g r", context = git }
//! ]
//! ```
//!
//! A record binds in the window's block, or the line edits' for a line
//! edit's name, unless `context` names an editor's block. One with
//! `platform = macos` (or `linux`, `windows`) binds only on that platform, and
//! there after every record that names none, so its chords win where both
//! bind one.

use darl::syntax::parse;
use darl::value::{Format, Source, SourceMap};
use serde::Deserialize;

use super::actions::EditBinding;
use super::keymap::{Blocks, EDITING_BLOCK, WINDOW_BLOCK};

// ========================================================================
// Constants
// ========================================================================

/// The list of a file's records.
pub const BINDINGS_LIST: &str = "bindings";

/// The field naming the editor's block a record binds in.
pub const CONTEXT_FIELD: &str = "context";

/// The field naming the one platform a record binds on, as
/// [`std::env::consts::OS`] names it.
pub const PLATFORM_FIELD: &str = "platform";

// ========================================================================
// Data Structures
// ========================================================================

/// One record of a keybindings file.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BindingRecord {
    /// The command it binds.
    pub command: String,
    /// The editor's block it binds in, when not the window's.
    pub context: Option<String>,
    /// Its keys: chord sequences such as `"M-g r"`.
    pub keys: Keys,
    /// The one platform it binds on, where it names one.
    pub platform: Option<String>,
    /// The condition it binds under, where it names one.
    pub when: Option<String>,
}

/// A record's keys: one chord sequence, or a list of them.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Keys {
    /// One chord sequence.
    One(String),
    /// Several, each binding the command.
    Many(Vec<String>),
}

/// A keybindings file as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyFile {
    #[serde(default)]
    bindings: Vec<BindingRecord>,
}

// ========================================================================
// BindingRecord
// ========================================================================

impl BindingRecord {
    /// The block the record binds in: the editor's its `context` names,
    /// else the line edits' for a line edit, else the window's.
    pub fn block(&self) -> &str {
        if let Some(block) = &self.context {
            return block;
        }
        match EditBinding::from_name(&self.command) {
            Some(_) => EDITING_BLOCK,
            None => WINDOW_BLOCK,
        }
    }
}

// ========================================================================
// Keys
// ========================================================================

impl Keys {
    /// Each chord sequence, in order.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        let keys: &[String] = match self {
            Self::One(key) => std::slice::from_ref(key),
            Self::Many(keys) => keys,
        };
        keys.iter().map(String::as_str)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The records of `text`, a keybindings file, or what is wrong with it and
/// on which line: a file that does not read is rejected whole rather than
/// read in part, so a misspelt field never binds everywhere.
pub fn read_records(text: &str) -> Result<Vec<BindingRecord>, String> {
    let mut sources = SourceMap::new();
    let id = sources.add(Source::new("keybindings", Format::Darl, text));
    let line = |offset: usize| text[..offset.min(text.len())].matches('\n').count() + 1;
    let root = parse(id, text)
        .map_err(|error| format!("line {}: {error}", line(error.span.start)))?
        .into_value();
    let file: KeyFile =
        darl::serde::from_value(&root).map_err(|error| match error.provenance() {
            Some(at) => format!("line {}: {}", line(at.span.start), error.message()),
            None => error.message().to_string(),
        })?;
    Ok(file.bindings)
}

/// What `text` binds on the platform this build runs on.
pub fn blocks_from_text(text: &str) -> Result<Blocks, String> {
    Ok(blocks_for_platform(
        &read_records(text)?,
        std::env::consts::OS,
    ))
}

/// What `records` bind on `platform`: every record naming no platform, then
/// every record naming this one, each over what came before. A record with
/// a condition binds only in its context, which the blocks know nothing of:
/// it is read as a `WhenBinding`.
pub fn blocks_for_platform(records: &[BindingRecord], platform: &str) -> Blocks {
    let plain = records.iter().filter(|record| record.when.is_none());
    let shared = plain.clone().filter(|record| record.platform.is_none());
    let scoped = plain.filter(|record| record.platform.as_deref() == Some(platform));
    let mut blocks = Blocks::new();
    for record in shared.chain(scoped) {
        let block = blocks.entry(record.block().to_string()).or_default();
        for chord in record.keys.iter() {
            block.insert(chord.to_string(), record.command.clone());
        }
    }
    blocks
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
bindings = [
  { command = close_pane, keys = "C-S-q", platform = macos }
  { command = new_terminal, keys = "C-S-n" }
  { command = new_terminal, keys = "s-t", platform = macos }
  { command = close_tab, keys = ["C-S-q", "C-S-w"] }
  { command = reload, keys = "F5", platform = windows }
  { command = open_remote, keys = "M-g r", context = git }
  { command = prompt_undo, keys = "C-/" }
]
"#;

    fn bound(platform: &str, block: &str, chord: &str) -> Option<String> {
        let records = read_records(FILE).unwrap();
        blocks_for_platform(&records, platform)
            .get(block)?
            .get(chord)
            .cloned()
    }

    #[test]
    fn test_a_platform_s_records_bind_only_there_and_over_the_shared_ones() {
        assert_eq!(
            bound("macos", "window", "s-t").as_deref(),
            Some("new_terminal")
        );
        assert_eq!(
            bound("macos", "window", "C-S-n").as_deref(),
            Some("new_terminal")
        );
        assert_eq!(
            bound("macos", "window", "C-S-q").as_deref(),
            Some("close_pane"),
            "the platform's record wins, though written first"
        );
        assert_eq!(bound("linux", "window", "s-t"), None);
        assert_eq!(
            bound("linux", "window", "C-S-q").as_deref(),
            Some("close_tab")
        );
        assert_eq!(bound("windows", "window", "F5").as_deref(), Some("reload"));
        assert_eq!(bound("linux", "window", "F5"), None);
    }

    #[test]
    fn test_a_record_binds_in_the_block_its_context_names_or_the_line_edits_for_one() {
        assert_eq!(
            bound("linux", "git", "M-g r").as_deref(),
            Some("open_remote")
        );
        assert_eq!(bound("linux", "window", "M-g r"), None);
        assert_eq!(
            bound("linux", "editing", "C-/").as_deref(),
            Some("prompt_undo")
        );
    }

    #[test]
    fn test_a_misspelt_field_rejects_the_file_and_names_its_line() {
        let text = "bindings = [\n  { command = new_terminal, keys = \"C-S-n\" }\n  { command = x, keys = \"F2\", platfrom = macos }\n]\n";
        let error = read_records(text).expect_err("rejected");
        assert!(
            error.starts_with("line 3:") && error.contains("platfrom"),
            "{error}"
        );
        assert!(read_records("window {\n  \"C-S-n\" = new_terminal\n}\n").is_err());
    }
}
