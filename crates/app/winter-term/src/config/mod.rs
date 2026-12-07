//! KDL configuration parser: theme, fonts, keybindings, and appearance.
//!
//! Configuration lives in `~/.config/winter-term/` (or `$XDG_CONFIG_HOME/winter-term`;
//! `%APPDATA%\winter-term` on Windows) split across two files:
//! - `settings.tdl`: appearance and behavior (theme, fonts, colors, menu style,
//!   status bar).
//! - `keybindings.tdl`: keybindings, as top-level mode blocks.
//!
//! User themes live in `themes/<name>.kdl`; set `theme "<name>"` to select one
//! (the reserved words `dark`/`light`/`auto` stay built-in). A theme file is an
//! optional `base "dark"|"light"` plus a `colors` block layered over it:
//! ```kdl
//! base "dark"
//! colors {
//!     background "#282a36"
//!     foreground "#f8f8f2"
//! }
//! ```
//!
//! `settings.tdl`:
//! ```kdl
//! theme "auto"
//! font "FiraCode Nerd Font"
//! font-size "15"
//! opacity "1.0"
//! menu-style "modern"
//! window-controls-side "right"
//! window-title-template "Winter Term - {{ name }}"
//! cursor {
//!     insert "bar"
//!     normal "block"
//!     visual "block"
//! }
//!
//! colors {
//!     background "#2a2f31"
//!     foreground "#d8d8d8"
//!     cursor-bg "#52ad70"
//!     selection-bg "#2257a0"
//!     split "#51554f"
//!     visual-bell "#202020"
//!     ansi {
//!         black "#000000"
//!         red "#c22727"
//!     }
//!     brights {
//!         red "#d43f30"
//!     }
//!     indexed {
//!         "136" "#af8700"
//!     }
//! }
//! ```
//!
//! `keybindings.tdl` (action blocks at the top level; Normal/Insert/Visual
//! mode motions are built-in and not configurable):
//! ```kdl
//! // Window management and app-level shortcuts. The key is one or two chords;
//! // a two-chord binding sets the leader (default `C+w`). Actions:
//! // split_right, split_down, close_pane, close_other_panes,
//! // focus_left, focus_down, focus_up, focus_right, zoom_pane,
//! // move_tab_left, move_tab_below, move_tab_above, move_tab_right,
//! // move_tab_left_in_strip, move_tab_right_in_strip,
//! // prev_tab, next_tab, new_terminal, close_tab, close_other_tabs, close_tabs_to_left,
//! // close_tabs_to_right, copy_selection,
//! // clipboard_paste, open_settings, font_increase, font_decrease,
//! // font_reset, toggle_command_palette, toggle_history_palette,
//! // go_to_pane, next_block, prev_block. Pane/tab actions targeting one
//! // specific index use close_pane_N / focus_pane_N / goto_tab_N (N = 1..9):
//! // each binds one exact chord to that one pane/tab index.
//! window {
//!     "S+M+-" "split_right"
//!     "C-S-q" "close_pane"
//!     "C+h" "focus_left"
//!     "C+," "open_settings"
//!     "M+q" "focus_pane_1"
//! }
//! // Prompt line edits and undo/redo. One chord per binding. Actions:
//! // delete_word_backward, delete_word_forward, delete_to_line_start,
//! // delete_to_line_end (Insert mode), and prompt_undo / prompt_redo (Insert,
//! // Normal, and the palette).
//! editing {
//!     "C+Backspace" "delete_word_backward"
//!     "C+/" "prompt_undo"
//!     "C+\\" "prompt_redo"
//! }
//! ```

mod agents;
mod bindings;
pub(crate) mod convert;
pub(crate) mod diagnostics;
pub(crate) mod document;
pub(crate) mod extensions;
mod read;
pub(crate) mod schema;
mod servers;
pub(crate) mod state;
pub(crate) mod theme;
pub(crate) mod title;
pub(crate) mod watch;
mod write;

pub use crate::render::ColorOverrides;
pub use winter_text::settings::{CompletionConfig, InsertModeKeys};

// Keep the flat `crate::config::<name>` paths the rest of the app already uses.
pub(crate) use bindings::save_command_binding;
pub(crate) use extensions::ExtensionSettings;
pub(crate) use extensions::disabled_in;
use read::builtin_settings;
pub(crate) use read::status_segments_named;
pub use read::todo_keywords_from_names;
pub use servers::ServerField;
pub(crate) use state::{
    AppState, PanelSizes, are_tasks_trusted, load_state, remember_compile_command,
    remembered_compile_command, save_state, trust_tasks,
};
pub(crate) use theme::{available_themes, is_valid_theme_name, load_named_theme, save_named_theme};
pub(crate) use title::{WindowTitleVars, expand_window_title_template};

