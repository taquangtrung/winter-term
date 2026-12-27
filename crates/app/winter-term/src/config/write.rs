//! Writing a [`Config`] back as `settings.darl` text, which reads back as
//! the same settings.

use super::MenuStyle;

use super::Config;
use super::agents::write_agents;
use super::read::SECS_PER_MINUTE;
use super::read::SETTINGS_FILE;
use super::schema::{
    controls_side_as_value, cursor_shape_as_value, darl_bool, darl_key, darl_string,
};
use super::servers::write_servers;
use crate::paths::config_dir;

// ========================================================================
// Config
// ========================================================================

impl Config {
    /// Serialize the appearance/behavior settings as `settings.darl` text. The
    /// output round-trips through [`Self::parse`]. Keybindings live in a separate
    /// `keybindings.darl` and are intentionally not written here.
    pub fn to_darl(&self) -> String {
        let menu_style = match self.menu_style {
            MenuStyle::Classic => "classic",
            MenuStyle::Modern => "modern",
        };

        let mut out = String::new();
        out.push_str(&format!("theme = {}\n", darl_string(self.theme.as_value())));
        out.push_str(&format!("scroll-margin = {}\n", self.scroll_margin));
        out.push_str(&format!(
            "line-crossing-char-motions = {}\ndisplay-line-motions = {}\n",
            darl_bool(self.line_crossing_char_motions),
            darl_bool(self.display_line_motions)
        ));
        if let Some(n) = self.scrollback_lines {
            out.push_str(&format!("scrollback-lines = {n}\n"));
        }
        out.push_str(&format!(
            "mux-terminals = {}\n",
            darl_bool(self.mux_terminals)
        ));
        out.push_str(&format!(
            "share-ssh-connections = {}\n",
            darl_bool(self.share_ssh_connections)
        ));
        if let Some(shell) = &self.shell {
            out.push_str(&format!("shell = {}\n", darl_string(shell)));
        }
        if let Some(shell) = &self.shell_windows {
            out.push_str(&format!("shell-windows = {}\n", darl_string(shell)));
        }
        if let Some(shell) = &self.shell_linux {
            out.push_str(&format!("shell-linux = {}\n", darl_string(shell)));
        }
        if let Some(shell) = &self.shell_macos {
            out.push_str(&format!("shell-macos = {}\n", darl_string(shell)));
        }
        if let Some(font) = &self.font_family {
            out.push_str(&format!("font = {}\n", darl_string(font)));
        }
        out.push_str(&format!("font-size = {}\n", self.font_size));
        if let Some(font_weight) = &self.font_weight {
            out.push_str(&format!("font-weight = {}\n", darl_string(font_weight)));
        }
        if let Some(bold_weight) = &self.font_weight_bold {
            out.push_str(&format!(
                "font-weight-bold = {}\n",
                darl_string(bold_weight)
            ));
        }
        if let Some(font) = &self.ui_font_family {
            out.push_str(&format!("ui-font = {}\n", darl_string(font)));
        }
        out.push_str(&format!("ui-font-size = {}\n", self.ui_font_size));
        out.push_str(&format!("opacity = {}\n", self.opacity));
        out.push_str(&format!(
            "option-as-alt = {}\n",
            darl_string(self.option_as_alt.as_value())
        ));
        out.push_str(&format!(
            "scrollbar = {}\n",
            darl_string(super::scrollbar_value(self.scrollbar))
        ));
        out.push_str(&format!("menu-style = {}\n", darl_string(menu_style)));
        out.push_str(&format!(
            "palette-match-underline = {}\n",
            darl_bool(self.palette_match_underline)
        ));
        out.push_str(&format!("pane-border-width = {}\n", self.pane_border_width));
        out.push_str(&format!(
            "picker-word-at-point = {}\n",
            darl_bool(self.picker_word_at_point)
        ));
        out.push_str(&format!(
            "popup-input-height = {}\n",
            self.popup_input_height
        ));
        out.push_str(&format!("ligatures = {}\n", darl_bool(self.ligatures)));
        out.push_str(&format!(
            "clipboard-read = {}\n",
            darl_bool(self.clipboard_read)
        ));
        out.push_str(&format!(
            "paste-on-right-click = {}\n",
            darl_bool(self.paste_on_right_click)
        ));
        out.push_str(&format!(
            "prompt-edit-bindings = {}\n",
            darl_string(self.prompt_edit_bindings.as_value())
        ));
        out.push_str(&format!(
            "rainbow-parens = {}\n",
            darl_bool(self.rainbow_parens)
        ));
        out.push_str(&format!(
            "sentence-highlight = {}\n",
            darl_bool(self.sentence_highlight)
        ));
        out.push_str(&format!(
            "terminal-sticky-command = {}\n",
            darl_bool(self.terminal_sticky_command)
        ));
        out.push_str(&format!(
            "url-underline = {}\n",
            darl_bool(self.url_underline)
        ));
        out.push_str(&format!("wrap-indent = {}\n", darl_bool(self.wrap_indent)));
        out.push_str(&format!("wrap-words = {}\n", darl_bool(self.wrap_words)));
        out.push_str(&format!(
            "dim-inactive = {}\n",
            darl_bool(self.dim_inactive)
        ));
        if !self.extensions.is_empty() {
            out.push_str("extensions {\n");
            for (id, enabled) in &self.extensions {
                out.push_str(&format!("  {} = {}\n", darl_key(id), darl_bool(*enabled)));
            }
            out.push_str("}\n");
        }
        out.push_str(&format!(
            "restore-session = {}\n",
            darl_bool(self.restore_session)
        ));
        out.push_str(&format!(
            "title-bar-style = {}\n",
            darl_string(self.title_bar_style.as_value())
        ));
        out.push_str(&format!(
            "gutter-side = {}\nterminal-gutter = {}\neditor-indent-guides = {}\neditor-insert-mode-keys = {}\neditor-literal-search = {}\neditor-wrap-indent = {}\neditor-wrap-words = {}\neditor-hide-markup = {}\n",
            darl_string(self.gutter_side.as_value()),
            darl_bool(self.terminal_gutter),
            darl_bool(self.editor_indent_guides),
            darl_string(self.editor_insert_mode_keys.as_value()),
            darl_bool(self.editor_literal_search),
            darl_string(self.editor_wrap_indent.as_value()),
            darl_bool(self.editor_wrap_words),
            darl_string(self.editor_hide_markup.as_value())
        ));
        out.push_str(&format!(
            "editor-bracket-look = {}\n",
            darl_string(self.editor_bracket_look.as_value())
        ));
        out.push_str(&format!(
            "editor-occurrence-look = {}\n",
            darl_string(self.editor_occurrence_look.as_value())
        ));
        out.push_str(&format!(
            "editor-format-on-save = {}\n",
            darl_bool(self.editor_format_on_save)
        ));
        out.push_str(&format!(
            "window-controls-side = {}\n",
            darl_string(controls_side_as_value(self.window_controls_side))
        ));
        out.push_str(&format!(
            "window-title-template = {}\n",
            darl_string(&self.window_title_template)
        ));
        let keywords: Vec<String> = self
            .todo_keywords
            .iter()
            .map(|word| darl_string(word))
            .collect();
        out.push_str(&format!("todo-keywords = [{}]\n", keywords.join(", ")));
        out.push_str(&self.cursor_darl());
        out.push_str(&self.status_bar_darl());
        out.push_str(&self.notifications_darl());
        out.push_str(&self.tabs_darl());
        out.push_str(&self.open_darl());
        out.push_str(&format!(
            "terminal {{\n  show-header = {}\n}}\n",
            darl_string(self.terminal_header.as_value())
        ));
        out.push_str(&self.compile_darl());
        out.push_str(&self.completion_darl());
        out.push_str(&self.lsp_darl());
        out.push_str(&write_agents(
            self.agents.stop_on_quit,
            self.agents.worktrees.as_deref(),
            &self.agents.written,
        ));
        out.push_str(&self.extension_settings.to_darl());
        if let Some(colors) = self.colors.to_darl() {
            out.push_str(&colors);
        }
        out
    }

