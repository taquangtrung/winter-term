# Debugger

The debugger runs a program, stops it where you say, and shows what it holds. Press `F9` on a line to stop there, then `F5` to start. It debugs Rust, C, C++, Python, Go, and JavaScript, through the [debugger each language uses](#debuggers).

## Shortcut keys

| Shortcut key | Action |
|---|---|
| `F5` | Start what was debugged last, or offer what the project has; go on, when stopped |
| `C-F5` | Choose what to debug |
| `S-F5` / `C-S-F5` | Stop, start again |
| `F6` | Pause the running program |
| `F10` / `F11` / `S-F11` | Step over, into, out |
| `C-F11` | Step into one of the line's calls, chosen from a list |
| `C-F10` | Run to the cursor |
| `C-S-F10` | Jump to the cursor, leaving out what is between |
| `M-S-Up` / `M-S-Down` | Look at the caller, the callee |
| `F9` | Put a breakpoint on this line, or take it away |
| `S-F9` | Edit this line's breakpoint |
| `K` | Show the value under the cursor, or of the selection |

- `F10` and `F11` step only while a program is debugged; `F11` is full screen the rest of the time.
- In a terminal, every key but `S-F5` and `C-S-F5` stays the program's own.

- While the program is stopped, rest the mouse on a name to see its value.
- Right-click the text for the same actions on that line.
- The status bar names the program, with a symbol for running or paused. Click it to show the Debug sidebar.

## Starting

`F5` builds the program first, and lists what it finds: Cargo's programs and examples, the open Python or JavaScript file, the Go package, and the project's [own list](#a-projects-own-list).

| Command | Debugs |
|---|---|
| `Debug: Debug Test at Cursor` | The Rust, Python, or Go test the cursor is in; `d` in the [Tests view](tests.md#the-tests-view) debugs one from there |
| `Debug: Debug Command Line` | A program and its arguments, as typed |
| `Debug: Attach to Process` | A program already running; stopping lets it go on |

Linux lets a debugger attach only to programs it started. `sudo sysctl kernel.yama.ptrace_scope=0` allows the rest until the next restart.

## Breakpoints

Click left of a line's number, or press `F9`. Breakpoints follow the text as you edit it, and are kept when Winter closes. A hollow mark is one turned off, or one the program has no code at; point at it for why.

`S-F9` gives a breakpoint one of these:

| Part | The program |
|---|---|
| Condition | Stops only where an expression is true |
| Hit Count | Stops from the nth time on; `==3` is that time only, and `%3` every third, where the debugger can |
| Log Message | Writes the message to the Debug Console and goes on; `{name}` is a value |

- `Debug: Add Function Breakpoint` stops at a function by name.
- `Debug: Stop When Value Changes` stops when the variable at the cursor changes. CodeLLDB and Delve can; it lasts until the program ends.
- `Debug: Choose Exceptions to Stop At` chooses which panics and exceptions stop the program.

## While stopped

The line the program is at is lit, with the values of its variables at the line ends, and the exception, if one stopped it. The Debug sidebar opens by itself, and the keyboard stays where it was.

### The Debug sidebar

It shows the variables, the watched expressions, the call stack, and every breakpoint. `Enter` opens a value, or goes to a call or a breakpoint.

| Shortcut key | Action |
|---|---|
| `e` | Change the value, watched expression, or breakpoint |
| `a` | Watch an expression |
| `w` | Watch this variable |
| `c` | Stop when the value changes |
| `d` | Remove the watch or breakpoint |
| `SPC` | Turn the breakpoint on or off |
| `y` | Copy the value |
| `m` | Show the memory it is at |

### The Debug Console

This view of the bottom panel shows what the build and the program write. `i` types an expression, and `Enter` shows its value; `TAB` finishes a name, or lists the names that fit. `Up` and `Down` bring back earlier ones. Start a line with `>` to give the debugger itself a command, such as `> info registers` in GDB.

### Further down

| Command | Action |
|---|---|
| `Debug: Copy Call Stack` | Copy the calls, with their files and lines |
| `Debug: Restart Frame` | Run the chosen call again from its start |
| `Debug: Step Back`, `Debug: Run Backward` | Go back in time, where the debugger offers it |
| `Debug: Show Disassembly` | The instructions around where the program is |

GDB goes back by its own commands in the Debug Console: `> record full` starts recording, then `> reverse-next` and `> reverse-continue` go back.

## Debuggers

`Debug: Install a Debugger` lists them, and installs the ones Winter can. One that VS Code or Neovim's Mason installed is used where it is.

| Language | Debugger |
|---|---|
| Rust, C, C++, Zig | CodeLLDB, else LLDB (`lldb-dap`), else GDB 14 or later |
| Python | debugpy |
| Go | Delve |
| JavaScript, TypeScript | js-debug, under Node |

## A project's own list

`Debug: Edit Debug File` opens `.winter/debug.darl`, whose entries `F5` offers first:

```text
debug = [
  { name = "serve", cargo = "build --bin serve", args = ["--port", "8080"] }
  { name = "script", program = "scripts/run.py", terminal = true }
  { name = "worker", attach = "worker" }
  { name = "board", program = "out/board.elf", connect = "localhost:3333" }
  { name = "on the server", program = "app/main.py", host = "server", host-dir = "/srv/app" }
  { name = "everything", all = ["serve", "worker"] }
]
```

Each entry has a `name` and one of these:

| Field | What is debugged |
|---|---|
| `cargo` | What this `cargo` command builds |
| `program` | A program or script; with `build`, after that shell command |
| `module` | A Python module |
| `package` | The Go package in a folder |
| `attach` | A running process: its id, its name, or `ask` |
| `all` | Several other entries, started together in this order |
| `connect` | What listens for a debugger at `host:port`, such as `gdbserver` or `debugpy --listen` |

The rest are optional:

| Field | Meaning |
|---|---|
| `args`, `cwd`, `env` | Arguments, folder, and variables |
| `terminal` | Run it in a terminal tab, for a program that reads what you type |
| `stop-on-entry` | Stop before the first line |
| `adapter` | Which debugger: `codelldb`, `lldb-dap`, `gdb`, `debugpy`, `delve`, `js-debug` |
| `host`, `host-dir` | Debug on a machine reached with `ssh`, where the project is in `host-dir` |
| `paths` | Folders here and their names where the program runs |
| `options` | More for the debugger, in its own words |

Python skips library code: `options = { justMyCode = false }` steps into it.

Over `ssh`, Winter runs GDB for native programs, debugpy for Python, and Delve for Go, which must be installed there. For JavaScript, run `node --inspect` there, forward its port, and use `connect`. It needs a login that asks for no password.
