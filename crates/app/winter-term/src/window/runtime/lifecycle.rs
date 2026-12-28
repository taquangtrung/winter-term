//! Process lifecycle: construction, state persistence, quit and reload.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Instant;

use misty::{AppContext, Mods};

use crate::config::Config;
use crate::control::{self, ControlMessage, ControlRequest, SocketFile};
use crate::session::{Session, TerminalPlace};
use winter_base::edit_wait::EditWaiter;
use winter_base::wake::Waker;
use winter_model::layout::{Layout, TabId};
use winter_terminal::session::{MUX_COMMAND_PREFIX, Terminal, share_ssh_connections};

use super::jobs::Jobs;
use crate::window::appearance::SessionOverrides;
use crate::window::editor::buffers::BufferId;
use crate::window::frame::blink::Blinking;
use crate::window::frame::canvas::Textures;
use crate::window::input::focus::WindowFocus;
use crate::window::input::ime::ImeState;
use crate::window::input::sequence::PendingKeys;
use crate::window::input::sequence::{keymap_from_blocks, when_keys_of};
use crate::window::layout::open_tabs::OpenTabs;
use crate::window::layout::tabs::TabsState;
use crate::window::notice::{Failure, WindowNotice};
use crate::window::picker::PickerMemory;
use crate::window::recent::RecentLists;
use crate::window::status::status_bar_icons;
use crate::window::strip::busy::Busy;
use crate::window::strip::news::News;
use crate::window::terminal::navigation::{SearchState, VimState};
use crate::window::terminal::pointer::{PointerState, SelectionState};
use crate::window::workspace::WorkspaceState;
use crate::window::{
    App, EditorHost, GEOMETRY_SAVE_SETTLE, InputState, RuntimeState, TerminalState, WindowParts,
};

// ========================================================================
// Data Structures
// ========================================================================

/// The control socket other `winter` invocations talk to this window
/// through, and the requests it has relayed.
pub(in crate::window) struct ControlChannel {
    /// Background threads' control-channel messages (see [`crate::control`]),
    /// polled in `about_to_wait`. `None` when no control socket could be
    /// bound.
    pub(in crate::window) rx: Option<mpsc::Receiver<ControlRequest>>,
    /// This window's own control socket file, removed when the app is
    /// dropped.
    pub(in crate::window) _socket: Option<SocketFile>,
}

/// Hot reload of the config file: the watcher and its channel, when the
/// next reload is due, and what the last load got wrong.
pub(in crate::window) struct ConfigWatch {
    /// Filesystem-event receiver for the config directory: drained each
    /// `about_to_wait` tick to hot-reload as soon as a config/theme file is
    /// saved, rather than on a poll interval. `None` if the platform's watch
    /// backend failed to start, in which case hot-reload is simply disabled.
    pub(in crate::window) rx: Option<mpsc::Receiver<()>>,
    /// When the config directory, changed and since quiet, is due to be read
    /// again; `None` with nothing pending. See `reload_config_if_changed`.
    pub(in crate::window) reload_due: Option<Instant>,
    /// Owns the filesystem watch backing `rx`; never read again
    /// after construction, but must stay alive for as long as the app runs,
    /// dropping it stops event delivery.
    pub(in crate::window) _watcher: Option<notify::RecommendedWatcher>,
    /// A config diagnostic from startup, held until the window exists.
    /// A notice raised in `App::new` would start its expiry clock before GPU
    /// init and could lapse before the first frame ever paints.
    pub(in crate::window) pending_error: Option<String>,
    /// Something not understood in a config that applied from startup,
    /// held as [`Self::pending_error`] is.
    pub(in crate::window) pending_slip: Option<String>,
    /// Whether settings.darl failed to parse when last read, so what is in
    /// force is not what the file says and the settings page must not save
    /// over it.
    pub(in crate::window) settings_rejected: bool,
    /// The extensions disabled that a reload was last offered for,
    /// sorted, so the same change is offered once; `None` while what the
    /// file disables is what runs.
    pub(in crate::window) extensions_offered: Option<Vec<String>>,
}

