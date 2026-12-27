//! Managed agents (see `docs/design/agent-workspace.md`): `Agent: New`
//! starts an agent on a branch and in a worktree of its own, in a mux
//! session that keeps it running when its tab closes and when Winter quits,
//! and `Agent: List` shows every agent, running or stopped, opening a stopped
//! one again with its resume line. `Agent: Manage` moves an agent started
//! by hand onto a branch of its own (see [`manage`]), and a mux server of
//! another version is restarted once the user says so (see [`server`]).
//!
//! Git and the mux server are asked on a thread of its own, since a worktree
//! can take seconds to check out: it hands back what it found
//! ([`Done`]) and wakes the window, which starts the session and opens its
//! tab. Nothing is kept between runs: the record is rebuilt from the
//! worktrees and the sessions each time (see [`record`]).

mod land;
mod manage;
pub(in crate::window) mod model;
pub(in crate::window) mod overview;
mod page;
mod record;
mod server;
mod status;
pub(in crate::window) mod subagents;
mod terminals;
pub(in crate::window) mod tmux;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use misty::picker::{Row, RowKey};
use winter_base::wake::wake_window;
use winter_model::layout::TabId;
use winter_model::path::abbreviate_home;
use winter_mux::protocol::SessionInfo;

pub(in crate::window) use land::{AgentAction, Allowed};
use model::{Standing, TabPlace, agent_icon_kind};
use page::Work;
pub(in crate::window) use page::{AgentsPage, KEY_TABLES};
pub(in crate::window) use record::Agent;
use record::DEFAULT_WORKTREES;
use server::ensure_mux_server;
pub(in crate::window) use status::AgentStates;
use tmux::{TmuxAnswer, TmuxTarget};

use super::App;
use super::editor::buffers::{BufferId, Owner};
use super::notice::WindowNotice;
use super::picker::sources::listing::ListingAction;
use super::picker::sources::{Entry, IconRow, Listing};
use super::picker::{AgentRequest, WindowOutcome};
use crate::config::AgentKind;
use misty::picker::ActionId;

// ========================================================================
// Constants
// ========================================================================

/// The thread git and the mux server are asked on.
const THREAD_NAME: &str = "winter agents";

/// How long the mux server has to answer the handshake, or what sessions
/// it holds.
const MUX_WAIT: Duration = Duration::from_millis(500);

/// What git runs with here: never rewriting the index, never asking for a
/// password, and in plain words.
const GIT_ENV: [(&str, &str); 3] = [
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("LC_ALL", "C"),
];

/// The pickers' ids and titles.
const NEW_PICKER: &str = "new_agent";
const NEW_TITLE: &str = "Agent: run which agent";
const LIST_PICKER: &str = "list_agents";
const LIST_TITLE: &str = "Agents: Enter shows or opens again";

/// What the row of a session whose worktree is gone says, which `Enter`
/// ends.
const NO_WORKTREE: &str = "worktree gone: Enter ends it";

/// The last row of the list, which starts another agent.
const NEW_AGENT_ROW: &str = "New Agent…";

/// What an agent's row offers besides showing it, in this order.
const ROW_ACTIONS: [ListingAction; 4] = [
    ListingAction {
        button: None,
        id: ActionId("review_agent"),
        title: "Review",
    },
    ListingAction {
        button: None,
        id: ActionId("merge_agent"),
        title: "Merge",
    },
    ListingAction {
        button: None,
        id: ActionId("discard_agent"),
        title: "Discard",
    },
    ListingAction {
        button: None,
        id: ActionId("stop_agent"),
        title: "Stop",
    },
];

// ========================================================================
// Data Structures
// ========================================================================

/// An agent as the agent list and the overview show it.
pub(in crate::window) struct AgentRow {
    /// What its row offers besides opening it, as `ROW_ACTIONS` lists them;
    /// none for an agent started by hand.
    pub(in crate::window) actions: Vec<Option<WindowOutcome>>,
    /// Its project, what it is doing, and its folder, each empty where it is
    /// not known.
    pub(in crate::window) columns: [String; 3],
    /// Which agent it is, for its icon.
    pub(in crate::window) kind: String,
    /// Its branch, or the agent's name for one started by hand.
    pub(in crate::window) name: String,
    /// What opening it does: shows its terminal, or starts it again.
    pub(in crate::window) open: WindowOutcome,
    /// Where its tab is, while it has one in the main area.
    pub(in crate::window) place: Option<TabPlace>,
    /// How it stands.
    pub(in crate::window) standing: Standing,
    /// Whether it waits and its tab has not been seen since.
    pub(in crate::window) unread: bool,
}

