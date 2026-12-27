//! What can be debugged in a project, and how: the programs its own list
//! names, the ones its files make obvious, and the test the cursor is in.
//!
//! ```text
//! debug = [
//!   { name = "server", cargo = "build --bin server", args = ["--port", "80"] }
//!   { name = "tool", program = "build/tool", build = "make tool" }
//!   { name = "worker", module = "app.worker", env = { LEVEL = 3 } }
//!   { name = "running", attach = "server" }
//!   { name = "board", program = "fw.elf", connect = "localhost:3333" }
//!   { name = "over there", host = "box", host-dir = "/srv/app", program = "app" }
//! ]
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use serde_json::{Value, json};
use winter_model::darl_file;

use crate::adapters::{self, Language};
use crate::client::{AdapterCommand, Reach};
use crate::session::{Begin, Target};

// ========================================================================
// Constants
// ========================================================================

/// Where a project lists what it debugs.
pub const PROJECT_DEBUG: &str = ".winter/debug.darl";

/// The answer in the list that asks which process to attach to.
const ASK: &str = "ask";

/// Where a Python project keeps an interpreter of its own.
const PYTHONS: [&str; 4] = [
    ".venv/bin/python",
    "venv/bin/python",
    ".venv/Scripts/python.exe",
    "venv/Scripts/python.exe",
];

/// What `ssh` carries to an adapter that listens on the other machine.
const PORT_THERE: &str = "{port}:127.0.0.1:{port-there}";

/// Why Node is not debugged over `ssh`, and what does it.
const NODE_OVER_SSH: &str = "JavaScript is not started over ssh: run node --inspect there, \
     forward its port with ssh -L, and give the entry connect in place of host";

/// What makes Cargo write everything a debugger reads, over a profile that
/// leaves some of it out to build sooner.
const FULL_DEBUG_INFO: (&str, &str) = ("CARGO_PROFILE_DEV_DEBUG", "full");

// ========================================================================
// Data Structures
// ========================================================================

/// Something that can be debugged.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The adapter to use, where not the language's first.
    pub adapter: Option<String>,
    /// The program's arguments.
    pub args: Vec<String>,
    /// What is run first, to build it.
    pub build: Option<Build>,
    /// Where it runs.
    pub cwd: PathBuf,
    /// Variables set for it.
    pub env: Vec<(String, String)>,
    /// The machine it runs on, where not this one.
    pub host: Option<Host>,
    /// What it is written in.
    pub language: Language,
    /// What people call it.
    pub name: String,
    /// More for the adapter, in its own words.
    pub options: BTreeMap<String, Value>,
    /// Folders here and what they are called where it runs.
    pub paths: Vec<(PathBuf, PathBuf)>,
    /// What is debugged.
    pub run: Run,
    /// Whether it stops before its first line.
    pub stop_on_entry: bool,
    /// Whether it runs in a terminal of its own, to be typed at.
    pub terminal: bool,
    /// What is debugged along with it.
    pub together: Option<Together>,
}

/// What is debugged along with something else.
#[derive(Clone, Debug, PartialEq)]
pub struct Together {
    /// What they are called as one.
    pub name: String,
    /// The others, in the order they are started.
    pub others: Vec<Config>,
}

/// What is debugged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Run {
    /// The program the build says it made.
    Built,
    /// What listens for a debugger at an address.
    Connect(String),
    /// A Python module.
    Module(String),
    /// The Go package in a folder.
    Package(PathBuf),
    /// A process already running.
    Process(Process),
    /// A program or script.
    Program(PathBuf),
    /// The tests of the Go package in a folder.
    Tests(PathBuf),
}

/// Which process to attach to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Process {
    /// The one the user chooses.
    Ask,
    /// The one with this id.
    Id(u32),
    /// The one running the program of this name.
    Named(String),
}

/// How a program is built.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Build {
    /// By Cargo, with these arguments; it says which program it made.
    Cargo(Vec<String>),
    /// By a shell command line.
    Shell(String),
}

/// A machine reached over SSH.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Host {
    /// The project's folder on it.
    pub dir: PathBuf,
    /// What `ssh` calls it.
    pub name: String,
}

/// An adapter to reach and what to tell it.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    /// The adapter.
    pub reach: Reach,
    /// What it debugs.
    pub target: Target,
}

/// The command of a build, ready to be run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildCommand {
    /// The program and its arguments.
    pub argv: Vec<String>,
    /// Where it runs.
    pub cwd: PathBuf,
    /// Variables set for it.
    pub env: Vec<(String, String)>,
}

/// The project's list as its file writes it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DebugFile {
    #[serde(default)]
    debug: Vec<Entry>,
}

/// One entry of the list.
#[derive(Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
struct Entry {
    adapter: Option<String>,
    all: Vec<String>,
    args: Vec<String>,
    attach: Option<Plain>,
    build: Option<String>,
    cargo: Option<String>,
    connect: Option<String>,
    cwd: Option<PathBuf>,
    env: BTreeMap<String, Plain>,
    host: Option<String>,
    host_dir: Option<PathBuf>,
    module: Option<String>,
    name: String,
    options: BTreeMap<String, Value>,
    package: Option<PathBuf>,
    paths: BTreeMap<PathBuf, PathBuf>,
    program: Option<PathBuf>,
    stop_on_entry: bool,
    terminal: bool,
}

/// Text, or a number or switch written as itself.
#[derive(Deserialize, PartialEq)]
#[serde(untagged)]
enum Plain {
    Number(i64),
    Switch(bool),
    Text(String),
}

// ========================================================================
// Config Implementations
// ========================================================================

