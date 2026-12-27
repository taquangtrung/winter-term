//! What a row chosen in a picker has the window do, and the doing of it:
//! the one place a picker's choice reaches the window.

use std::path::PathBuf;

use misty::picker::SavedLines;
use winter_base::desktop_apps::DesktopApp;
use winter_model::editor::{OpenTarget, SearchHit};
use winter_model::layout::TabId;

use crate::window::App;
use crate::window::agents::Agent;
use crate::window::agents::tmux::TmuxTarget;
use crate::window::debug::start::DebugChoice;
use crate::window::editor::buffers::BufferId;
#[cfg(feature = "wasm-extensions")]
use crate::window::extension_installs::ExtensionRequest;

use super::replace::Replace;
use super::sources::{ExtensionChoice, create_file};
use crate::window::notice::{FileFailure, WindowNotice};

// ========================================================================
// Constants
// ========================================================================

/// The command that runs the last one again, which is not itself the last.
const REPEAT_LAST_COMMAND: &str = "repeat_last_command";

// ========================================================================
// Data Structures
// ========================================================================

/// What an agents picker asked for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum AgentRequest {
    /// Start a new agent of the kind `settings.darl` calls this.
    New(String),
    /// Show an agent, or open a stopped one again.
    Open(Agent),
    /// Review, merge, discard, or stop an agent.
    Act(crate::window::agents::AgentAction, Agent),
    /// End an agent's session whose worktree is gone.
    EndSession(String),
    /// Ask, then end, a mux session no tab shows, by its name.
    AskEndSession(String),
    /// Attach a mux session no tab shows in a tab of its own, by its name.
    AttachSession(String),
    /// Attach a tmux session, here or on a host, in a tab of its own.
    AttachTmux(TmuxTarget),
    /// Show this terminal, an agent's started by hand or one running none,
    /// going to the workspace put aside it is in first, or showing it in a
    /// tab, buried.
    ShowTerminal(BufferId),
}

/// What a picker has the window do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum WindowOutcome {
    /// Start, show, or open again a managed agent.
    Agent(AgentRequest),
    /// Answer the editor's question the picker was opened for, with the
    /// item chosen.
    AnswerEditor(String),
    /// `cd` the focused terminal into a directory.
    ChangeDirectory(String),
    /// Make a new, empty file and open it.
    CreateFile(PathBuf),
    /// Something to debug, or a change to a breakpoint, watch or value.
    Debug(DebugChoice),
    /// Install an extension as a file, or change what one may reach.
    #[cfg(feature = "wasm-extensions")]
    Extension(ExtensionRequest),
    /// Tell the extension whose picker it is what was chosen in it.
    ExtensionChosen(ExtensionChoice),
    /// Keep the folder typed as the one the extension asking keeps its
    /// files in.
    ExtensionFolder(String),
    /// Go to a tab where it is.
    FocusTab(TabId),
    /// Put a language server first for its languages and install it, by
    /// its name.
    InstallServer(String),
    /// Go to a place Skim or the outline found, in the focused tab.
    Jump(usize),
    /// Kill a buffer, with every tab showing it.
    KillBuffer(BufferId),
    /// Do something with a background mux session.
    Mux(MuxRequest),
    /// List a directory in a Dir editor.
    OpenDir(PathBuf),
    /// Open a file, at a line and column when known.
    OpenFile(OpenTarget),
    /// Open a file on this machine as root.
    OpenFileAsRoot(OpenTarget),
    /// Open a file in a pane beside the focused one.
    OpenFileBeside(OpenTarget),
    /// Open a terminal tab beside the focused one, started in a folder.
    OpenTerminal(PathBuf),
    /// Open the focused tab's file in an app outside Winter.
    OpenInApp(DesktopApp),
    /// Open the focused tab's file with another editor, by its kind.
    OpenWith(String),
    /// Paste an entry of the clipboard history, by its place.
    Paste(usize),
    /// Run a command by its id.
    RunCommand(String),
    /// Run a command of the page in front by its id, ahead of any of
    /// Winter's that shares it.
    RunPageCommand(String),
    /// Run a build task, by the row the task list gave it.
    RunTask(String),
    /// Ask what to replace a search's pattern with in the lines it found.
    AskReplace(Replace),
    /// Replace the pattern asked about with this, as typed.
    ReplaceWith(String),
    /// Run a typed command line as the project's build.
    RunTyped(String),
    /// Save the lines a search found to a list of their own.
    SaveHits(SaveHits),
    /// Save a picker's rows to a buffer of their own, as lines of text.
    SaveLines(SavedLines),
    /// Show a buffer in the focused pane, bringing it back if it is buried.
    ShowBuffer(BufferId),
    /// Type text into the focused terminal.
    TypeIntoTerminal(String),
    /// Switch to, forget, or name a workspace.
    Workspace(WorkspaceRequest),
}

