//! Running tests as the window does it: the test at the cursor, a file's,
//! or a project's, each run a build in a Compile buffer, whose output is
//! read into what is known of the project's tests as it comes. The marks in
//! the text editors and the Tests view show it.
//!
//! Nothing runs unasked and nothing is polled: a run's output is read when
//! its build has taken more of it in, and what is slow (asking Cargo what a
//! workspace holds, looking for a test's file) is done on a thread that
//! wakes the window.

pub(in crate::window) mod notice;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use winter_base::project;
use winter_base::wake::Waker;
use winter_compile::task::{Task, test_options};
use winter_compile::{CompileEditor, RunState};
use winter_model::editor::OpenTarget;
use winter_test::{
    At, Counts, Covers, Ending, FileResults, FileText, Language, Located, Outcome, Place, Plan,
    Project, Reader, Refusal, Results, Scope, Selection,
};
use winter_text::TextEditor;

use crate::window::App;
use crate::window::editor::EditorKind;
use crate::window::editor::buffers::{BufferId, Owner};
use crate::window::panels::views::test_results::TestsRequest;
use notice::TestNotice;

// ========================================================================
// Constants
// ========================================================================

/// The Compile buffer's command that ends its build.
const STOP_COMMAND: &str = "stop";

/// What Output calls a run of all of a project's tests, and of those that
/// failed.
const ALL_TITLE: &str = "All tests";
const FAILED_TITLE: &str = "Failed tests";

// ========================================================================
// Data Structures
// ========================================================================

/// What the window keeps of running tests.
pub(in crate::window) struct TestState {
    /// What the files were last marked by: the changes counted, and the
    /// text editors open.
    marked: Option<(u64, Vec<BufferId>)>,
    /// The project tested last.
    newest: Option<PathBuf>,
    projects: HashMap<PathBuf, Tested>,
    /// Counts the changes to what is known.
    revision: u64,
    /// What each Compile buffer that runs tests runs.
    runs: HashMap<BufferId, Run>,
    waker: Waker,
    work: Option<(Sender<Work>, Receiver<Work>)>,
}

/// What is known of one project's tests.
#[derive(Default)]
struct Tested {
    /// What was asked for last, to be run again.
    last: Option<Ask>,
    /// Where the tests of the files open are, as the last run has it.
    located: HashMap<PathBuf, Option<Located>>,
    /// The project in each language it was tested in.
    projects: HashMap<Language, Project>,
    results: Results,
    running: Option<Running>,
    /// The Compile buffer of the last run.
    ran_in: Option<BufferId>,
}

/// What a Compile buffer runs.
struct Run {
    covers: Covers,
    project: Project,
    root: PathBuf,
}

/// The run going on.
struct Running {
    buffer: BufferId,
    reader: Reader,
}

/// What was asked to run, as it is asked again.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Ask {
    /// What Output calls it.
    title: String,
    what: What,
}

/// Which tests were asked for.
#[derive(Clone, Debug, Eq, PartialEq)]
enum What {
    /// All, in the language of the file then in front.
    All(Option<PathBuf>),
    /// A file's, as it then is.
    File(PathBuf),
    /// These.
    These(Vec<Selection>),
}

/// What a thread working for the tests says.
enum Work {
    /// Where a test is.
    Found(Option<Place>),
    /// How to run what was asked for.
    Planned(Box<Planned>),
}

/// How to run what was asked for in a project.
struct Planned {
    /// What was asked for; `None` for the test at the cursor, which is
    /// asked for again by its name.
    ask: Option<Ask>,
    plan: Result<Plan, TestNotice>,
    root: PathBuf,
}

/// What the Tests view shows of a project.
pub(in crate::window) struct Shown<'a> {
    pub(in crate::window) is_running: bool,
    pub(in crate::window) name: String,
    pub(in crate::window) results: &'a Results,
}

// ========================================================================
// TestState
// ========================================================================

impl TestState {
    /// Nothing tested, `waker` waking the window as something is said.
    pub(in crate::window) fn new(waker: &Waker) -> Self {
        Self {
            marked: None,
            newest: None,
            projects: HashMap::new(),
            revision: 0,
            runs: HashMap::new(),
            waker: waker.clone(),
            work: None,
        }
    }