impl Config {
    /// A plain run of `run` in `cwd`, called `name`.
    pub fn new(name: impl Into<String>, language: Language, run: Run, cwd: &Path) -> Self {
        Self {
            adapter: None,
            args: Vec::new(),
            build: None,
            cwd: cwd.to_path_buf(),
            env: Vec::new(),
            host: None,
            language,
            name: name.into(),
            options: BTreeMap::new(),
            paths: Vec::new(),
            run,
            stop_on_entry: false,
            terminal: false,
            together: None,
        }
    }

    /// What people call it, with all it is debugged along with.
    pub fn title(&self) -> &str {
        let together = self.together.as_ref();
        together.map_or(&self.name, |together| &together.name)
    }

    /// What is debugged along with it.
    pub fn others(&self) -> Vec<Self> {
        let together = self.together.as_ref();
        together.map_or_else(Vec::new, |together| together.others.clone())
    }

    /// The program and arguments `line` types, run in `cwd`.
    pub fn typed(line: &str, cwd: &Path) -> Option<Self> {
        let mut words = words(line).into_iter();
        let program = cwd.join(words.next()?);
        let language = Language::of(&program).unwrap_or(Language::Native);
        let name = program
            .file_name()
            .map_or_else(|| line.to_string(), |name| name.to_string_lossy().into());
        let mut config = Self::new(name, language, Run::Program(program), cwd);
        config.args = words.collect();
        Some(config)
    }

    /// Attaching to the process `pid`, called `name`.
    pub fn attached(pid: u32, name: &str, language: Language, cwd: &Path) -> Self {
        let run = Run::Process(Process::Id(pid));
        Self::new(format!("{name} ({pid})"), language, run, cwd)
    }

    /// What is run to build it.
    pub fn build_command(&self) -> Option<BuildCommand> {
        let mut env = Vec::new();
        let argv = match self.build.as_ref()? {
            Build::Cargo(args) => {
                if leaves_debug_info_out(&self.cwd) {
                    env.push((FULL_DEBUG_INFO.0.into(), FULL_DEBUG_INFO.1.into()));
                }
                let mut argv = vec!["cargo".to_string()];
                argv.extend(args.iter().cloned());
                argv.push("--message-format=json-render-diagnostics".to_string());
                argv
            }
            Build::Shell(line) => vec!["sh".to_string(), "-c".to_string(), line.clone()],
        };
        Some(BuildCommand {
            argv,
            cwd: self.cwd.clone(),
            env,
        })
    }

    /// How to start debugging it, `built` being the program its build made.
    pub fn start(&self, built: Option<&Path>) -> Result<Start, String> {
        let (adapter, mut argv) = self.choose_adapter()?;
        let program = match (&self.run, built) {
            (Run::Built, Some(built)) => Some(built.to_path_buf()),
            (Run::Built, None) => return Err("the build made no program to debug".to_string()),
            (Run::Program(program) | Run::Package(program) | Run::Tests(program), _) => {
                Some(program.clone())
            }
            (Run::Connect(_), built) => built.map(Path::to_path_buf),
            (Run::Module(_) | Run::Process(_), _) => None,
        };
        // GDB reads a program only once told to run it, too late to check a
        // breakpoint's condition against: given it at once, it reads it.
        if let ("gdb", Some(program)) = (adapter.as_str(), &program) {
            let program = self.there(program).to_string_lossy().into_owned();
            match (&self.host, argv.last_mut()) {
                (Some(_), Some(line)) => *line = format!("{line} {}", quoted(&program)),
                _ => argv.push(program),
            }
        }
        let begin = match &self.run {
            // Some adapters launch what they connect to.
            Run::Connect(_) if adapter == "codelldb" => Begin::Launch,
            Run::Connect(_) | Run::Process(_) => Begin::Attach,
            _ => Begin::Launch,
        };
        let mut options = match self.language {
            Language::Go => self.go_options(program.as_deref()),
            Language::JavaScript => self.node_options(program.as_deref()),
            Language::Native => self.native_options(&adapter, program.as_deref()),
            Language::Python => self.python_options(program.as_deref()),
        }?;
        options["name"] = self.name.as_str().into();
        options["request"] = match begin {
            Begin::Attach => "attach",
            Begin::Launch => "launch",
        }
        .into();
        for (name, value) in &self.options {
            options[name.as_str()] = value.clone();
        }
        let mut paths = self.paths.clone();
        if let Some(host) = &self.host {
            paths.push((self.cwd.clone(), host.dir.clone()));
        }
        let begin_last = adapter == "gdb";
        Ok(Start {
            reach: self.reach(&adapter, argv)?,
            target: Target {
                adapter,
                begin,
                begin_last,
                name: self.name.clone(),
                options,
                paths,
            },
        })
    }