/// The window's way out: a quit or reload asked for, and confirmed.
#[derive(Default)]
pub(in crate::window) struct ExitState {
    /// Set when the custom window-close control is clicked, drained by the mouse
    /// handler into the same quit path as a native close request.
    pub(in crate::window) requested: bool,
    /// Whether quitting has been agreed to, so asking about what it would
    /// lose is not repeated when the quit is carried out.
    pub(in crate::window) quit_confirmed: bool,
    /// Whether a reload has been agreed to over what it would lose, so the
    /// reload that follows the answer does not ask again.
    pub(in crate::window) reload_confirmed: bool,
    /// Set by the "reload" command or an incoming [`crate::control::ControlMessage::Reload`],
    /// drained in `about_to_wait` into [`App::reload`] instead of [`App::quit`].
    pub(in crate::window) reload_pending: bool,
}

// ========================================================================
// ExitState Implementations
// ========================================================================

impl ExitState {
    /// Whether a quit was asked for since this was last asked, which it no
    /// longer is.
    pub(in crate::window) fn take_requested(&mut self) -> bool {
        std::mem::take(&mut self.requested)
    }
}

// ========================================================================
// ControlChannel Implementations
// ========================================================================

impl ControlChannel {
    /// The channel for a listener just spawned.
    pub(in crate::window) fn new(
        rx: Option<mpsc::Receiver<ControlRequest>>,
        socket: Option<SocketFile>,
    ) -> Self {
        Self {
            rx,
            _socket: socket,
        }
    }
}

// ========================================================================
// ConfigWatch Implementations
// ========================================================================

impl ConfigWatch {
    /// A watch over the config as it was just loaded.
    pub(in crate::window) fn new(
        watcher: Option<notify::RecommendedWatcher>,
        rx: Option<mpsc::Receiver<()>>,
        pending_error: Option<String>,
        pending_slip: Option<String>,
        settings_rejected: bool,
    ) -> Self {
        Self {
            rx,
            reload_due: None,
            _watcher: watcher,
            pending_error,
            pending_slip,
            settings_rejected,
            extensions_offered: None,
        }
    }
}

// ========================================================================
// App: lifecycle
// ========================================================================

