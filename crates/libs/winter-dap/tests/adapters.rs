//! Real programs under the real adapters this machine has: each stopped
//! at a breakpoint, looked into, stepped, and let end. An adapter that is
//! not installed is passed over, and said to be.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use winter_dap::adapters::{self, Language};
use winter_dap::breakpoints::{Breakpoint, Breakpoints};
use winter_dap::client::{Adapter, Incoming, Reach, SessionId};
use winter_dap::launch::{Config, Run};
use winter_dap::protocol::OutputFrom;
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
                    Change::Wrote(output) if output.from != OutputFrom::Adapter => {
                        self.wrote.push_str(&output.text);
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
    debug(
        &Config::new("a.py", Language::Python, run, &dir),
        None,
        &source,
        3,
    );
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
    debug(
        &Config::new("probe", Language::Go, run, &dir),
        None,
        &source,
        7,
    );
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
    debug(
        &Config::new("a.js", Language::JavaScript, run, &dir),
        None,
        &source,
        3,
    );
    let _ = fs::remove_dir_all(dir);
}
