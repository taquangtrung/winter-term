//! The `extensions` block of `settings.darl`, which switches extensions on
//! and off by id.

use darl::value::{Value, ValueKind};
use winter_model::darl_file::{member, members, read};

// ========================================================================
// Constants
// ========================================================================

/// The block switching extensions on and off by id.
const EXTENSIONS_BLOCK: &str = "extensions";

// ========================================================================
// Functions
// ========================================================================

/// The `extensions` block of `root`, a `settings.darl`, when it has one:
/// each extension it names by id, enabled (`true`) or not, in its order,
/// and what to say of an entry that is no switch.
pub(crate) fn switches_in(root: &Value) -> (Option<Vec<(String, bool)>>, Vec<String>) {
    let Some(block) = member(root, EXTENSIONS_BLOCK) else {
        return (None, Vec::new());
    };
    let mut switches = Vec::new();
    let mut slips = Vec::new();
    for (id, entry) in members(block) {
        match entry.value.kind {
            ValueKind::Bool(enabled) => switches.push((id.to_string(), enabled)),
            _ => slips.push(format!("extensions: {id} takes true or false")),
        }
    }
    (Some(switches), slips)
}

/// The extensions `text`, a `settings.darl`, disables; none when it does
/// not parse.
pub(super) fn disabled_in(text: &str) -> Vec<String> {
    let Ok(root) = read(text) else {
        return Vec::new();
    };
    switches_in(&root)
        .0
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, enabled)| !enabled)
        .map(|(id, _)| id)
        .collect()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_only_an_extension_set_to_false_is_off_and_what_is_no_switch_is_said() {
        assert_eq!(
            disabled_in("extensions {\n  a = false\n  b = true\n  c = false\n}\n"),
            ["a", "c"]
        );
        let root = read("extensions {\n  a = \"no\"\n}\n").expect("parses");
        let (_, slips) = switches_in(&root);
        assert_eq!(slips, ["extensions: a takes true or false"]);
    }
}