    /// Write [`Self::to_darl`] to `settings.darl`, creating the config directory if
    /// needed. Keybindings are left untouched.
    pub fn save(&self) -> std::io::Result<()> {
        winter_base::persist::write_atomic(&config_dir().join(SETTINGS_FILE), self.to_darl())
    }

    /// The `cursor` block, always emitted so every per-mode shape round-trips.
    fn cursor_darl(&self) -> String {
        let c = &self.cursor;
        let mut out = String::from("cursor {\n");
        out.push_str(&format!("  blink = {}\n", darl_bool(c.blink)));
        out.push_str(&format!(
            "  insert = {}\n",
            darl_string(cursor_shape_as_value(c.insert))
        ));
        out.push_str(&format!(
            "  normal = {}\n",
            darl_string(cursor_shape_as_value(c.normal))
        ));
        out.push_str(&format!(
            "  visual = {}\n",
            darl_string(cursor_shape_as_value(c.visual))
        ));
        out.push_str(&format!(
            "  hide-in-inactive = {}\n",
            darl_bool(c.hide_in_inactive)
        ));
        out.push_str("}\n");
        out
    }

    /// The `notifications` block, always emitted so every flag round-trips.
    fn notifications_darl(&self) -> String {
        format!(
            "notifications {{\n  toasts = {}\n}}\n",
            darl_bool(self.notifications.toasts)
        )
    }

