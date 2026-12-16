//! The window's language servers: started when the user asks (or for a
//! language `lsp { auto-start }` names), handed to every editor, and what
//! they say passed on to the editors it is for.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use super::extension_inline::InlineOffers;
use super::extension_servers::ExtensionServers;
use crate::window::App;
use crate::window::editor::buffers::{BufferId, Owner};
use misty::picker::{Resume, Row, RowKey};
use winter_base::wake::Waker;
use winter_lsp::servers::{self, Server};
use winter_lsp::{Event, Hub, Incoming, ServerId};
use winter_model::editor::EditorOutcome;
use winter_text::TextEditor;

use crate::window::editor::notice::{
    Exited, HostNotice, Installed, Installing, NoInstaller, Serving,
};
use crate::window::picker::WindowOutcome;
use crate::window::picker::sources::{Entry, Listing};

// ========================================================================
// Constants
// ========================================================================

/// The environment variable naming the toolchain Winter itself was run
/// under (by `cargo run`), left out of a server's and an installer's own so
/// rustup's proxies pick the project's.
const RUSTUP_TOOLCHAIN: &str = "RUSTUP_TOOLCHAIN";

// ========================================================================
// Data Structures
// ========================================================================

/// The servers running, and what the window has done with them.
pub(in crate::window) struct LspState {
    /// The servers' generation and the count of editors they were last
    /// handed to, so they are handed over again only when either moves.
    handed: (u64, usize),
    pub(super) hub: Hub,
    /// The servers extensions run, through the same hub.
    pub(super) extension_servers: ExtensionServers,
    /// What the extensions' inline sources offer.
    pub(super) inline_offers: InlineOffers,
    /// The servers that have said they are ready, so one that stops before
    /// it is can be said to be perhaps not installed.
    ready: HashSet<ServerId>,
    /// The languages and projects a server was started for unasked, so one
    /// that will not start is not tried again on every frame.
    tried: HashSet<(String, PathBuf)>,
    /// The project each language's server would serve from each directory,
    /// worked out once: finding it searches `PATH` and every directory up
    /// from the file, which on every frame was a stream of system calls.
    roots: HashMap<(String, PathBuf), PathBuf>,
}

// ========================================================================
// LspState Implementations
// ========================================================================

impl LspState {
    /// No servers, their messages waking the loop through `waker`.
    pub(in crate::window) fn new(waker: &Waker) -> Self {
        let (to, from) = mpsc::channel();
        Self {
            handed: (0, 0),
            hub: Hub::new(to, waker.relay(from)),
            extension_servers: ExtensionServers::default(),
            inline_offers: InlineOffers::default(),
            ready: HashSet::new(),
            roots: HashMap::new(),
            tried: HashSet::new(),
        }
    }

    /// Forget the projects worked out for each language and the servers
    /// that would not start, once the servers settings list have changed.
    pub(in crate::window) fn forget_plans(&mut self) {
        self.roots.clear();
        self.tried.clear();
    }

    /// What the busiest server is doing, for the status bar.
    pub(in crate::window) fn busy(&self) -> Option<winter_lsp::Busy> {
        self.hub.busy()
    }

    /// Ask the busiest server to cancel its work, where it said it may be.
    pub(in crate::window) fn cancel_busy(&self) -> bool {
        self.hub.cancel_busy()
    }
}

// ========================================================================
// App: language servers
// ========================================================================

impl App {
    /// Start the server for the file in front, which every editor of the
    /// project's files is handed once it is ready.
    pub(in crate::window) fn start_lsp(&mut self) {
        let Some((language, path)) = self.lsp_subject() else {
            self.notify(HostNotice::NotLocalFile);
            return;
        };
        if let Some(port) = self.host.lsp.hub.serving(&language, &path) {
            self.notify(HostNotice::LspAlreadyServes(Serving {
                root: port.root().to_path_buf(),
                server: port.name().to_string(),
            }));
            return;
        }
        self.start_server(&language, &path);
    }

    /// Stop the server serving the file in front, or every server where
    /// none serves it.
    pub(in crate::window) fn stop_lsp(&mut self) {
        let serving = self
            .lsp_subject()
            .and_then(|(language, path)| self.host.lsp.hub.serving(&language, &path).cloned());
        match serving {
            Some(port) => {
                self.host.lsp.hub.stop(port.id());
                self.notify(HostNotice::LspStopped(port.name().to_string()));
            }
            None => {
                // A server an extension runs reads every file, is no
                // language server, and is left running.
                let running: Vec<_> = self
                    .host
                    .lsp
                    .hub
                    .ports()
                    .into_iter()
                    .filter(|port| !port.is_everywhere())
                    .collect();
                if running.is_empty() {
                    self.notify(HostNotice::LspNoneRunning);
                    return;
                }
                for port in running {
                    self.host.lsp.hub.stop(port.id());
                }
                self.notify(HostNotice::LspStoppedAll);
            }
        }
        self.hand_servers_over();
    }

