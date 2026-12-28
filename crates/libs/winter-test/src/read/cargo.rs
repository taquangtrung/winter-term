//! What `cargo test` prints, on the toolchains whose tests only speak to
//! people: a line for each test program, a line for each test, and what
//! the failed ones wrote at the end of their program's.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::find::Language;
use crate::project::{Target, Workspace};
use crate::results::{Place, Results, State, Suite};

// ========================================================================
// Constants
// ========================================================================

/// What Cargo says as it starts a test program.
const RUNNING: &str = "     Running ";

/// What Cargo says as it starts a crate's documentation tests.
const DOCUMENTATION: &str = "   Doc-tests ";

/// What the name of a test that should fail to do something ends with.
const EXPECTATIONS: [&str; 3] = [" - should panic", " - compile fail", " - compile"];

/// Where the standard library's own files are, as a panic names them.
const LIBRARY_FILES: &str = "/rustc/";

/// What ends a panic's message.
const AFTER_MESSAGE: [&str; 2] = ["note: run with `RUST_BACKTRACE", "stack backtrace:"];

/// What a test that was to panic and did not says, before where it is.
const NO_PANIC: &str = "note: test did not panic as expected at ";

// ========================================================================
// Data Structures
// ========================================================================

/// Reads `cargo test`'s output.
#[derive(Debug)]
pub(super) struct CargoReader {
    /// The suite being run.
    current: Option<Current>,
    /// Whether any suite has been run.
    started: bool,
    /// The targets already run, by their first files.
    seen: HashSet<PathBuf>,
    workspace: Workspace,
}

/// The suite being run.
#[derive(Debug)]
struct Current {
    /// How many tests it said it would run.
    expected: usize,
    /// How far it has got.
    phase: Phase,
    /// How many tests it has reported.
    reported: usize,
    suite: Arc<Suite>,
    /// A test named on a line its result is not on.
    unsettled: Option<String>,
    /// The failed test whose output is being read.
    writing: Option<Writing>,
}

/// How far a suite has got.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    /// It died; Cargo has still to say of what.
    Died,
    /// It ran to its end.
    Ended,
    /// It runs.
    Runs,
}

/// A failed test whose output is being read.
#[derive(Debug)]
struct Writing {
    /// Whether the lines read now are the panic's message.
    in_message: bool,
    /// Whether the test's own thread has said where it failed.
    is_settled: bool,
    name: String,
}

/// A panic as its first line tells it.
struct Panic<'a> {
    /// The file, as the compiler was given it.
    file: &'a str,
    line: u32,
    /// What is said on the same line, by older toolchains.
    message: Option<&'a str>,
    thread: &'a str,
}

// ========================================================================
// CargoReader
// ========================================================================

impl CargoReader {
    /// A reader of a run in `workspace`.
    pub(super) fn new(workspace: Workspace) -> Self {
        Self {
            current: None,
            started: false,
            seen: HashSet::new(),
            workspace,
        }
    }

    /// Whether any suite has been run.
    pub(super) fn has_started(&self) -> bool {
        self.started
    }

    /// Take the output's line `at`.
    pub(super) fn read(&mut self, line: &str, at: usize, results: &mut Results) {
        let suite = match (line.strip_prefix(RUNNING), line.strip_prefix(DOCUMENTATION)) {
            (Some(program), _) => self.program_suite(program),
            (None, Some(krate)) => Some(self.documentation_suite(krate.trim())),
            (None, None) => None,
        };
        if let Some(suite) = suite {
            let suite = Arc::new(suite);
            results.begin_suite(&suite, at);
            self.started = true;
            self.current = Some(Current {
                expected: 0,
                phase: Phase::Runs,
                reported: 0,
                suite,
                unsettled: None,
                writing: None,
            });
        } else if let Some(current) = &mut self.current {
            current.read(line, at, &self.workspace.dir, results);
        }
    }