use std::collections::HashMap;
use std::path::PathBuf;

use crate::render::{ControlsSide, MenuStyle};

use winter_emulator::CursorShape;

use winter_model::paint::GutterSide;

use winter_lsp::servers::Server;
use winter_text::settings::EditorSettings;

// ========================================================================
// Constants
// ========================================================================

/// Every built-in completion back-end a setting may name. `lsp` is answered
/// by a language server once one is started for the project; `words` are
/// Cherry's own, always offered last.
pub(crate) const COMPLETION_BACKENDS: &[&str] =
    &["latex", "lsp", "markdown", "paths", "snippets", "words"];

/// The folder beside `settings.tdl` the user's snippets are kept in, a
/// folder a language.
const SNIPPETS_DIR: &str = "snippets";

/// How many screen rows an editor keeps above and below its cursor's as the
/// view follows it, unless `scroll-margin` says otherwise.
pub(crate) const DEFAULT_SCROLL_MARGIN: usize = 5;

/// The most `scroll-margin` may ask for; a pane holds it to under half its
/// height besides.
pub(crate) const MAX_SCROLL_MARGIN: usize = 50;

// ========================================================================
// Data Structures
// ========================================================================

/// Status bar visibility and content. `enabled` toggles the whole bar (which
/// also frees its reserved row); `show_mode` toggles the mode indicator;
/// `progress_details` adds a running task's step to its progress;
/// `priority` picks which of its segments are kept longest.
#[derive(Clone, Debug)]
pub struct StatusBarConfig {
    /// Whether the status bar is drawn at all.
    pub enabled: bool,
    /// The segments in the order they hold on when the bar is short of
    /// room, the first kept longest; one left out goes before any listed.
    /// Empty to drop from the left.
    pub priority: Vec<StatusSegmentKind>,
    /// Whether a running task's progress goes on to its step, what the
    /// program last said.
    pub progress_details: bool,
    /// Whether the current mode is named in the bar.
    pub show_mode: bool,
}

impl Default for StatusBarConfig {
    fn default() -> Self {
        Config::default().status_bar
    }
}

/// A segment the status bar's right side shows, named in
/// `status-bar { priority ... }`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StatusSegmentKind {
    /// What the editor that has the keyboard says about where its keys stand
    /// (`12:5`, `340 lines`), then its icon.
    Editor,
    /// How many agents work and how many wait for you, by kind on hover;
    /// shown only while an agent runs.
    Agents,
    /// What an extension's segment, by its full id, was last told to show.
    Extension(&'static str),
}

impl StatusSegmentKind {
    /// Every built-in segment, in the order the right side shows them.
    pub const ALL: [Self; 2] = [Self::Agents, Self::Editor];

    /// Every segment, in the order the right side shows them: the agents
    /// first, then the extensions' (an agent's quota beside them), then the
    /// tool.
    pub fn shown() -> Vec<Self> {
        let extensions = crate::extensions::registry()
            .segments()
            .iter()
            .map(|segment| Self::Extension(segment.id.as_str()));
        std::iter::once(Self::Agents)
            .chain(extensions)
            .chain(std::iter::once(Self::Editor))
            .collect()
    }

    /// The segment `settings.tdl` calls `name`, if it is one.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "tool" => Some(Self::Editor),
            "agents" => Some(Self::Agents),
            other => crate::extensions::segment(other).map(Self::Extension),
        }
    }

    /// What `settings.tdl` calls the segment.
    pub fn name(self) -> &'static str {
        match self {
            Self::Editor => "tool",
            Self::Agents => "agents",
            Self::Extension(id) => id,
        }
    }
}

/// How the panes' tabs are kept.
#[derive(Clone, Debug, Default)]
pub struct TabsConfig {
    /// How long a tool's tab (Git, Dir, Diff, Compile) stays in its strip
    /// out of sight before it is buried, its buffer kept; `None` for never.
    pub bury_after: Option<std::time::Duration>,
}

/// How notices are shown. With `toasts`, warnings and errors are cards in the
/// window's top-right corner and confirmations sit in the status bar; without,
/// all of them sit in the status bar. While the bar is hidden every notice is
/// a card, having nowhere else to go.
#[derive(Clone, Debug)]
pub struct NotificationsConfig {
    /// Whether warnings and errors are shown as toast cards.
    pub toasts: bool,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Config::default().notifications
    }
}

/// When a terminal shows a header with its folder and git branch: the
/// `terminal { show-header }` setting.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TerminalHeader {
    /// Only while an agent runs in it.
    AgentsOnly,
    /// In every terminal, a plain shell too.
    Always,
    /// While a full-screen program (Vim, htop, less) or an agent runs in
    /// it: where its prompt, which says where it is, is out of sight.
    #[default]
    FullScreenAndAgents,
    /// In no terminal.
    Never,
}

