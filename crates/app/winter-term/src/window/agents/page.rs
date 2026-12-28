//! The Agents page: every managed agent of the repository, running or
//! stopped, one row each, with how it stands and what it is doing, and the
//! keys that show, review, merge, discard, and stop it. The footer shows the
//! selected agent's folder and mux session. Under each agent is what it did
//! since its branch left the one it started from: its commits, and the files
//! it changed, what it has not committed included, as `Agent: Review` shows.
//!
//! The window fills it from the same look the Sessions view takes, when it
//! comes into sight, when an agent starts or ends, and when the mux server's
//! list of sessions changes while it is shown; out of sight it watches and
//! reads nothing. What a key asks of an agent waits in the page until the
//! window takes it, once a frame.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use misty::view::{Item, Press, Space, badge, column, item, page, text};
use misty::{AccessAction, Element, EventCx, Frame as MistyFrame, HostedView, Input, Rect};
use misty::{Theme, ThemeToken};

use winter_base::watch::FileWatch;
use winter_model::editor::{EditorOutcome, EditorStatus, Nav, Page, PageView, ShownWatch};
use winter_model::input::Key;
use winter_model::input::table::{self, Binding, KeyHelp, KeyTable, Listed};
use winter_model::list::{ListView, Viewport};
use winter_model::paint::{Frame, Row};
use winter_model::vim::nav::{VimKey, VimNav};

use super::model::{Managed, Standing};
use super::{Agent, AgentAction, Done, git, list_agents, mux_sessions};
use crate::window::App;
use crate::window::picker::AgentRequest;

// ========================================================================
// Constants
// ========================================================================

/// What the page and its tab are called.
const TITLE: &str = "Agents";

/// What the page says before the first look has answered.
const LOOKING: &str = "Looking for agents…";

/// What the page says with no agent, and under it, how to start one.
const NO_AGENTS: &str = "No agents";
const NO_AGENTS_DETAIL: &str = "Agent: New starts one on a branch and in a folder of its own";

/// What the base column shows for an agent made before Winter kept it.
const NO_BASE: &str = "an unknown branch";

/// What an agent that has done nothing yet shows for its work.
const NO_CHANGES: &str = "no changes";

/// The clicks in a row that show its agent.
const DOUBLE_CLICK: u8 = 2;

/// The page's keys, block `agents`, ahead of the motions every list shares.
const KEYS: KeyTable<Act> = KeyTable {
    block: "agents",
    bindings: &[
        Binding {
            action: Act::Open,
            id: "open",
            keys: &["RET"],
            label: "Show the Agent",
        },
        Binding {
            action: Act::Do(AgentAction::Review),
            id: "review",
            keys: &["d"],
            label: "Review Its Work",
        },
        Binding {
            action: Act::Do(AgentAction::Merge),
            id: "merge",
            keys: &["m"],
            label: "Merge It",
        },
        Binding {
            action: Act::Do(AgentAction::Discard),
            id: "discard",
            keys: &["x"],
            label: "Discard It",
        },
        Binding {
            action: Act::Do(AgentAction::Stop),
            id: "stop",
            keys: &["s"],
            label: "Stop It",
        },
        Binding {
            action: Act::CopyBranch,
            id: "copy_branch",
            keys: &["y"],
            label: "Copy Its Branch",
        },
        Binding {
            action: Act::CopyFolder,
            id: "copy_folder",
            keys: &["Y"],
            label: "Copy Its Folder",
        },
        Binding {
            action: Act::Refresh,
            id: "refresh",
            keys: &["r", "C-r"],
            label: "Read Again",
        },
    ],
    configurable: true,
    title: "Agents",
};

/// The page's key tables, for the Keys page and `keybindings.darl`.
pub(in crate::window) const KEY_TABLES: &[&dyn Listed] = &[&KEYS];

// ========================================================================
// Data Structures
// ========================================================================

/// What a key of the page's own does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Act {
    CopyBranch,
    CopyFolder,
    /// Do this to the selected agent.
    Do(AgentAction),
    Open,
    Refresh,
}

/// What an agent did since its branch left the one it started from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) struct Work {
    /// Its commits.
    commits: usize,
    /// The files it changed, committed or not, and the new ones it made.
    files: usize,
}

/// The Agents page.
pub(in crate::window) struct AgentsPage {
    /// The page's view and what it shows.
    view: PageView<Agents>,
}