    /// The adapter to use, and the command that starts it.
    fn choose_adapter(&self) -> Result<(String, Vec<String>), String> {
        if let Some(host) = &self.host {
            let id = match (self.adapter.as_deref(), self.language) {
                (Some(id), _) => id,
                (None, Language::Native) => "gdb",
                (None, Language::Python) => "debugpy",
                (None, Language::Go) => "delve",
                (None, Language::JavaScript) => return Err(NODE_OVER_SSH.to_string()),
            };
            let there = match id {
                "gdb" => "gdb -q -i dap",
                "debugpy" => "python3 -m debugpy.adapter",
                "delve" => "dlv dap --listen 127.0.0.1:{port-there}",
                "lldb-dap" => "lldb-dap",
                _ => return Err(format!("{id} is not started over ssh")),
            };
            let line = format!("cd {} && exec {there}", quoted(&host.dir.to_string_lossy()));
            // Not to stop and ask for a password nobody would see asked.
            let mut ssh = vec!["ssh", "-T", "-o", "BatchMode=yes"];
            // Delve is spoken to over the network: its port there is this
            // one here.
            if id == "delve" {
                ssh.extend(["-o", "ExitOnForwardFailure=yes", "-L", PORT_THERE]);
            }
            ssh.extend(["--", &host.name, &line]);
            let ssh = ssh.into_iter().map(str::to_string);
            return Ok((id.to_string(), ssh.collect()));
        }
        let (adapter, argv) = match self.adapter.as_deref() {
            Some(id) => {
                let adapter =
                    adapters::named(id).ok_or_else(|| format!("no debugger is called {id}"))?;
                let argv = adapter.command().ok_or_else(|| {
                    let install = adapters::INSTALL_COMMAND_TITLE;
                    format!("{} is not installed; {install} installs one", adapter.title)
                })?;
                (adapter, argv)
            }
            None => adapters::choose(self.language)?,
        };
        Ok((adapter.id.to_string(), argv))
    }

    /// The adapter `adapter`, started with `argv`, or already listening
    /// where the program is one to connect to that is its own adapter.
    fn reach(&self, adapter: &str, argv: Vec<String>) -> Result<Reach, String> {
        if let (Run::Connect(address), "debugpy" | "delve") = (&self.run, adapter) {
            let found = address.to_socket_addrs().map(|mut found| found.next());
            return match found {
                Ok(Some(address)) => Ok(Reach::Listening(address)),
                Ok(None) => Err(format!("{address}: no such address")),
                Err(error) => Err(format!("{address}: {error}")),
            };
        }
        Ok(Reach::Start(AdapterCommand {
            argv,
            cwd: self.cwd.clone(),
            env: Vec::new(),
        }))
    }

    /// Where the program runs, as the machine it runs on calls it.
    fn dir(&self) -> &Path {
        self.host.as_ref().map_or(&self.cwd, |host| &host.dir)
    }

    /// `program` as the machine it runs on calls it.
    fn there(&self, program: &Path) -> PathBuf {
        match program.strip_prefix(&self.cwd) {
            Ok(rest) => self.dir().join(rest),
            Err(_) => program.to_path_buf(),
        }
    }

    /// The variables, as an object of them.
    fn env_object(&self) -> Value {
        self.env
            .iter()
            .map(|(name, value)| (name.clone(), Value::from(value.as_str())))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    /// The process attached to.
    fn pid(&self) -> Result<Option<u32>, String> {
        match &self.run {
            Run::Process(Process::Id(pid)) => Ok(Some(*pid)),
            Run::Process(_) => Err("no process was chosen".to_string()),
            _ => Ok(None),
        }
    }

    /// What a native program's debugger `adapter` is told.
    fn native_options(&self, adapter: &str, program: Option<&Path>) -> Result<Value, String> {
        let program = program.map(|program| self.there(program));
        let mut options = json!({ "cwd": self.dir() });
        if let Some(program) = &program {
            options["program"] = json!(program);
        }
        if let Some(pid) = self.pid()? {
            options["pid"] = pid.into();
        } else {
            options["args"] = json!(self.args);
            options["env"] = self.env_object();
        }
        match adapter {
            "codelldb" => {
                options["type"] = "lldb".into();
                options["sourceLanguages"] = json!(["rust"]);
                options["stopOnEntry"] = self.stop_on_entry.into();
                options["terminal"] = match self.terminal {
                    true => "integrated",
                    false => "console",
                }
                .into();
                if let Run::Connect(address) = &self.run {
                    let create = program.iter().map(|program| {
                        format!("target create {}", quoted(&program.to_string_lossy()))
                    });
                    options["targetCreateCommands"] = create.collect();
                    options["processCreateCommands"] = json!([format!("gdb-remote {address}")]);
                }
            }
            "lldb-dap" => {
                let env: Vec<String> = self
                    .env
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect();
                options["env"] = json!(env);
                options["stopOnEntry"] = self.stop_on_entry.into();
                options["runInTerminal"] = self.terminal.into();
                if let Run::Connect(address) = &self.run {
                    options["attachCommands"] = json!([format!("gdb-remote {address}")]);
                }
            }
            _ => {
                if self.terminal {
                    return Err(format!("{adapter} does not run a program in a terminal"));
                }
                options["stopAtBeginningOfMainSubprogram"] = self.stop_on_entry.into();
                if let Run::Connect(address) = &self.run {
                    options["target"] = address.as_str().into();
                }
            }
        }
        Ok(options)
    }

    /// What Python's debugger is told.
    fn python_options(&self, program: Option<&Path>) -> Result<Value, String> {
        if let Run::Connect(_) = &self.run {
            return Ok(json!({ "type": "python", "justMyCode": true }));
        }
        if let Some(pid) = self.pid()? {
            return Ok(json!({ "type": "python", "justMyCode": true, "processId": pid }));
        }
        let mut options = json!({
            "type": "python",
            "args": self.args,
            "console": match self.terminal {
                true => "integratedTerminal",
                false => "internalConsole",
            },
            "cwd": self.dir(),
            "env": self.env_object(),
            "justMyCode": true,
            "stopOnEntry": self.stop_on_entry,
        });
        if self.host.is_none() {
            options["python"] = json!([python(&self.cwd)]);
        }
        match (&self.run, program) {
            (Run::Module(module), _) => options["module"] = module.as_str().into(),
            (_, Some(program)) => options["program"] = json!(self.there(program)),
            _ => return Err("no Python program is named".to_string()),
        }
        Ok(options)
    }

    /// What Go's debugger is told.
    fn go_options(&self, program: Option<&Path>) -> Result<Value, String> {
        if let Run::Connect(_) = &self.run {
            return Ok(json!({ "mode": "remote" }));
        }
        if let Some(pid) = self.pid()? {
            return Ok(json!({ "mode": "local", "processId": pid }));
        }
        if self.terminal {
            return Err("Delve does not run a program in a terminal".to_string());
        }
        let program = program.ok_or("no Go program is named")?;
        let mode = match &self.run {
            Run::Tests(_) => "test",
            Run::Program(program) if program.extension().is_none_or(|end| end != "go") => "exec",
            _ => "debug",
        };
        Ok(json!({
            "args": self.args,
            "cwd": self.dir(),
            "env": self.env_object(),
            "mode": mode,
            // Else what the program prints goes to Delve's own output.
            "outputMode": "remote",
            "program": self.there(program),
            "stopOnEntry": self.stop_on_entry,
        }))
    }

    /// What Node's debugger is told.
    fn node_options(&self, program: Option<&Path>) -> Result<Value, String> {
        if let Run::Connect(address) = &self.run {
            let (host, port) = host_and_port(address)?;
            return Ok(json!({
                "type": "pwa-node", "address": host, "port": port, "cwd": self.cwd,
            }));
        }
        if let Some(pid) = self.pid()? {
            return Ok(json!({
                "type": "pwa-node", "processId": pid.to_string(), "cwd": self.cwd,
            }));
        }
        let program = program.ok_or("no JavaScript program is named")?;
        Ok(json!({
            "type": "pwa-node",
            "args": self.args,
            "console": match self.terminal {
                true => "integratedTerminal",
                false => "internalConsole",
            },
            "cwd": self.cwd,
            "env": self.env_object(),
            "outputCapture": "std",
            "program": program,
            "skipFiles": ["<node_internals>/**"],
            "stopOnEntry": self.stop_on_entry,
        }))
    }
}

// ========================================================================
// Finding what to debug
// ========================================================================

/// What the project at `root` lists for itself: nothing where it has no
/// list, and why not where the list does not read.
pub fn listed(root: &Path) -> Result<Vec<Config>, String> {
    let path = root.join(PROJECT_DEBUG);
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok(Vec::new());
    };
    read_list(&text, root).map_err(|why| format!("{}: {why}", path.display()))
}