impl TerminalHeader {
    /// The choice `settings.tdl` names, or `None` for a word it does not
    /// know.
    pub fn from_value(value: &str) -> Option<Self> {
        match value {
            "agents-only" => Some(Self::AgentsOnly),
            "always" => Some(Self::Always),
            "full-screen-and-agents" => Some(Self::FullScreenAndAgents),
            "never" => Some(Self::Never),
            _ => None,
        }
    }

    /// The word `settings.tdl` names this choice by.
    pub fn as_value(self) -> &'static str {
        match self {
            Self::AgentsOnly => "agents-only",
            Self::Always => "always",
            Self::FullScreenAndAgents => "full-screen-and-agents",
            Self::Never => "never",
        }
    }
}

/// Where a tool read beside the work opens a tab it makes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Placement {
    /// In the focused pane, right after the tab shown there.
    #[default]
    Here,
    /// In another pane: one showing the same tool, else a page or an
    /// editor, never one showing an agent or a program at work, else one
    /// split off beside the focused pane.
    Beside,
}

impl Placement {
    /// The placement `settings.tdl` names, or `None` for a word it does not
    /// know.
    pub fn from_value(value: &str) -> Option<Self> {
        match value {
            "here" => Some(Self::Here),
            "beside" => Some(Self::Beside),
            _ => None,
        }
    }

    /// The word `settings.tdl` names this placement by.
    pub fn as_value(self) -> &'static str {
        match self {
            Self::Here => "here",
            Self::Beside => "beside",
        }
    }
}

/// Where the tools read beside the work open their tabs: the `open`
/// block. Every other tool opens here, and a command naming a place
/// (Open Beside) goes there.
#[derive(Clone, Copy, Debug, Default)]
pub struct OpenConfig {
    /// A new agent's terminal, from `Agent: New`.
    pub agents: Placement,
    /// The commit message `git commit` waits on, with its staged changes.
    pub commit_message: Placement,
    /// A directory listing.
    pub dir: Placement,
    /// Git's status and comparisons; a commit, a log, or a blame opened
    /// from Git opens beside the Git tab it came from.
    pub git: Placement,
    /// The Todo page.
    pub todo: Placement,
}

/// How the Compile tab builds a LaTeX document, and when.
#[derive(Clone, Debug)]
pub struct CompileConfig {
    /// Whether a failed build opens its first error by itself.
    pub jump_to_error: bool,
    /// The command a document's root is built with, its file name added.
    pub latex_command: String,
    /// Whether saving a `.tex` file builds the document it belongs to.
    pub latex_on_save: bool,
}

impl Default for CompileConfig {
    fn default() -> Self {
        Config::default().compile
    }
}

/// Which language servers start without being asked, and the servers
/// Winter knows, with what `settings.tdl` says of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LspConfig {
    /// The languages whose server starts as soon as a file of theirs is
    /// open; none by default, so a server runs only when asked for.
    pub auto_start: Vec<String>,
    /// Every server, those `settings.tdl` names first, each with what it
    /// says of it taken over the built-in one: a language's first
    /// installed is the one started.
    pub servers: Vec<Server>,
    /// The `server` entries `settings.tdl` gives, as written: what saving
    /// writes back, so the built-in servers are never copied into it.
    pub written: Vec<ServerSetting>,
}

/// The agents `Agent: New` offers, and where their worktrees go, with
/// what `settings.tdl`'s `agents` block says of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentsConfig {
    /// Every agent, those `settings.tdl` names first, each with what it
    /// says of it taken over the built-in one.
    pub agents: Vec<AgentKind>,
    /// Whether quitting the window ends the agents running in its tabs,
    /// rather than leaving them running. Default: off.
    pub stop_on_quit: bool,
    /// Where an agent's worktree goes, relative to the repository, `{repo}`
    /// its folder's name; the built-in place where unset.
    pub worktrees: Option<String>,
    /// The `agent` entries `settings.tdl` gives, as written: what saving
    /// writes back, so the built-in agents are never copied into it.
    pub written: Vec<AgentSetting>,
}

/// An agent `Agent: New` can start.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentKind {
    /// The line typed into its shell to start it.
    pub command: String,
    /// What it is called, and what its branches are named after.
    pub name: String,
    /// The line that opens its last conversation again, if it has one.
    pub resume: Option<String>,
}

/// An `agent` entry of `settings.tdl`: an agent by its name, and what it
/// changes of the built-in one by that name, or the whole of a new one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentSetting {
    /// The line typed into its shell; a new agent's name where unset.
    pub command: Option<String>,
    /// Which agent it is.
    pub name: String,
    /// The line that opens its last conversation again.
    pub resume: Option<String>,
}

