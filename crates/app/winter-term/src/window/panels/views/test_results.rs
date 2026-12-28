//! The Tests view, the bottom panel's: what failed when last run, then what
//! runs now, then the rest under the package and module each is in. A line
//! along the top counts them.
//!
//! The window hands it what is known as a run's output says it; opening,
//! running and debugging a test is asked of the window.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use misty::view::{Space, column, text};
use misty::{Element, HostedView, ThemeToken};

use winter_model::editor::EditorOutcome;
use winter_model::input::Key;
use winter_model::input::table::{self, Binding, KeyTable};
use winter_model::paint::IconKind;
use winter_test::{Outcome, Results, Selection, State, Suite, TestId, TestResult};

use super::{ListAct, ListRow, PanelList, PanelView, RowIcon, list_view};
use crate::window::testing::Shown;

// ========================================================================
// Constants
// ========================================================================

/// The Tests view's own keys, block `panel_tests`, ahead of the panel keys.
pub(super) const KEYS: KeyTable<TestsAct> = KeyTable {
    block: "panel_tests",
    bindings: &[
        Binding {
            action: TestsAct::Output,
            id: "read_output",
            keys: &["l"],
            label: "Read What the Test Wrote",
        },
        Binding {
            action: TestsAct::Run,
            id: "run_again",
            keys: &["C-r", "r"],
            label: "Run Again",
        },
        Binding {
            action: TestsAct::Debug,
            id: "debug",
            keys: &["d"],
            label: "Debug",
        },
        Binding {
            action: TestsAct::Stop,
            id: "stop",
            keys: &["C-g"],
            label: "Stop the Run",
        },
        Binding {
            action: TestsAct::Next,
            id: "next_failure",
            keys: &["]"],
            label: "Next Failure",
        },
        Binding {
            action: TestsAct::Previous,
            id: "previous_failure",
            keys: &["["],
            label: "Previous Failure",
        },
    ],
    configurable: true,
    title: "Tests View",
};

/// What the view is called.
const TITLE: &str = "Tests";

/// What it says before any test has run.
const NONE_RUN: &str = "No tests run yet: Test: Run All runs the project's";

/// The headings of what is listed first.
const FAILED: &str = "Failed";
const RUNNING: &str = "Running";

/// The space around the line that counts the tests, in logical pixels.
const SUMMARY_PADDING_PX: (f32, f32) = (8.0, 4.0);

// ========================================================================
// Data Structures
// ========================================================================

/// What a Tests view key does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum TestsAct {
    Debug,
    Next,
    Output,
    Previous,
    Run,
    Stop,
}

/// What the view asks of the window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum TestsRequest {
    /// Debug a test.
    Debug(Selection),
    /// Open a test's file.
    Open(TestId),
    /// Show the run's output, at a line of it where one is known.
    Output(Option<usize>),
    /// Run these, called so.
    Run(String, Vec<Selection>),
    /// End the run.
    Stop,
}

/// What is known of a project's tests, as rows.
#[derive(Debug, Default)]
pub(in crate::window) struct TestsView {
    /// The project shown and the count of changes it was last fed at.
    fed: Option<(PathBuf, u64)>,
    list: PanelList,
    /// What each row stands for, by its key.
    listed: Vec<Listed>,
    /// The groups opened.
    open: HashSet<Group>,
    request: Option<TestsRequest>,
    shown: bool,
    /// The line along the top.
    summary: String,
    /// What the panel's switcher calls the view.
    title: String,
}

/// What a row stands for.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Listed {
    /// A suite that failed as a whole, and its line of the output.
    Fault(Arc<Suite>, Option<usize>),
    /// A group, and what running it runs.
    Group(Group, Vec<Selection>),
    /// A heading.
    Heading(&'static str),
    /// A test, whether it failed, and its line of the output.
    Test(Test),
}

/// A test as a row.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Test {
    failed: bool,
    id: TestId,
    output_line: Option<usize>,
}

/// A group of rows that opens and closes.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Group {
    /// A module of a suite.
    Module(Arc<Suite>, String),
    /// What is running.
    Running,
    /// A suite.
    Suite(Arc<Suite>),
}

/// The rows as they are listed.
#[derive(Default)]
struct Listing {
    listed: Vec<Listed>,
    rows: Vec<ListRow>,
}

// ========================================================================
// Listed
// ========================================================================

