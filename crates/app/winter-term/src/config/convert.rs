//! Converting the KDL files Winter used to read (`settings.kdl`,
//! `keybindings.kdl`) to Darl, once, keeping every comment.
//!
//! A node becomes an entry: one argument its value, several a list, none
//! `true`, properties an inline object; a node with children a block, its
//! one string argument a dotted head's last key (`server.pyright { … }`),
//! its properties its first entries. Leaf nodes repeated under one
//! parent (`install`) become one list. A keybindings file's `commands`
//! block becomes a `bindings` list of records, one per line.

use std::path::Path;

use darl::syntax::{CURRENT_VERSION as DARL_VERSION, quote_string};
use darl::value::is_bare_key;
use kdl::{KdlDocument, KdlEntry, KdlNode, KdlValue};

use super::upgrade::upgrade;

// ========================================================================
// Constants
// ========================================================================

/// The extension Winter's files had while Darl was called Tydal: one is
/// renamed to `.darl` the first time Winter reads it.
pub(crate) const TYDAL_EXTENSION: &str = "tdl";

/// What a level of nesting indents by.
const INDENT: &str = "  ";

/// The block of a `keybindings.kdl` holding its bindings.
const COMMANDS_BLOCK: &str = "commands";

/// What a binding's `in` property is called in a record.
const CONTEXT_FIELD: &str = "context";

/// The nodes a `settings.kdl` names an entry of with a string, whose block
/// may be left out: `server "pyright"` alone is `server.pyright {}`.
const LABELLED: &[&str] = &["agent", "server"];

// ========================================================================
// Data Structures
// ========================================================================

/// What a file holds, which decides the shape it converts to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// A `keybindings.kdl`: its `commands` block becomes a list of records.
    Keybindings,
    /// A `settings.kdl` or any file of plain nodes.
    Settings,
    /// A project's `.winter/tasks.kdl`: its `task` lines become a `tasks`
    /// list of records.
    Tasks,
    /// The extension approvals Winter keeps: each `approval "id" hash=…`
    /// a block, `approval.id { hash: … }`.
    Approvals,
}

/// Darl text being written, a line at a time.
struct Writer {
    /// Whether a block or list was just opened: the blank its first entry's
    /// text starts with is the rest of the opening line, no blank line.
    opened: bool,
    out: String,
    /// What the file holds, for the examples its comments give.
    shape: Shape,
}

// ========================================================================
// Writer
// ========================================================================

impl Writer {
    /// Writes `line` at `depth` levels of indentation.
    fn line(&mut self, depth: usize, line: &str) {
        self.opened = line.ends_with('{') || line.ends_with('[');
        self.out.push_str(&INDENT.repeat(depth));
        self.out.push_str(line);
        self.out.push('\n');
    }

    /// Writes the comments and blank lines of `trivia`, the text before a
    /// node, at `depth`; a run of blank lines becomes one.
    fn leading(&mut self, depth: usize, trivia: &str) {
        let mut lines: Vec<&str> = trivia.split('\n').collect();
        lines.pop();
        for line in lines {
            match comment_of(line, self.shape) {
                Some(comment) => self.line(depth, &format!("#{comment}")),
                None if line.trim().is_empty()
                    && !self.out.is_empty()
                    && !self.out.ends_with("\n\n")
                    && !self.opened =>
                {
                    self.out.push('\n');
                }
                None => {}
            }
        }
        self.opened = false;
    }

    /// Writes the nodes of a block at `depth`, a repeated leaf as one list.
    fn nodes(&mut self, depth: usize, nodes: &[KdlNode]) -> Result<(), String> {
        let mut done: Vec<&str> = Vec::new();
        for node in nodes {
            let name = node.name().value();
            if done.contains(&name) {
                continue;
            }
            let repeats: Vec<&KdlNode> = nodes
                .iter()
                .filter(|other| other.name().value() == name && other.children().is_none())
                .collect();
            match repeats.len() > 1 && node.children().is_none() {
                true => {
                    done.push(name);
                    self.leading(depth, leading_of(node));
                    self.line(depth, &format!("{} = [", key(name)));
                    for (at, item) in repeats.iter().enumerate() {
                        if at > 0 {
                            self.leading(depth + 1, leading_of(item));
                        }
                        let value = leaf_value(item)?;
                        self.line(depth + 1, &format!("{value}{}", trailing_of(item)));
                    }
                    self.line(depth, "]");
                }
                false => self.node(depth, node)?,
            }
        }
        Ok(())
    }