/// What the page shows and where its cursor is: the state its view is
/// built from and its keys and clicks change.
struct Agents {
    /// The agents, as the window last handed them over; `None` before the
    /// first look answered.
    agents: Option<Vec<Managed>>,
    /// What a key or click asked of an agent, until the window takes it.
    asked: Option<AgentRequest>,
    /// The repository whose agents are listed.
    dir: PathBuf,
    /// The rows, by each agent's branch.
    list: ListView<String>,
    nav: VimNav,
    shown: bool,
    /// Whether the window is to look for the agents again.
    stale: bool,
    /// The watch on the mux server's list of sessions while shown.
    watch: ShownWatch<FileWatch>,
    /// What each agent did, by its branch, as the last look found.
    work: HashMap<String, Work>,
}

// ========================================================================
// AgentsPage
// ========================================================================

impl AgentsPage {
    /// The page over the agents of the repository at `dir`, which looks for
    /// them once first shown.
    pub(in crate::window) fn new(dir: PathBuf) -> Self {
        Self {
            view: PageView::new(Agents {
                agents: None,
                asked: None,
                dir,
                list: ListView::new(),
                nav: VimNav::new(),
                shown: false,
                stale: false,
                watch: ShownWatch::new(),
                work: HashMap::new(),
            }),
        }
    }

    /// Show `agents` instead, the cursor staying on the agent it was on.
    pub(in crate::window) fn set_agents(&mut self, agents: Vec<Managed>) {
        let agents_view = self.view.state_mut();
        agents_view.list.set_keys(
            agents
                .iter()
                .map(|managed| managed.agent.branch.clone())
                .collect(),
        );
        agents_view.agents = Some(agents);
    }

    /// Show `work`, what each agent did by its branch, as a look found it.
    pub(in crate::window) fn set_work(&mut self, work: HashMap<String, Work>) {
        self.view.state_mut().work = work;
    }

    /// The agents held, to be stood again as their tabs say now; `None`
    /// before the first look answered.
    pub(in crate::window) fn agents(&self) -> Option<Vec<Agent>> {
        let agents = self.view.state().agents.as_ref()?;
        Some(agents.iter().map(|managed| managed.agent.clone()).collect())
    }

    /// The repository whose agents are listed.
    pub(in crate::window) fn dir(&self) -> PathBuf {
        self.view.state().dir.clone()
    }

    pub(in crate::window) fn is_shown(&self) -> bool {
        self.view.state().shown
    }

    /// Whether the window is to look for the agents now: taken once, and
    /// only while shown.
    pub(in crate::window) fn take_stale(&mut self) -> bool {
        let agents = self.view.state_mut();
        std::mem::take(&mut agents.stale) && agents.shown
    }

    /// Have the window look again once the page is shown: an agent started
    /// or ended.
    pub(in crate::window) fn mark_stale(&mut self) {
        self.view.state_mut().stale = true;
    }

    /// What a key or click asked of an agent, taken once.
    pub(in crate::window) fn take_request(&mut self) -> Option<AgentRequest> {
        self.view.state_mut().asked.take()
    }
}

impl Page for AgentsPage {
    fn read_again(&mut self) -> Option<EditorOutcome> {
        Some(self.view.state_mut().run(Act::Refresh))
    }

    fn navigate(&mut self, nav: Nav) -> EditorOutcome {
        self.view.state_mut().list.apply_motion(nav.motion());
        EditorOutcome::Consumed
    }

    fn title(&self) -> String {
        TITLE.to_string()
    }

