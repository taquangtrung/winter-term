//! Winter's own commands, in one table: each one's id, what the palette
//! calls it, and what running it does. The palette lists them from here, a
//! key binding is checked against here, and [`App::run_command`] runs them
//! from here, so a command can be neither listed and dead nor live and
//! unlisted. An extension's commands come after them, by their own ids (see
//! `crate::extensions`).
//!
//! Most commands act on the window; the rest are the focused editor's to
//! run ([`Run::Editor`]), or a key binding's action the palette offers too
//! ([`Run::Action`]). The built-in tools' commands follow the table's
//! ([`Run::Open`]), those of the tools enabled only.

use std::sync::LazyLock;

use crate::config::ThemeSetting;
use crate::window::runtime::diagnostics::Capture;
use misty::picker::{MatchOn, PreviewKind, Row, RowKey};
use winter_dap::adapters;
use winter_dap::session::Step as DebugStep;
use winter_lsp::servers::INSTALL_COMMAND_TITLE;
use winter_model::editor::{PaletteCommand, SAVE_AS_ROOT};
use winter_model::input::{self, KeyContext, Keymap, WhenMap, format_key, window_action_by_name};
use winter_model::layout::{BottomPanelKind, Direction, Edge, FocusDir, Panel, SidebarKind, TabId};

use winter_model::mode::Mode;
use winter_model::paint::HideMarkup;

use super::App;
use super::editor::compile::TRUST_TASKS_TITLE;
use super::input::overlay::{Overlay, RenameInput};
use super::picker::WindowOutcome;
use super::picker::sources::{Entry, Listing};
use crate::window::editor::problems::{ProblemKind, Step};
use crate::window::notice::WindowNotice;

// ========================================================================
// Constants
// ========================================================================

/// The command palette's name, its history's and its rows' use's.
pub(crate) const COMMANDS_PICKER: &str = "commands";

/// What the command palette is headed by.
const COMMANDS_TITLE: &str = "Commands";

/// What the palette heads Winter's own commands and the extensions' with,
/// below the page's own.
const GENERAL_SECTION: &str = "General";

/// The commands the built-in tools enabled registered, as the table's.
static BUILT_IN_TOOL_COMMANDS: LazyLock<Vec<Builtin>> = LazyLock::new(|| {
    crate::built_ins::commands()
        .iter()
        .map(|command| Builtin {
            hint: "",
            id: command.id,
            run: Run::Open(command.opens),
            title: command.title,
        })
        .collect()
});