    /// The project to show, and the count of the changes to what is known.
    pub(in crate::window) fn showing(&self, front: &Path) -> Option<(PathBuf, u64)> {
        let root = match self.projects.contains_key(front) {
            true => front.to_path_buf(),
            false => self.newest.clone()?,
        };
        Some((root, self.revision))
    }

    /// What is known of the project at `root`.
    pub(in crate::window) fn shown(&self, root: &Path) -> Option<Shown<'_>> {
        let tested = self.projects.get(root)?;
        Some(Shown {
            is_running: tested.running.is_some(),
            name: project_name(root),
            results: &tested.results,
        })
    }

    /// Whether any project has been tested.
    pub(in crate::window) fn is_empty(&self) -> bool {
        self.projects.is_empty()
    }

    /// Whether the Compile buffer `run` runs tests.
    pub(in crate::window) fn is_run(&self, run: BufferId) -> bool {
        self.runs.contains_key(&run)
    }

    /// How the last run in the folder `root` left its tests; `None` where
    /// none has ended.
    pub(in crate::window) fn counts_in(&self, root: &Path) -> Option<Counts> {
        let results = &self.projects.get(root)?.results;
        results.outcome.map(|_| results.counts())
    }

    /// Run `work` on a thread of its own; the window hears what it makes.
    fn work_on(&mut self, work: impl FnOnce() -> Work + Send + 'static) {
        let to = self.work.get_or_insert_with(mpsc::channel).0.clone();
        let waker = self.waker.clone();
        let _ = thread::Builder::new()
            .name("winter test work".to_string())
            .spawn(move || {
                let _ = to.send(work());
                waker.wake();
            });
    }

    /// The next thing a thread said.
    fn next_work(&mut self) -> Option<Work> {
        self.work.as_ref()?.1.try_recv().ok()
    }

    /// What is known of the tests of each of `files`.
    fn marks_of(&mut self, files: Vec<PathBuf>) -> HashMap<PathBuf, FileResults> {
        let mut marks = HashMap::new();
        for file in files {
            // The deepest project over it: a worktree can sit inside one.
            let tested = self
                .projects
                .iter_mut()
                .filter(|(root, _)| file.starts_with(root))
                .max_by_key(|(root, _)| root.components().count());
            let known = tested.map(|(_, tested)| tested.in_file(&file));
            if let Some(known) = known.filter(|known| !known.is_empty()) {
                marks.insert(file, known);
            }
        }
        marks
    }
}

// ========================================================================
// Tested
// ========================================================================

impl Tested {
    /// What is known of the tests of `file`.
    fn in_file(&mut self, file: &Path) -> FileResults {
        let project = Language::of(file).and_then(|language| self.projects.get(&language));
        let Some(project) = project else {
            return FileResults::default();
        };
        let located = self
            .located
            .entry(file.to_path_buf())
            .or_insert_with(|| project.locate(file));
        match located {
            Some(Located {
                prefix: Some(prefix),
                suite,
            }) => self.results.in_file(suite, prefix),
            // Whose they are cannot be told for sure, so nothing is said.
            Some(Located { prefix: None, .. }) | None => FileResults::default(),
        }
    }
}

// ========================================================================
// What
// ========================================================================

impl What {
    /// What to run for it now.
    fn scope(self) -> Scope {
        match self {
            Self::All(front) => Scope::All(front),
            Self::File(path) => {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                Scope::File(FileText { path, text })
            }
            Self::These(selections) => Scope::These(selections),
        }
    }
}

// ========================================================================
// App: asking for tests
// ========================================================================

impl App {
    /// `Test: Run at Cursor`: run the test the cursor is in.
    pub(in crate::window) fn run_test_at_cursor(&mut self) {
        let Some((path, line, text)) = self.tested_subject() else {
            self.notify(TestNotice::Refused(Refusal::UnknownLanguage));
            return;
        };
        let (root, _) = self.compile_context();
        let file = FileText { path, text };
        self.plan_tests(root, None, move || Scope::At(At { file, line }));
    }

    /// `Test: Run File`: run the tests of the file in front.
    pub(in crate::window) fn run_test_file(&mut self) {
        let Some((path, _, _)) = self.tested_subject() else {
            self.notify(TestNotice::Refused(Refusal::UnknownLanguage));
            return;
        };
        let (root, _) = self.compile_context();
        let title = path.file_name().unwrap_or_default().to_string_lossy();
        let title = format!("Tests in {title}");
        let what = What::File(path);
        self.run_tests(root, Ask { title, what });
    }

