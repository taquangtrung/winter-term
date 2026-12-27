//! Real programs under the real adapters this machine has: each stopped
//! at a breakpoint, looked into, stepped, and let end. An adapter that is
//! not installed is passed over, and said to be.

#![cfg(unix)]

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use winter_dap::adapters::{self, Language};
use winter_dap::breakpoints::{Breakpoint, Breakpoints};
use winter_dap::client::{Adapter, Incoming, Reach, SessionId};
use winter_dap::launch::{Config, Host, Run};
use winter_dap::protocol::{self, Frame, OutputFrom};
use winter_dap::session::{Change, Phase, RowKind, Session, Step, Target};

/// How long any one thing awaited may take.
const WAIT: Duration = Duration::from_secs(60);

const RUST: &str = "\
struct Point { x: i32, name: String }
fn sum(point: &Point, more: &[i32]) -> i32 {
    let mut total = point.x;
    for one in more {
        total += one;
    }
    total
}
fn main() {
    let point = Point { x: 4, name: String::from(\"here\") };
    let found = sum(&point, &[1, 2, 3]);
    println!(\"found {found} {}\", point.name);
}
";

const PYTHON: &str = "\
def add(total, more):
    for one in more:
        total += one
    return total

print('found', add(4, [1, 2, 3]))
";

const GO: &str = "\
package main

import \"fmt\"

func add(total int, more []int) int {
	for _, one := range more {
		total += one
	}
	return total
}

func main() {
	fmt.Println(\"found\", add(4, []int{1, 2, 3}))
}
";

const NODE: &str = "\
function add(total, more) {
  for (const one of more) {
    total += one;
  }
  return total;
}
console.log('found', add(4, [1, 2, 3]));
";

/// A program being debugged, and every session of it: some adapters
/// debug the program in a second one of its own.
struct Debugged {
    breakpoints: Breakpoints,
    events: Sender<Incoming>,
    heard: Receiver<Incoming>,
    /// All that was said, by the program and the adapter.
    said: String,
    sessions: Vec<(Adapter, Session)>,
    wrote: String,
}

impl Debugged {
    fn start(config: &Config, built: Option<&Path>, breakpoints: Breakpoints) -> Self {
        let start = config.start(built).expect("can start");
        let (events, heard) = mpsc::channel();
        let mut debugged = Self {
            breakpoints,
            events,
            heard,
            said: String::new(),
            sessions: Vec::new(),
            wrote: String::new(),
        };
        debugged.begin(&start.reach, start.target);
        debugged
    }

    fn begin(&mut self, reach: &Reach, target: Target) {
        let id = self.sessions.len() as SessionId;
        let adapter = Adapter::start(reach, id, self.events.clone()).expect("starts");
        let port = adapter.port().expect("open");
        let watches = ["total + 1".to_string()];
        let session = Session::begin(id, target, port, &watches);
        self.sessions.push((adapter, session));
    }

    /// The session the program itself is in.
    fn session(&mut self) -> &mut Session {
        &mut self.sessions.last_mut().expect("one").1
    }

    /// Hear what is said until `done`.
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self, &[Change]) -> bool) {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            let Ok(incoming) = self.heard.recv_timeout(Duration::from_millis(200)) else {
                if done(self, &[]) {
                    return;
                }
                continue;
            };
            let at = incoming.session as usize;
            if std::env::var_os("DAP_TRACE").is_some() {
                eprintln!("{at} {:.600}", format!("{:?}", incoming.said));
            }
            let changes = self.sessions[at].1.hear(incoming.said, &self.breakpoints);
            for change in &changes {
                match change {
                    Change::Failed(why) => panic!("{what}: {why}"),
                    Change::StartedAnother(target) => {
                        let address = self.sessions[at].0.address().expect("listens");
                        self.begin(&Reach::Listening(address), (**target).clone());
                    }
                    Change::Wrote(output) => {
                        self.said.push_str(&output.text);
                        if output.from != OutputFrom::Adapter {
                            self.wrote.push_str(&output.text);
                        }
                    }
                    _ => {}
                }
            }
            if done(self, &changes) {
                return;
            }
        }
        let phases: Vec<Phase> = self.sessions.iter().map(|(_, it)| it.phase()).collect();
        panic!("{what} never came: {phases:?}, wrote {:?}", self.wrote);
    }

    /// Hear until the program is stopped at `line`, its frame known.
    fn until_at(&mut self, line: u32) {
        self.until(&format!("the stop at {line}"), |debugged, _| {
            let session = debugged.session();
            session.phase() == Phase::Stopped
                && session.frame().is_some_and(|frame| frame.line == line)
        });
    }

    /// What the variable `name` holds, once read.
    fn value(&mut self, name: &str) -> String {
        let mut found = None;
        self.until(name, |debugged, _| {
            let locals = debugged.session().locals();
            found = locals
                .iter()
                .find(|(known, _)| *known == name)
                .map(|(_, value)| value.to_string());
            found.is_some()
        });
        found.expect("read")
    }

    /// Hear until all of it has ended.
    fn until_ended(&mut self) {
        self.until("the end", |debugged, _| {
            debugged
                .sessions
                .iter()
                .all(|(_, session)| session.phase() == Phase::Ended)
        });
        // The last of the output may come after the end.
        self.until("the output", |debugged, _| debugged.wrote.contains("found"));
        for (adapter, _) in &mut self.sessions {
            adapter.close();
        }
    }
}

