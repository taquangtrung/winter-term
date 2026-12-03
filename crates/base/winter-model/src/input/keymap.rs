//! Configurable bindings: the chord tables a `keybindings.kdl` builds, how
//! its blocks merge over the defaults, and what is wrong with them.

use std::collections::{HashMap, HashSet};

use crate::editor::EditorCommand;

use super::actions::{EditBinding, IndexAction, WindowAction};
use super::chord::{find_chord, format_key, format_sequence, parse_chord_sequence};
use super::keyfile::blocks_for_platform;
use super::sequence::{MAX_SEQUENCE_LEN, SequenceMap, SequenceMatch};
use super::{Action, Key, KeyCode, Mods};

// ========================================================================
// Data Structures
// ========================================================================

/// The configurable key bindings: window commands, line edits, and each
/// editor's own commands. A binding is either a direct chord (e.g. `C-h` to
/// focus left) or a sequence of up to
/// [`MAX_SEQUENCE_LEN`] chords (e.g. `M-g`
/// then `M-h` to move a tab). Built from defaults and overlaid with config via
/// [`Keymap::from_blocks`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Keymap {
    /// Direct chords: the full key (with modifiers) triggers the action.
    pub(super) direct: Vec<(Key, WindowAction)>,
    /// Line-edit and prompt-history chords (e.g. `C-DEL` → delete word
    /// back, `C-/` → undo, `C-\` → redo).
    pub(super) editing: Vec<(Key, EditBinding)>,
    /// Chords for globally-intercepted actions (settings, font size, tab/pane
    /// management, palette toggles): looked up before the command palette, tab
    /// rename, and settings overlays get a chance to consume the key.
    pub(super) global: Vec<(Key, WindowAction)>,
    /// Chords bound to one specific pane/tab index (config actions
    /// `close_pane_N`/`focus_pane_N`/`goto_tab_N`, `N` = `1..9`).
    pub(super) index_specific: Vec<(Key, IndexAction)>,
    /// Direct chords bound to a command-palette action name with no
    /// `WindowAction` variant (`mux_new_session`, `export_block_svg`, …),
    /// dispatched through `run_command` instead of `to_action()`.
    pub named: Vec<(Key, String)>,
    /// Window sequences, each naming a `WindowAction`, an index action, or a
    /// command-palette name, resolved the way a single chord's name is.
    pub(super) sequences: SequenceMap,
    /// Each editor's own bindings, by the `keybindings.kdl` block naming them
    /// (`git`, `dir`, ...): commands the editor runs by name, looked up only
    /// while that editor has focus and ahead of the window's own sequences.
    pub(super) editor_sequences: HashMap<String, SequenceMap>,
}

/// What the chords typed so far resolve to, across the window's sequences and
/// the focused editor's.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SequenceStep {
    /// No binding starts with them.
    Miss,
    /// They start a binding: wait for the next key.
    Pending,
    /// A window binding: dispatch this action.
    Run(Action),
    /// A binding of the focused editor's: run the editor command of this name.
    Editor(String),
}
/// The built-in default keybindings, embedded from the canonical file (also
/// installed as a reference copy at `~/.config/winter-term/keybindings.kdl`).
/// [`Keymap::default`] parses this through the same pipeline used for
/// the user's own config, so there is exactly one place defining what the
/// defaults are.
pub(super) const DEFAULT_KEYBINDINGS_KDL: &str = include_str!("../../builtin/keybindings.kdl");
/// The `keybindings.kdl` block of window commands.
pub(super) const WINDOW_BLOCK: &str = "window";
/// The `keybindings.kdl` block of line edits.
pub(super) const EDITING_BLOCK: &str = "editing";
/// The `keybindings.kdl` blocks that are not an editor's: every other block
/// names one editor's own commands.
const NON_EDITOR_BLOCKS: [&str; 5] = [EDITING_BLOCK, "insert", "normal", "visual", WINDOW_BLOCK];
impl Keymap {
    /// An unbound keymap: no chords at all. Only ever used as the starting
    /// point for a merge, which immediately layers the built-in defaults onto
    /// it before anything else.
    pub(super) fn empty() -> Self {
        Self {
            direct: vec![],
            editing: vec![],
            global: vec![],
            index_specific: vec![],
            named: vec![],
            sequences: SequenceMap::default(),
            editor_sequences: HashMap::new(),
        }
    }

    /// Build a keymap from the `window` and `editing` blocks, layered onto
    /// the built-in defaults, trusting every command name. A configured
    /// binding replaces every default chord for that same action, so
    /// rebinding `split_vertical` drops its default chord; actions left
    /// unmentioned keep their defaults.
    pub fn from_config(
        window: Option<&HashMap<String, String>>,
        editing: Option<&HashMap<String, String>>,
    ) -> Self {
        let mut blocks = HashMap::new();
        for (block, bindings) in [(WINDOW_BLOCK, window), (EDITING_BLOCK, editing)] {
            if let Some(bindings) = bindings {
                blocks.insert(block.to_string(), bindings.clone());
            }
        }
        Self::from_blocks(&blocks)
    }

    /// Build a keymap from every block of a `keybindings.kdl` over the
    /// defaults, trusting every command name.
    pub fn from_blocks(blocks: &Blocks) -> Self {
        Self::merge(blocks, None).0
    }

    /// Build a keymap from every block of a `keybindings.kdl` over the
    /// defaults, and say what in `blocks` could never run, one line each: a
    /// spec that is no chord, a command `catalog` does not know, a block no
    /// editor has, bindings that overlap, and an editor's chord a global chord
    /// takes first. A binding reported is a binding left out, so what is
    /// reported is exactly what did not bind.
    pub fn load(blocks: &Blocks, catalog: Catalog) -> (Self, Vec<String>) {
        Self::merge(blocks, Some(catalog))
    }

    /// The defaults, then `blocks` over them, checking names against
    /// `catalog` when there is one. Only `blocks` is reported on: the
    /// defaults are checked by a test instead, and never blamed on the
    /// user's file.
    fn merge(blocks: &Blocks, catalog: Option<Catalog>) -> (Self, Vec<String>) {
        let mut keymap = Self::empty();
        let mut defaults_report = Report::new(catalog);
        keymap.apply_blocks(&default_bindings_maps(), &mut defaults_report);
        let mut report = Report::new(catalog);
        keymap.apply_blocks(blocks, &mut report);
        (keymap, report.problems)
    }

    /// Overlay every block of one file, in a fixed order: `window`, then
    /// `editing`, then each editor's.
    fn apply_blocks(&mut self, blocks: &Blocks, report: &mut Report) {
        let mut sorted: Vec<(&String, &HashMap<String, String>)> = blocks.iter().collect();
        sorted.sort_by_key(|(block, _)| match block.as_str() {
            WINDOW_BLOCK => (0, block.as_str()),
            EDITING_BLOCK => (1, block.as_str()),
            other => (2, other),
        });
        // Bindings answering the same keys, by namespace: `window` and
        // `editing` share one, and each editor's block is one of its own.
        let mut namespaces: Vec<(&str, Vec<Parsed>)> = Vec::new();
        let mut editor_bindings: Vec<Parsed> = Vec::new();
        for (block, bindings) in sorted {
            let block = block.as_str();
            match block {
                WINDOW_BLOCK => {
                    let parsed = parse_block(block, bindings, MAX_SEQUENCE_LEN, report);
                    self.apply_window_bindings(&parsed, report);
                    push_namespace(&mut namespaces, WINDOW_BLOCK, parsed);
                }
                EDITING_BLOCK => {
                    let parsed = parse_block(block, bindings, 1, report);
                    self.apply_editing_bindings(&parsed, report);
                    push_namespace(&mut namespaces, WINDOW_BLOCK, parsed);
                }
                _ if NON_EDITOR_BLOCKS.contains(&block) => {
                    report.push(format!("`{block}` is not configurable yet"));
                }
                _ => {
                    let Some(commands) = report.editor_commands(block) else {
                        report.push(format!("`{block}` is no editor's block"));
                        continue;
                    };
                    let parsed = parse_block(block, bindings, MAX_SEQUENCE_LEN, report);
                    let parsed = self.apply_editor_bindings(block, parsed, commands, report);
                    editor_bindings.extend(parsed.iter().cloned());
                    push_namespace(&mut namespaces, block, parsed);
                }
            }
        }
        for (_, parsed) in &namespaces {
            report_overlaps(parsed, report);
        }
        // A global chord is taken before any editor sees the key, so an editor's
        // binding that opens with one is dead.
        for parsed in &editor_bindings {
            if find_chord(&self.global, &parsed.keys[0]).is_some() {
                report.push(format!(
                    "{} never runs: \"{}\" is a global chord, taken before any editor sees it",
                    parsed.at,
                    format_key(&parsed.keys[0])
                ));
            }
        }
    }