    /// Stop the server serving the file in front and start it again.
    pub(in crate::window) fn restart_lsp(&mut self) {
        let Some((language, path)) = self.lsp_subject() else {
            self.notify(HostNotice::NotLocalFile);
            return;
        };
        if let Some(port) = self.host.lsp.hub.serving(&language, &path).cloned() {
            self.host.lsp.hub.stop(port.id());
        }
        self.start_server(&language, &path);
    }

    /// Say which servers are running and what each is doing.
    pub(in crate::window) fn show_lsp_status(&mut self) {
        let lines = self.host.lsp.hub.summary();
        match lines.is_empty() {
            true => self.notify(HostNotice::LspNoneRunningStatus),
            false => self.notify(HostNotice::LspStatus(lines)),
        }
    }

    /// Offer the servers of the file in front's language, or every server
    /// where the tab in front is no file, each saying whether it is
    /// installed and what installs it.
    pub(in crate::window) fn offer_server_installs(&mut self) {
        let language = self.lsp_subject().map(|(language, _)| language);
        let offered: Vec<&Server> = self
            .config
            .lsp
            .servers
            .iter()
            .filter(|server| {
                language
                    .as_ref()
                    .is_none_or(|language| server.serves(language))
            })
            .collect();
        let title = match &language {
            Some(language) => format!("Language servers for {language}"),
            None => "Language servers".to_string(),
        };
        if offered.is_empty() {
            self.notify(HostNotice::LspNoneKnown(language.unwrap_or_default()));
            return;
        }
        let mut listing = Listing::new("lsp-servers", title)
            .placeholder("Server name")
            .resume(Resume::Never);
        for server in offered {
            let note = match (server.is_installed(), server.install_command()) {
                (true, _) => "installed".to_string(),
                (false, Some(command)) => format!("installs with {}", command.join(" ")),
                (false, None) => "nothing here installs it".to_string(),
            };
            let row = Row::new(RowKey(0), server.name.clone()).with_description(note);
            listing.push(Entry::new(
                row,
                WindowOutcome::InstallServer(server.name.clone()),
            ));
        }
        self.open_picker(Box::new(listing));
    }

    /// Put the server `name` first for its languages, saving that to
    /// `settings.darl`, and install it in a terminal tab where it is not.
    pub(in crate::window) fn install_server(&mut self, name: &str) {
        let Some(server) = self
            .config
            .lsp
            .servers
            .iter()
            .find(|server| server.name == name)
            .cloned()
        else {
            return;
        };
        let languages = server.languages.join(", ");
        if self.config.lsp.prefer_server(name) {
            self.save_settings();
        }
        if server.is_installed() {
            self.notify(HostNotice::Installed(Installed {
                languages,
                name: name.to_string(),
            }));
            return;
        }
        let Some(command) = server.install_command() else {
            let tried: Vec<String> = server
                .install
                .iter()
                .filter_map(|command| command.first().cloned())
                .collect();
            self.notify(match tried.is_empty() {
                true => HostNotice::LspNoInstall(name.to_string()),
                false => HostNotice::LspNoInstaller(NoInstaller {
                    name: name.to_string(),
                    tried,
                }),
            });
            return;
        };
        // Run in the file's directory, so a toolchain the project pins
        // (rustup's `rust-toolchain.toml`) is the one installed into.
        let dir = self
            .lsp_subject()
            .and_then(|(_, path)| path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| self.focused_start_dir());
        let (program, args) = command
            .split_first()
            .expect("an install command has a program");
        let mut builder = winter_pty::CommandBuilder::new(program);
        builder.args(args);
        builder.cwd(&dir);
        builder.env_remove(RUSTUP_TOOLCHAIN);
        self.spawn_command_tab(builder, program);
        self.notify(HostNotice::Installing(Installing {
            command: command.join(" "),
            name: name.to_string(),
        }));
    }

    /// Pass on what the servers said, hand the editors the servers running,
    /// and start the servers settings start unasked. Says whether anything
    /// needs drawing again.
    pub(in crate::window) fn deliver_lsp(&mut self) -> bool {
        let said = self.host.lsp.hub.drain();
        let any = !said.is_empty();
        for incoming in said {
            if !self.extension_server_heard(&incoming) {
                self.pass_on(incoming);
            }
        }
        self.tell_extension_servers();
        self.hand_servers_over();
        self.auto_start_servers();
        any
    }

    /// The language and the file of the tab in front, where it is a file a
    /// server could read.
    fn lsp_subject(&self) -> Option<(String, PathBuf)> {
        let focused = self.layout().focused();
        self.open_tabs
            .page(&focused)?
            .page
            .with_kind(TextEditor::lsp_subject)
            .flatten()
    }