/// An empty folder for the test `name`.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("winter-dap-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("made");
    dir.canonicalize().expect("there")
}

/// Whether `adapter` is here, said where it is not.
fn is_here(adapter: &str) -> bool {
    let here = adapters::named(adapter).is_some_and(|it| it.command().is_some());
    if !here {
        eprintln!("{adapter} is not installed: passed over");
    }
    here
}

/// Debug `config`, whose `source` adds to `total` at `line` in a loop:
/// a condition stops it on the third round, a value is changed, and the
/// program's own output shows it was.
fn debug(config: &Config, built: Option<&Path>, source: &Path, line: u32) {
    let mut breakpoints = Breakpoints::default();
    let third = Breakpoint {
        condition: Some("total == 7".to_string()),
        ..Breakpoint::at(line)
    };
    breakpoints.set(source, third);
    let mut debugged = Debugged::start(config, built, breakpoints);
    debugged.until_at(line);
    let placed = debugged.session().placed(source, line).cloned();
    assert!(placed.is_some_and(|placed| placed.verified), "placed");
    assert_eq!(
        debugged.value("total"),
        "7",
        "stopped on the third round only"
    );
    debugged.until("the watch", |debugged, _| {
        let rows = debugged.session().watch_rows();
        matches!(&rows[0].what, RowKind::Variable(it, _) if it.value == "8")
    });
    let row = debugged
        .session()
        .variable_rows()
        .into_iter()
        .find_map(|row| match row.what {
            RowKind::Variable(variable, holder) if variable.name == "total" => {
                Some((variable, holder))
            }
            _ => None,
        });
    let (variable, holder) = row.expect("the row of total");
    assert!(debugged.session().set_variable(holder, &variable, "100"));
    debugged.until("the new value", |debugged, _| {
        debugged.session().locals().contains(&("total", "100"))
    });
    debugged.breakpoints.clear();
    let none = debugged.breakpoints.clone();
    debugged.session().set_lines(source, &none);
    debugged.session().step(Step::Over);
    debugged.until("the step", |debugged, _| {
        let session = debugged.session();
        session.phase() == Phase::Stopped && session.frame().is_some_and(|it| it.line != line)
    });
    assert_eq!(debugged.value("total"), "103");
    debugged.session().resume();
    debugged.until_ended();
    assert!(debugged.wrote.contains("found 103"), "{:?}", debugged.wrote);
}

/// Debug `config` again, by the other ways to stop: a message written on
/// the way into the loop, a stop from the second round on, and a run to
/// `last`, the line after it, whose breakpoint would not stop there.
fn debug_by_counts(config: &Config, source: &Path, line: u32, last: u32) {
    let mut breakpoints = Breakpoints::default();
    let logged = Breakpoint {
        log: Some("total is {total}".to_string()),
        ..Breakpoint::at(line - 1)
    };
    let second = Breakpoint {
        hits: Some("2".to_string()),
        ..Breakpoint::at(line)
    };
    let never = Breakpoint {
        condition: Some("total == 999".to_string()),
        ..Breakpoint::at(last)
    };
    for one in [logged, second, never] {
        breakpoints.set(source, one);
    }
    let mut debugged = Debugged::start(config, None, breakpoints);
    for total in ["5", "7"] {
        debugged.until_at(line);
        assert_eq!(debugged.value("total"), total, "from the second round on");
        if total == "5" {
            debugged.session().resume();
        }
    }
    debugged.until("the message", |it, _| it.said.contains("total is 4"));
    let breakpoints = debugged.breakpoints.clone();
    debugged.session().run_to(source, last, &breakpoints);
    debugged.until_at(last);
    assert_eq!(debugged.value("total"), "10");
    debugged.session().resume();
    debugged.until_ended();
}