    /// Misty draws the page; the grid under it is empty.
    fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
        Frame::new(vec![Row::new()])
    }

    fn is_view(&self) -> bool {
        true
    }

    fn draw_view(&mut self, frame: &mut MistyFrame, area: Rect, theme: &Theme) {
        self.view.draw_view(frame, area, theme);
    }

    fn cursor_at(&self, point: misty::Point) -> Option<misty::CursorIcon> {
        self.view.cursor_at(point)
    }

    fn view_input(&mut self, input: &Input, cx: &mut EventCx<'_>) -> Option<EditorOutcome> {
        self.view
            .view_input(input, cx)
            .then_some(EditorOutcome::Consumed)
    }

    fn view_access_action(&mut self, action: AccessAction) -> Option<EditorOutcome> {
        self.view
            .access_action(action)
            .then_some(EditorOutcome::Consumed)
    }

    fn view_about_to_wait(&mut self, cx: &mut EventCx<'_>) -> Option<Instant> {
        self.view.view_about_to_wait(cx)
    }

    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        self.view.state_mut().on_key(key)
    }

    fn next_tick(&self) -> Option<Instant> {
        self.view
            .state()
            .watch
            .get()
            .and_then(|watch| watch.next_look(Instant::now()))
    }

    /// A session started or ended somewhere: the window lists them again.
    fn on_tick(&mut self, now: Instant) -> EditorOutcome {
        let agents = self.view.state_mut();
        if agents
            .watch
            .get_mut()
            .is_some_and(|watch| watch.changed(now))
        {
            agents.stale = true;
        }
        EditorOutcome::Consumed
    }

    /// Shown, it watches the mux server's list of sessions and reads them
    /// again on every show, missed or not: agents change by more than it.
    fn on_shown(&mut self) -> EditorOutcome {
        let agents = self.view.state_mut();
        agents.shown = true;
        agents.stale = true;
        let _ = agents.watch.show(|| {
            crate::paths::state_file(winter_mux::persist::DEFS_FILE_NAME)
                .and_then(|path| FileWatch::start(&path))
        });
        EditorOutcome::Consumed
    }

    /// Out of sight it watches nothing.
    fn on_hidden(&mut self) {
        let agents = self.view.state_mut();
        agents.shown = false;
        agents.watch.hide();
    }

    fn keys(&self) -> Vec<KeyHelp> {
        let mut rows = table::help(&KEYS);
        rows.extend(VimNav::help());
        rows
    }

    fn visit_viewports(&mut self, visit: &mut dyn FnMut(&mut Viewport)) {
        visit(self.view.state_mut().list.view_mut());
    }

    fn status(&self) -> EditorStatus {
        EditorStatus {
            mode: None,
            segments: vec![self.view.state().count()],
        }
    }

    fn header_path(&self) -> Option<PathBuf> {
        Some(self.dir())
    }

    fn cwd(&self) -> Option<PathBuf> {
        Some(self.dir())
    }
}

// ========================================================================
// App: the Agents page
// ========================================================================

impl App {
    /// Carry out what the Agents page asked, and look for its agents when
    /// it is to: once a frame.
    pub(in crate::window) fn take_agents_page_requests(&mut self) {
        let Some((asked, look)) = self.with_agents_page(|page| {
            let look = page.take_stale().then(|| page.dir());
            (page.take_request(), look)
        }) else {
            return;
        };
        if let Some(request) = asked {
            let focused = self.layout().focused();
            self.carry_out_agent(request, focused);
        }
        if let Some(dir) = look {
            self.on_agent_thread(move |_| {
                let sessions = mux_sessions().unwrap_or_default();
                // Outside a repository there are no managed agents, which
                // the page says.
                let agents = list_agents(&dir, &sessions).unwrap_or_default();
                let work = agents
                    .iter()
                    .filter_map(|agent| Some((agent.branch.clone(), work_of(agent)?)))
                    .collect();
                Ok(Done::Paged(agents, work))
            });
        }
    }

    /// Fill the Agents page with `agents`, each standing as its tab says,
    /// and `work`, what each did.
    pub(in crate::window) fn fill_agents_page(
        &mut self,
        agents: Vec<Agent>,
        work: HashMap<String, Work>,
    ) {
        self.stand_agents_page(agents);
        self.with_agents_page(|page| page.set_work(work));
    }

    /// Show `agents` on the Agents page, each standing as its tab says.
    fn stand_agents_page(&mut self, agents: Vec<Agent>) {
        let managed = self.managed_in_view(agents);
        self.with_agents_page(|page| page.set_agents(managed));
        self.dirty = true;
    }

    /// Stand the Agents page's agents again as their tabs say now, when it
    /// is shown.
    pub(in crate::window) fn sync_agents_page(&mut self) {
        let agents = self
            .with_agents_page(|page| page.is_shown().then(|| page.agents()).flatten())
            .flatten();
        if let Some(agents) = agents {
            self.stand_agents_page(agents);
        }
    }

    /// Have the Agents page look again once shown: an agent started or
    /// ended.
    pub(in crate::window) fn refresh_agents_page(&mut self) {
        self.with_agents_page(AgentsPage::mark_stale);
    }

    /// Run `run` on the window's Agents page, where it has one.
    fn with_agents_page<R>(&mut self, run: impl FnOnce(&mut AgentsPage) -> R) -> Option<R> {
        let page = self
            .open_tabs
            .own_pages_mut()
            .find(|page| page.with_kind(|_: &AgentsPage| ()).is_some())?;
        page.with_kind_mut(run)
    }
}

// ========================================================================
// Agents
// ========================================================================

