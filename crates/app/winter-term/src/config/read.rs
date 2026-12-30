//! Reading `settings.darl` and `keybindings.darl` into a [`Config`], and what to
//! say about the names in them that are none Winter knows.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use super::MenuStyle;
use crate::extensions::switches::switches_in;
use crate::render::ColorOverrides;

use winter_model::layout::NewTabPlace;
use winter_model::paint::{GutterSide, HideMarkup, MarkLook, WrapIndent};

use super::agents::{merge_agents, read_agents};
use super::bindings::KEYBINDINGS_FILE;
use super::extensions;
use super::schema::{
    SettingsFile, controls_side_from_value, cursor_config_from_file, parse_keys, parse_when_keys,
};
use super::servers::{merge_servers, read_servers};
use super::{
    AgentSetting, AgentsConfig, CompileConfig, CompletionConfig, Config, InsertModeKeys, LspConfig,
    MAX_SCROLL_MARGIN, NotificationsConfig, OpenConfig, OptionAsAlt, Placement, PromptEditBindings,
    ServerSetting, StatusBarConfig, StatusSegmentKind, TabsConfig, TerminalHeader, ThemeSetting,
    TitleBarStyle,
};
use crate::paths::config_dir;
use winter_model::darl_file;

// ========================================================================
// Constants
// ========================================================================

/// The file a user's settings are in, in the config folder.
pub(crate) const SETTINGS_FILE: &str = "settings.darl";

/// Winter's own settings: the defaults, which every settings file is read
/// over. Also installed as the reference users copy from.
const BUILTIN_SETTINGS: &str = include_str!("../../builtin/settings.darl");

/// The least background opacity a setting can ask for: below it the window
/// would be all but invisible.
const MIN_OPACITY: f32 = 0.1;

/// The thinnest line drawn between split panes, in logical pixels.
const MIN_PANE_BORDER_WIDTH: f32 = 1.0;

/// Seconds in a minute, for `tabs { bury-after }`.
pub(super) const SECS_PER_MINUTE: u64 = 60;

/// The built-in settings, read once over settings that set nothing: the
/// extensions' blocks too, as the extensions installed declare them.
static BUILTIN: LazyLock<Config> = LazyLock::new(|| {
    let text = BUILTIN_SETTINGS;
    let root = darl_file::read(text).expect("the built-in settings parse");
    let split = extensions::split(&root);
    let file = darl_file::deserialize(&split.own, text).expect("the built-in settings read");
    let (servers, _) = read_servers(&root, text);
    let (agents, _) = read_agents(&root, text);
    let mut config = read_settings(file, servers, agents, &Config::unset()).0;
    // The built-in servers and agents are the base, not entries a settings
    // file wrote.
    config.lsp.written.clear();
    config.agents.written.clear();
    let (set, _) = extensions::read(
        &split.blocks,
        text,
        crate::extensions::registry(),
        &HashSet::new(),
    );
    config.extension_settings.merge(set);
    config
});

// ========================================================================
// Config
// ========================================================================

impl Config {
    /// Load configuration from `~/.config/winter-term/`, also returning a
    /// one-line summary when a config file was rejected.
    ///
    /// Settings come from `settings.darl` and keybindings from
    /// `keybindings.darl`; with neither, defaults.
    ///
    /// The diagnostic is returned rather than only logged because the GUI is
    /// usually launched from a desktop menu with no terminal attached, so a
    /// message on stderr is invisible and the user just sees their settings
    /// not applying.
    pub fn load_checked() -> (Self, Option<String>) {
        Self::load_checked_from(&config_dir())
    }

