//! The settings page: building it, editing fields, applying the result.

mod extensions;

mod structured;

mod workspace;

use crate::config::schema::{cursor_shape_as_value, cursor_shape_from_value};
use crate::config::{
    Config, InsertModeKeys, MAX_SCROLL_MARGIN, OptionAsAlt, Placement, PromptEditBindings,
    TerminalHeader, TitleBarStyle,
};
use crate::config::{ControlsSide, MenuStyle};
use winter_model::layout::NewTabPlace;
use winter_model::paint::{GutterSide, HideMarkup, MarkLook, WrapIndent};
use winter_model::settings_page::{ChoiceOption, SettingsField, SettingsPage};
use winter_terminal::session::share_ssh_connections;

use super::{
    App, FONT_SIZE_STEP, MAX_FONT_SIZE, MAX_OPACITY, MAX_PANE_BORDER, MAX_SCROLLBACK,
    MIN_FONT_SIZE, MIN_OPACITY, MIN_PANE_BORDER, MIN_SCROLLBACK, OPACITY_STEP, PANE_BORDER_STEP,
    SCROLLBACK_STEP,
};
use crate::window::editor::EditorKind;
use crate::window::notice::WindowNotice;

// ========================================================================
// Constants
// ========================================================================

/// The fewest and most letters typed before completion opens by itself.
const MIN_COMPLETION_CHARS: f32 = 1.0;
const MAX_COMPLETION_CHARS: f32 = 10.0;

/// The range and step the completion delay is set over, in milliseconds.
const MAX_COMPLETION_DELAY_MS: f32 = 2000.0;
const COMPLETION_DELAY_STEP_MS: f32 = 50.0;

/// How much one step of the popup input height's control moves it, in rows.
const POPUP_INPUT_STEP: f32 = 0.1;

/// The most minutes `tabs { bury-after }` takes on the page, and its step.
const MAX_BURY_AFTER_MINUTES: f32 = 240.0;
const BURY_AFTER_STEP_MINUTES: f32 = 5.0;

// ========================================================================
// App: settings page
// ========================================================================