    /// Writes `node` at `depth`: a block, or an entry.
    fn node(&mut self, depth: usize, node: &KdlNode) -> Result<(), String> {
        self.leading(depth, leading_of(node));
        let name = node.name().value();
        if let (true, None, [label]) = (
            LABELLED.contains(&name),
            node.children(),
            arguments(node).as_slice(),
        ) && let KdlValue::String(label) = label.value()
        {
            let head = format!("{}.{}", key(name), key(label));
            self.line(depth, &format!("{head} {{}}{}", trailing_of(node)));
            return Ok(());
        }
        let Some(children) = node.children() else {
            let value = leaf_value(node)?;
            self.line(
                depth,
                &format!("{} = {value}{}", key(name), trailing_of(node)),
            );
            return Ok(());
        };
        let mut head = key(name);
        match arguments(node).as_slice() {
            [] => {}
            [label] => match label.value() {
                KdlValue::String(label) => head = format!("{head}.{}", key(label)),
                _ => return Err(format!("{name}: a block's label is text in quotes")),
            },
            _ => return Err(format!("{name}: a block takes one label at most")),
        }
        self.line(depth, &format!("{head} {{{}", trailing_of(node)));
        for entry in node.entries() {
            if let Some(field) = entry.name() {
                let text = format!("{} = {}", key(field.value()), value(entry.value()));
                self.line(depth + 1, &text);
                self.opened = true;
            }
        }
        self.nodes(depth + 1, children.nodes())?;
        self.leading(depth + 1, closing_of(children));
        self.line(depth, "}");
        Ok(())
    }

    /// Writes an `approval "id" hash="…" { asked { … } granted { … } }`
    /// node as a block of its own, each list of grants a list of text.
    fn approval(&mut self, node: &KdlNode) -> Result<(), String> {
        let id = match arguments(node).as_slice() {
            [id] => match id.value() {
                KdlValue::String(id) => id.clone(),
                _ => return Err("an approval names its extension in quotes".to_string()),
            },
            _ => return Err("an approval names one extension".to_string()),
        };
        let hash = node
            .get("hash")
            .and_then(KdlValue::as_string)
            .ok_or_else(|| format!("the approval of {id} has no hash"))?;
        self.line(0, &format!("{}.{} {{", key(node.name().value()), key(&id)));
        self.line(1, &format!("hash = {}", quote_string(hash)));
        for list in node.children().map(KdlDocument::nodes).unwrap_or_default() {
            let grants: Vec<String> = list
                .children()
                .map(KdlDocument::nodes)
                .unwrap_or_default()
                .iter()
                .map(|kind| {
                    let values: Vec<String> = arguments(kind)
                        .iter()
                        .map(|entry| value(entry.value()))
                        .collect();
                    format!("{} = [{}]", key(kind.name().value()), values.join(", "))
                })
                .collect();
            let body = match grants.is_empty() {
                true => String::new(),
                false => format!(" {} ", grants.join(", ")),
            };
            self.line(1, &format!("{} {{{body}}}", key(list.name().value())));
        }
        self.line(0, "}");
        Ok(())
    }