    /// The `tabs` block: its bury-after in minutes, 0 for never burying a
    /// tab, and where a new tab goes.
    fn tabs_darl(&self) -> String {
        let minutes = self
            .tabs
            .bury_after
            .map_or(0, |after| after.as_secs() / SECS_PER_MINUTE);
        format!(
            "tabs {{\n  bury-after = {minutes}\n  new-tab = {}\n}}\n",
            darl_string(self.tabs.new_tab.as_value())
        )
    }

    /// The `open` block, always emitted so every placement round-trips.
    fn open_darl(&self) -> String {
        let open = &self.open;
        let mut out = String::from("open {\n");
        for (name, placement) in [
            ("agents", open.agents),
            ("commit-message", open.commit_message),
            ("dir", open.dir),
            ("git", open.git),
            ("todo", open.todo),
        ] {
            out.push_str(&format!(
                "  {name} = {}\n",
                darl_string(placement.as_value())
            ));
        }
        out.push_str("}\n");
        out
    }

    /// The `completion` block, always emitted so every setting round-trips.
    fn completion_darl(&self) -> String {
        let mut out = format!(
            "completion {{\n  auto = {}\n  delay-ms = {}\n  min-chars = {}\n",
            darl_bool(self.completion.auto),
            self.completion.delay.as_millis(),
            self.completion.min_chars
        );
        if !self.completion.backends.is_empty() {
            out.push_str("    backends {\n");
            for (language, names) in &self.completion.backends {
                let names: Vec<String> = names.iter().map(|name| darl_string(name)).collect();
                out.push_str(&format!(
                    "    {} = [{}]\n",
                    darl_key(language),
                    names.join(", ")
                ));
            }
            out.push_str("    }\n");
        }
        out.push_str("}\n");
        out
    }

    /// The `lsp` block, always emitted so every setting round-trips.
    fn lsp_darl(&self) -> String {
        let names = |names: &[String]| -> String {
            names
                .iter()
                .map(|name| darl_string(name))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut out = String::from("lsp {\n");
        if !self.lsp.auto_start.is_empty() {
            out.push_str(&format!(
                "  auto-start = [{}]\n",
                names(&self.lsp.auto_start)
            ));
        }
        out.push_str(&write_servers(&self.lsp.written));
        out.push_str("}\n");
        out
    }

    /// The `compile` block, always emitted so every setting round-trips.
    fn compile_darl(&self) -> String {
        format!(
            "compile {{\n  jump-to-error = {}\n  latex-command = {}\n  latex-on-save = {}\n}}\n",
            darl_bool(self.compile.jump_to_error),
            darl_string(&self.compile.latex_command),
            darl_bool(self.compile.latex_on_save)
        )
    }

    /// The `status-bar` block, always emitted so every flag round-trips.
    fn status_bar_darl(&self) -> String {
        let sb = &self.status_bar;
        let mut out = String::from("status-bar {\n");
        out.push_str(&format!("  show = {}\n", darl_bool(sb.enabled)));
        out.push_str(&format!("  show-mode = {}\n", darl_bool(sb.show_mode)));
        out.push_str(&format!(
            "  progress-details = {}\n",
            darl_bool(sb.progress_details)
        ));
        // Left out when unset: an empty list is the same as none.
        if !sb.priority.is_empty() {
            let segments: Vec<String> = sb
                .priority
                .iter()
                .map(|segment| darl_string(segment.name()))
                .collect();
            out.push_str(&format!("  priority = [{}]\n", segments.join(", ")));
        }
        out.push_str("}\n");
        out
    }
}
