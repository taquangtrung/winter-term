//! Where a key goes: each press routed through the layers that may claim it
//! (a rename being typed, a pending sequence, the overlay, the palette, the
//! focused editor, the keymap) before what is left reaches the program in
//! the terminal, and its release sent after it.

use std::time::Instant;

use winter_model::input::{self, Action, Key, KeyCode, KeyContext, Mods, window_action_by_name};
use winter_model::layout::TabId;
use winter_model::modal::{EditMode, EditOutcome};
use winter_model::mode::{Mode, ModeEvent};

use crate::window::editor::Closing;
use crate::window::input::overlay::Overlay;
use crate::window::notice::WindowNotice;
use crate::window::terminal::notice::TerminalNotice;
use crate::window::terminal::prompt_edit::PromptShadow;
use crate::window::{App, CURSOR_BLINK_PERIOD};

// ========================================================================
// Constants
// ========================================================================

/// The block a `keybindings.darl` line binds a window command in.
pub(in crate::window) const WINDOW_BLOCK: &str = "window";

/// What `when` conditions call a terminal having the keys.
pub(in crate::window) const TERMINAL_FOCUS: &str = "terminal";

/// The letter that, with Ctrl and Shift, pastes into whatever takes input,
/// whatever else the keymap binds paste to.
const PASTE_LETTER: char = 'v';

// ========================================================================
// Data Structures
// ========================================================================

/// One layer of key routing.
type KeyLayer = fn(&mut App, &KeyPress) -> KeyRoute;

/// One key press on its way through the layers that may take it, with what
/// each layer reads about where it landed.
struct KeyPress {
    focused: TabId,
    key: input::Key,
    /// The focused terminal's mode; the default for an editor, which has none.
    mode: Mode,
    editor_focused: bool,
}

/// What a layer did with a key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyRoute {
    /// Taken: no layer after it sees the key.
    Handled,
    /// Not this layer's: the next one is offered it.
    Pass,
    /// Taken, and the app is to quit.
    Quit,
}

// ========================================================================
// KeyRoute Implementations
// ========================================================================

impl KeyRoute {
    /// A layer's yes or no, as a route.
    fn taken(taken: bool) -> Self {
        match taken {
            true => Self::Handled,
            false => Self::Pass,
        }
    }

    /// What [`App::route_sequence_key`] reported: `None` when the sequence
    /// did not take the key, else whether it asked to quit.
    fn of_sequence(fed: Option<bool>) -> Self {
        match fed {
            None => Self::Pass,
            Some(false) => Self::Handled,
            Some(true) => Self::Quit,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What `when` conditions call a terminal's `mode`.
fn terminal_mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Insert => "insert",
        Mode::Normal => "normal",
        Mode::Visual => "visual",
    }
}

/// What `when` conditions call an editor's `mode`.
fn edit_mode_name(mode: EditMode) -> &'static str {
    match mode {
        EditMode::Insert => "insert",
        EditMode::Normal => "normal",
        EditMode::Replace => "replace",
        EditMode::Visual => "visual",
    }
}

/// Whether `action` actually put bytes on the pty. A key with no name (e.g. a
/// synthesized focus-in event for an already-held modifier) resolves to
/// an empty `SendBytes`, which must not be folded into the prompt shadow as a
/// real keystroke: doing so would wrongly mark an untouched, truly empty line
/// as non-empty and desync undo/redo tracking until the next `Enter`.
pub(in crate::window) fn forwarded_to_pty(action: &Action) -> bool {
    matches!(action, Action::SendBytes(bytes) if !bytes.is_empty())
}

/// Whether the shell may still have a menu open after `key`, given whether it
/// had before: one opens on Tab or Shift-Tab (zsh's completions, a fuzzy
/// picker a plugin draws), and on `C-r` or `C-o` (a history search, a file
/// picker) but in an `agent`, which has uses of its own for those. It stays
/// open while the user types to filter it or moves through it, until Enter,
/// Escape, `C-c`, or `C-g` ends it. The shell never says a menu is open, so
/// this is what its keys suggest.
fn shell_menu_after(open: bool, key: &input::Key, agent: bool) -> bool {
    match key.chord() {
        (Mods::NONE | Mods::SHIFT, KeyCode::Tab) => true,
        (Mods::CTRL, KeyCode::Char('o' | 'r')) if !agent => true,
        (Mods::NONE, KeyCode::Enter | KeyCode::Escape) => false,
        (Mods::CTRL, KeyCode::Char('c' | 'g')) => false,
        _ => open,
    }
}

/// Whether a bare Escape (no modifiers) in Insert mode is normal-first,
/// switching to Normal mode rather than being written to the PTY: at the
/// shell's prompt, with no program running; over a program printing on the
/// main screen (a build, a server, `tail -f`), whose output is in the
/// scrollback to read in Normal mode; and over an agent `settings.darl` names,
/// whichever screen. A program on the alternate screen (vim, `less`, fzf)
/// has it direct, as does the shell with a menu open, which needs the real
/// ESC byte to close it. A normal-first program's second Escape reaches it.
fn escape_enters_normal(
    running: bool,
    full_screen: bool,
    agent: bool,
    pending_shell_menu: bool,
) -> bool {
    !pending_shell_menu && (!running || !full_screen || agent)
}

/// Whether a bare Escape (no modifiers) in Normal mode, which Winter has
/// nothing to do with, should be written to the PTY as `0x1b`: a foreground
/// process owns the pane (a full-screen app, an agent CLI), or the shell
/// has a menu of its own open (zsh's completions, a picker), shell-internal
/// state this app has no other way to observe, so it needs the real ESC byte
/// to close itself.
pub(in crate::window) fn escape_forwarded_to_pty(
    has_foreground_process: bool,
    pending_shell_menu: bool,
) -> bool {
    has_foreground_process || pending_shell_menu
}

/// Whether a plain Escape should clear a mouse-drag selection instead of
/// falling through to its usual mode-switch/PTY-forward handling. Visual
/// mode is excluded: there Escape already clears the selection via the
/// Normal-mode switch, together with the mode's own anchor state.
fn escape_clears_selection(key: &input::Key, mode: Mode, has_selection: bool) -> bool {
    key.chord() == (Mods::NONE, KeyCode::Escape) && mode != Mode::Visual && has_selection
}

/// Whether a `KeyboardInput` event should be dropped as a Windows-only race:
/// Win32 can dispatch a queued `WM_KEYDOWN` for the window that is about to
/// gain focus before it dispatches the matching `WM_SETFOCUS`, so the first
/// keystroke of an OS-level window switch (e.g. M-TAB's `Tab`) arrives
/// while the window's cached focus state still reads unfocused.
#[cfg(target_os = "windows")]
pub(in crate::window) fn is_pre_focus_key_leak(pressed: bool, window_has_focus: bool) -> bool {
    pressed && !window_has_focus
}

// ========================================================================
// App: key routing
// ========================================================================

impl App {
    /// Type `text` an input method committed: each character goes through
    /// the same routing as an unmodified key press and release, so it reaches
    /// a shell, an editor, or the Normal-mode keymap exactly as typing it on a
    /// keyboard would, whatever modifiers happen to be held while the
    /// candidate is picked. Returns `true` when the app should quit.
    pub(in crate::window) fn type_committed_text(&mut self, text: &str) -> bool {
        for ch in text.chars() {
            let key = input::Key::plain(KeyCode::Char(ch)).canonical();
            if self.route_key(true, key) {
                return true;
            }
            self.route_key(false, key);
        }
        false
    }

    /// Whether `key` only moves the open palette's selection (`Up`, `Down`,
    /// `C-n`, `C-p`), leaving its query as it was.
    fn moves_palette_selection(&self, key: &input::Key) -> bool {
        self.parts.picker().is_some()
            && matches!(
                key.chord(),
                (
                    Mods::NONE,
                    KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                ) | (Mods::CTRL, KeyCode::Char('n' | 'p'))
            )
    }

