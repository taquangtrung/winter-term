//! Reading the Darl files Winter keeps its settings in: the text parsed
//! into a value tree, a part of it read into a struct, and what went wrong
//! said with the line it went wrong on.

use darl::syntax::{SyntaxError, parse};
use darl::value::{Format, Member, Object, Source, SourceMap, Value, ValueKind};
use serde::Deserialize;

// ========================================================================
// Data Structures
// ========================================================================

/// One problem found in a config file: its 1-based `line` and a human `message`.
#[derive(Debug)]
pub struct ConfigProblem {
    /// The line it is on, counted from one.
    pub line: usize,
    /// What is wrong, for a person.
    pub message: String,
}

// ========================================================================
// Functions
// ========================================================================

/// `text` parsed as a Darl document; an empty file is an empty object.
pub fn read(text: &str) -> Result<Value, ConfigProblem> {
    let mut sources = SourceMap::new();
    let id = sources.add(Source::new("settings", Format::Darl, text));
    parse(id, text)
        .map(|document| document.into_value())
        .map_err(|error| syntax_problem(&error, text))
}

/// `value` read as a `T`, the problem at the line of the node it is about.
pub fn deserialize<'de, T: Deserialize<'de>>(
    value: &'de Value,
    text: &str,
) -> Result<T, ConfigProblem> {
    darl::serde::from_value(value).map_err(|error| ConfigProblem {
        line: error
            .provenance()
            .map_or(1, |provenance| line_number(text, provenance.span.start)),
        message: error.message().to_string(),
    })
}

/// The members of the object `value`, in their order; none when it is not
/// an object.
pub fn members(value: &Value) -> Vec<(&str, &Member)> {
    match &value.kind {
        ValueKind::Object(object) => object.iter().collect(),
        _ => Vec::new(),
    }
}

/// The member `key` of the object `value`, if it has one.
pub fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match &value.kind {
        ValueKind::Object(object) => object.get(key).map(|member| &member.value),
        _ => None,
    }
}

/// The object `value` with only the members `keep` keeps.
pub fn filtered(value: &Value, keep: impl Fn(&str) -> bool) -> Value {
    let object: Object = members(value)
        .into_iter()
        .filter(|(key, _)| keep(key))
        .map(|(key, member)| (key.to_string(), member.clone()))
        .collect();
    Value::new(ValueKind::Object(object), value.provenance)
}

/// The text of the entry `member` is, from its key to the end of its
/// value, as `text` writes it.
pub fn entry_text<'a>(text: &'a str, member: &Member) -> &'a str {
    &text[member.key_provenance.span.start..member.value.provenance.span.end]
}

/// `error` as a problem on the line it points at.
fn syntax_problem(error: &SyntaxError, text: &str) -> ConfigProblem {
    ConfigProblem {
        line: line_number(text, error.span.start),
        message: error.to_string(),
    }
}

/// The 1-based line number containing byte `offset` within `text`.
pub fn line_number(text: &str, offset: usize) -> usize {
    let end = offset.min(text.len());
    text.as_bytes()[..end]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}