    /// [`Self::load_checked`], from the files in `dir`. A file that is there
    /// and cannot be read is a rejected one, never an empty one: the next
    /// save would write the defaults over it.
    pub(super) fn load_checked_from(dir: &Path) -> (Self, Option<String>) {
        let settings = read_if_there(&dir.join(SETTINGS_FILE));
        let keys = read_if_there(&dir.join(KEYBINDINGS_FILE));
        let text = |read: &Result<String, String>| read.clone().unwrap_or_default();
        let (mut config, error) = Self::parse_with_keys_checked(&text(&settings), &text(&keys));
        if let Err(why) = keys {
            config.keybindings_error = Some(format!("keybindings.darl was not applied: {why}"));
        }
        match settings {
            Ok(_) => (config, error),
            Err(why) => (
                config,
                Some(format!("settings.darl was not applied: {why}")),
            ),
        }
    }

    /// Parse settings (`settings.darl`) and keybindings (`keybindings.darl`) from separate
    /// sources.
    pub fn parse_with_keys(settings: &str, keys: &str) -> Self {
        Self::parse_with_keys_checked(settings, keys).0
    }

    /// [`Self::parse_with_keys`], also returning a one-line summary when the
    /// settings file was rejected.
    pub fn parse_with_keys_checked(settings: &str, keys: &str) -> (Self, Option<String>) {
        let (mut config, error) = Self::parse_checked(settings);
        match parse_keys(keys) {
            Ok(parsed) => {
                if !parsed.is_empty() {
                    config.keybindings = parsed;
                }
                let (when, problems) = parse_when_keys(keys);
                config.keybindings_when = when;
                config.keybindings_warning = problems.first().map(|first| match problems.len() {
                    1 => format!("keybindings.darl: {first}"),
                    n => format!("keybindings.darl: {first} (and {} more)", n - 1),
                });
            }
            Err(problem) => {
                config.keybindings_error =
                    Some(format!("keybindings.darl was not applied: {problem}"));
            }
        }
        (config, error)
    }

    /// Parse configuration text, falling back to defaults for anything malformed.
    pub fn parse(text: &str) -> Self {
        Self::parse_checked(text).0
    }