/// What the list `text` of the project at `root` says.
fn read_list(text: &str, root: &Path) -> Result<Vec<Config>, String> {
    let said =
        |problem: darl_file::ConfigProblem| format!("line {}: {}", problem.line, problem.message);
    let value = darl_file::read(text).map_err(said)?;
    let file: DebugFile = darl_file::deserialize(&value, text).map_err(said)?;
    let (groups, entries): (Vec<Entry>, Vec<Entry>) = file
        .debug
        .into_iter()
        .partition(|entry| !entry.all.is_empty());
    let configs = entries.into_iter().map(|entry| {
        let name = entry.name.clone();
        entry.config(root).map_err(|why| format!("{name:?}: {why}"))
    });
    let mut configs: Vec<Config> = configs.collect::<Result<_, _>>()?;
    let groups = groups.into_iter().map(|group| {
        let name = group.name.clone();
        group
            .together(&configs)
            .map_err(|why| format!("{name:?}: {why}"))
    });
    let groups: Vec<Config> = groups.collect::<Result<_, _>>()?;
    configs.extend(groups);
    Ok(configs)
}

/// What the files of the project at `root` make obvious, `file` being the
/// one looked at, the likeliest first. Runs `cargo metadata` in a Cargo
/// project, so it is for a thread of its own.
pub fn detected(root: &Path, file: Option<&Path>) -> Vec<Config> {
    let mut configs = Vec::new();
    let language = file.and_then(Language::of);
    if let Some(file) = file {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        if matches!(language, Some(Language::JavaScript | Language::Python)) {
            let language = language.unwrap_or(Language::Python);
            let run = Run::Program(file.to_path_buf());
            configs.push(Config::new(name, language, run, root));
        }
    }
    let near = file.and_then(Path::parent).unwrap_or(root);
    if let Some(dir) = nearest(near, "go.mod", root) {
        let package = match language {
            Some(Language::Go) => near.to_path_buf(),
            _ => dir.clone(),
        };
        let name = package
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let tests = Run::Tests(package.clone());
        configs.push(Config::new(
            &name,
            Language::Go,
            Run::Package(package),
            &dir,
        ));
        configs.push(Config::new(
            format!("{name} tests"),
            Language::Go,
            tests,
            &dir,
        ));
    }
    if let Some(dir) = nearest(near, "Cargo.toml", root) {
        let mut cargo = cargo_metadata(&dir)
            .map(|metadata| cargo_targets(&metadata))
            .unwrap_or_default();
        // The program the file looked at belongs to comes first.
        cargo.sort_by_key(|(source, _)| !file.is_some_and(|file| source.as_path() == file));
        configs.extend(cargo.into_iter().map(|(_, config)| config));
    }
    configs
}