/// What the agents' thread hands back.
pub(in crate::window) enum Done {
    /// Do the action to the agent found, as far as allowed.
    Act(AgentAction, Agent, Allowed),
    /// Ask the user this before the action goes on with the agent.
    Ask(AgentAction, Agent, String),
    /// What went wrong, to say.
    Failed(String),
    /// The agents found, for `Agent: List`, and the agents' sessions whose
    /// worktrees are gone, left to end.
    Listed(Vec<Agent>, Vec<String>),
    /// The agents and mux sessions found, for the
    /// `Sessions: Gallery`.
    Overviewed(overview::Overviewed),
    /// The agents found, for the Agents page, with what each did by its
    /// branch.
    Paged(Vec<Agent>, HashMap<String, Work>),
    /// The agents found, for the Agents view, and every session of the mux
    /// server, for its Background section.
    Viewed(Vec<Agent>, Vec<SessionInfo>),
    /// The mux server answering is of another version of Winter, as the
    /// handshake said: ask to restart it.
    Outdated(String),
    /// The mux server was restarted: open these agents again, typing their
    /// resume lines but in these sessions, which the server started again
    /// itself.
    Resume(Vec<Agent>, Vec<String>),
    /// Open this worktree's work against this commit.
    Review(PathBuf, String),
    /// What was done, to say.
    Said(String),
    /// A mux server the thread started, by its process id, to be reaped
    /// when it ends.
    ServerStarted(u32),
    /// An agent's worktree is ready: start it there.
    Start(Start),
    /// What a host said of its tmux sessions, for the open
    /// `Sessions: Gallery`.
    Tmux(TmuxAnswer),
}

/// An agent to start in a session of its own.
pub(in crate::window) struct Start {
    /// Its branch, which names its session.
    branch: String,
    /// How it came to start, which says what to tell the user.
    how: Begun,
    /// The line typed into the session's shell.
    line: String,
    /// The line that starts it again: what the mux server types into the
    /// session's shell when it brings the session back after a restart.
    resume: String,
    /// Its checkout, where the session's shell starts.
    worktree: PathBuf,
}

/// How an agent came to start in its session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Begun {
    /// In a worktree just made for it, by `Agent: New`.
    Made,
    /// In a worktree just made for an agent started by hand, by
    /// `Agent: Manage`.
    Moved,
    /// In its worktree again, with its resume line.
    Opened,
}

/// Where the agents' thread hands back what it found.
pub(in crate::window) struct Inbox {
    /// The action waiting on the user's answer, with its agent.
    asked: Option<land::Asked>,
    rx: Receiver<Done>,
    /// Every session of the mux server, as the Sessions view last found
    /// them: its Background section shows those no tab shows.
    sessions: Vec<SessionInfo>,
    /// The terminals opened to attach to a tmux session, with which. One
    /// closed since may linger: a buffer's id is never given out again.
    tmux_tabs: HashMap<BufferId, TmuxTarget>,
    tx: Sender<Done>,
}

/// What stops the agents' thread short of its work.
pub(in crate::window) enum Halt {
    /// What went wrong, to say.
    Failed(String),
    /// The mux server answering is of another version of Winter, as the
    /// handshake said.
    Outdated(String),
}

impl From<String> for Halt {
    /// What went wrong, as the thread's work says it.
    fn from(why: String) -> Self {
        Halt::Failed(why)
    }
}

impl From<Halt> for Done {
    /// What the window is handed when the work stopped short.
    fn from(halt: Halt) -> Self {
        match halt {
            Halt::Failed(why) => Done::Failed(why),
            Halt::Outdated(why) => Done::Outdated(why),
        }
    }
}

impl Inbox {
    /// Keep `sessions`, the mux server's sessions as just found.
    pub(in crate::window) fn set_sessions(&mut self, sessions: Vec<SessionInfo>) {
        self.sessions = sessions;
    }
}

impl Default for Inbox {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            asked: None,
            rx,
            sessions: Vec::new(),
            tmux_tabs: HashMap::new(),
            tx,
        }
    }
}

// ========================================================================
// App: agents
// ========================================================================