/// Every built-in command, in the order the palette lists them.
pub(crate) const BUILTIN: &[Builtin] = &[
    window(
        "go_to_recent_dir",
        "Terminal: Go to a Recent Directory",
        |app, focused| app.open_cd_recent(focused),
    ),
    window("close_pane", "Pane: Close", |app, focused| {
        app.close_pane(focused)
    }),
    window(
        "toggle_bottom_panel",
        "View: Toggle Bottom Panel",
        |app, _| app.toggle_panel(Panel::Bottom),
    ),
    window(
        "toggle_left_sidebar",
        "View: Toggle Left Sidebar",
        |app, _| app.toggle_panel(Panel::Sidebar(Edge::Left)),
    ),
    window(
        "toggle_right_sidebar",
        "View: Toggle Right Sidebar",
        |app, _| app.toggle_panel(Panel::Sidebar(Edge::Right)),
    ),
    window("files_sidebar", "Sidebar: Files", |app, _| {
        app.open_sidebar_view(SidebarKind::Files)
    }),
    window("git_sidebar", "Sidebar: Git", |app, _| {
        app.open_sidebar_view(SidebarKind::Git)
    }),
    window("outline_sidebar", "Sidebar: Outline", |app, _| {
        app.open_sidebar_view(SidebarKind::Outline)
    }),
    window("annotations_sidebar", "Sidebar: Annotations", |app, _| {
        app.open_sidebar_view(SidebarKind::Annotations)
    }),
    window("debug_sidebar", "Sidebar: Debug", |app, _| {
        app.open_sidebar_view(SidebarKind::Debug)
    }),
    window("extensions_sidebar", "Sidebar: Extensions", |app, _| {
        app.open_sidebar_view(SidebarKind::Extensions)
    }),
    window("todo_sidebar", "Sidebar: Todo", |app, _| {
        app.open_sidebar_view(SidebarKind::Todo)
    }),
    window("sessions_sidebar", "Sidebar: Sessions", |app, _| {
        app.open_sidebar_view(SidebarKind::Sessions)
    }),
    window(
        "debug_console_panel",
        "Bottom Panel: Debug Console",
        |app, _| {
            app.open_bottom_view(BottomPanelKind::DebugConsole, true);
        },
    ),
    window("output_panel", "Bottom Panel: Output", |app, _| {
        app.open_bottom_view(BottomPanelKind::Output, true);
    }),
    window("problems_panel", "Bottom Panel: Problems", |app, _| {
        app.open_bottom_view(BottomPanelKind::Problems, true);
    }),
    window("search_panel", "Bottom Panel: Search", |app, _| {
        app.open_bottom_view(BottomPanelKind::Search, true);
    }),
    window("sessions_panel", "Bottom Panel: Sessions", |app, _| {
        app.open_bottom_view(BottomPanelKind::Sessions, true);
    }),
    window("tests_panel", "Bottom Panel: Tests", |app, _| {
        app.open_bottom_view(BottomPanelKind::Tests, true);
    }),
    window(
        "move_view_to_other_sidebar",
        "View: Move View to the Other Sidebar",
        |app, _| app.move_view_to_other_sidebar(),
    ),
    window("reset_layout", "View: Reset Layout", |app, _| {
        app.reset_layout()
    }),
    window("close_other_tabs", "Tab: Close Others", |app, focused| {
        app.close_other_tabs(focused)
    }),
    window(
        "close_tabs_to_left",
        "Tab: Close to the Left",
        |app, focused| app.close_tabs_to_left(focused),
    ),
    window(
        "close_tabs_to_right",
        "Tab: Close to the Right",
        |app, focused| app.close_tabs_to_right(focused),
    ),
    window(
        "close_deleted_files_in_pane",
        "Tab: Close Deleted Files in Pane",
        |app, focused| app.close_deleted_files_in_pane(focused),
    ),
    window(
        "close_deleted_files_in_all_panes",
        "Tab: Close Deleted Files in All Panes",
        |app, _| app.close_deleted_files_in_all_panes(),
    ),
    window("bury_hidden_tools", "Tab: Bury Hidden Tools", |app, _| {
        app.bury_hidden_tools()
    }),
    window("close_tab", "Tab: Close", |app, focused| {
        app.close_tab(focused)
    }),
    window("read_again", "Tab: Read Again", |app, focused| {
        app.read_tab_again(focused)
    }),
    window("rename_tab", "Tab: Rename", |app, focused| {
        app.open_tab_rename(focused)
    }),
    window(
        "copy_working_dir",
        "Clipboard: Copy Working Directory",
        |app, focused| app.copy_pane_cwd(focused),
    ),
    window(
        "copy_file_reference",
        "Clipboard: Copy File Reference (path:line)",
        |app, focused| app.copy_pane_cwd(focused),
    ),
    window(
        "copy_scrollback",
        "Clipboard: Copy Full Scrollback",
        |app, focused| app.copy_scrollback(focused),
    ),
    action("copy_selection", "Clipboard: Copy Selection"),
    window(
        "export_block_svg",
        "Export: Focused Block SVG to File",
        |app, focused| app.export_focused_block_svg(focused),
    ),
    window(
        "export_block_text",
        "Export: Focused Block Text to Clipboard",
        |app, focused| app.export_focused_block_text(focused),
    ),
    window(
        "export_scrollback_ansi",
        "Export: Scrollback (ANSI Colors)",
        |app, focused| app.export_scrollback_ansi(focused),
    ),
    window(
        "export_scrollback_editor",
        "Export: Scrollback to Editor",
        |app, focused| app.export_scrollback_editor(focused),
    ),
    window(
        "export_scrollback_html",
        "Export: Scrollback to HTML",
        |app, focused| app.export_scrollback_html(focused),
    ),
    window(
        "open_working_dir",
        "Dir: Open Working Directory",
        |app, _| app.open_dir_editor(),
    ),
    window(
        "inspect_tokens",
        "Developer: Inspect Tokens and Scopes",
        |app, focused| app.toggle_token_inspect(focused),
    ),
    window(
        "show_in_pdf",
        "LaTeX: Show in PDF (SyncTeX Forward)",
        |app, focused| app.run_editor_command(focused, winter_model::editor::SYNCTEX_FORWARD),
    ),
    window(
        "show_in_pdf_in_other_pane",
        "LaTeX: Show in PDF in the Other Pane (SyncTeX Forward)",
        |app, focused| {
            app.run_editor_command(focused, winter_model::editor::SYNCTEX_FORWARD_BESIDE)
        },
    ),
    window(
        "go_to_latex_source",
        "PDF: Go to LaTeX Source (SyncTeX Backward)",
        |app, focused| app.run_editor_command(focused, winter_model::editor::SYNCTEX_BACKWARD),
    ),
    window(
        "start_language_server",
        "LSP: Start the Language Server for This File",
        |app, _| app.start_lsp(),
    ),
    window(
        "stop_language_server",
        "LSP: Stop the Language Server",
        |app, _| app.stop_lsp(),
    ),
    window(
        "restart_language_server",
        "LSP: Restart the Language Server",
        |app, _| app.restart_lsp(),
    ),
    window(
        "show_language_servers",
        "LSP: Show Running Language Servers",
        |app, _| app.show_lsp_status(),
    ),
    window("lsp_install", INSTALL_COMMAND_TITLE, |app, _| {
        app.offer_server_installs()
    }),
    editor("go_to_definition", "LSP: Go to Definition"),
    editor("go_to_declaration", "LSP: Go to Declaration"),
    editor("go_to_type_definition", "LSP: Go to Type Definition"),
    editor("go_to_implementation", "LSP: Go to Implementation"),
    editor("find_references", "LSP: Find References"),
    editor("peek_definition", "LSP: Peek Definition"),
    editor("peek_references", "LSP: Peek References"),
    editor("show_hover", "LSP: Show Hover"),
    editor("show_signature", "LSP: Show Signature"),
    editor("rename_symbol", "LSP: Rename Symbol"),
    editor("quick_fix", "LSP: Quick Fix and Refactor"),
    editor("format_document", "LSP: Format Document"),
    window(
        "first_problem",
        "Problems: First Problem in Project",
        |app, focused| {
            app.step_problem(focused, ProblemKind::Any, Step::First);
        },
    ),
    window(
        "next_problem",
        "Problems: Next Problem in Project",
        |app, focused| {
            app.step_problem(focused, ProblemKind::Any, Step::Next);
        },
    ),
    window(
        "prev_problem",
        "Problems: Previous Problem in Project",
        |app, focused| {
            app.step_problem(focused, ProblemKind::Any, Step::Previous);
        },
    ),
    window(
        "first_error",
        "Problems: First Error in Project",
        |app, focused| {
            app.step_problem(focused, ProblemKind::Error, Step::First);
        },
    ),
    window(
        "next_error",
        "Problems: Next Error in Project",
        |app, focused| {
            app.step_problem(focused, ProblemKind::Error, Step::Next);
        },
    ),
    window(
        "prev_error",
        "Problems: Previous Error in Project",
        |app, focused| {
            app.step_problem(focused, ProblemKind::Error, Step::Previous);
        },
    ),
    window(
        "first_writing_issue",
        "Problems: First Writing Issue in Project",
        |app, focused| {
            app.step_problem(focused, ProblemKind::Writing, Step::First);
        },
    ),
    window(
        "next_writing_issue",
        "Problems: Next Writing Issue in Project",
        |app, focused| {
            app.step_problem(focused, ProblemKind::Writing, Step::Next);
        },
    ),
    window(
        "prev_writing_issue",
        "Problems: Previous Writing Issue in Project",
        |app, focused| {
            app.step_problem(focused, ProblemKind::Writing, Step::Previous);
        },
    ),
    editor("navigate_back", "Navigate: Back"),
    editor("navigate_forward", "Navigate: Forward"),
    editor("next_conflict", "Merge: Next Conflict"),
    editor("prev_conflict", "Merge: Previous Conflict"),
    editor("resolve_conflict", "Merge: Resolve Conflict"),
    window("preview_markdown", "Markdown: Preview Beside", |app, _| {
        app.open_markdown_preview()
    }),
    window(
        "paste_from_history",
        "Clipboard: Paste from History",
        |app, _| app.open_clip_history(),
    ),
    window(
        "open_file_manager",
        "Dir: Open Two-Pane File Manager",
        |app, _| app.open_commander(),
    ),
    window("open_scratchpad", "File: Open Scratchpad", |app, _| {
        app.open_scratch()
    }),
    window("open_hex", "File: Open in Hex Editor", |app, focused| {
        app.open_focused_with("hex", focused);
    }),
    window(
        "toggle_hide_markup_except_at_cursor",
        "View: Toggle Hide Markup Except at Cursor",
        |app, _| app.toggle_hide_markup(HideMarkup::ExceptAtCursor),
    ),
    window(
        "toggle_always_hide_markup",
        "View: Toggle Always Hide Markup",
        |app, _| app.toggle_hide_markup(HideMarkup::Always),
    ),
    window("fix_all", "Problems: Fix All", |app, _| app.fix_all()),
    editor("revert_file", "File: Revert"),
    window("clear_history", "Clipboard: Clear History", |app, _| {
        app.clear_clip_history()
    }),
    editor("find_citation", "LaTeX: Find Citation"),
    editor(
        "toggle_executable",
        "Dir: Toggle Executable Permission (+x/-x)",
    ),
    editor("toggle_hidden", "Dir: Toggle Hidden Files"),
    editor("extract_or_compress", "Dir: Extract or Compress in Place"),
    editor("compress_to_archive", "Dir: Compress to Archive"),
    window(
        "repeat_last_command",
        "Palette: Repeat Last Command",
        |app, focused| {
            if let Some(last) = app.recent.last_palette_command.clone() {
                app.carry_out(last, focused);
            } else {
                app.notify(WindowNotice::NoPreviousCommand);
            }
        },
    ),
    window("compile_command", "Compile: Run a Command", |app, _| {
        app.compile_command()
    }),
    window("compile_task", "Compile: Run a Task", |app, _| {
        app.compile_task()
    }),
    window(
        "recompile",
        "Compile: Recompile the Last Build",
        |app, _| app.recompile(),
    ),
    window("trust_project_tasks", TRUST_TASKS_TITLE, |app, _| {
        app.trust_project_tasks()
    }),
    window("compile_latex", "LaTeX: Compile Document", |app, _| {
        app.compile_latex()
    }),
    window(
        "next_reference",
        "Navigate: Next File Reference in the Last Output",
        |app, focused| app.step_error(focused, true),
    ),
    window(
        "prev_reference",
        "Navigate: Previous File Reference in the Last Output",
        |app, focused| app.step_error(focused, false),
    ),
    #[cfg(feature = "wasm-extensions")]
    window(
        "install_extension",
        "Extensions: Install From File",
        |app, _| app.open_extension_installer(),
    ),
    #[cfg(feature = "wasm-extensions")]
    window(
        "manage_extensions",
        "Extensions: Manage Extensions",
        |app, _| app.open_built_page(crate::window::editor::EditorKind::Extensions),
    ),
    window("browse_files", "File: Browse Files", |app, _| {
        app.open_file_browser()
    }),
    window(
        "browse_files_as_root",
        "File: Browse Files as Root",
        |app, _| app.open_root_browser(),
    ),
    window(
        "toggle_open_as_root",
        "File: Toggle Open as Root",
        |app, _| app.toggle_open_as_root(),
    ),
    window(SAVE_AS_ROOT, "File: Save as Root", |app, _| {
        app.save_as_root()
    }),
    window(
        "browse_docker_containers",
        "File: Browse Docker Containers",
        |app, _| app.open_target_browser(winter_base::remote::Kind::Docker),
    ),
    window("browse_ssh_hosts", "File: Browse SSH Hosts", |app, _| {
        app.open_target_browser(winter_base::remote::Kind::Ssh)
    }),
    window("focus_down", "Pane: Focus Down", |app, _| {
        app.focus_toward(FocusDir::Down)
    }),
    window("git_status", "Git: Status", |app, _| app.open_git_editor()),
    window("list_todos", "Project: List Todos", |app, _| {
        app.open_todo_editor()
    }),
    window("search_pdf", "PDF: Search Text", |app, _| {
        app.open_pdf_search()
    }),
    window("focus_left", "Pane: Focus Left", |app, _| {
        app.focus_toward(FocusDir::Left)
    }),
    window("focus_right", "Pane: Focus Right", |app, _| {
        app.focus_toward(FocusDir::Right)
    }),
    window("focus_up", "Pane: Focus Up", |app, _| {
        app.focus_toward(FocusDir::Up)
    }),
    action("decrease_font_size", "Font Size: Decrease"),
    action("increase_font_size", "Font Size: Increase"),
    action("reset_font_size", "Font Size: Reset"),
    window("skim_text", "Navigate: Skim Text", |app, focused| {
        app.open_skim(focused)
    }),
    window("go_to_file_symbol", "File: Go to Symbol", |app, focused| {
        app.open_outline(focused)
    }),
    window("shortcut_keys", "Preferences: Shortcut Keys", |app, _| {
        app.open_keys_editor()
    }),
    window(
        "toggle_window_profiling",
        "Developer: Toggle Window Profiling",
        |app, _| app.toggle_profiling(),
    ),
    window(
        "write_profiling_report",
        "Developer: Write a Profiling Report",
        |app, _| app.start_capture(Capture::Report),
    ),
    window(
        "show_window_stacks",
        "Developer: Show the Window's Stacks",
        |app, _| app.start_capture(Capture::Stacks),
    ),
    window("describe_key", "Help: Describe Key", |app, _| {
        app.start_describing_key()
    }),
    window("search_project", "Project: Search as You Type", |app, _| {
        app.open_project_search()
    }),
    window("resume_picker", "Picker: Resume Last Session", |app, _| {
        app.resume_picker()
    }),
    window("locate_files", "File: Locate Across the Drive", |app, _| {
        app.open_locate()
    }),
    window("find_todo", "Project: Find Todo", |app, _| {
        app.open_todo_list()
    }),
    window(
        "available_shortcut_keys",
        "Help: Available Shortcut Keys",
        |app, focused| app.open_shortcut_keys(focused),
    ),
    window("find_project_file", "Project: Find File", |app, _| {
        app.open_project_files()
    }),
    window("go_to_project_symbol", "Project: Go to Symbol", |app, _| {
        app.open_workspace_symbols()
    }),
    window(
        "mark_workspace",
        "Workspace: Mark Folder as Workspace",
        |app, _| app.mark_workspace(),
    ),
    window("switch_workspace", "Workspace: Switch", |app, _| {
        app.open_workspace_switcher()
    }),
    window(
        "open_recent_workspace",
        "Workspace: Open Recent",
        |app, _| app.open_recent_workspaces(),
    ),
    window("add_workspace_folder", "Workspace: Add Folder", |app, _| {
        app.add_workspace_folder()
    }),
    window("rename_workspace", "Workspace: Rename", |app, _| {
        app.rename_workspace()
    }),
    window("remove_workspace", "Workspace: Remove", |app, _| {
        app.open_workspace_remover()
    }),
    window("find_file", "File: Find File", |app, _| {
        app.open_find_file()
    }),
    window("move_tab_below", "Tab: Move to Pane Below", |app, _| {
        app.move_tab_in_direction(FocusDir::Down)
    }),
    window("move_tab_left", "Tab: Move to Left Pane", |app, _| {
        app.move_tab_in_direction(FocusDir::Left)
    }),
    window("move_tab_right", "Tab: Move to Right Pane", |app, _| {
        app.move_tab_in_direction(FocusDir::Right)
    }),
    window("move_tab_above", "Tab: Move to Pane Above", |app, _| {
        app.move_tab_in_direction(FocusDir::Up)
    }),
    window(
        "move_tab_left_in_strip",
        "Tab: Move Left in Strip",
        |app, _| app.move_tab(false),
    ),
    window(
        "move_tab_right_in_strip",
        "Tab: Move Right in Strip",
        |app, _| app.move_tab(true),
    ),
    window(
        "attach_remote_mux_session",
        "Mux: Attach Remote Session",
        |app, _| app.open_mux_attach_remote(),
    ),
    window(
        "detach_mux_session",
        "Mux: Detach Current Session",
        |app, focused| app.detach_mux_session(focused),
    ),
    window(
        "kill_mux_session",
        "Mux: Kill Background Session",
        |app, _| app.open_mux_kill(),
    ),
    window(
        "list_mux_sessions",
        "Mux: List Background Sessions",
        |app, _| app.open_mux_sessions(),
    ),
    window("new_mux_session", "Mux: New Session", |app, _| {
        app.open_mux_new()
    }),
    window("new_agent", "Agent: New", |app, _| app.open_agent_new()),
    window("switch_to_agent", "Agent: Switch to", |app, _| {
        app.open_agent_list()
    }),
    window(
        "write_agent_prompt",
        "Agent: Write Prompt",
        |app, focused| app.write_agent_prompt(focused),
    ),
    window(
        "comment_on_selection",
        "Agent: Comment on Selection",
        |app, focused| app.comment_on_selection(focused),
    ),
    window("switch_to_session", "Session: Switch to", |app, _| {
        app.open_session_switcher()
    }),
    window("sessions_gallery", "Sessions: Gallery", |app, _| {
        app.open_sessions_overview()
    }),
    window("show_all_agents", "Agent: Show All", |app, _| {
        app.open_built_page(crate::window::editor::EditorKind::Agents)
    }),
    window("review_agent", "Agent: Review", |app, _| {
        app.act_on_focused_agent(crate::window::agents::AgentAction::Review)
    }),
    window("merge_agent", "Agent: Merge", |app, _| {
        app.act_on_focused_agent(crate::window::agents::AgentAction::Merge)
    }),
    window("discard_agent", "Agent: Discard", |app, _| {
        app.act_on_focused_agent(crate::window::agents::AgentAction::Discard)
    }),
    window("stop_agent", "Agent: Stop", |app, _| {
        app.act_on_focused_agent(crate::window::agents::AgentAction::Stop)
    }),
    window("stop_all_agents", "Agent: Stop All", |app, _| {
        app.stop_all_agents()
    }),
    window("manage_agents", "Agent: Manage", |app, _| {
        app.manage_focused_agent()
    }),
    window("install_agent_hooks", "Agent: Install Hooks", |app, _| {
        app.install_agent_hooks()
    }),
    window("new_terminal", "Tab: New Terminal", |app, _| app.new_tab()),
    window("reopen_closed_tab", "Tab: Reopen Closed", |app, _| {
        app.reopen_closed_tab()
    }),
    window("new_window", "Window: New", |app, _| app.new_window()),
    window("next_block", "Block: Next", |app, focused| {
        app.run_by_focus(focused, "next_block", |app| {
            app.focus_block(input::BlockNav::Next, focused)
        })
    }),
    window("send_next_key", "Terminal: Send Next Key", |app, _| {
        app.send_next_key()
    }),
    window("toggle_gutter", "Terminal: Toggle Gutter", |app, _| {
        app.toggle_terminal_gutter()
    }),
    action("next_tab", "Tab: Next"),
    window(
        "next_tab_of_kind",
        "Tab: Next of the Same Kind",
        |app, _| app.cycle_tab_of_kind(true),
    ),
    window("open_notifications", "Notifications: Open", |app, _| {
        app.open_notifications()
    }),
    window("clear_notifications", "Notifications: Clear", |app, _| {
        app.clear_notifications()
    }),
    window(
        "open_path_at_cursor",
        "Navigate: Open the Path or URL at the Cursor",
        |app, focused| app.open_under_cursor(focused),
    ),
    window("open_with", "File: Open With", |app, focused| {
        app.open_with_list(focused)
    }),
    window(
        "open_in_external_app",
        "File: Open in External App",
        |app, focused| app.open_in_external_app(focused),
    ),
    window("open_settings", "Preferences: Open Settings", |app, _| {
        app.open_settings()
    }),
    action("paste_clipboard", "Clipboard: Paste"),
    window("prev_block", "Block: Previous", |app, focused| {
        app.run_by_focus(focused, "prev_block", |app| {
            app.focus_block(input::BlockNav::Previous, focused)
        })
    }),
    action("prev_tab", "Tab: Previous"),
    window(
        "prev_tab_of_kind",
        "Tab: Previous of the Same Kind",
        |app, _| app.cycle_tab_of_kind(false),
    ),
    window("quick_select", "Block: Quick Select", |app, focused| {
        app.enter_quick_select(focused)
    }),
    window("next_recent_tab", "Tab: Next Recently Used", |app, _| {
        app.recently_used_tab(false)
    }),
    window(
        "prev_recent_tab",
        "Tab: Previous Recently Used",
        |app, _| app.recently_used_tab(true),
    ),
    window(
        "next_recent_tab_of_kind",
        "Tab: Next Recently Used of the Same Kind",
        |app, _| app.recently_used_tab_of_kind(false),
    ),
    window(
        "prev_recent_tab_of_kind",
        "Tab: Previous Recently Used of the Same Kind",
        |app, _| app.recently_used_tab_of_kind(true),
    ),
    window(
        "toggle_fullscreen",
        "Window: Toggle Full Screen",
        |app, _| {
            if let Some(window) = &app.window {
                window.toggle_fullscreen();
            }
        },
    ),
    window("reload", "Window: Reload", |app, _| {
        app.runtime.exit.reload_pending = true
    }),
    window(
        "reveal_terminal",
        "Terminal: Reveal Most Recent",
        |app, _| app.reveal_recent_terminal(),
    ),
    window(
        "toggle_floating_terminal",
        "Terminal: Toggle Floating Terminal",
        |app, _| app.toggle_floating_terminal(),
    ),
    window(
        "dock_floating_terminal",
        "Terminal: Dock Floating Terminal",
        |app, _| app.dock_floating_terminal(),
    ),
    window(
        "move_to_floating_terminal",
        "Terminal: Move to Floating Terminal",
        |app, focused| app.float_terminal(focused),
    ),
    window(
        "kill_floating_terminal",
        "Terminal: Kill Floating Terminal",
        |app, _| app.kill_floating_terminal(),
    ),
    window("switch_to_buffer", "Buffer: Switch to", |app, _| {
        app.open_buffer_list()
    }),
    window("kill_buffer", "Buffer: Kill", |app, focused| {
        app.kill_shown_buffer(focused)
    }),
    window("quick_open", "Navigate: Quick Open", |app, _| {
        app.open_recent_list()
    }),
    window("search_blocks", "Block: Search", |app, _| {
        app.term.search.query = Some(String::new())
    }),
    window(
        "toggle_broadcast_input",
        "Terminal: Toggle Broadcast Input to Every Pane",
        |app, _| app.toggle_broadcast(),
    ),
    window("switch_to_pane", "Pane: Switch to", |app, _| {
        app.open_pane_picker()
    }),
    action("scroll_page_up", "Scroll: Page Up"),
    action("scroll_page_down", "Scroll: Page Down"),
    action("scroll_line_up", "Scroll: Line Up"),
    action("scroll_line_down", "Scroll: Line Down"),
    action("scroll_to_top", "Scroll: To Top"),
    action("scroll_to_bottom", "Scroll: To Bottom"),
    window("split_down", "Pane: Split Down", |app, _| {
        app.split_pane(Direction::Horizontal)
    }),
    window("split_right", "Pane: Split Right", |app, _| {
        app.split_pane(Direction::Vertical)
    }),
    window(
        "split_down_terminal",
        "Pane: Split Down with a Terminal",
        |app, _| app.split_pane_with_terminal(Direction::Horizontal),
    ),
    window(
        "split_right_terminal",
        "Pane: Split Right with a Terminal",
        |app, _| app.split_pane_with_terminal(Direction::Vertical),
    ),
    window("show_tasks", "Tasks: Show Running", |app, _| {
        app.parts.notifier.show_task_cards();
        app.dirty = true;
    }),
    window("stop_tasks", "Tasks: Stop Running", |app, focused| {
        if let Some(owner) = app.open_tabs.owner_of(&focused) {
            app.stop_tasks(owner);
        }
    })
    .with_hint("C-g"),
    window("auto_theme", "Theme: Auto", |app, _| {
        app.set_theme(ThemeSetting::Auto)
    }),
    window("dark_theme", "Theme: Dark", |app, _| {
        app.set_theme(ThemeSetting::Dark)
    }),
    window("light_theme", "Theme: Light", |app, _| {
        app.set_theme(ThemeSetting::Light)
    }),
    window("create_new_theme", "Theme: Create New", |app, _| {
        app.open_overlay(Overlay::ThemeName(String::new()))
    }),
    window("toggle_fold", "Block: Toggle Fold", |app, focused| {
        app.run_by_focus(focused, "toggle_fold", |app| {
            app.toggle_block_folds(focused)
        })
    }),
    window(
        "toggle_mode",
        "Mode: Toggle Insert and Normal",
        |app, focused| app.toggle_terminal_mode(focused),
    ),
    window("start_or_continue", "Debug: Start or Continue", |app, _| {
        app.start_or_continue()
    }),
    window(
        "choose_what_to_debug",
        "Debug: Choose What to Debug",
        |app, _| app.choose_what_to_debug(),
    ),
    window("stop_debugging", "Debug: Stop Debugging", |app, _| {
        app.stop_debugging()
    }),
    window("restart_debugging", "Debug: Restart Debugging", |app, _| {
        app.restart_debugging()
    }),
    window("pause_program", "Debug: Pause Program", |app, _| {
        app.pause_debugged()
    }),
    window("step_over", "Debug: Step Over", |app, _| {
        app.step_debugged(DebugStep::Over)
    }),
    window("step_into", "Debug: Step Into", |app, _| {
        app.step_debugged(DebugStep::Into)
    }),
    window("step_out", "Debug: Step Out", |app, _| {
        app.step_debugged(DebugStep::Out)
    }),
    window("step_back", "Debug: Step Back", |app, _| {
        app.step_debugged(DebugStep::Back)
    }),
    window("run_backward", "Debug: Run Backward", |app, _| {
        app.reverse_debugged()
    }),
    window("run_to_cursor", "Debug: Run to Cursor", |app, _| {
        app.run_debugged_to_cursor()
    }),
    window("restart_frame", "Debug: Restart Frame", |app, _| {
        app.restart_debugged_frame()
    }),
    window("toggle_breakpoint", "Debug: Toggle Breakpoint", |app, _| {
        app.toggle_breakpoint()
    }),
    window("edit_breakpoint", "Debug: Edit Breakpoint", |app, _| {
        app.edit_breakpoint()
    }),
    window(
        "add_function_breakpoint",
        "Debug: Add Function Breakpoint",
        |app, _| app.ask_function_breakpoint(),
    ),
    window(
        "turn_all_breakpoints_on_or_off",
        "Debug: Turn All Breakpoints On or Off",
        |app, _| app.toggle_all_breakpoints(),
    ),
    window(
        "remove_all_breakpoints",
        "Debug: Remove All Breakpoints",
        |app, _| app.remove_all_breakpoints(),
    ),
    window(
        "choose_exceptions_to_stop_at",
        "Debug: Choose Exceptions to Stop At",
        |app, _| app.choose_exceptions(),
    ),
    window(
        "stop_when_value_changes",
        "Debug: Stop When Value Changes",
        |app, focused| app.stop_when_value_changes(focused),
    ),
    window("step_into_target", "Debug: Step into Target", |app, _| {
        app.step_into_target()
    }),
    window("jump_to_cursor", "Debug: Jump to Cursor", |app, _| {
        app.jump_to_cursor()
    }),
    window("go_to_caller", "Debug: Go to Caller", |app, _| {
        app.select_debugged_call(false)
    }),
    window("go_to_callee", "Debug: Go to Callee", |app, _| {
        app.select_debugged_call(true)
    }),
    window("copy_call_stack", "Debug: Copy Call Stack", |app, _| {
        app.copy_call_stack()
    }),
    window("show_value", "Debug: Show Value", |app, focused| {
        app.show_value(focused)
    }),
    window(
        "watch_expression",
        "Debug: Watch Expression",
        |app, focused| app.ask_watch(focused),
    ),
    window("attach_to_process", "Debug: Attach to Process", |app, _| {
        app.attach_to_process()
    }),
    window(
        "debug_test_at_cursor",
        "Debug: Debug Test at Cursor",
        |app, _| app.debug_test_at_cursor(),
    ),
    window(
        "debug_command_line",
        "Debug: Debug Command Line",
        |app, _| app.ask_debug_command_line(),
    ),
    window(
        "install_debugger",
        adapters::INSTALL_COMMAND_TITLE,
        |app, _| app.offer_debugger_installs(),
    ),
    window("show_disassembly", "Debug: Show Disassembly", |app, _| {
        app.show_disassembly()
    }),
    window("edit_debug_file", "Debug: Edit Debug File", |app, _| {
        app.edit_debug_file()
    }),
    window("run_test_at_cursor", "Test: Run at Cursor", |app, _| {
        app.run_test_at_cursor()
    }),
    window("run_test_file", "Test: Run File", |app, _| {
        app.run_test_file()
    }),
    window("run_all_tests", "Test: Run All", |app, _| {
        app.run_all_tests()
    }),
    window("run_failed_tests", "Test: Run Failed", |app, _| {
        app.run_failed_tests()
    }),
    window("run_tests_again", "Test: Run Again", |app, _| {
        app.run_tests_again()
    }),
    window("stop_tests", "Test: Stop", |app, _| app.stop_tests()),
    window("zoom_pane", "Pane: Zoom", |app, _| app.toggle_pane_zoom()),
    window(
        "toggle_rainbow_parentheses",
        "View: Toggle Rainbow Parentheses",
        |app, _| app.toggle_rainbow_parens(),
    ),
    window(
        "toggle_sentence_highlight",
        "View: Toggle Sentence Highlight",
        |app, _| app.toggle_sentence_highlight(),
    ),
    action("start_recording_macro", "Macro: Start Recording"),
    action("stop_recording_macro", "Macro: Stop Recording"),
    action("replay_last_macro", "Macro: Replay Last Macro"),
    action(
        "stop_recording_or_replay_macro",
        "Macro: Stop Recording or Replay",
    ),
    window("yank_block", "Block: Yank Source", |app, focused| {
        app.yank_block_source(focused)
    }),
];