    /// Route `key`, pressed (`pressed`) or released, through the overlays,
    /// the focused pane's keymap, and on to the PTY. Returns `true` when the
    /// app should quit.
    pub(in crate::window) fn route_key(&mut self, pressed: bool, key: input::Key) -> bool {
        if !pressed {
            self.route_key_release(&key);
            return false;
        }

        // A key with no name, which arrives as the NUL character, types
        // nothing and means nothing. Left to go on, it reaches whatever is
        // taking text, which writes the NUL it decodes to as a stray glyph.
        if key.is_unidentified() {
            return false;
        }
        self.dismiss_notices_on_input();

        // A key being described is said, not run, wherever it would go.
        if self.input.describing.is_some() {
            self.describe_next_key(key);
            return self.finish_key();
        }

        // A key asked to be sent on goes to the program, whatever it would
        // run here.
        if std::mem::take(&mut self.input.sending_next_key) {
            self.send_key_to_program(key);
            return self.finish_key();
        }

        // Reset blink to the "visible" phase on every key press so the
        // cursor is immediately shown as feedback for the action. A key that
        // only moves the palette's selection leaves the query's caret
        // blinking: nothing was typed, and arrowing down a list would
        // otherwise hold it solid the whole way.
        if self.config.cursor.blink && !self.moves_palette_selection(&key) {
            self.blink.phase = true;
            self.blink.next_flip = Instant::now() + CURSOR_BLINK_PERIOD;
        }

        let focused = self.input_tab();
        let press = KeyPress {
            focused,
            key,
            // `mode` is the terminal's, and only means anything when the tab
            // is not an editor, which takes its own keys rather than being in a
            // mode.
            mode: self.open_tabs.mode(&focused).unwrap_or_default(),
            editor_focused: self.open_tabs.is_page(&focused),
        };

        // If the previous action was macro replay and user presses 'e', repeat the replay.
        if self.input.macro_state.last_was_replay {
            if key.chord() == (Mods::NONE, KeyCode::Char('e')) {
                self.replay_macro(None);
                return self.finish_key();
            } else {
                self.input.macro_state.last_was_replay = false;
            }
        }

        // In normal mode, 'q' while recording stops recording
        if self.input.macro_state.is_recording()
            && press.mode == Mode::Normal
            && !press.editor_focused
            && key.chord() == (Mods::NONE, KeyCode::Char('q'))
        {
            self.stop_macro_recording();
            return self.finish_key();
        }

        // Buffer the key if currently recording
        if self.input.macro_state.is_recording() && self.input.macro_state.replay_depth == 0 {
            self.input.macro_state.buffer.push(key);
        }

        // Each layer takes the key or passes it on, in this order: the first
        // to take it is the only one that sees it.
        let layers: [KeyLayer; 15] = [
            Self::route_paste_key,
            Self::route_rename_key,
            Self::route_key_hint_key,
            Self::route_pending_sequence_key,
            Self::route_modal_key,
            Self::route_dismissing_escape,
            Self::route_global_key,
            Self::route_palette_key,
            Self::route_when_key,
            Self::route_editor_cursor_layer,
            Self::route_exit_shown_key,
            Self::route_sequence_start_key,
            Self::route_editor_key,
            Self::route_bare_escape,
            Self::route_keymap_key,
        ];
        for layer in layers {
            match layer(self, &press) {
                KeyRoute::Pass => continue,
                KeyRoute::Handled => return self.finish_key(),
                KeyRoute::Quit => return true,
            }
        }
        false
    }

    /// What every key that was taken leads to, done once here rather than by
    /// each layer: a quit asked for on the way, else a fresh title and frame.
    fn finish_key(&mut self) -> bool {
        if self.runtime.exit.take_requested() {
            return true;
        }
        self.update_window_title();
        self.dirty = true;
        false
    }

    /// Only a key whose press the program was sent hears its release, and it
    /// hears it in the tab the press went to: the release of a chord Winter
    /// kept (a window command, a key sequence) would reach the program as a
    /// key it never saw go down, and one sent wherever the focus has moved
    /// since would reach a program that never saw it at all.
    fn route_key_release(&mut self, key: &input::Key) {
        let forwarded = self.input.keys.forwarded.remove(&key.code); // key-exact: the physical key a press went out on
        let Some(tab) = forwarded else {
            return;
        };
        let Some(terminal) = self.open_tabs.terminal_mut(&tab) else {
            return;
        };
        let bytes = input::encode_release(key, terminal.kitty_flags());
        if !bytes.is_empty() {
            terminal.write(&bytes);
            self.dirty = true;
        }
    }

    /// The paste chord pastes into whatever takes input, ahead of every layer
    /// that would otherwise take it as a key: a dialog's field, the palette,
    /// an editor, or the terminal.
    fn route_paste_key(&mut self, press: &KeyPress) -> KeyRoute {
        if !self.is_paste_key(&press.key) {
            return KeyRoute::Pass;
        }
        self.paste_from_clipboard();
        KeyRoute::Handled
    }

    /// Whether `key` pastes: `C-S-v` always, and whatever the keymap binds
    /// to paste besides.
    fn is_paste_key(&self, key: &input::Key) -> bool {
        let fixed = key.chord() == (Mods::CTRL_SHIFT, KeyCode::Char(PASTE_LETTER));
        fixed || self.keymap.global_action(key) == Some(Action::Paste)
    }

    /// While a tab rename is in progress it takes every key: Enter names the
    /// tab the rename was started on, Escape or `C-g` cancels, and the rest
    /// edit the name as any field's Emacs keys do.
    fn route_rename_key(&mut self, press: &KeyPress) -> KeyRoute {
        let Some(Overlay::Rename(input)) = &mut self.parts.overlay else {
            return KeyRoute::Pass;
        };
        match input.field.on_key(&press.key.typed()) {
            EditOutcome::Submit => {
                let tab = input.tab;
                let name = input.field.text().to_string();
                self.parts.overlay = None;
                if let Some(owner) = self.open_tabs.owner_of(&tab) {
                    self.tabs.set_name(owner, Some(name));
                }
            }
            EditOutcome::Cancel => self.parts.overlay = None,
            _ => {}
        }
        KeyRoute::Handled
    }

    /// While the key-hint dialog shows, Page Down and Page Up turn its
    /// pages, leaving the prefix it explains waiting. While it shows a
    /// tab's keys, which are only read, `]` and `[` turn them too, `/`
    /// filters them, `Esc` clears the filter or else puts it away as `q`
    /// does, and every other key is its own.
    fn route_key_hint_key(&mut self, press: &KeyPress) -> KeyRoute {
        let help = self.parts.key_help.is_some();
        if !help && self.parts.last_frame.key_hint.is_none() {
            return KeyRoute::Pass;
        }
        if help && self.key_help_typing() {
            self.type_key_help_key(press);
            return KeyRoute::Handled;
        }
        match press.key.chord() {
            (Mods::NONE, KeyCode::PageDown) => {
                self.turn_key_hint_page(true);
                return KeyRoute::Handled;
            }
            (Mods::NONE, KeyCode::PageUp) => {
                self.turn_key_hint_page(false);
                return KeyRoute::Handled;
            }
            _ if !help => return KeyRoute::Pass,
            (Mods::NONE, KeyCode::Char(']')) => {
                self.turn_key_hint_page(true);
            }
            (Mods::NONE, KeyCode::Char('[')) => {
                self.turn_key_hint_page(false);
            }
            (Mods::NONE, KeyCode::Char('/')) => self.type_key_help_filter(),
            (Mods::NONE, KeyCode::Escape) if self.key_help_filtered() => {
                self.clear_key_help_filter();
            }
            (Mods::NONE, KeyCode::Char('q') | KeyCode::Escape) => self.close_key_help(),
            _ => {}
        }
        KeyRoute::Handled
    }

    /// Type `press` into the key list's filter: a character goes on its
    /// end, Backspace takes one off, Enter keeps it, and Esc clears it.
    fn type_key_help_key(&mut self, press: &KeyPress) {
        match press.key.chord() {
            (Mods::NONE | Mods::SHIFT, KeyCode::Char(typed)) => {
                self.edit_key_help_filter(Some(typed));
            }
            (Mods::NONE, KeyCode::Backspace) => self.edit_key_help_filter(None),
            (Mods::NONE, KeyCode::Enter) => self.keep_key_help_filter(),
            (Mods::NONE, KeyCode::Escape) => self.clear_key_help_filter(),
            _ => {}
        }
    }

    /// A sequence part-way typed takes the next key ahead of everything, the
    /// global chords included: continuing it is the key's only reading. A
    /// dialog that came up meanwhile ends it, and the key is the dialog's.
    fn route_pending_sequence_key(&mut self, press: &KeyPress) -> KeyRoute {
        if !self.input.is_sequence_pending() {
            return KeyRoute::Pass;
        }
        if self.parts.dialog_open() {
            self.input.clear_sequence();
            return KeyRoute::Pass;
        }
        KeyRoute::of_sequence(self.route_sequence_key(press.focused, &press.key))
    }

    /// A question, a name being typed, or the settings page owns the keyboard
    /// while it is up, ahead of the window chords: a filename being typed
    /// must not trigger one, and no key reaches the PTY underneath.
    fn route_modal_key(&mut self, press: &KeyPress) -> KeyRoute {
        match self.dialog_key(&press.key) {
            true => KeyRoute::Handled,
            false => KeyRoute::Pass,
        }
    }