impl App {
    /// An app holding its first tab and pane, before any window or GPU exists.
    pub fn new() -> Self {
        let (config, config_error) = Config::load_checked();
        share_ssh_connections(config.share_ssh_connections);
        let (keymap, keymap_error) = keymap_from_blocks(&config.keybindings);
        let settings_rejected = config_error.is_some();
        let when_keys = when_keys_of(&config);
        let pending_config_error = config_error.or_else(|| config.keybindings_error.clone());
        let pending_config_slip = keymap_error
            .or_else(|| config.keybindings_warning.clone())
            .or_else(|| config.settings_warning.clone());
        // Made before the event loop is, and connected to it once it runs
        // (see `App::connect_waker`): the threads below wake the loop as
        // their messages arrive rather than leaving them for its next poll.
        let waker = Waker::default();
        let control = control::spawn_listener();
        let (config_watcher, config_watch_rx) = match crate::config::watch::spawn_watcher() {
            Some((watcher, rx)) => (Some(watcher), Some(waker.relay(rx))),
            None => (None, None),
        };
        let state = crate::config::load_state();

        Self {
            config,
            parts: WindowParts {
                tooltip: RefCell::new(
                    misty::widgets::Tooltip::new()
                        .with_placement(misty::widgets::TooltipPlacement::CenteredAbove),
                ),
                status_icons: status_bar_icons(),
                view_tree: Some(crate::window::frame::view_tree::new_view_tree()),
                ..WindowParts::default()
            },
            host: EditorHost {
                commit_companions: HashMap::new(),
                compile: Default::default(),
                debug: crate::window::debug::DebugState::new(&waker),
                tests: crate::window::testing::TestState::new(&waker),
                editor_cursor: None,
                extensions: Default::default(),
                jobs: Jobs::new(waker.clone()),
                lsp: crate::window::editor::lsp::LspState::new(&waker),
                presence: Default::default(),
                problem_walk: None,
                prompts: Default::default(),
                remote_reads: Vec::new(),
                token_inspect: None,
            },
            runtime: RuntimeState {
                picker_spin_due: None,
                capture: None,
                config_watch: ConfigWatch::new(
                    config_watcher,
                    config_watch_rx,
                    pending_config_error,
                    pending_config_slip,
                    settings_rejected,
                ),
                control: ControlChannel::new(
                    control.requests.map(|rx| waker.relay(rx)),
                    control.socket,
                ),
                exit: ExitState::default(),
                geometry_save_due: None,
                live_layout: None,
                live_layout_seen: None,
                seen_panes: Vec::new(),
                seen_headers: Vec::new(),
                seen_programs: HashMap::new(),
                last_frame_at: None,
                output_frame_due: None,
                strays: Vec::new(),
                agents: Default::default(),
                waker,
            },
            input: InputState {
                clipboards: Default::default(),
                describing: None,
                focus: WindowFocus::default(),
                ime: ImeState::default(),
                keys: PendingKeys::default(),
                layers: misty::FocusTree::new(),
                macro_state: Default::default(),
                modifiers: Mods::NONE,
                pointer: PointerState::default(),
                wheel: Default::default(),
            },
            term: TerminalState {
                broadcast: false,
                error_walk: None,
                image_blocks: Vec::new(),
                nav_resync_pending: false,
                search: SearchState::default(),
                sent_to: None,
                selection: SelectionState::default(),
                skim_origin: None,
                yank_flash: None,
            },
            dirty: true,
            progress: Default::default(),
            textures: Textures::default(),
            open_tabs: OpenTabs::default(),
            renderer: None,
            pickers: PickerMemory::new(picker_history(&state), state.picker_recency.clone()),
            recent: RecentLists::new(state.recent_dirs, state.recent_files),
            workspace: WorkspaceState::default(),
            next_tab_id: 1,
            window: None,
            gpu: None,
            keymap,
            when_keys,
            window_title: String::new(),
            overrides: SessionOverrides::default(),
            blink: Blinking::new(Instant::now()),
            tabs: TabsState::default(),
            vim: VimState::default(),
            busy: Busy::default(),
            news: News::default(),
            subagents: Default::default(),
        }
    }
    /// Let the threads feeding this app wake misty's event loop, through
    /// `waker`, when they have news.
    pub(in crate::window) fn connect_waker(
        &mut self,
        waker: misty::Waker<crate::window::WindowMessage>,
    ) {
        self.pickers.waker = Some(waker.clone());
        self.runtime.waker.connect(move || waker.wake());
        self.runtime.waker.share();
    }