impl App {
    /// `Agent: New`: which agent to start, of those `settings.darl` offers,
    /// in the repository the focused tab is in.
    pub(in crate::window) fn open_agent_new(&mut self) {
        let mut listing = Listing::new(NEW_PICKER, NEW_TITLE).placeholder("Agent");
        for kind in &self.config.agents.agents {
            let row = Row::new(RowKey(0), kind.name.as_str()).with_hint(kind.command.as_str());
            let request = AgentRequest::New(kind.name.clone());
            listing.push(Entry::new(row, WindowOutcome::Agent(request)));
        }
        self.open_picker(Box::new(listing));
    }

    /// `Agent: List`: every agent of the repository the focused tab is in,
    /// once git and the mux server have said.
    pub(in crate::window) fn open_agent_list(&mut self) {
        let dir = self.working_dir();
        self.on_agent_thread(move |inbox| {
            ensure_mux_server(inbox)?;
            let sessions = mux_sessions().unwrap_or_default();
            let agents = list_agents(&dir, &sessions)?;
            let left = record::sessions_left(&agents, &sessions);
            Ok(Done::Listed(agents, left))
        });
    }

    /// Do what an agents picker asked.
    pub(in crate::window) fn carry_out_agent(&mut self, request: AgentRequest, focused: TabId) {
        match request {
            AgentRequest::New(name) => {
                let Some(kind) = self.agent_kind(&name) else {
                    return;
                };
                let dir = self.working_dir();
                let template = self.worktrees_template();
                self.on_agent_thread(move |inbox| {
                    ensure_mux_server(inbox)?;
                    Ok(Done::Start(make_agent(&dir, &kind, &template)?))
                });
            }
            AgentRequest::Open(agent) => self.open_agent(agent, focused),
            AgentRequest::Act(action, agent) => {
                self.act_on_agent(action, agent, Allowed::default())
            }
            AgentRequest::EndSession(session) => self.end_agent_session(session),
            AgentRequest::AskEndSession(session) => self.ask_to_end_session(session),
            AgentRequest::AttachSession(session) => {
                self.new_mux_tab(&session);
                self.sync_live_views();
            }
            AgentRequest::AttachTmux(target) => self.attach_tmux(target),
            AgentRequest::ShowTerminal(terminal) => self.reveal_terminal(terminal),
        }
    }

    /// Act on what the agents' thread handed back since the last look;
    /// whether anything changed on screen.
    pub(in crate::window) fn take_agent_work(&mut self) -> bool {
        let done: Vec<Done> = self.runtime.agents.rx.try_iter().collect();
        let any = !done.is_empty();
        for done in done {
            let focused = self.layout().focused();
            match done {
                Done::Act(action, agent, allowed) => self.act_on_agent(action, agent, allowed),
                Done::Ask(action, agent, question) => self.ask_about_agent(action, agent, question),
                Done::Failed(why) => self.notify(WindowNotice::AgentFailed(why)),
                Done::Review(root, commit) => self.show_agent_review(root, commit),
                Done::Said(what) => {
                    self.notify(WindowNotice::AgentDone(what));
                    self.refresh_agents_view();
                }
                Done::Listed(agents, left) => self.show_agent_list(agents, left),
                Done::Overviewed(found) => self.show_overview(found),
                Done::Outdated(why) => self.ask_to_restart_server(why),
                Done::Resume(agents, resumed) => self.resume_agents(agents, &resumed, focused),
                Done::Paged(agents, work) => self.fill_agents_page(agents, work),
                Done::Viewed(agents, sessions) => self.fill_agents_view(agents, sessions),
                Done::ServerStarted(pid) => self.runtime.strays.push(pid),
                Done::Start(start) => self.start_agent(start, focused),
                Done::Tmux(answer) => self.add_tmux_tiles(answer),
            }
        }
        any
    }

    /// Name the tab attached to `session` after the agent's `branch`, which
    /// says both which agent it is and where it works; the tab, if any.
    fn name_agent_tab(&mut self, session: &str, branch: &str) -> Option<TabId> {
        let terminal = self
            .open_tabs
            .terminals()
            .find(|(_, terminal)| terminal.mux_session() == Some(session))
            .map(|(terminal, _)| terminal)?;
        self.tabs
            .set_name(Owner::Buffer(terminal), Some(branch.to_string()));
        self.open_tabs.tab_of(terminal)
    }

