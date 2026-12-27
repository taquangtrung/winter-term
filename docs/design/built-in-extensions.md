# Built-in extensions design

This document is the design for letting people disable the parts of Winter they do not use. Winter's core tools stay as they are, always on. The tools some people never need move out of Winter's core into **built-in extensions**: crates compiled into Winter that join it only through an extension registry, so disabling one takes all of it away. A sidebar view, `Sidebar: Extensions`, enables and disables extensions, as VS Code's Extensions view does. Steps 1 to 3 are built, and step 4 for `hex`, `image`, and `pdf`; [As built](#as-built) says where the code differs from the plan. The audit at the end shows how each tool joined Winter before.

## Problem

Winter has no way to say "I do not use this". Today:

- A tool (the monitors, PDF, Compile, Hex) is always there: its commands in the command picker, its keys, its views, its tabs.
- An extension Winter ships (Agenda, Copilot, Docker, the three AI quotas) is always on. Only Copilot reads an `enable` setting, and disabling it stops its suggestions while its commands stay listed.
- An installed extension can be removed, but not paused.
- The status bar used to let the user hide segments by name, which hid the agents segment by mistake; that setting is gone, and hiding something now means disabling what shows it.

## Principles

- **The core is whole.** The tools Winter is built around are always on, and nothing in them asks whether something is disabled.
- **The boundary is the switch.** An extension joins Winter only by registering, so one that is disabled is never registered: none of its commands, keys, views, tabs, segments, or work exist. There is no list of places to check, so there is no place to forget.
- **Applied by a reload the user asks for.** Enabling or disabling an extension takes effect at the next `Window: Reload`, which keeps the terminals running and asks before losing anything. Winter offers the reload and never reloads on its own.
- **Disabled is the exception.** Every extension starts enabled; the settings keep only what the user disabled, so a new one shows up on its own.
- **Free when disabled.** An extension that is disabled is never built, watched, or ticked, as the [passive and lazy](../internals/conventions.md#passive-and-lazy) rules ask.

## Approach

There are two kinds of extension, behind one switch:

- **Extensions** on the public API, `winter-ext-api`: installed `.wasm` files and the ones Winter ships the same way (Agenda, Copilot, Docker, the quotas). The API is versioned and its promises kept, so it grows slowly and only by what any extension may rely on.
- **Built-in extensions** on an internal interface: Winter's own optional tools, compiled into Winter as crates. They draw native pages and views on `winter-model`'s `Page` and `Editor`, as the core tools do, so moving a tool costs it nothing in speed or look. The interface makes no promise to anyone outside Winter and changes when Winter does.

Both register through one registry, which reads which extensions are **disabled** when it is built. An extension that is disabled is never activated, so nothing of it exists until it is enabled and Winter reloaded.

```text
settings.kdl  extensions { monitor #false; docker #false }
     │
     ▼
extension registry, built once: activates only what is enabled
     │
     ├──▶ extensions on winter-ext-api: commands, segments, completion, tabs
     │
     └──▶ built-in extensions: the same, plus native pages, panel views,
          and the file types they open
     │
     ▼
the core lists what is registered, as it lists extensions today
```

## Core and optional

The core stays as it is: the terminal, the text editor with Diff and LSP, Dir, Git, Agents, the launcher, Settings, Shortcut Keys, Notifications, saved lists, and the Files, Git, Outline, and Sessions views. These are what Winter is, and they lean on each other: every path to a directory opens Dir, Agents reviews and merges through Git, and the Sessions view and the agents segment show Agents.

These move to built-in extensions:

| Extension | What it takes with it | What the interface needs for it |
| --- | --- | --- |
| `monitor` | Process, System, Ports, and Startup, their commands and keys | Native tabs, their key tables, timers while shown; already its own crate (`winter-monitor`) |
| `pdf` | The PDF viewer and SyncTeX | Claiming a file type, so a `.pdf` opens in it; a way for the text editor to ask for SyncTeX when it is enabled |
| `compile` | Compile, the Output and Problems views, build and LaTeX commands | Bottom panel views; opening a PDF beside the source through `pdf` when it is enabled |
| `hex` | The hex editor | Claiming files by `Open With` |
| `image` | The image viewer | Claiming image file types |
| `todo` | The Todo view and its tab | A sidebar view |

Not moving, for now: the Docker, SSH, and root file browsers, which share too much with Dir to stand apart, and Preview, which the text editor drives for Markdown. Each can move later the same way.

## The built-in interface

A built-in extension is a crate with one function, `register`, handed a registrar. Through it, it adds:

- **Commands**, with ids under its name (`monitor.process`) and titles. Their default keys stay in Winter's built-in keymap, as [Keys](#keys) says.
- **Tab kinds**, each a `winter_model::Page` or `Editor` it builds, with its key tables for the Shortcut Keys page.
- **Panel views**, sidebar or bottom, each a misty view, as the core's views are.
- **File claims**: the file types or names it opens, and whether it is disabledered in `Open With`.
- **Status bar segments**, as the public API's.
- **Settings**, in its own `settings.kdl` block, as an extension's are.

The core never names a built-in extension's types. It holds one list of crates to call `register` on, and everything else it learns from the registry, as it learns of extensions today. This is the rule that makes the switch whole, kept as `misty` and Cherry keep apart: a built-in extension's crate depends on the core's model crates, and the core depends on it only to call `register`.

Where a core tool used one of these directly (the text editor asking for SyncTeX, Dir opening a PDF), it asks the registry for whatever is registered for the job, and does without when nothing is: a PDF then opens in the system's viewer, and SyncTeX's command is absent.

## Settings

Which extensions are disabled is one block of `settings.kdl`, a line for each extension named, by its id:

```kdl
extensions {
    // An extension by its id, #false to disable it. Default: none named.
    monitor #false
    docker #false
}
```

- An id that is no extension (one since removed) is warned of, never a reason to refuse the file.
- One per line, so enabling or disabling one changes one line. An extension not named is enabled; `#true` may be written too.
- The Extensions view writes `#false` lines and takes a line away on enabling; the user may write the block by hand too.
- Copilot's `enable` key is retired in the same change: `copilot #false` does what it did, and more.

## Enabling and disabling an extension

The registry stays as it is today, built once per process (`extensions::registry()`, a `OnceLock`); it only leaves out the disabled extensions as it activates them. A change to the list waits for a reload:

1. Enabling or disabling an extension, from the Extensions view or by editing `settings.kdl`, writes the list and changes nothing else yet.
2. A notice says the change applies after a reload, with a **Reload** button. The Extensions view marks each changed row as waiting for it, with the same button at the top of the view. Several changes wait for one reload.
3. Nothing reloads until the user clicks the button or runs `Window: Reload`. Until then the extension keeps running if it was enabled, and stays absent if it was disabled.
4. The reload asks first about anything it would lose, as it always does, then starts again with the new list.

After the reload, an extension disabled is gone: its tab kinds are unknown, so a saved tab of one does not come back, and Winter says once which tabs it left out. Its keys do nothing: a binding in the user's `keybindings.kdl` to one of its commands is kept, not reported, as a binding to an extension that failed to load is today; it is the user's, and works again when the extension is back.

On Windows a reload starts Winter again rather than replacing it in place, and terminals not in a mux session end with it (`clear_terminals`). Windows is untested as a whole; agents, which run in mux sessions, survive there too.

## Keys

An extension may give its commands default keys, so they work the day it is installed. Which command a key runs never depends on the order extensions load in, or were installed in. Five rules decide it, the first the strongest:

1. **The user's `keybindings.kdl` wins.** A chord the user binds takes the key from any default that held it, as the keymap does today ("the one configured last takes it"), and two of the user's own bindings that overlap are reported (`report_overlaps`). It is the way out of every clash below.
2. **Winter's keymap wins over any extension.** An extension's default on a key Winter binds in an overlapping context is dropped, and the Shortcut Keys page shows it as shadowed, naming what holds the key. A later Winter that binds a key an extension used takes it the same way, with a notice.
3. **An extension's key is granted only uncontested.** A key in a context the extension owns, its own tabs and views, is always granted, as a `ViewKey` is today. A key in a shared context (`lang == latex`) or with no condition is granted only when no other extension that is enabled claims it in an overlapping context. When two do, neither gets it: both commands stay unbound, a notice names both, and one line in `keybindings.kdl` settles it by rule 1.
4. **Keys are shown before install.** The approval that lists an extension's grants lists the keys it asks for, marking those shadowed or contested.
5. **An extension that is disabled claims nothing.** A key two extensions contested goes to the other once one is disabled and Winter reloaded. A binding the user wrote to a command of an extension that is disabled is kept and does nothing, as step 4 of [Enabling and disabling an extension](#enabling-and-disabling-an-extension) says.

For the public API, a command gains `keys`, as `ViewKey` has, each with a `when` limited to the contexts an extension can name: its own tabs and views, and a file's language. The blanket refusal of chords held with Ctrl, Alt, or Super goes: rule 2 does its work, refusing only the chords Winter binds.

Built-in extensions keep their default keys in Winter's built-in keymap (`crates/base/winter-model/builtin/keybindings.kdl`), bound in their context where they can be (`focus == monitor`). That makes them Winter's keys under rule 2, checked at build time by the tests every default key already passes (`test_every_default_named_chord_dispatches_to_a_real_command`, the arrow for every Vim step, one meaning per key), so a built-in extension never loses a key to one installed later. A key of a built-in extension that is disabled does nothing and goes to no other command, so a key means the same whichever extensions are on.

## The Extensions view

A sidebar view, `Sidebar: Extensions`, drawn by misty like the others:

- Two sections, **Built in** and **Installed**, each extension one row with its icon, its name, a line saying what it adds, and a switch.
- `RET` or a click on the switch enables or disables the row's extension, for the next reload.
- `o` opens the Extensions page on the row's extension, for its grants and its removal.
- An extension that is disabled is drawn muted, so the list reads at a glance.

The Extensions page keeps grants, installing, and removal, and lists the extensions Winter ships, which it misses today.

## Testing

- For every extension, built in or not: build the registry with it disabled and assert that none of its commands are in the picker or run, none of its tab kinds open, none of its views show, none of its segments are drawn, and nothing of it ticks; build it with the extension enabled and assert they are back. One test, walking the registry, so a new extension is covered with no test of its own.
- The core names no built-in extension's types: a test over the crate graph, as the one keeping `misty` and Cherry apart.
- the `extensions` block reads, warns of unknown ids, and writes back.
- Changing which extensions are disabled never reloads: it shows the notice with its Reload button, and the extension's commands stay as they were until the reload.
- Keys: a user binding beats Winter's and an extension's; Winter's beats an extension's; two extensions claiming one key in overlapping contexts both go unbound, whichever registered first; disabling one grants the other; a key in an extension's own tab is always granted.

## Audit: how tools join Winter today

| Surface | Today |
| --- | --- |
| Commands | One table, `BUILTIN` in `window/commands/mod.rs`, grouped only by title prefix; `run_unlisted` falls back to editor lists, window actions, then extensions; the menus keep their own id lists (`window/menus/mod.rs`) |
| Tool tables | `COMMAND_BLOCKS` and `KEY_TABLE_GROUPS` in `window/input/key_tables.rs` |
| Keys | `Keymap::load` with `CATALOG` (`window/input/sequence.rs`); unknown ids reported; a failed extension's commands tolerated through `UNAVAILABLE` |
| Panel views | Closed enums `SidebarKind` and `BottomPanelKind`; `ViewKind::build_view`; extensions cannot add one |
| Tabs | `EditorKind` (21 kinds, `Extension`, `View`) with `KindInfo`; `open_path_editor` routes a directory to Dir, then PDF, Image, Text; `Open With` lists Image, Text, PDF, Hex |
| Cross-tool opens | `EditorOutcome::{GitView, Compare, Diff, OpenHex, Launch, Build, RunTask}` |
| Status bar | `StatusSegmentKind::shown()`: extensions' segments, agents, tool |
| Extension tabs | Lines or an HTML page (`View::render`, `View::page`), never a native page |
| Extensions | `Registry::activate_all` once per process; shipped ones from `crates/ext/*`, installed ones replacing them by id; no load-time disable; only Copilot reads `enable`, live through `Event::Configured` |
| Crates | `crates/tools/`: dir, git, monitor, pdf, terminal, text; Compile, Agents, Hex, Image, Todo, Preview inside `winter-term` |

What moves is listed in the table under [Core and optional](#core-and-optional); each move takes its tool's rows out of `BUILTIN`, `EditorKind`, the panel enums, and the routing above.

## Steps

1. **The switch for the extensions Winter has.** The registry leaving out the disabled extensions; the notice and its Reload button; the `extensions` block; the extensions Winter ships listed on the Extensions page; Copilot's `enable` retired; the test walking the registry.
2. **The built-in interface, with `monitor`.** The registrar for native tabs, key tables, commands, and keys; `winter-monitor` moved onto it, out of `BUILTIN` and `EditorKind`; the crate-graph test.
3. **The Extensions view.** The sidebar view and its section of `docs/guide/extensions.md`.
4. **The rest, one by one.** File claims with `image`, `hex`, and `pdf`; panel views with `todo` and `compile`.
5. **Default keys for public extensions.** `keys` on a command in `winter-ext-api`, the grant rules, shadowed and contested keys on the Shortcut Keys page, and the keys on the install approval.

Each step ships on its own, and each new command and setting gets its row in the guide.

## As built

- **Step 1** (by 2026-12-12): the `extensions` block in `settings.darl`, written `id = false`; saving it offers the reload; Copilot's `enable` is gone.
- **Step 3** (2026-12-01): the `Sidebar: Extensions` view.
- **Step 2** (2026-12-22): `winter_model::built_in` holds the interface: a `BuiltIn` registers `TabKind`s (page builder, icon, key tables), `OpenCommand`s, and a `JobRunner`. Monitor's crate registers its four pages. The core names the tools only in `crates/app/winter-term/src/built_ins.rs`, checked by `test_the_core_names_a_built_in_tool_only_here`; the four monitor variants of `EditorKind` became `EditorKind::BuiltIn(name)`.
- **Step 4, the viewers** (2026-12-22): `hex`, `image`, and `pdf` register a `FileViewer` each: what it claims on a plain open, what `Open With` offers it for, whether it shows any file's bytes, and, for PDF, its settings before a frame (`ViewSettings`), SyncTeX marks, and page text for project search. `EditorKind` lost `Hex`, `Image`, and `Pdf`, and `KindInfo` opens no file. With PDF disabled, SyncTeX hands the PDF to the desktop; with Hex disabled, a file that is no text says it cannot open.
- **Step 4, not done:** `todo` and `compile` need panel views, settings, and events (a file saved) in the interface, and their code moved out of `winter-term` into crates of their own.
- **What differs from the plan:** command ids stay as they were (`process_monitor`, not `monitor.process`), so keys people bound keep working. The registrar has no panel views, segments, or settings yet; they come with `todo` and `compile`. Monitor's work requests (`JobRequest::Monitor`, `Processes`, `System`) stay in `winter-model`, answered by the tool's runner, or refused while it is disabled. The menus keep their monitor entries by id and leave out one whose command is gone.

## Open questions

- **The view's name.** `Extensions`, what VS Code users look for and now true, since it lists only extensions.
- **Disabling the core.** Not offered. If someone asks to disable Git, the answer is to move it, which Agents' need for it makes a larger change.

## Not in this design

- Disabling one part of an extension (one command, one segment). An extension is the unit; a key is unbound in `keybindings.kdl`.
- Per-workspace or per-project lists.
- Moving built-in extensions onto the public API. They may move once the API can carry them, but nothing here waits for that.