/// A `server` entry of `settings.tdl`: a server by its name, and what it
/// changes of the built-in one by that name, or the whole of a new one.
/// Named alone, it puts the server before the others of its languages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerSetting {
    /// The program and its arguments; a new server's name where unset.
    pub command: Option<Vec<String>>,
    /// The file extensions written in its first language.
    pub extensions: Option<Vec<String>>,
    /// The commands that install it, in the order they are tried.
    pub install: Option<Vec<Vec<String>>>,
    /// The languages it serves.
    pub languages: Option<Vec<String>>,
    /// Which server it is.
    pub name: String,
    /// Whether the outermost root marker is the project's root.
    pub outermost: Option<bool>,
    /// The files marking a project's root.
    pub roots: Option<Vec<String>>,
}

/// Everything the configuration files can set.
#[derive(Clone, Debug)]
pub struct Config {
    /// Let programs read the clipboard through OSC 52 (`ESC ] 52 ; c ; ?`).
    /// Opt-in because the query is silent and unconditional on the querying
    /// side: any program in the pane (including one behind ssh) could pull
    /// the clipboard's contents. Responses are capped (64 KiB of text).
    /// Default: `false`.
    pub clipboard_read: bool,
    /// Per-color overrides layered over the selected theme.
    pub colors: ColorOverrides,
    /// Cursor shape for each interaction mode.
    pub cursor: CursorConfig,
    /// Dim inactive panes by blending their colors toward the background. Default: `false`.
    pub dim_inactive: bool,
    /// The extensions `settings.tdl` enables or disables, by id, in its
    /// order: one disabled is left out from the next start or reload on, and
    /// one not named is enabled. Default: none named.
    pub extensions: Vec<(String, bool)>,
    /// Font family name; the system default is used when absent.
    pub font_family: Option<String>,
    /// Font size in points.
    pub font_size: f32,
    /// Weight used for regular text.
    pub font_weight: Option<String>,
    /// Weight used for bold text.
    pub font_weight_bold: Option<String>,
    /// Which edge of every editor's rows its gutter (the text editor's line
    /// numbers, a listing's git states and marks) stands at. Default: the
    /// left.
    pub gutter_side: GutterSide,
    /// Whether a terminal keeps a column beside its rows for each command's
    /// exit status, which only a shell with Winter's integration reports.
    /// Default: off.
    pub terminal_gutter: bool,
    /// When a terminal shows a header with its folder and git branch.
    pub terminal_header: TerminalHeader,
    /// The family pages, menus, and the bars set their words in; the
    /// desktop's interface font when absent.
    pub ui_font_family: Option<String>,
    /// The size, in points, pages, menus, and the bars set their words at,
    /// which a zoom scales with the terminal's text.
    pub ui_font_size: f32,
    /// Whether the text editor draws a faint line at each level of a line's
    /// indentation. Default: on.
    pub editor_indent_guides: bool,
    /// Whether a save in the text editor has the language server serving
    /// the file format it first. Default: off.
    pub editor_format_on_save: bool,
    /// Whose keys the text editor answers to while typing. Default: Emacs's.
    pub editor_insert_mode_keys: InsertModeKeys,
    /// Whether `/` and `?` in the text editor find the text as typed rather
    /// than a regular expression. Default: on.
    pub editor_literal_search: bool,
    /// How far the text editor indents the rows a wrapped line continues on.
    pub editor_wrap_indent: winter_model::paint::WrapIndent,
    /// Whether the text editor breaks a wrapped line at the last word that
    /// fits, rather than after the last character. Default: on.
    pub editor_wrap_words: bool,
    /// When the text editor hides markup's markers (`**`, `\textbf{`, ...).
    pub editor_markup_markers: winter_model::paint::MarkupMarkers,
    /// User keybindings, keyed by mode and then by chord.
    pub keybindings: HashMap<String, HashMap<String, String>>,
    /// The user's keybindings that apply only in a context (a `when` line).
    pub keybindings_when: Vec<winter_model::input::WhenBinding>,
    /// What to say of the `when` lines of `keybindings.tdl` that could not be
    /// read, which are left out while the rest applies.
    pub keybindings_warning: Option<String>,
    /// Why `keybindings.tdl` was ignored, when it did not parse, with the
    /// line of its first problem. Kept apart from a rejected settings.tdl: the
    /// settings themselves still apply. While it is set, [`Self::keybindings`]
    /// holds only what `settings.tdl` binds, not the file's bindings, so a
    /// reload should keep the keymap already in force rather than rebuild it
    /// from these.
    pub keybindings_error: Option<String>,
    /// Something in `settings.tdl` read but not understood (an unknown
    /// status-bar segment, a misspelled back-end): reported, while the rest
    /// of the file applies. Kept apart from a file that does not parse, which
    /// is refused whole.
    pub settings_warning: Option<String>,
    /// Enable OpenType ligatures in the font renderer. Defaults to `false`:
    /// like most terminals, winter keeps each cell's glyph at its nominal
    /// position so contextual shaping never breaks the monospace grid (e.g.
    /// raising the middle asterisk of `***`). Set `ligatures #true` to opt in.
    pub ligatures: bool,
    /// Tabbar menu presentation: a modern hamburger dropdown or a classic menubar.
    pub menu_style: MenuStyle,
    /// Whether every new terminal runs as a session of the mux server, so it
    /// keeps running when Winter closes, and comes back when it opens
    /// again. Default: off.
    pub mux_terminals: bool,
    /// How notices are shown.
    pub notifications: NotificationsConfig,
    /// How the panes' tabs are kept.
    pub tabs: TabsConfig,
    /// Where tools open the tabs they make.
    pub open: OpenConfig,
    /// How the Compile tab builds LaTeX.
    pub compile: CompileConfig,
    /// How the text editor completes what is typed.
    pub completion: CompletionConfig,
    /// The agents `Agent: New` offers, and where their worktrees go.
    pub agents: AgentsConfig,
    /// The language servers.
    pub lsp: LspConfig,
    /// What `settings.tdl` sets of the extensions' settings, each in a block
    /// named for its extension.
    pub(crate) extension_settings: ExtensionSettings,
    /// Window opacity, from 0.0 (transparent) to 1.0 (opaque).
    pub opacity: f32,
    /// Which Option keys are Alt on macOS rather than typing a character.
    pub option_as_alt: OptionAsAlt,
    /// Draw an underline under fuzzy-matched characters in the command palette.
    pub palette_match_underline: bool,
    /// Thickness of the line drawn between adjacent panes, in logical pixels. Default: 2.
    pub pane_border_width: f32,
    /// When scrollbars show: only around scrolling (`auto`), always, or
    /// never.
    pub scrollbar: misty::ScrollbarShow,
    /// Whether a picker searching for text (project search, Locate, finding
    /// a line) opens on the word under the cursor, selected so that typing
    /// replaces it. Default: on.
    pub picker_word_at_point: bool,
    /// How tall the field typed into is in every popup (a picker, the find
    /// box, a question), in rows of the terminal's font. Default: 1.5.
    pub popup_input_height: f32,
    /// Right-click pastes from the clipboard instead of opening the context menu.
    pub paste_on_right_click: bool,
    /// Which line-editor bindings the shell answers to, for Vim operators on
    /// the prompt line. Default: [`PromptEditBindings::Emacs`].
    pub prompt_edit_bindings: PromptEditBindings,
    /// Bracket glyphs depth-colored by nesting depth. Default: `false`.
    pub rainbow_parens: bool,
    /// Save the tab/pane layout on exit and reopen it on the next launch. Default: `false`.
    pub restore_session: bool,
    /// How many screen rows an editor keeps above and below the cursor's as
    /// the view scrolls after it, `zt` and `zb` leave, and `H` and `L` stop
    /// short of, like Vim's `scrolloff`. Default: [`DEFAULT_SCROLL_MARGIN`].
    pub scroll_margin: usize,
    /// Whether the character motions may move to other lines, as Evil's
    /// `evil-cross-lines`: `h`, `l`, and the arrows (and `~` in the text
    /// editor) go on to the line before at a line's start and the line
    /// after at its end, in the text editor and a terminal's Normal mode,
    /// rather than stopping as Vim's do. Default: `true`.
    pub line_crossing_char_motions: bool,
    /// Whether `j` and `k` go by display lines, the screen rows a wrapped
    /// row takes, in every editor, as Vim's `gj` and `gk` do, rather than a
    /// whole row at a time. Default: `true`.
    pub display_line_motions: bool,
    /// Maximum scrollback rows per pane. `None` uses the compiled-in default (10 000).
    pub scrollback_lines: Option<usize>,
    /// Alternating background bands per sentence. Default: `false`.
    pub sentence_highlight: bool,
    /// Shell to launch, overriding the platform-specific settings below.
    pub shell: Option<String>,
    /// Shell to launch on Windows.
    pub shell_windows: Option<String>,
    /// Shell to launch on Linux.
    pub shell_linux: Option<String>,
    /// Shell to launch on macOS.
    pub shell_macos: Option<String>,
    /// Status bar appearance.
    pub status_bar: StatusBarConfig,
    /// Pin the command whose output fills the top of a terminal over its
    /// first row, while that command's prompt is scrolled out of view.
    /// Default: `false`.
    pub terminal_sticky_command: bool,
    /// Which theme to load.
    pub theme: ThemeSetting,
    /// How the window's title bar is drawn.
    pub title_bar_style: TitleBarStyle,
    /// The words the Todo list finds, each as a whole word in its own case.
    pub todo_keywords: Vec<String>,
    /// Underline `http://`/`https://` URLs (auto-detected and OSC 8
    /// hyperlinks alike). Default: `false`.
    pub url_underline: bool,
    /// Which edge carries the minimize/maximize/close buttons (the hamburger
    /// button sits on the opposite edge).
    pub window_controls_side: ControlsSide,
    /// Window title template. `{{ ... }}` placeholders expand to the running
    /// program's title/name/cwd (see [`WindowTitleVars`]); the rest is literal
    /// text. Default: `{{ name }} - {{ location }} - Winter`.
    pub window_title_template: String,
    /// Indent soft-wrapped continuation lines to match the logical line's
    /// first non-blank column, in the scrollback once a width change
    /// settles (see `wrap_words`). Default: `true`.
    pub wrap_indent: bool,
    /// Break soft wraps at word boundaries: the partial word after the last
    /// space on a full row moves down with the wrap, instead of the row
    /// breaking exactly at the margin mid-word. Applied to the scrollback
    /// once a width change settles; the visible screen always wraps at the
    /// margin, where a program redrawing it expects. Default: `true`.
    pub wrap_words: bool,
}