/// The test at `line` (from 1) of `file`, whose text is `text`. As slow as
/// [`detected`].
pub fn test_at(root: &Path, file: &Path, text: &str, line: u32) -> Option<Config> {
    let lines: Vec<&str> = text.lines().take(line as usize).collect();
    let rest: Vec<&str> = text.lines().skip(line as usize).collect();
    let near = file.parent().unwrap_or(root);
    match Language::of(file)? {
        Language::Go => {
            let name = lines.iter().rev().find_map(|line| {
                let name = line.strip_prefix("func ")?.split('(').next()?;
                Some(name.trim().to_string())
            })?;
            let is_test = ["Test", "Example", "Fuzz"]
                .iter()
                .any(|start| name.starts_with(start));
            if !is_test {
                return None;
            }
            let dir = nearest(near, "go.mod", root)?;
            let mut config = Config::new(&name, Language::Go, Run::Tests(near.to_path_buf()), &dir);
            config.args = vec!["-test.run".to_string(), format!("^{name}$")];
            Some(config)
        }
        Language::JavaScript => None,
        Language::Native => {
            let name = rust_test(&lines, &rest)?;
            let dir = nearest(near, "Cargo.toml", root)?;
            let (package, dir, target) = cargo_target_of(&cargo_metadata(&dir)?, file)?;
            let mut build = vec![
                "test".into(),
                "--no-run".into(),
                "--package".into(),
                package,
            ];
            build.extend(target);
            let mut config = Config::new(&name, Language::Native, Run::Built, &dir);
            config.args = vec![name, "--nocapture".to_string()];
            config.build = Some(Build::Cargo(build));
            Some(config)
        }
        Language::Python => {
            let name = python_test(&lines)?;
            let module = Run::Module("pytest".to_string());
            let title = name.rsplit("::").next().unwrap_or(&name).to_string();
            let mut config = Config::new(title, Language::Python, module, root);
            let test = format!("{}::{name}", file.display());
            config.args = vec![test, "-s".to_string()];
            Some(config)
        }
    }
}

/// The program a Cargo build's `output` says it made: a test's where
/// `test` is set, whose build may make other programs too.
pub fn built_program(output: &str, test: bool) -> Option<PathBuf> {
    output
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| {
            message
                .get("reason")
                .is_some_and(|it| it == "compiler-artifact")
        })
        .filter(|message| message.pointer("/profile/test") == Some(&Value::Bool(test)))
        .find_map(|message| Some(PathBuf::from(message.get("executable")?.as_str()?)))
}

impl Build {
    /// Whether it builds tests.
    pub fn is_test(&self) -> bool {
        let Self::Cargo(args) = self else {
            return false;
        };
        args.first()
            .is_some_and(|command| command == "test" || command == "bench")
    }
}

impl Entry {
    /// The first of `configs` it names, along with the rest it names.
    fn together(self, configs: &[Config]) -> Result<Config, String> {
        let plain = Self {
            all: self.all.clone(),
            name: self.name.clone(),
            ..Self::default()
        };
        if self != plain {
            return Err("beside all, it takes only a name".to_string());
        }
        let named = self.all.iter().map(|name| {
            let found = configs.iter().find(|config| config.name == *name);
            found
                .cloned()
                .ok_or_else(|| format!("nothing in the list is called {name}"))
        });
        let mut named = named.collect::<Result<Vec<_>, _>>()?.into_iter();
        let first = named.next().ok_or("it names nothing")?;
        Ok(Config {
            together: Some(Together {
                name: self.name,
                others: named.collect(),
            }),
            ..first
        })
    }

    /// What it says is debugged in the project at `root`.
    fn config(self, root: &Path) -> Result<Config, String> {
        let cwd = self
            .cwd
            .map_or_else(|| root.to_path_buf(), |cwd| root.join(cwd));
        let mut ways = Vec::new();
        if let Some(address) = self.connect {
            ways.push(Run::Connect(address));
        } else if let Some(program) = &self.program {
            ways.push(Run::Program(root.join(program)));
        }
        if let Some(attach) = self.attach {
            ways.push(Run::Process(match attach.text().parse() {
                Ok(pid) => Process::Id(pid),
                Err(_) if attach.text() == ASK => Process::Ask,
                Err(_) => Process::Named(attach.text()),
            }));
        }
        ways.extend(self.module.map(Run::Module));
        ways.extend(self.package.map(|package| Run::Package(root.join(package))));
        let mut build = self.build.map(Build::Shell);
        if let Some(line) = self.cargo {
            let mut args = words(&line);
            let tests = Build::Cargo(args.clone()).is_test();
            if tests && !args.iter().any(|arg| arg == "--no-run") {
                args.push("--no-run".to_string());
            }
            build = Some(Build::Cargo(args));
            ways.push(Run::Built);
        }
        let mut ways = ways.into_iter();
        let (Some(run), None) = (ways.next(), ways.next()) else {
            return Err(
                "it needs one of program, cargo, module, package, attach, or connect".to_string(),
            );
        };
        let by_adapter = match &self.adapter {
            Some(id) => {
                let adapter =
                    adapters::named(id).ok_or_else(|| format!("no debugger is called {id}"))?;
                adapter.languages.first().copied()
            }
            None => None,
        };
        let by_run = match &run {
            Run::Module(_) => Some(Language::Python),
            Run::Package(_) | Run::Tests(_) => Some(Language::Go),
            Run::Program(program) => Language::of(program),
            Run::Built | Run::Connect(_) | Run::Process(_) => None,
        };
        let host = match (self.host, self.host_dir) {
            (Some(name), Some(dir)) => Some(Host { dir, name }),
            (Some(_), None) => return Err("host needs host-dir, the project there".to_string()),
            (None, _) => None,
        };
        Ok(Config {
            adapter: self.adapter,
            args: self.args,
            build,
            cwd,
            env: self
                .env
                .into_iter()
                .map(|(name, value)| (name, value.text()))
                .collect(),
            host,
            language: by_adapter.or(by_run).unwrap_or(Language::Native),
            name: self.name,
            options: self.options,
            paths: self
                .paths
                .into_iter()
                .map(|(here, there)| (root.join(here), there))
                .collect(),
            run,
            stop_on_entry: self.stop_on_entry,
            terminal: self.terminal,
            together: None,
        })
    }
}