    /// Act on every request the control socket has delivered since the last
    /// tick, not one per tick: two `winter --edit-wait` calls arriving
    /// together (a rebase opening its files) are both answered now.
    pub(in crate::window) fn serve_control_requests(&mut self) {
        let requests: Vec<ControlRequest> = match &self.runtime.control.rx {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for request in requests {
            match request.message {
                // Answered on the listener's thread, never delivered here.
                ControlMessage::Diagnose => {}
                ControlMessage::AgentReport(report) => self.take_agent_report(&report),
                ControlMessage::Reload => self.runtime.exit.reload_pending = true,
                ControlMessage::Edit { path } => {
                    self.open_waited_editor(path, EditWaiter::new(request.stream));
                    self.dirty = true;
                }
                ControlMessage::Workspace(command) => {
                    let answer = self.answer_workspace_command(command);
                    crate::control::answer_workspace(request.stream, &answer);
                }
            }
        }
    }

    /// Save the window's geometry.
    pub(in crate::window) fn save_app_state(&mut self) {
        self.update_app_state(|_| {});
        // Dir's walked totals, so the next start shows them at once.
        if let Err(e) = winter_dir::save_kept_sizes() {
            eprintln!("winter: could not keep the directory sizes: {e}");
        }
    }

    /// Save the window's geometry over the state on disk, after `update` has
    /// changed it. The histories written are the ones on disk, which every
    /// window adds to: this window's own copies may be older, and writing
    /// them would erase what another window recorded since.
    pub(in crate::window) fn update_app_state(
        &mut self,
        update: impl FnOnce(&mut crate::config::AppState),
    ) {
        // Whatever geometry was waiting to be written is written now.
        self.runtime.geometry_save_due = None;
        let mut state = crate::config::load_state();
        update(&mut state);
        // In logical pixels, as misty opens a window.
        let geometry = self.window.as_ref().and_then(|w| w.geometry());
        let window_size = geometry.map(|g| (g.size.width, g.size.height));
        let window_position = geometry.and_then(|g| g.position).map(|p| (p.x, p.y));
        state.window_size = window_size;
        state.window_position = window_position;
        crate::config::save_state(&state);
    }

    /// Toggle token and scope inspection on `focused`.
    pub(in crate::window) fn toggle_token_inspect(&mut self, focused: TabId) {
        if self.host.token_inspect == Some(focused) {
            self.dismiss_token_inspect();
        } else {
            self.dismiss_token_inspect();
            self.host.token_inspect = Some(focused);
            if let Some(slot) = self.open_tabs.page_mut(&focused) {
                let _ = slot.page.run_command(winter_model::editor::SHOW_SCOPES);
            }
            self.dirty = true;
        }
    }

    /// Dismiss token inspection if currently showing on any tab.
    pub(in crate::window) fn dismiss_token_inspect(&mut self) {
        if let Some(tab) = self.host.token_inspect.take() {
            if let Some(slot) = self.open_tabs.page_mut(&tab) {
                let _ = slot.page.run_command(winter_model::editor::HIDE_SCOPES);
            }
            self.dirty = true;
        }
    }
    /// A snapshot of the window as it is now, in the workspace it is in.
    pub(in crate::window) fn capture_session(&self) -> Session {
        self.capture_session_of(&self.tabs.layout, self.workspace.active.clone())
    }

    /// A snapshot of `layout` and the tabs in it, in `workspace`: the
    /// window's own, or a workspace's put aside.
    pub(in crate::window) fn capture_session_of(
        &self,
        layout: &Layout,
        workspace: Option<String>,
    ) -> Session {
        let mut editors = self.editor_sessions_in(layout);
        // The buried buffers are the window's, saved with its own layout.
        if std::ptr::eq(layout, &self.tabs.layout) {
            editors.extend(self.buried_sessions());
        }
        // The views' state in front is the views'; a workspace put aside
        // keeps its own.
        let views = match std::ptr::eq(layout, &self.tabs.layout) {
            true => self.views_session(),
            false => workspace
                .as_ref()
                .and_then(|name| self.workspace.parked_views.get(name).cloned())
                .unwrap_or_default(),
        };
        Session::capture(layout, &self.terminal_map_in(layout), editors, workspace)
            .with_docks(self.docks_session())
            .with_views(views)
    }

    /// What the next start restores: the window as it is now, with the
    /// terminals no pane holds that go on running without it.
    fn session_to_restore(&self) -> Session {
        // A buried or Floating Terminal whose program runs in a mux
        // session goes on running there: it comes back attached to it,
        // put away though it showed.
        let mux = self
            .placed_terminals()
            .into_iter()
            .filter(|(_, terminal, _)| terminal.shell_command().starts_with(MUX_COMMAND_PREFIX))
            .map(|(tab, terminal, place)| (tab, terminal, place.put_away()))
            .collect::<Vec<_>>();
        self.capture_session().with_placed(&mux)
    }

    /// Keeps the copy of the layout a crash leaves the next start: written a
    /// moment after the window's tabs or panes changed, while
    /// `restore-session` is on. Returns when it is next due.
    pub(in crate::window) fn keep_live_layout(&mut self, now: Instant) -> Option<Instant> {
        if !self.config.restore_session {
            self.runtime.live_layout.as_mut()?.forget();
            self.runtime.live_layout_seen = None;
            return None;
        }
        let frame = self.runtime.last_frame_at;
        if self.runtime.live_layout.is_some() && self.runtime.live_layout_seen != frame {
            self.runtime.live_layout_seen = frame;
            let arrangement = self.arrangement();
            self.runtime.live_layout.as_mut()?.note(arrangement, now);
        }
        if self.runtime.live_layout.as_mut()?.take_due(now) {
            // Workspaces put aside are restored from their own files.
            if !self.workspace.parked.is_empty() {
                self.save_open_workspaces();
            }
            let session = self.session_to_restore();
            if let Err(e) = self.runtime.live_layout.as_mut()?.write(&session) {
                eprintln!("winter: could not keep a copy of the layout: {e}");
            }
        }
        self.runtime.live_layout.as_ref()?.due()
    }

    /// How the window is arranged, as text that differs whenever a tab, a
    /// pane, or a panel does.
    fn arrangement(&self) -> String {
        let layouts: Vec<_> = std::iter::once(self.layout())
            .chain(self.workspace.parked.values())
            .map(|layout| {
                let owners: Vec<_> = layout
                    .members()
                    .iter()
                    .map(|tab| self.open_tabs.owner_of(tab))
                    .collect();
                (layout.export_tree(), layout.focused(), owners)
            })
            .collect();
        let unplaced = (self.parts.floating.tabs(), self.open_tabs.buried());
        let window = (self.docks_session(), &self.workspace.active);
        format!("{:?}", (layouts, unplaced, window))
    }

    /// The terminals of the tabs in `layout`, by tab.
    fn terminal_map_in(&self, layout: &Layout) -> HashMap<TabId, &Terminal> {
        let mut terminals = self.open_tabs.terminal_map();
        terminals.retain(|tab, _| layout.contains(*tab));
        terminals
    }

    /// Quit, where something done since quitting was last looked for asked
    /// to (closing the last tab, the close control). Says whether it did.
    pub(in crate::window) fn quit_if_requested(
        &mut self,
        cx: &mut AppContext<'_, crate::window::WindowMessage>,
    ) -> bool {
        let requested = self.runtime.exit.take_requested();
        if requested {
            self.quit(cx);
        }
        requested
    }

    /// Persist the session and exit the event loop. Shared by the native close
    /// request and the custom window-close control.
    pub(in crate::window) fn quit(
        &mut self,
        cx: &mut AppContext<'_, crate::window::WindowMessage>,
    ) {
        // Edits on no disk, or a program that would be ended with the window,
        // are asked about first. The answer comes back as a quit that has
        // already been agreed to.
        if !self.runtime.exit.quit_confirmed && self.ask_before_quitting() {
            return;
        }
        // A workspace keeps its layout whether or not the next start restores
        // one: going back to it later finds it as it was left.
        self.save_open_workspaces();
        if self.config.restore_session {
            let saved = self.session_to_restore().save();
            // The window is going: there is no status bar left to say it in.
            if let Err(e) = saved {
                eprintln!("winter: could not save the session: {e}");
            } else if let Some(live) = &mut self.runtime.live_layout {
                live.forget();
                live.forget_left();
            }
        }
        self.save_app_state();
        winter_text::drop_recovery_copies();
        self.leave_agents(cx);
        self.leave_terminal_sessions();
        self.open_tabs.clear_terminals();
        cx.exit();
    }
    /// Replace this window with the binary now on disk, keeping the session.
    ///
    /// On Unix the process replaces its own image (`exec`), so the programs in
    /// its panes stay its children with their ptys open, and the new image
    /// takes them over with what each screen showed; see [`Session::save_handover`].
    /// If the new binary cannot be started the window stays as it is. Where
    /// that is not possible the session is saved, a fresh instance is started,
    /// and this one exits, so the programs end and are started again.
    #[cfg_attr(unix, allow(unused_variables))]
    pub(in crate::window) fn reload(
        &mut self,
        cx: &mut AppContext<'_, crate::window::WindowMessage>,
    ) {
        // What a reload would lose is asked about first, as a quit asks; the
        // answer comes back as a reload that has been agreed to.
        if !std::mem::take(&mut self.runtime.exit.reload_confirmed) && self.ask_before_reloading() {
            return;
        }
        self.save_open_workspaces();
        self.save_app_state();
        #[cfg(unix)]
        {
            self.exec_into_new_binary();
        }
        #[cfg(not(unix))]
        {
            let _ = self.capture_session().save();
            if let Some(live) = &mut self.runtime.live_layout {
                live.forget();
            }
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe)
                    .args(relaunch_args())
                    .spawn();
            }
            self.open_tabs.clear_terminals();
            cx.exit();
        }
    }

    /// The Unix half of [`App::reload`]. Returns only when the new binary could
    /// not be started.
    #[cfg(unix)]
    fn exec_into_new_binary(&mut self) {
        use std::os::unix::process::CommandExt;

        let Some(exe) = winter_terminal::session::runnable_current_exe() else {
            self.notify(WindowNotice::ReloadNoBinary);
            return;
        };
        // Once this image is replaced, a new one that cannot start takes every
        // program with it. A binary that does not even answer `--version` (half
        // written by a build still running, a missing library) is caught here,
        // before anything is handed over.
        if let Err(problem) = probe_binary(&exe) {
            self.notify(WindowNotice::ReloadWontRun(Failure {
                error: problem.to_string(),
                what: exe.display().to_string(),
            }));
            return;
        }
        // What the programs have already written belongs on the screen that is
        // copied, not in a channel that goes with this image.
        for (_, terminal) in self.open_tabs.terminals_mut() {
            terminal.drain_output();
        }
        // Only the window's own layout is handed over: the programs of a
        // workspace put aside end with this image, and that workspace opens
        // as just saved when next switched to.
        let placed = self.placed_terminals();
        let saved = Session::save_handover(
            &self.tabs.layout,
            &self.terminal_map_in(&self.tabs.layout),
            &placed,
            self.editor_sessions(),
            self.workspace.active.clone(),
            self.docks_session(),
            self.views_session(),
        );
        if let Err(e) = saved {
            self.take_back_handover();
            self.notify(WindowNotice::ReloadSaveFailed(e.to_string()));
            return;
        }
        let (handover, announced) = crate::session::handover_env();
        // The time spent is this image's to tell: the new one begins afresh.
        crate::watchdog::log_period(|| self.held());
        let error = std::process::Command::new(&exe)
            .args(relaunch_args())
            .env(handover, announced)
            .exec();
        self.take_back_handover();
        self.notify(WindowNotice::ReloadStartFailed(Failure {
            error: error.to_string(),
            what: exe.display().to_string(),
        }));
    }

    /// The terminals no pane holds, each with where it goes back to: every
    /// buried one, and every Floating Terminal. A reload carries them all
    /// over; a quit, those in a mux session.
    fn placed_terminals(&self) -> Vec<(TabId, &Terminal, TerminalPlace)> {
        let buried = self.open_tabs.buried().into_iter().filter_map(|buffer| {
            let terminal = self.open_tabs.terminal_of(buffer)?;
            Some((self.saved_id_of(buffer), terminal, TerminalPlace::Buried))
        });
        // In the strip's order; the one shown is the tab in front.
        let shown = self.floating_terminal_shown();
        let floating = self
            .parts
            .floating
            .tabs()
            .into_iter()
            .filter_map(move |tab| {
                let terminal = self.open_tabs.terminal(&tab)?;
                let place = TerminalPlace::Floating {
                    shown: shown == Some(tab),
                };
                Some((tab, terminal, place))
            });
        buried.chain(floating).collect()
    }

    /// The id buried buffer `buffer` is saved under in a session: past every
    /// tab's, so it names none of the layout's, and its own, as no two
    /// buffers share an id.
    pub(in crate::window) fn saved_id_of(&self, buffer: BufferId) -> TabId {
        TabId(self.next_tab_id + buffer.0)
    }

    /// Undo a handover whose `exec` will not happen: each program's PTY is
    /// closed on exec again, so it does not leak into every program this
    /// process starts from now on and outlive its tab.
    #[cfg(unix)]
    fn take_back_handover(&mut self) {
        for (_, terminal) in self.open_tabs.terminals_mut() {
            terminal.take_back();
        }
    }
}