impl Agents {
    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        self.list.view_mut().release();
        if !self.nav.in_sequence()
            && let Some(act) = table::find(&KEYS, key)
        {
            return self.run(act);
        }
        match self.nav.row_key(key) {
            VimKey::Motion(motion) => {
                self.list.apply_motion(motion);
                EditorOutcome::Consumed
            }
            VimKey::Pending => EditorOutcome::Consumed,
            VimKey::Unhandled => EditorOutcome::Ignored,
        }
    }

    fn run(&mut self, act: Act) -> EditorOutcome {
        let Some(agent) = self.selected().map(|managed| managed.agent.clone()) else {
            if act == Act::Refresh {
                self.stale = true;
            }
            return EditorOutcome::Consumed;
        };
        match act {
            Act::CopyBranch => return EditorOutcome::Yank(agent.branch),
            Act::CopyFolder => return EditorOutcome::Yank(agent.worktree.display().to_string()),
            Act::Do(action) => self.asked = Some(AgentRequest::Act(action, agent)),
            Act::Open => self.asked = Some(AgentRequest::Open(agent)),
            Act::Refresh => self.stale = true,
        }
        EditorOutcome::Consumed
    }

    /// Select the row at `at`, and show its agent on a double click.
    fn click(&mut self, at: usize, press: Press) {
        self.list.set_cursor(at);
        if press.clicks >= DOUBLE_CLICK {
            self.run(Act::Open);
        }
    }

    fn selected(&self) -> Option<&Managed> {
        self.agents.as_ref()?.get(self.list.cursor())
    }

    /// How many agents are listed, and how many wait for you.
    fn count(&self) -> String {
        let agents = self.agents.as_deref().unwrap_or_default();
        let waiting = agents
            .iter()
            .filter(|managed| managed.standing == Standing::Waiting)
            .count();
        let listed = match agents.len() {
            1 => "1 agent".to_string(),
            count => format!("{count} agents"),
        };
        match waiting {
            0 => listed,
            waiting => format!("{listed}, {waiting} waiting"),
        }
    }

    /// The agent at `at`: its branch, how it stands, which agent it is, and
    /// under it what it is doing and the branch it started from.
    fn row_view<'a>(&'a self, at: usize, managed: &'a Managed) -> Element<'a, Self> {
        let agent = &managed.agent;
        let base = format!("from {}", agent.base.as_deref().unwrap_or(NO_BASE));
        let work = self.work.get(&agent.branch).map(|work| work.said());
        let tests = managed
            .tests
            .map(|tests| format!("tests: {}", tests.in_words()));
        let detail = [managed.task.clone(), Some(base), work, tests]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let row: Item<'a, Self> = item(agent.branch.as_str())
            .selected(at == self.list.cursor())
            .description(detail)
            .badge(badge(managed.standing.label(), tone(managed.standing)))
            .trailing(text(agent.kind.as_str()).muted())
            .tooltip(managed.standing.meaning())
            .on_pointer_press(move |agents: &mut Self, press: Press| agents.click(at, press));
        let row: Element<'a, Self> = row.into();
        match at == self.list.cursor() {
            true => row.keep_in_view(),
            false => row,
        }
    }

    /// The selected agent's folder and mux session.
    fn footer(&self) -> Option<Element<'_, Self>> {
        let agent = &self.selected()?.agent;
        Some(
            column([
                text(agent.worktree.display().to_string())
                    .monospace()
                    .into(),
                text(format!("mux session {}", agent.session()))
                    .muted()
                    .into(),
            ])
            .gap(Space::Text(0.25)),
        )
    }
}

impl HostedView for Agents {
    /// Every agent, the page scrolling them, and the selected one's folder
    /// at the foot.
    fn view(&self) -> Element<'_, Self> {
        let body: Element<'_, Self> = match self.agents.as_deref() {
            None => text(LOOKING).muted().into(),
            Some([]) => column([
                text(NO_AGENTS).into(),
                text(NO_AGENTS_DETAIL).muted().into(),
            ]),
            Some(agents) => column(
                agents
                    .iter()
                    .enumerate()
                    .map(|(at, managed)| self.row_view(at, managed))
                    .collect::<Vec<_>>(),
            )
            .gap(Space::Text(0.25)),
        };
        let mut shown = page(TITLE).scrolling(body);
        if let Some(footer) = self.footer() {
            shown = shown.footer(footer);
        }
        shown.into()
    }
}

// ========================================================================
// Work
// ========================================================================