/// Which line-editor bindings Winter assumes the shell uses when it realizes a
/// Vim prompt-line operator.
///
/// Normal-mode operators on the prompt line are sent to the shell as the
/// equivalent line-editor keystrokes, so Winter has to know which set the shell
/// answers to. It cannot detect this: the shell never reports its editing mode.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PromptEditBindings {
    /// Readline/ZLE emacs bindings (`C-a`, `C-k`, `C-u`, `C-w`,
    /// `M-d`), which is every common shell's default.
    #[default]
    Emacs,
    /// Do not translate. For a shell already in vi mode (`bindkey -v`,
    /// `set editing-mode vi`, fish's vi bindings), where those chords mean
    /// something else and the shell provides its own Vim editing anyway.
    None,
}

/// Per-mode cursor shapes, parsed from the `cursor` block. Each mode renders
/// its cursor with the configured shape; defaults follow the common terminal
/// convention (a bar for insert-like modes, a block for navigation).
#[derive(Clone, Copy, Debug)]
pub struct CursorConfig {
    /// Whether the cursor blinks. Applies only to the focused pane.
    pub blink: bool,
    /// Hide the cursor entirely in inactive (non-focused) panes, instead of
    /// showing it as a hollow outline. Default: `false`.
    pub hide_in_inactive: bool,
    /// Cursor shape in Insert mode.
    pub insert: CursorShape,
    /// Cursor shape in Normal mode.
    pub normal: CursorShape,
    /// Cursor shape in Visual mode.
    pub visual: CursorShape,
}

