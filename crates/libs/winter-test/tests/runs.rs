//! Whole runs read back: the output of real ones of `cargo test`,
//! `go test -v`, and pytest, recorded as a terminal shows it.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use winter_test::project::{GoModule, Target, Workspace};
use winter_test::{Covers, Ending, Outcome, Project, Reader, Results, State};

// ========================================================================
// Constants
// ========================================================================

/// Two crates with a test of the same name; one fails, is ignored, and has
/// documentation tests, the other dies.
const CARGO: &str = include_str!("recorded/cargo.txt");

/// Two packages: a failure, a skip, and subtests in one, a panic in the
/// other.
const GO: &str = include_str!("recorded/go.txt");

/// A file with a class, cases, a skip, a failure, and a broken fixture.
const PYTEST: &str = include_str!("recorded/pytest.txt");

/// What Cargo says when a crate does not build.
const NOT_BUILT: &str = "   Compiling beta v0.1.0 (/w/beta)
error[E0425]: cannot find value `x` in this scope
 --> beta/src/lib.rs:1:1

error: could not compile `beta` (lib test) due to 1 previous error
";

// ========================================================================
// Functions
// ========================================================================

/// The workspace the Cargo run was in.
fn workspace() -> Project {
    let target = |package: &str, name: &str, selector: &[&str], source: &str| {
        let dir = Path::new("/w").join(package.split('-').next().unwrap_or(package));
        Target {
            name: name.to_string(),
            package: package.to_string(),
            selector: selector.iter().map(ToString::to_string).collect(),
            source: dir.join(source),
            dir,
        }
    };
    Project::Rust(Workspace {
        dir: PathBuf::from("/w"),
        targets: vec![
            target("alpha-one", "alpha_one", &["--lib"], "src/lib.rs"),
            target("alpha-one", "it", &["--test", "it"], "tests/it.rs"),
            target("beta", "beta", &["--lib"], "src/lib.rs"),
        ],
    })
}

/// The module the Go run was in.
fn module() -> Project {
    Project::Go(GoModule {
        dir: PathBuf::from("/w"),
        path: "example.com/thing".to_string(),
    })
}

/// What a run of all of `project`'s tests with this `output` leaves.
fn read(project: &Project, output: &str, ending: Ending) -> Results {
    let mut results = Results::default();
    let covers = Covers::All(project.language());
    results.begin(&covers, SystemTime::now());
    read_into(&mut results, project, output, ending);
    results
}

/// Read `output` into `results`, whose run has begun.
fn read_into(results: &mut Results, project: &Project, output: &str, ending: Ending) {
    let mut reader = Reader::new(project);
    for line in output.lines() {
        reader.read(line, results);
    }
    reader.end(ending, results);
}

/// Each test as `suite name: state @ file:line`, and each suite's fault.
fn told(results: &Results) -> Vec<String> {
    let mut told = Vec::new();
    for (suite, held) in results.suites() {
        if let Some(fault) = &held.fault {
            told.push(format!("{}: {fault}", suite.title()));
        }
        for (name, result) in &held.tests {
            let place = result.place.as_ref().map_or_else(String::new, |place| {
                format!(" @ {}:{}", place.path.display(), place.line)
            });
            told.push(format!(
                "{} {name}: {:?}{place}",
                suite.title(),
                result.state
            ));
        }
    }
    told
}

/// Why the test `name` failed, and the output's line it is told at.
fn why<'a>(results: &Results, output: &'a str, name: &str) -> (String, &'a str) {
    let result = results
        .suites()
        .find_map(|(_, held)| held.tests.get(name))
        .expect("reported");
    let at = result.output_line.expect("told of");
    (
        result.message.join("|"),
        output.lines().nth(at).expect("a line of the output"),
    )
}

// ========================================================================
// Tests
// ========================================================================

#[test]
fn test_a_cargo_run_is_told_apart_by_package_and_target() {
    let results = read(&workspace(), CARGO, Ending::Failed);
    assert_eq!(
        told(&results),
        [
            "alpha-one deep::inner::tests::nested::test_far_in: Passed",
            "alpha-one deep::inner::tests::test_same: Failed",
            "alpha-one tests::test_ignored: Ignored",
            "alpha-one tests::test_panics: Passed",
            "alpha-one tests::test_same: Passed",
            "alpha-one tests::test_wrong: Failed @ /w/alpha/src/lib.rs:27",
            "alpha-one it test_outside: Passed",
            "alpha-one doc alpha/src/lib.rs - double (line 10): Failed",
            "alpha-one doc alpha/src/lib.rs - double (line 6): Passed",
            "beta: signal: 6, SIGABRT: process abort signal; 2 tests never reported",
        ]
    );
    assert_eq!(results.outcome, Some(Outcome::Whole));
    assert_eq!(
        why(&results, CARGO, "tests::test_wrong"),
        (
            "assertion `left == right` failed: doubling one|  left: 2| right: 3".to_string(),
            "---- tests::test_wrong stdout ----"
        )
    );
    let (returned, _) = why(&results, CARGO, "deep::inner::tests::test_same");
    assert_eq!(returned, "Error: \"no good\"");
    let (ignored, _) = why(&results, CARGO, "tests::test_ignored");
    assert_eq!(ignored, "too slow");
}