impl Listed {
    /// Whether it is the same thing as `other`, however it now stands.
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Fault(suite, _), Self::Fault(other, _)) => suite == other,
            (Self::Group(group, _), Self::Group(other, _)) => group == other,
            (Self::Heading(heading), Self::Heading(other)) => heading == other,
            (Self::Test(test), Self::Test(other)) => test.id == other.id,
            (Self::Fault(..) | Self::Group(..) | Self::Heading(_) | Self::Test(_), _) => false,
        }
    }

    /// Whether it failed.
    fn is_failure(&self) -> bool {
        match self {
            Self::Fault(..) => true,
            Self::Test(test) => test.failed,
            Self::Group(..) | Self::Heading(_) => false,
        }
    }
}

// ========================================================================
// Listing
// ========================================================================

impl Listing {
    /// Add `row`, which stands for `listed`.
    fn push(&mut self, listed: Listed, row: ListRow) {
        let key = self.listed.len();
        self.rows.push(ListRow { key, ..row });
        self.listed.push(listed);
    }

    /// The rows of `results`, the groups in `open` opened.
    fn of(results: &Results, open: &HashSet<Group>) -> Self {
        let mut listing = Self::default();
        listing.add_failed(results);
        listing.add_running(results, open);
        for (suite, held) in results.suites() {
            let rest = held
                .tests
                .iter()
                .filter(|(_, result)| is_rest(result.state));
            let rest: Vec<(&String, &TestResult)> = rest.collect();
            if !rest.is_empty() {
                listing.add_suite(suite, &rest, open);
            }
        }
        listing
    }

    /// Add what failed, under its heading.
    fn add_failed(&mut self, results: &Results) {
        let failed = results.counts().failed;
        if failed == 0 {
            return;
        }
        self.push(Listed::Heading(FAILED), heading_row(FAILED, failed));
        for (suite, held) in results.suites() {
            if let Some(fault) = &held.fault {
                let row = ListRow {
                    depth: 1,
                    description: Some(fault.clone()),
                    icon: Some(state_icon(State::Failed)),
                    label: suite.title(),
                    tooltip: Some(format!("{} failed: {fault}", suite.title())),
                    ..ListRow::default()
                };
                self.push(Listed::Fault(suite.clone(), held.output_line), row);
            }
            for (name, result) in &held.tests {
                if result.state == State::Failed {
                    let row = ListRow {
                        description: result.message.first().cloned(),
                        detail: Some(suite.title()),
                        ..test_row(name, name, result, 1)
                    };
                    self.push(listed_test(suite, name, result), row);
                }
            }
        }
    }

    /// Add what is running, a group closed until opened.
    fn add_running(&mut self, results: &Results, open: &HashSet<Group>) {
        let running = results.counts().running;
        if running == 0 {
            return;
        }
        let is_open = open.contains(&Group::Running);
        let row = ListRow {
            icon: Some(RowIcon::new(IconKind::Spinner, RUNNING, ThemeToken::Busy)),
            ..group_row(RUNNING, running, is_open, 0)
        };
        self.push(Listed::Group(Group::Running, Vec::new()), row);
        if !is_open {
            return;
        }
        for (suite, held) in results.suites() {
            for (name, result) in &held.tests {
                if result.state == State::Running {
                    let row = ListRow {
                        detail: Some(suite.title()),
                        ..test_row(name, name, result, 1)
                    };
                    self.push(listed_test(suite, name, result), row);
                }
            }
        }
    }

    /// Add `suite` and its `tests`, by module.
    fn add_suite(
        &mut self,
        suite: &Arc<Suite>,
        tests: &[(&String, &TestResult)],
        open: &HashSet<Group>,
    ) {
        let group = Group::Suite(suite.clone());
        let is_open = open.contains(&group);
        let whole = Selection {
            exact: true,
            names: Vec::new(),
            suite: suite.clone(),
        };
        let row = ListRow {
            icon: Some(state_icon(worst(tests))),
            ..group_row(&suite.title(), tests.len(), is_open, 0)
        };
        self.push(Listed::Group(group, vec![whole]), row);
        if !is_open {
            return;
        }
        let mut modules: BTreeMap<&str, Vec<(&String, &TestResult)>> = BTreeMap::new();
        for (name, result) in tests {
            modules
                .entry(module_and_name(name).0)
                .or_default()
                .push((name, result));
        }
        for (module, tests) in modules {
            let mut depth = 1;
            if !module.is_empty() {
                let group = Group::Module(suite.clone(), module.to_string());
                let is_open = open.contains(&group);
                let these = Selection {
                    exact: true,
                    names: tests.iter().map(|(name, _)| (*name).clone()).collect(),
                    suite: suite.clone(),
                };
                let row = ListRow {
                    icon: Some(state_icon(worst(&tests))),
                    ..group_row(module, tests.len(), is_open, 1)
                };
                self.push(Listed::Group(group, vec![these]), row);
                if !is_open {
                    continue;
                }
                depth = 2;
            }
            for (name, result) in tests {
                let row = test_row(module_and_name(name).1, name, result, depth);
                self.push(listed_test(suite, name, result), row);
            }
        }
    }
}