    /// `Test: Run All`: run the tests of the project in front.
    pub(in crate::window) fn run_all_tests(&mut self) {
        let (root, file) = self.compile_context();
        let title = ALL_TITLE.to_string();
        let what = What::All(file);
        self.run_tests(root, Ask { title, what });
    }

    /// `Test: Run Failed`: run what failed when it was last run.
    pub(in crate::window) fn run_failed_tests(&mut self) {
        let Some(root) = self.tested_root() else {
            self.notify(TestNotice::NeverRun);
            return;
        };
        let tested = self.host.tests.projects.get(&root);
        let failed = tested.map_or_else(Vec::new, |tested| tested.results.failed());
        if failed.is_empty() {
            self.notify(TestNotice::NothingFailed);
            return;
        }
        let title = FAILED_TITLE.to_string();
        let what = What::These(failed);
        self.run_tests(root, Ask { title, what });
    }

    /// `Test: Run Again`: run what was run last, wherever the keyboard is.
    pub(in crate::window) fn run_tests_again(&mut self) {
        let last = self.tested_root().and_then(|root| {
            let last = self.host.tests.projects.get(&root)?.last.clone()?;
            Some((root, last))
        });
        match last {
            Some((root, ask)) => self.run_tests(root, ask),
            None => self.notify(TestNotice::NeverRun),
        }
    }

    /// `Test: Stop`: end the run going on.
    pub(in crate::window) fn stop_tests(&mut self) {
        let running = |tested: &Tested| tested.running.as_ref().map(|running| running.buffer);
        let in_front = self.tested_root();
        let tests = &self.host.tests;
        let buffer = in_front
            .and_then(|root| running(tests.projects.get(&root)?))
            .or_else(|| tests.projects.values().find_map(running));
        match buffer {
            Some(buffer) => self.run_compile_command(buffer, STOP_COMMAND),
            None => self.notify(TestNotice::NotRunning),
        }
    }

    /// Carry out what the Tests view asked of the project it shows.
    pub(in crate::window) fn carry_out_tests_request(&mut self, request: TestsRequest) {
        let Some((root, _)) = self.host.tests.showing(&self.front_root()) else {
            return;
        };
        match request {
            TestsRequest::Debug(selection) => {
                self.focus_main_area();
                self.debug_known_test(root, selection);
            }
            TestsRequest::Open(id) => {
                let result = self.host.tests.projects.get(&root);
                let place = result
                    .and_then(|tested| tested.results.test(&id)?.place.clone())
                    .filter(|place| place.path.is_file());
                match place {
                    Some(place) => self.open_test_place(Some(place)),
                    None => self.host.tests.work_on(move || Work::Found(id.find())),
                }
            }
            TestsRequest::Output(line) => {
                let ran_in = self.host.tests.projects.get(&root);
                let run = ran_in.and_then(|tested| tested.ran_in);
                match run.filter(|run| self.is_run(*run)) {
                    Some(run) => self.show_test_output(run, line),
                    None => self.notify(TestNotice::NoOutput),
                }
            }
            TestsRequest::Run(title, selections) => {
                let what = What::These(selections);
                self.run_tests(root, Ask { title, what });
            }
            TestsRequest::Stop => self.stop_tests(),
        }
    }

    /// The project whose tests a command from here means: the one in front,
    /// else the one tested last.
    fn tested_root(&self) -> Option<PathBuf> {
        let (root, _) = self.compile_context();
        self.host.tests.showing(&root).map(|(root, _)| root)
    }

    /// The project the main tab last worked in is of.
    pub(in crate::window) fn front_root(&self) -> PathBuf {
        let front = self.layout().main_return();
        let file = self.open_tabs.page(&front).and_then(|slot| {
            slot.page
                .with_kind(|text: &TextEditor| text.debug_place().0)
        });
        let dir = file
            .as_deref()
            .and_then(Path::parent)
            .map_or_else(|| self.working_dir(), Path::to_path_buf);
        project::root(&dir)
    }