    /// Hand `key` to the dialog or name being typed that is up, as the
    /// keyboard or a click on one of its buttons presses it. Whether one was
    /// up to take it.
    pub(in crate::window) fn dialog_key(&mut self, key: &Key) -> bool {
        match &mut self.parts.overlay {
            Some(Overlay::Confirm(_)) => self.handle_confirm_key(key),
            Some(Overlay::Error(_)) => self.handle_error_dialog_key(key),
            Some(Overlay::EditorPrompt(_)) => self.handle_prompt_key(key),
            // The window's view tree edits and answers these; a key it
            // left stops here, so none reaches the window under them.
            Some(Overlay::Password(_) | Overlay::Secret(_) | Overlay::ThemeName(_)) => {}
            Some(
                Overlay::DatePicker(_)
                | Overlay::FloatingEditor(_)
                | Overlay::Gallery(_)
                | Overlay::Picker(_)
                | Overlay::Rename(_),
            )
            | None => {
                return false;
            }
        }
        true
    }

    /// Escape puts away the token inspector, then a mouse-drag selection,
    /// before anything else acts on it. An open menu has had the key first.
    fn route_dismissing_escape(&mut self, press: &KeyPress) -> KeyRoute {
        let escape = press.key.chord() == (Mods::NONE, KeyCode::Escape);
        if self.host.token_inspect.is_some() && escape {
            self.dismiss_token_inspect();
            return KeyRoute::Handled;
        }
        if escape_clears_selection(&press.key, press.mode, self.term.selection.span.is_some()) {
            self.term.selection.span = None;
            return KeyRoute::Handled;
        }
        KeyRoute::Pass
    }

    /// Global app shortcuts (settings, font size, tab/pane management,
    /// palette toggles): configurable via the `window` block in
    /// keybindings.darl, and checked here so they intercept even while the
    /// palette would otherwise own the key. Window-layout chords
    /// (split/close/focus/scroll/zoom) are resolved later, once nothing else
    /// claims the key.
    fn route_global_key(&mut self, press: &KeyPress) -> KeyRoute {
        let global = self
            .keymap
            .global_action(&press.key)
            .filter(|action| !self.is_copy_yielded_to_editor(action, press.focused));
        let Some(action) = global else {
            return KeyRoute::Pass;
        };
        self.handle_action(action, press.focused);
        KeyRoute::Handled
    }

    /// The open palette takes every key that is not a global chord.
    fn route_palette_key(&mut self, press: &KeyPress) -> KeyRoute {
        if self.parts.picker().is_none() {
            return KeyRoute::Pass;
        }
        self.press_picker_key(&press.key, press.focused);
        KeyRoute::Handled
    }

    /// A `keybindings.darl` line with a `when` condition that holds for the
    /// focused tab takes its key ahead of the tab's own keys: a window
    /// command anywhere, an editor's command in that editor alone.
    fn route_when_key(&mut self, press: &KeyPress) -> KeyRoute {
        if !self.when_keys.answers(&press.key) {
            return KeyRoute::Pass;
        }
        let context = self.key_context(press.focused);
        let Some(binding) = self.when_keys.lookup(&press.key, &context).cloned() else {
            return KeyRoute::Pass;
        };
        // A navigation a page declines (a field, a menu holding the keys)
        // goes on to whatever else takes the key.
        let nav = window_action_by_name(&binding.command).and_then(|action| action.nav());
        if binding.block == WINDOW_BLOCK
            && let Some(nav) = nav
            && press.editor_focused
        {
            return KeyRoute::taken(self.navigate_page(press.focused, nav));
        }
        match binding.block.as_str() {
            WINDOW_BLOCK => self.run_command(&binding.command, press.focused),
            block if block == context.focus => {
                self.run_editor_command(press.focused, &binding.command);
            }
            _ => return KeyRoute::Pass,
        }
        KeyRoute::Handled
    }

    /// What the `when` conditions read of tab `focused`: an editor's block
    /// and mode, and what it says of itself; a terminal's mode, whether it
    /// is the Floating Terminal's, and whether it runs an agent; and whether
    /// a program is debugged, and stopped.
    pub(in crate::window) fn key_context(&self, focused: TabId) -> KeyContext {
        KeyContext {
            debugging: self.host.debug.is_on(),
            paused: self.host.debug.is_stopped(),
            ..self.tab_key_context(focused)
        }
    }

    /// The part of it tab `focused` says.
    fn tab_key_context(&self, focused: TabId) -> KeyContext {
        let Some(slot) = self.open_tabs.page(&focused) else {
            let mode = self.open_tabs.mode(&focused).unwrap_or_default();
            return KeyContext {
                agent: self
                    .open_tabs
                    .buffer_of(&focused)
                    .is_some_and(|shown| self.runs_agent(shown)),
                floating: self.is_floating_terminal(focused),
                full_screen: mode == Mode::Insert
                    && self
                        .open_tabs
                        .terminal(&focused)
                        .is_some_and(|terminal| terminal.grid().is_alt_screen()),
                focus: TERMINAL_FOCUS.to_string(),
                mode: Some(terminal_mode_name(mode).to_string()),
                ..KeyContext::default()
            };
        };
        let mut context = KeyContext {
            focus: slot.kind().name().to_string(),
            mode: slot
                .page
                .status()
                .mode
                .map(|mode| edit_mode_name(mode).to_string()),
            ..KeyContext::default()
        };
        slot.page.key_context(&mut context);
        context
    }

    /// The editor text cursor takes every key while it is up, ahead of the
    /// editor itself: sharing keys would move the selection and the listing
    /// at once. See `editor_cursor`.
    fn route_editor_cursor_layer(&mut self, press: &KeyPress) -> KeyRoute {
        KeyRoute::taken(self.handle_editor_cursor_key(&press.key))
    }

    /// A command that failed keeps its tab, its exit written below its
    /// output, until a key: this key, whatever it is, closes it.
    fn route_exit_shown_key(&mut self, press: &KeyPress) -> KeyRoute {
        let shown = self
            .open_tabs
            .terminal(&press.focused)
            .is_some_and(|terminal| terminal.is_exit_shown());
        if !shown {
            return KeyRoute::Pass;
        }
        self.close_tab_now(press.focused, Closing::Forget);
        KeyRoute::Handled
    }

    /// A key opening a sequence (the window's, or the focused editor's own
    /// block's) is the sequence's, ahead of the editor and the mode keymaps
    /// alike, so `M-g M-h` reads the same in an editor as in a terminal.
    fn route_sequence_start_key(&mut self, press: &KeyPress) -> KeyRoute {
        KeyRoute::of_sequence(self.route_sequence_key(press.focused, &press.key))
    }

    /// An editor owns the keys it binds, and only those: anything it declines
    /// falls through to the window chords, so the vim vocabulary reads the
    /// same in an editor as in a terminal. `v` or `V` in an editor that did not
    /// bind it starts a text cursor selecting by character or by whole line,
    /// the way each starts a Visual selection in a terminal.
    fn route_editor_key(&mut self, press: &KeyPress) -> KeyRoute {
        // A key that moves between or arranges the panes, or shows the
        // Floating Terminal, is the window's, whatever an editor binds it to
        // while typing: `M-l` moves to the pane on the right rather than
        // lowercasing a word, and `C-j` shows the terminal rather than
        // breaking the line.
        if press.editor_focused && self.is_window_key(&press.key) {
            return KeyRoute::Pass;
        }
        if self.offer_key_to_editor(press.focused, &press.key) {
            return KeyRoute::Handled;
        }
        // A motion along a row the editor did not claim moves the column
        // cursor every editor gets on its cursor row.
        if press.editor_focused && self.editor_column_key(press.focused, &press.key) {
            return KeyRoute::Handled;
        }
        let key = &press.key;
        let chord = key.chord();
        let yank_tail = press.editor_focused && chord == (Mods::NONE, KeyCode::Char('Y'));
        if yank_tail && self.yank_editor_line_tail(press.focused) {
            return KeyRoute::Handled;
        }
        let starts_cursor =
            press.editor_focused && matches!(chord, (Mods::NONE, KeyCode::Char('v' | 'V')));
        if starts_cursor {
            self.start_editor_cursor(press.focused);
            // The cursor starts selecting by character; `V` is what turns a
            // selection linewise once it is up.
            if chord == (Mods::NONE, KeyCode::Char('V')) {
                self.handle_editor_cursor_key(key);
            }
        }
        KeyRoute::taken(starts_cursor)
    }

    /// Whether `key` runs one of the window's commands that move between or
    /// arrange the panes, or toggles the Floating Terminal, from an editor's
    /// pane.
    fn is_window_key(&self, key: &input::Key) -> bool {
        let action = input::resolve_editor(key, &self.keymap);
        crate::window::terminal::floating::arranges_panes(&action)
            || crate::window::terminal::floating::is_toggle(&action)
    }

