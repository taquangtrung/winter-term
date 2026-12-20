//! Extensions' settings in `settings.darl`: a block named for each
//! extension's id, as `copilot { completions = false }`, holding the settings
//! it declared (see [`Registry::setting`]).
//!
//! A top-level block that is none of Winter's own settings is set apart
//! before Winter's are read, and read as an extension's. One no extension
//! installed claims is kept as written, and said once, rather than refusing
//! the whole file: an extension removed leaves its block harmless.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use darl::value::{Member, Value, ValueKind};
use serde::de::{self, Deserialize, Visitor};
use winter_ext_api::{Registry, SettingValue, Settings};

use super::schema::{SettingsFile, darl_bool, darl_key, darl_string};
use winter_model::darl_file::{entry_text, filtered, member, members};

// ========================================================================
// Constants
// ========================================================================

/// The block switching extensions on and off by id.
const EXTENSIONS_BLOCK: &str = "extensions";

/// The names of Winter's own top-level settings.
static OWN_SETTINGS: LazyLock<&'static [&'static str]> = LazyLock::new(own_settings);

// ========================================================================
// Data Structures
// ========================================================================

/// What `settings.darl` sets of the extensions' settings: each block, by the
/// extension it is named for, holding the values it gives, by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ExtensionSettings {
    blocks: BTreeMap<String, BTreeMap<String, SettingValue>>,
    /// The blocks of the extensions disabled, which declared nothing this
    /// run, as written, so writing the file back keeps them.
    kept: BTreeMap<String, String>,
}

/// A settings file's root with the extensions' blocks set apart, and those
/// blocks, by extension.
pub(super) struct Split<'a> {
    pub(super) blocks: Vec<(&'a str, &'a Member)>,
    pub(super) own: Value,
}

/// A deserializer that only learns the names of the fields a struct has.
struct FieldNames(&'static [&'static str]);

/// Why [`FieldNames`] stops: it has learned them, or found no struct.
#[derive(Debug)]
struct Learned;

// ========================================================================
// ExtensionSettings
// ========================================================================

impl ExtensionSettings {
    /// The settings of `extension`, as `registry` declares them: the value
    /// `settings.darl` gives each, its default where it gives none.
    pub(crate) fn of(&self, registry: &Registry, extension: &str) -> Settings {
        let set = self.blocks.get(extension);
        let values = registry
            .settings()
            .iter()
            .filter(|setting| setting.extension == extension)
            .map(|setting| {
                let value = set
                    .and_then(|set| set.get(&setting.name))
                    .unwrap_or(&setting.default);
                (setting.name.clone(), value.clone())
            })
            .collect();
        Settings::new(values)
    }

    /// The text `settings.darl` sets `extension`'s setting `name` to, if it
    /// sets it to any but an empty one: its default left out.
    pub(crate) fn text(&self, extension: &str, name: &str) -> Option<&str> {
        match self.blocks.get(extension)?.get(name)? {
            SettingValue::Text(text) if !text.is_empty() => Some(text),
            _ => None,
        }
    }

    /// Set `extension`'s setting `name` to `value`.
    pub(crate) fn set(&mut self, extension: &str, name: &str, value: SettingValue) {
        let values = self.blocks.entry(extension.to_string()).or_default();
        values.insert(name.to_string(), value);
    }

    /// Take what `other` sets over what these do, setting by setting.
    pub(super) fn merge(&mut self, other: Self) {
        for (extension, values) in other.blocks {
            self.blocks.entry(extension).or_default().extend(values);
        }
        self.kept.extend(other.kept);
    }

    /// The blocks as `settings.darl` text, which reads back as the same.
    pub(super) fn to_darl(&self) -> String {
        let mut out = String::new();
        for (extension, values) in &self.blocks {
            out.push_str(&format!("{} {{\n", darl_key(extension)));
            for (name, value) in values {
                out.push_str(&format!("  {} = {}\n", darl_key(name), value_darl(value)));
            }
            out.push_str("}\n");
        }
        for block in self.kept.values() {
            out.push_str(block);
            out.push('\n');
        }
        out
    }
}

// ========================================================================
// FieldNames
// ========================================================================

impl std::fmt::Display for Learned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("field names learned")
    }
}

