//! Writing a [`Config`] back as `settings.tdl` text, which reads back as
//! the same settings.

use crate::render::MenuStyle;

use super::Config;
use super::agents::write_agents;
use super::config_dir;
use super::read::SECS_PER_MINUTE;
use super::read::SETTINGS_FILE;
use super::schema::{controls_side_as_value, cursor_shape_as_value, tdl_bool, tdl_key, tdl_string};
use super::servers::write_servers;

// ========================================================================
// Config
// ========================================================================

impl Config {
    /// Serialize the appearance/behavior settings as `settings.tdl` text. The
    /// output round-trips through [`Self::parse`]. Keybindings live in a separate
    /// `keybindings.tdl` and are intentionally not written here.
    pub fn to_tdl(&self) -> String {
        let menu_style = match self.menu_style {
            MenuStyle::Classic => "classic",
            MenuStyle::Modern => "modern",
        };

        let mut out = String::new();
        out.push_str(&format!("theme: {}\n", tdl_string(self.theme.as_value())));
        out.push_str(&format!("scroll-margin: {}\n", self.scroll_margin));
        out.push_str(&format!(
            "line-crossing-char-motions: {}\ndisplay-line-motions: {}\n",
            tdl_bool(self.line_crossing_char_motions),
            tdl_bool(self.display_line_motions)
        ));
        if let Some(n) = self.scrollback_lines {
            out.push_str(&format!("scrollback-lines: {n}\n"));
        }
        out.push_str(&format!(
            "mux-terminals: {}\n",
            tdl_bool(self.mux_terminals)
        ));
        if let Some(shell) = &self.shell {
            out.push_str(&format!("shell: {}\n", tdl_string(shell)));
        }
        if let Some(shell) = &self.shell_windows {
            out.push_str(&format!("shell-windows: {}\n", tdl_string(shell)));
        }
        if let Some(shell) = &self.shell_linux {
            out.push_str(&format!("shell-linux: {}\n", tdl_string(shell)));
        }
        if let Some(shell) = &self.shell_macos {
            out.push_str(&format!("shell-macos: {}\n", tdl_string(shell)));
        }
        if let Some(font) = &self.font_family {
            out.push_str(&format!("font: {}\n", tdl_string(font)));
        }
        out.push_str(&format!("font-size: {}\n", self.font_size));
        if let Some(font_weight) = &self.font_weight {
            out.push_str(&format!("font-weight: {}\n", tdl_string(font_weight)));
        }
        if let Some(bold_weight) = &self.font_weight_bold {
            out.push_str(&format!("font-weight-bold: {}\n", tdl_string(bold_weight)));
        }
        if let Some(font) = &self.ui_font_family {
            out.push_str(&format!("ui-font: {}\n", tdl_string(font)));
        }
        out.push_str(&format!("ui-font-size: {}\n", self.ui_font_size));
        out.push_str(&format!("opacity: {}\n", self.opacity));
        out.push_str(&format!(
            "option-as-alt: {}\n",
            tdl_string(self.option_as_alt.as_value())
        ));
        out.push_str(&format!(
            "scrollbar: {}\n",
            tdl_string(super::scrollbar_value(self.scrollbar))
        ));
        out.push_str(&format!("menu-style: {}\n", tdl_string(menu_style)));
        out.push_str(&format!(
            "palette-match-underline: {}\n",
            tdl_bool(self.palette_match_underline)
        ));
        out.push_str(&format!("pane-border-width: {}\n", self.pane_border_width));
        out.push_str(&format!(
            "picker-word-at-point: {}\n",
            tdl_bool(self.picker_word_at_point)
        ));
        out.push_str(&format!(
            "popup-input-height: {}\n",
            self.popup_input_height
        ));
        out.push_str(&format!("ligatures: {}\n", tdl_bool(self.ligatures)));
        out.push_str(&format!(
            "clipboard-read: {}\n",
            tdl_bool(self.clipboard_read)
        ));
        out.push_str(&format!(
            "paste-on-right-click: {}\n",
            tdl_bool(self.paste_on_right_click)
        ));
        out.push_str(&format!(
            "prompt-edit-bindings: {}\n",
            tdl_string(self.prompt_edit_bindings.as_value())
        ));
        out.push_str(&format!(
            "rainbow-parens: {}\n",
            tdl_bool(self.rainbow_parens)
        ));
        out.push_str(&format!(
            "sentence-highlight: {}\n",
            tdl_bool(self.sentence_highlight)
        ));
        out.push_str(&format!(
            "terminal-sticky-command: {}\n",
            tdl_bool(self.terminal_sticky_command)
        ));
        out.push_str(&format!(
            "url-underline: {}\n",
            tdl_bool(self.url_underline)
        ));
        out.push_str(&format!("wrap-indent: {}\n", tdl_bool(self.wrap_indent)));
        out.push_str(&format!("wrap-words: {}\n", tdl_bool(self.wrap_words)));
        out.push_str(&format!("dim-inactive: {}\n", tdl_bool(self.dim_inactive)));
        if !self.extensions.is_empty() {
            out.push_str("extensions {\n");
            for (id, enabled) in &self.extensions {
                out.push_str(&format!("  {}: {}\n", tdl_key(id), tdl_bool(*enabled)));
            }
            out.push_str("}\n");
        }
        out.push_str(&format!(
            "restore-session: {}\n",
            tdl_bool(self.restore_session)
        ));
        out.push_str(&format!(
            "title-bar-style: {}\n",
            tdl_string(self.title_bar_style.as_value())
        ));
        out.push_str(&format!(
            "gutter-side: {}\nterminal-gutter: {}\neditor-indent-guides: {}\neditor-insert-mode-keys: {}\neditor-literal-search: {}\neditor-wrap-indent: {}\neditor-wrap-words: {}\neditor-markup-markers: {}\n",
            tdl_string(self.gutter_side.as_value()),
            tdl_bool(self.terminal_gutter),
            tdl_bool(self.editor_indent_guides),
            tdl_string(self.editor_insert_mode_keys.as_value()),
            tdl_bool(self.editor_literal_search),
            tdl_string(self.editor_wrap_indent.as_value()),
            tdl_bool(self.editor_wrap_words),
            tdl_string(self.editor_markup_markers.as_value())
        ));
        out.push_str(&format!(
            "editor-bracket-look: {}\n",
            tdl_string(self.editor_bracket_look.as_value())
        ));
        out.push_str(&format!(
            "editor-occurrence-look: {}\n",
            tdl_string(self.editor_occurrence_look.as_value())
        ));
        out.push_str(&format!(
            "editor-format-on-save: {}\n",
            tdl_bool(self.editor_format_on_save)
        ));
        out.push_str(&format!(
            "window-controls-side: {}\n",
            tdl_string(controls_side_as_value(self.window_controls_side))
        ));
        out.push_str(&format!(
            "window-title-template: {}\n",
            tdl_string(&self.window_title_template)
        ));
        let keywords: Vec<String> = self
            .todo_keywords
            .iter()
            .map(|word| tdl_string(word))
            .collect();
        out.push_str(&format!("todo-keywords: [{}]\n", keywords.join(", ")));
        out.push_str(&self.cursor_tdl());
        out.push_str(&self.status_bar_tdl());
        out.push_str(&self.notifications_tdl());
        out.push_str(&self.tabs_tdl());
        out.push_str(&self.open_tdl());
        out.push_str(&format!(
            "terminal {{\n  show-header: {}\n}}\n",
            tdl_string(self.terminal_header.as_value())
        ));
        out.push_str(&self.compile_tdl());
        out.push_str(&self.completion_tdl());
        out.push_str(&self.lsp_tdl());
        out.push_str(&write_agents(
            self.agents.stop_on_quit,
            self.agents.worktrees.as_deref(),
            &self.agents.written,
        ));
        out.push_str(&self.extension_settings.to_tdl());
        if let Some(colors) = self.colors.to_tdl() {
            out.push_str(&colors);
        }
        out
    }