// ========================================================================
// TestsView Implementations
// ========================================================================

impl TestsView {
    /// Whether it shows the project at `root` as of the count of changes
    /// `revision`.
    pub(in crate::window) fn is_fed(&self, root: &Path, revision: u64) -> bool {
        self.fed
            .as_ref()
            .is_some_and(|(fed, at)| fed == root && *at == revision)
    }

    /// Show `shown`, what is known of the project at `root` as of the count
    /// of changes `revision`, the cursor kept on the test it was on.
    pub(in crate::window) fn set_shown(&mut self, root: PathBuf, revision: u64, shown: &Shown) {
        let counts = shown.results.counts();
        let how = match shown.results.outcome {
            _ if shown.is_running => None,
            Some(Outcome::NotStarted) => Some("the last run did not start"),
            Some(Outcome::Stopped) => Some("the last run was stopped"),
            Some(Outcome::Whole) | None => None,
        };
        let parts = [Some(shown.name.clone()), Some(counts.in_words())];
        let parts = parts.into_iter().chain([how.map(str::to_string)]).flatten();
        let parts: Vec<String> = parts.filter(|part| !part.is_empty()).collect();
        self.summary = parts.join(" \u{b7} ");
        self.title = match counts.failed {
            0 => TITLE.to_string(),
            failed => format!("{TITLE} {failed}"),
        };
        self.fed = Some((root, revision));
        let on = self.on().cloned();
        let listing = Listing::of(shown.results, &self.open);
        self.listed = listing.listed;
        self.list.set_rows(listing.rows);
        if let Some(on) = on {
            self.select(|listed| listed.is_same(&on));
        }
    }

    /// What it asks of the window, taken once.
    pub(in crate::window) fn take_request(&mut self) -> Option<TestsRequest> {
        self.request.take()
    }

    /// What the cursor is on.
    fn on(&self) -> Option<&Listed> {
        self.listed.get(self.list.selected_row()?.key)
    }

    /// Put the cursor on the first row `is_it` accepts.
    fn select(&mut self, is_it: impl Fn(&Listed) -> bool) {
        if let Some(key) = self.listed.iter().position(is_it) {
            let heading = matches!(self.listed[key], Listed::Heading(_));
            self.list.select_key(key, heading);
        }
    }

    /// Put the cursor on the failure after the one it is on, or before it.
    fn step_failure(&mut self, forward: bool) {
        let at = self.list.selected_row().map_or(0, |row| row.key);
        let mut failures = (0..self.listed.len()).filter(|key| self.listed[*key].is_failure());
        let next = match forward {
            true => failures.find(|key| *key > at),
            false => failures.take_while(|key| *key < at).last(),
        };
        if let Some(next) = next {
            self.list.select_key(next, false);
        }
    }

    /// Open the group the cursor is on, or close it, or the group a test is
    /// in.
    fn fold(&mut self, open: bool) {
        let group = match self.on() {
            Some(Listed::Group(group, _)) => group.clone(),
            Some(Listed::Test(test)) if !open && !test.failed => {
                let suite = test.id.suite.clone();
                match module_and_name(&test.id.name).0 {
                    "" => Group::Suite(suite),
                    module => Group::Module(suite, module.to_string()),
                }
            }
            Some(Listed::Fault(..) | Listed::Heading(_) | Listed::Test(_)) | None => return,
        };
        let changed = match open {
            true => self.open.insert(group.clone()),
            false => self.open.remove(&group),
        };
        if changed {
            self.select(|listed| matches!(listed, Listed::Group(of, _) if *of == group));
            // The window has what the rows are made of: it feeds them again.
            self.fed = None;
        }
    }