    /// Look for the agents of the project the window works in, for the
    /// Agents view.
    pub(in crate::window) fn look_for_agents_view(&mut self) {
        let dir = self.working_dir();
        self.on_agent_thread(move |_| {
            let sessions = mux_session_infos().unwrap_or_default();
            let names: Vec<String> = sessions.iter().map(|info| info.name.clone()).collect();
            // Outside a repository there are no managed agents, which is
            // nothing to say: the view still lists the terminals.
            Ok(Done::Viewed(
                list_agents(&dir, &names).unwrap_or_default(),
                sessions,
            ))
        });
    }

    /// How `agent` stands, as every view shows it: as its terminal stands
    /// (see [`App::terminal_standing`]), else as its session is.
    pub(in crate::window) fn agent_standing(&self, agent: &Agent) -> Standing {
        let session = agent.session();
        let standing = self
            .open_tabs
            .terminals()
            .filter(|(_, terminal)| terminal.mux_session() == Some(session.as_str()))
            .find_map(|(terminal, _)| self.terminal_standing(terminal));
        match (standing, agent.running) {
            (Some(standing), _) => standing,
            (None, true) => Standing::Running,
            (None, false) => Standing::Stopped,
        }
    }

    /// The terminal attached to `agent`'s session, shown or buried.
    pub(in crate::window) fn agent_terminal(&self, agent: &Agent) -> Option<BufferId> {
        let session = agent.session();
        self.open_tabs
            .terminals()
            .find(|(_, terminal)| terminal.mux_session() == Some(session.as_str()))
            .map(|(terminal, _)| terminal)
    }

    /// The agent `settings.darl` calls `name`.
    fn agent_kind(&self, name: &str) -> Option<AgentKind> {
        self.config
            .agents
            .agents
            .iter()
            .find(|kind| kind.name == name)
            .cloned()
    }

    /// Where `settings.darl` places agents' worktrees.
    fn worktrees_template(&self) -> String {
        self.config
            .agents
            .worktrees
            .clone()
            .unwrap_or_else(|| DEFAULT_WORKTREES.to_string())
    }

    /// Run `work` on the agents' thread, handing back what it comes to, or
    /// what stopped it: what went wrong, or a question to ask.
    fn on_agent_thread(
        &self,
        work: impl FnOnce(&Sender<Done>) -> Result<Done, Halt> + Send + 'static,
    ) {
        let inbox = self.runtime.agents.tx.clone();
        let spawned = thread::Builder::new()
            .name(THREAD_NAME.to_string())
            .spawn(move || {
                let done = work(&inbox).unwrap_or_else(Done::from);
                let _ = inbox.send(done);
                wake_window();
            });
        if let Err(error) = spawned {
            let _ = self
                .runtime
                .agents
                .tx
                .send(Done::Failed(format!("could not start its thread: {error}")));
        }
    }

    /// `agents` and those started by hand, the ones that need the user
    /// first, each as the agent list and the overview show it.
    pub(in crate::window) fn agent_rows(&self, agents: Vec<Agent>) -> Vec<AgentRow> {
        let mut rows: Vec<(u8, AgentRow)> = Vec::new();
        for agent in agents {
            let terminal = self.agent_terminal(&agent);
            let standing = self.agent_standing(&agent);
            let unread = terminal.is_some_and(|terminal| self.tabs.agents.unseen(terminal));
            let task = terminal.and_then(|terminal| self.agent_task(terminal));
            let act = |action| {
                Some(WindowOutcome::Agent(AgentRequest::Act(
                    action,
                    agent.clone(),
                )))
            };
            let actions = vec![
                act(AgentAction::Review),
                act(AgentAction::Merge),
                act(AgentAction::Discard),
                agent.running.then(|| act(AgentAction::Stop)).flatten(),
            ];
            let row = AgentRow {
                actions,
                columns: place_columns(Some(&agent.worktree), task),
                kind: agent.kind.clone(),
                name: agent.branch.clone(),
                open: WindowOutcome::Agent(AgentRequest::Open(agent)),
                place: terminal.and_then(|terminal| self.terminal_place(terminal)),
                standing,
                unread,
            };
            rows.push((standing_rank(standing, unread), row));
        }
        // An agent started by hand has no branch to review or merge: it is
        // shown, and that is all.
        for detected in self.detected_agents() {
            let cwd = self
                .open_tabs
                .terminal_of(detected.terminal)
                .and_then(|terminal| terminal.title_facts().cwd);
            let folder = cwd.as_deref().map(Path::new);
            let row = AgentRow {
                actions: Vec::new(),
                columns: place_columns(folder, detected.task.clone()),
                kind: detected.agent.clone(),
                name: detected.agent.clone(),
                open: WindowOutcome::Agent(AgentRequest::ShowTerminal(detected.terminal)),
                place: detected.place,
                standing: detected.standing,
                unread: detected.unread,
            };
            rows.push((standing_rank(detected.standing, detected.unread), row));
        }
        rows.sort_by_key(|(rank, _)| *rank);
        rows.into_iter().map(|(_, row)| row).collect()
    }

