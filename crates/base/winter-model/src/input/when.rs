//! Bindings that apply only in a context: a `keybindings.darl` line with a
//! `when` condition (`lsp_rename "F2" in="editor" when="lsp && normal"`),
//! looked up ahead of every other binding, an editor's own keys included.
//! Where several hold for a key, the most specific wins: the one with the
//! most conditions, then the user's over a built-in one, then the later line.
//!
//! A condition is terms joined by `&&`, each perhaps negated with `!`:
//! `focus == git` (or the focus alone, `git`), `mode == insert` (or the mode
//! alone, `insert`), `lang == rust`, `selection`, `lsp`, `floating` (the
//! Floating Terminal has the keys), `agent` (the terminal with the keys runs
//! an agent), `full-screen` (a full-screen program in the terminal gets the
//! keys), `completion` (the completion menu open), `debugging` (a program
//! is being debugged), and `paused` (it is stopped, to be stepped);
//! `name != value` is the negation of `name == value`. A compared value may list names joined by `|`, any of
//! which holds (`lang == latex|bibtex`); other either-or is two lines.

use super::Key;
use super::chord::parse_chord_sequence;
use super::keyfile::{BindingRecord, read_records};
use super::keymap::DEFAULT_KEYBINDINGS;

// ========================================================================
// Constants
// ========================================================================

/// The field naming the condition a record binds under.
pub const WHEN_FIELD: &str = "when";

/// What joins a condition's terms, negates one, and compares a name.
const AND: &str = "&&";
const NOT: char = '!';
const EQUALS: &str = "==";
const NOT_EQUALS: &str = "!=";
const OR: char = '|';

/// The names a term compares, and the names that stand alone.
const FOCUS: &str = "focus";
const MODE: &str = "mode";
const LANG: &str = "lang";
const SELECTION: &str = "selection";
const LSP: &str = "lsp";
const COMPLETION: &str = "completion";
const FLOATING: &str = "floating";
const AGENT: &str = "agent";
const FULL_SCREEN: &str = "full-screen";
const DEBUGGING: &str = "debugging";
const PAUSED: &str = "paused";

/// The modes a mode's name alone stands for.
const MODES: [&str; 4] = ["insert", "normal", "replace", "visual"];

// ========================================================================
// Data Structures
// ========================================================================

/// What a key is pressed in, as conditions read it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct KeyContext {
    /// Whether the terminal with the keys runs an agent.
    pub agent: bool,
    /// Whether the completion menu is open.
    pub completion: bool,
    /// Whether a program is being debugged, or built to be.
    pub debugging: bool,
    /// Whether the Floating Terminal has the keys.
    pub floating: bool,
    /// What has the keys: `terminal`, `picker`, or an editor's block
    /// (`editor`, `dir`, `git`, ...).
    pub focus: String,
    /// Whether a full-screen program in the terminal gets the keys.
    pub full_screen: bool,
    /// The language of the file in front, as settings name it.
    pub lang: Option<String>,
    /// Whether a language server serves the file in front.
    pub lsp: bool,
    /// The mode of what has the keys: `insert`, `normal`, `replace`,
    /// `visual`.
    pub mode: Option<String>,
    /// Whether the program being debugged is stopped, to be stepped.
    pub paused: bool,
    /// Whether something is selected.
    pub selection: bool,
}

/// A condition: terms that must all hold.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Condition {
    terms: Vec<Term>,
}

/// One term of a condition, perhaps negated.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Term {
    negated: bool,
    test: Test,
}

/// What a term tests. A compared name holds where any of its values does.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Test {
    Agent,
    Completion,
    Debugging,
    Floating,
    Focus(Vec<String>),
    FullScreen,
    Lang(Vec<String>),
    Lsp,
    Mode(Vec<String>),
    Paused,
    Selection,
}

/// A binding that applies only where its condition holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WhenBinding {
    /// The block it binds in: `window`, or an editor's.
    pub block: String,
    /// The command it runs.
    pub command: String,
    /// Where it applies.
    pub condition: Condition,
    /// The key it answers.
    pub key: Key,
    /// Whether it is the user's own rather than a built-in one.
    pub user: bool,
}