    /// What to run for what the cursor is on, and what it is called.
    fn selected(&self) -> Option<(String, Vec<Selection>)> {
        let whole = |suite: &Arc<Suite>, names: Vec<String>| Selection {
            exact: true,
            names,
            suite: suite.clone(),
        };
        match self.on()? {
            Listed::Fault(suite, _) => Some((suite.title(), vec![whole(suite, Vec::new())])),
            Listed::Group(group, selections) if !selections.is_empty() => {
                let title = match group {
                    Group::Module(_, module) => module.clone(),
                    Group::Running => RUNNING.to_string(),
                    Group::Suite(suite) => suite.title(),
                };
                Some((format!("Tests in {title}"), selections.clone()))
            }
            Listed::Group(..) | Listed::Heading(_) => None,
            Listed::Test(Test { id, .. }) => {
                let these = whole(&id.suite, vec![id.name.clone()]);
                Some((format!("Test {}", id.name), vec![these]))
            }
        }
    }
}

impl PanelView for TestsView {
    /// The window feeds it again, whatever it missed.
    fn on_shown(&mut self) -> EditorOutcome {
        self.shown = true;
        self.fed = None;
        EditorOutcome::Consumed
    }

    fn on_hidden(&mut self) {
        self.shown = false;
    }

    fn next_tick(&self) -> Option<Instant> {
        self.list.next_spinner_tick(self.shown)
    }

    fn title(&self) -> String {
        match self.title.as_str() {
            "" => TITLE.to_string(),
            title => title.to_string(),
        }
    }

    fn list(&self) -> &PanelList {
        &self.list
    }

    fn list_mut(&mut self) -> &mut PanelList {
        &mut self.list
    }

    fn act(&mut self, act: ListAct) -> EditorOutcome {
        match act {
            ListAct::Open | ListAct::Toggle => match self.on() {
                Some(Listed::Fault(_, line)) => self.request = Some(TestsRequest::Output(*line)),
                Some(Listed::Group(group, _)) => self.fold(!self.open.contains(group)),
                Some(Listed::Test(test)) => {
                    self.request = Some(TestsRequest::Open(test.id.clone()));
                }
                Some(Listed::Heading(_)) | None => {}
            },
            ListAct::Collapse => self.fold(false),
            ListAct::Expand => self.fold(true),
            ListAct::OpenTool => self.request = Some(TestsRequest::Output(None)),
            ListAct::Down | ListAct::First | ListAct::Last | ListAct::Refresh | ListAct::Up => {}
        }
        EditorOutcome::Consumed
    }

    fn own_key(&mut self, key: &Key) -> Option<EditorOutcome> {
        match table::find(&KEYS, key)? {
            TestsAct::Debug => {
                if let Some(Listed::Test(_)) = self.on()
                    && let Some((_, selections)) = self.selected()
                {
                    let test = selections.into_iter().next();
                    self.request = test.map(TestsRequest::Debug);
                }
            }
            TestsAct::Next => self.step_failure(true),
            TestsAct::Output => match self.on() {
                Some(Listed::Fault(_, line)) => self.request = Some(TestsRequest::Output(*line)),
                Some(Listed::Test(test)) => {
                    self.request = Some(TestsRequest::Output(test.output_line));
                }
                // On a group the key opens it, as in every panel.
                Some(Listed::Group(..) | Listed::Heading(_)) | None => return None,
            },
            TestsAct::Previous => self.step_failure(false),
            TestsAct::Run => {
                let selected = self.selected();
                self.request = selected.map(|(title, these)| TestsRequest::Run(title, these));
            }
            TestsAct::Stop => self.request = Some(TestsRequest::Stop),
        }
        Some(EditorOutcome::Consumed)
    }
}