// ========================================================================
// Data Structures
// ========================================================================

/// One of Winter's own commands.
pub(crate) struct Builtin {
    /// The chord the palette shows beside it, where no binding says one.
    pub(crate) hint: &'static str,
    /// What the palette, the menus, and a key binding name it by.
    pub(crate) id: &'static str,
    /// What running it does.
    pub(crate) run: Run,
    /// What the palette calls it.
    pub(crate) title: &'static str,
}

/// What running a built-in command does.
#[derive(Clone, Copy)]
pub(crate) enum Run {
    /// The key binding action of the same name, as its chord runs it.
    Action,
    /// The focused editor runs it, by its id.
    Editor,
    /// Open a built-in tool's tab of this kind, or bring it to the front.
    Open(&'static str),
    /// This, on the window, with the tab in front.
    Window(fn(&mut App, TabId)),
}

// ========================================================================
// Builtin
// ========================================================================

impl Builtin {
    /// The same command, with `hint` shown beside it.
    const fn with_hint(self, hint: &'static str) -> Self {
        Self { hint, ..self }
    }
}

// ========================================================================
// App: commands
// ========================================================================

impl App {
    /// Run the command `id` names, Winter's own or an extension's, with the
    /// tab `focused` in front: what the palette, the menus, and key
    /// bindings run.
    pub(in crate::window) fn run_command(&mut self, id: &str, focused: TabId) {
        let Some(builtin) = find(id) else {
            self.run_unlisted(id, focused);
            return;
        };
        match builtin.run {
            Run::Action => {
                if let Some(action) = window_action_by_name(builtin.id) {
                    self.handle_action(action, focused);
                }
            }
            Run::Editor => self.run_editor_command(focused, builtin.id),
            Run::Open(name) => self.open_built_page(super::editor::EditorKind::BuiltIn(name)),
            Run::Window(run) => run(self, focused),
        }
    }