/// The lines a search found, to keep in a list of their own, each opening
/// at its line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct SaveHits {
    /// The lines, in the order shown.
    pub(in crate::window) hits: Vec<SearchHit>,
    /// What the search is called, which names the list.
    pub(in crate::window) name: String,
    /// What was searched for, or the rows filtered by.
    pub(in crate::window) query: String,
}

/// Something to do with a background mux session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum MuxRequest {
    /// Attach to a session by name.
    Attach(String),
    /// Attach to a session on another host over ssh.
    AttachRemote(MuxRemote),
    /// End a session by name.
    Kill(String),
    /// Start a session.
    New(MuxNew),
}

/// A session on another host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct MuxRemote {
    pub(in crate::window) host: String,
    pub(in crate::window) session: String,
}

/// A session to start: its name, and the command it runs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct MuxNew {
    pub(in crate::window) command: Option<String>,
    pub(in crate::window) name: String,
}

/// Something to do with a workspace.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum WorkspaceRequest {
    /// Name the workspace being marked or renamed.
    Name(String),
    /// Forget a workspace.
    Remove(String),
    /// Switch the window to a workspace.
    Switch(String),
}

// ========================================================================
// App: carrying out
// ========================================================================

impl App {
    /// Do what a picker's chosen row asked, with `focused` the tab in front.
    /// The answer to an editor is carried by the picker's overlay, which
    /// holds the question, and never reaches here.
    pub(in crate::window) fn carry_out(&mut self, outcome: WindowOutcome, focused: TabId) {
        match outcome {
            WindowOutcome::AnswerEditor(_) => {}
            WindowOutcome::ChangeDirectory(dir) => self.change_directory(&dir, focused),
            WindowOutcome::CreateFile(path) => self.create_and_open(path),
            WindowOutcome::Debug(choice) => self.carry_out_debug(choice),
            #[cfg(feature = "wasm-extensions")]
            WindowOutcome::Extension(asked) => self.carry_out_extension(asked),
            WindowOutcome::ExtensionChosen(choice) => self.tell_extension_choice(choice, focused),
            WindowOutcome::ExtensionFolder(typed) => self.choose_extension_folder(&typed),
            WindowOutcome::FocusTab(tab) => self.switch_to_tab(tab),
            WindowOutcome::InstallServer(name) => self.install_server(&name),
            WindowOutcome::Jump(target) => self.confirm_jump(target, focused),
            WindowOutcome::KillBuffer(buffer) => self.kill_buffer(buffer),
            WindowOutcome::Mux(request) => self.carry_out_mux(request, focused),
            WindowOutcome::Agent(request) => self.carry_out_agent(request, focused),
            WindowOutcome::OpenDir(dir) => self.open_dir_editor_at(dir),
            WindowOutcome::OpenTerminal(dir) => {
                self.new_terminal_tab(Some(dir.to_string_lossy().into_owned()));
            }
            WindowOutcome::OpenFile(target) => self.open_path_editor(target),
            WindowOutcome::OpenFileAsRoot(target) => self.open_file_as_root(target),
            WindowOutcome::OpenFileBeside(target) => self.open_beside(focused, target),
            WindowOutcome::OpenInApp(app) => self.open_focused_in_app(&app, focused),
            WindowOutcome::OpenWith(kind) => self.open_focused_with(&kind, focused),
            WindowOutcome::Paste(at) => self.paste_from_history(at),
            WindowOutcome::RunCommand(id) => {
                if id != REPEAT_LAST_COMMAND {
                    self.recent.last_palette_command = Some(WindowOutcome::RunCommand(id.clone()));
                }
                self.run_command(&id, focused);
            }
            WindowOutcome::RunPageCommand(id) => {
                self.recent.last_palette_command = Some(WindowOutcome::RunPageCommand(id.clone()));
                self.run_editor_command(focused, &id);
            }
            WindowOutcome::RunTask(row) => self.choose_task(&row),
            WindowOutcome::AskReplace(replace) => self.ask_replace(replace),
            WindowOutcome::ReplaceWith(with) => self.replace_with(&with),
            WindowOutcome::RunTyped(command) => self.run_typed_command(&command),
            WindowOutcome::SaveHits(save) => self.save_hits(save),
            WindowOutcome::SaveLines(saved) => self.save_lines(saved),
            WindowOutcome::ShowBuffer(buffer) => self.show_buffer(buffer),
            WindowOutcome::TypeIntoTerminal(text) => {
                if let Some(terminal) = self.open_tabs.terminal_mut(&focused) {
                    terminal.write(text.as_bytes());
                }
            }
            WindowOutcome::Workspace(request) => self.carry_out_workspace(request),
        }
        self.dirty = true;
    }