impl Default for CursorConfig {
    fn default() -> Self {
        Config::default().cursor
    }
}

/// Window title-bar presentation: the OS-drawn decorations, or a borderless
/// window whose tab strip doubles as a VS Code-style title bar carrying its own
/// minimize/maximize/close controls.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TitleBarStyle {
    /// Native OS window decorations; the tab strip sits inside, below them.
    System,
    /// Borderless: the tab strip is the title bar, with custom window controls.
    #[default]
    Modern,
}

impl TitleBarStyle {
    /// Interpret a `title-bar-style` config value; unknown values fall back to the
    /// modern default. `native` is accepted as an alias for `system`.
    pub fn from_value(value: &str) -> Self {
        match value {
            "system" | "native" => Self::System,
            _ => Self::Modern,
        }
    }

    /// The `title-bar-style` config value this selection serializes to.
    pub fn as_value(&self) -> &str {
        match self {
            Self::System => "system",
            Self::Modern => "modern",
        }
    }
}

/// Which of macOS's Option keys are Alt, the `M-` of every binding and the
/// Esc prefix a shell reads, instead of typing the character the layout puts
/// on them (`≈` for Option+X on a US layout). Elsewhere Alt is always Alt.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum OptionAsAlt {
    /// Both Option keys are Alt.
    Both,
    /// The left Option key is Alt, the right one still types characters, as
    /// iTerm2 and kitty are often set up.
    #[default]
    Left,
    /// Both Option keys type characters.
    None,
    /// The right Option key is Alt, the left one still types characters.
    Right,
}

impl OptionAsAlt {
    /// Interpret an `option-as-alt` config value; unknown values fall back to
    /// the left key.
    pub fn from_value(value: &str) -> Self {
        match value {
            "both" => Self::Both,
            "none" => Self::None,
            "right" => Self::Right,
            _ => Self::Left,
        }
    }