    /// Run the command `id` names that Winter's table does not: a key
    /// binding's action, an extension's, or else whatever the page in front
    /// runs by that name (the commands its palette rows list, Cherry's in a
    /// text tab).
    fn run_unlisted(&mut self, id: &str, focused: TabId) {
        if let Some(action) = window_action_by_name(id) {
            self.handle_action(action, focused);
        } else if let Some(command) = crate::extensions::command(id) {
            self.run_extension_command(command, focused);
        } else {
            self.run_editor_command(focused, id);
        }
    }

    /// Run the command `id` in the page in `focused` when its palette rows
    /// list it, else `run`: one id for a terminal's command blocks and an
    /// editor's text (`toggle_fold`), as the palette shows one of the two.
    fn run_by_focus(&mut self, focused: TabId, id: &str, run: impl FnOnce(&mut Self)) {
        let listed = self.open_tabs.page(&focused).is_some_and(|slot| {
            slot.page
                .palette_commands()
                .iter()
                .any(|command| command.id == id)
        });
        match listed {
            true => self.run_editor_command(focused, id),
            false => run(self),
        }
    }

    /// Empty the clipboard history.
    fn clear_clip_history(&mut self) {
        self.input.clipboards.clear_ring();
        self.notify(WindowNotice::HistoryCleared);
    }