    /// The picker of `agents` and of those started by hand, the ones that
    /// need the user first: each on one line with its icon, its project,
    /// what it is doing, and its folder in columns, and a spinner at the
    /// right while it works, then a row starting another.
    fn show_agent_list(&mut self, agents: Vec<Agent>, left: Vec<String>) {
        let mut listing = Listing::new(LIST_PICKER, LIST_TITLE)
            .placeholder("Agent, project, what it is doing, or folder")
            .match_on(misty::picker::MatchOn::LABEL | misty::picker::MatchOn::COLUMNS)
            .resume(misty::picker::Resume::Never)
            .extra_actions(&ROW_ACTIONS);
        for agent in self.agent_rows(agents) {
            let row = Row::new(RowKey(0), agent.name.as_str())
                .with_icon_kind(agent_icon_kind(&agent.kind))
                .with_busy(agent.standing == Standing::Working)
                .with_columns(agent.columns);
            listing.push(Entry::new(row, agent.open).with_actions(agent.actions));
        }
        // A session whose worktree was removed outside Winter is offered for
        // ending, rather than left running unseen.
        for session in left {
            let row = Row::new(RowKey(0), session.as_str()).with_hint(NO_WORKTREE);
            let end = WindowOutcome::Agent(AgentRequest::EndSession(session));
            listing.push(Entry::new(row, end));
        }
        let new = WindowOutcome::RunCommand("new_agent".to_string());
        listing.push(Entry::new(Row::new(RowKey(0), NEW_AGENT_ROW), new));
        self.open_picker(Box::new(listing));
    }

    /// Show `agent`: the tab attached to its session, buried or not; a new
    /// tab on its session while it runs; else a session started again in
    /// its worktree, with its resume line.
    fn open_agent(&mut self, agent: Agent, focused: TabId) {
        let session = agent.session();
        if let Some(terminal) = self.agent_terminal(&agent) {
            self.reveal_terminal(terminal);
            return;
        }
        if agent.running {
            let spot = self.spot_for(self.config.open.agents, None);
            self.new_mux_tab(&session);
            if let Some(tab) = self.name_agent_tab(&session, &agent.branch) {
                self.settle_at(spot, tab);
            }
            return;
        }
        let Some(kind) = self.agent_kind(&agent.kind) else {
            self.notify(WindowNotice::AgentFailed(format!(
                "settings.darl offers no agent called {}",
                agent.kind
            )));
            return;
        };
        let line = kind.resume.unwrap_or(kind.command);
        let start = Start {
            branch: agent.branch,
            how: Begun::Opened,
            line: line.clone(),
            resume: line,
            worktree: agent.worktree,
        };
        self.start_agent(start, focused);
    }

    /// Start a session for `start` in its worktree, attach a tab to it, and
    /// type its line into the session's shell, so the shell and the
    /// agent's last words outlive the agent.
    fn start_agent(&mut self, start: Start, focused: TabId) {
        let session = record::session_name(&start.branch);
        let worktree = start.worktree.to_string_lossy();
        let spot = self.spot_for(self.config.open.agents, None);
        self.spawn_mux_tab_at(
            &winter_mux::server::default_socket_path(),
            &session,
            None,
            Some(&worktree),
            focused,
        );
        let Some(tab) = self.name_agent_tab(&session, &start.branch) else {
            return;
        };
        self.settle_at(spot, tab);
        self.type_agent_line(tab, &start.line);
        keep_resume_line(&session, &start.resume);
        match start.how {
            Begun::Made => self.notify(WindowNotice::AgentStarted(start.branch)),
            Begun::Moved => self.notify(WindowNotice::AgentMoved(start.branch)),
            Begun::Opened => {}
        }
        self.refresh_agents_view();
    }