    /// The file in front, the cursor's line (from 1), and its text, where
    /// its tests can be run.
    fn tested_subject(&self) -> Option<(PathBuf, u32, String)> {
        let path = self.focused_local_text()?.path;
        Language::of(&path)?;
        let focused = self.layout().focused();
        let slot = self.open_tabs.page(&focused)?;
        slot.page.with_kind(|text: &TextEditor| {
            let (path, line) = text.debug_place();
            (path, line, text.debug_text())
        })
    }

    // --------------------------------------------------------------------
    // Running
    // --------------------------------------------------------------------

    /// Run what `ask` asks for in the project at `root`.
    fn run_tests(&mut self, root: PathBuf, ask: Ask) {
        let what = ask.what.clone();
        self.plan_tests(root, Some(ask), move || what.scope());
    }

    /// Work out how to run `scope` in the project at `root`, on a thread,
    /// with what is being edited saved for it to read.
    fn plan_tests(
        &mut self,
        root: PathBuf,
        ask: Option<Ask>,
        scope: impl FnOnce() -> Scope + Send + 'static,
    ) {
        self.save_edited_files();
        self.host.tests.work_on(move || {
            let plan = test_options(&root)
                .map_err(TestNotice::BadOptions)
                .and_then(|options| {
                    Plan::new(&root, scope(), &options).map_err(TestNotice::Refused)
                });
            Work::Planned(Box::new(Planned { ask, plan, root }))
        });
    }

    /// Start the run `planned`, in a Compile buffer.
    fn start_tests(&mut self, planned: Planned) {
        let Planned { ask, plan, root } = planned;
        let plan = match plan {
            Ok(plan) => plan,
            Err(notice) => {
                self.notify(notice);
                return;
            }
        };
        let ask = ask.unwrap_or_else(|| Ask {
            title: title_of(&plan.covers),
            what: match &plan.covers {
                Covers::All(_) => What::All(None),
                Covers::These(selections) => What::These(selections.clone()),
            },
        });
        let task = Task {
            env: plan.env,
            name: ask.title.clone(),
            tests: true,
            ..Task::shell(plan.command.clone(), plan.project.dir().to_path_buf())
        };
        let run = self.build_buffer(&root, task);
        let mut runs = std::mem::take(&mut self.host.tests.runs);
        runs.retain(|run, _| self.is_run(*run));
        runs.insert(
            run,
            Run {
                covers: plan.covers,
                project: plan.project,
                root: root.clone(),
            },
        );
        self.host.tests.runs = runs;
        self.host.tests.projects.entry(root).or_default().last = Some(ask);
        self.notify(TestNotice::Started(plan.command));
        self.run_compile_command(run, winter_compile::RERUN_COMMAND);
    }

    /// The Compile buffer `run` is starting its build: where it runs tests,
    /// they are running from now, and another run of the project's ends.
    pub(in crate::window) fn on_test_run_start(&mut self, run: BufferId) {
        let tests = &mut self.host.tests;
        let Some(Run {
            covers,
            project,
            root,
        }) = tests.runs.get(&run)
        else {
            return;
        };
        let tested = tests.projects.entry(root.clone()).or_default();
        let replaced = tested.running.take();
        if let Some(mut replaced) = replaced.as_ref().map(|_| Reader::new(project)) {
            replaced.end(Ending::Stopped, &mut tested.results);
        }
        tested.results.begin(covers, winter_text::start_of_tests());
        tested.located.clear();
        tested.projects.insert(project.language(), project.clone());
        tested.ran_in = Some(run);
        tested.running = Some(Running {
            buffer: run,
            reader: Reader::new(project),
        });
        tests.newest = Some(root.clone());
        tests.revision += 1;
        if let Some(other) = replaced.filter(|replaced| replaced.buffer != run) {
            self.run_compile_command(other.buffer, STOP_COMMAND);
        }
    }

    // --------------------------------------------------------------------
    // Hearing
    // --------------------------------------------------------------------

    /// Take what the threads and the runs have said, and mark the files by
    /// it. Whether anything needs drawing again.
    pub(in crate::window) fn deliver_tests(&mut self) -> bool {
        let mut any = false;
        while let Some(work) = self.host.tests.next_work() {
            match work {
                Work::Found(place) => self.open_test_place(place),
                Work::Planned(planned) => self.start_tests(*planned),
            }
            any = true;
        }
        any | self.read_test_runs() | self.mark_tested_files()
    }