impl std::error::Error for Learned {}

impl de::Error for Learned {
    fn custom<T: std::fmt::Display>(_message: T) -> Self {
        Self
    }
}

impl<'de> de::Deserializer<'de> for &mut FieldNames {
    type Error = Learned;

    fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Learned> {
        Err(Learned)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        fields: &'static [&'static str],
        _visitor: V,
    ) -> Result<V::Value, Learned> {
        self.0 = fields;
        Err(Learned)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map enum identifier ignored_any
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The names of [`SettingsFile`]'s fields, as `settings.darl` writes them.
fn own_settings() -> &'static [&'static str] {
    let mut names = FieldNames(&[]);
    let _ = SettingsFile::deserialize(&mut names);
    names.0
}

/// `root` with every top-level entry that is none of Winter's own
/// settings set apart, and those entries.
pub(super) fn split(root: &Value) -> Split<'_> {
    let blocks = members(root)
        .into_iter()
        .filter(|(name, _)| !OWN_SETTINGS.contains(name))
        .collect();
    Split {
        blocks,
        own: filtered(root, |name| OWN_SETTINGS.contains(&name)),
    }
}

/// Read `blocks`, from `text`, as the settings of the extensions
/// `registry` declares: what they set, and what to say of what none
/// declares. The block of an extension `off` names is kept as written and
/// said nothing of.
pub(super) fn read(
    blocks: &[(&str, &Member)],
    text: &str,
    registry: &Registry,
    off: &HashSet<String>,
) -> (ExtensionSettings, Option<String>) {
    let mut read = ExtensionSettings::default();
    let mut slips = Vec::new();
    for &(extension, block) in blocks {
        let declared: Vec<_> = registry
            .settings()
            .iter()
            .filter(|setting| setting.extension == extension)
            .collect();
        if declared.is_empty() && off.contains(extension) {
            read.kept
                .insert(extension.to_string(), entry_text(text, block).to_string());
            continue;
        }
        if declared.is_empty() {
            slips.push(format!("no setting or extension is named {extension}"));
            continue;
        }
        let values = read.blocks.entry(extension.to_string()).or_default();
        for (name, entry) in members(&block.value) {
            let Some(setting) = declared.iter().find(|setting| setting.name == name) else {
                slips.push(format!("{extension} has no setting named {name}"));
                continue;
            };
            match value_as(&entry.value, &setting.default) {
                Some(value) => {
                    values.insert(name.to_string(), value);
                }
                None => slips.push(format!(
                    "{extension}'s {name} takes {}",
                    kind_said(&setting.default)
                )),
            }
        }
    }
    let said = slips.first().map(|first| match slips.len() {
        1 => format!("settings.darl: {first}"),
        n => format!("settings.darl: {first} (and {} more)", n - 1),
    });
    (read, said)
}