impl HostedView for TestsView {
    fn view(&self) -> Element<'_, Self> {
        if self.listed.is_empty() && self.summary.is_empty() {
            return list_view(self, NONE_RUN);
        }
        let summary = Element::from(text(self.summary.as_str()).muted())
            .padding_px(SUMMARY_PADDING_PX.0, SUMMARY_PADDING_PX.1);
        column([summary, list_view(self, "")]).gap(Space::Px(0.0))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether a test in `state` is listed under its package, rather than
/// first.
fn is_rest(state: State) -> bool {
    match state {
        State::Failed | State::Running => false,
        State::Ignored | State::NotRun | State::Passed => true,
    }
}

/// The state of `tests` to look at first.
fn worst(tests: &[(&String, &TestResult)]) -> State {
    let states = tests.iter().map(|(_, result)| result.state);
    // A test left out says nothing of the rest.
    let told = states.filter(|state| *state != State::Ignored);
    told.min().unwrap_or(State::Ignored)
}

/// The module `name` is in, empty for none, and its name there. The case a
/// name ends with can hold anything.
fn module_and_name(name: &str) -> (&str, &str) {
    let plain = name.find('[').unwrap_or(name.len());
    match name[..plain].rfind("::") {
        Some(at) => (&name[..at], &name[at + 2..]),
        None => ("", name),
    }
}

/// The symbol of `state`, in its color.
fn state_icon(state: State) -> RowIcon {
    let (name, meaning, color) = match state {
        State::Failed => ("error", "Failed", ThemeToken::Danger),
        State::Ignored => ("circle-slash", "Ignored", ThemeToken::Muted),
        State::NotRun => ("circle-outline", "Not run", ThemeToken::Warning),
        State::Passed => ("pass", "Passed", ThemeToken::Muted),
        State::Running => ("circle-outline", "Running", ThemeToken::Busy),
    };
    RowIcon::new(IconKind::Symbol { name }, meaning, color)
}

/// The test `name` of `suite`, as a row stands for it.
fn listed_test(suite: &Arc<Suite>, name: &str, result: &TestResult) -> Listed {
    Listed::Test(Test {
        failed: result.state == State::Failed,
        id: TestId {
            name: name.to_string(),
            suite: suite.clone(),
        },
        output_line: result.output_line,
    })
}

/// The row of a test called `label` here and `name` in full.
fn test_row(label: &str, name: &str, result: &TestResult, depth: usize) -> ListRow {
    let mut tooltip = vec![name.to_string()];
    tooltip.extend(result.message.iter().cloned());
    if let Some(place) = &result.place {
        tooltip.push(format!("{}:{}", place.path.display(), place.line));
    }
    ListRow {
        depth,
        description: result.message.first().cloned(),
        icon: Some(state_icon(result.state)),
        label: label.to_string(),
        tooltip: Some(tooltip.join("\n")),
        ..ListRow::default()
    }
}

/// The row of a group called `label` with `count` tests.
fn group_row(label: &str, count: usize, is_open: bool, depth: usize) -> ListRow {
    ListRow {
        depth,
        detail: Some(count.to_string()),
        fold: Some(is_open),
        label: label.to_string(),
        tooltip: Some(format!("{label}: {count}")),
        ..ListRow::default()
    }
}

/// The heading `label` over `count` rows.
fn heading_row(label: &str, count: usize) -> ListRow {
    ListRow {
        detail: Some(count.to_string()),
        heading: true,
        label: label.to_string(),
        ..ListRow::default()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use winter_test::project::{Target, Workspace};
    use winter_test::{Covers, Ending, Language, Project, Reader};

    use super::*;

    /// A run of one crate: a failure, two modules, and one left out.
    const RUN: &str = "     Running unittests src/lib.rs (target/debug/deps/a-0f)
running 4 tests
test m::tests::test_bad ... FAILED
test m::tests::test_good ... ok
test n::tests::test_far ... ok
test test_top ... ignored
failures:
---- m::tests::test_bad stdout ----
thread 'm::tests::test_bad' panicked at src/m.rs:7:5:
it broke
failures:
test result: FAILED. 2 passed; 1 failed; 1 ignored
";

    /// The project of crate `a`.
    fn project() -> Project {
        Project::Rust(Workspace {
            dir: "/w".into(),
            targets: vec![Target {
                dir: "/w".into(),
                name: "a".to_string(),
                package: "a".to_string(),
                selector: vec!["--lib".to_string()],
                source: "/w/src/lib.rs".into(),
            }],
        })
    }

    /// What `output` leaves of `results`, ended where `ending` says how.
    fn run(results: &mut Results, output: &str, ending: Option<Ending>) {
        let mut reader = Reader::new(&project());
        results.begin(&Covers::All(Language::Rust), SystemTime::now());
        for line in output.lines() {
            reader.read(line, results);
        }
        if let Some(ending) = ending {
            reader.end(ending, results);
        }
    }

    /// Hand `view` what is known, as its `revision`th change.
    fn feed(view: &mut TestsView, results: &Results, is_running: bool, revision: u64) {
        let shown = Shown {
            is_running,
            name: "w".to_string(),
            results,
        };
        view.set_shown("/w".into(), revision, &shown);
    }

    /// The view of [`RUN`], and what is known.
    fn view_of_run() -> (TestsView, Results) {
        let mut results = Results::default();
        run(&mut results, RUN, Some(Ending::Failed));
        let mut view = TestsView::default();
        view.on_shown();
        feed(&mut view, &results, false, 1);
        (view, results)
    }

    /// The rows' labels.
    fn labels(view: &TestsView) -> Vec<&str> {
        view.list
            .rows
            .iter()
            .map(|row| row.label.as_str())
            .collect()
    }

    /// Press `keys` on `view`, feeding it again as the window does.
    fn press(view: &mut TestsView, results: &Results, keys: &[&str]) {
        for key in keys {
            let key = winter_model::input::parse_chord_sequence(key).expect("a key")[0];
            view.own_key(&key);
            if view.fed.is_none() {
                feed(view, results, false, 1);
            }
        }
    }

    #[test]
    fn test_failures_come_first_and_the_rest_open_by_package_and_module() {
        let (mut view, results) = view_of_run();
        assert_eq!(view.title(), "Tests 1");
        assert_eq!(view.summary, "w \u{b7} 1 failed, 2 passed, 1 ignored");
        assert_eq!(labels(&view), [FAILED, "m::tests::test_bad", "a"]);
        view.select(|listed| matches!(listed, Listed::Group(..)));
        view.act(ListAct::Expand);
        feed(&mut view, &results, false, 1);
        assert_eq!(
            labels(&view)[2..],
            ["a", "test_top", "m::tests", "n::tests"]
        );
        view.select(|listed| matches!(listed, Listed::Group(Group::Module(..), _)));
        view.act(ListAct::Expand);
        feed(&mut view, &results, false, 1);
        assert_eq!(labels(&view)[4..], ["m::tests", "test_good", "n::tests"]);
        press(&mut view, &results, &["r"]);
        let Some(TestsRequest::Run(title, these)) = view.take_request() else {
            panic!("the group is run");
        };
        assert_eq!(
            (title.as_str(), these[0].names.len()),
            ("Tests in m::tests", 1)
        );
    }

    #[test]
    fn test_the_cursor_stays_on_its_test_as_it_runs_again() {
        let (mut view, mut results) = view_of_run();
        view.select(Listed::is_failure);
        run(&mut results, "", None);
        view.open.insert(Group::Running);
        feed(&mut view, &results, true, 2);
        assert!(
            matches!(view.on(), Some(Listed::Test(test)) if test.id.name == "m::tests::test_bad")
        );
        assert!(view.next_tick().is_some(), "its spinner turns");
        view.on_hidden();
        assert_eq!(view.next_tick(), None, "not while out of sight");
        view.on_shown();
        assert!(!view.is_fed(Path::new("/w"), 2), "it is fed again");
        run(&mut results, RUN, Some(Ending::Failed));
        feed(&mut view, &results, false, 3);
        assert_eq!(view.next_tick(), None, "idle");
    }

    #[test]
    fn test_keys_on_a_failure_ask_for_it_and_step_to_the_next() {
        let (mut view, results) = view_of_run();
        view.select(|listed| matches!(listed, Listed::Group(..)));
        press(&mut view, &results, &["["]);
        assert!(view.on().is_some_and(Listed::is_failure));
        press(&mut view, &results, &["l"]);
        assert_eq!(view.take_request(), Some(TestsRequest::Output(Some(7))));
        press(&mut view, &results, &["d"]);
        let Some(TestsRequest::Debug(selection)) = view.take_request() else {
            panic!("it is debugged");
        };
        assert_eq!(selection.names, ["m::tests::test_bad"]);
        view.act(ListAct::Open);
        assert!(matches!(view.take_request(), Some(TestsRequest::Open(_))));
        press(&mut view, &results, &["C-g"]);
        assert_eq!(view.take_request(), Some(TestsRequest::Stop));
    }

    #[test]
    fn test_every_state_is_a_bundled_symbol_named_in_words() {
        for state in [
            State::Failed,
            State::Ignored,
            State::NotRun,
            State::Passed,
            State::Running,
        ] {
            let icon = state_icon(state);
            assert!(!icon.name.is_empty());
            let is_bundled = crate::icons::name_for(&icon.kind).is_some();
            assert!(is_bundled, "{state:?} is drawn");
        }
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let (view, _) = view_of_run();
        let (unnamed, unlit) = super::super::tests::control_faults_in(view);
        assert!(unnamed.is_empty(), "unnamed: {unnamed:?}");
        assert!(unlit.is_empty(), "unlit under the pointer: {unlit:?}");
    }
}