/// How long the new binary has to answer `--version` before a reload gives up
/// on it.
#[cfg(unix)]
const RELOAD_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Run `exe --version` and say what is wrong if it does not answer in time
/// and cleanly: the cheapest check that the binary a reload is about to
/// become can start at all.
#[cfg(unix)]
fn probe_binary(exe: &std::path::Path) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = std::time::Instant::now() + RELOAD_PROBE_TIMEOUT;
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => return Err(format!("`--version` failed ({status})")),
            None if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("`--version` did not answer".to_string());
            }
            None => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
}

// ========================================================================
// RuntimeState
// ========================================================================

impl RuntimeState {
    /// Note that the window moved or was resized at `now`: its geometry is
    /// written once it has held still for [`GEOMETRY_SAVE_SETTLE`].
    pub(in crate::window) fn note_geometry_change(&mut self, now: Instant) {
        self.geometry_save_due = Some(now + GEOMETRY_SAVE_SETTLE);
    }

    /// Whether the geometry is due to be written by `now`, spending the
    /// deadline if it is.
    pub(in crate::window) fn take_geometry_save_due(&mut self, now: Instant) -> bool {
        self.geometry_save_due.take_if(|due| *due <= now).is_some()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What a reload starts the new image with: this one's arguments, and the
/// profile flag exactly when profiling is on now, however it was turned on.
fn relaunch_args() -> Vec<std::ffi::OsString> {
    let flag = crate::diagnose::PROFILE_FLAG;
    let mut args: Vec<std::ffi::OsString> = std::env::args_os()
        .skip(1)
        .filter(|arg| arg != flag)
        .collect();
    if crate::diagnose::profiling() {
        args.insert(0, flag.into());
    }
    args
}

/// Each picker's earlier queries as the saved state left them: the command
/// palette's taken from the history the palette used to keep alone, until
/// its own has any.
fn picker_history(state: &crate::config::AppState) -> misty::picker::History {
    let mut history = state.picker_history.clone();
    if history.of(COMMANDS).is_empty() {
        for query in state.palette_history.iter().rev() {
            history.record(COMMANDS, query);
        }
    }
    history
}

/// The command palette's name, its history's.
const COMMANDS: &str = "commands";

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::session::live::LiveLayout;
    use winter_model::input::Action;

    #[test]
    fn test_window_geometry_is_written_once_it_settles_not_on_every_move() {
        // Regression: every move and resize event wrote and flushed the
        // state file on the event-loop thread, dozens of times a second.
        let mut app = App::new();
        let start = Instant::now();
        app.runtime.note_geometry_change(start);
        app.runtime
            .note_geometry_change(start + GEOMETRY_SAVE_SETTLE / 2);
        assert!(
            !app.runtime
                .take_geometry_save_due(start + GEOMETRY_SAVE_SETTLE),
            "a move since pushed the write back"
        );
        let settled = start + GEOMETRY_SAVE_SETTLE * 2;
        assert!(app.runtime.take_geometry_save_due(settled));
        assert!(!app.runtime.take_geometry_save_due(settled), "written once");
    }

    #[cfg(unix)]
    #[test]
    fn test_a_reload_target_must_answer_version_before_anything_is_handed_over() {
        assert_eq!(probe_binary(std::path::Path::new("/bin/true")), Ok(()));
        assert!(probe_binary(std::path::Path::new("/bin/false")).is_err());
        assert!(probe_binary(std::path::Path::new("/nonexistent/winter")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn test_a_reload_carries_the_buried_terminals_and_every_floating_one() {
        use crate::window::test_support::{app_pane_and_id, idle_terminal};
        let (mut app, pane) = app_pane_and_id();
        let buried = app.alloc_tab_id();
        app.open_tabs.insert_terminal(buried, idle_terminal());
        let buffer = app.open_tabs.buffer_of(&buried).expect("a terminal");
        app.open_tabs.bury(buried);
        app.show_floating_terminal(idle_terminal());
        let floating = app.floating_terminal_shown().expect("shown");
        // A buried terminal has no tab: it is saved under an id past every
        // tab's.
        let buried = app.saved_id_of(buffer);

        let places: Vec<(TabId, TerminalPlace)> = app
            .placed_terminals()
            .into_iter()
            .map(|(tab, _, place)| (tab, place))
            .collect();
        assert!(
            places.contains(&(buried, TerminalPlace::Buried)),
            "{places:?}"
        );
        // It showed, so the reload shows it again; a quit puts it away.
        let afloat = TerminalPlace::Floating { shown: true };
        assert!(places.contains(&(floating, afloat.clone())), "{places:?}");
        let put_away = TerminalPlace::Floating { shown: false };
        assert_eq!(afloat.put_away(), put_away);
        assert!(
            places.iter().all(|(tab, _)| *tab != pane),
            "the layout's own go as before"
        );
    }

    #[test]
    fn test_app_default_has_one_pane() {
        let app = App::new();
        assert_eq!(app.layout().shown_tabs(), vec![TabId(0)]);
        assert!(app.open_tabs.terminals().next().is_none());
    }

    #[test]
    fn test_run_command_action_dispatches_the_same_effect_as_the_palette() {
        // A chord bound to a palette-only command reaches the app as
        // `Action::RunCommand`; `handle_action` must forward it to
        // `run_command` so the effect matches selecting it from the palette.
        let mut app = App::new();
        let focused = app.layout().focused();
        app.handle_action(Action::RunCommand("new_mux_session".to_string()), focused);
        assert_eq!(app.parts.picker().map(|p| p.id()), Some("mux_new"));
    }

    #[test]
    fn test_a_changed_layout_is_kept_for_the_next_start_and_a_quiet_window_writes_nothing() {
        let folder = std::env::temp_dir().join(format!("winter-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut app = App::new();
        app.config.restore_session = true;
        app.runtime.live_layout = Some(LiveLayout::new(folder.clone()));
        let start = Instant::now();
        app.runtime.last_frame_at = Some(start);
        let due = app.keep_live_layout(start).expect("a new window is kept");
        assert_eq!(app.keep_live_layout(due), None, "written, then quiet");
        let later = due + Duration::from_secs(1);
        app.runtime.last_frame_at = Some(later);
        assert_eq!(app.keep_live_layout(later), None, "a frame changed no tab");

        app.open_settings();
        app.runtime.last_frame_at = Some(later + Duration::from_secs(1));
        let due = app.keep_live_layout(later).expect("a tab more");
        app.keep_live_layout(due);
        app.config.restore_session = false;
        assert_eq!(app.keep_live_layout(due), None);
        let left = std::fs::read_dir(&folder).expect("made").count();
        assert_eq!(left, 0, "turned off, nothing stays");
        let _ = std::fs::remove_dir_all(folder);
    }
}