    /// Writes a `tasks.kdl`'s `task` lines as the `tasks` list, a record a
    /// line: its name, its command, and what it sets.
    fn tasks(&mut self, nodes: &[KdlNode]) -> Result<(), String> {
        self.line(0, "tasks = [");
        for node in nodes {
            self.leading(1, leading_of(node));
            let words: Vec<String> = arguments(node)
                .iter()
                .map(|entry| value(entry.value()))
                .collect();
            let [name, command] = words.as_slice() else {
                return Err("a task is written `task \"name\" \"command\"`".to_string());
            };
            let mut fields = vec![format!("name = {name}"), format!("command = {command}")];
            for entry in node.entries() {
                if let Some(field) = entry.name() {
                    fields.push(format!("{} = {}", key(field.value()), value(entry.value())));
                }
            }
            let env: Vec<String> = node
                .children()
                .map(KdlDocument::nodes)
                .unwrap_or_default()
                .iter()
                .flat_map(KdlNode::entries)
                .filter_map(|entry| {
                    let name = entry.name()?.value();
                    let text = match entry.value() {
                        KdlValue::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    Some(format!("{} = {}", key(name), quote_string(&text)))
                })
                .collect();
            if !env.is_empty() {
                fields.push(format!("env = {{ {} }}", env.join(", ")));
            }
            self.line(
                1,
                &format!("{{ {} }}{}", fields.join(", "), trailing_of(node)),
            );
        }
        self.line(0, "]");
        Ok(())
    }

    /// Writes a `keybindings.kdl`'s `commands` block as the `bindings`
    /// list, a record a line.
    fn bindings(&mut self, commands: &KdlNode) -> Result<(), String> {
        self.leading(0, leading_of(commands));
        self.line(0, "bindings = [");
        let nodes = commands
            .children()
            .map(KdlDocument::nodes)
            .unwrap_or_default();
        for node in nodes {
            self.leading(1, leading_of(node));
            self.line(
                1,
                &format!("{}{}", binding_record(node)?, trailing_of(node)),
            );
        }
        if let Some(children) = commands.children() {
            self.leading(1, closing_of(children));
        }
        self.line(0, "]");
        Ok(())
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Brings `new` up to date, once. When it is not there, a `.tdl` file of
/// its name, from while Darl was Tydal, is renamed to it; failing that, the
/// KDL file at `old` is converted, `old` left as it was, a backup. When it
/// is written in Darl 0.0, it is written again in 0.1. Says what was done,
/// or why it could not be, for a notice.
pub(crate) fn migrate(old: &Path, new: &Path, shape: Shape) -> Option<String> {
    let brought = match new.exists() {
        true => None,
        false => bring_in(old, new, shape),
    };
    let upgraded = upgrade_file(new);
    match (brought, upgraded) {
        (Some(brought), Some(upgraded)) => Some(format!("{brought}; {upgraded}")),
        (brought, upgraded) => brought.or(upgraded),
    }
}

/// Makes `new`, not there, from the `.tdl` file of its name or the KDL file
/// at `old`, as [`migrate`] says.
fn bring_in(old: &Path, new: &Path, shape: Shape) -> Option<String> {
    let tydal = new.with_extension(TYDAL_EXTENSION);
    if tydal.exists() {
        let (from, to) = (file_name(&tydal), file_name(new));
        return Some(match std::fs::rename(&tydal, new) {
            Ok(()) => format!("{from} was renamed {to}"),
            Err(error) => format!("{from} could not be renamed {to}: {error}"),
        });
    }
    let text = std::fs::read_to_string(old).ok()?;
    let (from, to) = (file_name(old), file_name(new));
    let converted = match kdl_to_darl(&text, shape) {
        Ok(converted) => converted,
        Err(problem) => return Some(format!("{from} could not be converted to {to}: {problem}")),
    };
    match std::fs::write(new, converted) {
        Ok(()) => Some(format!(
            "{from} was converted to {to}; the old file is kept, unread"
        )),
        Err(error) => Some(format!("{to} could not be written: {error}")),
    }
}

/// Writes the Darl 0.0 file at `path` again in Darl 0.1, saying so; `None`
/// when it is not there or not written in 0.0.
fn upgrade_file(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let upgraded = upgrade(&text)?;
    let name = file_name(path);
    Some(match std::fs::write(path, upgraded) {
        Ok(()) => format!("{name} was rewritten for Darl {DARL_VERSION}"),
        Err(error) => format!("{name} could not be rewritten for Darl {DARL_VERSION}: {error}"),
    })
}

/// The last part of `path`, for a notice.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

/// `text`, a KDL file holding `shape`, as Darl.
pub(crate) fn kdl_to_darl(text: &str, shape: Shape) -> Result<String, String> {
    let document: KdlDocument = text
        .parse()
        .map_err(|error: kdl::KdlError| error.to_string())?;
    let mut writer = Writer {
        opened: false,
        out: String::new(),
        shape,
    };
    for node in document.nodes() {
        match (shape, node.name().value()) {
            (Shape::Keybindings, COMMANDS_BLOCK) => writer.bindings(node)?,
            (Shape::Tasks, _) => {}
            (Shape::Approvals, _) => writer.approval(node)?,
            _ => writer.nodes(0, std::slice::from_ref(node))?,
        }
    }
    if shape == Shape::Tasks {
        writer.tasks(document.nodes())?;
    }
    writer.leading(0, closing_of(&document));
    let out = writer.out.trim_end().to_string();
    Ok(format!("{out}\n"))
}

/// The record a binding line becomes: its command, its keys (one, or a
/// list), and its properties, `in` as `context`.
fn binding_record(node: &KdlNode) -> Result<String, String> {
    let command = node.name().value();
    let keys: Vec<String> = arguments(node)
        .iter()
        .map(|entry| value(entry.value()))
        .collect();
    let keys = match keys.as_slice() {
        [one] => one.clone(),
        _ => format!("[{}]", keys.join(", ")),
    };
    let mut fields = vec![
        format!("command = {}", symbol(command)),
        format!("keys = {keys}"),
    ];
    for entry in node.entries() {
        let Some(name) = entry.name() else {
            continue;
        };
        let field = match name.value() {
            "in" => CONTEXT_FIELD,
            other => other,
        };
        let text = match entry.value() {
            KdlValue::String(text) if field != "when" => symbol(text),
            other => value(other),
        };
        fields.push(format!("{} = {text}", key(field)));
    }
    if node.children().is_some() {
        return Err(format!("{command}: a binding takes no block"));
    }
    Ok(format!("{{ {} }}", fields.join(", ")))
}

/// The value a node with no children holds: its one argument, a list of
/// several, `true` for none, an inline object for properties.
fn leaf_value(node: &KdlNode) -> Result<String, String> {
    let name = node.name().value();
    let props: Vec<String> = node
        .entries()
        .iter()
        .filter_map(|entry| {
            let field = entry.name()?;
            Some(format!("{} = {}", key(field.value()), value(entry.value())))
        })
        .collect();
    let values: Vec<String> = arguments(node)
        .iter()
        .map(|entry| value(entry.value()))
        .collect();
    match (values.as_slice(), props.is_empty()) {
        ([], true) => Ok("true".to_string()),
        ([], false) => Ok(format!("{{ {} }}", props.join(", "))),
        ([one], true) => Ok(one.clone()),
        (_, true) => Ok(format!("[{}]", values.join(", "))),
        (_, false) => Err(format!("{name}: arguments and properties both")),
    }
}

/// The unnamed entries of `node`.
fn arguments(node: &KdlNode) -> Vec<&KdlEntry> {
    node.entries()
        .iter()
        .filter(|entry| entry.name().is_none())
        .collect()
}

/// `value` as Darl writes it.
fn value(value: &KdlValue) -> String {
    match value {
        KdlValue::String(text) => quote_string(text),
        KdlValue::Integer(number) => number.to_string(),
        KdlValue::Float(number) => number.to_string(),
        KdlValue::Bool(on) => on.to_string(),
        KdlValue::Null => "null".to_string(),
    }
}

/// `name` as a key: bare when it can be, else quoted, so a name with a dot
/// is never read as a path.
fn key(name: &str) -> String {
    match is_bare_key(name) {
        true => name.to_string(),
        false => quote_string(name),
    }
}

/// `name` as a value: a bare symbol when it can be one, else quoted text.
fn symbol(name: &str) -> String {
    key(name)
}

/// The text before `node`: its comments and blank lines.
fn leading_of(node: &KdlNode) -> &str {
    node.format().map_or("", |format| format.leading.as_str())
}

/// The text after the last node of `document`, before its closing brace
/// or its end.
fn closing_of(document: &KdlDocument) -> &str {
    document
        .format()
        .map_or("", |format| format.trailing.as_str())
}

/// The comment ending `node`'s line, as ` # …`, or nothing.
fn trailing_of(node: &KdlNode) -> String {
    let format = node.format();
    let after_entries = node
        .entries()
        .last()
        .and_then(KdlEntry::format)
        .map(|format| format.trailing.as_str());
    let texts = [
        after_entries,
        format.map(|format| format.before_children.as_str()),
        format.map(|format| format.before_terminator.as_str()),
        format.map(|format| format.terminator.as_str()),
    ];
    texts
        .into_iter()
        .flatten()
        .find_map(|text| comment_of(text, Shape::Settings))
        .map_or_else(String::new, |comment| format!(" #{comment}"))
}

/// The text of the `//` comment in `trivia`, after the slashes, as Darl
/// would say it: an example line of the file (`shell "/bin/zsh"`)
/// converted as the file is, KDL's `#true`, `#false`, and `#null` and its
/// `.kdl` files named as Darl's.
fn comment_of(trivia: &str, shape: Shape) -> Option<String> {
    let at = trivia.find("//")?;
    let text = trivia[at + 2..].trim_end();
    let body = text.trim_start();
    if let Some(example) = example(body, shape) {
        return Some(format!("{}{example}", &text[..text.len() - body.len()]));
    }
    Some(
        text.replace("#true", "true")
            .replace("#false", "false")
            .replace("#null", "null")
            .replace(".kdl", ".darl"),
    )
}

/// `text` converted, when it is one line of the file as an example: a
/// lowercase name and then only values (quoted text, numbers, `#true`) and
/// properties, no bare words, so prose is never mistaken for one.
fn example(text: &str, shape: Shape) -> Option<String> {
    if !text.starts_with(|c: char| c.is_ascii_lowercase()) {
        return None;
    }
    let document: KdlDocument = text.parse().ok()?;
    let [node] = document.nodes() else {
        return None;
    };
    if node.children().is_some() || node.entries().is_empty() {
        return None;
    }
    let all_values = node.entries().iter().all(|entry| {
        let written = entry
            .format()
            .map_or("", |format| format.value_repr.as_str());
        written.starts_with(['"', '#', '-']) || written.starts_with(|c: char| c.is_ascii_digit())
    });
    if !all_values {
        return None;
    }
    match shape {
        Shape::Keybindings => binding_record(node).ok(),
        Shape::Tasks | Shape::Approvals => None,
        Shape::Settings => {
            let value = leaf_value(node).ok()?;
            Some(format!("{} = {value}", key(node.name().value())))
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_tydal_file_is_renamed_to_darl_ahead_of_converting_kdl() {
        let dir = std::env::temp_dir().join(format!("winter-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (kdl, tydal, darl) = (
            dir.join("settings.kdl"),
            dir.join("settings.tdl"),
            dir.join("settings.darl"),
        );
        std::fs::write(&kdl, "font-size 9").unwrap();
        std::fs::write(&tydal, "font-size = 13\n").unwrap();
        let said = migrate(&kdl, &darl, Shape::Settings);
        let renamed = std::fs::read_to_string(&darl);
        let tydal_left = tydal.exists();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            said.as_deref(),
            Some("settings.tdl was renamed settings.darl")
        );
        assert_eq!(renamed.unwrap(), "font-size = 13\n");
        assert!(!tydal_left);
    }

    #[test]
    fn test_a_darl_0_0_file_is_rewritten_for_0_1_once_its_comments_kept() {
        let dir = std::env::temp_dir().join(format!("winter-upgrade-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (kdl, darl) = (dir.join("settings.kdl"), dir.join("settings.darl"));
        std::fs::write(&darl, "# mine: kept\nfont-size: 13\n").unwrap();
        let said = migrate(&kdl, &darl, Shape::Settings);
        let again = migrate(&kdl, &darl, Shape::Settings);
        let written = std::fs::read_to_string(&darl);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            said.as_deref(),
            Some("settings.darl was rewritten for Darl 0.1")
        );
        assert_eq!(again, None, "once");
        assert_eq!(written.unwrap(), "# mine: kept\nfont-size = 13\n");
    }

    #[test]
    fn test_settings_convert_with_their_comments_lists_and_labelled_blocks() {
        let kdl = r##"// Winter's settings.

// The font, in settings.kdl.
// shell "/bin/zsh"
//   auto-start "rust" "python"
// only "this" matters
font-size 13 // points
todo-keywords "TODO" "FIXME"
blink #false
lsp {
    // Python.
    server "pyright" {
        languages "python"
        install "npm" "install" "-g" "pyright"
        install "pipx" "install" "pyright"
    }
}
colors {
    keyword.control "#ff0000"
}
"##;
        let darl = kdl_to_darl(kdl, Shape::Settings).expect("converts");
        assert_eq!(
            darl,
            r##"# Winter's settings.

# The font, in settings.darl.
# shell = "/bin/zsh"
#   auto-start = ["rust", "python"]
# only "this" matters
font-size = 13 # points
todo-keywords = ["TODO", "FIXME"]
blink = false
lsp {
  # Python.
  server.pyright {
    languages = "python"
    install = [
      ["npm", "install", "-g", "pyright"]
      ["pipx", "install", "pyright"]
    ]
  }
}
colors {
  "keyword.control" = "#ff0000"
}
"##
        );
        assert!(darl_syntax_reads(&darl));
    }

    #[test]
    fn test_keybindings_convert_to_a_list_of_records() {
        let kdl = r#"commands {
    // Save.
    save "C-S-s" in="editor.insert"
    save "s-s" in="editor" platform="macos"
    forward_search "F6" "F7" in="editor" when="lang == latex|bibtex"
}
"#;
        let darl = kdl_to_darl(kdl, Shape::Keybindings).expect("converts");
        assert_eq!(
            darl,
            r#"bindings = [
  # Save.
  { command = save, keys = "C-S-s", context = "editor.insert" }
  { command = save, keys = "s-s", context = editor, platform = macos }
  { command = forward_search, keys = ["F6", "F7"], context = editor, when = "lang == latex|bibtex" }
]
"#
        );
        assert!(darl_syntax_reads(&darl));
    }

    #[test]
    fn test_approvals_and_tasks_convert_to_their_shapes() {
        let approvals = r#"approval "notes" hash="9f2c" {
    asked { read "~/Notes"; }
    granted { read "~/Notes" "~/Papers"; write "~/Notes"; }
}
"#;
        let darl = kdl_to_darl(approvals, Shape::Approvals).expect("converts");
        assert_eq!(
            darl,
            "approval.notes {\n  hash = \"9f2c\"\n  asked { read = [\"~/Notes\"] }\n  granted { read = [\"~/Notes\", \"~/Papers\"], write = [\"~/Notes\"] }\n}\n"
        );
        assert!(darl_syntax_reads(&darl));
        let tasks = "task \"check\" \"cargo check\" on-save=#true {\n    env LEVEL=3\n}\n";
        let darl = kdl_to_darl(tasks, Shape::Tasks).expect("converts");
        assert_eq!(
            darl,
            "tasks = [\n  { name = \"check\", command = \"cargo check\", on-save = true, env = { LEVEL = \"3\" } }\n]\n"
        );
        assert!(darl_syntax_reads(&darl));
    }

    /// Whether `text` parses as Darl.
    fn darl_syntax_reads(text: &str) -> bool {
        let mut sources = darl::value::SourceMap::new();
        let id = sources.add(darl::value::Source::new(
            "converted",
            darl::value::Format::Darl,
            text,
        ));
        darl::syntax::parse(id, text).is_ok()
    }
}