    /// Overlay one editor's block, leaving out any command the editor does not
    /// have. A configured binding replaces every prior binding of that
    /// command, and takes its chords from any other. Returns what it bound.
    fn apply_editor_bindings(
        &mut self,
        block: &str,
        parsed: Vec<Parsed>,
        commands: Option<&[EditorCommand]>,
        report: &mut Report,
    ) -> Vec<Parsed> {
        let parsed: Vec<Parsed> = parsed
            .into_iter()
            .filter(|binding| {
                let is_known =
                    commands.is_none_or(|commands| commands.iter().any(|c| c.name == binding.name));
                if !is_known {
                    report.unknown_command(binding);
                }
                is_known
            })
            .collect();
        let sequences = self.editor_sequences.entry(block.to_string()).or_default();
        for binding in &parsed {
            sequences.unbind_commands(|bound| bound == binding.name);
        }
        for binding in &parsed {
            sequences.bind(binding.keys.clone(), binding.name.clone());
        }
        parsed
    }

    /// Overlay the `window` block onto the window chords. A configured
    /// binding replaces every prior chord for that same action; a single
    /// chord bound to a palette-only name becomes a named binding, displacing
    /// any `WindowAction` on that same chord. A name nothing runs is left
    /// out.
    fn apply_window_bindings(&mut self, bindings: &[Parsed], report: &mut Report) {
        let mut parsed: Vec<(Key, WindowAction)> = Vec::new();
        let mut index: Vec<(Key, IndexAction)> = Vec::new();
        let mut named: Vec<(Key, String)> = Vec::new();
        let mut sequences: Vec<(Vec<Key>, String)> = Vec::new();
        for binding in bindings {
            let name = binding.name.as_str();
            if !report.knows_window_command(name) {
                report.unknown_command(binding);
                continue;
            }
            match (binding.keys.as_slice(), WindowAction::from_name(name)) {
                // A sequence resolves its name when it runs, so any command
                // a single chord can name, a sequence can too.
                ([_, _, ..], _) => sequences.push((binding.keys.clone(), binding.name.clone())),
                ([single], Some(action)) => parsed.push((*single, action)),
                ([single], None) => match IndexAction::from_name(name) {
                    Some(action) => index.push((*single, action)),
                    None => named.push((*single, binding.name.clone())),
                },
                ([], _) => {}
            }
        }
        self.apply_index_bindings(index);

        // A chord belongs to one command: the one configured last takes it
        // from whatever held it, in every table that answers a chord, and a
        // chord that runs a command cannot also open a sequence.
        for key in named
            .iter()
            .map(|(key, _)| key)
            .chain(parsed.iter().map(|(key, _)| key))
        {
            self.unbind_chord(key);
            self.sequences.unbind_leader(key);
        }
        // A command named again keeps only the chords configured for it now.
        let renamed: HashSet<String> = named.iter().map(|(_, name)| name.clone()).collect();
        self.named.retain(|(_, name)| !renamed.contains(name));
        self.sequences
            .unbind_commands(|name| renamed.contains(name));
        self.named.extend(named);

        let rebound: HashSet<WindowAction> = parsed.iter().map(|(_, action)| *action).collect();
        self.direct.retain(|(_, action)| !rebound.contains(action));
        self.global.retain(|(_, action)| !rebound.contains(action));
        self.sequences.unbind_commands(|name| {
            WindowAction::from_name(name).is_some_and(|action| rebound.contains(&action))
        });
        for (key, action) in parsed {
            match action.is_global() {
                true => self.global.push((key, action)),
                false => self.direct.push((key, action)),
            }
        }

        // Last, so that where the block's own bindings overlap, the longer
        // one is kept: a sequence takes its leader from a chord of the block.
        self.apply_window_sequences(sequences);
    }

    /// Bind the sequences of a `window` block. Each replaces every prior
    /// binding of its command, a sequence or a single chord, and its leader
    /// stops being a chord of its own, since it could then never open.
    fn apply_window_sequences(&mut self, sequences: Vec<(Vec<Key>, String)>) {
        for (_, name) in &sequences {
            let action = WindowAction::from_name(name);
            self.sequences.unbind_commands(|bound| {
                bound == name.as_str()
                    || (action.is_some() && WindowAction::from_name(bound) == action)
            });
            if let Some(action) = action {
                self.direct.retain(|(_, bound)| *bound != action);
                self.global.retain(|(_, bound)| *bound != action);
            }
        }
        for (keys, name) in sequences {
            self.unbind_chord(&keys[0]);
            self.sequences.bind(keys, name);
        }
    }

    /// Free `key` in every table that answers a single chord, so the binding
    /// added next is the only one on it.
    fn unbind_chord(&mut self, key: &Key) {
        self.direct.retain(|(k, _)| k != key);
        self.global.retain(|(k, _)| k != key);
        self.index_specific.retain(|(k, _)| k != key);
        self.named.retain(|(k, _)| k != key);
    }

    /// Overlay the `close_pane_N`/`focus_pane_N`/`goto_tab_N` bindings from
    /// the `window` block. A configured chord replaces every prior chord for
    /// that same specific index, including the built-in default.
    fn apply_index_bindings(&mut self, parsed: Vec<(Key, IndexAction)>) {
        let rebound: HashSet<IndexAction> = parsed.iter().map(|(_, action)| *action).collect();
        self.index_specific
            .retain(|(_, action)| !rebound.contains(action));
        for (key, _) in &parsed {
            self.unbind_chord(key);
            self.sequences.unbind_leader(key);
        }
        self.index_specific.extend(parsed);
    }

    /// Overlay the `editing` block onto the line-edit chords. A configured
    /// binding replaces every prior chord for that same action; a name that
    /// is no line edit is left out.
    fn apply_editing_bindings(&mut self, bindings: &[Parsed], report: &mut Report) {
        let mut parsed: Vec<(Key, EditBinding)> = Vec::new();
        for binding in bindings {
            match EditBinding::from_name(&binding.name) {
                Some(action) => parsed.push((binding.keys[0], action)),
                None => report.unknown_command(binding),
            }
        }
        let rebound: HashSet<EditBinding> = parsed.iter().map(|(_, action)| *action).collect();
        self.editing.retain(|(_, action)| !rebound.contains(action));
        // A line edit's chord would never reach it from under a sequence.
        for (key, _) in &parsed {
            self.sequences.unbind_leader(key);
        }
        self.editing.extend(parsed);
    }

    /// The [`Action`] a direct chord triggers: a `WindowAction` chord first
    /// (skipped without falling through when it's a scroll binding and
    /// `is_alt_screen` is true), else a palette-only named command.
    pub fn direct_action(&self, key: &Key, is_alt_screen: bool) -> Option<Action> {
        if let Some(action) = find_chord(&self.direct, key) {
            return (!(is_alt_screen && action.yields_to_full_screen()))
                .then(|| action.to_action());
        }
        find_chord(&self.named, key).map(Action::RunCommand)
    }