    /// Detach the terminal in tab `focused` from its mux session, which
    /// keeps running.
    fn detach_mux_session(&mut self, focused: TabId) {
        let session = self
            .open_tabs
            .terminal(&focused)
            .and_then(|terminal| terminal.mux_session().map(str::to_string));
        match session {
            Some(name) => {
                if self.layout().members().len() <= 1 {
                    self.notify(WindowNotice::OnlyTab);
                } else {
                    self.notify(WindowNotice::Detached(name));
                    // Closing the tab drops the mux client, which
                    // detaches server-side; the session keeps running.
                    self.close_tab(focused);
                }
            }
            None => self.notify(WindowNotice::NotMux),
        }
    }

    /// Move the focus to the pane beside the focused one toward `dir`.
    fn focus_toward(&mut self, dir: FocusDir) {
        let viewport = self.viewport_rect();
        self.layout_mut().focus_in_direction(dir, viewport);
    }

    /// Pick from the directories the terminal in tab `focused` has run
    /// commands in, the latest first.
    fn open_cd_recent(&mut self, focused: TabId) {
        let listing = self.recent_dir_listing(focused);
        self.open_picker(Box::new(listing));
    }

    /// Pick a tab from every pane, each named after its pane.
    fn open_pane_picker(&mut self) {
        let listing = self.pane_listing();
        self.open_picker(Box::new(listing));
    }