    /// Write [`Self::to_tdl`] to `settings.tdl`, creating the config directory if
    /// needed. Keybindings are left untouched.
    pub fn save(&self) -> std::io::Result<()> {
        winter_base::persist::write_atomic(&config_dir().join(SETTINGS_FILE), self.to_tdl())
    }

    /// The `cursor` block, always emitted so every per-mode shape round-trips.
    fn cursor_tdl(&self) -> String {
        let c = &self.cursor;
        let mut out = String::from("cursor {\n");
        out.push_str(&format!("  blink: {}\n", tdl_bool(c.blink)));
        out.push_str(&format!(
            "  insert: {}\n",
            tdl_string(cursor_shape_as_value(c.insert))
        ));
        out.push_str(&format!(
            "  normal: {}\n",
            tdl_string(cursor_shape_as_value(c.normal))
        ));
        out.push_str(&format!(
            "  visual: {}\n",
            tdl_string(cursor_shape_as_value(c.visual))
        ));
        out.push_str(&format!(
            "  hide-in-inactive: {}\n",
            tdl_bool(c.hide_in_inactive)
        ));
        out.push_str("}\n");
        out
    }

    /// The `notifications` block, always emitted so every flag round-trips.
    fn notifications_tdl(&self) -> String {
        format!(
            "notifications {{\n  toasts: {}\n}}\n",
            tdl_bool(self.notifications.toasts)
        )
    }