impl Work {
    /// How a row says it: `3 commits, 7 files`.
    fn said(self) -> String {
        let count = |count: usize, one: &str| match count {
            1 => format!("1 {one}"),
            count => format!("{count} {one}s"),
        };
        match (self.commits, self.files) {
            (0, 0) => NO_CHANGES.to_string(),
            (0, files) => count(files, "file"),
            (commits, files) => format!("{}, {}", count(commits, "commit"), count(files, "file")),
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What `agent` did since its branch left the one it started from, read in
/// its folder; `None` for one whose base Winter did not keep, or whose
/// folder git cannot read.
fn work_of(agent: &Agent) -> Option<Work> {
    let base = agent.base.as_deref()?;
    let fork = git(&agent.worktree, &["merge-base", base, "HEAD"]).ok()?;
    let fork = fork.trim();
    let commits = git(
        &agent.worktree,
        &["rev-list", "--count", &format!("{fork}..HEAD")],
    )
    .ok()?;
    // The folder against the fork: what it committed and what it has not.
    let changed = git(&agent.worktree, &["diff", "--name-only", fork]).ok()?;
    let made = git(
        &agent.worktree,
        &["ls-files", "--others", "--exclude-standard"],
    )
    .ok()?;
    Some(Work {
        commits: commits.trim().parse().ok()?,
        files: changed.lines().count() + made.lines().count(),
    })
}

/// The badge color of how an agent stands: its spinner's color while one
/// turns (see [`Standing::spinner`]), a warning while it waits for you.
fn tone(standing: Standing) -> ThemeToken {
    match (standing.spinner(), standing) {
        (Some(color), _) => color,
        (None, Standing::Waiting | Standing::Asking(_)) => ThemeToken::Warning,
        (None, _) => ThemeToken::Muted,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::testing::TestWindow;
    use winter_model::input::KeyCode;

    use super::*;
    use crate::window::editor::EditorKind;
    use winter_model::editor::test_support::{drawn, text_of, unlit};

    fn agent(branch: &str) -> Agent {
        Agent {
            base: Some("main".to_string()),
            branch: branch.to_string(),
            kind: "claude".to_string(),
            running: true,
            worktree: PathBuf::from("/src/app.worktrees").join(branch),
        }
    }

    fn managed(branch: &str, standing: Standing) -> Managed {
        use crate::window::agents::model::{Background, Subagents};
        Managed {
            agent: agent(branch),
            background: Background::default(),
            place: None,
            subagents: Subagents::default(),
            standing,
            task: None,
            tests: None,
            unread: false,
        }
    }

    /// The page over `/src/app`, shown, holding `agents`.
    fn page_with(agents: Vec<Managed>) -> AgentsPage {
        let mut page = AgentsPage::new(PathBuf::from("/src/app"));
        let _ = page.on_shown();
        page.set_agents(agents);
        page
    }

    fn sample() -> AgentsPage {
        let mut working = managed("agent/claude-1", Standing::Working);
        working.task = Some("Fix the parser".to_string());
        let mut page = page_with(vec![working, managed("agent/codex-1", Standing::Waiting)]);
        page.set_work(HashMap::from([
            (
                "agent/claude-1".to_string(),
                Work {
                    commits: 2,
                    files: 3,
                },
            ),
            (
                "agent/codex-1".to_string(),
                Work {
                    commits: 0,
                    files: 0,
                },
            ),
        ]));
        page
    }

    fn press(page: &mut AgentsPage, ch: char) -> EditorOutcome {
        page.on_key(&Key::plain(KeyCode::Char(ch)))
    }

    #[test]
    fn test_the_page_lists_each_agent_and_the_selected_ones_folder() {
        let mut page = sample();
        let shown = text_of(&drawn(&mut page, &TestWindow::new(1000, 800)));
        for expected in [
            "agent/claude-1",
            "working",
            "Fix the parser · from main · 2 commits, 3 files",
            "from main · no changes",
            "agent/codex-1",
            "waiting",
            "claude",
            "/src/app.worktrees/agent/claude-1",
            "mux session agent-claude-1",
        ] {
            assert!(shown.contains(expected), "{expected:?} in {shown:?}");
        }
        assert_eq!(page.status().segments, ["2 agents, 1 waiting"]);
    }

    #[test]
    fn test_before_the_first_look_and_with_no_agents_the_page_says_so() {
        let mut page = AgentsPage::new(PathBuf::from("/src/app"));
        let window = TestWindow::new(1000, 800);
        assert!(text_of(&drawn(&mut page, &window)).contains(LOOKING));
        page.set_agents(Vec::new());
        assert!(text_of(&drawn(&mut page, &window)).contains(NO_AGENTS));
    }

    #[test]
    fn test_its_keys_ask_the_window_to_act_on_the_selected_agent() {
        let mut page = sample();
        press(&mut page, 'j');
        press(&mut page, 'd');
        assert_eq!(
            page.take_request(),
            Some(AgentRequest::Act(
                AgentAction::Review,
                agent("agent/codex-1")
            ))
        );
        assert_eq!(page.take_request(), None, "taken once");
        press(&mut page, 'x');
        assert_eq!(
            page.take_request(),
            Some(AgentRequest::Act(
                AgentAction::Discard,
                agent("agent/codex-1")
            ))
        );
        page.on_key(&Key::plain(KeyCode::Enter));
        assert_eq!(
            page.take_request(),
            Some(AgentRequest::Open(agent("agent/codex-1")))
        );
        assert_eq!(
            press(&mut page, 'y'),
            EditorOutcome::Yank("agent/codex-1".to_string())
        );
    }

    #[test]
    fn test_the_cursor_stays_on_its_agent_when_the_list_changes() {
        let mut page = sample();
        press(&mut page, 'j');
        page.set_agents(vec![
            managed("agent/aider-1", Standing::Running),
            managed("agent/claude-1", Standing::Working),
            managed("agent/codex-1", Standing::Waiting),
        ]);
        press(&mut page, 's');
        assert_eq!(
            page.take_request(),
            Some(AgentRequest::Act(AgentAction::Stop, agent("agent/codex-1")))
        );
    }

    #[test]
    fn test_out_of_sight_it_watches_reads_and_ticks_for_nothing() {
        let mut page = AgentsPage::new(PathBuf::from("/src/app"));
        page.mark_stale();
        assert!(!page.take_stale(), "nothing read before it is shown");
        let _ = page.on_shown();
        assert!(page.take_stale(), "it catches up once shown");
        assert!(!page.take_stale(), "and only once");
        page.on_hidden();
        assert!(!page.view.state().watch.is_watching());
        assert_eq!(page.next_tick(), None);
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let mut page = sample();
        let frame = drawn(&mut page, &TestWindow::new(1000, 800));
        let unnamed = misty::testing::unnamed_controls(&frame);
        assert!(unnamed.is_empty(), "unnamed: {unnamed:?}");
        let mut window = TestWindow::new(1000, 800);
        let unlit = unlit(&mut page, &mut window);
        assert!(unlit.is_empty(), "unlit under the pointer: {unlit:?}");
    }

    #[test]
    fn test_an_agents_work_counts_its_commits_and_every_file_it_changed() {
        let repo = super::super::tests::repository("work");
        let start = super::super::make_agent(
            &repo,
            &super::super::tests::claude(),
            super::super::DEFAULT_WORKTREES,
        )
        .expect("made");
        let found = list_agents(&repo, &[]).expect("listed");
        let made = found.first().expect("the agent");
        assert_eq!(work_of(made).map(Work::said).as_deref(), Some(NO_CHANGES));
        let tree = &start.worktree;
        std::fs::write(tree.join("kept.txt"), "kept").expect("written");
        for args in [
            &["add", "kept.txt"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "keep",
            ],
        ] {
            git(tree, args).expect("git");
        }
        std::fs::write(tree.join("kept.txt"), "changed, not committed").expect("written");
        std::fs::write(tree.join("new.txt"), "new").expect("written");
        assert_eq!(
            work_of(made),
            Some(Work {
                commits: 1,
                files: 2
            }),
            "kept.txt once, though committed and changed again, and new.txt"
        );
        let unknown = Agent {
            base: None,
            ..made.clone()
        };
        assert_eq!(work_of(&unknown), None, "no base to count from");
    }

    #[test]
    fn test_the_window_fills_its_agents_page_and_looks_again_when_one_ends() {
        let mut app = App::new();
        app.open_built_page(EditorKind::Agents);
        app.fill_agents_page(vec![agent("agent/claude-1")], HashMap::new());
        assert_eq!(
            app.with_agents_page(|page| page.agents()).flatten(),
            Some(vec![agent("agent/claude-1")])
        );
        app.with_agents_page(|page| {
            let _ = page.on_shown();
            page.take_stale()
        });
        app.refresh_agents_view();
        assert_eq!(app.with_agents_page(AgentsPage::take_stale), Some(true));
    }
}
