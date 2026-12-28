# Tests

Run the test the cursor is in with `C-c C-t`. Its result shows beside it in the text editor, and in the bottom panel's Tests view (`Bottom Panel: Tests`).

Winter runs Rust tests with `cargo test`, Go tests with `go test`, and Python tests with `pytest`.

| Command | Runs |
|---|---|
| `Test: Run at Cursor` (`C-c C-t` in a text editor) | The test the cursor is in |
| `Test: Run File` | The tests of the file in front |
| `Test: Run All` | The project's tests, in the language of the file in front |
| `Test: Run Failed` | What failed when last run |
| `Test: Run Again` | The last run, from anywhere |
| `Test: Stop` | Ends the run |

- Open files are saved before a run starts, and the keyboard stays where it was.
- A run is a build: its output is in the Output view, with links to every place it names (see [Compile](compile.md)).
- When a run ends, a card says how many tests passed and failed. `Show Tests` on it opens the Tests view.

## In the text editor

Each test that has been run has a mark left of its line.

| Mark | The test |
|---|---|
| `✓` | Passed |
| `✗` | Failed; point at it to read why |
| `◌` | Is running |
| `○` | Was ignored |
| `?` | Was asked for, but the run never reported it |

Once you edit the file, its marks dim until the tests run again.

## The Tests view

What failed comes first, then what is running, then the rest by package and module.

| Shortcut key | On a test |
|---|---|
| `RET` | Open it: where it failed, or its first line |
| `l` | Read what it wrote |
| `r` or `C-r` | Run it again; on a group, all of the group |
| `d` | [Debug](debugger.md) it |
| `C-g` | Stop the run |
| `]` / `[` | Next, previous failure |

The view shows the project of the file in front, or the one tested last when that one has not been.

## Arguments and environment

Give a project's tests arguments and variables with a `tests` entry in its `.winter/tasks.darl`:

```text
tests = { args = ["--features", "slow"], env = { RUST_LOG = "debug" } }
```

They go to the tests of the project's main language, run or debugged.

## Agents

An agent's tests run in its own checkout, and its row in the Sessions sidebar and on the Agents page says how they stand. `Agent: Merge` asks first when they failed.

## Good to know

- Rust's doc tests run by file: `cargo test` cannot be asked for one of them.
- `Test: Run Failed` runs one language at a time in a project that mixes them.