/// Every binding that applies only in a context, in the order read.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WhenMap {
    bindings: Vec<WhenBinding>,
}

// ========================================================================
// Condition
// ========================================================================

impl Condition {
    /// The condition `text` writes, or why it is none.
    pub fn parse(text: &str) -> Result<Self, String> {
        let terms = text
            .split(AND)
            .map(|term| parse_term(term.trim()))
            .collect::<Result<Vec<Term>, String>>()?;
        Ok(Self { terms })
    }

    /// Whether every term holds in `context`.
    pub fn holds(&self, context: &KeyContext) -> bool {
        self.terms.iter().all(|term| {
            let held = match &term.test {
                Test::Completion => context.completion,
                Test::Debugging => context.debugging,
                Test::Floating => context.floating,
                Test::Agent => context.agent,
                Test::FullScreen => context.full_screen,
                Test::Focus(focuses) => focuses.contains(&context.focus),
                Test::Lang(langs) => is_any(context.lang.as_deref(), langs),
                Test::Lsp => context.lsp,
                Test::Mode(modes) => is_any(context.mode.as_deref(), modes),
                Test::Paused => context.paused,
                Test::Selection => context.selection,
            };
            held != term.negated
        })
    }

    /// How specific it is: how many terms it has.
    pub fn specificity(&self) -> usize {
        self.terms.len()
    }
}

// ========================================================================
// WhenMap
// ========================================================================

impl WhenMap {
    /// The bindings `built_in` and then `user` give, in that order.
    pub fn new(built_in: Vec<WhenBinding>, user: Vec<WhenBinding>) -> Self {
        Self {
            bindings: built_in.into_iter().chain(user).collect(),
        }
    }

    /// Whether any binding answers `key`, so a context is worth working out.
    pub fn answers(&self, key: &Key) -> bool {
        let key = key.canonical();
        self.bindings
            .iter()
            .any(|binding| binding.key.canonical() == key)
    }

    /// The binding `key` runs in `context`: of those answering it whose
    /// condition holds, the most specific, the user's over a built-in one,
    /// then the later.
    pub fn lookup(&self, key: &Key, context: &KeyContext) -> Option<&WhenBinding> {
        let key = key.canonical();
        self.bindings
            .iter()
            .enumerate()
            .filter(|(_, binding)| {
                binding.key.canonical() == key && binding.condition.holds(context)
            })
            .max_by_key(|(at, binding)| (binding.condition.specificity(), binding.user, *at))
            .map(|(_, binding)| binding)
    }

    /// The bindings that run in `context`, in the order read: of those whose
    /// condition holds, each that wins its key there.
    pub fn in_force(&self, context: &KeyContext) -> Vec<&WhenBinding> {
        self.bindings
            .iter()
            .filter(|binding| {
                self.lookup(&binding.key, context)
                    .is_some_and(|winner| std::ptr::eq(winner, *binding))
            })
            .collect()
    }