    /// In Insert mode a bare Escape is normal-first or direct: at the shell's
    /// prompt, over a program printing on the main screen, and over an agent
    /// `settings.darl` names it switches to Normal mode first; a program on
    /// the alternate screen (vim, fzf, less), or the shell with a menu open,
    /// gets it directly. In Normal mode, a bare Escape first goes to whatever Winter is holding
    /// open (a half-typed command, a search, a quick-select); only when there
    /// is none, and a program is running (or the shell has a
    /// menu open), is it written to the PTY. So an agent CLI like
    /// Claude Code gets its Escape with a second press. In a Floating Terminal
    /// with no program on the alternate screen, that Escape puts it away
    /// instead.
    fn route_bare_escape(&mut self, press: &KeyPress) -> KeyRoute {
        let focused = press.focused;
        let bare_esc = press.key.chord() == (Mods::NONE, KeyCode::Escape);
        if !bare_esc || press.editor_focused {
            return KeyRoute::Pass;
        }
        if press.mode == Mode::Insert {
            let terminal = self.open_tabs.terminal(&focused);
            let running = terminal.is_some_and(|p| p.has_foreground_process());
            let full_screen = terminal.is_some_and(|p| p.grid().is_alt_screen());
            let agent = self
                .open_tabs
                .buffer_of(&focused)
                .is_some_and(|shown| self.runs_agent(shown));
            let pending_shell_menu = self
                .open_tabs
                .terminal_buffer_mut(&focused)
                .is_some_and(|tab| tab.pending_shell_menu);
            if !escape_enters_normal(running, full_screen, agent, pending_shell_menu) {
                return KeyRoute::Pass;
            }
            let switch = input::Action::SwitchMode(Mode::Insert.apply(ModeEvent::EnterNormal));
            self.handle_action(switch, focused);
            return KeyRoute::Handled;
        }
        if press.mode != Mode::Normal || self.escape_has_winter_target() {
            return KeyRoute::Pass;
        }
        let pending_shell_menu = self
            .open_tabs
            .terminal_buffer_mut(&focused)
            .is_some_and(|tab| std::mem::take(&mut tab.pending_shell_menu));
        let terminal = self.open_tabs.terminal(&focused);
        let has_foreground_process = terminal.is_some_and(|p| p.has_foreground_process());
        let full_screen = terminal.is_some_and(|p| p.grid().is_alt_screen());
        if self.floating_terminal_shown() == Some(focused) && !full_screen && !pending_shell_menu {
            self.hide_floating_terminal();
            return KeyRoute::Handled;
        }
        if !escape_forwarded_to_pty(has_foreground_process, pending_shell_menu) {
            return KeyRoute::Pass;
        }
        if let Some(terminal) = self.open_tabs.terminal_mut(&focused) {
            terminal.write(&[0x1b]);
            let code = press.key.code; // key-exact: the physical key whose release follows
            self.input.keys.forwarded.insert(code, focused);
        }
        KeyRoute::Handled
    }

    /// The focused tab's own keymap: the window chords, the terminal's modal
    /// keys, and finally the bytes the key sends to the PTY.
    fn route_keymap_key(&mut self, press: &KeyPress) -> KeyRoute {
        let focused = press.focused;
        let key = &press.key;
        let terminal = self.open_tabs.terminal(&focused);
        let at_prompt = terminal.is_some_and(|p| p.is_at_prompt());
        let kitty_flags = terminal.map(|p| p.kitty_flags()).unwrap_or(0);
        let modify_other_keys = terminal.and_then(|p| p.modify_other_keys());
        let is_alt_screen = terminal.is_some_and(|p| p.grid().is_alt_screen());
        let app_cursor_keys = terminal.is_some_and(|p| p.app_cursor_keys());
        let prev_pending = self.input.keys.prefix;
        let action = match press.editor_focused {
            true => input::resolve_editor(key, &self.keymap),
            false => input::resolve_with(
                press.mode,
                key,
                &mut self.input.keys.prefix,
                &self.keymap,
                kitty_flags,
                modify_other_keys,
                is_alt_screen,
            ),
        };
        let action = match !press.editor_focused && self.leaves_prompt_history(focused, &action) {
            true => Action::SendBytes(input::encode(key, kitty_flags, modify_other_keys)),
            false => action,
        };
        let action = input::apply_cursor_key_mode(action, app_cursor_keys, kitty_flags);
        // A page sends nothing on to a program, so a key neither it nor the
        // window binds did nothing: say so, as a key sequence that ends
        // unbound does, rather than leave the press unanswered.
        if press.editor_focused && action == Action::Ignore {
            self.notify(WindowNotice::Undefined(input::format_key(key)));
            return KeyRoute::Handled;
        }
        if forwarded_to_pty(&action) {
            let code = key.code; // key-exact: the physical key whose release follows
            self.input.keys.forwarded.insert(code, focused);
        }
        if self.input.keys.prefix != prev_pending {
            self.input.keys.prefix_since = if self.input.keys.prefix.hint().is_some() {
                Some(Instant::now())
            } else {
                None
            };
        } else if self.input.keys.prefix == input::PendingPrefix::None {
            self.input.keys.prefix_since = None;
        }
        // Keep the per-pane prompt shadow in step with this key so
        // `C-/`/`C-\` can replay edits. Only forwarded keys mutate the line
        // (`apply_insert_key` models them or desyncs on the unmodeled ones);
        // `Edit`/undo/redo update it in their handlers. Mode switches, focus
        // and tab commands leave this line untouched, so the shadow is
        // preserved (undo still works in Normal mode).
        if !press.editor_focused && press.mode == Mode::Insert && forwarded_to_pty(&action) {
            // Deliberately does NOT queue an automatic switch to Normal mode
            // once a submitted command's new prompt settles: Insert mode
            // always resumes after running a command, exactly as it was
            // before that command ran; only an explicit mode-switch chord
            // enters Normal mode.
            self.record_insert_key(focused, key, &action, at_prompt);
        }
        self.handle_action(action, focused);
        KeyRoute::Handled
    }

    /// Whether `action` is a prompt undo or redo typed in terminal `focused`
    /// with no prompt of the shell's for Winter to edit: its key is then the
    /// program's, as `C-\` ends one that hangs and `C-/` undoes in Emacs.
    pub(in crate::window) fn leaves_prompt_history(&self, focused: TabId, action: &Action) -> bool {
        let edits_here = self.prompt_editing_enabled()
            && self
                .open_tabs
                .terminal(&focused)
                .is_some_and(|terminal| terminal.is_at_prompt());
        matches!(action, Action::PromptUndo | Action::PromptRedo)
            && self.open_tabs.mode(&focused) == Some(Mode::Insert)
            && !edits_here
    }

    /// Send the next key pressed to the program in the focused terminal
    /// rather than run it.
    pub(in crate::window) fn send_next_key(&mut self) {
        let focused = self.input_tab();
        if self.open_tabs.terminal(&focused).is_none() {
            self.notify(TerminalNotice::NoProgramForKey);
            return;
        }
        self.input.sending_next_key = true;
        self.notify(TerminalNotice::SendKeyAsk);
    }

    /// Write `key` to the program in the focused terminal, as if Winter
    /// bound nothing.
    fn send_key_to_program(&mut self, key: Key) {
        let focused = self.input_tab();
        let Some(terminal) = self.open_tabs.terminal_mut(&focused) else {
            return;
        };
        let flags = terminal.kitty_flags();
        let bytes = input::encode(&key, flags, terminal.modify_other_keys());
        let sent = Action::SendBytes(bytes);
        let sent = input::apply_cursor_key_mode(sent, terminal.app_cursor_keys(), flags);
        if let Action::SendBytes(bytes) = sent {
            terminal.write(&bytes);
            self.input.keys.forwarded.insert(key.code, focused); // key-exact: the physical key whose release follows
        }
    }

    /// Whether the global copy chord, with nothing selected, should pass to
    /// the editor in tab `focused` instead: with nothing to copy it
    /// would do nothing, and an editor may bind the same chord (the Git editor
    /// commits on `C-S-c`). An editor that declines it still reaches the
    /// ordinary keymap, where it resolves to the same harmless copy.
    fn is_copy_yielded_to_editor(&self, action: &input::Action, focused: TabId) -> bool {
        *action == input::Action::Copy
            && self.parts.picker().is_none()
            && self.open_tabs.is_page(&focused)
            && self.selected_text().is_none()
    }