impl Plain {
    /// It, as text.
    fn text(&self) -> String {
        match self {
            Self::Number(number) => number.to_string(),
            Self::Switch(on) => on.to_string(),
            Self::Text(text) => text.clone(),
        }
    }
}

// ========================================================================
// Cargo
// ========================================================================

/// What Cargo says of the workspace `dir` is in.
fn cargo_metadata(dir: &Path) -> Option<Value> {
    let output = Command::new("cargo")
        .args(["metadata", "--no-deps", "--offline", "--format-version=1"])
        .current_dir(dir)
        .env_remove("RUSTUP_TOOLCHAIN")
        .output()
        .ok()?;
    serde_json::from_slice(&output.stdout).ok()
}

/// The programs and examples `metadata` lists, each with its first source
/// file; the programs come first.
fn cargo_targets(metadata: &Value) -> Vec<(PathBuf, Config)> {
    let text = |value: &Value, name: &str| Some(value.get(name)?.as_str()?.to_string());
    let root = text(metadata, "workspace_root").unwrap_or_default();
    let mut found = Vec::new();
    for package in members(metadata.get("packages")) {
        for target in members(package.get("targets")) {
            let is = |kind: &str| members(target.get("kind")).any(|it| it == kind);
            let kind = match (is("bin"), is("example")) {
                (true, _) => "bin",
                (_, true) => "example",
                _ => continue,
            };
            let parts = (
                text(package, "name"),
                text(target, "name"),
                text(target, "src_path"),
            );
            let (Some(package), Some(name), Some(source)) = parts else {
                continue;
            };
            let title = match kind {
                "bin" => name.clone(),
                _ => format!("{name} (example)"),
            };
            let mut config = Config::new(title, Language::Native, Run::Built, Path::new(&root));
            let mut args: Vec<String> = ["build", "--package", &package]
                .map(str::to_string)
                .to_vec();
            args.extend([format!("--{kind}"), name]);
            // One that needs features not on by default says which.
            let features: Vec<&str> = members(target.get("required-features"))
                .filter_map(Value::as_str)
                .collect();
            if !features.is_empty() {
                args.push(format!("--features={}", features.join(",")));
            }
            config.build = Some(Build::Cargo(args));
            found.push((PathBuf::from(source), config));
        }
    }
    found.sort_by_key(|(_, config)| config.name.ends_with("(example)"));
    found
}

/// The package `file` is in, its folder, and the arguments naming the
/// target of it whose tests `file` holds.
fn cargo_target_of(metadata: &Value, file: &Path) -> Option<(String, PathBuf, Vec<String>)> {
    // The deepest package over the file: one may sit inside another.
    let (dir, package) = members(metadata.get("packages"))
        .filter_map(|package| {
            let manifest = Path::new(package.get("manifest_path")?.as_str()?);
            Some((manifest.parent()?.to_path_buf(), package))
        })
        .filter(|(dir, _)| file.starts_with(dir))
        .max_by_key(|(dir, _)| dir.components().count())?;
    // A target's own file is it; any other belongs to the target whose
    // first file sits nearest over it, the library before a program.
    let mut best: Option<(bool, usize, bool, Vec<String>)> = None;
    for target in members(package.get("targets")) {
        let Some(source) = target.get("src_path").and_then(Value::as_str) else {
            continue;
        };
        let name = target
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let is = |kind: &str| members(target.get("kind")).any(|it| it == kind);
        let args = match () {
            () if is("bin") => vec!["--bin".to_string(), name.to_string()],
            () if is("test") => vec!["--test".to_string(), name.to_string()],
            () if is("example") => vec!["--example".to_string(), name.to_string()],
            () if is("bench") => vec!["--bench".to_string(), name.to_string()],
            () if is("custom-build") => continue,
            () => vec!["--lib".to_string()],
        };
        let over = Path::new(source)
            .parent()
            .filter(|over| file.starts_with(over));
        let Some(over) = over else { continue };
        let rank = (
            Path::new(source) == file,
            over.components().count(),
            args.len() == 1,
        );
        if best
            .as_ref()
            .is_none_or(|(own, deep, lib, _)| rank > (*own, *deep, *lib))
        {
            best = Some((rank.0, rank.1, rank.2, args));
        }
    }
    let name = package.get("name")?.as_str()?.to_string();
    Some((name, dir, best?.3))
}

/// Whether the Cargo project at or over `dir` builds with less debug
/// information than a debugger needs to show variables.
fn leaves_debug_info_out(dir: &Path) -> bool {
    dir.ancestors()
        .filter_map(|dir| fs::read_to_string(dir.join("Cargo.toml")).ok())
        .any(|manifest| has_little_debug_info(&manifest))
}

/// Whether `manifest`'s own `dev` profile sets `debug` to less than all.
fn has_little_debug_info(manifest: &str) -> bool {
    manifest
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[profile.dev]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| name.trim() == "debug")
        .any(|(_, value)| {
            let value = value.split('#').next().unwrap_or_default();
            !matches!(value.trim().trim_matches('"'), "true" | "2" | "full")
        })
}

// ========================================================================
// Tests at a line
// ========================================================================