    /// Read what the runs going on have written since last read, and settle
    /// those that ended.
    fn read_test_runs(&mut self) -> bool {
        let projects = &self.host.tests.projects;
        let going: Vec<(PathBuf, BufferId, usize)> = projects
            .iter()
            .filter_map(|(root, tested)| {
                let running = tested.running.as_ref()?;
                Some((root.clone(), running.buffer, running.reader.at()))
            })
            .collect();
        let mut any = false;
        for (root, buffer, at) in going {
            let said = self.compile_editor(buffer, |editor: &CompileEditor| {
                let ending = editor.has_ended().then(|| ending_of(editor.run_state()));
                (editor.output_since(at), ending)
            });
            // A run whose buffer is gone went with it.
            let ((from, lines), ending) = said.unwrap_or(((at, Vec::new()), Some(Ending::Stopped)));
            if lines.is_empty() && ending.is_none() {
                continue;
            }
            any = true;
            self.host.tests.revision += 1;
            let Some(tested) = self.host.tests.projects.get_mut(&root) else {
                continue;
            };
            let Some(running) = &mut tested.running else {
                continue;
            };
            running.reader.skip_to(from);
            for line in &lines {
                running.reader.read(line, &mut tested.results);
            }
            if let Some(ending) = ending {
                running.reader.end(ending, &mut tested.results);
                tested.running = None;
                let notice = notice_of(&tested.results);
                self.notify(notice);
                // An agent's row says how its tests stand.
                self.sync_sessions_view();
            }
        }
        any
    }

    /// Show what is known of the tests of the files open, where either has
    /// changed.
    fn mark_tested_files(&mut self) -> bool {
        if self.host.tests.is_empty() {
            return false;
        }
        let texts: Vec<BufferId> = self
            .open_tabs
            .editor_buffers()
            .filter(|(_, held)| held.kind == EditorKind::Text)
            .map(|(buffer, _)| buffer)
            .collect();
        let now = Some((self.host.tests.revision, texts));
        if self.host.tests.marked == now {
            return false;
        }
        let files = now.iter().flat_map(|(_, texts)| texts);
        let files = files.filter_map(|buffer| {
            let slot = self.open_tabs.buffer_page(*buffer)?;
            slot.page
                .with_kind(|text: &TextEditor| text.debug_place().0)
        });
        let files: Vec<PathBuf> = files.collect();
        winter_text::mark_tests(self.host.tests.marks_of(files));
        self.host.tests.marked = now;
        true
    }

    /// Open the file a test is in, or say that none is.
    fn open_test_place(&mut self, place: Option<Place>) {
        let Some(Place { line, path }) = place else {
            self.notify(TestNotice::NoSource);
            return;
        };
        self.focus_main_area();
        self.open_path_editor(OpenTarget::at(path, line as usize, None));
        self.dirty = true;
    }

    /// Show the run in buffer `run` in the main area, at its output's line
    /// `line`.
    fn show_test_output(&mut self, run: BufferId, line: Option<usize>) {
        self.show_build_in_main_area(run);
        if let Some(line) = line
            && let Some(slot) = self.open_tabs.owner_page_mut(Owner::Buffer(run))
        {
            slot.page
                .with_kind_mut(|editor: &mut CompileEditor| editor.go_to_output_line(line));
        }
        self.dirty = true;
    }
}

// ========================================================================
// Functions
// ========================================================================

/// How a build that ended as `state` ends a run of tests.
fn ending_of(state: RunState) -> Ending {
    match state {
        RunState::Failed => Ending::Failed,
        RunState::Succeeded => Ending::Passed,
        RunState::Idle | RunState::Running | RunState::Stopped => Ending::Stopped,
    }
}

/// What to say of the run that left `results`.
fn notice_of(results: &Results) -> TestNotice {
    let counts = results.last_counts();
    match results.outcome {
        Some(Outcome::Stopped) | None => TestNotice::Stopped,
        Some(Outcome::NotStarted) => TestNotice::NotStarted,
        Some(Outcome::Whole) if counts.failed > 0 => TestNotice::Failed(counts),
        Some(Outcome::Whole) if counts.total() == 0 => TestNotice::NoneRan,
        Some(Outcome::Whole) => TestNotice::AllWell(counts),
    }
}