    /// [`Self::parse`], also returning a one-line summary when the file was
    /// rejected and defaults were substituted.
    ///
    /// The GUI is usually launched from a desktop menu with no terminal
    /// attached, so a diagnostic written only to stderr is invisible: the user
    /// sees their settings silently not applying. The caller surfaces this in
    /// the status bar instead.
    pub fn parse_checked(text: &str) -> (Self, Option<String>) {
        let read = darl_file::read(text).and_then(|root| {
            let split = extensions::split(&root);
            let file: SettingsFile = darl_file::deserialize(&split.own, text)?;
            Ok((root, file))
        });
        let (root, file) = match read {
            Ok(read) => read,
            Err(problem) => {
                eprintln!(
                    "winter: ignoring settings.darl; using built-in defaults until fixed:\n  line {}: {}",
                    problem.line, problem.message
                );
                let summary = format!(
                    "settings.darl was not applied; line {}: {}",
                    problem.line, problem.message
                );
                return (Self::default(), Some(summary));
            }
        };
        let split = extensions::split(&root);

        let base = builtin_settings();
        let (servers, server_slips) = read_servers(&root, text);
        let (agents, agent_slips) = read_agents(&root, text);
        let (mut config, unknown_segments) = read_settings(file, servers, agents, &base);
        let (switches, switch_slips) = switches_in(&root);
        if let Some(switches) = switches {
            config.extensions = switches;
        }
        let (set, extension_slip) = extensions::read(
            &split.blocks,
            text,
            crate::extensions::registry(),
            crate::extensions::disabled(),
        );
        config.extension_settings.merge(set);
        // Not a refusal: the file applies, and the slip is reported beside it.
        config.settings_warning = unknown_syntax_warning(&config.colors.unknown_syntax)
            .or_else(|| unknown_segment_warning(&unknown_segments))
            .or_else(|| server_slip_warning(&switch_slips))
            .or_else(|| unknown_extension_warning(&config.extensions))
            .or_else(|| unknown_backend_warning(&config.completion))
            .or_else(|| server_slip_warning(&server_slips))
            .or_else(|| server_slip_warning(&agent_slips))
            .or(extension_slip);
        (config, None)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The text of the file at `path`, empty where there is none, or why it
/// cannot be read.
fn read_if_there(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// The settings `builtin/settings.darl` gives: every other settings file's
/// base, and what [`Config::default`] is.
pub(super) fn builtin_settings() -> Config {
    BUILTIN.clone()
}

/// Read `file`, with the `server` and `agent` entries read from its text,
/// over `base`: a
/// setting it leaves out, or gives a value that cannot be used, keeps
/// `base`'s. Also returns the status-bar segment names that are none.
fn read_settings(
    file: SettingsFile,
    servers: Vec<ServerSetting>,
    agents: Vec<AgentSetting>,
    base: &Config,
) -> (Config, Vec<String>) {
    let mut unknown_segments = Vec::new();
    let status_bar = match file.status_bar {
        Some(sb) => {
            let mut segments_named = |names: Option<Vec<String>>, base: &[StatusSegmentKind]| {
                names.map_or_else(
                    || base.to_vec(),
                    |names| status_segments_from_names(names, &mut unknown_segments),
                )
            };
            StatusBarConfig {
                enabled: sb.show.unwrap_or(base.status_bar.enabled),
                priority: segments_named(sb.priority, &base.status_bar.priority),
                progress_details: sb
                    .progress_details
                    .unwrap_or(base.status_bar.progress_details),
                show_mode: sb.show_mode.unwrap_or(base.status_bar.show_mode),
            }
        }
        None => base.status_bar.clone(),
    };
    let completion = match file.completion {
        Some(block) => CompletionConfig {
            auto: block.auto.unwrap_or(base.completion.auto),
            backends: block.backends.map_or_else(
                || base.completion.backends.clone(),
                |backends| {
                    backends
                        .into_iter()
                        .map(|(language, names)| (language, names.0))
                        .collect()
                },
            ),
            delay: block
                .delay_ms
                .map_or(base.completion.delay, std::time::Duration::from_millis),
            min_chars: block
                .min_chars
                .map_or(base.completion.min_chars, |chars| (chars as usize).max(1)),
        },
        None => base.completion.clone(),
    };
    let stop_on_quit = file
        .agents
        .as_ref()
        .and_then(|block| block.stop_on_quit)
        .unwrap_or(base.agents.stop_on_quit);
    let agents = AgentsConfig {
        agents: merge_agents(&base.agents.agents, &agents),
        stop_on_quit,
        worktrees: file
            .agents
            .and_then(|block| block.worktrees)
            .filter(|place| !place.trim().is_empty())
            .or_else(|| base.agents.worktrees.clone()),
        written: agents,
    };
    let lsp = LspConfig {
        auto_start: file
            .lsp
            .and_then(|block| block.auto_start)
            .map_or_else(|| base.lsp.auto_start.clone(), |names| names.0),
        servers: merge_servers(&base.lsp.servers, &servers),
        written: servers,
    };
    let compile = match file.compile {
        Some(block) => CompileConfig {
            jump_to_error: block.jump_to_error.unwrap_or(base.compile.jump_to_error),
            latex_command: block
                .latex_command
                .filter(|command| !command.trim().is_empty())
                .unwrap_or_else(|| base.compile.latex_command.clone()),
            latex_on_save: block.latex_on_save.unwrap_or(base.compile.latex_on_save),
        },
        None => base.compile.clone(),
    };
    let named = |value: Option<String>, base: &Option<String>| {
        value
            .filter(|s| !s.trim().is_empty())
            .or_else(|| base.clone())
    };
    let config = Config {
        colors: file
            .colors
            .map_or_else(|| base.colors.clone(), ColorOverrides::from_file),
        cursor: file.cursor.map_or(base.cursor, |cursor| {
            cursor_config_from_file(cursor, &base.cursor)
        }),
        dim_inactive: file.dim_inactive.unwrap_or(base.dim_inactive),
        extensions: base.extensions.clone(),
        font_family: named(file.font, &base.font_family),
        font_size: file
            .font_size
            .map_or(base.font_size, crate::render::clamp_font_size),
        font_weight: named(file.font_weight, &base.font_weight),
        font_weight_bold: named(file.font_weight_bold, &base.font_weight_bold),
        ui_font_family: named(file.ui_font, &base.ui_font_family),
        ui_font_size: file
            .ui_font_size
            .map_or(base.ui_font_size, crate::render::clamp_font_size),
        editor_bracket_look: file
            .editor_bracket_look
            .as_deref()
            .map_or(base.editor_bracket_look, MarkLook::from_value),
        editor_indent_guides: file
            .editor_indent_guides
            .unwrap_or(base.editor_indent_guides),
        editor_occurrence_look: file
            .editor_occurrence_look
            .as_deref()
            .map_or(base.editor_occurrence_look, MarkLook::from_value),
        editor_format_on_save: file
            .editor_format_on_save
            .unwrap_or(base.editor_format_on_save),
        editor_insert_mode_keys: file
            .editor_insert_mode_keys
            .as_deref()
            .map_or(base.editor_insert_mode_keys, InsertModeKeys::from_value),
        editor_literal_search: file
            .editor_literal_search
            .unwrap_or(base.editor_literal_search),
        editor_wrap_indent: file
            .editor_wrap_indent
            .as_deref()
            .map_or(base.editor_wrap_indent, WrapIndent::from_value),
        editor_wrap_words: file.editor_wrap_words.unwrap_or(base.editor_wrap_words),
        editor_hide_markup: file
            .editor_hide_markup
            .as_deref()
            .or(file.retired_markup_markers.as_deref())
            .map_or(base.editor_hide_markup, HideMarkup::from_value),
        terminal_gutter: file.terminal_gutter.unwrap_or(base.terminal_gutter),
        // A word it does not know keeps the base's choice.
        terminal_header: file
            .terminal
            .and_then(|block| block.show_header)
            .as_deref()
            .and_then(TerminalHeader::from_value)
            .unwrap_or(base.terminal_header),
        gutter_side: file
            .gutter_side
            .as_deref()
            .map_or(base.gutter_side, GutterSide::from_value),
        keybindings: base.keybindings.clone(),
        keybindings_when: base.keybindings_when.clone(),
        keybindings_warning: None,
        keybindings_error: None,
        settings_warning: None,
        menu_style: file
            .menu_style
            .as_deref()
            .map_or(base.menu_style, |s| match s {
                "classic" => MenuStyle::Classic,
                _ => MenuStyle::Modern,
            }),
        mux_terminals: file.mux_terminals.unwrap_or(base.mux_terminals),
        share_ssh_connections: file
            .share_ssh_connections
            .unwrap_or(base.share_ssh_connections),
        completion,
        extension_settings: base.extension_settings.clone(),
        agents,
        lsp,
        compile,
        // 0 minutes buries no tab.
        tabs: file.tabs.map_or_else(
            || base.tabs.clone(),
            |block| TabsConfig {
                bury_after: block.bury_after.map_or(base.tabs.bury_after, |minutes| {
                    (minutes > 0).then(|| Duration::from_secs(minutes * SECS_PER_MINUTE))
                }),
                // A word it does not know keeps the base's place.
                new_tab: block
                    .new_tab
                    .as_deref()
                    .and_then(NewTabPlace::from_value)
                    .unwrap_or(base.tabs.new_tab),
            },
        ),
        notifications: file.notifications.map_or_else(
            || base.notifications.clone(),
            |block| NotificationsConfig {
                toasts: block.toasts.unwrap_or(base.notifications.toasts),
            },
        ),
        open: file.open.map_or(base.open, |block| {
            // A word it does not know keeps the base's placement.
            let placed = |value: Option<String>, base: Placement| {
                value
                    .as_deref()
                    .and_then(Placement::from_value)
                    .unwrap_or(base)
            };
            OpenConfig {
                agents: placed(block.agents, base.open.agents),
                commit_message: placed(block.commit_message, base.open.commit_message),
                dir: placed(block.dir, base.open.dir),
                git: placed(block.git, base.open.git),
                todo: placed(block.todo, base.open.todo),
            }
        }),
        // A number too large for an `f32` reads as infinite, and `clamp`
        // would keep it: such a value keeps the setting's base instead.
        opacity: file
            .opacity
            .filter(|opacity| opacity.is_finite())
            .map_or(base.opacity, |opacity| opacity.clamp(MIN_OPACITY, 1.0)),
        option_as_alt: file
            .option_as_alt
            .as_deref()
            .map_or(base.option_as_alt, OptionAsAlt::from_value),
        scrollbar: file
            .scrollbar
            .as_deref()
            .map_or(base.scrollbar, super::scrollbar_from_value),
        ligatures: file.ligatures.unwrap_or(base.ligatures),
        clipboard_read: file.clipboard_read.unwrap_or(base.clipboard_read),
        picker_word_at_point: file
            .picker_word_at_point
            .unwrap_or(base.picker_word_at_point),
        palette_match_underline: file
            .palette_match_underline
            .unwrap_or(base.palette_match_underline),
        pane_border_width: file
            .pane_border_width
            .filter(|width| width.is_finite())
            .map_or(base.pane_border_width, |w| w.max(MIN_PANE_BORDER_WIDTH)),
        popup_input_height: file
            .popup_input_height
            .filter(|rows| rows.is_finite())
            .map_or(base.popup_input_height, |rows| {
                let (least, most) = crate::render::POPUP_INPUT_HEIGHT_RANGE;
                rows.clamp(least, most)
            }),
        paste_on_right_click: file
            .paste_on_right_click
            .unwrap_or(base.paste_on_right_click),
        prompt_edit_bindings: file
            .prompt_edit_bindings
            .as_deref()
            .map_or(base.prompt_edit_bindings, PromptEditBindings::from_value),
        rainbow_parens: file.rainbow_parens.unwrap_or(base.rainbow_parens),
        restore_session: file.restore_session.unwrap_or(base.restore_session),
        scroll_margin: file.scroll_margin.map_or(base.scroll_margin, |rows| {
            (rows as usize).min(MAX_SCROLL_MARGIN)
        }),
        line_crossing_char_motions: file
            .line_crossing_char_motions
            .unwrap_or(base.line_crossing_char_motions),
        display_line_motions: file
            .display_line_motions
            .unwrap_or(base.display_line_motions),
        scrollback_lines: file
            .scrollback_lines
            .map(|n| n as usize)
            .filter(|&n| n > 0)
            .or(base.scrollback_lines),
        sentence_highlight: file.sentence_highlight.unwrap_or(base.sentence_highlight),
        shell: named(file.shell, &base.shell),
        shell_windows: named(file.shell_windows, &base.shell_windows),
        shell_linux: named(file.shell_linux, &base.shell_linux),
        shell_macos: named(file.shell_macos, &base.shell_macos),
        status_bar,
        terminal_sticky_command: file
            .terminal_sticky_command
            .unwrap_or(base.terminal_sticky_command),
        theme: file
            .theme
            .as_deref()
            .map_or_else(|| base.theme.clone(), ThemeSetting::from_value),
        title_bar_style: file
            .title_bar_style
            .as_deref()
            .map_or(base.title_bar_style, TitleBarStyle::from_value),
        todo_keywords: file
            .todo_keywords
            .map(keywords_named)
            .filter(|keywords| !keywords.is_empty())
            .unwrap_or_else(|| base.todo_keywords.clone()),
        url_underline: file.url_underline.unwrap_or(base.url_underline),
        window_controls_side: file
            .window_controls_side
            .as_deref()
            .map_or(base.window_controls_side, controls_side_from_value),
        window_title_template: file
            .window_title_template
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| base.window_title_template.clone()),
        wrap_indent: file.wrap_indent.unwrap_or(base.wrap_indent),
        wrap_words: file.wrap_words.unwrap_or(base.wrap_words),
    };
    (config, unknown_segments)
}

/// What to say about `syntax` colors named by no scope of the theme's table,
/// which would otherwise color nothing without a word. `Editor: Show Scopes
/// at Cursor` names the scope a character is in.
pub(super) fn unknown_syntax_warning(names: &[String]) -> Option<String> {
    let first = names.first()?;
    let more = match names.len() {
        1 => String::new(),
        n => format!(" and {} more", n - 1),
    };
    Some(format!(
        "settings.darl: no syntax scope named {first}{more}; \
         Text Editor: Show Scopes at Cursor names them"
    ))
}

/// What to say about a completion back-end named in `backends` that there is
/// none of, which would otherwise offer nothing without a word.
/// What to say of the `server` entries that could not be read, the first
/// and how many more.
fn server_slip_warning(slips: &[String]) -> Option<String> {
    slips.first().map(|first| match slips.len() {
        1 => format!("settings.darl: {first}"),
        n => format!("settings.darl: {first} (and {} more)", n - 1),
    })
}

pub(super) fn unknown_backend_warning(completion: &CompletionConfig) -> Option<String> {
    let known = super::completion_backends();
    let (language, name) = completion.backends.iter().find_map(|(language, names)| {
        names
            .iter()
            .find(|name| !known.contains(&name.as_str()))
            .map(|name| (language, name))
    })?;
    Some(format!(
        "settings.darl: completion back-end {name} (for {language}) is none of {}",
        known.join(", ")
    ))
}

/// The keywords `todo-keywords` names, trimmed, blanks and repeats dropped,
/// in their order. A list left with none falls back to the defaults, since a
/// Todo list that can find nothing is never what was meant.
pub fn todo_keywords_from_names(names: Vec<String>) -> Vec<String> {
    let keywords = keywords_named(names);
    match keywords.is_empty() {
        true => Config::default().todo_keywords,
        false => keywords,
    }
}

/// The keywords `names` holds, trimmed, blanks and repeats dropped, in their
/// order.
fn keywords_named(names: Vec<String>) -> Vec<String> {
    let mut keywords: Vec<String> = Vec::new();
    for name in names {
        // A name with a space in it would be read back as two keywords.
        for word in name.split_whitespace() {
            if !keywords.iter().any(|kept| kept == word) {
                keywords.push(word.to_string());
            }
        }
    }
    keywords
}

/// The segments `names` call for, in their order, a name that is none left
/// out: what a settings page's segment list is read as.
pub(crate) fn status_segments_named(names: Vec<String>) -> Vec<StatusSegmentKind> {
    status_segments_from_names(names, &mut Vec::new())
}

/// The segments `names` call for, in their order; a name that is none is
/// left out and added to `unknown`.
pub(super) fn status_segments_from_names(
    names: Vec<String>,
    unknown: &mut Vec<String>,
) -> Vec<StatusSegmentKind> {
    names
        .into_iter()
        .filter_map(|name| {
            let kind = StatusSegmentKind::from_name(&name);
            if kind.is_none() {
                unknown.push(name);
            }
            kind
        })
        .collect()
}

/// What to say about the `extensions` block naming an extension Winter
/// did not find: one since removed, or a typo, which changes nothing.
fn unknown_extension_warning(switches: &[(String, bool)]) -> Option<String> {
    let (unknown, _) = switches
        .iter()
        .find(|(id, _)| !crate::extensions::is_found(id))?;
    Some(format!(
        "settings.darl: extensions: no extension named {unknown}"
    ))
}

/// What to say about `status-bar { priority ... }` names that are no
/// segment, which would otherwise show nothing without a word.
pub(super) fn unknown_segment_warning(names: &[String]) -> Option<String> {
    let first = names.first()?;
    let known: Vec<&str> = StatusSegmentKind::shown()
        .into_iter()
        .map(StatusSegmentKind::name)
        .collect();
    Some(format!(
        "settings.darl: no status-bar segment named {first}; the segments are {}",
        known.join(", ")
    ))
}
