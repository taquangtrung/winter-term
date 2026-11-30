# Feature catalog design

This document is the design for turning Winter's tools and extensions on and off from one place, as VS Code's Extensions view does, with a sidebar view to do it from. Nothing in it is built yet. It starts from an audit of how each tool joins Winter today, at the end of this document.

## Problem

Winter has no way to say "I do not use this". Today:

- A tool (Dir, Git, Compile, PDF, the monitors, Agents) is always there: its commands in the command picker, its keys, its views, its tabs.
- An extension built into Winter (Agenda, Copilot, Docker, the three AI quotas) is always on. Only Copilot reads an `enable` setting, and turning it off stops its suggestions while its commands stay listed.
- An installed extension can be removed, but not paused.
- The status bar used to let the user hide segments by name, which hid the agents segment by mistake; that setting is gone, and hiding something now means turning off what shows it.

What is missing is one switch per feature that takes all of it away, and gives all of it back.

## Principles

- **One gate.** Every place that lists what a feature adds asks one catalog whether the feature is on. No tool checks for itself, since the one check somebody forgets is the way a feature that is off is reached anyway.
- **All or nothing.** A feature that is off has no command, key, view, tab, segment, or running work. Nothing is half on.
- **Live.** Turning a feature off or on takes effect at once, without a restart.
- **Off is the exception.** Every feature starts on; the settings keep only what the user turned off, so a new feature shows up on its own.
- **Nothing breaks.** A feature that cannot be spared cannot be turned off, and turning off one that another needs says so and turns both off.
- **Free when off.** A feature that is off is never built, watched, or ticked, as the [passive and lazy](../../AGENTS.md#passive-and-lazy) rules ask.

## Approach

A **feature** is a tool or an extension: what the user turns on and off. Each has one entry in a **catalog**, saying what it is and what it adds to Winter. The catalog is built from code for tools and from the extension registry for extensions, and it keeps which features are off.

Every surface that lists additions (the command picker, the keymap, the panels, the launcher, the status bar, opening files) lists them through the catalog, which leaves out those of features that are off. Turning a feature off changes the catalog, stops the feature's work, and closes its tabs; every surface follows on its next frame.

```text
settings.kdl  features { off "docker" "zai" }
     │
     ▼
catalog: every feature, on or off
     │
     ├──▶ commands: picker, menus, run_command
     ├──▶ keymap: bindings to commands of features off do nothing
     ├──▶ panels: sidebar and bottom panel views
     ├──▶ tabs: launcher, Open With, opening files and links
     ├──▶ status bar segments
     └──▶ extension instances: started, stopped
```

## The catalog

Each entry says:

| Field | What it holds |
| --- | --- |
| `id` | The name the settings use: a tool's kind name (`dir`, `git`, `compile`), an extension's id (`claude`, `docker`). |
| `name`, `icon` | What the Extensions view shows. |
| `kind` | Tool, built-in extension, or installed extension. |
| `required` | Whether it can be turned off at all. |
| `needs` | The features it cannot work without. |

What a feature adds is not listed in its entry. Each addition names its feature where it is declared, so an addition cannot be forgotten:

- A row of `BUILTIN` (`window/commands/mod.rs`) gains a `feature` field, set for every row; the compiler holds the table to it. The title prefix (`Dir:`, `Git:`) stays the user's grouping and stops being the only one.
- `KindInfo` (`window/editor/mod.rs`) gains `feature` for each tab kind, and `ViewKind` (`window/panels/mod.rs`) for each panel view.
- The tools' own tables (`COMMAND_BLOCKS`, `KEY_TABLE_GROUPS` in `editors/mod.rs`) belong to the feature of the tab kind they serve.
- `StatusSegmentKind` names its feature: `Agents` is the agents feature's, `Extension(id)` its extension's, and `Editor` belongs to every tab kind and is never turned off.
- An extension's commands, views, segments, and actions are its own, by the id the registry already gives them.

The catalog answers one question for every surface: `is_on(feature)`.

## Which features there are

Tools that can be turned off:

| Feature | Takes with it |
| --- | --- |
| `git` | The Git tab, the Git sidebar view, `Git:` commands, git states in Files |
| `compile` | Compile, the Output and Problems views, build commands |
| `pdf` | The PDF viewer and SyncTeX; a PDF opens in the system's viewer |
| `monitor` | Process, System, Ports, and Startup |
| `agents` | `Agent:` commands, the Sessions view's agents, the agents segment |
| `todo` | The Todo view and its tab |
| `hex`, `image`, `preview` | Their tabs; a file they would show opens in the text editor or the system's viewer |
| `remote` | The Docker, SSH, and root file browsers |

Every extension, built in or installed, is a feature by its id.

Required, never turned off: the terminal, the text editor (with Diff and LSP), Dir, the launcher, Settings, Keyboard Shortcuts, Notifications, saved lists, the Files and Outline views, and the Extensions view itself. Dir is required because every path to a directory (links, the Files view, the launcher, `Open`) opens it; making it optional would mean a second way to show a directory, which is not worth having.

## Needs and uses

A feature **needs** another when it cannot work without it: Agents' review and merge need Git. Turning Git off says that Agents goes too, and turns both off; turning Agents on turns Git on with it. Needs are declared in the catalog and checked by a test that no required feature needs one that is not.

A feature **uses** another when it is better with it but works without: Compile opens its PDF beside it when `pdf` is on, and in the system's viewer when not. A use is a check at the one place it happens, through `is_on`, never a need.

## Settings

The catalog keeps what is off in one list, in `settings.kdl`:

```kdl
features {
    // The tools and extensions turned off, by id. Default: none.
    off "docker" "zai"
}
```

- One list for every kind, since a tool has no settings block of its own to hold an `enable` key.
- An id that is no feature (an extension since removed) is warned of, never a reason to refuse the file.
- The Extensions view writes this list; the user may write it by hand too.
- Copilot's `enable` key is retired in the same change: `copilot` in the list does what it did, and more.

## Turning a feature off and on

Off, in this order:

1. The catalog marks it off. From the next frame no surface lists anything of it.
2. Its tabs close. An editor with unsaved changes asks first, and saying no leaves the feature on.
3. Its work stops: an extension's instance is dropped with its timers, watches, and servers; a tool's views drop their watches, as a view that stops being shown already does.
4. Its keys do nothing. A binding to one of its commands is kept, not reported: it is the user's, and works again when the feature is back. A key bound in several contexts falls through to the next one that is on.

On, the other way round: the catalog marks it on, an extension's instance starts, and its additions are listed again. No tab reopens on its own.

The extension registry is built once per process today (`extensions::registry()`). It stays built once, with every extension in it; being on is the catalog's answer, not the registry's, and an instance is started and stopped apart from it.

## The Extensions view

A sidebar view, `Sidebar: Extensions`, drawn by misty like the others, a view onto the catalog and nothing more:

- Three sections: **Tools**, **Built in**, and **Installed**, each feature one row with its icon, its name, and a switch. A required feature shows a lock in place of the switch, its tooltip saying why.
- `RET` or a click on the switch turns the row's feature on or off; a feature another needs says so first, in a misty Dialog.
- `o` opens the Extensions page on an installed extension, for its grants and removal.
- A feature off is drawn muted, so the list reads at a glance.

The Extensions page keeps grants, installing, and removal, and lists the bundled extensions it misses today.

## Testing

One test walks the catalog. For every feature that can be turned off, it turns it off and asserts that none of its commands are in the picker or run, none of its tab kinds open, none of its views show, none of its segments are drawn, and nothing of it ticks; then it turns it on and asserts all of them are back. A new tool is covered the day it names its feature, with no test of its own.

Beside it:

- No required feature needs one that can be turned off.
- `features { off … }` reads, warns of unknown ids, and writes back.
- An editor with unsaved changes keeps its feature on when the user says no.

## Audit: how features join Winter today

| Surface | Today | Through the catalog |
| --- | --- | --- |
| Commands | `BUILTIN` in `window/commands/mod.rs`, grouped only by title prefix; `run_unlisted` falls back to editor lists, window actions, then extensions; menus keep their own id lists (`window/menus/mod.rs`) | `feature` on every row; `command_listing`, `run_command`, and the menus skip features off |
| Tool tables | `COMMAND_BLOCKS` and `KEY_TABLE_GROUPS` in `editors/mod.rs` | Belong to their tab kind's feature |
| Keys | `Keymap::load` with `CATALOG` (`window/input/sequence.rs`); unknown ids reported, defaults' unknown ids dropped; a failed extension's commands tolerated through `UNAVAILABLE` | A feature off is tolerated the same way, without a report |
| Panel views | Closed enums `SidebarKind`, `BottomPanelKind`; `ViewKind::build_view`; extensions cannot add one | `ViewKind` names its feature; the panels skip views of features off |
| Tabs | `EditorKind` (21 kinds, `Extension`, `View`) with `KindInfo`; launcher offers Terminal, Files, Dir, Git; `open_path_editor` routes Dir, PDF, Image, Text; Open With lists Image, Text, PDF, Hex | `KindInfo` names its feature; the launcher, routing, and Open With skip features off, falling back to the text editor or the system's opener |
| Cross-tool opens | `EditorOutcome::{GitView, Compare, Diff, OpenHex, Launch, Build, RunTask}` | Needs and uses, above |
| Status bar | `StatusSegmentKind::shown()`: extensions' segments, agents, tool | Skips segments of features off |
| Extensions | `Registry::activate_all` once per process; bundled from `crates/ext/*`, installed ones replacing them by id; no load-time disable; only Copilot reads `enable`, live through `Event::Configured` | The catalog decides which instances run; `enable` retired |
| Existing switches | Cargo features `wasm-extensions`, `example-extension`; `copilot { enable }` | `features { off }` |

## Steps

1. **Catalog and gate for tools.** The catalog, `feature` on `BUILTIN`, `KindInfo`, `ViewKind`, and the segments; `features { off }` read and written; every surface through `is_on`; tabs closed and keys tolerated; the catalog test. Usable on its own by writing the list by hand.
2. **Extensions as features.** Instances started and stopped by the catalog, live; bundled extensions listed on the Extensions page; Copilot's `enable` retired.
3. **Needs.** Declared needs, turning a needed feature off asking first, and the needs test.
4. **The Extensions view.** The sidebar view, its switches, and the guide's page for it, `docs/guide/extensions.md` growing a section rather than a new page.

Each step ships on its own, and each new command and setting gets its row in the guide.

## Open questions

- **The view's name.** It lists tools as well as extensions; `Extensions` is what VS Code users look for, `Features` says what it holds. Once built, the term goes in the vocabulary table in `AGENTS.md`.
- **Monitor as one feature or four.** Process, System, Ports, and Startup are one crate; one switch is simpler, four is finer. One until someone asks.
- **Required list.** Whether the Files and Outline views, or Keyboard Shortcuts, should be turned off is left until someone wants to.

## Not in this design

- Turning off one part of a feature (one command, one segment, one key table). A feature is the unit; a key is unbound in `keybindings.kdl`.
- Per-workspace or per-project feature lists.
- Compiling tools out of Winter with Cargo features. The catalog turns them off at run time; the binary keeps them.