/// Debug `config` once more, by what only some adapters do: what is typed
/// completed, a change of `total` stopped at, and the program sent on to
/// `last`, the line after the loop.
fn debug_by_moves(config: &Config, source: &Path, line: u32, last: u32) {
    let mut breakpoints = Breakpoints::default();
    breakpoints.toggle(source, line);
    let mut debugged = Debugged::start(config, None, breakpoints);
    debugged.until_at(line);
    assert_eq!(debugged.value("total"), "4");
    // CodeLLDB completes its own commands alone.
    let completes = config.adapter.as_deref() != Some("codelldb");
    if completes && debugged.session().can("supportsCompletionsRequest") {
        let token = debugged.session().complete("tot").expect("asked");
        let mut found = Vec::new();
        debugged.until("the completions", |_, changes| {
            changes.iter().any(|change| match change {
                Change::Answered { token: of, result } if *of == token => {
                    found = protocol::completions(result.as_ref().expect("completed"));
                    true
                }
                _ => false,
            })
        });
        assert!(found.iter().any(|it| it.text == "total"), "{found:?}");
    }
    debugged.breakpoints.clear();
    let none = debugged.breakpoints.clone();
    debugged.session().set_lines(source, &none);
    if debugged.session().can("supportsDataBreakpoints") {
        let rows = debugged.session().variable_rows().into_iter();
        let (variable, holder) = rows
            .filter_map(|row| match row.what {
                RowKind::Variable(variable, holder) => Some((variable, holder)),
                _ => None,
            })
            .find(|(variable, _)| variable.name == "total")
            .expect("the row of total");
        debugged.session().stop_at_change(holder, &variable);
        debugged.until("the change placed", |debugged, _| {
            let stops = debugged.session().data_stops();
            stops.first().is_some_and(|stop| stop.placed.verified)
        });
        debugged.session().resume();
        debugged.until("the change", |_, changes| {
            changes.iter().any(|it| matches!(it, Change::Showing(_)))
        });
        // Rust adds in a call of its own.
        let frames = debugged.session().thread().map_or(&[][..], |it| &it.frames);
        let ours = |frame: &&Frame| frame.source.path.as_deref() == Some(source);
        if !frames.first().is_some_and(|top| ours(&top)) {
            assert!(debugged.session().jump_to(source, last).is_err());
            debugged.session().step(Step::Out);
            debugged.until("our own call", |debugged, _| {
                let frame = debugged.session().frame();
                frame.is_some_and(|frame| frame.source.path.as_deref() == Some(source))
            });
        }
        // Delve passes over a change made on the way off a breakpoint.
        let total = debugged.value("total");
        assert!(["5", "7"].contains(&total.as_str()), "{total}");
        debugged.session().forget_change("total");
    }
    if debugged.session().can("supportsGotoTargetsRequest") {
        let total = debugged.value("total");
        let sent = debugged.session().jump_to(source, last);
        assert_eq!(sent, Ok(()));
        debugged.until_at(last);
        assert_eq!(debugged.value("total"), total, "the rest was left out");
    }
    debugged.session().resume();
    debugged.until_ended();
}