impl App {
    /// Go to the window's Settings page, or open it beside the focused tab,
    /// dismissing any open menu first.
    pub(in crate::window) fn open_settings(&mut self) {
        self.close_menu();
        self.open_built_page(EditorKind::Settings);
        self.dirty = true;
    }
    /// Build the settings page from the live config: one row per editable setting,
    /// pre-filled with the current value.
    pub(in crate::window) fn build_settings_page(&self) -> SettingsPage {
        let theme_options = settings_theme_options();
        let theme_value = self.config.theme.as_value();
        let theme_index = theme_options
            .iter()
            .position(|o| o.value == theme_value)
            .unwrap_or(0);

        let menu_options = vec![
            ChoiceOption {
                label: "Modern".into(),
                value: "modern".into(),
            },
            ChoiceOption {
                label: "Classic".into(),
                value: "classic".into(),
            },
        ];
        let menu_index = match self.config.menu_style {
            MenuStyle::Modern => 0,
            MenuStyle::Classic => 1,
        };

        let status = &self.config.status_bar;
        let open = self.config.open;
        let mut fields = vec![
            SettingsField::choice("theme", "Theme", theme_options, theme_index)
                .in_section("Appearance")
                .with_note("Color palette for the terminal, the bars, and the menus. To add a custom one, run \"Theme: Create New\" from the command palette"),
            SettingsField::choice("menu_style", "Menu style", menu_options, menu_index)
                .with_note("Modern hamburger menu or a classic menubar"),
            {
                let side_options = vec![
                    ChoiceOption { label: "Left".into(), value: "left".into() },
                    ChoiceOption { label: "Right".into(), value: "right".into() },
                ];
                let idx = match self.config.gutter_side {
                    GutterSide::Left => 0,
                    GutterSide::Right => 1,
                };
                SettingsField::choice("gutter_side", "Gutter", side_options, idx)
                    .with_note("Edge of a listing's git states and marks")
            },
            SettingsField::toggle("terminal_gutter", "Terminal gutter", self.config.terminal_gutter)
                .with_note("A column of each command's exit status, from shell integration"),
            {
                let choices = [
                    (TerminalHeader::FullScreenAndAgents, "Full-screen programs and agents"),
                    (TerminalHeader::AgentsOnly, "Agents only"),
                    (TerminalHeader::Always, "Always"),
                    (TerminalHeader::Never, "Never"),
                ];
                let idx = choices
                    .iter()
                    .position(|(choice, _)| *choice == self.config.terminal_header)
                    .unwrap_or(0);
                let options = choices
                    .map(|(choice, label)| ChoiceOption {
                        label: label.into(),
                        value: choice.as_value().into(),
                    })
                    .to_vec();
                SettingsField::choice("terminal.show_header", "Show header", options, idx)
                    .with_note("A terminal's folder and git branch, across its top")
            },
            {
                let key_options = vec![
                    ChoiceOption { label: "Emacs".into(), value: "emacs".into() },
                    ChoiceOption { label: "Vim".into(), value: "vim".into() },
                ];
                let idx = match self.config.editor_insert_mode_keys {
                    InsertModeKeys::Emacs => 0,
                    InsertModeKeys::Vim => 1,
                };
                SettingsField::choice("editor_insert_mode_keys", "Insert mode shortcut keys", key_options, idx)
                    .with_note("Whose shortcut keys work while typing in the text editor: C-a and C-k, or C-o and C-n")
            },
            {
                let indent_options = vec![
                    ChoiceOption { label: "None".into(), value: "none".into() },
                    ChoiceOption { label: "Same as the line".into(), value: "same".into() },
                    ChoiceOption { label: "To the text (lists, headings, comments)".into(), value: "semantic".into() },
                ];
                let idx = match self.config.editor_wrap_indent {
                    WrapIndent::None => 0,
                    WrapIndent::Same => 1,
                    WrapIndent::Semantic => 2,
                };
                SettingsField::choice("editor_wrap_indent", "Wrapped line indent", indent_options, idx)
                    .with_note("Where the text editor starts the rows a long line wraps onto")
            },
            SettingsField::toggle("editor_wrap_words", "Wrap at words", self.config.editor_wrap_words)
                .with_note("Break a long line at the last word that fits, not mid-word"),
            SettingsField::toggle("editor_indent_guides", "Indentation guides", self.config.editor_indent_guides)
                .with_note("A faint line at each level of indentation"),
            look_field("editor_bracket_look", "Matching brackets", self.config.editor_bracket_look)
                .with_note("How the bracket at the cursor and its match are lit: outlined or filled"),
            look_field("editor_occurrence_look", "Word occurrences", self.config.editor_occurrence_look)
                .with_note("How the other uses of the word under the cursor are lit: outlined or filled"),
            SettingsField::toggle("editor_literal_search", "Literal search", self.config.editor_literal_search)
                .with_note("/ and ? in the text editor find the text as typed, not a regular expression"),
            SettingsField::toggle("editor_format_on_save", "Format on save", self.config.editor_format_on_save)
                .with_note("The language server formats the file before each save"),
            {
                let options = [HideMarkup::ExceptAtCursor, HideMarkup::Always, HideMarkup::Never];
                let idx = options
                    .iter()
                    .position(|hide| *hide == self.config.editor_hide_markup)
                    .unwrap_or_default();
                let options = options
                    .into_iter()
                    .map(|hide| ChoiceOption {
                        label: match hide {
                            HideMarkup::Always => "Always",
                            HideMarkup::ExceptAtCursor => "Except at the cursor",
                            HideMarkup::Never => "Never",
                        }
                        .into(),
                        value: hide.as_value().into(),
                    })
                    .collect();
                SettingsField::choice("editor_hide_markup", "Hide markup", options, idx)
                    .with_note("Markdown's and LaTeX's markup: the ** of **bold**, \\textbf{…}, and their kin")
            },
            SettingsField::number(
                "scroll_margin",
                "Scroll margin",
                self.config.scroll_margin as f32,
                0.0,
                MAX_SCROLL_MARGIN as f32,
                1.0,
                0,
            )
            .with_note("Rows an editor keeps above and below the cursor as it scrolls, held under half the pane"),
            SettingsField::toggle("line_crossing_char_motions", "Line-crossing char motions", self.config.line_crossing_char_motions)
                .with_note("h, l, the arrows, and ~ go on to the next line at a line's end, in the text editor and a terminal"),
            SettingsField::toggle("display_line_motions", "Display line motions", self.config.display_line_motions)
                .with_note("j and k move by the screen rows a wrapped line takes, in every editor"),
            SettingsField::toggle("status.enabled", "Show status bar", status.enabled)
                .in_section("Status bar"),
            SettingsField::toggle("status.show_mode", "Show mode indicator", status.show_mode),
            SettingsField::toggle(
                "status.progress_details",
                "Show what a running task last said",
                status.progress_details,
            ),
            SettingsField::toggle(
                "notifications.toasts",
                "Show warnings and errors as toasts",
                self.config.notifications.toasts,
            )
            .with_note("Cards in the top-right corner; off says them in the status bar"),
            SettingsField::number(
                "tabs.bury_after",
                "Bury hidden tool tabs after (minutes)",
                self.config
                    .tabs
                    .bury_after
                    .map_or(0.0, |after| after.as_secs_f32() / 60.0),
                0.0,
                MAX_BURY_AFTER_MINUTES,
                BURY_AFTER_STEP_MINUTES,
                0,
            )
            .with_note("Git, Dir, Diff, and Compile tabs out of sight; 0 never"),
            {
                let choices = [
                    (NewTabPlace::Smart, "Next, agents first"),
                    (NewTabPlace::Next, "Next to the tab shown"),
                    (NewTabPlace::End, "At the end"),
                ];
                let idx = choices
                    .iter()
                    .position(|(choice, _)| *choice == self.config.tabs.new_tab)
                    .unwrap_or(0);
                let options = choices
                    .map(|(choice, label)| ChoiceOption {
                        label: label.into(),
                        value: choice.as_value().into(),
                    })
                    .to_vec();
                SettingsField::choice("tabs.new_tab", "Open new tabs", options, idx)
                    .with_note("Agents first keeps the tabs running an agent at the front")
            },
            SettingsField::text(
                "font_family",
                "Font family",
                self.config.font_family.clone().unwrap_or_default(),
            )
            .in_section("Text")
            .with_note("Applied on restart"),
            SettingsField::number(
                "font_size",
                "Font size",
                self.config.font_size,
                MIN_FONT_SIZE,
                MAX_FONT_SIZE,
                FONT_SIZE_STEP,
                0,
            )
            .with_note("Applied on restart"),
            SettingsField::text(
                "font_weight",
                "Font weight",
                self.config.font_weight.clone().unwrap_or_default(),
            )
            .in_section("Text")
            .with_note("e.g. 300, light, normal. Applied on restart"),
            SettingsField::text(
                "font_weight_bold",
                "Bold font weight",
                self.config.font_weight_bold.clone().unwrap_or_default(),
            )
            .in_section("Text")
            .with_note("e.g. 500, bold, medium. Applied on restart"),
            SettingsField::text(
                "ui_font_family",
                "Interface font family",
                self.config.ui_font_family.clone().unwrap_or_default(),
            )
            .in_section("Text")
            .with_note("Pages, menus, and the bars; the desktop's interface font when empty"),
            SettingsField::number(
                "ui_font_size",
                "Interface font size",
                self.config.ui_font_size,
                MIN_FONT_SIZE,
                MAX_FONT_SIZE,
                FONT_SIZE_STEP,
                0,
            )
            .in_section("Text")
            .with_note("Pages, menus, and the bars"),
            SettingsField::toggle("ligatures", "Ligatures", self.config.ligatures)
                .in_section("Text")
                .with_note("Render -> and => as arrows. Off by default, so every glyph stays at its own cell"),
            SettingsField::number(
                "opacity",
                "Opacity",
                self.config.opacity,
                MIN_OPACITY,
                MAX_OPACITY,
                OPACITY_STEP,
                2,
            )
            .with_note("Applied on restart"),
            {
                let cursor_options = vec![
                    ChoiceOption { label: "Block".into(), value: "block".into() },
                    ChoiceOption { label: "Bar".into(), value: "bar".into() },
                    ChoiceOption { label: "Underline".into(), value: "underline".into() },
                ];
                let idx = ["block", "bar", "underline"]
                    .iter()
                    .position(|&v| v == cursor_shape_as_value(self.config.cursor.insert))
                    .unwrap_or(1);
                SettingsField::choice("cursor.insert", "Cursor (insert)", cursor_options, idx)
                    .in_section("Cursor")
            },
            {
                let cursor_options = vec![
                    ChoiceOption { label: "Block".into(), value: "block".into() },
                    ChoiceOption { label: "Bar".into(), value: "bar".into() },
                    ChoiceOption { label: "Underline".into(), value: "underline".into() },
                ];
                let idx = ["block", "bar", "underline"]
                    .iter()
                    .position(|&v| v == cursor_shape_as_value(self.config.cursor.normal))
                    .unwrap_or(0);
                SettingsField::choice("cursor.normal", "Cursor (normal)", cursor_options, idx)
            },
            {
                let cursor_options = vec![
                    ChoiceOption { label: "Block".into(), value: "block".into() },
                    ChoiceOption { label: "Bar".into(), value: "bar".into() },
                    ChoiceOption { label: "Underline".into(), value: "underline".into() },
                ];
                let idx = ["block", "bar", "underline"]
                    .iter()
                    .position(|&v| v == cursor_shape_as_value(self.config.cursor.visual))
                    .unwrap_or(0);
                SettingsField::choice("cursor.visual", "Cursor (visual)", cursor_options, idx)
            },
            SettingsField::toggle("cursor.blink", "Blink the cursor", self.config.cursor.blink)
                .in_section("Cursor"),
            SettingsField::toggle(
                "cursor.hide_in_inactive",
                "Hide cursor in inactive panes",
                self.config.cursor.hide_in_inactive,
            )
            .in_section("Cursor"),
            SettingsField::text(
                "shell",
                "Shell",
                self.config.active_shell().unwrap_or_default().to_string(),
            )
            .in_section("Terminal")
            .with_note("Shell for this OS. Saves to the per-OS key (shell-linux, shell-macos, shell-windows) in settings.darl"),
            SettingsField::number(
                "scrollback_lines",
                "Scrollback lines",
                self.config.scrollback_lines.unwrap_or(winter_emulator::MAX_SCROLLBACK) as f32,
                MIN_SCROLLBACK,
                MAX_SCROLLBACK,
                SCROLLBACK_STEP,
                0,
            )
            .with_note("Applied to new panes"),
            SettingsField::toggle("mux_terminals", "Keep terminals running", self.config.mux_terminals)
                .with_note("New terminals run in mux sessions, which outlive the window"),
            SettingsField::toggle("share_ssh_connections", "Share SSH connections", self.config.share_ssh_connections)
                .with_note("Winter reuses the login of ssh run in a new terminal; needs the shell integration"),
            SettingsField::toggle("rainbow_parens", "Rainbow Parentheses", self.config.rainbow_parens)
                .in_section("Terminal")
                .with_note("Depth-color matching bracket pairs and highlight unmatched closers"),
            SettingsField::toggle("sentence_highlight", "Sentence Highlight", self.config.sentence_highlight)
                .in_section("Terminal")
                .with_note("Alternating background tint per sentence for reading transcripts"),
            SettingsField::toggle("url_underline", "Underline URLs", self.config.url_underline)
                .in_section("Terminal")
                .with_note("Underline auto-detected and OSC 8 hyperlink URLs"),
            SettingsField::toggle(
                "terminal_sticky_command",
                "Sticky Command",
                self.config.terminal_sticky_command,
            )
            .in_section("Terminal")
            .with_note("Pin the command whose output is in view while its prompt is scrolled off"),
            SettingsField::toggle("wrap_indent", "Hanging Indent", self.config.wrap_indent)
                .in_section("Terminal")
                .with_note("Indent wrapped scrollback lines to match the line's indent, after a width change"),
            SettingsField::toggle("wrap_words", "Wrap Words", self.config.wrap_words)
                .in_section("Terminal")
                .with_note("Rewrap scrollback at word boundaries after a width change"),
            {
                let binding_options = vec![
                    ChoiceOption { label: "Emacs".into(), value: "emacs".into() },
                    ChoiceOption { label: "None".into(), value: "none".into() },
                ];
                let idx = match self.config.prompt_edit_bindings {
                    PromptEditBindings::Emacs => 0,
                    PromptEditBindings::None => 1,
                };
                SettingsField::choice(
                    "prompt_edit_bindings",
                    "Prompt-line bindings",
                    binding_options,
                    idx,
                )
                .in_section("Terminal")
                .with_note("Which line-editor chords Vim operators send to the shell. Choose None if your shell is in vi mode")
            },
            {
                let alt_options = vec![
                    ChoiceOption { label: "Left".into(), value: "left".into() },
                    ChoiceOption { label: "Right".into(), value: "right".into() },
                    ChoiceOption { label: "Both".into(), value: "both".into() },
                    ChoiceOption { label: "None".into(), value: "none".into() },
                ];
                let idx = match self.config.option_as_alt {
                    OptionAsAlt::Left => 0,
                    OptionAsAlt::Right => 1,
                    OptionAsAlt::Both => 2,
                    OptionAsAlt::None => 3,
                };
                SettingsField::choice("option_as_alt", "Option as Alt", alt_options, idx)
                    .in_section("Terminal")
                    .with_note("macOS: which Option keys are Alt for M- bindings rather than typing characters")
            },
            SettingsField::toggle(
                "palette_match_underline",
                "Palette match underline",
                self.config.palette_match_underline,
            )
            .in_section("Palette")
            .with_note("Underline fuzzy-matched characters in palette results"),
            SettingsField::toggle(
                "picker_word_at_point",
                "Start on the word under the cursor",
                self.config.picker_word_at_point,
            )
            .in_section("Palette")
            .with_note("A picker searching for text opens on it, selected so typing replaces it"),
            {
                let side_options = vec![
                    ChoiceOption { label: "Left".into(), value: "left".into() },
                    ChoiceOption { label: "Right".into(), value: "right".into() },
                ];
                let idx = if self.config.window_controls_side == ControlsSide::Left { 0 } else { 1 };
                SettingsField::choice("window_controls_side", "Window controls", side_options, idx)
                    .in_section("Window")
                    .with_note("Side for minimize/maximize/close buttons")
            },
            {
                let style_options = vec![
                    ChoiceOption { label: "Modern".into(), value: "modern".into() },
                    ChoiceOption { label: "System".into(), value: "system".into() },
                ];
                let idx = if self.config.title_bar_style == TitleBarStyle::Modern { 0 } else { 1 };
                SettingsField::choice("title_bar_style", "Title bar style", style_options, idx)
                    .with_note("Applied on restart")
            },
            SettingsField::text(
                "window_title_template",
                "Window title",
                self.config.window_title_template.clone(),
            )
            .in_section("Window")
            .with_note("Placeholders: {{ title }}, {{ app_name }}, {{ pane_title }}, {{ cwd }}. Empty resets"),
            SettingsField::toggle(
                "paste_on_right_click",
                "Paste on right-click",
                self.config.paste_on_right_click,
            )
            .in_section("Window")
            .with_note("Right-click pastes clipboard instead of opening the context menu"),
            SettingsField::toggle("dim_inactive", "Dim inactive panes", self.config.dim_inactive)
                .in_section("Window")
                .with_note("Blend unfocused panes toward the background"),
            SettingsField::number(
                "pane_border_width",
                "Pane divider width",
                self.config.pane_border_width,
                MIN_PANE_BORDER,
                MAX_PANE_BORDER,
                PANE_BORDER_STEP,
                0,
            )
            .in_section("Window")
            .with_note("Thickness of the line between split panes, in logical pixels"),
            {
                let show_options = vec![
                    ChoiceOption { label: "Auto".into(), value: "auto".into() },
                    ChoiceOption { label: "Always".into(), value: "always".into() },
                    ChoiceOption { label: "Never".into(), value: "never".into() },
                ];
                let idx = match self.config.scrollbar {
                    misty::ScrollbarShow::Auto => 0,
                    misty::ScrollbarShow::Always => 1,
                    misty::ScrollbarShow::Never => 2,
                };
                SettingsField::choice("scrollbar", "Scrollbars", show_options, idx)
                    .in_section("Window")
                    .with_note("Auto shows them while you scroll or point at them, then fades them out")
            },
            SettingsField::number(
                "popup_input_height",
                "Popup input height",
                self.config.popup_input_height,
                crate::render::POPUP_INPUT_HEIGHT_RANGE.0,
                crate::render::POPUP_INPUT_HEIGHT_RANGE.1,
                POPUP_INPUT_STEP,
                1,
            )
            .in_section("Window")
            .with_note("How tall the field typed into is in every popup, in rows of the font"),
            SettingsField::toggle(
                "restore_session",
                "Restore session on launch",
                self.config.restore_session,
            )
            .in_section("Window")
            .with_note("Reopen the previous tab and pane layout"),
            placement_field("open.git", "Git", open.git)
                .with_note("Its status and comparisons; what they open stays beside them"),
            placement_field("open.commit_message", "Commit message", open.commit_message)
                .with_note("The message git commit waits on, with what is staged"),
            placement_field("open.dir", "Directory listing", open.dir)
                .with_note("Dir, opened from a file or a terminal"),
            placement_field("open.agents", "New agent", open.agents)
                .with_note("The terminal Agent: New starts its agent in"),
            placement_field("open.todo", "Todo", open.todo)
                .with_note("Beside keeps the list in sight while its rows open files"),
            SettingsField::toggle(
                "compile.jump_to_error",
                "Open a failed build's first error",
                self.config.compile.jump_to_error,
            )
            .in_section("Compile")
            .with_note("In the file you are in, the way Emacs' auto-jump does"),
            SettingsField::text(
                "compile.latex_command",
                "LaTeX build command",
                self.config.compile.latex_command.clone(),
            )
            .in_section("Compile")
            .with_note("The document's root file name is added after it"),
            SettingsField::toggle(
                "compile.latex_on_save",
                "Build LaTeX on save",
                self.config.compile.latex_on_save,
            )
            .in_section("Compile")
            .with_note("Saving a .tex file rebuilds its document in the Compile tab"),
            SettingsField::toggle(
                "completion.auto",
                "Open completion while typing",
                self.config.completion.auto,
            )
            .in_section("Completion")
            .with_note("Without it, only C-SPC opens the popup"),
            SettingsField::number(
                "completion.delay_ms",
                "Pause before it opens (ms)",
                self.config.completion.delay.as_millis() as f32,
                0.0,
                MAX_COMPLETION_DELAY_MS,
                COMPLETION_DELAY_STEP_MS,
                0,
            )
            .in_section("Completion")
            .with_note("C-SPC opens it at once whatever this is"),
            SettingsField::number(
                "completion.min_chars",
                "Letters before it opens",
                self.config.completion.min_chars as f32,
                MIN_COMPLETION_CHARS,
                MAX_COMPLETION_CHARS,
                1.0,
                0,
            )
            .in_section("Completion")
            .with_note("Which back-ends each language asks is set under Completion back-ends"),
            SettingsField::text(
                "todo_keywords",
                "Todo keywords",
                self.config.todo_keywords.join(" "),
            )
            .in_section("Todo")
            .with_note("Separated by spaces; each found as a whole word in its own case"),
            SettingsField::toggle(
                "clipboard_read",
                "Allow clipboard reads (OSC 52)",
                self.config.clipboard_read,
            )
            .in_section("Security")
            .with_note("Off by default: the query is silent, so any program in the pane, including one behind ssh, could read what you last copied"),
        ];
        self.add_structured_setting_fields(&mut fields);
        fields.extend(self.extension_setting_fields());
        let page = SettingsPage::new(fields);
        match &self.workspace.active {
            Some(name) => {
                let overridden = self.workspace.settings.keys().cloned().collect();
                page.with_workspace(name.clone(), overridden)
            }
            None => page,
        }
    }
    /// Turn hiding markup's markers on and off (`always` unset: between
    /// visible and shown where the cursor is), or always hiding them on and
    /// off (`always`: between always and shown where the cursor is), and
    /// keep the choice.
    /// Show or hide every terminal's gutter, as its setting does.
    pub(in crate::window) fn toggle_terminal_gutter(&mut self) {
        let shown = !self.config.terminal_gutter;
        self.apply_settings_edit("terminal_gutter", if shown { "true" } else { "false" });
        self.notify(WindowNotice::TerminalGutter(shown));
    }

