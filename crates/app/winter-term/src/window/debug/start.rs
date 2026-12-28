//! Starting to debug: finding what a project has to debug, building it,
//! attaching to what runs already, and installing the debuggers.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;

use misty::picker::{Resume, Row, RowKey};
use winter_compile::task::test_options;
use winter_dap::adapters::{self, INSTALL_COMMAND_TITLE, Language};
use winter_dap::launch::{self, Build, BuildCommand, Config, Host, PROJECT_DEBUG, Process, Run};
use winter_dap::session::Phase;
use winter_model::editor::OpenTarget;
use winter_test::Selection;
use winter_text::TextEditor;

use super::DebugState;
use super::console::LineKind;
use super::notice::DebugNotice;
use crate::window::App;
use crate::window::picker::WindowOutcome;
use crate::window::picker::sources::{Entry, Listing, Typed};
use crate::window::testing::notice::TestNotice;

// ========================================================================
// Constants
// ========================================================================

/// The environment variable naming the toolchain Winter itself was run
/// under, left out of a build so the project's own is used.
const RUSTUP_TOOLCHAIN: &str = "RUSTUP_TOOLCHAIN";

/// The rows after what a project has to debug.
const TYPE_A_COMMAND: &str = "Type a Command Line…";
const ATTACH: &str = "Attach to a Process…";
const WRITE_FILE: &str = "Write This Project's Debug File…";

/// What a new project's list says of itself.
const NEW_DEBUG_FILE: &str = r#"# What F5 offers to debug in this project, over what Winter finds by itself.
# The debugger page of the Winter guide lists every field.
debug = [
  # { name = "serve", cargo = "build --bin serve", args = ["--port", "8080"] }
  # { name = "script", program = "scripts/run.py", terminal = true }
  # { name = "worker", attach = "worker" }
]
"#;

/// The longest a process's command line is shown.
const MAX_COMMAND_CHARS: usize = 160;

// ========================================================================
// Data Structures
// ========================================================================

/// What a list or a question about debugging was answered with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum DebugChoice {
    /// Stop at the function of this name.
    AddFunction(String),
    /// Watch this expression.
    AddWatch(String),
    /// Choose a process to attach to.
    AskProcess,
    /// Type a program and its arguments.
    AskCommandLine,
    /// Attach to the process with this id, of this name.
    Attach(u32, String),
    /// Change what the breakpoint asked about does.
    Breakpoint(BreakpointEdit),
    /// Debug this command line.
    CommandLine(String),
    /// Debug this one of what was offered.
    Config(usize),
    /// Ask for something of the breakpoint asked about.
    EditBreakpoint(BreakpointPart),
    /// Stop at this kind of exception, or no more.
    Exception(String),
    /// Install the debugger with this id.
    Install(&'static str),
    /// Watch this in place of the expression asked about.
    ReplaceWatch(String),
    /// Have the variable asked about hold this.
    SetValue(String),
    /// Step into this one of the calls the line makes.
    StepInto(i64),
    /// Open the project's list, made where there is none.
    WriteFile,
}

/// A part of a breakpoint that is typed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum BreakpointPart {
    Condition,
    Hits,
    Log,
}

/// A change to a breakpoint.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum BreakpointEdit {
    /// This part of it says this now; empty takes it away.
    Part(BreakpointPart, String),
    Remove,
    /// Turn it on or off.
    Toggle,
}

/// A program being built to be debugged.
pub(super) struct Building {
    pub(super) config: Config,
    id: u64,
    /// The build's process, which leads a group of its own.
    pid: Option<u32>,
}

/// What a thread working for the debugger has to say.
pub(super) enum Work {
    /// The build of this number has ended.
    Built(u64, Result<Option<PathBuf>, String>),
    /// It wrote a line.
    BuildSaid(u64, String),
    /// What there is to debug was found.
    Found(Found),
    /// The user's processes, for a program to attach to.
    Processes(Config, Vec<ProcessRow>),
    /// The test to debug, or what is wrong with the project's list.
    Test(PathBuf, Result<Option<Config>, String>),
}

/// What a project has to debug.
pub(super) struct Found {
    configs: Vec<Config>,
    /// What is wrong with the project's list.
    problem: Option<String>,
    root: PathBuf,
    /// Whether the only one there is starts at once.
    start: bool,
}