    /// The `tabs` block, in minutes, 0 for never burying a tab.
    fn tabs_tdl(&self) -> String {
        let minutes = self
            .tabs
            .bury_after
            .map_or(0, |after| after.as_secs() / SECS_PER_MINUTE);
        format!("tabs {{\n  bury-after: {minutes}\n}}\n")
    }

    /// The `open` block, always emitted so every placement round-trips.
    fn open_tdl(&self) -> String {
        let open = &self.open;
        let mut out = String::from("open {\n");
        for (name, placement) in [
            ("agents", open.agents),
            ("commit-message", open.commit_message),
            ("dir", open.dir),
            ("git", open.git),
            ("todo", open.todo),
        ] {
            out.push_str(&format!("  {name}: {}\n", tdl_string(placement.as_value())));
        }
        out.push_str("}\n");
        out
    }

    /// The `completion` block, always emitted so every setting round-trips.
    fn completion_tdl(&self) -> String {
        let mut out = format!(
            "completion {{\n  auto: {}\n  delay-ms: {}\n  min-chars: {}\n",
            tdl_bool(self.completion.auto),
            self.completion.delay.as_millis(),
            self.completion.min_chars
        );
        if !self.completion.backends.is_empty() {
            out.push_str("    backends {\n");
            for (language, names) in &self.completion.backends {
                let names: Vec<String> = names.iter().map(|name| tdl_string(name)).collect();
                out.push_str(&format!(
                    "    {}: [{}]\n",
                    tdl_key(language),
                    names.join(", ")
                ));
            }
            out.push_str("    }\n");
        }
        out.push_str("}\n");
        out
    }

    /// The `lsp` block, always emitted so every setting round-trips.
    fn lsp_tdl(&self) -> String {
        let names = |names: &[String]| -> String {
            names
                .iter()
                .map(|name| tdl_string(name))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut out = String::from("lsp {\n");
        if !self.lsp.auto_start.is_empty() {
            out.push_str(&format!(
                "  auto-start: [{}]\n",
                names(&self.lsp.auto_start)
            ));
        }
        out.push_str(&write_servers(&self.lsp.written));
        out.push_str("}\n");
        out
    }

    /// The `compile` block, always emitted so every setting round-trips.
    fn compile_tdl(&self) -> String {
        format!(
            "compile {{\n  jump-to-error: {}\n  latex-command: {}\n  latex-on-save: {}\n}}\n",
            tdl_bool(self.compile.jump_to_error),
            tdl_string(&self.compile.latex_command),
            tdl_bool(self.compile.latex_on_save)
        )
    }

    /// The `status-bar` block, always emitted so every flag round-trips.
    fn status_bar_tdl(&self) -> String {
        let sb = &self.status_bar;
        let mut out = String::from("status-bar {\n");
        out.push_str(&format!("  show: {}\n", tdl_bool(sb.enabled)));
        out.push_str(&format!("  show-mode: {}\n", tdl_bool(sb.show_mode)));
        out.push_str(&format!(
            "  progress-details: {}\n",
            tdl_bool(sb.progress_details)
        ));
        // Left out when unset: an empty list is the same as none.
        if !sb.priority.is_empty() {
            let segments: Vec<String> = sb
                .priority
                .iter()
                .map(|segment| tdl_string(segment.name()))
                .collect();
            out.push_str(&format!("  priority: [{}]\n", segments.join(", ")));
        }
        out.push_str("}\n");
        out
    }
}
