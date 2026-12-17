//! The settings file's schema and the readers that turn it into settings.

use std::collections::HashMap;
use std::fmt;

use crate::render::{ControlsSide, FileColors};
use serde::de::{self, Deserializer, SeqAccess, Visitor};
use winter_emulator::CursorShape;

use super::CursorConfig;

// ========================================================================
// Constants
// ========================================================================

/// The block the window's own commands are bound in.
pub(crate) const WINDOW_BLOCK: &str = "window";

// ========================================================================
// Settings file schema
// ========================================================================

#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct SettingsFile {
    pub(crate) agents: Option<AgentsBlock>,
    pub(crate) colors: Option<FileColors>,
    pub(crate) compile: Option<CompileBlock>,
    pub(crate) completion: Option<CompletionBlock>,
    pub(crate) cursor: Option<CursorBlock>,
    pub(crate) dim_inactive: Option<bool>,
    pub(crate) editor_bracket_look: Option<String>,
    pub(crate) editor_format_on_save: Option<bool>,
    pub(crate) editor_indent_guides: Option<bool>,
    pub(crate) editor_insert_mode_keys: Option<String>,
    pub(crate) editor_literal_search: Option<bool>,
    pub(crate) editor_occurrence_look: Option<String>,
    pub(crate) editor_wrap_indent: Option<String>,
    pub(crate) editor_wrap_words: Option<bool>,
    pub(crate) editor_hide_markup: Option<String>,
    /// Renamed `editor-hide-markup`: read when that is unset, and gone
    /// from the file the next time it is saved. Not `pub(crate)`, so the
    /// tests that list the settings from this struct pass it over.
    #[serde(rename = "editor-markup-markers")]
    pub(super) retired_markup_markers: Option<String>,
    /// Read by hand (`extensions::switches_in`), its keys being extensions'
    /// ids; named here so the block is Winter's own, not an extension's.
    #[serde(default, rename = "extensions")]
    _extensions: de::IgnoredAny,
    pub(crate) font: Option<String>,
    pub(crate) font_size: Option<f32>,
    pub(crate) font_weight: Option<String>,
    pub(crate) font_weight_bold: Option<String>,
    pub(crate) gutter_side: Option<String>,
    pub(crate) terminal_gutter: Option<bool>,
    pub(crate) terminal: Option<TerminalBlock>,
    pub(crate) ui_font: Option<String>,
    pub(crate) ui_font_size: Option<f32>,
    pub(crate) lsp: Option<LspBlock>,
    pub(crate) menu_style: Option<String>,
    pub(crate) mux_terminals: Option<bool>,
    pub(crate) open: Option<OpenBlock>,
    pub(crate) scroll_margin: Option<u64>,
    pub(crate) line_crossing_char_motions: Option<bool>,
    /// Read under its old name too, so a settings file written before
    /// keeps loading.
    #[serde(alias = "screen-row-motions")]
    pub(crate) display_line_motions: Option<bool>,
    pub(crate) scrollback_lines: Option<u64>,
    pub(crate) shell: Option<String>,
    pub(crate) shell_windows: Option<String>,
    pub(crate) shell_linux: Option<String>,
    pub(crate) shell_macos: Option<String>,
    pub(crate) title_bar_style: Option<String>,
    pub(crate) ligatures: Option<bool>,
    pub(crate) clipboard_read: Option<bool>,
    pub(crate) palette_match_underline: Option<bool>,
    pub(crate) pane_border_width: Option<f32>,
    pub(crate) picker_word_at_point: Option<bool>,
    pub(crate) popup_input_height: Option<f32>,
    pub(crate) paste_on_right_click: Option<bool>,
    pub(crate) prompt_edit_bindings: Option<String>,
    pub(crate) rainbow_parens: Option<bool>,
    pub(crate) restore_session: Option<bool>,
    pub(crate) sentence_highlight: Option<bool>,
    pub(crate) terminal_sticky_command: Option<bool>,
    pub(crate) url_underline: Option<bool>,
    pub(crate) window_controls_side: Option<String>,
    pub(crate) window_title_template: Option<String>,
    pub(crate) wrap_indent: Option<bool>,
    pub(crate) wrap_words: Option<bool>,
    pub(crate) opacity: Option<f32>,
    pub(crate) option_as_alt: Option<String>,
    pub(crate) scrollbar: Option<String>,
    pub(crate) theme: Option<String>,
    #[serde(default, deserialize_with = "present_list")]
    pub(crate) todo_keywords: Option<Vec<String>>,
    pub(crate) status_bar: Option<StatusBarBlock>,
    pub(crate) notifications: Option<NotificationsBlock>,
    pub(crate) tabs: Option<TabsBlock>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct CursorBlock {
    pub(crate) blink: Option<bool>,
    pub(crate) hide_in_inactive: Option<bool>,
    pub(crate) insert: Option<String>,
    pub(crate) normal: Option<String>,
    pub(crate) visual: Option<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct StatusBarBlock {
    /// The segments in the order they hold on when the bar is short of
    /// room, the last to go first.
    #[serde(default, deserialize_with = "present_list")]
    pub(crate) priority: Option<Vec<String>>,
    pub(crate) progress_details: Option<bool>,
    pub(crate) show: Option<bool>,
    pub(crate) show_mode: Option<bool>,
}
/// Reads [`StatusBarBlock::priority`] and [`SettingsFile::todo_keywords`]: see
/// [`present_list`].
struct PresentList;
#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct CompileBlock {
    /// Retired with the dock: a build shows in the bottom panel's Output
    /// view. Read and ignored.
    #[serde(default, rename = "dock")]
    _dock: de::IgnoredAny,
    pub(crate) jump_to_error: Option<bool>,
    pub(crate) latex_command: Option<String>,
    pub(crate) latex_on_save: Option<bool>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct TerminalBlock {
    pub(crate) show_header: Option<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct OpenBlock {
    pub(crate) agents: Option<String>,
    pub(crate) commit_message: Option<String>,
    pub(crate) dir: Option<String>,
    pub(crate) git: Option<String>,
    pub(crate) todo: Option<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct CompletionBlock {
    pub(crate) auto: Option<bool>,
    pub(crate) backends: Option<HashMap<String, Names>>,
    pub(crate) delay_ms: Option<u64>,
    pub(crate) min_chars: Option<u64>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct AgentsBlock {
    pub(crate) stop_on_quit: Option<bool>,
    pub(crate) worktrees: Option<String>,
    /// Read by hand (see `agents::read_agents`): passed over here.
    #[serde(default, rename = "agent")]
    pub(crate) _agent: de::IgnoredAny,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct LspBlock {
    pub(crate) auto_start: Option<Names>,
    /// Read by hand (see `servers::read_servers`): passed over here.
    #[serde(default, rename = "server")]
    pub(crate) _server: de::IgnoredAny,
}

/// A node's arguments read as names, one or several: what a language's
/// `backends` lists.
pub(super) struct Names(pub(crate) Vec<String>);

impl<'de> serde::Deserialize<'de> for Names {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Names(
            deserializer
                .deserialize_any(PresentList)?
                .unwrap_or_default(),
        ))
    }
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct NotificationsBlock {
    pub(crate) toasts: Option<bool>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct TabsBlock {
    pub(crate) bury_after: Option<u64>,
    pub(crate) new_tab: Option<String>,
}
/// A list of names that is there even when it holds none: `true` for an
/// empty one, one name on its own, or a list of them.
pub(crate) fn present_list<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    deserializer.deserialize_any(PresentList)
}

// ========================================================================
// PresentList Implementations
// ========================================================================

impl<'de> Visitor<'de> for PresentList {
    type Value = Option<Vec<String>>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a list of names")
    }

    fn visit_bool<E: de::Error>(self, present: bool) -> Result<Self::Value, E> {
        Ok(present.then(Vec::new))
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok(Some(vec![name.to_string()]))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut names = Vec::new();
        while let Some(name) = seq.next_element()? {
            names.push(name);
        }
        Ok(Some(names))
    }
}

/// `value` as Darl writes it.
pub(crate) fn darl_bool(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

pub(crate) use crate::render::{darl_key, darl_string};
/// Interpret a `window-controls-side` config value: `"left"` (the default)
/// or `"right"`. Unknown values fall back to the default left side.
pub(super) fn controls_side_from_value(value: &str) -> ControlsSide {
    match value.trim().to_ascii_lowercase().as_str() {
        "right" => ControlsSide::Right,
        _ => ControlsSide::Left,
    }
}
/// The canonical config value for a [`ControlsSide`] (round-trips through
/// [`controls_side_from_value`]).
pub(super) fn controls_side_as_value(side: ControlsSide) -> &'static str {
    match side {
        ControlsSide::Left => "left",
        ControlsSide::Right => "right",
    }
}
/// Interpret a `cursor` config value (`"block"`/`"bar"`/`"underline"`).
/// Common synonyms (`"beam"`, `"underscore"`) are accepted; unknown values
/// fall back to `Block` so a typo never produces a missing cursor. Read here,
/// with the rest of the settings, rather than by the terminal model the
/// shape is drawn from.
pub(crate) fn cursor_shape_from_value(value: &str) -> CursorShape {
    match value.trim().to_ascii_lowercase().as_str() {
        "bar" | "beam" | "line" => CursorShape::Bar,
        "underline" | "underscore" => CursorShape::Underline,
        _ => CursorShape::Block,
    }
}

/// The canonical config value for `shape` (round-trips through
/// [`cursor_shape_from_value`]).
pub(crate) fn cursor_shape_as_value(shape: CursorShape) -> &'static str {
    match shape {
        CursorShape::Block => "block",
        CursorShape::Bar => "bar",
        CursorShape::Underline => "underline",
    }
}

/// Apply the `cursor` block on top of `defaults`; any unset entry keeps its
/// value there. Unknown shape strings fall back to `Block` via
/// [`cursor_shape_from_value`].
pub(super) fn cursor_config_from_file(file: CursorBlock, defaults: &CursorConfig) -> CursorConfig {
    CursorConfig {
        blink: file.blink.unwrap_or(defaults.blink),
        hide_in_inactive: file.hide_in_inactive.unwrap_or(defaults.hide_in_inactive),
        insert: file
            .insert
            .as_deref()
            .map(cursor_shape_from_value)
            .unwrap_or(defaults.insert),
        normal: file
            .normal
            .as_deref()
            .map(cursor_shape_from_value)
            .unwrap_or(defaults.normal),
        visual: file
            .visual
            .as_deref()
            .map(cursor_shape_from_value)
            .unwrap_or(defaults.visual),
    }
}
/// The bindings with a condition a `keybindings.darl` gives on this
/// platform, and what is wrong with the records that could not be read. A
/// file that does not read gives none, as [`parse_keys`] says why.
pub(super) fn parse_when_keys(text: &str) -> (Vec<winter_model::input::WhenBinding>, Vec<String>) {
    match winter_model::input::read_records(text) {
        Ok(records) => winter_model::input::when_bindings(&records, std::env::consts::OS, true),
        Err(_) => (Vec::new(), Vec::new()),
    }
}

/// Parse a standalone `keybindings.darl` into the mode -> (key -> action) map.
/// An empty file is an empty map (callers keep their defaults); one that does
/// not read says why and on which line, so the user learns their bindings
/// were not applied.
pub(super) fn parse_keys(text: &str) -> Result<HashMap<String, HashMap<String, String>>, String> {
    if text.trim().is_empty() {
        return Ok(HashMap::new());
    }
    winter_model::input::blocks_from_text(text)
}