    /// The `option-as-alt` config value this selection serializes to.
    pub fn as_value(&self) -> &str {
        match self {
            Self::Both => "both",
            Self::Left => "left",
            Self::None => "none",
            Self::Right => "right",
        }
    }
}

/// The `scrollbar` config value `value` names; an unknown one shows them
/// only around scrolling.
pub(crate) fn scrollbar_from_value(value: &str) -> misty::ScrollbarShow {
    match value {
        "always" => misty::ScrollbarShow::Always,
        "never" => misty::ScrollbarShow::Never,
        _ => misty::ScrollbarShow::Auto,
    }
}

/// The `scrollbar` config value `show` writes as.
pub(crate) fn scrollbar_value(show: misty::ScrollbarShow) -> &'static str {
    match show {
        misty::ScrollbarShow::Always => "always",
        misty::ScrollbarShow::Auto => "auto",
        misty::ScrollbarShow::Never => "never",
    }
}

/// The selected theme: a built-in preset, the system-following `Auto`, or a
/// user theme file `themes/<name>.kdl` referenced by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ThemeSetting {
    /// Follow the system light or dark preference.
    Auto,
    /// Always use the built-in dark theme.
    #[default]
    Dark,
    /// Always use the built-in light theme.
    Light,
    /// Load the named theme file from the themes directory.
    Named(String),
}

impl ThemeSetting {
    /// Interpret a `theme` config value: the reserved words `auto`/`dark`/`light`
    /// are built-ins, anything else names a theme file in `themes/`.
    pub fn from_value(value: &str) -> Self {
        match value {
            "auto" => Self::Auto,
            "light" => Self::Light,
            "dark" => Self::Dark,
            other => Self::Named(other.to_string()),
        }
    }

    /// The `theme` config value this selection serializes to.
    pub fn as_value(&self) -> &str {
        match self {
            Self::Auto => "auto",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Named(name) => name,
        }
    }
}

// ========================================================================
// KDL schema (KDL v2, deserialized via serde)
// ========================================================================

// ========================================================================
// Implementation
// ========================================================================

impl Config {
    /// The extensions `settings.tdl` disables, by id.
    pub fn disabled_extensions(&self) -> Vec<String> {
        self.extensions
            .iter()
            .filter(|(_, enabled)| !enabled)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// What the text editor takes from the settings, handed to it before
    /// each paint.
    pub fn editor_settings(&self) -> EditorSettings {
        EditorSettings {
            completers: crate::extensions::registry()
                .completions()
                .iter()
                .map(|source| winter_text::ExtensionCompleter {
                    complete: &source.complete,
                    id: source.id.clone(),
                })
                .collect(),
            completion: self.completion.clone(),
            format_on_save: self.editor_format_on_save,
            // A test's saves are of scratch files, kept out of the history.
            history_dir: match cfg!(test) {
                true => None,
                false => winter_text::history_dir(),
            },
            indent_guides: self.editor_indent_guides,
            inline: Vec::new(),
            insert_mode_keys: self.editor_insert_mode_keys,
            languages: servers::extension_languages(&self.lsp.servers),
            line_crossing_char_motions: self.line_crossing_char_motions,
            literal_search: self.editor_literal_search,
            markup_markers: self.editor_markup_markers,
            display_line_motions: self.display_line_motions,
            snippets_dir: Some(config_dir().join(SNIPPETS_DIR)),
            todo_keywords: self.todo_keywords.clone(),
            wrap_indent: self.editor_wrap_indent,
            wrap_words: self.editor_wrap_words,
        }
    }

    /// Returns the configured shell path/name specifically active for the current target OS,
    /// falling back to the generic `shell` option if not set.
    pub fn active_shell(&self) -> Option<&str> {
        #[cfg(target_os = "windows")]
        {
            self.shell_windows.as_deref().or(self.shell.as_deref())
        }
        #[cfg(target_os = "macos")]
        {
            self.shell_macos.as_deref().or(self.shell.as_deref())
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            self.shell_linux.as_deref().or(self.shell.as_deref())
        }
    }
}

impl PromptEditBindings {
    /// Parse the `prompt-edit-bindings` value. An unrecognized word keeps the
    /// default rather than silently disabling prompt editing.
    pub(crate) fn from_value(value: &str) -> Self {
        match value {
            "none" | "off" | "vi" => PromptEditBindings::None,
            _ => PromptEditBindings::Emacs,
        }
    }

    /// The canonical spelling written back by [`Config::to_kdl`].
    fn as_value(self) -> &'static str {
        match self {
            PromptEditBindings::Emacs => "emacs",
            PromptEditBindings::None => "none",
        }
    }
}

impl Default for Config {
    /// The settings `builtin/settings.tdl` gives.
    fn default() -> Self {
        builtin_settings()
    }
}