/// Debug the Rust program with `adapter`.
fn debug_rust(adapter: &str) {
    if !is_here(adapter) {
        return;
    }
    let dir = folder(adapter);
    let source = dir.join("main.rs");
    fs::write(&source, RUST).expect("written");
    let built = Command::new("rustc")
        .args(["-g", "-o", "prog", "main.rs"])
        .current_dir(&dir)
        .status();
    assert!(built.is_ok_and(|status| status.success()), "built");
    let run = Run::Program(dir.join("prog"));
    let mut config = Config::new("prog", Language::Native, run, &dir);
    config.adapter = Some(adapter.to_string());
    debug(&config, None, &source, 5);
    debug_by_counts(&config, &source, 5, 7);
    debug_by_moves(&config, &source, 5, 7);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn test_codelldb_debugs_rust() {
    debug_rust("codelldb");
}

#[test]
fn test_gdb_debugs_rust() {
    debug_rust("gdb");
}

#[test]
fn test_debugpy_debugs_python() {
    if !is_here("debugpy") {
        return;
    }
    let dir = folder("debugpy");
    let source = dir.join("a.py");
    fs::write(&source, PYTHON).expect("written");
    let run = Run::Program(source.clone());
    let config = Config::new("a.py", Language::Python, run, &dir);
    debug(&config, None, &source, 3);
    debug_by_counts(&config, &source, 3, 4);
    debug_by_moves(&config, &source, 3, 4);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn test_delve_debugs_go() {
    if !is_here("delve") {
        return;
    }
    let dir = folder("delve");
    let source = dir.join("main.go");
    fs::write(&source, GO).expect("written");
    fs::write(dir.join("go.mod"), "module probe\n\ngo 1.21\n").expect("written");
    let run = Run::Package(dir.clone());
    let config = Config::new("probe", Language::Go, run, &dir);
    debug(&config, None, &source, 7);
    debug_by_counts(&config, &source, 7, 9);
    debug_by_moves(&config, &source, 7, 9);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn test_js_debug_debugs_node() {
    if !is_here("js-debug") {
        return;
    }
    let dir = folder("js-debug");
    let source = dir.join("a.js");
    fs::write(&source, NODE).expect("written");
    let run = Run::Program(source.clone());
    let config = Config::new("a.js", Language::JavaScript, run, &dir);
    debug(&config, None, &source, 3);
    debug_by_counts(&config, &source, 3, 5);
    debug_by_moves(&config, &source, 3, 5);
    let _ = fs::remove_dir_all(dir);
}

/// Debug the program `argv` starts in `dir`, which waits for a debugger at
/// `address`: stopped at `line` of `source`, then let end.
fn debug_waiting(argv: &[&str], mut config: Config, address: &str, source: &Path, line: u32) {
    config.run = Run::Connect(address.to_string());
    let mut waiting = Command::new(argv[0])
        .args(&argv[1..])
        .current_dir(&config.cwd)
        .stdout(Stdio::null())
        .spawn()
        .expect("starts");
    let port = address.rsplit(':').next().expect("a port");
    let listening = format!(":{:04X}", port.parse::<u16>().expect("a number"));
    let deadline = Instant::now() + WAIT;
    // Looked at rather than tried: one connection is all some take.
    while !["/proc/net/tcp", "/proc/net/tcp6"].iter().any(|table| {
        let table = fs::read_to_string(table).unwrap_or_default();
        let mut lines = table.lines().map(|line| line.split_whitespace());
        lines.any(|mut line| line.nth(1).is_some_and(|at| at.ends_with(&listening)))
    }) {
        assert!(Instant::now() < deadline, "it never listened");
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut breakpoints = Breakpoints::default();
    breakpoints.toggle(source, line);
    let program = config.cwd.join("prog");
    let built = program.is_file().then_some(program.as_path());
    let mut debugged = Debugged::start(&config, built, breakpoints);
    // Found held at its start, it is let on to the breakpoint.
    debugged.until("the stop", |debugged, changes| {
        let shown = changes.iter().find_map(|change| match change {
            Change::Showing(frame) => Some(frame.line == line),
            _ => None,
        });
        if shown == Some(false) {
            debugged.session().resume();
        }
        shown == Some(true)
    });
    assert_eq!(debugged.value("total"), "4");
    debugged.breakpoints.clear();
    let none = debugged.breakpoints.clone();
    debugged.session().set_lines(source, &none);
    debugged.session().resume();
    debugged.until("the end", |debugged, _| {
        debugged.session().phase() == Phase::Ended
    });
    for (adapter, _) in &mut debugged.sessions {
        adapter.close();
    }
    let _ = waiting.kill();
    let _ = waiting.wait();
}

/// An address nothing listens at yet.
fn free_address() -> String {
    let free = TcpListener::bind("127.0.0.1:0").and_then(|it| it.local_addr());
    free.expect("a free port").to_string()
}

/// The interpreter and the folder debugpy is in, as its adapter is started.
fn debugpy() -> Option<(String, PathBuf)> {
    let argv = adapters::named("debugpy")?.command()?;
    let adapter = PathBuf::from(argv.get(1)?);
    let libs = adapter.parent()?.parent()?.to_path_buf();
    libs.is_dir().then(|| (argv[0].clone(), libs))
}

#[test]
fn test_connects_to_python_waiting_for_a_debugger() {
    let Some((python, libs)) = debugpy() else {
        return;
    };
    let dir = folder("connect-python");
    let source = dir.join("a.py");
    fs::write(&source, PYTHON).expect("written");
    let address = free_address();
    let debugpy = libs.join("debugpy");
    let debugpy = debugpy.to_string_lossy();
    let argv = [
        python.as_str(),
        &debugpy,
        "--listen",
        &address,
        "--wait-for-client",
        "a.py",
    ];
    let config = Config::new("a.py", Language::Python, Run::Program(source.clone()), &dir);
    debug_waiting(&argv, config, &address, &source, 3);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn test_connects_to_a_native_program_under_a_server() {
    let argv = adapters::named("codelldb").and_then(|it| it.command());
    let server = argv.and_then(|argv| {
        let server = Path::new(&argv[0])
            .parent()?
            .parent()?
            .join("lldb/bin/lldb-server");
        server.is_file().then_some(server)
    });
    let Some(server) = server else {
        eprintln!("no lldb-server: passed over");
        return;
    };
    {
        let dir = folder("connect-native");
        let source = dir.join("main.rs");
        fs::write(&source, RUST).expect("written");
        let built = Command::new("rustc")
            .args(["-g", "-o", "prog", "main.rs"])
            .current_dir(&dir)
            .status();
        assert!(built.is_ok_and(|status| status.success()), "built");
        let address = free_address();
        let server = server.to_string_lossy();
        let argv = [&*server, "gdbserver", &address, "--", "./prog"];
        let run = Run::Program(dir.join("prog"));
        let mut config = Config::new("prog", Language::Native, run, &dir);
        config.adapter = Some("codelldb".to_string());
        debug_waiting(&argv, config, &address, &source, 5);
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn test_connects_to_go_waiting_for_a_debugger() {
    let Some(argv) = adapters::named("delve").and_then(|it| it.command()) else {
        return;
    };
    let dir = folder("connect-go");
    let source = dir.join("main.go");
    fs::write(&source, GO).expect("written");
    fs::write(dir.join("go.mod"), "module probe\n\ngo 1.21\n").expect("written");
    let address = free_address();
    let listen = format!("--listen={address}");
    let argv = [
        &argv[0],
        "debug",
        "--headless",
        "--accept-multiclient",
        &listen,
        ".",
    ];
    let config = Config::new("probe", Language::Go, Run::Package(dir.clone()), &dir);
    debug_waiting(&argv, config, &address, &source, 7);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn test_connects_to_node_waiting_for_a_debugger() {
    if !is_here("js-debug") {
        return;
    }
    let dir = folder("connect-node");
    let source = dir.join("a.js");
    fs::write(&source, NODE).expect("written");
    let address = free_address();
    let inspect = format!("--inspect-brk={address}");
    let run = Run::Program(source.clone());
    let config = Config::new("a.js", Language::JavaScript, run, &dir);
    debug_waiting(&["node", &inspect, "a.js"], config, &address, &source, 3);
    let _ = fs::remove_dir_all(dir);
}

/// Over `ssh` to the machine `WINTER_TEST_SSH_HOST` names, which has the
/// same files and the three debuggers.
#[test]
fn test_debugs_over_ssh() {
    let Ok(host) = std::env::var("WINTER_TEST_SSH_HOST") else {
        eprintln!("no machine named: passed over");
        return;
    };
    let folders = |name: &str| {
        (
            folder(&format!("{name}-here")),
            folder(&format!("{name}-there")),
        )
    };
    let over = |config: Config, there: &Path| Config {
        host: Some(Host {
            dir: there.to_path_buf(),
            name: host.clone(),
        }),
        ..config
    };
    let (here, there) = folders("ssh-python");
    for dir in [&here, &there] {
        fs::write(dir.join("main.py"), PYTHON).expect("written");
    }
    let run = Run::Program(here.join("main.py"));
    let config = Config::new("main", Language::Python, run, &here);
    debug(&over(config, &there), None, &here.join("main.py"), 3);

    let (here, there) = folders("ssh-go");
    for dir in [&here, &there] {
        fs::write(dir.join("main.go"), GO).expect("written");
        fs::write(dir.join("go.mod"), "module probe\n\ngo 1.21\n").expect("written");
    }
    let config = Config::new("main", Language::Go, Run::Package(here.clone()), &here);
    debug(&over(config, &there), None, &here.join("main.go"), 7);

    let (here, there) = folders("ssh-native");
    for dir in [&here, &there] {
        fs::write(dir.join("main.rs"), RUST).expect("written");
    }
    let built = Command::new("rustc")
        .args(["-g", "-o", "prog", "main.rs"])
        .current_dir(&there)
        .status();
    assert!(built.is_ok_and(|status| status.success()), "built");
    let run = Run::Program(here.join("prog"));
    let config = Config::new("prog", Language::Native, run, &here);
    debug(&over(config, &there), None, &here.join("main.rs"), 5);
}