    /// The globally-intercepted [`Action`] a chord triggers, if any (see
    /// [`WindowAction::is_global`]). Checked before the command palette, tab
    /// rename, and settings overlays get a chance to consume the key.
    pub fn global_action(&self, key: &Key) -> Option<Action> {
        find_chord(&self.global, key).map(WindowAction::to_action)
    }

    /// The pane/tab action a chord triggers via an index binding
    /// (`close_pane_N`/`focus_pane_N`/`goto_tab_N`), if any, including the
    /// built-in defaults.
    pub(super) fn specific_index_action(&self, key: &Key) -> Option<Action> {
        find_chord(&self.index_specific, key).map(IndexAction::to_action)
    }

    /// The line-edit or prompt-history binding a chord triggers, if any. Like
    /// [`direct_action`](Self::direct_action) it retries with the unshifted glyph
    /// so specs using the physical key label still match.
    pub fn edit_binding(&self, key: &Key) -> Option<EditBinding> {
        find_chord(&self.editing, key)
    }

    /// What the chords in `typed` resolve to. `editor` names the focused
    /// editor's block, whose bindings are looked up first: an editor may bind a
    /// sequence under a window leader (`M-g r` in Git beside `M-g M-h`).
    pub fn resolve_sequence(&self, typed: &[Key], editor: Option<&str>) -> SequenceStep {
        let editor_match = self.editor_map(editor).map(|map| map.lookup(typed));
        if let Some(SequenceMatch::Exact(name)) = editor_match {
            return SequenceStep::Editor(name.to_string());
        }
        // A single chord is a window sequence's leader at most: the window's
        // own single chords resolve by mode, after this.
        let window_match = match typed.len() > 1
            || typed
                .first()
                .is_some_and(|key| self.sequences.has_leader(key))
        {
            true => self.sequences.lookup(typed),
            false => SequenceMatch::Miss,
        };
        match (editor_match, window_match) {
            (_, SequenceMatch::Exact(name)) => SequenceStep::Run(command_action(name)),
            (Some(SequenceMatch::Prefix), _) | (_, SequenceMatch::Prefix) => SequenceStep::Pending,
            (Some(SequenceMatch::Exact(_) | SequenceMatch::Miss) | None, SequenceMatch::Miss) => {
                SequenceStep::Miss
            }
        }
    }

    /// The keys that can follow `typed`, each with what it does, for the
    /// which-key hint: the focused editor's first, then the window's. `label`
    /// words a command from the editor block naming it (`None` for the
    /// window's) and its name.
    pub fn sequence_hint(
        &self,
        typed: &[Key],
        editor: Option<&str>,
        label: impl Fn(Option<&str>, &str) -> String,
    ) -> Vec<(String, String)> {
        let mut items = match (editor, self.editor_map(editor)) {
            (Some(block), Some(map)) => map.continuations(typed, |name| label(Some(block), name)),
            (None, _) | (Some(_), None) => Vec::new(),
        };
        for item in self
            .sequences
            .continuations(typed, |name| label(None, name))
        {
            if !items.iter().any(|(key, _)| *key == item.0) {
                items.push(item);
            }
        }
        items
    }

    /// The focused editor's bindings, if it has a block.
    fn editor_map(&self, editor: Option<&str>) -> Option<&SequenceMap> {
        self.editor_sequences.get(editor?)
    }

    /// The chords bound to the editor command `name` in `block`, formatted, or
    /// an empty string when it is unbound.
    pub fn editor_chord_hint(&self, block: &str, name: &str) -> String {
        self.editor_map(Some(block))
            .and_then(|map| map.keys_for(name))
            .map(format_sequence)
            .unwrap_or_default()
    }
}

/// The action a key bound to the command `name` runs: a window command, an
/// index command, or else the command-palette entry of that name.
pub fn command_action(name: &str) -> Action {
    WindowAction::from_name(name)
        .map(WindowAction::to_action)
        .or_else(|| IndexAction::from_name(name).map(IndexAction::to_action))
        .unwrap_or_else(|| Action::RunCommand(name.to_string()))
}
impl Default for Keymap {
    /// Built from the embedded default keybindings ([`DEFAULT_KEYBINDINGS_KDL`])
    /// through the same parsing pipeline as user config: see
    /// [`from_config`](Self::from_config).
    fn default() -> Self {
        Self::from_config(None, None)
    }
}
/// A `keybindings.kdl` as parsed: its blocks, by name, of spec to command.
pub type Blocks = HashMap<String, HashMap<String, String>>;

/// The commands that exist beyond the keymap's own, for telling a binding
/// that runs one from a typo. The app supplies it; the model knows neither
/// the palette's list nor the editors'.
#[derive(Clone, Copy)]
pub struct Catalog {
    /// Whether a name is a command-palette command.
    pub is_command: fn(&str) -> bool,
    /// The commands an editor's block may bind, or `None` for no editor's block.
    pub editor_commands: fn(&str) -> Option<&'static [EditorCommand]>,
}

/// One binding of a block as parsed: its keys, the command it names, and
/// where it was written, for a report.
#[derive(Clone, Debug)]
struct Parsed {
    at: String,
    keys: Vec<Key>,
    name: String,
}

/// What a merge found wrong, and what it checks names against: with no
/// catalog, every name is trusted.
struct Report {
    catalog: Option<Catalog>,
    problems: Vec<String>,
}

impl Report {
    fn new(catalog: Option<Catalog>) -> Self {
        Self {
            catalog,
            problems: Vec::new(),
        }
    }

    fn push(&mut self, problem: String) {
        self.problems.push(problem);
    }

    fn unknown_command(&mut self, binding: &Parsed) {
        self.push(format!(
            "{} runs unknown command \"{}\"",
            binding.at, binding.name
        ));
    }

    /// Whether a `window` binding's name runs anything.
    fn knows_window_command(&self, name: &str) -> bool {
        WindowAction::from_name(name).is_some()
            || IndexAction::from_name(name).is_some()
            || self
                .catalog
                .is_none_or(|catalog| (catalog.is_command)(name))
    }

    /// The commands `block` may bind: `Some(None)` when every name is
    /// trusted, `None` when the block is no editor's.
    fn editor_commands(&self, block: &str) -> Option<Option<&'static [EditorCommand]>> {
        match self.catalog {
            Some(catalog) => (catalog.editor_commands)(block).map(Some),
            None => Some(None),
        }
    }
}

/// The blocks whose keys Winter takes while a terminal has the keyboard,
/// before the program in it sees them: the window's, the prompt's line
/// editing, and Insert mode's. Normal and Visual are Winter's own modes,
/// whose keys never reach the program.
const TERMINAL_BLOCKS: [&str; 3] = [WINDOW_BLOCK, EDITING_BLOCK, "insert"];

/// The control characters past the letters that a chord sends a terminal
/// program: `C-@`, `C-[` (Escape), `C-\`, `C-]`, `C-^`, `C-_`.
const CONTROL_PUNCTUATION: [char; 6] = ['@', '[', '\\', ']', '^', '_'];

/// What the user's `blocks` bind that programs in terminals lose: a binding
/// in a block Winter takes keys by in a terminal ([`TERMINAL_BLOCKS`]) that
/// starts with a control character, which shells and editors read (`C-a`,
/// `C-r`, nano's `C-x`), a sequence led by one included, as a warning each,
/// in spec order. A binding that unbinds (`none`) takes nothing, and one
/// the same as in `defaults` is Winter's own choice, made knowingly (its
/// `C-j`, `C-[`, `C-]`), not the user's.
pub fn terminal_clashes(blocks: &Blocks, defaults: &Blocks) -> Vec<String> {
    let mut clashes = Vec::new();
    for block in TERMINAL_BLOCKS {
        let Some(bindings) = blocks.get(block) else {
            continue;
        };
        let default = defaults.get(block);
        for (spec, name) in in_spec_order(bindings) {
            if default.and_then(|default| default.get(spec)) == Some(name) {
                continue;
            }
            let Some(first) = parse_chord_sequence(spec).and_then(|keys| keys.first().copied())
            else {
                continue;
            };
            if is_control_character(&first) {
                clashes.push(format!(
                    "{block}: \"{spec}\" ({name}) takes {} from programs in terminals \
                     (shells, nano, Emacs, an agent's own keys); bind it to another key",
                    format_key(&first)
                ));
            }
        }
    }
    clashes
}