    /// The suite Cargo starts as `program`: `unittests src/lib.rs
    /// (target/debug/deps/name-0123)`.
    fn program_suite(&mut self, program: &str) -> Option<Suite> {
        let (source, path) = program.trim_end().strip_suffix(')')?.rsplit_once(" (")?;
        let source = source.strip_prefix("unittests ").unwrap_or(source);
        let file = Path::new(path).file_stem()?.to_string_lossy();
        let krate = file.rsplit_once('-').map_or(&*file, |(name, _)| name);
        let named: Vec<&Target> = self
            .workspace
            .targets
            .iter()
            .filter(|target| target.source.ends_with(source))
            .filter(|target| target.name.replace('-', "_") == krate)
            .collect();
        // Packages can have targets of the same name and file: newer Cargo
        // has the package in the path, older runs them in their order.
        let within = |target: &&&Target| {
            let mut parts = Path::new(path).components();
            parts.any(|part| part.as_os_str() == target.package.as_str())
        };
        let unseen = |target: &&&Target| !self.seen.contains(&target.source);
        let target = named
            .iter()
            .find(within)
            .or_else(|| named.iter().find(unseen))
            .or(named.first());
        let suite = target.map_or_else(
            || Suite {
                dir: self.workspace.dir.clone(),
                language: Language::Rust,
                package: krate.to_string(),
                selector: Vec::new(),
                source: None,
            },
            |target| target.suite(),
        );
        self.seen.extend(suite.source.clone());
        Some(suite)
    }

    /// The documentation tests of the library `krate`.
    fn documentation_suite(&self, krate: &str) -> Suite {
        let library = self.workspace.targets.iter().find(|target| {
            target.is_library() && target.name.replace('-', "_") == krate.replace('-', "_")
        });
        let selector = vec!["--doc".to_string()];
        match library {
            Some(library) => Suite {
                selector,
                ..library.suite()
            },
            None => Suite {
                dir: self.workspace.dir.clone(),
                language: Language::Rust,
                package: krate.to_string(),
                selector,
                source: None,
            },
        }
    }
}

// ========================================================================
// Current
// ========================================================================

impl Current {
    /// Take the output's line `at`; the files a panic names are under
    /// `dir`.
    fn read(&mut self, line: &str, at: usize, dir: &Path, results: &mut Results) {
        if let Some(count) = running_count(line) {
            (self.expected, self.reported) = (count, 0);
            self.phase = Phase::Runs;
            self.writing = None;
        } else if line.starts_with("test result: ") {
            self.phase = Phase::Ended;
            self.writing = None;
            results.end_suite(&self.suite);
        } else if is_cargo_s_failure(line) {
            if self.phase == Phase::Runs {
                self.phase = Phase::Died;
                results.fail_suite(&self.suite, self.death(None));
            }
        } else if self.phase == Phase::Died {
            if let Some(how) = exit_reason(line) {
                results.fail_suite(&self.suite, self.death(Some(how)));
                self.phase = Phase::Ended;
            }
        } else if let Some(name) = output_header(line) {
            let name = plain_name(name).to_string();
            if let Some(result) = results.result_mut(&self.suite, &name) {
                result.output_line = Some(at);
            }
            self.writing = Some(Writing {
                in_message: false,
                is_settled: false,
                name,
            });
        } else if line == "failures:" {
            self.writing = None;
        } else if let Some(writing) = &mut self.writing {
            let documentation = self.suite.is_documentation();
            if let Some(result) = results.result_mut(&self.suite, &writing.name) {
                if let Some(panic) = Panic::read(line).filter(|_| !writing.is_settled) {
                    let own = panic.thread == writing.name;
                    // A documentation test's lines count in a file made of
                    // it, not in the one it is written in.
                    let known = !documentation && !panic.file.starts_with(LIBRARY_FILES);
                    if known && (own || result.place.is_none()) {
                        result.place = Some(panic.place(dir));
                    }
                    if own || result.message.is_empty() {
                        result.message.clear();
                        writing.in_message = true;
                        writing.is_settled = own;
                    }
                    if let Some(message) = panic.message {
                        result.say(message);
                    }
                } else if AFTER_MESSAGE.iter().any(|after| line.starts_with(after)) {
                    writing.in_message = false;
                } else if let Some(place) = line.strip_prefix(NO_PANIC) {
                    result.say("it did not panic, and should have");
                    result.place = place_in(place).map(|(file, line)| Place {
                        line,
                        path: dir.join(file),
                    });
                } else if writing.in_message || line.starts_with("Error: ") {
                    result.say(line);
                }
            }
        } else {
            self.read_result(line, at, results);
        }
    }