    /// Type `line` into the shell of the agent's terminal `tab`, starting
    /// the agent there.
    fn type_agent_line(&mut self, tab: TabId, line: &str) {
        if let Some(terminal) = self.open_tabs.terminal_mut(&tab) {
            terminal.write(format!("{line}\r").as_bytes());
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// An agent's row's columns after its name: the git project it works in,
/// what it is doing, and its folder, the home folder written `~`; empty
/// where it is not known, so the columns still line up.
fn place_columns(folder: Option<&Path>, task: Option<String>) -> [String; 3] {
    let project = folder
        .and_then(winter_base::project::repository_name)
        .unwrap_or_default();
    let folder = folder.map(abbreviate_home).unwrap_or_default();
    [project, task.unwrap_or_default(), folder]
}

/// Where an agent standing at `standing` is listed, `unread` when it
/// waits and its tab has not been seen since: the ones stopped on a
/// question first, then the rest that need the user, then those waiting on
/// their shells, then those at work, then the rest.
fn standing_rank(standing: Standing, unread: bool) -> u8 {
    match standing {
        Standing::Asking(_) => 0,
        standing if standing.waits() && unread => 1,
        Standing::Waiting => 2,
        Standing::Background => 3,
        Standing::Working => 4,
        Standing::Running => 5,
        Standing::Stopped => 6,
    }
}

/// Make a worktree for a new `kind` agent in the repository `dir` is in, on
/// its own branch from the current one, where `template` places worktrees.
fn make_agent(dir: &Path, kind: &AgentKind, template: &str) -> Result<Start, String> {
    let repo = repo_root(dir)?;
    let listed = git(&repo, &["branch", "--format=%(refname:short)", "--list"])?;
    let taken: Vec<String> = listed.lines().map(str::to_string).collect();
    let branch = record::next_branch(&kind.name, &taken);
    let worktree = record::worktrees_dir(&repo, template).join(&branch);
    let place = worktree.to_string_lossy();
    // From where the user is: the branch checked out in `dir`, or its
    // commit when none is, which the agent lands on later.
    let start = git(dir, &["rev-parse", "HEAD"])?.trim().to_string();
    let base = match git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])?.trim() {
        "HEAD" => start.clone(),
        branch => branch.to_string(),
    };
    git(&repo, &["worktree", "add", "-b", &branch, &place, &start])?;
    let key = format!("branch.{branch}.{}", record::BASE_KEY);
    git(&repo, &["config", &key, &base])?;
    Ok(Start {
        branch,
        how: Begun::Made,
        line: kind.command.clone(),
        resume: kind.resume.clone().unwrap_or_else(|| kind.command.clone()),
        worktree,
    })
}

/// The agents of the repository `dir` is in, each running when `sessions`
/// (the mux server's session names) holds its session.
fn list_agents(dir: &Path, sessions: &[String]) -> Result<Vec<Agent>, String> {
    let repo = repo_root(dir)?;
    let porcelain = git(&repo, &["worktree", "list", "--porcelain"])?;
    let worktrees = record::parse_worktrees(&porcelain);
    // None kept is an empty answer, not a failure.
    let pattern = format!("^branch\\..*\\.{}$", record::BASE_KEY.to_ascii_lowercase());
    let bases = git(&repo, &["config", "--get-regexp", &pattern]).unwrap_or_default();
    Ok(record::agents_of(
        &worktrees,
        sessions,
        &record::parse_bases(&bases),
    ))
}

/// The top of the repository `dir` is in: the main checkout's, when `dir`
/// is in one of its worktrees, so agents are made beside the repository
/// rather than inside another agent's.
fn repo_root(dir: &Path) -> Result<PathBuf, String> {
    let common = git(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .map_err(|_| format!("{} is in no git repository", dir.display()))?;
    let common = PathBuf::from(common.trim());
    match common.file_name().is_some_and(|name| name == ".git") {
        true => common
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("{} has no repository above it", common.display())),
        false => git(dir, &["rev-parse", "--show-toplevel"]).map(|top| PathBuf::from(top.trim())),
    }
}

/// What `git` with `args` prints in `dir`, or what it said went wrong.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = winter_base::process::command("git")
        .args(args)
        .current_dir(dir)
        .envs(GIT_ENV)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("git could not run: {error}"))?;
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        false => {
            let said = String::from_utf8_lossy(&output.stderr);
            let said = said.trim();
            Err(match said.is_empty() {
                true => format!("git {} failed", args.first().unwrap_or(&"")),
                false => said.to_string(),
            })
        }
    }
}