/// The `extensions` block of `root`, a `settings.darl`, when it has one:
/// each extension it names by id, enabled (`true`) or not, in its order,
/// and what to say of an entry that is no switch.
pub(super) fn switches_in(root: &Value) -> (Option<Vec<(String, bool)>>, Vec<String>) {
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
pub(crate) fn disabled_in(text: &str) -> Vec<String> {
    let Ok(root) = winter_model::darl_file::read(text) else {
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

/// `value` as the kind of value `default` is, if it is one.
fn value_as(value: &Value, default: &SettingValue) -> Option<SettingValue> {
    match (&value.kind, default) {
        (ValueKind::Bool(on), SettingValue::Switch(_)) => Some(SettingValue::Switch(*on)),
        (ValueKind::Int(number), SettingValue::Number(_)) => {
            i64::try_from(number).ok().map(SettingValue::Number)
        }
        (ValueKind::String(text) | ValueKind::Symbol(text), SettingValue::Text(_)) => {
            Some(SettingValue::Text(text.clone()))
        }
        _ => None,
    }
}

/// What kind of value `default` is, as a slip says.
fn kind_said(default: &SettingValue) -> &'static str {
    match default {
        SettingValue::Number(_) => "a whole number",
        SettingValue::Switch(_) => "true or false",
        SettingValue::Text(_) => "text in quotes",
        _ => "another kind of value",
    }
}

/// `value` as `settings.darl` writes it.
fn value_darl(value: &SettingValue) -> String {
    match value {
        SettingValue::Number(number) => number.to_string(),
        SettingValue::Switch(on) => darl_bool(*on).to_string(),
        SettingValue::Text(text) => darl_string(text),
        _ => String::new(),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    use winter_ext_api::Extension;

    /// An extension declaring a switch, a number, and some text.
    struct Declares;

    impl Extension for Declares {
        fn id(&self) -> &'static str {
            "pilot"
        }

        fn activate(&self, registry: &mut Registry) {
            registry.setting("enable", SettingValue::Switch(true), "On.");
            registry.setting("delay", SettingValue::Number(75), "Wait.");
            registry.setting("path", SettingValue::Text(String::new()), "Where.");
        }
    }

    fn registry() -> Registry {
        Registry::activate_all([&Declares as &dyn Extension])
    }

    #[test]
    fn test_winter_s_own_settings_are_known_by_name() {
        assert!(OWN_SETTINGS.contains(&"font-size"));
        assert!(OWN_SETTINGS.contains(&"status-bar"));
        assert!(!OWN_SETTINGS.contains(&"pilot"));
    }

    /// What `text`'s extension blocks set, and what is said of them.
    fn read_text(text: &str, off: &HashSet<String>) -> (ExtensionSettings, Option<String>) {
        let root = winter_model::darl_file::read(text).expect("the text parses");
        read(&split(&root).blocks, text, &registry(), off)
    }

    #[test]
    fn test_an_extension_s_block_is_set_apart_from_winter_s_own() {
        let text = "font-size = 13\npilot {\n  enable = false\n}\ntheme = dark\n";
        let root = winter_model::darl_file::read(text).expect("parses");
        let split = split(&root);
        let names: Vec<&str> = split.blocks.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["pilot"]);
        let own: Vec<&str> = members(&split.own)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(own, ["font-size", "theme"]);
    }

    #[test]
    fn test_a_block_s_values_override_the_defaults_and_slips_are_said() {
        let text = "pilot {\n  enable = false\n  delay = \"soon\"\n  colour = 3\n}\n";
        let (read, said) = read_text(text, &HashSet::new());
        let settings = read.of(&registry(), "pilot");
        assert_eq!(settings.switch("enable"), Some(false), "set");
        assert_eq!(
            settings.number("delay"),
            Some(75),
            "the wrong kind keeps the default"
        );
        assert_eq!(settings.text("path"), Some(""), "left out: the default");
        assert_eq!(
            said.as_deref(),
            Some("settings.darl: pilot's delay takes a whole number (and 1 more)")
        );
    }

    #[test]
    fn test_a_block_no_extension_claims_is_said_and_the_rest_read() {
        let (read, said) = read_text("gone {\n  x = 1\n}\n", &HashSet::new());
        assert_eq!(read, ExtensionSettings::default());
        assert_eq!(
            said.as_deref(),
            Some("settings.darl: no setting or extension is named gone")
        );
    }

    #[test]
    fn test_the_block_of_an_extension_turned_off_is_kept_and_said_nothing_of() {
        let off = HashSet::from(["gone".to_string()]);
        let (read, said) = read_text("gone {\n  x = 1 # mine\n}\n", &off);
        assert_eq!(said, None, "disabled, not missing");
        let written = read.to_darl();
        assert!(
            written.contains("gone {\n  x = 1 # mine\n}"),
            "written back as written: {written}"
        );
        assert_eq!(
            disabled_in("extensions {\n  a = false\n  b = true\n  c = false\n}\n"),
            ["a", "c"]
        );
        let root =
            winter_model::darl_file::read("extensions {\n  a = \"no\"\n}\n").expect("parses");
        let (_, slips) = switches_in(&root);
        assert_eq!(slips, ["extensions: a takes true or false"]);
    }

    #[test]
    fn test_the_blocks_written_read_back_as_the_same() {
        let text = "pilot {\n  enable = false\n  path = \"/opt/a b\"\n}\n";
        let (first, _) = read_text(text, &HashSet::new());
        let (again, said) = read_text(&first.to_darl(), &HashSet::new());
        assert_eq!(again, first);
        assert_eq!(said, None);
    }
}