/// A process that may be attached to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ProcessRow {
    command: String,
    name: String,
    pid: u32,
}

// ========================================================================
// DebugState: work on other threads
// ========================================================================

impl DebugState {
    /// What a thread working for the debugger said next.
    pub(super) fn next_work(&mut self) -> Option<Work> {
        self.work.as_ref()?.1.try_recv().ok()
    }

    /// Run `work` on a thread of its own, which says things by what it is
    /// handed, each waking the window.
    fn work_on(&mut self, work: impl FnOnce(&dyn Fn(Work)) + Send + 'static) {
        let to = self.work.get_or_insert_with(mpsc::channel).0.clone();
        let waker = self.waker.clone();
        let say = move |said: Work| {
            let _ = to.send(said);
            waker.wake();
        };
        let _ = thread::Builder::new()
            .name("winter debug work".to_string())
            .spawn(move || work(&say));
    }

    /// Stop the build under way, if one is. What it says yet is ignored.
    pub(super) fn cancel_build(&mut self) -> bool {
        let Some(building) = self.building.take() else {
            return false;
        };
        #[cfg(unix)]
        if let Some(pid) = building.pid.and_then(|pid| i32::try_from(pid).ok()) {
            winter_base::process::signal_group(pid, libc::SIGTERM);
        }
        self.console.say(LineKind::Aside, "The build was stopped");
        self.revision += 1;
        true
    }
}

// ========================================================================
// App: starting
// ========================================================================

impl App {
    /// `F5`: let a stopped program go on, else start one: what was debugged
    /// last in this project, or what it has to offer.
    pub(in crate::window) fn start_or_continue(&mut self) {
        let phase = self.host.debug.session().map(|session| session.phase());
        match phase {
            Some(Phase::Stopped) => self.on_debugged(|session, _| session.resume()),
            Some(Phase::Running) => self.notify(DebugNotice::Running),
            Some(Phase::Starting | Phase::Stopping | Phase::Ended) => {
                self.notify(DebugNotice::Underway);
            }
            None if self.host.debug.is_building() => self.notify(DebugNotice::Underway),
            None => {
                let (root, _) = self.compile_context();
                match self.host.debug.last.get(&root).cloned() {
                    Some(config) => self.begin_debugging(config),
                    None => self.find_debuggable(true),
                }
            }
        }
    }

    /// Offer what the project has to debug.
    pub(in crate::window) fn choose_what_to_debug(&mut self) {
        self.find_debuggable(false);
    }

    /// Look for what the project has to debug, on another thread: Cargo is
    /// asked for its programs. With `start`, the only one starts at once.
    fn find_debuggable(&mut self, start: bool) {
        let (root, file) = self.compile_context();
        if std::mem::replace(&mut self.host.debug.finding, true) {
            return;
        }
        self.host.debug.work_on(move |say| {
            let (mut configs, problem) = match launch::listed(&root) {
                Ok(configs) => (configs, None),
                Err(why) => (Vec::new(), Some(why)),
            };
            configs.extend(launch::detected(&root, file.as_deref()));
            say(Work::Found(Found {
                configs,
                problem,
                root,
                start,
            }));
        });
    }

    /// Debug the test the cursor is in.
    pub(in crate::window) fn debug_test_at_cursor(&mut self) {
        let Some((path, line, text)) = self.debug_subject() else {
            self.notify(DebugNotice::NotDebuggable);
            return;
        };
        let (root, _) = self.compile_context();
        self.debug_test(root, move |root| {
            Ok(launch::test_at(
                root,
                &path,
                &text,
                line,
                &test_options(root)?,
            ))
        });
    }

    /// Debug `test` of the project at `root`, known from a run of it.
    pub(in crate::window) fn debug_known_test(&mut self, root: PathBuf, test: Selection) {
        self.debug_test(root, move |root| {
            Ok(launch::known_tests(root, &test, &test_options(root)?))
        });
    }

    /// Debug the test of the project at `root` that `find` works out how to
    /// run, on another thread.
    fn debug_test(
        &mut self,
        root: PathBuf,
        find: impl FnOnce(&Path) -> Result<Option<Config>, String> + Send + 'static,
    ) {
        self.host.debug.work_on(move |say| {
            let config = find(&root);
            say(Work::Test(root, config));
        });
    }