    /// Make the file at `path` and open it as every other way into a file
    /// does, over the focused pane; a file that cannot be made says why.
    fn create_and_open(&mut self, path: PathBuf) {
        match create_file(&path) {
            Ok(()) => self.open_path_editor(OpenTarget::file(path)),
            Err(e) => self.notify(WindowNotice::CreateFailed(FileFailure {
                error: e.to_string(),
                path,
            })),
        }
    }

    /// `cd` the terminal `focused` into `dir`, quoted so its name cannot run
    /// anything, and refused when it holds a control character, which a
    /// shell's own report of where it is could carry to start a second
    /// command.
    fn change_directory(&mut self, dir: &str, focused: TabId) {
        if dir.chars().any(char::is_control) {
            return;
        }
        if let Some(terminal) = self.open_tabs.terminal_mut(&focused) {
            let escaped = dir.replace('\'', "'\\''");
            terminal.write(format!("cd '{escaped}'\n").as_bytes());
        }
    }

    fn carry_out_mux(&mut self, request: MuxRequest, focused: TabId) {
        match request {
            MuxRequest::Attach(name) => self.new_mux_tab(&name),
            MuxRequest::AttachRemote(remote) => {
                self.new_mux_tab_remote_at(&remote.host, &remote.session);
            }
            MuxRequest::Kill(name) => {
                let socket = winter_mux::server::default_socket_path();
                match winter_mux::client::MuxClient::connect(&socket) {
                    Ok(mut client) => {
                        let _ = client.kill(&name);
                        self.notify(WindowNotice::MuxKilled(name.to_string()));
                    }
                    Err(_) => self.notify(WindowNotice::MuxUnreachable),
                }
            }
            MuxRequest::New(new) => {
                // Started where the user is: the focused terminal's directory,
                // when its shell has said.
                let cwd = self
                    .open_tabs
                    .terminal(&focused)
                    .and_then(|terminal| terminal.cwd());
                self.spawn_mux_tab_at(
                    &winter_mux::server::default_socket_path(),
                    &new.name,
                    new.command.as_deref(),
                    cwd.as_deref(),
                    focused,
                );
            }
        }
    }

    fn carry_out_workspace(&mut self, request: WorkspaceRequest) {
        match request {
            WorkspaceRequest::Name(name) => self.name_workspace(&name),
            WorkspaceRequest::Remove(name) => {
                let done = self.remove_workspace(&name);
                self.report(done);
            }
            WorkspaceRequest::Switch(name) => {
                let done = self.switch_workspace(&name);
                self.report(done);
            }
        }
    }
}