/// The Rust test around the end of `lines`, or, from its attribute, the
/// one `rest` goes on with.
fn rust_test(lines: &[&str], rest: &[&str]) -> Option<String> {
    let is_attribute = |line: &str| line.trim_start().starts_with("#[");
    let is_test = |line: &str| {
        let name = line.trim_start().trim_start_matches("#[");
        let name = name.split(['(', ']']).next().unwrap_or_default();
        name == "test" || name.ends_with("::test") || name == "rstest" || name == "test_case"
    };
    // On the attributes or the blank above them, the function is below.
    let on_attribute = lines.last().is_some_and(|line| is_attribute(line));
    let mut all: Vec<&str> = lines.to_vec();
    if on_attribute {
        let more = rest.iter().position(|line| rust_function(line).is_some())?;
        all.extend(&rest[..=more]);
    }
    // The nearest function out from the cursor: one nested in a test is
    // deeper and carries no attribute, so the search goes on past it.
    let mut depth = usize::MAX;
    for at in (0..all.len()).rev() {
        let Some(name) = rust_function(all[at]) else {
            continue;
        };
        let indent = all[at].len() - all[at].trim_start().len();
        if indent >= depth {
            continue;
        }
        depth = indent;
        let mut above = all[..at]
            .iter()
            .rev()
            .take_while(|line| is_attribute(line) || line.trim_start().starts_with("//"));
        if above.any(|line| is_test(line)) {
            return Some(name);
        }
    }
    None
}