impl Config {
    /// Settings that set nothing: every flag off, every number zero, every
    /// list empty.
    /// What the built-in settings file is read over, so every value a
    /// setting has by default is the file's.
    fn unset() -> Self {
        Self {
            colors: ColorOverrides::default(),
            cursor: CursorConfig {
                blink: false,
                hide_in_inactive: false,
                insert: CursorShape::default(),
                normal: CursorShape::default(),
                visual: CursorShape::default(),
            },
            dim_inactive: false,
            extensions: Vec::new(),
            font_family: None,
            font_size: 0.0,
            font_weight: None,
            font_weight_bold: None,
            gutter_side: GutterSide::default(),
            terminal_gutter: false,
            terminal_header: TerminalHeader::default(),
            ui_font_family: None,
            ui_font_size: 0.0,
            editor_indent_guides: true,
            editor_format_on_save: false,
            editor_insert_mode_keys: InsertModeKeys::default(),
            editor_literal_search: true,
            editor_wrap_indent: winter_model::paint::WrapIndent::default(),
            editor_wrap_words: true,
            editor_markup_markers: winter_model::paint::MarkupMarkers::default(),
            keybindings: HashMap::new(),
            keybindings_when: Vec::new(),
            keybindings_warning: None,
            keybindings_error: None,
            settings_warning: None,
            ligatures: false,
            clipboard_read: false,
            menu_style: MenuStyle::default(),
            mux_terminals: false,
            notifications: NotificationsConfig { toasts: false },
            tabs: TabsConfig::default(),
            open: OpenConfig::default(),
            compile: CompileConfig {
                jump_to_error: false,
                latex_command: String::new(),
                latex_on_save: false,
            },
            completion: CompletionConfig {
                auto: false,
                backends: std::collections::BTreeMap::new(),
                delay: std::time::Duration::ZERO,
                min_chars: 0,
            },
            agents: AgentsConfig::default(),
            lsp: LspConfig::default(),
            extension_settings: ExtensionSettings::default(),
            opacity: 0.0,
            option_as_alt: OptionAsAlt::default(),
            palette_match_underline: false,
            pane_border_width: 0.0,
            scrollbar: misty::ScrollbarShow::Auto,
            picker_word_at_point: false,
            popup_input_height: 0.0,
            paste_on_right_click: false,
            prompt_edit_bindings: PromptEditBindings::default(),
            rainbow_parens: false,
            restore_session: false,
            scroll_margin: DEFAULT_SCROLL_MARGIN,
            line_crossing_char_motions: true,
            display_line_motions: true,
            scrollback_lines: None,
            sentence_highlight: false,
            shell: None,
            shell_windows: None,
            shell_linux: None,
            shell_macos: None,
            status_bar: StatusBarConfig {
                enabled: false,
                priority: Vec::new(),
                progress_details: false,
                show_mode: false,
            },
            terminal_sticky_command: false,
            theme: ThemeSetting::default(),
            title_bar_style: TitleBarStyle::default(),
            todo_keywords: Vec::new(),
            url_underline: false,
            window_controls_side: ControlsSide::default(),
            window_title_template: String::new(),
            wrap_indent: false,
            wrap_words: false,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Every completion back-end a setting may name: the built-in ones, then
/// each extension's by its full id.
pub(crate) fn completion_backends() -> Vec<&'static str> {
    let extensions = crate::extensions::registry()
        .completions()
        .iter()
        .map(|source| source.id.as_str());
    COMPLETION_BACKENDS
        .iter()
        .copied()
        .chain(extensions)
        .collect()
}

/// The configuration directory: the user's own, except in this crate's
/// tests, which read and write a folder of their own so that no test sees
/// the user's settings and keys, or writes over them.
pub(crate) fn config_dir() -> PathBuf {
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("winter-term-test-config-{}", std::process::id()))
    }
    #[cfg(not(test))]
    {
        winter_base::paths::config_dir()
    }
}

/// Where `name` is kept in the state directory (the session, the
/// workspaces, the extensions' data): the user's own, except in this
/// crate's tests, which keep a folder of their own as they do for the
/// configuration.
pub(crate) fn state_file(name: &str) -> Option<PathBuf> {
    #[cfg(test)]
    {
        let dir =
            std::env::temp_dir().join(format!("winter-term-test-state-{}", std::process::id()));
        Some(dir.join(name))
    }
    #[cfg(not(test))]
    {
        winter_base::paths::state_file(name)
    }
}

/// The data directory, where the user's own files go when they name no
/// other place: the user's own, except in this crate's tests, which keep a
/// folder of their own as they do for the state.
pub(crate) fn data_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        Some(std::env::temp_dir().join(format!("winter-term-test-data-{}", std::process::id())))
    }
    #[cfg(not(test))]
    {
        winter_base::paths::data_dir()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests;