    /// Bookkeeping for one key forwarded to the PTY while the terminal is in
    /// Insert mode: keep the prompt shadow in step so `C-/`/`C-\\` can
    /// replay edits, and accumulate the exact bytes into the Insert session's
    /// `.`-repeat run (finalized when the pane leaves Insert: see
    /// [`App::track_change`]). Extracted from the keyboard handler so tests
    /// can drive the same path the event loop does.
    pub(in crate::window) fn record_insert_key(
        &mut self,
        focused: TabId,
        key: &input::Key,
        action: &Action,
        at_prompt: bool,
    ) {
        let agent = self
            .open_tabs
            .buffer_of(&focused)
            .is_some_and(|terminal| self.runs_agent(terminal));
        if let Some(tab) = self.open_tabs.terminal_buffer_mut(&focused) {
            tab.prompt_shadow
                .get_or_insert_with(PromptShadow::default)
                .apply_insert_key(key, at_prompt);
            // Tracks whether the shell may now have a menu of its own
            // open, so a bare Escape can cancel it: see
            // `escape_forwarded_to_pty`.
            tab.pending_shell_menu = shell_menu_after(tab.pending_shell_menu, key, agent);
        }
        if let Action::SendBytes(bytes) = action {
            self.vim
                .tab_mut(focused)
                .insert_session
                .get_or_insert_with(Default::default)
                .run
                .extend_from_slice(bytes);
        }
    }