    /// The file in front, the cursor's line (from 1), and its text, where
    /// a debugger reads it.
    pub(super) fn debug_subject(&self) -> Option<(PathBuf, u32, String)> {
        let focused = self.layout().focused();
        let slot = self.open_tabs.page(&focused)?;
        let found = slot.page.with_kind(|text: &TextEditor| {
            let (path, line) = text.debug_place();
            (path, line, text.debug_text())
        })?;
        super::is_debuggable(&found.0).then_some(found)
    }

    /// Ask for a program and its arguments to debug.
    pub(in crate::window) fn ask_debug_command_line(&mut self) {
        let typed = Typed::new("debug-command", "Debug a command line", |line| {
            Some(WindowOutcome::Debug(DebugChoice::CommandLine(
                line.to_string(),
            )))
        })
        .placeholder("Program, then its arguments");
        self.open_typed(typed, "");
    }

    /// Offer the user's processes to attach to.
    pub(in crate::window) fn attach_to_process(&mut self) {
        let (root, _) = self.compile_context();
        let config = Config::new(
            "process",
            Language::Native,
            Run::Process(Process::Ask),
            &root,
        );
        self.find_processes(config);
    }

    /// List the processes `config` may attach to, on another thread.
    fn find_processes(&mut self, config: Config) {
        self.host.debug.work_on(move |say| {
            let found = processes(config.host.as_ref());
            say(Work::Processes(config, found));
        });
    }