/// Have the mux server type `line` into `session`'s shell whenever it brings
/// the session back after a restart, so the agent comes back with it rather
/// than a bare shell. A server that cannot be reached keeps nothing, and the
/// agent opens again from `Agent: List` as before.
fn keep_resume_line(session: &str, line: &str) {
    let socket = winter_mux::server::default_socket_path();
    let Ok(mut client) = winter_mux::client::MuxClient::connect(&socket) else {
        return;
    };
    if client.set_resume(session, line).is_ok() {
        // The server acts on it before it answers this, so it is not lost
        // when the connection closes at once.
        let _ = client.query_sessions(MUX_WAIT);
    }
}

/// The names of the mux server's sessions.
fn mux_sessions() -> Result<Vec<String>, String> {
    let sessions = mux_session_infos()?;
    Ok(sessions.into_iter().map(|session| session.name).collect())
}

/// The mux server's sessions, as it lists them.
fn mux_session_infos() -> Result<Vec<SessionInfo>, String> {
    let socket = winter_mux::server::default_socket_path();
    let mut client =
        winter_mux::client::MuxClient::connect(&socket).map_err(|error| error.to_string())?;
    client
        .query_sessions(MUX_WAIT)
        .map_err(|error| error.to_string())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::AskKind;

    #[test]
    fn test_the_list_puts_who_needs_you_first() {
        let ranks = [
            standing_rank(Standing::Asking(AskKind::Permission), false),
            standing_rank(Standing::Waiting, true),
            standing_rank(Standing::Waiting, false),
            standing_rank(Standing::Background, false),
            standing_rank(Standing::Working, false),
            standing_rank(Standing::Running, false),
            standing_rank(Standing::Stopped, false),
        ];
        assert!(ranks.is_sorted() && ranks[0] < ranks[1], "{ranks:?}");
        assert_eq!(
            standing_rank(Standing::Working, true),
            standing_rank(Standing::Working, false),
            "only a waiting agent can be unread"
        );
    }

    /// A repository at a fresh temporary `name`, with one commit.
    pub(super) fn repository(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("winter-agents-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(dir.with_extension("worktrees"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        for args in [
            &["init", "-q", "-b", "main"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "base",
            ],
        ] {
            git(&dir, args).expect("git runs");
        }
        dir
    }

    /// Claude Code, as `settings.darl` offers it.
    pub(super) fn claude() -> AgentKind {
        AgentKind {
            command: "claude".to_string(),
            name: "claude".to_string(),
            resume: Some("claude --continue".to_string()),
        }
    }

    #[test]
    fn test_a_new_agent_gets_its_own_branch_and_worktree_beside_the_repository() {
        let repo = repository("new");
        let kind = claude();
        let first = make_agent(&repo, &kind, DEFAULT_WORKTREES).expect("made");
        let second = make_agent(&first.worktree, &kind, DEFAULT_WORKTREES).expect("made");
        let found = list_agents(&repo, &["agent-claude-2".to_string()]).expect("listed");
        let _ = std::fs::remove_dir_all(repo.with_extension("worktrees"));
        let _ = std::fs::remove_dir_all(&repo);
        assert_eq!(
            (first.branch.as_str(), first.line.as_str()),
            ("agent/claude-1", "claude")
        );
        assert_eq!(
            first.worktree,
            repo.with_extension("worktrees").join("agent/claude-1"),
            "beside the repository"
        );
        assert_eq!(
            second.branch, "agent/claude-2",
            "from inside an agent, still beside the repository"
        );
        let seen: Vec<(&str, bool)> = found
            .iter()
            .map(|agent| (agent.branch.as_str(), agent.running))
            .collect();
        assert_eq!(seen, [("agent/claude-1", false), ("agent/claude-2", true)]);
        assert!(found.iter().all(|agent| agent.kind == "claude"));
    }

    #[test]
    fn test_outside_a_repository_it_says_so() {
        let dir = std::env::temp_dir().join(format!("winter-agents-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let said = make_agent(&dir, &AgentKind::default(), DEFAULT_WORKTREES).err();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(said.is_some_and(|why| why.contains("no git repository")));
    }
}