/// What Output calls a run of `covers`: the name of its first test.
fn title_of(covers: &Covers) -> String {
    let first = match covers {
        Covers::All(_) => None,
        Covers::These(selections) => selections.first(),
    };
    let name = first.and_then(|selection| selection.names.first());
    name.map_or_else(|| ALL_TITLE.to_string(), |name| format!("Test {name}"))
}

/// What the project at `root` is called.
fn project_name(root: &Path) -> String {
    root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use winter_model::input::parse_chord_sequence;
    use winter_model::layout::BottomPanelKind;

    use super::*;
    use crate::window::agents::{Agent, AgentAction, Allowed};
    use crate::window::input::overlay::Overlay;

    /// How long a crate of one file may take to build and test.
    const RUN_LIMIT: Duration = Duration::from_secs(90);

    /// A crate of two tests, one failing, at a path of this process's own.
    fn crate_at(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("winter-{name}-{}", std::process::id()));
        fs::create_dir_all(dir.join("src")).expect("a folder");
        // A repository, as projects are: its root is the project's.
        fs::create_dir_all(dir.join(".git")).expect("a folder");
        let manifest = "[package]\nname = \"tried\"\nedition = \"2021\"\n[workspace]\n";
        fs::write(dir.join("Cargo.toml"), manifest).expect("a manifest");
        let code = "#[test]\nfn good() {}\n\n#[test]\nfn bad() {\n    assert_eq!(1, 2);\n}\n";
        fs::write(dir.join("src/lib.rs"), code).expect("a file");
        dir.canonicalize().expect("it is there")
    }

    /// Turn the window over until the run of `root`'s tests asked for has
    /// started and ended.
    fn run_out(app: &mut App, root: &Path) {
        let until = Instant::now() + RUN_LIMIT;
        for going in [true, false] {
            let is_there = |app: &App| {
                let tested = app.host.tests.projects.get(root);
                tested.is_some_and(|tested| tested.running.is_some() == going)
            };
            while !is_there(app) {
                assert!(Instant::now() < until, "the tests did not end");
                app.tick_editors(Instant::now());
                app.deliver_tests();
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn test_a_files_tests_run_and_what_failed_is_marked_shown_and_run_again() {
        let root = crate_at("testing-run");
        let file = root.join("src/lib.rs");
        let mut app = App::new();
        app.open_path_editor(OpenTarget::at(file.clone(), 5, None));
        for key in parse_chord_sequence("C-c C-t").expect("chords") {
            app.route_key(true, key);
        }
        run_out(&mut app, &root);
        let counts = app.host.tests.counts_in(&root).expect("it has run");
        assert_eq!((counts.passed, counts.failed), (0, 1), "the cursor's alone");
        app.run_test_file();
        run_out(&mut app, &root);
        let counts = app.host.tests.counts_in(&root).expect("it has run");
        assert_eq!((counts.passed, counts.failed), (1, 1));
        let marks = app.host.tests.marks_of(vec![file.clone()]);
        let state = |name| marks[&file].of(name).map(|result| result.state);
        assert_eq!(state("good"), Some(winter_test::State::Passed));
        assert_eq!(state("bad"), Some(winter_test::State::Failed));

        app.open_bottom_view(BottomPanelKind::Tests, false);
        let agent = Agent {
            base: Some("main".to_string()),
            branch: "tried".to_string(),
            kind: "claude".to_string(),
            running: false,
            worktree: root.clone(),
        };
        app.act_on_agent(AgentAction::Merge, agent, Allowed::default());
        let is_asked = matches!(app.parts.overlay, Some(Overlay::Confirm(_)));
        assert!(is_asked, "merging what failed asks first");

        let failed = app.host.tests.projects[&root].results.failed();
        assert_eq!(failed[0].names, ["bad"]);
        let fixed = fs::read_to_string(&file).expect("the file");
        fs::write(&file, fixed.replace("(1, 2)", "(2, 2)")).expect("fixed");
        app.run_failed_tests();
        run_out(&mut app, &root);
        let counts = app.host.tests.counts_in(&root).expect("it has run");
        assert_eq!((counts.passed, counts.failed), (2, 0), "the other is kept");
        assert!(!app.deliver_tests(), "idle, it has nothing to do");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_with_no_tests_run_asking_for_them_again_says_so() {
        let mut app = App::new();
        app.run_tests_again();
        app.run_failed_tests();
        app.stop_tests();
        assert!(app.host.tests.is_empty());
        assert!(!app.deliver_tests());
    }
}