    /// Ask for a new name for tab `focused`.
    fn open_tab_rename(&mut self, focused: TabId) {
        let text = self
            .open_tabs
            .owner_of(&focused)
            .and_then(|owner| self.tabs.name(owner))
            .unwrap_or_default()
            .to_string();
        self.open_overlay(Overlay::Rename(RenameInput::new(focused, &text)));
    }

    /// Use the theme `theme` from now on.
    fn set_theme(&mut self, theme: ThemeSetting) {
        self.config.theme = theme;
        self.rebuild_theme();
    }

    /// Fold every block of the terminal in tab `focused`, or unfold them
    /// all where any is folded.
    fn toggle_block_folds(&mut self, focused: TabId) {
        if let Some(tab) = self.open_tabs.terminal_buffer_mut(&focused) {
            let folded = &mut tab.folded_blocks;
            if folded.is_empty() {
                folded.insert(0);
            } else {
                folded.clear();
            }
        }
        self.dirty = true;
    }

    /// Zoom the focused pane to fill the window, or back.
    pub(in crate::window) fn toggle_pane_zoom(&mut self) {
        self.layout_mut().toggle_zoom();
        // Zooming changes the focused pane's rect, so the new size goes to
        // the PTY: without it btop keeps reporting the old (small) split
        // dimensions after maximizing.
        if self.renderer.is_some() {
            self.resize_all_panes();
        }
        self.dirty = true;
    }