/// The function `line` starts, in Rust.
fn rust_function(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    let function = words.by_ref().take(5).any(|word| word == "fn");
    let name = words.next().filter(|_| function)?;
    let name: String = name
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// The Python test around the end of `lines`, as pytest names it.
fn python_test(lines: &[&str]) -> Option<String> {
    let named = |line: &str, start: &str| {
        let line = line.trim_start();
        let line = line.strip_prefix("async ").unwrap_or(line);
        let name = line.strip_prefix(start)?.split(['(', ':']).next()?;
        Some(name.trim().to_string())
    };
    let indent = |line: &str| line.len() - line.trim_start().len();
    let (at, name) = lines
        .iter()
        .enumerate()
        .rev()
        .find_map(|(at, line)| Some((at, named(line, "def ")?)))
        .filter(|(_, name)| name.starts_with("test"))?;
    let within = indent(lines[at]);
    let class = lines[..at]
        .iter()
        .rev()
        .filter(|line| !line.trim().is_empty() && indent(line) < within)
        .find_map(|line| named(line, "class "));
    Some(match class {
        Some(class) => format!("{class}::{name}"),
        None => name,
    })
}

// ========================================================================
// Functions
// ========================================================================

/// The nearest folder at or over `dir` with `marker`, no higher than
/// `root` where `dir` is in it.
fn nearest(dir: &Path, marker: &str, root: &Path) -> Option<PathBuf> {
    let from = match dir.starts_with(root) {
        true => dir,
        false => root,
    };
    from.ancestors()
        .take_while(|dir| dir.starts_with(root))
        .find(|dir| dir.join(marker).is_file())
        .map(Path::to_path_buf)
}

/// The Python that runs the project at `root`: its own, else the one
/// Winter was started under.
fn python(root: &Path) -> PathBuf {
    let own = PYTHONS.iter().map(|python| root.join(python));
    let active = std::env::var_os("VIRTUAL_ENV")
        .into_iter()
        .map(|dir| Path::new(&dir).join("bin/python"));
    own.chain(active)
        .find(|python| python.is_file())
        .unwrap_or_else(|| PathBuf::from("python3"))
}

/// The two parts of `address`; the machine is this one where unsaid.
fn host_and_port(address: &str) -> Result<(&str, u16), String> {
    let (host, port) = address.rsplit_once(':').unwrap_or(("", address));
    let port = port
        .parse()
        .map_err(|_| format!("{address}: not a host and a port"))?;
    Ok((if host.is_empty() { "127.0.0.1" } else { host }, port))
}

/// `text` as one word of a POSIX shell's.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The words of `line`, split as a shell splits them: at blanks outside
/// quotes, a backslash keeping what follows it.
pub fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None | Some('"'), '\\') => {
                word.get_or_insert_default().extend(chars.next());
            }
            (None, c) if c.is_whitespace() => words.extend(word.take()),
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// The members of the list `value`, if it is one.
fn members(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_project_s_list_says_what_runs_and_how() {
        let text = "debug = [\n\
            { name = \"server\", cargo = \"build --bin server\", args = [\"--port\", \"80\"], env = { LEVEL = 3 } }\n\
            { name = \"tests\", cargo = \"test --lib\" }\n\
            { name = \"worker\", module = \"app.worker\", stop-on-entry = true }\n\
            { name = \"running\", attach = 42 }\n\
            { name = \"board\", program = \"fw.elf\", connect = \"localhost:3333\", options = { x = [1, true] } }\n\
        ]\n";
        let configs = read_list(text, Path::new("/p")).expect("reads");
        assert_eq!(configs[0].run, Run::Built);
        assert_eq!(configs[0].env, [("LEVEL".to_string(), "3".to_string())]);
        let Some(Build::Cargo(args)) = &configs[1].build else {
            panic!("built by cargo");
        };
        assert_eq!(args, &["test", "--lib", "--no-run"], "not run by the build");
        assert_eq!(configs[2].language, Language::Python);
        assert_eq!(configs[3].run, Run::Process(Process::Id(42)));
        assert_eq!(configs[4].run, Run::Connect("localhost:3333".to_string()));
        assert_eq!(configs[4].options["x"], json!([1, true]));
    }

    #[test]
    fn test_an_entry_of_several_starts_them_in_the_order_it_names_them() {
        let list = |all: &str| {
            let text = format!(
                "debug = [\n\
                    {{ name = \"both\", all = [{all}] }}\n\
                    {{ name = \"client\", module = \"c\" }}\n\
                    {{ name = \"server\", module = \"s\" }}\n\
                ]\n"
            );
            read_list(&text, Path::new("/p"))
        };
        let configs = list("\"server\", \"client\"").expect("reads");
        let both = configs.last().expect("the group");
        assert_eq!((both.title(), both.name.as_str()), ("both", "server"));
        let others = both.others();
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].name, "client");
        let why = list("\"server\", \"other\"").expect_err("refused");
        assert!(why.contains("both") && why.contains("other"), "{why}");
    }

    #[test]
    fn test_go_on_another_machine_is_reached_through_ssh_by_its_paths_there() {
        let text =
            "debug = [{ name = \"x\", package = \"cmd\", host = \"box\", host-dir = \"/srv\" }]";
        let config = read_list(text, Path::new("/p")).expect("reads").remove(0);
        let start = config.start(None).expect("starts");
        let Reach::Start(command) = start.reach else {
            panic!("ssh is started");
        };
        assert_eq!(command.argv[0], "ssh");
        assert!(command.argv.iter().any(|arg| arg == PORT_THERE));
        assert_eq!(start.target.options["program"], json!("/srv/cmd"));
        assert_eq!(start.target.options["cwd"], json!("/srv"));
    }

    #[test]
    fn test_an_entry_that_names_nothing_or_two_things_says_so() {
        let wrong = |text: &str| read_list(text, Path::new("/p")).expect_err("refused");
        assert!(wrong("debug = [{ name = \"x\" }]").contains("needs one of"));
        let two = "debug = [{ name = \"x\", module = \"m\", attach = \"ask\" }]";
        assert!(wrong(two).contains("needs one of"));
        assert!(wrong("debug = [\n{ name = \"x\", progam = \"a\" }]").contains("line 2"));
    }

    #[test]
    fn test_the_rust_test_around_a_line_is_found() {
        let text = "\
#[test]
fn test_one() {
    fn helper() {
        nested();
    }
    assert!(true);
}

fn plain() {
    body();
}

#[tokio::test(flavor = \"multi_thread\")]
// Why it is.
pub(crate) async fn test_two() {
    body();
}
";
        let at = |line: usize| {
            let lines: Vec<&str> = text.lines().collect();
            rust_test(&lines[..line], &lines[line..])
        };
        assert_eq!(at(4).as_deref(), Some("test_one"), "past a nested function");
        assert_eq!(at(6).as_deref(), Some("test_one"));
        assert_eq!(at(1).as_deref(), Some("test_one"), "on its attribute");
        assert_eq!(at(10), None, "in a function that is no test");
        assert_eq!(at(16).as_deref(), Some("test_two"));
    }

    #[test]
    fn test_the_python_test_around_a_line_carries_its_class() {
        let text = "class TestA:\n    x = 1\n\n    def test_b(self):\n        pass\n\ndef test_c():\n    pass\n\ndef other():\n    pass\n";
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(python_test(&lines[..5]).as_deref(), Some("TestA::test_b"));
        assert_eq!(python_test(&lines[..8]).as_deref(), Some("test_c"));
        assert_eq!(python_test(&lines[..11]), None);
    }

    #[test]
    fn test_a_test_build_s_program_is_the_test_not_what_it_uses() {
        let artifact = |test: bool, path: &str| {
            json!({"reason": "compiler-artifact", "profile": {"test": test}, "executable": path})
                .to_string()
        };
        let output = [
            artifact(true, "/t/it-1"),
            artifact(false, "/t/tool"),
            json!({"reason": "build-finished"}).to_string(),
        ]
        .join("\n");
        assert_eq!(built_program(&output, true), Some("/t/it-1".into()));
        assert_eq!(built_program(&output, false), Some("/t/tool".into()));
    }

    #[test]
    fn test_a_file_s_tests_are_in_the_nearest_target_over_it() {
        let metadata = json!({"packages": [{
            "name": "p", "manifest_path": "/w/p/Cargo.toml", "targets": [
                {"name": "p", "kind": ["bin"], "src_path": "/w/p/src/main.rs"},
                {"name": "p", "kind": ["lib"], "src_path": "/w/p/src/lib.rs"},
                {"name": "it", "kind": ["test"], "src_path": "/w/p/tests/it.rs"},
            ],
        }]});
        let of = |file: &str| {
            let (_, dir, args) = cargo_target_of(&metadata, Path::new(file)).expect("found");
            assert_eq!(dir, Path::new("/w/p"));
            args.join(" ")
        };
        assert_eq!(of("/w/p/src/a/b.rs"), "--lib");
        assert_eq!(of("/w/p/src/main.rs"), "--bin p");
        assert_eq!(of("/w/p/tests/it.rs"), "--test it");
    }

    #[test]
    fn test_a_profile_that_leaves_variables_out_is_noticed() {
        assert!(has_little_debug_info(
            "[profile.dev]\ndebug = \"line-tables-only\"\n"
        ));
        assert!(!has_little_debug_info(
            "[profile.dev]\ndebug = true # all\n"
        ));
        assert!(!has_little_debug_info(
            "[profile.dev]\nopt-level = 1\n[profile.dev.package.\"*\"]\ndebug = false\n"
        ));
    }

    #[test]
    fn test_a_command_line_is_split_as_a_shell_would() {
        assert_eq!(
            words(r#"a 'b c' "d \"e" f\ g '' "#),
            ["a", "b c", "d \"e", "f g", ""]
        );
    }
}