    /// Hides markup the way `hide` says, or shows it all where it already
    /// hides that way: each command names the mode it goes to, whatever the
    /// mode now.
    pub(in crate::window) fn toggle_hide_markup(&mut self, hide: HideMarkup) {
        let next = if self.config.editor_hide_markup == hide {
            HideMarkup::Never
        } else {
            hide
        };
        self.apply_settings_edit("editor_hide_markup", next.as_value());
        self.notify(WindowNotice::HideMarkup(next));
    }

    /// Apply one settings edit to the live config and persist it.
    pub(in crate::window) fn apply_settings_edit(&mut self, key: &str, value: &str) {
        if self.apply_setting(key, value) {
            self.save_settings();
        }
        self.dirty = true;
    }

    /// Write the live config to `settings.darl`, saying why where it cannot.
    pub(in crate::window) fn save_settings(&mut self) {
        // While settings.darl does not parse, what is in force is not what
        // the file says, and saving would write that over the user's own
        // file: the change applies, the file is left for them to fix.
        if self.runtime.config_watch.settings_rejected {
            self.notify(WindowNotice::SettingsNotSaved);
        } else if let Err(e) = self.config.save() {
            self.notify(WindowNotice::SettingsSaveFailed(e.to_string()));
        }
    }
    /// Apply one settings edit to the live config and perform any renderer or
    /// layout refresh it implies. Returns whether the config changed (and so
    /// should be persisted); an unparseable value leaves the config untouched.
    pub(in crate::window) fn apply_setting(&mut self, key: &str, value: &str) -> bool {
        use crate::config::ThemeSetting;
        if let Some(switch) = plain_switch(&mut self.config, key) {
            *switch = value == "true";
            self.dirty = true;
            return true;
        }
        match key {
            "share_ssh_connections" => {
                self.config.share_ssh_connections = value == "true";
                share_ssh_connections(self.config.share_ssh_connections);
            }
            "theme" => {
                self.config.theme = ThemeSetting::from_value(value);
                self.rebuild_theme();
            }
            "menu_style" => {
                self.config.menu_style = match value {
                    "classic" => MenuStyle::Classic,
                    _ => MenuStyle::Modern,
                };
                self.relayout_tabbar();
            }
            "font_family" => {
                let trimmed = value.trim();
                self.config.font_family = (!trimmed.is_empty()).then(|| trimmed.to_string());
            }
            "font_weight" => {
                let trimmed = value.trim();
                self.config.font_weight = (!trimmed.is_empty()).then(|| trimmed.to_string());
            }
            "font_weight_bold" => {
                let trimmed = value.trim();
                self.config.font_weight_bold = (!trimmed.is_empty()).then(|| trimmed.to_string());
            }
            "ui_font_family" => {
                let trimmed = value.trim();
                self.config.ui_font_family = (!trimmed.is_empty()).then(|| trimmed.to_string());
                self.apply_ui_font();
            }
            "ui_font_size" => match value.trim().parse::<f32>() {
                Ok(size) => {
                    self.config.ui_font_size = crate::render::clamp_font_size(size);
                    self.apply_ui_font();
                }
                Err(_) => return false,
            },
            // Held to what the renderer can draw before it is saved: a zero
            // or negative size written to settings.darl would stop every launch.
            "font_size" => match value.parse::<f32>() {
                Ok(size) => {
                    // A size chosen here is the setting, and ends any zoom.
                    self.config.font_size = crate::render::clamp_font_size(size);
                    self.reset_font_size();
                }
                Err(_) => return false,
            },
            "opacity" => match value.parse::<f32>() {
                Ok(opacity) => {
                    self.config.opacity = opacity.clamp(0.1, 1.0);
                    self.sync_translucency();
                    self.dirty = true;
                }
                Err(_) => return false,
            },
            "status.enabled" => {
                self.config.status_bar.enabled = value == "true";
                self.relayout_tabbar();
            }
            "compile.latex_command" => {
                let trimmed = value.trim();
                self.config.compile.latex_command = match trimmed.is_empty() {
                    true => crate::config::CompileConfig::default().latex_command,
                    false => trimmed.to_string(),
                };
            }
            "todo_keywords" => {
                self.config.todo_keywords =
                    crate::config::todo_keywords_from_names(vec![value.to_string()]);
            }
            "open.agents" | "open.commit_message" | "open.dir" | "open.git" | "open.todo" => {
                let Some(placement) = Placement::from_value(value) else {
                    return false;
                };
                let open = &mut self.config.open;
                let slot = match key {
                    "open.agents" => &mut open.agents,
                    "open.commit_message" => &mut open.commit_message,
                    "open.dir" => &mut open.dir,
                    "open.git" => &mut open.git,
                    _ => &mut open.todo,
                };
                *slot = placement;
            }
            "completion.delay_ms" => match value.parse::<f32>() {
                Ok(ms) => {
                    let ms = ms.clamp(0.0, MAX_COMPLETION_DELAY_MS) as u64;
                    self.config.completion.delay = std::time::Duration::from_millis(ms);
                }
                Err(_) => return false,
            },
            "completion.min_chars" => match value.parse::<f32>() {
                Ok(chars) => {
                    self.config.completion.min_chars =
                        chars.clamp(MIN_COMPLETION_CHARS, MAX_COMPLETION_CHARS) as usize;
                }
                Err(_) => return false,
            },
            "tabs.new_tab" => {
                let Some(place) = NewTabPlace::from_value(value) else {
                    return false;
                };
                self.config.tabs.new_tab = place;
            }
            "tabs.bury_after" => match value.parse::<f32>() {
                Ok(minutes) if minutes >= 0.0 => {
                    let secs = (minutes.round() as u64) * 60;
                    self.config.tabs.bury_after =
                        (secs > 0).then(|| std::time::Duration::from_secs(secs));
                }
                _ => return false,
            },
            "cursor.insert" => {
                self.config.cursor.insert = cursor_shape_from_value(value);
                self.dirty = true;
            }
            "cursor.normal" => {
                self.config.cursor.normal = cursor_shape_from_value(value);
                self.dirty = true;
            }
            "cursor.visual" => {
                self.config.cursor.visual = cursor_shape_from_value(value);
                self.dirty = true;
            }
            "shell" => {
                let trimmed = value.trim();
                let val = (!trimmed.is_empty()).then(|| trimmed.to_string());
                // Clear the generic `shell` so `to_darl` doesn't emit both the
                // generic and the OS-specific key (which would be redundant).
                self.config.shell = None;
                #[cfg(target_os = "windows")]
                {
                    self.config.shell_windows = val;
                }
                #[cfg(target_os = "macos")]
                {
                    self.config.shell_macos = val;
                }
                #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
                {
                    self.config.shell_linux = val;
                }
            }
            "scroll_margin" => match value.parse::<f32>() {
                Ok(n) if n >= 0.0 => {
                    self.config.scroll_margin = (n as usize).min(MAX_SCROLL_MARGIN);
                    self.dirty = true;
                }
                _ => return false,
            },
            "scrollback_lines" => match value.parse::<f32>() {
                Ok(n) if n >= 1.0 => {
                    self.config.scrollback_lines = Some(n as usize);
                }
                _ => return false,
            },
            "cursor.blink" => {
                self.config.cursor.blink = value == "true";
                if !self.config.cursor.blink {
                    self.blink.phase = true;
                }
                self.dirty = true;
            }
            "ligatures" => {
                self.config.ligatures = value == "true";
                if let Some(r) = &mut self.renderer {
                    r.set_ligatures(self.config.ligatures);
                }
                self.dirty = true;
            }
            "rainbow_parens" => {
                self.config.rainbow_parens = value == "true";
                self.overrides.rainbow_parens = None;
                self.dirty = true;
            }
            "sentence_highlight" => {
                self.config.sentence_highlight = value == "true";
                self.overrides.sentence_highlight = None;
                self.dirty = true;
            }
            "gutter_side" => {
                self.config.gutter_side = GutterSide::from_value(value);
                self.dirty = true;
            }
            "terminal.show_header" => {
                let Some(choice) = TerminalHeader::from_value(value) else {
                    return false;
                };
                self.config.terminal_header = choice;
                // A header comes or goes, so terminals' heights may.
                self.resize_all_panes();
                self.dirty = true;
            }
            "terminal_gutter" => {
                self.config.terminal_gutter = value == "true";
                // The column comes or goes, so every terminal's width does.
                self.resize_all_panes();
                self.dirty = true;
            }
            "editor_hide_markup" => {
                self.config.editor_hide_markup = HideMarkup::from_value(value);
            }
            "editor_insert_mode_keys" => {
                self.config.editor_insert_mode_keys = InsertModeKeys::from_value(value);
            }
            "editor_wrap_indent" => {
                self.config.editor_wrap_indent = WrapIndent::from_value(value);
                self.dirty = true;
            }
            "editor_bracket_look" => {
                self.config.editor_bracket_look = MarkLook::from_value(value);
                self.dirty = true;
            }
            "editor_occurrence_look" => {
                self.config.editor_occurrence_look = MarkLook::from_value(value);
                self.dirty = true;
            }
            "window_controls_side" => {
                self.config.window_controls_side = match value {
                    "left" => ControlsSide::Left,
                    _ => ControlsSide::Right,
                };
                self.relayout_tabbar();
            }
            "title_bar_style" => {
                self.config.title_bar_style = TitleBarStyle::from_value(value);
            }
            "window_title_template" => {
                let trimmed = value.trim();
                self.config.window_title_template = if trimmed.is_empty() {
                    Config::default().window_title_template
                } else {
                    trimmed.to_string()
                };
                self.update_window_title();
            }
            "popup_input_height" => match value.parse::<f32>() {
                Ok(rows) => {
                    let (least, most) = crate::render::POPUP_INPUT_HEIGHT_RANGE;
                    self.config.popup_input_height = rows.clamp(least, most);
                    if let Some(renderer) = &mut self.renderer {
                        renderer.set_popup_input_height(self.config.popup_input_height);
                    }
                    self.dirty = true;
                }
                Err(_) => return false,
            },
            "pane_border_width" => match value.parse::<f32>() {
                Ok(width) => {
                    self.config.pane_border_width = width.clamp(MIN_PANE_BORDER, MAX_PANE_BORDER);
                    self.dirty = true;
                }
                Err(_) => return false,
            },
            "prompt_edit_bindings" => {
                self.config.prompt_edit_bindings = PromptEditBindings::from_value(value);
            }
            "option_as_alt" => {
                self.config.option_as_alt = OptionAsAlt::from_value(value);
                self.apply_option_as_alt();
            }
            "scrollbar" => {
                self.config.scrollbar = crate::config::scrollbar_from_value(value);
                let show = self.config.scrollbar;
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_scrollbar_show(show);
                }
                self.dirty = true;
            }
            other => {
                return match self.apply_structured_setting(other, value) {
                    Some(applied) => applied,
                    None => self.apply_extension_setting(other, value),
                };
            }
        }
        true
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The on/off setting the row `key` edits, where changing it asks for no more
/// than a new frame; `None` for any other row.
fn plain_switch<'a>(config: &'a mut Config, key: &str) -> Option<&'a mut bool> {
    Some(match key {
        "clipboard_read" => &mut config.clipboard_read,
        "compile.jump_to_error" => &mut config.compile.jump_to_error,
        "compile.latex_on_save" => &mut config.compile.latex_on_save,
        "completion.auto" => &mut config.completion.auto,
        "cursor.hide_in_inactive" => &mut config.cursor.hide_in_inactive,
        "dim_inactive" => &mut config.dim_inactive,
        "display_line_motions" => &mut config.display_line_motions,
        "editor_format_on_save" => &mut config.editor_format_on_save,
        "editor_indent_guides" => &mut config.editor_indent_guides,
        "editor_literal_search" => &mut config.editor_literal_search,
        "editor_wrap_words" => &mut config.editor_wrap_words,
        "line_crossing_char_motions" => &mut config.line_crossing_char_motions,
        "mux_terminals" => &mut config.mux_terminals,
        "notifications.toasts" => &mut config.notifications.toasts,
        "palette_match_underline" => &mut config.palette_match_underline,
        "paste_on_right_click" => &mut config.paste_on_right_click,
        "picker_word_at_point" => &mut config.picker_word_at_point,
        "restore_session" => &mut config.restore_session,
        "status.progress_details" => &mut config.status_bar.progress_details,
        "status.show_mode" => &mut config.status_bar.show_mode,
        "terminal_sticky_command" => &mut config.terminal_sticky_command,
        "url_underline" => &mut config.url_underline,
        "wrap_indent" => &mut config.wrap_indent,
        "wrap_words" => &mut config.wrap_words,
        _ => return None,
    })
}