    /// Switch the terminal in tab `focused` between Insert and Normal; an
    /// editor tab has no mode to switch, and is left as it is.
    fn toggle_terminal_mode(&mut self, focused: TabId) {
        // An editor tab has no mode to toggle, and is left as it is.
        if let Some(mode) = self.open_tabs.mode(&focused) {
            let new_mode = match mode {
                Mode::Insert => Mode::Normal,
                Mode::Normal | Mode::Visual => Mode::Insert,
            };
            self.open_tabs.set_mode(&focused, new_mode);
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Every command Winter has of its own: its table's, then those of the
/// built-in tools enabled.
pub(crate) fn all() -> impl Iterator<Item = &'static Builtin> {
    BUILTIN.iter().chain(BUILT_IN_TOOL_COMMANDS.iter())
}

/// The built-in command `id` names.
pub(crate) fn find(id: &str) -> Option<&'static Builtin> {
    all().find(|builtin| builtin.id == id)
}

/// A command acting on the window.
const fn window(id: &'static str, title: &'static str, run: fn(&mut App, TabId)) -> Builtin {
    Builtin {
        hint: "",
        id,
        run: Run::Window(run),
        title,
    }
}

/// A command the focused editor runs.
const fn editor(id: &'static str, title: &'static str) -> Builtin {
    Builtin {
        hint: "",
        id,
        run: Run::Editor,
        title,
    }
}

/// A key binding's action, offered in the palette too.
const fn action(id: &'static str, title: &'static str) -> Builtin {
    Builtin {
        hint: "",
        id,
        run: Run::Action,
        title,
    }
}

/// The window's own commands with the chords `keymap` binds them to, as
/// the Keys editor lists them.
pub(crate) fn window_commands(keymap: &Keymap) -> Vec<crate::editors::keys::WindowCommand> {
    let builtin = all().map(|builtin| crate::editors::keys::WindowCommand {
        action: builtin.id.to_string(),
        chord: match builtin.hint {
            "" => keymap.chord_hint(builtin.id),
            hint => hint.to_string(),
        },
        label: builtin.title.to_string(),
    });
    let extensions = crate::extensions::registry()
        .commands()
        .iter()
        .map(|command| crate::editors::keys::WindowCommand {
            action: command.id.clone(),
            chord: keymap.chord_hint(&command.id),
            label: command.title.clone(),
        });
    builtin.chain(extensions).collect()
}

/// The command palette: the commands of the page in front (`page`, under
/// its title: Cherry's in a text tab, Git's in the status view), then every
/// built-in command and the extensions' under [`GENERAL_SECTION`], each
/// under its title with the chord that runs it in `context` at its right,
/// matched on the title, the chord (`C-S-n` finds what it runs), and its
/// search words (`transpose` finds Swap Words), ranked by use within its
/// section. A page with no commands of its own leaves the palette one
/// list. A page's command takes the place of Winter's of the same id and
/// runs in the page. No row has an icon: a title's category (`Terminal:`,
/// `Git:`) already says what it acts on.
fn command_listing(
    keymap: &Keymap,
    when_keys: &WhenMap,
    context: &KeyContext,
    page: &PageCommands,
) -> Listing {
    let mut listing = Listing::new(COMMANDS_PICKER, COMMANDS_TITLE)
        .placeholder("Command name")
        .match_on(MatchOn::LABEL | MatchOn::HINT | MatchOn::KEYWORDS)
        .ranks_recent()
        .preview(PreviewKind::None);
    let sectioned = !page.commands.is_empty();
    let in_section = |row: Row, section: &str| match sectioned {
        true => row.with_section(section),
        false => row,
    };
    for command in &page.commands {
        let hint = command
            .keys
            .clone()
            .unwrap_or_else(|| palette_hint(keymap, when_keys, context, command.id));
        let row = Row::new(RowKey(0), command.title)
            .with_hint(hint)
            .with_keywords(command.keywords);
        let run = WindowOutcome::RunPageCommand(command.id.to_string());
        let row = in_section(row, page.title);
        listing.push(Entry::new(row, run).with_recency(command.id));
    }
    let in_page = |id: &str| page.commands.iter().any(|command| command.id == id);
    for builtin in all().filter(|builtin| !in_page(builtin.id)) {
        let shortcut = match builtin.hint {
            "" => palette_hint(keymap, when_keys, context, builtin.id),
            hint => hint.to_string(),
        };
        let row = in_section(
            Row::new(RowKey(0), builtin.title).with_hint(shortcut),
            GENERAL_SECTION,
        );
        let run = WindowOutcome::RunCommand(builtin.id.to_string());
        listing.push(Entry::new(row, run).with_recency(builtin.id));
    }
    for command in crate::extensions::registry().commands() {
        let hint = palette_hint(keymap, when_keys, context, &command.id);
        let row = Row::new(RowKey(0), command.title.as_str()).with_hint(hint);
        let run = WindowOutcome::RunCommand(command.id.clone());
        let row = in_section(row, GENERAL_SECTION);
        listing.push(Entry::new(row, run).with_recency(command.id.as_str()));
    }
    listing
}

/// The commands of the page in front, for the palette, under the title its
/// section is headed by.
#[derive(Default)]
struct PageCommands {
    commands: Vec<PaletteCommand>,
    title: &'static str,
}

impl App {
    /// The command palette, each command's chord the one that runs it in the
    /// focused tab.
    pub(in crate::window) fn command_palette(&self) -> Listing {
        let focused = self.layout().focused();
        let context = self.key_context(focused);
        let page = self
            .open_tabs
            .page(&focused)
            .map(|slot| PageCommands {
                commands: slot.page.palette_commands(),
                title: slot.kind().title(),
            })
            .unwrap_or_default();
        command_listing(&self.keymap, &self.when_keys, &context, &page)
    }
}

/// The chord that runs `command` in `context`: a binding with a condition
/// that holds there, else the one bound everywhere.
pub(in crate::window) fn palette_hint(
    keymap: &Keymap,
    when_keys: &WhenMap,
    context: &KeyContext,
    command: &str,
) -> String {
    when_keys
        .key_for(command, context)
        .map_or_else(|| keymap.chord_hint(command), |key| format_key(&key))
}

/// What the palette calls the command `action`, Winter's own (by its id or
/// another name it answers to) or an extension's, or `None` when there is no
/// such command.
pub(crate) fn command_label(action: &str) -> Option<&'static str> {
    find(action)
        .map(|builtin| builtin.title)
        .or_else(|| crate::extensions::command(action).map(|command| command.title.as_str()))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests;