/// Whether `key` sends a terminal program a control character: Ctrl and a
/// letter, or one of [`CONTROL_PUNCTUATION`], with no other modifier.
fn is_control_character(key: &Key) -> bool {
    match key.chord() {
        // key-table: what a chord sends a program, not a binding
        (Mods::CTRL, KeyCode::Char(c)) => {
            c.is_ascii_alphabetic() || CONTROL_PUNCTUATION.contains(&c)
        }
        _ => false,
    }
}

/// Parse a block's specs in spec order, so a block merges the same way
/// however the map holding it iterates, reporting each spec that is not up
/// to `max_len` chords.
fn parse_block(
    block: &str,
    bindings: &HashMap<String, String>,
    max_len: usize,
    report: &mut Report,
) -> Vec<Parsed> {
    let mut parsed = Vec::new();
    for (spec, name) in in_spec_order(bindings) {
        let at = format!("{block}: \"{spec}\"");
        match parse_chord_sequence(spec).filter(|keys| keys.len() <= max_len) {
            Some(keys) => parsed.push(Parsed {
                at,
                keys,
                name: name.clone(),
            }),
            None => report.push(format!("{at} is not a chord")),
        }
    }
    parsed
}

/// Add `parsed` to the bindings of `namespace`.
fn push_namespace<'a>(
    namespaces: &mut Vec<(&'a str, Vec<Parsed>)>,
    namespace: &'a str,
    parsed: Vec<Parsed>,
) {
    match namespaces.iter_mut().find(|(name, _)| *name == namespace) {
        Some((_, bound)) => bound.extend(parsed),
        None => namespaces.push((namespace, parsed)),
    }
}

/// Report each pair of bindings in one namespace that share a prefix, of
/// which only one can run.
fn report_overlaps(bound: &[Parsed], report: &mut Report) {
    for (i, binding) in bound.iter().enumerate() {
        for other in &bound[i + 1..] {
            let shared = binding.keys.len().min(other.keys.len());
            if binding.keys[..shared] == other.keys[..shared] {
                report.push(format!(
                    "{} and {} overlap: only one can run",
                    binding.at, other.at
                ));
            }
        }
    }
}
/// A block's bindings sorted by their spec, so a block merges the same way
/// however the map holding it happens to iterate.
fn in_spec_order(bindings: &HashMap<String, String>) -> Vec<(&String, &String)> {
    let mut sorted: Vec<(&String, &String)> = bindings.iter().collect();
    sorted.sort();
    sorted
}
/// Parse [`DEFAULT_KEYBINDINGS_KDL`] into `window`/`editing` action maps, the
/// same shape a user's `keybindings.kdl` parses into, as this platform binds.
pub fn default_bindings_maps() -> HashMap<String, HashMap<String, String>> {
    default_bindings_for(std::env::consts::OS)
}