    /// Take a line that may say what became of a test.
    fn read_result(&mut self, line: &str, at: usize, results: &mut Results) {
        let named = line
            .strip_prefix("test ")
            .and_then(|rest| rest.rsplit_once(" ... "));
        let (name, said) = match (named, &self.unsettled) {
            (Some((name, said)), _) => (plain_name(name).to_string(), said),
            // What a test's child processes write can come between.
            (None, Some(name)) => (name.clone(), line),
            (None, None) => match line
                .strip_prefix("test ")
                .and_then(|rest| rest.split_once(" ... "))
            {
                Some((name, _)) => {
                    self.unsettled = Some(plain_name(name).to_string());
                    return;
                }
                None => return,
            },
        };
        let (word, rest) = said.split_once([',', ' ']).unwrap_or((said, ""));
        let state = match word {
            "ok" => State::Passed,
            "FAILED" => State::Failed,
            "ignored" => State::Ignored,
            _ => {
                self.unsettled = Some(name);
                return;
            }
        };
        self.unsettled = None;
        self.reported += 1;
        results.report(&self.suite, &name, state, at);
        if state == State::Ignored
            && let Some(result) = results.result_mut(&self.suite, &name)
        {
            result.say(rest.trim());
        }
    }

    /// Why it failed as a whole, having ended as `how` says.
    fn death(&self, how: Option<&str>) -> String {
        let how = how.unwrap_or("it stopped before its end");
        match self.expected.saturating_sub(self.reported) {
            0 => how.to_string(),
            1 => format!("{how}; 1 test never reported"),
            left => format!("{how}; {left} tests never reported"),
        }
    }
}

// ========================================================================
// Panic
// ========================================================================

impl<'a> Panic<'a> {
    /// The panic `line` tells of, if it does: `thread 'name' (12) panicked
    /// at src/lib.rs:1:2:`, or `'message', src/lib.rs:1:2` in place of the
    /// place.
    fn read(line: &'a str) -> Option<Self> {
        let (thread, said) = line.strip_prefix("thread '")?.split_once(" panicked at ")?;
        let thread = thread.rsplit_once('\'')?.0;
        let (message, place) = match said.strip_prefix('\'') {
            Some(said) => {
                let (message, place) = said.rsplit_once("', ")?;
                (Some(message), place)
            }
            None => (None, said),
        };
        let (file, line) = place_in(place)?;
        Some(Self {
            file,
            line,
            message,
            thread,
        })
    }

    /// Where it happened, its file being under `dir`.
    fn place(&self, dir: &Path) -> Place {
        Place {
            line: self.line,
            path: dir.join(self.file),
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// How many tests `line` says are about to run.
fn running_count(line: &str) -> Option<usize> {
    let (count, rest) = line.strip_prefix("running ")?.split_once(' ')?;
    matches!(rest, "test" | "tests")
        .then(|| count.parse().ok())
        .flatten()
}

/// Whether `line` is Cargo saying that a test program failed.
fn is_cargo_s_failure(line: &str) -> bool {
    line.starts_with("error: test failed") || line.starts_with("error: doctest failed")
}

/// How the test program ended, where `line` says so.
fn exit_reason(line: &str) -> Option<&str> {
    let (_, said) = line.split_once("process didn't exit successfully: `")?;
    said.rsplit_once("` (")?.1.strip_suffix(')')
}

/// The test whose output `line` heads.
fn output_header(line: &str) -> Option<&str> {
    let name = line.strip_prefix("---- ")?.strip_suffix(" ----")?;
    name.strip_suffix(" stdout")
        .or(name.strip_suffix(" stderr"))
}

/// The name in `name`, without what the runner adds of what it expects.
fn plain_name(name: &str) -> &str {
    let ending = EXPECTATIONS.iter().find_map(|end| name.strip_suffix(end));
    ending.unwrap_or(name)
}

/// The file and line in `file:line:column`, a colon after it or not.
fn place_in(text: &str) -> Option<(&str, u32)> {
    let mut parts = text.trim_end().trim_end_matches(':').rsplitn(3, ':');
    let _column: u32 = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    Some((parts.next()?, line))
}