    /// The first key, in the order read, that runs `command` in `context`:
    /// one bound to it there and taken by nothing more specific.
    pub fn key_for(&self, command: &str, context: &KeyContext) -> Option<Key> {
        self.bindings
            .iter()
            .filter(|binding| binding.command == command)
            .map(|binding| binding.key)
            .find(|key| {
                self.lookup(key, context)
                    .is_some_and(|winner| winner.command == command)
            })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The bindings with a condition that `records` give on `platform`, the
/// user's own where `user`, and what is wrong with the records that could
/// not be read, which are left out.
pub fn when_bindings(
    records: &[BindingRecord],
    platform: &str,
    user: bool,
) -> (Vec<WhenBinding>, Vec<String>) {
    let mut bindings = Vec::new();
    let mut problems = Vec::new();
    for record in records {
        let Some(when) = &record.when else {
            continue;
        };
        if record
            .platform
            .as_deref()
            .is_some_and(|only| only != platform)
        {
            continue;
        }
        let command = &record.command;
        let condition = match Condition::parse(when) {
            Ok(condition) => condition,
            Err(why) => {
                problems.push(format!("{command}'s when: {why}"));
                continue;
            }
        };
        for spec in record.keys.iter() {
            match parse_chord_sequence(spec).as_deref() {
                Some([key]) => bindings.push(WhenBinding {
                    block: record.block().to_string(),
                    command: command.clone(),
                    condition: condition.clone(),
                    key: *key,
                    user,
                }),
                Some(_) => problems.push(format!(
                    "{command} \"{spec}\": a binding with a condition is one chord, not a sequence"
                )),
                None => problems.push(format!("{command} \"{spec}\" is no chord")),
            }
        }
    }
    (bindings, problems)
}

/// The bindings with a condition the built-in `keybindings.darl` gives on
/// this platform.
pub fn default_when_bindings() -> Vec<WhenBinding> {
    let records = read_records(DEFAULT_KEYBINDINGS).expect("the built-in keybindings read");
    when_bindings(&records, std::env::consts::OS, false).0
}

/// One term, `!` and all, or why it is none.
fn parse_term(text: &str) -> Result<Term, String> {
    if text.is_empty() {
        return Err("an empty term".to_string());
    }
    if let Some((name, value)) = text.split_once(NOT_EQUALS) {
        let test = compared(name.trim(), value.trim())?;
        return Ok(Term {
            negated: true,
            test,
        });
    }
    if let Some((name, value)) = text.split_once(EQUALS) {
        let test = compared(name.trim(), value.trim())?;
        return Ok(Term {
            negated: false,
            test,
        });
    }
    let (negated, name) = match text.strip_prefix(NOT) {
        Some(rest) => (true, rest.trim()),
        None => (false, text),
    };
    let test = match name {
        SELECTION => Test::Selection,
        LSP => Test::Lsp,
        COMPLETION => Test::Completion,
        FLOATING => Test::Floating,
        AGENT => Test::Agent,
        FULL_SCREEN => Test::FullScreen,
        DEBUGGING => Test::Debugging,
        PAUSED => Test::Paused,
        mode if MODES.contains(&mode) => Test::Mode(vec![mode.to_string()]),
        FOCUS | MODE | LANG => return Err(format!("`{name}` is compared: `{name} == …`")),
        focus if is_word(focus) => Test::Focus(vec![focus.to_string()]),
        _ => return Err(format!("`{text}` is no term")),
    };
    Ok(Term { negated, test })
}

/// The test `name == value` makes, `value` one name or several joined by
/// `|`.
fn compared(name: &str, value: &str) -> Result<Test, String> {
    let values: Vec<String> = value.split(OR).map(|one| one.trim().to_string()).collect();
    if let Some(bad) = values.iter().find(|one| !is_word(one)) {
        return Err(format!("`{bad}` is no value"));
    }
    match name {
        FOCUS => Ok(Test::Focus(values)),
        LANG => Ok(Test::Lang(values)),
        MODE => match values.iter().find(|one| !MODES.contains(&one.as_str())) {
            Some(bad) => Err(format!("`{bad}` is no mode")),
            None => Ok(Test::Mode(values)),
        },
        _ => Err(format!("`{name}` is nothing a condition compares")),
    }
}

/// Whether `value` is there and one of `values`.
fn is_any(value: Option<&str>, values: &[String]) -> bool {
    value.is_some_and(|value| values.iter().any(|one| one == value))
}

/// Whether `text` is one word a name or a value may be: letters, digits,
/// `.`, `-`, and `_`.
fn is_word(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    use crate::input::KeyCode;

    fn context(focus: &str, mode: &str) -> KeyContext {
        KeyContext {
            focus: focus.to_string(),
            mode: Some(mode.to_string()),
            ..KeyContext::default()
        }
    }

    #[test]
    fn test_completion_holds_while_the_menu_is_open_and_outranks_the_mode_alone() {
        let condition = Condition::parse("completion && insert").expect("parses");
        let open = KeyContext {
            completion: true,
            ..context("editor", "insert")
        };
        assert!(condition.holds(&open));
        assert!(!condition.holds(&context("editor", "insert")));
        assert!(
            Condition::parse("!completion")
                .expect("parses")
                .holds(&context("editor", "insert"))
        );
    }

    #[test]
    fn test_a_condition_holds_only_where_every_term_does() {
        let condition = Condition::parse("editor && !insert && lang == rust").expect("parses");
        let mut here = context("editor", "normal");
        assert!(!condition.holds(&here), "no language yet");
        here.lang = Some("rust".to_string());
        assert!(condition.holds(&here));
        assert!(!condition.holds(&KeyContext {
            mode: Some("insert".into()),
            ..here.clone()
        }));
        assert!(!condition.holds(&KeyContext {
            focus: "git".into(),
            ..here
        }));
        assert_eq!(condition.specificity(), 3);
        let unlike = Condition::parse("focus != terminal && selection").expect("parses");
        let selected = KeyContext {
            selection: true,
            ..context("dir", "normal")
        };
        assert!(unlike.holds(&selected));
        assert!(!unlike.holds(&KeyContext {
            selection: true,
            ..context("terminal", "insert")
        }));
    }

    #[test]
    fn test_a_condition_that_cannot_be_read_says_why() {
        for bad in [
            "",
            "lsp &&",
            "mode == sleeping",
            "colour == red",
            "focus",
            "a b",
        ] {
            assert!(Condition::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn test_the_most_specific_binding_wins_then_the_user_s_then_the_later() {
        let key = Key::plain(KeyCode::F(2));
        let binding = |command: &str, when: &str, user: bool| WhenBinding {
            block: "window".to_string(),
            command: command.to_string(),
            condition: Condition::parse(when).expect("parses"),
            key,
            user,
        };
        let map = WhenMap::new(
            vec![
                binding("built_in", "editor", false),
                binding("narrow", "editor && lsp", false),
            ],
            vec![binding("mine", "editor", true)],
        );
        let plain = context("editor", "normal");
        assert_eq!(
            map.lookup(&key, &plain).map(|b| b.command.as_str()),
            Some("mine")
        );
        let served = KeyContext { lsp: true, ..plain };
        assert_eq!(
            map.lookup(&key, &served).map(|b| b.command.as_str()),
            Some("narrow")
        );
        assert_eq!(map.lookup(&key, &context("terminal", "insert")), None);
        assert!(!map.answers(&Key::plain(KeyCode::F(3))));
    }

    #[test]
    fn test_in_force_lists_each_key_s_winner_where_its_condition_holds() {
        let binding = |command: &str, when: &str, code| WhenBinding {
            block: "window".to_string(),
            command: command.to_string(),
            condition: Condition::parse(when).expect("parses"),
            key: Key::plain(KeyCode::F(code)),
            user: false,
        };
        let map = WhenMap::new(
            vec![
                binding("terminal_only", "terminal", 2),
                binding("shadowed", "editor", 3),
                binding("narrow", "editor && lsp", 3),
                binding("anywhere_in_editor", "editor", 4),
            ],
            Vec::new(),
        );
        let served = KeyContext {
            lsp: true,
            ..context("editor", "normal")
        };
        let commands: Vec<&str> = map
            .in_force(&served)
            .into_iter()
            .map(|binding| binding.command.as_str())
            .collect();
        assert_eq!(commands, ["narrow", "anywhere_in_editor"]);
    }

    #[test]
    fn test_a_value_joined_by_bars_holds_for_any_of_its_names_and_its_negation_for_none() {
        let editing = |lang: &str| KeyContext {
            lang: Some(lang.to_string()),
            ..context("editor", "normal")
        };
        let either = Condition::parse("lang == latex | bibtex").expect("parses");
        assert!(either.holds(&editing("latex")));
        assert!(either.holds(&editing("bibtex")));
        assert!(!either.holds(&editing("rust")));
        assert!(!either.holds(&context("terminal", "insert")));
        let neither = Condition::parse("lang != latex|bibtex").expect("parses");
        assert!(!neither.holds(&editing("bibtex")));
        assert!(neither.holds(&editing("rust")));
        assert!(
            Condition::parse("git|dir && insert|visual").is_err_and(|why| why.contains("git|dir")),
            "a bare word is one focus, never a list"
        );
        assert!(
            Condition::parse("mode == insert|sleeping").is_err_and(|why| why.contains("sleeping"))
        );
        assert!(Condition::parse("lang == latex|").is_err());
    }

    #[test]
    fn test_the_synctex_keys_bind_only_in_the_files_each_command_works_on() {
        let map = WhenMap::new(default_when_bindings(), Vec::new());
        let editing = |lang: &str| KeyContext {
            lang: Some(lang.to_string()),
            ..context("editor", "normal")
        };
        let cases = [
            ("F6", "latex", Some("show_in_pdf")),
            ("F6", "bibtex", Some("show_in_pdf")),
            ("F6", "markdown", Some("preview_markdown")),
            ("F6", "rust", None),
            ("S-F6", "latex", Some("show_in_pdf_in_other_pane")),
            ("S-F6", "markdown", Some("preview_markdown")),
            ("F7", "bibtex", Some("show_in_pdf_in_other_pane")),
            ("F7", "markdown", Some("preview_markdown")),
            ("F7", "rust", None),
            ("M-S-c", "latex", Some("find_citation")),
            ("M-S-c", "bibtex", None),
            ("M-S-c", "rust", None),
        ];
        for (spec, lang, expected) in cases {
            let key = parse_chord_sequence(spec).expect("a chord")[0];
            assert_eq!(
                map.lookup(&key, &editing(lang)).map(|b| b.command.as_str()),
                expected,
                "{spec} in {lang}"
            );
        }
        let f6 = parse_chord_sequence("F6").expect("a chord")[0];
        assert_eq!(map.lookup(&f6, &context("terminal", "insert")), None);
    }

    #[test]
    fn test_the_step_keys_are_the_debugger_s_only_while_a_program_is_debugged() {
        let map = WhenMap::new(default_when_bindings(), Vec::new());
        let at = |focus: &str, debugging, paused| KeyContext {
            debugging,
            paused,
            ..context(focus, "normal")
        };
        let idle = at("editor", false, false);
        let running = at("editor", true, false);
        let paused = at("editor", true, true);
        let shell = at("terminal", true, true);
        let cases = [
            ("F5", &idle, Some("start_or_continue")),
            ("F5", &shell, None),
            ("S-F5", &idle, None),
            // From a terminal too: it may be the program's own.
            ("S-F5", &shell, Some("stop_debugging")),
            ("F6", &running, Some("pause_program")),
            ("F6", &paused, None),
            ("F9", &idle, Some("toggle_breakpoint")),
            // Full screen, by the window's own table.
            ("F11", &idle, None),
            // One pressed again before the step is over is no full screen.
            ("F11", &running, Some("step_into")),
            ("F11", &paused, Some("step_into")),
            ("F11", &shell, None),
        ];
        for (spec, context, expected) in cases {
            let key = parse_chord_sequence(spec).expect("a chord")[0];
            assert_eq!(
                map.lookup(&key, context).map(|b| b.command.as_str()),
                expected,
                "{spec} in {context:?}"
            );
        }
    }

    #[test]
    fn test_m_dot_goes_to_a_definition_only_in_the_text_editor_s_normal_mode() {
        let map = WhenMap::new(default_when_bindings(), Vec::new());
        let key = parse_chord_sequence("M-.").expect("a chord")[0];
        let found = |focus: &str, mode: &str| {
            map.lookup(&key, &context(focus, mode))
                .map(|binding| binding.command.clone())
        };
        assert_eq!(
            found("editor", "normal").as_deref(),
            Some("go_to_definition")
        );
        assert_eq!(found("editor", "insert"), None);
        assert_eq!(
            found("terminal", "insert"),
            None,
            "the window's open_path_at_cursor"
        );
    }

    #[test]
    fn test_c_m_j_moves_a_pane_s_terminal_up_and_docks_the_floating_one() {
        let map = WhenMap::new(default_when_bindings(), Vec::new());
        let key = parse_chord_sequence("C-M-j").expect("a chord")[0];
        let found = |context: &KeyContext| {
            map.lookup(&key, context)
                .map(|binding| binding.command.clone())
        };
        let floating = KeyContext {
            floating: true,
            ..context("terminal", "insert")
        };
        assert_eq!(
            found(&context("terminal", "insert")).as_deref(),
            Some("move_to_floating_terminal")
        );
        assert_eq!(found(&floating).as_deref(), Some("dock_floating_terminal"));
        assert_eq!(found(&context("editor", "normal")), None);
    }

    #[test]
    fn test_the_tab_brackets_are_a_full_screen_program_s_but_never_an_agent_s() {
        let map = WhenMap::new(default_when_bindings(), Vec::new());
        let shell = context("terminal", "insert");
        let vim = KeyContext {
            full_screen: true,
            ..shell.clone()
        };
        let agent = KeyContext {
            agent: true,
            ..vim.clone()
        };
        for (chord, command) in [("C-]", "next_tab"), ("C-[", "prev_tab")] {
            let key = parse_chord_sequence(chord).expect("a chord")[0];
            let found = |context: &KeyContext| {
                map.lookup(&key, context)
                    .map(|binding| binding.command.clone())
            };
            assert_eq!(found(&shell).as_deref(), Some(command), "{chord}");
            assert_eq!(found(&vim), None, "{chord} is the program's");
            assert_eq!(found(&agent).as_deref(), Some(command), "{chord}");
            assert_eq!(found(&context("git", "normal")).as_deref(), Some(command));
        }
    }

    #[test]
    fn test_c_s_e_writes_to_an_agent_from_its_terminal_or_a_file_s_lines() {
        let map = WhenMap::new(default_when_bindings(), Vec::new());
        let key = parse_chord_sequence("C-S-e").expect("a chord")[0];
        let found = |context: &KeyContext| {
            map.lookup(&key, context)
                .map(|binding| binding.command.clone())
        };
        let agent = KeyContext {
            agent: true,
            ..context("terminal", "insert")
        };
        assert_eq!(found(&agent).as_deref(), Some("write_agent_prompt"));
        assert_eq!(found(&context("terminal", "insert")), None, "a shell's own");
        // Over lines of a file, it writes about them; Dir renames with it.
        for focus in ["editor", "git", "diff"] {
            let comment = found(&context(focus, "normal"));
            assert_eq!(comment.as_deref(), Some("comment_on_selection"), "{focus}");
        }
        assert_eq!(found(&context("dir", "normal")), None);
    }

    #[test]
    fn test_a_file_s_lines_with_a_condition_are_read_and_the_rest_left_to_the_blocks() {
        let records = read_records(
            r#"bindings = [
  { command = new_terminal, keys = "C-t" }
  { command = rename_symbol, keys = "F2", context = editor, when = "lsp" }
  { command = split, keys = "C-x", when = "terminal", platform = macos }
  { command = long, keys = "M-g x", when = "terminal" }
  { command = broken, keys = "F3", when = "mode == sleeping" }
]"#,
        )
        .expect("reads");
        let (bindings, problems) = when_bindings(&records, "linux", true);
        assert_eq!(bindings.len(), 1, "{bindings:?}");
        assert_eq!(
            (bindings[0].block.as_str(), bindings[0].command.as_str()),
            ("editor", "rename_symbol")
        );
        assert_eq!(problems.len(), 2, "{problems:?}");
        let (on_mac, _) = when_bindings(&records, "macos", true);
        assert_eq!(on_mac.len(), 2, "the macOS line binds there");
    }
}
