# Test runner design

This document is the design for running tests from Winter: the test at the cursor, a file's tests, or all of them, with each result beside its test in the text editor and in a Tests view. Built 2026-12-28. How to use it is in the [guide](../guide/tests.md).

## The problem

Winter can debug the test at the cursor but not simply run it. Tests run as a Compile task, so finding what failed means reading the output, and running one test again means typing its name.

## What people see

| Command | Shortcut key | Runs |
|---|---|---|
| `Test: Run at Cursor` | `C-c C-t` in a text editor | The test the cursor is in |
| `Test: Run File` | | The tests of the file in front |
| `Test: Run All` | | The project's tests |
| `Test: Run Failed` | | What failed in the last run |
| `Test: Run Again` | | The last run, from anywhere |
| `Test: Stop` | | Ends the run |

**In the text editor**, each test has a mark left of its line number: running, passed, failed, or ignored. Point at a failed one to read why.

**In the Tests view**, in the bottom panel (`Bottom Panel: Tests`), the failed tests come first, then those running, then the rest by package and module. A line along the top counts each.

| Shortcut key | On a test |
|---|---|
| `RET` | Open it: where it failed, or its first line |
| `l` | Read what it wrote |
| `r` or `C-r` | Run it again; on a group, all of the group |
| `d` | Debug it: `F5` is the window's own everywhere outside a terminal |
| `C-g` | Stop the run |
| `]` / `[` | Next, previous failure |

The keyboard stays where it was when a run starts or ends. A finished run is announced as a finished build is.

## Principles

- **Winter runs the project's own test command.** What it runs is a line you could type, and it is shown. Winter is no test framework.
- **A result is what the run said.** A test the run never reported is shown as not run, never as passed.
- **A run is a build.** It goes through Compile, so it has its output, its links, and its problems without new code.
- **Nothing runs unasked.** No run on save, and no search for tests in files nobody has open.

## Parts

| Where | What it owns |
|---|---|
| `winter-test`, new in `crates/libs` | Finding tests, their command, reading results |
| `winter-compile` | Running the command, as it does any task |
| `winter-text` (`testing.rs`) | The marks in the text |
| `window/testing` | The latest run of each project, the commands |
| `panels/views/test_results.rs` | The Tests view |

`winter-test` draws nothing and starts nothing, so its tests need no window.

Finding the test at the cursor moves from `winter-dap` to `winter-test`, and the debugger asks there. Both then agree on which test the cursor is in.

A language is one row of a table: how to find tests in a text, how to write the command, and how to read a line of output.

## Decisions

- **Read what `cargo test` prints.** Its JSON output is not in stable Rust, and running the test programs directly loses the environment Cargo sets for them. The lines `test <name> ... ok` and the `failures:` section hold what is needed.
- **A test is its package, target, and full name.** Two crates can both have `tests::test_empty`. Cargo's `Running` lines name the target, and its metadata names the package.
- **Run one test by its full name**, with `--exact`. The debugger passes the bare function name today, which also matches every test whose name contains it; it gets the same fix. A name the source cannot settle, such as one a macro makes, falls back to the bare name.
- **Find a test's line only when needed.** `cargo test` does not say where a passing test is. An open file's tests are found in its text; a row's test is looked for when it is opened, on a thread. A failed one has the place its panic names.
- **Doc tests run by file.** Cargo splits their names at blanks, so one cannot be asked for by name.
- **Never stop at the first failure.** Runs use `--no-fail-fast`, so one failing crate does not hide the others.
- **A crash is a failure of the target.** When a test program dies, its unreported tests show as not run, and a row for the target says how it ended.
- **An edit makes results old.** Once a file changes, its marks dim until its tests run again. They are not removed: the last answer is still worth seeing.
- **One run at a time in a project.** Starting another stops the first, since both would wait on Cargo's lock.
- **The folder is that of the tab in front.** On an agent's tab, `Test: Run All` tests the agent's worktree, not yours. Results are kept by folder, so the two never mix.
- **An agent's tests are part of its standing.** Its row shows its last run's result, and `Agent: Merge` asks first when that run failed. Winter never starts such a run itself.
- **Results are not saved.** They are gone when Winter closes.

## A project's own options

Some projects need more than `cargo test`: Winter itself builds with `--config .cargo/local.toml`. The project's `.winter/tasks.darl` takes a `tests` entry beside `tasks`:

```text
tests = { args = ["--config", ".cargo/local.toml"], env = { RUST_BACKTRACE = "1" } }
```

`args` go before the `--`, and the debugger's test builds use them too.

## Checks

- Reading output is tested against recorded runs: passing, failing, ignored, a crash, a build error, documentation tests, and two crates with a test of the same name.
- The view and the marks have the tests every view has: no tick while idle or out of sight, and caught up when shown.
- A run of 5,000 tests must not slow the window: results are taken in batches, once a frame.

## Left out

- **Coverage, and running on save.** Both can come later without changing this design.
- **`cargo-nextest`.** Faster on big projects, but it prints differently; it would be another row of the table.
- **How long each test took.** Stable Rust does not report it.
- **Tests over SSH or in a container.**

## Settled questions

1. `Test: Run All` runs documentation tests, as `cargo test` does.
2. A failed run shows only its notice, whose action opens the Tests view.