    /// Whether Winter itself has something open that a bare Escape in Normal
    /// mode would put away: a half-typed command or count, a search, a
    /// quick-select, find labels. While it does, Escape is Winter's and never
    /// reaches the program underneath.
    pub(in crate::window) fn escape_has_winter_target(&self) -> bool {
        self.input.keys.prefix != input::PendingPrefix::None
            || self.term.search.query.is_some()
            || self.parts.labels.are_up()
            || self.host.token_inspect.is_some()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::window::editor::buffers::Owner;
    use crate::window::input::overlay::RenameInput;
    use crate::window::test_support::*;
    use winter_model::mode::Mode;
    use winter_pty::CommandBuilder;
    use winter_terminal::session::Terminal;

    use super::*;

    #[test]
    fn test_only_keys_that_move_the_palette_selection_leave_its_caret_blinking() {
        let (mut app, _) = app_pane_and_id();
        let key = |code, ctrl| input::Key {
            alt: false,
            code,
            ctrl,
            shift: false,
            sup: false,
        };
        let down = key(KeyCode::Down, false);
        assert!(!app.moves_palette_selection(&down), "no palette, no list");
        let palette = app.command_palette();
        app.open_picker(Box::new(palette));
        assert!(app.moves_palette_selection(&down));
        assert!(app.moves_palette_selection(&key(KeyCode::Up, false)));
        assert!(app.moves_palette_selection(&key(KeyCode::PageDown, false)));
        assert!(app.moves_palette_selection(&key(KeyCode::PageUp, false)));
        assert!(app.moves_palette_selection(&key(KeyCode::Char('n'), true)));
        assert!(
            !app.moves_palette_selection(&input::Key::with_ctrl_shift(KeyCode::Char('n'))),
            "C-S-n is not C-n"
        );
        assert!(
            !app.moves_palette_selection(&key(KeyCode::Char('n'), false)),
            "typed"
        );
        assert!(!app.moves_palette_selection(&key(KeyCode::Backspace, false)));
    }

    #[test]
    fn test_a_key_nothing_binds_on_a_page_says_so_and_on_a_terminal_is_sent() {
        let unbound = input::Key {
            alt: true,
            code: KeyCode::F(11),
            ctrl: true,
            shift: true,
            sup: false,
        };
        let (mut terminal, _) = app_pane_and_id();
        terminal.route_key(true, unbound);
        assert_eq!(terminal.parts.notice_text(), None, "the program's to read");
        let mut app = App::new();
        app.show_page(
            crate::window::editor::EditorKind::Notifications,
            Box::new(crate::editors::notifications::NotificationsEditor::new(
                Vec::new(),
                0,
            )),
        );
        app.route_key(true, unbound);
        assert_eq!(app.parts.notice_text(), Some("C-M-S-F11 is undefined"));
    }

    #[test]
    fn test_v_and_capital_v_in_an_editor_select_by_character_and_by_line() {
        // `V` used to do nothing until a `v` had started the cursor, so the
        // linewise selection Vim starts with one key took two here.
        let select = |typed: &str| {
            let mut app = App::new();
            let tab = app.show_page(
                crate::window::editor::EditorKind::Notifications,
                Box::new(crate::editors::notifications::NotificationsEditor::new(
                    Vec::new(),
                    0,
                )),
            );
            let mut grid = winter_emulator::Grid::new(20, 2);
            for ch in "  alpha".chars() {
                grid.print(ch);
            }
            if let Some(slot) = app.open_tabs.page_mut(&tab) {
                slot.view.painted = Some(grid);
                slot.view.cursor_line = Some(0);
            }
            app.type_committed_text(typed);
            app.selected_text()
        };
        assert_eq!(select("V").as_deref(), Some("  alpha"), "the whole line");
        assert_eq!(select("v").as_deref(), Some("a"), "the one character");
        assert_eq!(
            select("Y").as_deref(),
            Some("alpha"),
            "Y yanks from column cursor to end of line"
        );
        assert_eq!(
            select("0Y").as_deref(),
            Some("  alpha"),
            "0Y yanks from start of line"
        );
        assert_eq!(
            select("lY").as_deref(),
            Some("lpha"),
            "lY yanks after moving column cursor"
        );
    }

    #[test]
    fn test_dir_editor_cursor_stays_at_leftmost_column_when_moving_by_jk() {
        let dir = std::env::temp_dir().join(format!("winter-dir-jk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let mut app = App::new();
        let tab = app.show_editor(
            crate::window::editor::EditorKind::Dir,
            Box::new(winter_dir::DirEditor::new(dir.clone())),
        );
        let mut grid = winter_emulator::Grid::new(40, 3);
        // Row 0 has 2 leading spaces; row 1 has 7 leading spaces
        for ch in "  folder/".chars() {
            grid.print(ch);
        }
        grid.move_to(1, 0);
        for ch in "       file.txt".chars() {
            grid.print(ch);
        }
        if let Some(slot) = app.open_tabs.page_mut(&tab) {
            slot.view.painted = Some(grid);
            slot.view.cursor_line = Some(0);
        }

        // On row 0, column is at the leftmost column 0
        assert_eq!(app.editor_column(tab, 0), Some(0));

        // Move down by 'j'
        let j = input::Key::plain(KeyCode::Char('j'));
        app.route_key(true, j);
        app.route_key(false, j);

        // On row 1, column still stays at column 0 instead of jumping to 7
        assert_eq!(app.editor_column(tab, 1), Some(0));

        // Move back up by 'k'
        let k = input::Key::plain(KeyCode::Char('k'));
        app.route_key(true, k);
        app.route_key(false, k);

        // On row 0, column still stays at column 0
        assert_eq!(app.editor_column(tab, 0), Some(0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_only_a_key_whose_press_reached_the_program_sends_its_release() {
        let (mut app, _) = app_pane_and_id();
        app.keymap = winter_model::input::test_support::sequence_keymap();
        let route = |app: &mut App, state, key: input::Key| app.route_key(state, key);
        let a = input::Key::plain(KeyCode::Char('a'));
        route(&mut app, true, a);
        assert!(app.input.keys.forwarded.contains_key(&KeyCode::Char('a')));
        route(&mut app, false, a);
        assert!(app.input.keys.forwarded.is_empty());

        // `M-g` opens a window sequence: Winter keeps the press, so the
        // program must not hear the release either.
        let alt_g = input::Key::with_alt(KeyCode::Char('g'));
        route(&mut app, true, alt_g);
        assert!(app.input.is_sequence_pending());
        assert!(!app.input.keys.forwarded.contains_key(&KeyCode::Char('g')));
    }

    /// Press `key`: whether the program is sent it.
    fn is_sent(app: &mut App, key: input::Key) -> bool {
        app.input.keys.forwarded.clear();
        app.route_key(true, key);
        app.input.keys.forwarded.contains_key(&key.code)
    }

    #[test]
    fn test_undo_and_redo_away_from_a_prompt_go_to_the_program() {
        let (mut app, focused) = app_pane_and_id();
        if let Some(terminal) = app.open_tabs.terminal_mut(&focused) {
            terminal.feed_program_output(b"\x1b[?1049h");
        }
        assert!(is_sent(
            &mut app,
            input::Key::with_ctrl(KeyCode::Char('\\'))
        ));
        assert!(is_sent(&mut app, input::Key::with_ctrl(KeyCode::Char('/'))));
    }

    #[test]
    fn test_the_tab_brackets_go_to_a_full_screen_program() {
        let (mut app, focused) = app_pane_and_id();
        let bracket = input::Key::with_ctrl(KeyCode::Char('['));
        assert!(!is_sent(&mut app, bracket), "a shell's steps the tabs");
        if let Some(terminal) = app.open_tabs.terminal_mut(&focused) {
            terminal.feed_program_output(b"\x1b[?1049h");
        }
        assert!(is_sent(&mut app, bracket));
    }

    #[test]
    fn test_send_next_key_sends_one_key_winter_binds_to_the_program() {
        let (mut app, _) = app_pane_and_id();
        let floating_key = input::Key::with_ctrl(KeyCode::Char('j'));
        app.send_next_key();
        assert!(is_sent(&mut app, floating_key));
        assert!(app.floating_terminal_shown().is_none());
        assert!(!is_sent(&mut app, floating_key), "only the one");
    }

    #[test]
    fn test_f3_records_a_macro_and_f4_ends_it_then_replays_it() {
        let mut app = App::new();
        app.keymap = winter_model::input::Keymap::default();
        // `C--` makes the font smaller, which a replay can be seen doing again.
        let smaller = input::Key::with_ctrl(KeyCode::Char('-'));
        app.route_key(true, input::Key::plain(KeyCode::F(3)));
        assert!(app.input.macro_state.is_recording());
        app.route_key(true, smaller);
        app.route_key(true, input::Key::plain(KeyCode::F(4)));
        assert!(!app.input.macro_state.is_recording());
        // The F4 that ended it is left out, or each replay would replay again.
        assert_eq!(app.input.macro_state.last_macro, vec![smaller]);
        let recorded = app.font_size();
        app.route_key(true, input::Key::plain(KeyCode::F(4)));
        assert!(app.font_size() < recorded, "F4 again replays it");
    }

    #[test]
    fn test_ctrl_equals_resets_the_font_size_and_ctrl_plus_makes_it_bigger() {
        let mut app = App::new();
        app.keymap = winter_model::input::Keymap::default();
        let start = app.font_size();
        app.route_key(true, input::Key::with_ctrl_shift(KeyCode::Char('+')));
        assert!(app.font_size() > start, "bigger");
        app.route_key(true, input::Key::with_ctrl(KeyCode::Char('=')));
        assert_eq!(app.font_size(), start, "reset");
        app.route_key(true, input::Key::with_ctrl(KeyCode::Char('-')));
        assert!(app.font_size() < start, "smaller");
        app.route_key(true, input::Key::with_ctrl(KeyCode::Char('=')));
        assert_eq!(app.font_size(), start, "reset again");
    }

    #[test]
    fn test_an_open_picker_keeps_its_f3_from_the_macro() {
        let mut app = App::new();
        app.keymap = winter_model::input::Keymap::default();
        let focused = app.layout().focused();
        app.handle_action(Action::TogglePalette, focused);
        assert!(app.parts.picker().is_some());
        app.route_key(true, input::Key::plain(KeyCode::F(3)));
        assert!(!app.input.macro_state.is_recording());
    }

    #[test]
    fn test_a_close_pane_chord_closes_that_pane_from_an_editor_pane_too() {
        // 1 | 2 over 3, with the focus in 2: the chord closing pane 3 was
        // offered to the focused editor first and never reached the window.
        let mut app = App::new();
        let bindings =
            std::collections::HashMap::from([("C-M-3".to_string(), "close_pane_3".to_string())]);
        app.keymap = winter_model::input::Keymap::from_config(Some(&bindings), None);
        let dir = std::env::temp_dir();
        app.show_editor(
            crate::window::editor::EditorKind::Dir,
            Box::new(winter_dir::DirEditor::new(dir)),
        );
        app.split_pane(winter_model::layout::Direction::Vertical);
        app.split_pane(winter_model::layout::Direction::Horizontal);
        let panes = app.layout().shown_tabs();
        assert_eq!(panes.len(), 3);
        let (two, three) = (panes[1], panes[2]);
        app.set_focus(two);
        let ctrl_alt_3 = input::Key {
            alt: true,
            code: KeyCode::Char('3'),
            ctrl: true,
            shift: false,
            sup: false,
        };
        app.route_key(true, ctrl_alt_3);
        let left = app.layout().shown_tabs();
        assert_eq!(left.len(), 2, "pane 3 closed: {left:?}");
        assert!(!left.contains(&three));
        // The same path focuses a pane by its number.
        let alt_1 = input::Key::with_alt(KeyCode::Char('1'));
        app.route_key(true, alt_1);
        assert_eq!(app.layout().focused(), left[0], "M-1 went to pane 1");
    }

    /// The key a plain character `c` is, as misty hands it over.
    fn typed(c: char) -> input::Key {
        input::Key::plain(KeyCode::Char(c)).canonical()
    }

    #[test]
    fn test_an_editor_search_stays_lit_after_enter_until_esc_and_n_lights_it_again() {
        let dir = std::env::temp_dir().join(format!("winter-tool-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        for name in ["alpha.txt", "beta.txt", "alphabet.md"] {
            std::fs::write(dir.join(name), "").expect("write");
        }
        let mut app = App::new();
        app.keymap = winter_model::input::Keymap::default();
        app.show_editor(
            crate::window::editor::EditorKind::Dir,
            Box::new(winter_dir::DirEditor::new(dir.clone())),
        );
        let press = |app: &mut App, key: input::Key| {
            assert!(!app.route_key(true, key));
            crate::window::frame::find::test_support::settle_find(app);
        };
        // The folder is read on a thread of its own, which a busy machine
        // may be slow to answer from.
        let tab = app.layout().focused();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let page = &mut app.open_tabs.page_mut(&tab).expect("the page").page;
            page.on_tick(Instant::now());
            if page.jump_targets().is_some_and(|rows| rows.len() == 3) {
                break;
            }
            assert!(Instant::now() < deadline, "the folder was read");
            std::thread::sleep(Duration::from_millis(5));
        }

        for c in "/alpha".chars() {
            press(&mut app, typed(c));
        }
        press(&mut app, input::Key::plain(KeyCode::Enter));
        assert!(
            app.parts.editor_prompt().is_none(),
            "Enter answered the question"
        );
        let shown = |app: &App| {
            app.shown_search()
                .map(|shown| (shown.query, shown.index, shown.total))
        };
        // From `alpha.txt`, the search looks past the cursor first.
        assert_eq!(shown(&app), Some(("alpha".into(), 2, 2)), "still lit");

        press(&mut app, esc());
        assert_eq!(shown(&app), None, "Esc put the highlight away");

        press(&mut app, typed('n'));
        assert_eq!(shown(&app), Some(("alpha".into(), 1, 2)), "n lit it again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn esc() -> input::Key {
        input::Key::plain(KeyCode::Escape)
    }

    /// Whether the pane's terminal has echoed an ESC byte the program on it
    /// was sent, waiting up to `wait` for it to arrive.
    fn echoed_escape(app: &mut App, id: winter_model::layout::TabId, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            let terminal = app.open_tabs.terminal_mut(&id).expect("pane");
            terminal.drain_output();
            if terminal.grid().to_text().contains("^[") {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn test_text_an_input_method_commits_is_typed_into_the_terminal() {
        // Composed Vietnamese, as an input method commits it: precomposed
        // letters beyond ASCII, plus an uppercase one, with Ctrl still held
        // from picking the candidate. It must arrive as the text itself.
        let (mut app, id) = app_pane_and_id();
        app.input.modifiers = misty::Mods::CTRL;
        assert!(!app.type_committed_text("Tiếng Việt"));
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut echoed = String::new();
        while Instant::now() < deadline && !echoed.contains("Tiếng Việt") {
            let terminal = app.open_tabs.terminal_mut(&id).expect("pane");
            terminal.drain_output();
            echoed = terminal.grid().to_text();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(echoed.contains("Tiếng Việt"), "echoed: {echoed:?}");
    }

    #[test]
    fn test_first_escape_goes_direct_to_a_program_that_is_no_agent() {
        // `cat`, running full screen, is no agent `settings.darl` names: its
        // Escape is direct, Winter staying in Insert.
        let (mut app, id) = app_pane_and_id();
        app.config.status_bar.enabled = false;
        app.open_tabs
            .terminal_mut(&id)
            .unwrap()
            .grid_mut()
            .enter_alt_screen();

        app.route_key(true, esc());

        assert_eq!(
            app.open_tabs.mode(&id).unwrap(),
            Mode::Insert,
            "still Insert"
        );
        assert!(
            echoed_escape(&mut app, id, Duration::from_secs(2)),
            "the program had the Escape"
        );
    }

    #[test]
    fn test_escape_closes_a_picker_the_shell_opened_and_then_enters_normal_mode() {
        for opens in ['r', 'o'] {
            let (mut app, id) = app_pane_and_id();
            app.config.status_bar.enabled = false;
            app.route_key(true, input::Key::with_ctrl(KeyCode::Char(opens)));
            app.route_key(true, typed('x'));

            app.route_key(true, esc());
            assert_eq!(
                app.open_tabs.mode(&id).unwrap(),
                Mode::Insert,
                "C-{opens}: still Insert"
            );
            assert!(
                echoed_escape(&mut app, id, Duration::from_secs(2)),
                "C-{opens}: the shell had the Escape"
            );

            app.route_key(true, esc());
            assert_eq!(
                app.open_tabs.mode(&id).unwrap(),
                Mode::Normal,
                "C-{opens}: nothing is open now"
            );
        }
    }

    #[test]
    fn test_escape_is_normal_first_over_an_agent_after_keys_a_shell_opens_a_picker_with() {
        // Claude Code has uses of its own for them: an Escape sent on to it
        // would interrupt it.
        for pressed in ['r', 'o'] {
            let (mut app, id) = app_pane_and_id();
            app.config.status_bar.enabled = false;
            let terminal = app.open_tabs.buffer_of(&id).expect("a terminal");
            app.set_agent_state(terminal, crate::control::AgentState::Working);
            app.route_key(true, input::Key::with_ctrl(KeyCode::Char(pressed)));

            app.route_key(true, esc());

            assert_eq!(
                app.open_tabs.mode(&id).unwrap(),
                Mode::Normal,
                "C-{pressed}"
            );
        }
    }

    #[test]
    fn test_first_escape_is_normal_first_over_an_agent() {
        // `cat`, in a tab known to hold an agent, stands in for Claude Code:
        // Winter takes its first Escape.
        let (mut app, id) = app_pane_and_id();
        app.config.status_bar.enabled = false;
        let terminal = app.open_tabs.buffer_of(&id).expect("a terminal");
        app.set_agent_state(terminal, crate::control::AgentState::Working);
        app.open_tabs
            .terminal_mut(&id)
            .unwrap()
            .grid_mut()
            .enter_alt_screen();

        assert!(!app.route_key(true, esc()));

        assert_eq!(
            app.open_tabs.mode(&id).unwrap(),
            Mode::Normal,
            "Winter takes it"
        );
        assert!(
            !echoed_escape(&mut app, id, Duration::from_millis(300)),
            "the agent was sent nothing"
        );
    }

    #[test]
    fn test_escape_reaches_a_full_screen_program_after_the_agent_exits() {
        // `cat` stands in for a full-screen program run in the tab once its
        // agent has exited: the tab is a plain terminal again.
        let (mut app, id) = app_pane_and_id();
        app.config.status_bar.enabled = false;
        let terminal = app.open_tabs.buffer_of(&id).expect("a terminal");
        app.set_agent_state(terminal, crate::control::AgentState::Working);
        app.set_agent_state(terminal, crate::control::AgentState::Stopped);
        app.open_tabs
            .terminal_mut(&id)
            .unwrap()
            .grid_mut()
            .enter_alt_screen();

        app.route_key(true, esc());

        assert_eq!(
            app.open_tabs.mode(&id).unwrap(),
            Mode::Insert,
            "still Insert"
        );
        assert!(
            echoed_escape(&mut app, id, Duration::from_secs(2)),
            "the program had the Escape"
        );
    }

    #[test]
    fn test_alt_escape_switches_to_normal_mode() {
        let (mut app, id) = app_pane_and_id();
        app.open_tabs
            .terminal_mut(&id)
            .unwrap()
            .grid_mut()
            .enter_alt_screen();
        assert!(!app.route_key(true, input::Key::with_alt(KeyCode::Escape)));

        assert_eq!(app.open_tabs.mode(&id).unwrap(), Mode::Normal);
    }

    #[test]
    fn test_escape_in_normal_mode_reaches_the_program_when_winter_has_nothing_to_cancel() {
        let (mut app, id) = app_pane_and_id();
        app.open_tabs
            .terminal_mut(&id)
            .unwrap()
            .grid_mut()
            .enter_alt_screen();
        app.open_tabs.set_mode(&id, Mode::Normal);

        assert!(!app.route_key(true, esc()));

        assert_eq!(app.open_tabs.mode(&id).unwrap(), Mode::Normal);
        assert!(
            echoed_escape(&mut app, id, Duration::from_secs(3)),
            "the program received the Escape"
        );
    }

    #[test]
    fn test_escape_in_normal_mode_cancels_a_half_typed_command_before_the_program_sees_it() {
        let (mut app, id) = app_pane_and_id();
        app.open_tabs
            .terminal_mut(&id)
            .unwrap()
            .grid_mut()
            .enter_alt_screen();
        app.open_tabs.set_mode(&id, Mode::Normal);
        app.input.keys.prefix = winter_model::input::PendingPrefix::Count(3);

        assert!(!app.route_key(true, esc()));

        assert_eq!(
            app.input.keys.prefix,
            winter_model::input::PendingPrefix::None
        );
        assert!(
            !echoed_escape(&mut app, id, Duration::from_millis(300)),
            "Winter spent this Escape"
        );
    }

    #[test]
    fn test_escape_in_normal_mode_puts_a_floating_terminal_away_unless_full_screen_or_pending() {
        let (mut app, _) = app_pane_and_id();
        let terminal = Terminal::with_command(40, 10, CommandBuilder::new("cat"), 1000)
            .expect("test terminal spawn");
        app.show_floating_terminal(terminal);
        let tab = app.floating_terminal_shown().expect("shown");
        app.open_tabs.set_mode(&tab, Mode::Normal);

        app.input.keys.prefix = winter_model::input::PendingPrefix::Count(3);
        app.route_key(true, esc());
        assert_eq!(
            app.floating_terminal_shown(),
            Some(tab),
            "the count is cancelled first"
        );

        app.open_tabs
            .terminal_mut(&tab)
            .unwrap()
            .grid_mut()
            .enter_alt_screen();
        app.route_key(true, esc());
        assert_eq!(
            app.floating_terminal_shown(),
            Some(tab),
            "a full-screen program has it"
        );

        app.open_tabs
            .terminal_mut(&tab)
            .unwrap()
            .grid_mut()
            .leave_alt_screen();
        app.route_key(true, esc());
        assert_eq!(app.floating_terminal_shown(), None, "put away");
        assert!(app.open_tabs.terminal(&tab).is_some(), "still running");
    }

    #[test]
    fn test_mode_switch_is_silent_while_the_status_bar_is_shown() {
        let (mut app, id) = app_pane_and_id();
        app.config.status_bar.enabled = true;
        app.open_tabs
            .terminal_mut(&id)
            .unwrap()
            .grid_mut()
            .enter_alt_screen();
        // The entry chord switches even inside a full-screen app, and raises
        // no notice.
        assert!(!app.route_key(true, input::Key::with_alt(KeyCode::Escape)));
        assert_eq!(app.open_tabs.mode(&id).unwrap(), Mode::Normal);
        assert!(app.parts.notice_text().is_none());
    }

    #[test]
    fn test_a_modifier_going_down_types_nothing_into_the_text_being_edited() {
        // Regression: Ctrl alone decodes to the NUL character, which every
        // text field that took a character wrote in as a stray glyph.
        let (mut app, _id) = app_pane_and_id();
        let tab = app.layout().focused();
        app.open_overlay(Overlay::Rename(RenameInput::new(tab, "ab")));
        let pressed = app.route_key(true, input::Key::plain(KeyCode::Char('\0')));
        assert!(!pressed);
        assert_eq!(
            app.parts.rename_input().map(|input| input.field.text()),
            Some("ab".to_string())
        );
    }

    #[test]
    fn test_a_rename_names_the_tab_it_was_started_on_though_the_focus_moved() {
        // Regression: the name went to whichever tab was focused at Enter,
        // so a click on another pane mid-rename renamed that one instead.
        let (mut app, renamed) = app_pane_and_id();
        app.run_command("rename_tab", renamed);
        let other = app.alloc_tab_id();
        app.layout_mut().add_tab(other);
        assert_ne!(app.layout().focused(), renamed, "the focus moved on");
        for c in ['h', 'i'] {
            app.route_key(true, typed(c));
        }
        app.route_key(true, input::Key::plain(KeyCode::Enter));
        let name = |app: &App, tab: TabId| {
            let owner = app.open_tabs.owner_of(&tab).unwrap_or(Owner::Page(tab));
            app.tabs.name(owner).map(str::to_string)
        };
        assert_eq!(name(&app, renamed).as_deref(), Some("hi"));
        assert_eq!(name(&app, other), None);
    }

    #[test]
    fn test_a_tab_name_is_edited_at_its_caret_with_the_emacs_keys() {
        let (mut app, renamed) = app_pane_and_id();
        let owner = app.open_tabs.owner_of(&renamed).expect("a terminal");
        app.tabs.set_name(owner, Some("hello".to_string()));
        app.run_command("rename_tab", renamed);
        let ctrl_a = input::Key {
            ctrl: true,
            ..input::Key::plain(KeyCode::Char('a'))
        };
        app.route_key(true, ctrl_a);
        app.route_key(true, input::Key::plain(KeyCode::Char('x')));
        assert_eq!(
            app.parts.rename_input().map(|input| input.field.text()),
            Some("xhello".to_string())
        );
        assert_eq!(
            app.strip_title(renamed),
            "x\u{2502}hello",
            "the caret where it is"
        );
    }

    #[test]
    fn test_a_release_goes_to_the_tab_its_press_went_to() {
        // Regression: the release went to whichever tab was focused when it
        // came, a key-up for a key that program never saw go down.
        let (mut app, pressed_in) = app_pane_and_id();
        let a = input::Key::plain(KeyCode::Char('a'));
        app.route_key(true, a);
        assert_eq!(
            app.input.keys.forwarded.get(&KeyCode::Char('a')),
            Some(&pressed_in)
        );
        let other = app.alloc_tab_id();
        app.layout_mut().add_tab(other);
        app.route_key(false, a);
        assert!(
            app.input.keys.forwarded.is_empty(),
            "the release was routed, though to a tab no longer focused"
        );
    }

    #[test]
    fn test_alt_escape_switches_to_normal_at_a_bare_prompt() {
        // A real shell sitting at its prompt: primary screen, no foreground
        // child, M-ESC switches modes.
        let mut app = App::new();
        app.keymap = winter_model::input::Keymap::default();
        let id = app.layout().shown_tabs()[0];
        let mut terminal = Terminal::with_command(
            40,
            10,
            winter_pty::CommandBuilder::new("bash"),
            winter_emulator::MAX_SCROLLBACK,
        )
        .expect("test pane spawn");
        for _ in 0..150 {
            terminal.drain_output();
            if !terminal.has_foreground_process() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        app.open_tabs.insert_terminal(id, terminal);
        app.open_tabs.set_mode(&id, Mode::Insert);
        assert!(!app.route_key(true, input::Key::with_alt(KeyCode::Escape)));
        assert_eq!(app.open_tabs.mode(&id).unwrap(), Mode::Normal);
    }

    #[test]
    fn test_forwarded_to_pty_rejects_empty_send_bytes() {
        // A key with no name encodes to zero bytes (it arrives as
        // `Char('\0')`); it must not count as
        // forwarded, or the prompt shadow would wrongly desync/mutate for a key
        // that never reached the shell.
        assert!(!forwarded_to_pty(&Action::SendBytes(Vec::new())));
        assert!(forwarded_to_pty(&Action::SendBytes(vec![0x04])));
        assert!(!forwarded_to_pty(&Action::Ignore));
    }

    #[test]
    fn test_escape_in_insert_is_direct_only_for_full_screen_programs_and_completions() {
        // (running, full screen, agent, completion open)
        assert!(
            escape_enters_normal(false, false, false, false),
            "at the prompt"
        );
        assert!(
            escape_enters_normal(true, false, false, false),
            "a build printing"
        );
        assert!(
            !escape_enters_normal(true, true, false, false),
            "vim, less, fzf: direct"
        );
        assert!(
            escape_enters_normal(true, true, true, false),
            "an agent, full screen"
        );
        assert!(
            !escape_enters_normal(false, false, false, true),
            "a completion: direct"
        );
        assert!(!escape_enters_normal(true, false, true, true));
    }

    #[test]
    fn test_a_completion_stays_open_while_typed_into_until_a_key_ends_it() {
        let key = |code| input::Key::plain(code);
        let ctrl = |c| input::Key {
            ctrl: true,
            ..input::Key::plain(KeyCode::Char(c))
        };
        let shift_tab = input::Key {
            shift: true,
            ..input::Key::plain(KeyCode::Tab)
        };
        assert!(
            shell_menu_after(false, &key(KeyCode::Tab), false),
            "Tab opens one"
        );
        assert!(
            shell_menu_after(false, &shift_tab, false),
            "so does Shift-Tab"
        );
        for typed in [
            key(KeyCode::Char('d')),
            key(KeyCode::Down),
            key(KeyCode::Backspace),
        ] {
            assert!(
                shell_menu_after(true, &typed, false),
                "typing filters it: {typed:?}"
            );
            assert!(!shell_menu_after(false, &typed, false), "and opens none");
        }
        for ending in [
            key(KeyCode::Enter),
            key(KeyCode::Escape),
            ctrl('c'),
            ctrl('g'),
        ] {
            assert!(
                !shell_menu_after(true, &ending, false),
                "{ending:?} ends it"
            );
        }
    }

    #[test]
    fn test_escape_forwarded_to_pty_on_foreground_process_or_pending_completion() {
        // Regression: a bare Escape used to switch straight to Normal mode at
        // any bare shell prompt, even one mid the shell's own tab-completion
        // (e.g. zsh's menu-select) - the completion was left open with Normal
        // mode active underneath it, since the real ESC byte never reached
        // the shell to cancel it.
        assert!(escape_forwarded_to_pty(true, false));
        assert!(escape_forwarded_to_pty(false, true));
        assert!(escape_forwarded_to_pty(true, true));
        assert!(!escape_forwarded_to_pty(false, false));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_is_pre_focus_key_leak_swallows_press_before_focus() {
        // Regression: M-TAB into the window can dispatch the queued
        // Tab KeyboardInput before the Focused(true) event, so `has_focus()`
        // still reads false when the leaked press arrives.
        assert!(is_pre_focus_key_leak(true, false));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_is_pre_focus_key_leak_ignores_press_once_focused() {
        assert!(!is_pre_focus_key_leak(true, true));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_is_pre_focus_key_leak_ignores_release_events() {
        // A Released event never reaches the PTY on its own (see
        // `encode_release`), so it must not be swallowed even if it arrives
        // while `has_focus()` still reads false.
        assert!(!is_pre_focus_key_leak(false, false));
    }

    #[test]
    fn test_escape_clears_selection_outside_visual_mode() {
        let key = input::Key {
            alt: false,
            code: KeyCode::Escape,
            ctrl: false,
            shift: false,
            sup: false,
        };
        assert!(escape_clears_selection(&key, Mode::Insert, true));
        assert!(escape_clears_selection(&key, Mode::Normal, true));
    }

    #[test]
    fn test_escape_clears_selection_false_without_a_selection() {
        let key = input::Key {
            alt: false,
            code: KeyCode::Escape,
            ctrl: false,
            shift: false,
            sup: false,
        };
        assert!(!escape_clears_selection(&key, Mode::Insert, false));
    }

    #[test]
    fn test_escape_clears_selection_false_in_visual_mode() {
        // Regression: Visual mode's own Escape handling (the Normal-mode
        // switch in `handle_action`) already clears the selection together
        // with the visual anchor; double-handling it here would be redundant
        // and, if the ordering ever changed, could race that clear.
        let key = input::Key {
            alt: false,
            code: KeyCode::Escape,
            ctrl: false,
            shift: false,
            sup: false,
        };
        assert!(!escape_clears_selection(&key, Mode::Visual, true));
    }

    #[test]
    fn test_escape_clears_selection_false_with_modifiers() {
        let shift_escape = input::Key {
            alt: false,
            code: KeyCode::Escape,
            ctrl: false,
            shift: true,
            sup: false,
        };
        assert!(!escape_clears_selection(&shift_escape, Mode::Insert, true));
    }

    #[test]
    fn test_ctrl_shift_v_pastes_whichever_case_the_letter_arrives_in() {
        let app = App::new();
        let chord = |code: char, ctrl: bool, shift: bool| input::Key {
            alt: false,
            code: KeyCode::Char(code),
            ctrl,
            shift,
            sup: false,
        };
        assert!(app.is_paste_key(&chord('v', true, true)));
        assert!(
            app.is_paste_key(&chord('V', true, true)),
            "the capital a chord may arrive as"
        );
        assert!(
            !app.is_paste_key(&chord('v', true, false)),
            "C-v is the terminal's"
        );
        assert!(!app.is_paste_key(&chord('c', true, true)));
    }
    #[test]
    fn test_every_key_is_matched_by_its_whole_chord() {
        // A handler that reads `key.ctrl` alone reads `C-S-f` as `C-f`:
        // every key is matched by its whole chord, or says why not.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        // Misty's keys translated into Winter's, whole, at the boundary.
        let found =
            winter_model::input::test_support::raw_key_reads(&root, &["window/input/misty.rs"]);
        assert!(
            found.is_empty(),
            "keys read by their parts:\n{}",
            found.join("\n")
        );
    }
}