    /// Start the server for `path`, written in `language`, saying so.
    fn start_server(&mut self, language: &str, path: &std::path::Path) {
        let started = servers::plan(language, path, &self.config.lsp.servers)
            .and_then(|plan| self.host.lsp.hub.start(&plan).map(|port| (port, plan)));
        match started {
            Ok((port, plan)) => {
                self.notify(HostNotice::LspStarting(Serving {
                    root: plan.root.clone(),
                    server: port.name().to_string(),
                }));
            }
            Err(why) => self.notify(HostNotice::LspStartFailed(why.to_string())),
        }
    }

    /// Hand every editor the servers running, where they or the editors
    /// have changed since last time.
    fn hand_servers_over(&mut self) {
        let generation = self.host.lsp.hub.generation();
        let editors = self.open_tabs.editor_buffers().count();
        if self.host.lsp.handed == (generation, editors) {
            return;
        }
        self.host.lsp.handed = (generation, editors);
        let ports = self.host.lsp.hub.ports();
        for slot in self.open_tabs.buffers_mut() {
            slot.editor
                .get_mut()
                .with_kind_mut(|text: &mut TextEditor| text.connect_lsp(generation, &ports));
        }
    }

    /// Start the server of each language settings start unasked, for the
    /// open files written in one.
    fn auto_start_servers(&mut self) {
        if self.config.lsp.auto_start.is_empty() {
            return;
        }
        let wanted: Vec<(String, PathBuf)> = self
            .open_tabs
            .editor_buffers()
            .filter_map(|(_, held)| {
                held.editor
                    .borrow()
                    .with_kind(TextEditor::lsp_subject)
                    .flatten()
            })
            .filter(|(language, _)| self.config.lsp.auto_start.contains(language))
            .collect();
        for (language, path) in wanted {
            if self.host.lsp.hub.serving(&language, &path).is_some() {
                continue;
            }
            let dir = path
                .parent()
                .map_or_else(|| path.clone(), Path::to_path_buf);
            let key = (language.clone(), dir);
            let root = match self.host.lsp.roots.get(&key) {
                Some(root) => root.clone(),
                None => {
                    let root = servers::plan(&language, &path, &self.config.lsp.servers)
                        .map_or_else(|_| path.clone(), |plan| plan.root);
                    self.host.lsp.roots.insert(key, root.clone());
                    root
                }
            };
            if self.host.lsp.tried.insert((language.clone(), root)) {
                self.start_server(&language, &path);
            }
        }
    }

    /// The program the running language server `server` runs as.
    pub(in crate::window) fn server_name(&self, server: ServerId) -> Option<String> {
        let ports = self.host.lsp.hub.ports();
        let port = ports.into_iter().find(|port| port.id() == server)?;
        Some(port.name().to_string())
    }

    /// Pass one message on: what the window says itself, and what goes to
    /// the editors, the one in front first. An answer or an edit is acted
    /// on by the first editor it is for.
    fn pass_on(&mut self, incoming: Incoming) {
        let name = self
            .server_name(incoming.server)
            .unwrap_or_else(|| "language server".to_string());
        match &incoming.event {
            Event::Ready => {
                self.host.lsp.ready.insert(incoming.server);
                self.notify(HostNotice::LspReady(name));
            }
            Event::Exited(why) => match self.host.lsp.ready.remove(&incoming.server) {
                true => self.notify(HostNotice::LspExited(Exited {
                    name,
                    why: why.to_string(),
                })),
                false => self.notify(HostNotice::LspExitedEarly(Exited {
                    name,
                    why: why.to_string(),
                })),
            },
            Event::Message(text) => self.notify(HostNotice::LspSaid(text.clone())),
            Event::Progress(_) | Event::OpenUrl(_) | Event::Status { .. } => self.dirty = true,
            Event::Answer { .. } | Event::ApplyEdit(_) | Event::Diagnostics(_) => {
                let once = !matches!(incoming.event, Event::Diagnostics(_));
                // Problems, shown, lists what the store now holds on the
                // frame this asks for, whatever editor takes it.
                if !once {
                    self.dirty = true;
                }
                // Every text buffer, shown or buried, the focused one first.
                let focused = self.open_tabs.buffer_of(&self.layout().focused());
                let mut buffers: Vec<BufferId> = self
                    .open_tabs
                    .editor_buffers()
                    .map(|(buffer, _)| buffer)
                    .collect();
                buffers.sort_by_key(|buffer| Some(*buffer) != focused);
                for buffer in buffers {
                    let owner = Owner::Buffer(buffer);
                    let Some(outcome) = self.open_tabs.owner_page_mut(owner).and_then(|slot| {
                        slot.page
                            .with_kind_mut(|text: &mut TextEditor| text.on_lsp(&incoming))
                    }) else {
                        continue;
                    };
                    if outcome == EditorOutcome::Ignored {
                        continue;
                    }
                    self.act_on_owner_outcome(owner, outcome);
                    self.dirty = true;
                    if once {
                        break;
                    }
                }
            }
        }
    }
}