/// The defaults as `platform` binds them, named as [`std::env::consts::OS`]
/// names it: what a test checks every platform's defaults by.
pub fn default_bindings_for(platform: &str) -> HashMap<String, HashMap<String, String>> {
    DEFAULT_KEYBINDINGS_KDL
        .parse::<kdl::KdlDocument>()
        .map_err(|error| error.to_string())
        .and_then(|document| blocks_for_platform(&document, platform))
        .unwrap_or_default()
}
impl Keymap {
    /// Return the formatted shortcut hint for a palette command name
    /// (e.g. `"C-h"` for `"focus_left"`), or an empty string when unbound.
    pub fn chord_hint(&self, command: &str) -> String {
        let Some(action) = WindowAction::from_name(command) else {
            return self
                .named
                .iter()
                .find(|(_, name)| name == command)
                .map(|(key, _)| format_key(key))
                .unwrap_or_else(|| self.sequence_hint_for(command));
        };
        if let Some((key, _)) = self
            .direct
            .iter()
            .chain(self.global.iter())
            .find(|(_, a)| *a == action)
        {
            return format_key(key);
        }
        self.sequence_hint_for(command)
    }
}
impl Keymap {
    /// The window sequence bound to `command`, formatted (`"M-g M-h"`), or
    /// an empty string when none is.
    fn sequence_hint_for(&self, command: &str) -> String {
        self.sequences
            .keys_for(command)
            .map(format_sequence)
            .unwrap_or_default()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::super::actions::{IndexKind, window_action_by_name};
    use super::super::insert::encode;
    use super::super::{
        EditAction, KeyCode, MacroStep, Mode, PendingPrefix, TextObject, TextObjectSpec,
        resolve_with,
    };
    use super::*;
    use crate::input::test_support::*;
    use crate::layout::{Direction, FocusDir};

    #[test]
    fn test_a_user_key_taking_a_terminal_program_s_control_character_is_warned_of() {
        let block = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(spec, name)| (spec.to_string(), name.to_string()))
                .collect::<HashMap<_, _>>()
        };
        let blocks = HashMap::from([
            (
                "window".to_string(),
                block(&[
                    ("C-x C-o", "agenda.gtd.open"),
                    ("C-S-x", "close_tab"),
                    ("M-x", "toggle_command_palette"),
                    ("F10", "agenda.gtd.open"),
                    ("none", "open_settings"),
                ]),
            ),
            ("insert".to_string(), block(&[("C-]", "next_tab")])),
            // An editor's own block never sees a terminal's keys.
            ("dir".to_string(), block(&[("C-x", "toggle_edit")])),
        ]);
        let clashes = terminal_clashes(&blocks, &default_bindings_for("linux"));
        assert_eq!(clashes.len(), 2, "{clashes:?}");
        // Winter's own `C-j`, `C-[`, `C-]`, restated, are no one's mistake.
        let shipped = default_bindings_for("linux");
        assert_eq!(terminal_clashes(&shipped, &shipped), Vec::<String>::new());
        assert!(clashes[0].contains("\"C-x C-o\"") && clashes[0].contains("takes C-x"));
        assert!(
            clashes[1].contains("\"C-]\""),
            "a control character past the letters"
        );
    }

    #[test]
    fn test_f3_and_f4_are_macros_except_in_a_full_screen_program() {
        let keymap = Keymap::default();
        let f3 = Key::plain(KeyCode::F(3));
        let f4 = Key::plain(KeyCode::F(4));
        assert_eq!(
            keymap.direct_action(&f3, false),
            Some(Action::Macro(MacroStep::Record(None)))
        );
        assert_eq!(
            keymap.direct_action(&f4, false),
            Some(Action::Macro(MacroStep::EndOrReplay))
        );
        // mc views with F3 and htop searches with it: theirs on the alt screen.
        assert_eq!(keymap.direct_action(&f3, true), None);
        assert_eq!(keymap.direct_action(&f4, true), None);
        // Not global, so an open picker gets F3 first.
        assert_eq!(keymap.global_action(&f3), None);
    }

    #[test]
    fn test_no_built_in_key_leads_with_c_x() {
        // `C-x` is the program's in a terminal (nano's exit, Emacs, an agent's
        // stop key), and a leader would take it before the terminal sees it.
        let document: kdl::KdlDocument = DEFAULT_KEYBINDINGS_KDL.parse().expect("kdl");
        let leading: Vec<String> = document
            .nodes()
            .iter()
            .filter_map(|block| block.children())
            .flat_map(|children| children.nodes())
            .flat_map(|node| {
                node.entries()
                    .iter()
                    .filter(|entry| entry.name().is_none())
                    .filter_map(|entry| entry.value().as_string())
                    .filter(|key| key.split(' ').next() == Some("C-x"))
                    .map(|key| format!("{} {key}", node.name().value()))
            })
            .collect();
        assert!(leading.is_empty(), "{leading:?}");
    }

    #[test]
    fn test_palette_commands_dispatch_through_the_keymap_path() {
        // Regression: eleven palette entries (copy/paste, font size,
        // scrolling) had no dispatch arm of their own, so selecting them
        // from the palette silently did nothing even though their
        // keybindings worked.
        for name in [
            "copy_selection",
            "paste_from_clipboard",
            "font_decrease",
            "font_increase",
            "font_reset",
            "scroll_line_up",
            "scroll_line_down",
            "scroll_page_up",
            "scroll_page_down",
            "scroll_to_top",
            "scroll_to_bottom",
        ] {
            assert!(
                window_action_by_name(name).is_some(),
                "{name} must dispatch through the keymap path"
            );
        }
        assert!(window_action_by_name("not_a_command").is_none());
    }

    #[test]
    fn test_new_terminal_takes_ctrl_shift_n_and_reopening_a_tab_ctrl_shift_t() {
        let keymap = Keymap::default();
        let ctrl_shift = |c: char| Key {
            ctrl: true,
            shift: true,
            ..key(KeyCode::Char(c))
        };
        assert_eq!(
            keymap.global_action(&ctrl_shift('n')),
            Some(Action::NewTerminal)
        );
        assert_eq!(keymap.chord_hint("new_terminal"), "C-S-n");
        assert_eq!(keymap.chord_hint("reopen_closed_tab"), "C-S-t");
        assert_eq!(keymap.chord_hint("new_window"), "C-M-S-n");
    }
    #[test]
    fn test_a_configured_chord_matches_only_its_own_modifiers() {
        // For every key and every set of the four modifiers: bind that one
        // chord to a command of its own, then offer all sixteen sets of the
        // same key. Only the bound one may answer.
        let mut codes = vec![
            KeyCode::Backspace,
            KeyCode::Delete,
            KeyCode::Down,
            KeyCode::End,
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::Home,
            KeyCode::Insert,
            KeyCode::Left,
            KeyCode::PageDown,
            KeyCode::PageUp,
            KeyCode::Right,
            KeyCode::Space,
            KeyCode::Tab,
            KeyCode::Up,
        ];
        codes.extend((1..=24).map(KeyCode::F));
        codes.extend("abz09,./;'[]\\-=`".chars().map(KeyCode::Char));
        let with = |code, bits: u8| Key {
            alt: bits & 1 != 0,
            code,
            ctrl: bits & 2 != 0,
            shift: bits & 4 != 0,
            sup: bits & 8 != 0,
        };
        let mut failures = Vec::new();
        for code in codes {
            for bound in 0..16u8 {
                let spec = format_key(&with(code, bound));
                let mut bindings = HashMap::new();
                bindings.insert(spec.clone(), "mux_probe_command".to_string());
                let keymap = Keymap::from_config(Some(&bindings), None);
                for offered in 0..16u8 {
                    let got = keymap.direct_action(&with(code, offered), false);
                    let hit = got == Some(Action::RunCommand("mux_probe_command".into()));
                    if hit != (offered == bound) {
                        failures.push(format!(
                            "bound {spec}, offered {}",
                            format_key(&with(code, offered))
                        ));
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} mismatches, first: {:?}",
            failures.len(),
            &failures[..failures.len().min(12)]
        );
    }

    #[test]
    fn test_a_configured_chord_takes_the_key_from_a_default_on_another_action() {
        // `M-h` is `focus_left` by default; binding it to something else must
        // move it, not leave the default answering first.
        let mut bindings = HashMap::new();
        bindings.insert("M-h".to_string(), "split_vertical".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        let alt_h = Key::with_alt(KeyCode::Char('h'));
        assert_eq!(
            keymap.direct_action(&alt_h, false),
            Some(WindowAction::SplitVertical.to_action())
        );
        // A second sequence on the `M-g` leader leaves the first alone.
        let mut bindings = HashMap::new();
        bindings.insert("M-g M-h".to_string(), "move_tab_left".to_string());
        bindings.insert("M-g M-z".to_string(), "zoom_pane".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        let alt_g = Key::with_alt(KeyCode::Char('g'));
        assert_eq!(
            keymap.resolve_sequence(&[alt_g, Key::with_alt(KeyCode::Char('h'))], None),
            SequenceStep::Run(WindowAction::MoveTabLeft.to_action())
        );
    }

    #[test]
    fn test_shift_alt_slash_and_alt_slash_are_different_chords() {
        let mut bindings = HashMap::new();
        bindings.insert("M-/".to_string(), "mux_plain".to_string());
        bindings.insert("S-M-/".to_string(), "mux_shifted".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        let alt_slash = Key::with_alt(KeyCode::Char('/'));
        // Alt-Shift-/ reaches the window as the glyph it types, with Shift held.
        let alt_shift_slash = Key {
            shift: true,
            ..Key::with_alt(KeyCode::Char('?'))
        };
        let named = |name: &str| Some(Action::RunCommand(name.to_string()));
        assert_eq!(keymap.direct_action(&alt_slash, false), named("mux_plain"));
        assert_eq!(
            keymap.direct_action(&alt_shift_slash, false),
            named("mux_shifted")
        );
    }

    #[test]
    fn test_config_rebinds_window_action_and_drops_default() {
        let mut bindings = HashMap::new();
        bindings.insert("C-w b".to_string(), "split_horizontal".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);

        // The rebound sequence now splits horizontally.
        let ctrl_w = Key {
            ctrl: true,
            ..key(KeyCode::Char('w'))
        };
        assert_eq!(
            keymap.resolve_sequence(&[ctrl_w, key(KeyCode::Char('b'))], None),
            SequenceStep::Run(Action::SplitPane(Direction::Horizontal))
        );
        // The default M-S-- is dropped because split_horizontal was rebound.
        let shift_alt_minus = Key {
            alt: true,
            code: KeyCode::Char('-'),
            ctrl: false,
            shift: true,
            sup: false,
        };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(
                Mode::Normal,
                &shift_alt_minus,
                &mut pending,
                &keymap,
                0,
                None,
                false
            ),
            Action::Ignore
        );
        // An unmentioned action keeps its default (C-S-q still closes the tab).
        let ctrl_shift_q = Key {
            alt: false,
            code: KeyCode::Char('q'),
            ctrl: true,
            shift: true,
            sup: false,
        };
        assert_eq!(
            keymap.global_action(&ctrl_shift_q),
            Some(Action::CloseTab(None))
        );
    }
    #[test]
    fn test_a_sequence_s_shifted_bracket_matches_itself_or_its_brace() {
        let mut bindings = HashMap::new();
        bindings.insert("C-x M-S-[".to_string(), "close_tabs_to_left".to_string());
        bindings.insert("C-x M-S-]".to_string(), "close_tabs_to_right".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        let ctrl_x = Key::with_ctrl(KeyCode::Char('x'));
        // Typed with Shift, a bracket may come as itself or as its brace.
        for (left, right) in [('[', ']'), ('{', '}')] {
            let shift_alt = |ch: char| Key {
                alt: true,
                code: KeyCode::Char(ch),
                ctrl: false,
                shift: true,
                sup: false,
            };
            assert_eq!(
                keymap.resolve_sequence(&[ctrl_x, shift_alt(left)], None),
                SequenceStep::Run(Action::CloseTabsToLeft),
                "{left}"
            );
            assert_eq!(
                keymap.resolve_sequence(&[ctrl_x, shift_alt(right)], None),
                SequenceStep::Run(Action::CloseTabsToRight),
                "{right}"
            );
        }
    }

    #[test]
    fn test_ctrl_shift_page_keys_move_the_tab_along_its_strip_by_default() {
        let keymap = Keymap::default();
        let ctrl_shift = |code| Key {
            alt: false,
            code,
            ctrl: true,
            shift: true,
            sup: false,
        };
        assert_eq!(
            keymap.direct_action(&ctrl_shift(KeyCode::PageUp), false),
            Some(Action::MoveTabLeft)
        );
        assert_eq!(
            keymap.direct_action(&ctrl_shift(KeyCode::PageDown), false),
            Some(Action::MoveTabRight)
        );
    }

    #[test]
    fn test_shift_alt_q_and_w_close_other_tabs_and_the_pane_by_default() {
        let keymap = Keymap::default();
        let shift_alt = |ch: char| Key {
            alt: true,
            code: KeyCode::Char(ch),
            ctrl: false,
            shift: true,
            sup: false,
        };
        // Closing tabs is global, so it is resolved ahead of the overlays.
        assert_eq!(
            keymap.global_action(&shift_alt('q')),
            Some(Action::CloseOtherTabs)
        );
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(
                Mode::Normal,
                &shift_alt('w'),
                &mut pending,
                &keymap,
                0,
                None,
                false
            ),
            Action::ClosePane
        );
    }
    #[test]
    fn test_ctrl_backspace_deletes_word_back_by_default() {
        let keymap = Keymap::default();
        let ctrl_bsp = Key {
            ctrl: true,
            ..key(KeyCode::Backspace)
        };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(
                Mode::Insert,
                &ctrl_bsp,
                &mut pending,
                &keymap,
                0,
                None,
                false
            ),
            Action::Edit(EditAction::DeleteWordBackward)
        );
    }
    #[test]
    fn test_ctrl_alt_z_finds_project_files_while_ctrl_z_still_reaches_the_shell() {
        let keymap = Keymap::default();
        let ctrl_z = Key {
            ctrl: true,
            ..key(KeyCode::Char('z'))
        };
        let ctrl_alt_z = Key {
            alt: true,
            ..ctrl_z
        };
        let named = |chord: &Key| {
            keymap
                .named
                .iter()
                .find(|(bound, _)| bound == chord)
                .map(|(_, name)| name.as_str())
        };
        assert_eq!(named(&ctrl_alt_z), Some("project_files"));
        assert_eq!(named(&ctrl_z), None, "the extra Alt is a different key");
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(Mode::Insert, &ctrl_z, &mut pending, &keymap, 0, None, false),
            Action::SendBytes(encode(&ctrl_z, 0, None)),
            "C-z still suspends the job in the shell"
        );
    }

    #[test]
    fn test_config_rebinds_undo_redo() {
        let mut editing = HashMap::new();
        editing.insert("C-z".to_string(), "prompt_undo".to_string());
        editing.insert("C-y".to_string(), "prompt_redo".to_string());
        let keymap = Keymap::from_config(None, Some(&editing));

        let ctrl_z = Key {
            ctrl: true,
            ..key(KeyCode::Char('z'))
        };
        let ctrl_y = Key {
            ctrl: true,
            ..key(KeyCode::Char('y'))
        };
        let resolve = |mode, k: &Key| {
            let mut pending = PendingPrefix::None;
            resolve_with(mode, k, &mut pending, &keymap, 0, None, false)
        };
        // The rebound chords drive undo/redo in both Insert and Normal mode.
        assert_eq!(resolve(Mode::Insert, &ctrl_z), Action::PromptUndo);
        assert_eq!(resolve(Mode::Normal, &ctrl_z), Action::PromptUndo);
        assert_eq!(resolve(Mode::Insert, &ctrl_y), Action::PromptRedo);
        assert_eq!(resolve(Mode::Normal, &ctrl_y), Action::PromptRedo);
        // The default C-/ is dropped because undo was rebound.
        let ctrl_slash = Key {
            ctrl: true,
            ..key(KeyCode::Char('/'))
        };
        assert_eq!(
            resolve(Mode::Insert, &ctrl_slash),
            Action::SendBytes(encode(&ctrl_slash, 0, None))
        );
    }
    #[test]
    fn test_config_rebinds_editing_action() {
        let mut editing = HashMap::new();
        editing.insert("C-u".to_string(), "delete_to_line_start".to_string());
        let keymap = Keymap::from_config(None, Some(&editing));

        let ctrl_u = Key {
            ctrl: true,
            ..key(KeyCode::Char('u'))
        };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(Mode::Insert, &ctrl_u, &mut pending, &keymap, 0, None, false),
            Action::Edit(EditAction::DeleteToLineStart)
        );
        // The default C-DEL binding survives (a different action).
        let ctrl_bsp = Key {
            ctrl: true,
            ..key(KeyCode::Backspace)
        };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(
                Mode::Insert,
                &ctrl_bsp,
                &mut pending,
                &keymap,
                0,
                None,
                false
            ),
            Action::Edit(EditAction::DeleteWordBackward)
        );
    }
    #[test]
    fn test_config_custom_leader_and_direct_focus() {
        let mut bindings = HashMap::new();
        bindings.insert("M-y".to_string(), "split_horizontal".to_string());
        bindings.insert("C-b o".to_string(), "close_other_panes".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);

        // A direct, non-default chord splits horizontally.
        let mut pending = PendingPrefix::None;
        let alt_y = Key {
            alt: true,
            ..key(KeyCode::Char('y'))
        };
        assert_eq!(
            resolve_with(Mode::Normal, &alt_y, &mut pending, &keymap, 0, None, false),
            Action::SplitPane(Direction::Horizontal)
        );

        // C-b opens a sequence; C-b then o closes other panes.
        let ctrl_b = Key {
            ctrl: true,
            ..key(KeyCode::Char('b'))
        };
        assert_eq!(
            keymap.resolve_sequence(&[ctrl_b], None),
            SequenceStep::Pending
        );
        assert_eq!(
            keymap.resolve_sequence(&[ctrl_b, key(KeyCode::Char('o'))], None),
            SequenceStep::Run(Action::CloseOtherPanes)
        );
    }
    #[test]
    fn test_global_action_open_settings_by_default() {
        let keymap = Keymap::default();
        let ctrl_comma = Key {
            ctrl: true,
            ..key(KeyCode::Char(','))
        };
        assert_eq!(
            keymap.global_action(&ctrl_comma),
            Some(Action::OpenSettings)
        );
    }
    #[test]
    fn test_global_action_rebind_drops_default() {
        let mut bindings = HashMap::new();
        bindings.insert("C-S-o".to_string(), "open_settings".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);

        let ctrl_shift_o = Key {
            ctrl: true,
            shift: true,
            sup: false,
            ..key(KeyCode::Char('o'))
        };
        assert_eq!(
            keymap.global_action(&ctrl_shift_o),
            Some(Action::OpenSettings)
        );

        // The default C-, no longer opens settings once rebound.
        let ctrl_comma = Key {
            ctrl: true,
            ..key(KeyCode::Char(','))
        };
        assert_eq!(keymap.global_action(&ctrl_comma), None);
    }
    #[test]
    fn test_config_rebinds_index_action_and_drops_default() {
        let mut bindings = HashMap::new();
        // Move focus_pane_2 off its default M-2 chord onto M-q.
        bindings.insert("M-q".to_string(), "focus_pane_2".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);

        let alt_q = Key {
            alt: true,
            ..key(KeyCode::Char('q'))
        };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(Mode::Normal, &alt_q, &mut pending, &keymap, 0, None, false),
            Action::FocusPaneByIndex(2)
        );

        // The default M-2 no longer focuses pane 2: it was dropped in favor
        // of the rebound chord.
        let alt_2 = Key {
            alt: true,
            ..key(KeyCode::Char('2'))
        };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(Mode::Normal, &alt_2, &mut pending, &keymap, 0, None, false),
            Action::Ignore
        );

        // An unmentioned index (M-3) keeps its default.
        let alt_3 = Key {
            alt: true,
            ..key(KeyCode::Char('3'))
        };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(Mode::Normal, &alt_3, &mut pending, &keymap, 0, None, false),
            Action::FocusPaneByIndex(3)
        );
    }
    #[test]
    fn test_f8_walks_the_errors_by_default() {
        let keymap = Keymap::default();
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(
                Mode::Normal,
                &key(KeyCode::F(8)),
                &mut pending,
                &keymap,
                0,
                None,
                false
            ),
            Action::RunCommand("next_error".to_string())
        );
    }

    #[test]
    fn test_f11_fills_the_screen_except_on_macos_which_has_its_own_key() {
        let f11 = |platform| default_bindings_for(platform)["window"].get("F11").cloned();
        for platform in ["linux", "windows"] {
            assert_eq!(
                f11(platform).as_deref(),
                Some("toggle_fullscreen"),
                "{platform}"
            );
        }
        assert_eq!(f11("macos"), None);
    }

    #[test]
    fn test_ctrl_page_down_and_up_step_through_the_tabs_as_browsers_do() {
        let window = &default_bindings_for("linux")["window"];
        assert_eq!(window.get("C-<next>").map(String::as_str), Some("next_tab"));
        assert_eq!(
            window.get("C-<prior>").map(String::as_str),
            Some("prev_tab")
        );
    }

    #[test]
    fn test_a_configured_ctrl_alt_chord_is_held_by_the_window_in_every_mode() {
        let mut bindings = HashMap::new();
        bindings.insert("C-M-[".to_string(), "prev_recent_tab".to_string());
        bindings.insert("C-M-]".to_string(), "next_recent_tab".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        let chord = |c: char| Key {
            alt: true,
            ctrl: true,
            ..key(KeyCode::Char(c))
        };
        for (c, command) in [('[', "prev_recent_tab"), (']', "next_recent_tab")] {
            // From the shell's Insert mode as from Normal: the window holds them.
            for mode in [Mode::Insert, Mode::Normal] {
                let mut pending = PendingPrefix::None;
                assert_eq!(
                    resolve_with(mode, &chord(c), &mut pending, &keymap, 0, None, false),
                    Action::RunCommand(command.to_string())
                );
            }
        }
    }

    #[test]
    fn test_rebinding_a_palette_command_drops_its_default_chord() {
        // `file_browser` is on C-S-e by default; a file naming it again moves
        // it, as rebinding a window action does, rather than adding a chord.
        let mut bindings = HashMap::new();
        bindings.insert("F5".to_string(), "file_browser".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        let ctrl_shift_e = Key {
            ctrl: true,
            shift: true,
            ..key(KeyCode::Char('e'))
        };
        let file_browser = Some(Action::RunCommand("file_browser".to_string()));
        assert_eq!(
            keymap.direct_action(&key(KeyCode::F(5)), false),
            file_browser
        );
        assert_ne!(keymap.direct_action(&ctrl_shift_e, false), file_browser);
    }

    #[test]
    fn test_config_binds_a_chord_to_a_palette_only_command() {
        // `mux_new_session` has no `WindowAction` variant; the chord must
        // resolve to `RunCommand`, not silently drop like it used to.
        let mut bindings = HashMap::new();
        bindings.insert("F5".to_string(), "mux_new_session".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);

        let f5 = key(KeyCode::F(5));
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(Mode::Normal, &f5, &mut pending, &keymap, 0, None, false),
            Action::RunCommand("mux_new_session".to_string())
        );
    }
    #[test]
    fn test_config_named_command_displaces_the_default_window_action_on_that_chord() {
        // Rebinding a chord that already has a default WindowAction (M-h /
        // focus_left) to a named command must actually take effect, not be
        // shadowed by the still-active default.
        let mut bindings = HashMap::new();
        bindings.insert("M-h".to_string(), "mux_new_session".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);

        let alt_h = key(KeyCode::Char('h'));
        let alt_h = Key { alt: true, ..alt_h };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(Mode::Normal, &alt_h, &mut pending, &keymap, 0, None, false),
            Action::RunCommand("mux_new_session".to_string())
        );
    }
    #[test]
    fn test_chord_hint_reports_a_bound_named_command() {
        let mut bindings = HashMap::new();
        bindings.insert("F5".to_string(), "mux_new_session".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        assert_eq!(keymap.chord_hint("mux_new_session"), "F5");
        assert_eq!(keymap.chord_hint("cd_recent"), "");
    }
    #[test]
    fn test_specific_index_binding_targets_a_fixed_pane() {
        let mut bindings = HashMap::new();
        bindings.insert("M-q".to_string(), "focus_pane_1".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);

        let alt_q = Key {
            alt: true,
            ..key(KeyCode::Char('q'))
        };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(Mode::Normal, &alt_q, &mut pending, &keymap, 0, None, false),
            Action::FocusPaneByIndex(1)
        );

        // An unrelated default (M-3) is untouched by the new binding.
        let alt_3 = Key {
            alt: true,
            ..key(KeyCode::Char('3'))
        };
        let mut pending = PendingPrefix::None;
        assert_eq!(
            resolve_with(Mode::Normal, &alt_3, &mut pending, &keymap, 0, None, false),
            Action::FocusPaneByIndex(3)
        );
    }
    #[test]
    fn test_specific_index_binding_rejects_out_of_range_index() {
        assert_eq!(IndexAction::from_name("goto_tab_0"), None);
        assert_eq!(IndexAction::from_name("goto_tab_10"), None);
        assert_eq!(IndexAction::from_name("goto_tab_x"), None);
        assert_eq!(
            IndexAction::from_name("goto_tab_9"),
            Some(IndexAction {
                kind: IndexKind::GotoTab,
                n: 9
            })
        );
    }
    #[test]
    fn test_named_register_yank_and_paste_resolution() {
        let win = Keymap::default();
        let mut pending = PendingPrefix::None;

        // Press `"`
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('"'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::Ignore);
        assert_eq!(pending, PendingPrefix::Register);

        // Press `a`
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('a'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::Ignore);
        assert_eq!(pending, PendingPrefix::WithRegister('a'));

        // Press `p`
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('p'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(
            a,
            Action::PasteRegister {
                register: 'a',
                after: true
            }
        );
        assert_eq!(pending, PendingPrefix::None);
    }
    #[test]
    fn test_change_surround_and_delete_surround_resolution() {
        let win = Keymap::default();

        // `ds"`
        let mut pending = PendingPrefix::None;
        let _ = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('d'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        let _ = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('s'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('"'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::DeleteSurround('"'));

        // `cs"'`
        let mut pending = PendingPrefix::None;
        let _ = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('c'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        let _ = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('s'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        let _ = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('"'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('\''),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(
            a,
            Action::ChangeSurround {
                target: '"',
                replacement: '\''
            }
        );
    }
    #[test]
    fn test_change_and_replace_operators_resolution() {
        let win = Keymap::default();

        // `cw`
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('c'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(pending, PendingPrefix::Change);
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('w'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::ChangeWordForward);

        // `ciw`
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('c'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('i'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(pending, PendingPrefix::ChangeObject { around: false });
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('w'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(
            a,
            Action::ChangeTextObject(TextObjectSpec::new(false, TextObject::Word))
        );

        // `C`
        let mut pending = PendingPrefix::None;
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('C'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::ChangeToLineEnd);

        // `s`
        let mut pending = PendingPrefix::None;
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('s'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::SubstituteChar);

        // `S`
        let mut pending = PendingPrefix::None;
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('S'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::ChangeLine);

        // `rx`
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('r'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(pending, PendingPrefix::ReplaceChar);
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('x'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::ReplaceChar('x'));

        // `~`
        let mut pending = PendingPrefix::None;
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('~'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::ToggleCaseChar);
    }
    #[test]
    fn test_search_match_and_g_shortcuts_resolution() {
        let win = Keymap::default();

        // `gn`
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('g'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(pending, PendingPrefix::G);
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('n'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::SelectSearchMatch { forward: true });

        // `gN`
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('g'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('N'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::SelectSearchMatch { forward: false });

        // `cgn`
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('c'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('g'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(pending, PendingPrefix::ChangeG);
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('n'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::ChangeSearchMatch { forward: true });

        // `dgn`
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('d'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('g'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(pending, PendingPrefix::DeleteG);
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('n'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::DeleteSearchMatch { forward: true });

        // `gs` (Skim)
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('g'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('s'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::ToggleSkim);

        // `gp` (Prompt jump)
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('g'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('p'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::JumpToPrompt);

        // `gP` (Prev prompt jump)
        let mut pending = PendingPrefix::None;
        resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('g'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        let a = resolve_with(
            Mode::Normal,
            &Key {
                alt: false,
                shift: false,
                sup: false,
                ctrl: false,
                code: KeyCode::Char('P'),
            },
            &mut pending,
            &win,
            0,
            None,
            false,
        );
        assert_eq!(a, Action::JumpToPreviousPrompt);
    }

    #[test]
    fn test_move_tab_sequences_and_hints() {
        let bindings: HashMap<String, String> = [
            ("M-g M-h", "move_tab_left"),
            ("M-g M-j", "move_tab_down"),
            ("M-g M-k", "move_tab_up"),
            ("M-g M-l", "move_tab_right"),
        ]
        .into_iter()
        .map(|(spec, name)| (spec.to_string(), name.to_string()))
        .collect();
        let win = Keymap::from_config(Some(&bindings), None);
        assert_eq!(win.chord_hint("move_tab_left"), "M-g M-h");
        assert_eq!(win.chord_hint("move_tab_down"), "M-g M-j");
        assert_eq!(win.chord_hint("move_tab_up"), "M-g M-k");
        assert_eq!(win.chord_hint("move_tab_right"), "M-g M-l");

        let alt_g = Key::with_alt(KeyCode::Char('g'));
        assert_eq!(win.resolve_sequence(&[alt_g], None), SequenceStep::Pending);
        for (c, dir) in [
            ('h', FocusDir::Left),
            ('j', FocusDir::Down),
            ('k', FocusDir::Up),
            ('l', FocusDir::Right),
        ] {
            assert_eq!(
                win.resolve_sequence(&[alt_g, Key::with_alt(KeyCode::Char(c))], None),
                SequenceStep::Run(Action::MoveTabToPane(dir))
            );
        }
        // A bare h after M-g is not M-h: the follow key matches whole.
        assert_eq!(
            win.resolve_sequence(&[alt_g, Key::plain(KeyCode::Char('h'))], None),
            SequenceStep::Miss
        );
    }

    #[test]
    fn test_an_editor_sequence_shares_a_window_leader_and_wins_only_in_its_editor() {
        let alt_g = Key::with_alt(KeyCode::Char('g'));
        let r = Key::plain(KeyCode::Char('r'));
        let mut blocks = HashMap::new();
        blocks.insert(
            "window".to_string(),
            HashMap::from([("M-g M-h".to_string(), "move_tab_left".to_string())]),
        );
        blocks.insert(
            "git".to_string(),
            HashMap::from([("M-g r".to_string(), "open_remote".to_string())]),
        );
        let win = Keymap::from_blocks(&blocks);
        assert_eq!(
            win.resolve_sequence(&[alt_g, r], Some("git")),
            SequenceStep::Editor("open_remote".to_string())
        );
        // Outside the Git editor the same keys are no binding at all.
        assert_eq!(win.resolve_sequence(&[alt_g, r], None), SequenceStep::Miss);
        // The window's own sequences under that leader still run in Git.
        assert_eq!(
            win.resolve_sequence(&[alt_g, Key::with_alt(KeyCode::Char('h'))], Some("git")),
            SequenceStep::Run(Action::MoveTabToPane(FocusDir::Left))
        );
        let hint = win.sequence_hint(&[alt_g], Some("git"), |_, name| name.replace('_', " "));
        assert!(hint.contains(&("r".to_string(), "open remote".to_string())));
        assert!(hint.contains(&("M-h".to_string(), "move tab left".to_string())));
    }

    #[test]
    fn test_the_language_server_keys_bind_in_the_text_editor_and_nowhere_else() {
        let keymap = Keymap::from_blocks(&default_bindings_for("linux"));
        let chords = |spec: &str| parse_chord_sequence(spec).expect("chords");
        for (spec, command) in [
            ("C-c C-r", "lsp_rename"),
            ("F2", "lsp_rename"),
            ("C-c C-/", "lsp_references"),
            ("M-,", "lsp_hover"),
            ("K", "lsp_hover"),
            ("M-\\", "lsp_code_action"),
            ("C-S-M-i", "lsp_format"),
            ("M-<left>", "navigate_back"),
        ] {
            assert_eq!(
                keymap.resolve_sequence(&chords(spec), Some("editor")),
                SequenceStep::Editor(command.to_string()),
                "{spec}"
            );
        }
        let ctrl_c = chords("C-c");
        assert_eq!(
            keymap.resolve_sequence(&ctrl_c, None),
            SequenceStep::Miss,
            "C-c stays the terminal's"
        );
    }

    #[test]
    fn test_a_user_editor_block_rebinds_an_editor_command() {
        let mut git = HashMap::new();
        git.insert("M-o".to_string(), "open_remote".to_string());
        let mut blocks = HashMap::new();
        blocks.insert("git".to_string(), git);
        let keymap = Keymap::from_blocks(&blocks);
        let alt_o = Key::with_alt(KeyCode::Char('o'));
        assert_eq!(
            keymap.resolve_sequence(&[alt_o], Some("git")),
            SequenceStep::Editor("open_remote".to_string())
        );
        // Nothing is left on `M-g r`, which bound it before.
        let alt_g = Key::with_alt(KeyCode::Char('g'));
        assert_eq!(
            keymap.resolve_sequence(&[alt_g, Key::plain(KeyCode::Char('r'))], Some("git")),
            SequenceStep::Miss
        );
    }

    #[test]
    fn test_where_a_block_overlaps_itself_the_longer_binding_is_kept() {
        let mut bindings = HashMap::new();
        bindings.insert("M-g".to_string(), "new_terminal".to_string());
        bindings.insert("M-g x".to_string(), "close_tab".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        let alt_g = Key::with_alt(KeyCode::Char('g'));
        assert_eq!(keymap.global_action(&alt_g), None);
        assert_eq!(keymap.direct_action(&alt_g, false), None);
        assert_eq!(
            keymap.resolve_sequence(&[alt_g, key(KeyCode::Char('x'))], None),
            SequenceStep::Run(Action::CloseTab(None))
        );
    }

    #[test]
    fn test_an_editing_chord_takes_its_key_from_a_window_sequence_leader() {
        let mut editing = HashMap::new();
        editing.insert("M-g".to_string(), "prompt_undo".to_string());
        let keymap = Keymap::from_config(None, Some(&editing));
        let alt_g = Key::with_alt(KeyCode::Char('g'));
        assert_eq!(keymap.resolve_sequence(&[alt_g], None), SequenceStep::Miss);
        assert!(keymap.edit_binding(&alt_g).is_some());
    }

    #[test]
    fn test_binding_a_shifted_symbol_matches_the_key_alt_shift_sends() {
        // `M-?` is what Alt-Shift-/ sends: the Shift is in the glyph.
        let alt_question = Key {
            shift: true,
            ..Key::with_alt(KeyCode::Char('?'))
        };
        let mut bindings = HashMap::new();
        bindings.insert("M-?".to_string(), "zoom_pane".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        assert_eq!(
            keymap.direct_action(&alt_question, false),
            Some(WindowAction::Zoom.to_action())
        );
    }
}