/// A row choosing where a tool read beside the work opens its tabs, in the
/// Open section.
fn placement_field(key: &str, label: &str, placement: Placement) -> SettingsField {
    let options = [Placement::Here, Placement::Beside]
        .map(|choice| ChoiceOption {
            label: match choice {
                Placement::Here => "Here",
                Placement::Beside => "Beside",
            }
            .into(),
            value: choice.as_value().into(),
        })
        .to_vec();
    let index = usize::from(placement == Placement::Beside);
    SettingsField::choice(key, label, options, index).in_section("Open")
}

/// A row choosing how the text editor draws lit text: outlined or filled.
fn look_field(key: &str, label: &str, look: MarkLook) -> SettingsField {
    let options = [MarkLook::Border, MarkLook::Background]
        .map(|choice| ChoiceOption {
            label: match choice {
                MarkLook::Background => "Background",
                MarkLook::Border => "Border",
            }
            .into(),
            value: choice.as_value().into(),
        })
        .to_vec();
    let index = usize::from(look == MarkLook::Background);
    SettingsField::choice(key, label, options, index)
}

/// The theme dropdown choices for the settings page: the three built-ins, then
/// each `themes/*.darl` file by name. Mirrors the values [`ThemeSetting`](crate::config::ThemeSetting) accepts.
fn settings_theme_options() -> Vec<ChoiceOption> {
    let mut options = vec![
        ChoiceOption {
            label: "Dark".into(),
            value: "dark".into(),
        },
        ChoiceOption {
            label: "Light".into(),
            value: "light".into(),
        },
        ChoiceOption {
            label: "Auto (follow system)".into(),
            value: "auto".into(),
        },
    ];
    for name in crate::config::available_themes() {
        options.push(ChoiceOption {
            label: name.clone(),
            value: name,
        });
    }
    options
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use winter_model::settings_page::Control;

    /// Settings no single row can stand for, and why.
    const NOT_ROWS: [&str; 16] = [
        // A whole color table needs an editor of its own, not a row.
        "colors",
        // Chords live in their own file, and the keys editor lists them.
        "keybindings",
        // Written through the one `shell` row, which saves the key for this OS.
        "shell_linux",
        "shell_macos",
        "shell_windows",
        // Nested blocks, checked field by field below.
        "compile",
        "completion",
        "open",
        "tabs",
        "terminal",
        // Lists of languages, agents, and commands, which no row edits.
        "agents",
        // Enabled and disabled on the Extensions page, applied at a reload.
        "extensions",
        "lsp",
        "cursor",
        "notifications",
        "status_bar",
    ];

    /// Rows whose key differs from the setting they write.
    const RENAMED: [(&str, &str); 2] = [("font", "font_family"), ("ui_font", "ui_font_family")];

    /// The fields of one schema struct, read from the schema's own source so the
    /// list cannot fall behind it.
    fn schema_fields(name: &str) -> Vec<String> {
        let schema = include_str!("../../config/schema.rs");
        let start = schema
            .find(&format!("struct {name} {{"))
            .unwrap_or_else(|| panic!("the schema declares {name}"));
        schema[start..]
            .lines()
            .skip(1)
            .take_while(|line| !line.starts_with('}'))
            .filter_map(|line| line.trim().strip_prefix("pub(crate) "))
            .filter_map(|field| field.split(':').next())
            .map(str::to_string)
            .collect()
    }

    /// Every key the settings page can write.
    fn row_keys() -> Vec<String> {
        App::new()
            .build_settings_page()
            .fields
            .into_iter()
            .map(|field| field.key)
            .collect()
    }

    #[test]
    fn test_every_setting_has_a_row_on_the_settings_page() {
        // A setting the file accepts and the page omits is one only a user who
        // reads the sample config ever finds. The keys come from the schema
        // rather than a list here, because a list is what fell behind before.
        let keys = row_keys();
        let missing: Vec<String> = schema_fields("SettingsFile")
            .into_iter()
            .filter(|field| !NOT_ROWS.contains(&field.as_str()))
            .map(|field| {
                RENAMED
                    .iter()
                    .find(|(setting, _)| *setting == field)
                    .map_or(field.clone(), |(_, row)| (*row).to_string())
            })
            .filter(|row| !keys.contains(row))
            .collect();
        assert!(missing.is_empty(), "no settings row writes: {missing:?}");
    }

    #[test]
    fn test_every_setting_in_a_nested_block_has_a_row_too() {
        // Cursor and notification rows are named for their fields. The status bar's
        // are named `status.enabled` and `status.show_mode`, so that block is
        // checked by name instead of read from the schema.
        let keys = row_keys();
        for (block, prefix) in [
            ("CursorBlock", "cursor."),
            ("NotificationsBlock", "notifications."),
            ("CompileBlock", "compile."),
            ("OpenBlock", "open."),
            ("TabsBlock", "tabs."),
            ("TerminalBlock", "terminal."),
        ] {
            for field in schema_fields(block) {
                let row = format!("{prefix}{field}");
                assert!(keys.contains(&row), "no settings row writes: {row}");
            }
        }
        // A language's back-end list has no row: it is set in the file.
        for row in [
            "status.enabled",
            "status.show_mode",
            "status.progress_details",
            "completion.auto",
            "completion.min_chars",
        ] {
            assert!(
                keys.contains(&row.to_string()),
                "no settings row writes: {row}"
            );
        }
    }

    /// What a row currently holds, in the form the config file writes.
    fn row_value(field: &SettingsField) -> String {
        match &field.control {
            Control::Choice(choice) => choice
                .options
                .get(choice.index)
                .map(|option| option.value.clone())
                .unwrap_or_default(),
            Control::Number(number) => format!("{:.*}", number.decimals, number.value),
            Control::Text(text) => text.value.clone(),
            Control::Toggle(toggle) => toggle.on.to_string(),
        }
    }

    #[test]
    fn test_each_section_heading_is_declared_once() {
        // The page opens a heading whenever a row's section differs from the row
        // above it, so a row filed under a section its neighbours have left
        // behind prints that heading a second time.
        let mut seen: Vec<String> = Vec::new();
        let mut current = String::new();
        for field in App::new().build_settings_page().fields {
            let Some(section) = field.section else {
                continue;
            };
            if section == current {
                continue;
            }
            assert!(
                !seen.contains(&section),
                "the {section} heading is printed more than once"
            );
            seen.push(section.clone());
            current = section;
        }
    }

    #[test]
    fn test_every_row_on_the_page_is_applied_somewhere() {
        // A row whose key no arm answers to is a control that looks editable and
        // changes nothing when you edit it. Each row is handed back the value it
        // already holds, so the check is an edit that changes nothing.
        let mut app = App::new();
        let rows = app.build_settings_page().fields;
        let unhandled: Vec<String> = rows
            .iter()
            .filter(|field| !app.apply_setting(&field.key, &row_value(field)))
            .map(|field| field.key.clone())
            .collect();
        assert!(unhandled.is_empty(), "nothing applies: {unhandled:?}");
    }

    #[test]
    fn test_each_switch_on_the_page_changes_its_own_row_and_no_other() {
        let mut app = App::new();
        let values = |app: &App| -> Vec<(String, String)> {
            let rows = app.build_settings_page().fields;
            rows.iter()
                .map(|row| (row.key.clone(), row_value(row)))
                .collect()
        };
        let switches: Vec<(String, bool)> = app
            .build_settings_page()
            .fields
            .into_iter()
            .filter_map(|row| match row.control {
                Control::Toggle(toggle) => Some((row.key, toggle.on)),
                _ => None,
            })
            .collect();
        for (key, on) in switches {
            let mut expected = values(&app);
            for (row, value) in &mut expected {
                if *row == key {
                    *value = (!on).to_string();
                }
            }
            assert!(app.apply_setting(&key, &(!on).to_string()), "{key}");
            assert_eq!(values(&app), expected, "after turning {key} over");
        }
    }

    #[test]
    fn test_an_edit_applies_but_is_not_saved_over_a_settings_file_that_does_not_parse() {
        // Saving here would write the in-force settings (defaults, after the
        // file failed) over the user's own file, typo and all.
        let mut app = App::new();
        app.runtime.config_watch.settings_rejected = true;
        app.apply_settings_edit("font_size", "20");
        assert_eq!(app.config.font_size, 20.0, "applied");
        let said = winter_model::editor::Notice::from(WindowNotice::SettingsNotSaved).text;
        assert_eq!(
            app.parts.notice_text(),
            Some(said.as_str()),
            "and said so, not saved"
        );
    }

    #[test]
    fn test_each_hide_markup_command_goes_to_its_mode_or_shows_all_from_it() {
        let mut app = App::new();
        // Applied, never saved: no settings file is written over.
        app.runtime.config_watch.settings_rejected = true;
        let mut press = |hide| {
            app.toggle_hide_markup(hide);
            app.config.editor_hide_markup
        };
        assert_eq!(
            press(HideMarkup::Always),
            HideMarkup::Always,
            "from the default"
        );
        assert_eq!(
            press(HideMarkup::ExceptAtCursor),
            HideMarkup::ExceptAtCursor,
            "straight across"
        );
        assert_eq!(
            press(HideMarkup::ExceptAtCursor),
            HideMarkup::Never,
            "again shows all"
        );
        assert_eq!(press(HideMarkup::Always), HideMarkup::Always, "from shown");
        assert_eq!(press(HideMarkup::Always), HideMarkup::Never);
    }
}