#[test]
fn test_a_run_that_does_not_build_reports_nothing_as_passed() {
    let mut results = read(&workspace(), CARGO, Ending::Failed);
    let covers = Covers::All(workspace().language());
    results.begin(&covers, SystemTime::now());
    read_into(&mut results, &workspace(), NOT_BUILT, Ending::Failed);
    assert_eq!(results.outcome, Some(Outcome::NotStarted));
    let counts = results.counts();
    assert_eq!((counts.passed, counts.not_run), (0, 9));
    assert_eq!(results.failed().len(), 2, "what failed is still known");
}

#[test]
fn test_a_stopped_run_leaves_what_it_did_not_reach_as_not_run() {
    let head: Vec<&str> = CARGO
        .lines()
        .take_while(|line| !line.starts_with("failures:"))
        .collect();
    let mut results = read(&workspace(), CARGO, Ending::Failed);
    results.begin(&Covers::All(workspace().language()), SystemTime::now());
    read_into(
        &mut results,
        &workspace(),
        &head.join("\n"),
        Ending::Stopped,
    );
    let state = |name: &str| {
        let found = results
            .suites()
            .find_map(|(_, held)| held.tests.get(name).map(|result| result.state));
        found.expect("known")
    };
    assert_eq!(state("tests::test_wrong"), State::Failed);
    assert_eq!(state("test_outside"), State::NotRun);
}

#[test]
fn test_what_a_child_process_writes_can_split_a_result_s_line() {
    let output = "     Running unittests src/lib.rs (target/debug/deps/beta-0f)

running 2 tests
test tests::test_a ... cc1: warning
more of it
ok
test tests::test_b ... ok

test result: ok. 2 passed; 0 failed
";
    let results = read(&workspace(), output, Ending::Passed);
    assert_eq!(
        told(&results),
        ["beta tests::test_a: Passed", "beta tests::test_b: Passed"]
    );
}

#[test]
fn test_a_go_run_puts_each_test_in_the_package_named_after_it() {
    let results = read(&module(), GO, Ending::Failed);
    assert_eq!(
        told(&results),
        [
            "example.com/thing TestBad: Failed @ /w/a_test.go:9",
            "example.com/thing TestGood: Passed",
            "example.com/thing TestSkip: Ignored",
            "example.com/thing TestTable: Failed",
            "example.com/thing TestTable/one_two: Passed",
            "example.com/thing TestTable/three: Failed @ /w/a_test.go:18",
            "example.com/thing/sub TestGood: Passed",
            "example.com/thing/sub TestPanics: Failed @ /w/sub/b_test.go:9",
        ]
        .map(|line| line.replace("TestSkip: Ignored", "TestSkip: Ignored @ /w/a_test.go:12"))
    );
    let (panic, _) = why(&results, GO, "TestPanics");
    assert!(
        panic.starts_with("panic: assignment to entry in nil map"),
        "{panic}"
    );
}

#[test]
fn test_a_go_package_that_does_not_build_fails_as_a_whole() {
    let output = "# example.com/thing [example.com/thing.test]
./a_test.go:5:2: undefined: x
FAIL    example.com/thing [build failed]
FAIL
";
    let results = read(&module(), output, Ending::Failed);
    assert_eq!(told(&results), ["example.com/thing: it did not build"]);
}

#[test]
fn test_a_pytest_run_is_read_with_its_cases_and_errors() {
    let project = Project::Python(PathBuf::from("/w"));
    let results = read(&project, PYTEST, Ending::Failed);
    assert_eq!(
        told(&results),
        [
            "tests/test_a.py TestThing::test_in_class: Passed",
            "tests/test_a.py test_errors: Failed @ /w/tests/test_a.py:26",
            "tests/test_a.py test_skipped: Ignored",
            "tests/test_a.py test_words[one two]: Passed",
            "tests/test_a.py test_words[three]: Failed @ /w/tests/test_a.py:16",
            "tests/test_a.py test_wrong: Failed @ /w/tests/test_a.py:11",
        ]
    );
    let (wrong, _) = why(&results, PYTEST, "test_wrong");
    assert_eq!(wrong, "AssertionError: sums|assert (1 + 1) == 3");
    let (skipped, _) = why(&results, PYTEST, "test_skipped");
    assert_eq!(skipped, "not now");
}

#[test]
fn test_pytest_on_several_processes_or_dying_is_still_read() {
    let project = Project::Python(PathBuf::from("/w"));
    let output = "=== test session starts ===
[gw0] [ 50%] PASSED t.py::test_a[x y]
[gw1] [100%] FAILED t.py::test_b
=== 1 failed, 1 passed in 0.10s ===
";
    let results = read(&project, output, Ending::Failed);
    assert_eq!(
        told(&results),
        ["t.py test_a[x y]: Passed", "t.py test_b: Failed"]
    );

    let output = "=== test session starts ===
t.py::test_a PASSED    [ 50%]
t.py::test_b Fatal Python error: Segmentation fault
";
    let results = read(&project, output, Ending::Failed);
    assert_eq!(
        told(&results),
        ["t.py: Python died in test_b", "t.py test_a: Passed"]
    );
}