    /// Open the project's list of what it has to debug, made where there
    /// is none.
    pub(in crate::window) fn edit_debug_file(&mut self) {
        let (root, _) = self.compile_context();
        let path = root.join(PROJECT_DEBUG);
        if !path.exists() {
            let made = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, NEW_DEBUG_FILE));
            if let Err(e) = made {
                self.notify(DebugNotice::ProjectFile(e.to_string()));
                return;
            }
        }
        self.focus_main_area();
        self.open_path_editor(OpenTarget::file(path));
    }

    /// Take what a thread working for the debugger said.
    pub(super) fn take_debug_work(&mut self, work: Work) {
        match work {
            Work::BuildSaid(id, line) => {
                let debug = &mut self.host.debug;
                if debug.building.as_ref().is_some_and(|it| it.id == id) {
                    debug.console.say(LineKind::Program, &line);
                }
            }
            Work::Built(id, result) => {
                let debug = &mut self.host.debug;
                let Some(building) = debug.building.take_if(|it| it.id == id) else {
                    return;
                };
                debug.revision += 1;
                match result {
                    Ok(built) => self.start_debugged(building.config, built.as_deref()),
                    Err(why) => {
                        // Those it was to run with are of no use without it.
                        debug.queued.clear();
                        debug.console.say(LineKind::Error, &why);
                        self.notify(DebugNotice::BuildFailed(building.config.name));
                    }
                }
            }
            Work::Found(found) => self.offer_found(found),
            Work::Processes(config, found) => self.offer_processes(config, found),
            Work::Test(root, Ok(Some(config))) => {
                self.host.debug.last.insert(root, config.clone());
                self.begin_debugging(config);
            }
            Work::Test(_, Ok(None)) => self.notify(DebugNotice::NoTest),
            Work::Test(_, Err(why)) => self.notify(TestNotice::BadOptions(why)),
        }
    }

    /// Start the only thing found, or offer them all.
    fn offer_found(&mut self, found: Found) {
        let Found {
            configs,
            problem,
            root,
            start,
        } = found;
        self.host.debug.finding = false;
        if let Some(problem) = problem {
            self.notify(DebugNotice::ProjectFile(problem));
        }
        if let ([config], true) = (configs.as_slice(), start) {
            let config = config.clone();
            self.host.debug.last.insert(root, config.clone());
            self.begin_debugging(config);
            return;
        }
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut listing = Listing::new("debug", format!("Debug in {name}"))
            .placeholder("Program or test")
            .resume(Resume::Never);
        for (index, config) in configs.iter().enumerate() {
            let row = Row::new(RowKey(0), config.title()).with_description(about(config));
            let outcome = WindowOutcome::Debug(DebugChoice::Config(index));
            listing.push(Entry::new(row, outcome));
        }
        for (label, choice) in [
            (TYPE_A_COMMAND, DebugChoice::AskCommandLine),
            (ATTACH, DebugChoice::AskProcess),
            (WRITE_FILE, DebugChoice::WriteFile),
        ] {
            let row = Row::new(RowKey(0), label);
            listing.push(Entry::new(row, WindowOutcome::Debug(choice)));
        }
        self.host.debug.choices = Some((root, configs));
        self.open_picker(Box::new(listing));
    }

    /// Offer `found` to attach to, or attach to the one `config` names.
    fn offer_processes(&mut self, config: Config, mut found: Vec<ProcessRow>) {
        if let Run::Process(Process::Named(wanted)) = &config.run {
            found.retain(|process| process.name == *wanted);
            match found.as_slice() {
                [] => {
                    self.notify(DebugNotice::NoProcess(wanted.clone()));
                    return;
                }
                [only] => {
                    let mut config = config.clone();
                    config.run = Run::Process(Process::Id(only.pid));
                    self.host.debug.begun = Some(config.clone());
                    self.start_debugged(config, None);
                    return;
                }
                _ => {}
            }
        }
        let mut listing = Listing::new("debug-process", "Attach to a process")
            .placeholder("Program")
            .resume(Resume::Never);
        for process in found {
            let note = format!("{}  {}", process.pid, process.command);
            let row = Row::new(RowKey(0), process.name.clone()).with_description(note);
            let choice = DebugChoice::Attach(process.pid, process.name);
            listing.push(Entry::new(row, WindowOutcome::Debug(choice)));
        }
        let root = config.cwd.clone();
        self.host.debug.choices = Some((root, vec![config]));
        self.open_picker(Box::new(listing));
    }

    /// Attach to the process `pid`, called `name`, as the list was asked
    /// for.
    pub(super) fn attach_to(&mut self, pid: u32, name: &str) {
        let asked = self.host.debug.choices.take();
        let Some(mut config) = asked.and_then(|(_, mut configs)| configs.pop()) else {
            return;
        };
        if config.adapter.is_none() && config.host.is_none() {
            config.language = language_of(name);
        }
        config.name = name.to_string();
        config.run = Run::Process(Process::Id(pid));
        self.host.debug.begun = Some(config.clone());
        self.start_debugged(config, None);
    }

    /// Debug this one of what was offered.
    pub(super) fn debug_choice(&mut self, index: usize) {
        let offered = self.host.debug.choices.take();
        let Some((root, config)) =
            offered.and_then(|(root, configs)| Some((root, configs.into_iter().nth(index)?)))
        else {
            return;
        };
        self.host.debug.last.insert(root, config.clone());
        self.begin_debugging(config);
    }

    /// Debug the program and arguments `line` types.
    pub(super) fn debug_command_line(&mut self, line: &str) {
        let (root, _) = self.compile_context();
        if let Some(config) = Config::typed(line, &root) {
            self.host.debug.last.insert(root, config.clone());
            self.begin_debugging(config);
        }
    }

    /// Build what `config` says and debug it. A program debugged already
    /// is let end first.
    pub(super) fn begin_debugging(&mut self, config: Config) {
        if self.host.debug.is_on() {
            self.host.debug.restarting = Some(config);
            self.end_debugging();
            return;
        }
        self.host.debug.begun = Some(config.clone());
        self.host.debug.queued = config.others().into();
        self.save_edited_files();
        self.build_or_start(config, true);
    }

    /// Start what is still to be started along with what runs.
    fn start_queued(&mut self) {
        if let Some(config) = self.host.debug.queued.pop_front() {
            self.build_or_start(config, false);
        }
    }

    /// Build what `config` says, where it says so, and debug it; `first`
    /// clears the console.
    fn build_or_start(&mut self, config: Config, first: bool) {
        if let Run::Process(Process::Ask | Process::Named(_)) = config.run {
            self.find_processes(config);
            return;
        }
        self.show_debug_console();
        match config.build_command() {
            Some(build) => {
                if first {
                    self.host.debug.console.clear();
                }
                self.build_debugged(config, build);
            }
            None => self.start_debugged(config, None),
        }
    }

    /// Run `build` on another thread, its words in the Debug Console.
    fn build_debugged(&mut self, config: Config, mut build: BuildCommand) {
        let debug = &mut self.host.debug;
        debug
            .console
            .say(LineKind::Aside, &format!("Building {}", config.name));
        let id = debug.next_id;
        debug.next_id += 1;
        let is_cargo = matches!(config.build, Some(Build::Cargo(_)));
        let is_test = config.build.as_ref().is_some_and(Build::is_test);
        // A script's output joins its errors, which are what is shown.
        if let (Some(Build::Shell(_)), Some(line)) = (&config.build, build.argv.last_mut()) {
            line.insert_str(0, "exec 1>&2\n");
        }
        let started = start_build(&build);
        debug.building = Some(Building {
            config,
            id,
            pid: started.as_ref().ok().map(std::process::Child::id),
        });
        debug.revision += 1;
        let mut child = match started {
            Ok(child) => child,
            Err(e) => {
                let program = build.argv.first().cloned().unwrap_or_default();
                let why = format!("{program}: {e}");
                self.take_debug_work(Work::Built(id, Err(why)));
                return;
            }
        };
        debug.work_on(move |say| {
            let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
            let output = thread::scope(|scope| {
                // Where Cargo says what it made.
                let read = scope.spawn(move || {
                    let mut output = String::new();
                    if let Some(mut stdout) = stdout {
                        let _ = stdout.read_to_string(&mut output);
                    }
                    output
                });
                for line in stderr.into_iter().flat_map(|it| BufReader::new(it).lines()) {
                    say(Work::BuildSaid(id, line.unwrap_or_default()));
                }
                read.join().unwrap_or_default()
            });
            let result = match child.wait() {
                Ok(status) if status.success() => Ok(is_cargo
                    .then(|| launch::built_program(&output, is_test))
                    .flatten()),
                Ok(status) => Err(format!("The build failed ({status})")),
                Err(e) => Err(e.to_string()),
            };
            say(Work::Built(id, result));
        });
    }

    /// Debug `config`, `built` being the program its build made.
    fn start_debugged(&mut self, config: Config, built: Option<&Path>) {
        let start = match config.start(built) {
            Ok(start) => start,
            Err(why) => {
                self.host.debug.queued.clear();
                self.host.debug.console.say(LineKind::Error, &why);
                self.notify(DebugNotice::Failed(why));
                return;
            }
        };
        // A build's words stay over the program's.
        if config.build.is_none() && !self.host.debug.is_on() {
            self.host.debug.console.clear();
        }
        let adapter = adapters::named(&start.target.adapter).map_or("", |adapter| adapter.title);
        let said = format!("Debugging {} with {adapter}", config.name);
        self.show_debug_console();
        self.host.debug.console.say(LineKind::Aside, &said);
        self.open_debug_session(&start.reach, start.target, Some(config), None);
        self.start_queued();
    }

    /// Offer the debuggers there are, each saying whether it is installed.
    pub(in crate::window) fn offer_debugger_installs(&mut self) {
        let mut listing = Listing::new("debuggers", INSTALL_COMMAND_TITLE)
            .placeholder("Debugger")
            .resume(Resume::Never);
        for adapter in adapters::all() {
            let languages: Vec<&str> = adapter.languages.iter().map(|it| it.title()).collect();
            let note = match (adapter.command(), adapter.install_script()) {
                (Some(_), _) => "installed",
                (None, Some(_)) => "installs into Winter's own folder",
                (None, None) => "install it with your system's package manager",
            };
            let said = format!("{}: {note}", languages.join(", "));
            let row = Row::new(RowKey(0), adapter.title).with_description(said);
            let outcome = WindowOutcome::Debug(DebugChoice::Install(adapter.id));
            listing.push(Entry::new(row, outcome));
        }
        self.open_picker(Box::new(listing));
    }

    /// Install the debugger `id` in a terminal tab.
    pub(super) fn install_debugger(&mut self, id: &str) {
        let Some(adapter) = adapters::named(id) else {
            return;
        };
        let Some(script) = adapter.install_script() else {
            let why = format!(
                "Winter does not install {}: your system's package manager does",
                adapter.title
            );
            self.notify(DebugNotice::Refused(why));
            return;
        };
        let mut builder = winter_pty::CommandBuilder::new("sh");
        builder.args(["-c", &script]);
        builder.cwd(self.working_dir());
        self.focus_main_area();
        self.spawn_command_tab(builder, adapter.title);
        self.notify(DebugNotice::Installing(adapter.title.to_string()));
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Start `build`, leading a process group of its own to be stopped by.
fn start_build(build: &BuildCommand) -> std::io::Result<std::process::Child> {
    let (program, args) = build
        .argv
        .split_first()
        .ok_or_else(|| std::io::Error::other("nothing to run"))?;
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(&build.cwd)
        .env_remove(RUSTUP_TOOLCHAIN)
        .envs(build.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn()
}

/// What `config` debugs, in a few words.
fn about(config: &Config) -> String {
    if config.together.is_some() {
        let others = config.others();
        let names = others.iter().map(|other| other.name.as_str());
        let names: Vec<&str> = std::iter::once(config.name.as_str()).chain(names).collect();
        return format!("{} together", names.join(", "));
    }
    let host = config.host.as_ref();
    let on = host.map_or_else(String::new, |host| format!(" on {}", host.name));
    let what = match &config.run {
        Run::Built => match &config.build {
            Some(build) if build.is_test() => "Cargo tests".to_string(),
            _ => "Cargo program".to_string(),
        },
        Run::Connect(address) => format!("connect to {address}"),
        Run::Module(module) => format!("Python module {module}"),
        Run::Package(_) => "Go package".to_string(),
        Run::Process(Process::Ask) => "attach to a process".to_string(),
        Run::Process(Process::Id(pid)) => format!("attach to {pid}"),
        Run::Process(Process::Named(name)) => format!("attach to {name}"),
        Run::Program(program) => {
            let program = program.strip_prefix(&config.cwd).unwrap_or(program);
            format!("{} {}", config.language.title(), program.display())
        }
        Run::Tests(_) => "Go tests".to_string(),
    };
    format!("{what}{on}")
}

/// The language a program called `name` is most likely debugged as.
fn language_of(name: &str) -> Language {
    match name {
        name if name.starts_with("python") => Language::Python,
        "node" | "deno" | "bun" => Language::JavaScript,
        _ => Language::Native,
    }
}

/// The user's processes here, or on `host`, the newest first.
fn processes(host: Option<&Host>) -> Vec<ProcessRow> {
    let list = ["ps", "x", "-o", "pid=,args="];
    let mut command = match host {
        Some(host) => {
            let mut command = Command::new("ssh");
            command.args(["-o", "BatchMode=yes", &host.name, &list.join(" ")]);
            command
        }
        None => {
            let mut command = Command::new(list[0]);
            command.args(&list[1..]);
            command
        }
    };
    let output = command.stdin(Stdio::null()).output();
    let output = output.map(|output| output.stdout).unwrap_or_default();
    read_processes(&String::from_utf8_lossy(&output), std::process::id())
}

/// The processes `list` has, `own` left out.
fn read_processes(list: &str, own: u32) -> Vec<ProcessRow> {
    let mut found: Vec<ProcessRow> = list
        .lines()
        .filter_map(|line| {
            let (pid, command) = line.trim().split_once(' ')?;
            let pid = pid.parse().ok()?;
            let command = command.trim();
            let program = command.split(' ').next()?;
            let name = program.rsplit('/').next()?.trim_start_matches('-');
            (pid != own && !name.is_empty() && name != "ps").then(|| ProcessRow {
                command: command.chars().take(MAX_COMMAND_CHARS).collect(),
                name: name.to_string(),
                pid,
            })
        })
        .collect();
    found.reverse();
    found
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_processes_are_named_by_their_program_the_newest_first() {
        let list = "    1 /sbin/init splash\n   42 -zsh\n   50 /usr/bin/python3 a b.py\n   60 me\n  61 ps x -o pid=,args=\n";
        let found = read_processes(list, 60);
        let shown: Vec<(u32, &str)> = found.iter().map(|it| (it.pid, it.name.as_str())).collect();
        assert_eq!(shown, [(50, "python3"), (42, "zsh"), (1, "init")]);
        assert_eq!(found[0].command, "/usr/bin/python3 a b.py");
    }
}
