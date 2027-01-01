# Basics

## Windows, panes, and tabs

A window is split into panes, and each pane holds a strip of tabs. A tab is one of three things:

- A **terminal** runs a shell or a program.
- A **page** shows Winter's own state: Settings, Shortcut Keys, Notifications, Extensions, Processes, System, Docker, and extensions' views. A window has one of each page; opening it again goes to it.
- An **editor** shows a file, a directory, a repository, or a build.

Some tabs have a header along the top. An editor showing a file or a folder shows its path there; click a folder to list it in [Dir](dir.md). A monitor shows a summary there instead.

A new tab opens next to the tab shown, but the tabs running an agent stay first in the strip, each moving there when its agent starts and to just after them when it ends; they stay first through a reload. `tabs { new-tab = "next" }` in `settings.darl` opens it next to the tab shown wherever that is, and `"end"` at the end of the strip. The Settings page has the same choice.

When a strip has more tabs than fit, a button at its end opens a menu listing them all.

Splitting a pane (`M-S--` or `M-S-\`) opens a launcher in the new pane: `RET` or `t` for a terminal, `f` for a file, `d` for a directory, `g` for git, or click a choice.

All window shortcut keys work from any tab: split, zoom, close, and `M-h/j/k/l` to move between panes, even while you type in an editor whose own shortcut keys use the same chord. See [Shortcut keys](keys.md#window-pane-and-tab-shortcut-keys).

## One window, any project

A window is not opened on a folder. Each tab has a directory of its own, and its project is the repository or `.winter` folder that holds it. Tabs side by side can be in different projects, or in none.

- Commands that work on a project use the focused tab's: `Project: Find File`, project search, and Todo.
- Commands that work on the window reach all it has, in any project: Quick Open (`C-S-z`) and `Buffer: Switch to`.
- A [workspace](workspaces.md) is optional: a project, or a few, that you mark to switch to and back from.

## Panels

Around the panes sit three panels: a left sidebar, a right sidebar, and a bottom panel. A panel shows views, one at a time, chosen from the switcher along its top. A view is a list or a grid of tiles built for its panel; it is no tab, and tabs stay among the panes.

| Shortcut key | Panel |
|---|---|
| `C-S-h` | Left sidebar |
| `C-S-l` | Right sidebar |
| `C-S-j` | Bottom panel |

- A panel's shortcut key shows it and moves the keyboard there; pressed again while the panel shows, it hides it, wherever the keyboard is. It shows the view it last showed.
- `M-h/j/k/l` moves into a panel and back out, to the pane you came from.
- In a view, `j`/`k` move, `RET` opens, `l`/`h` open and close a folder or group and `TAB` does either, `M-S-r` looks again, and `t` opens the view's tool among the panes.
- What a view opens, a file or a line, opens in the pane you last worked in.
- Every view is ready in its panel from the start, listed on the switcher along its top: click one to show it. A sidebar's switcher shows each view as an icon; point at it for its name and shortcut key. Next and previous tab move between them; closing one hides the panel.
- Drag a panel's edge to resize it. When the window is too small, the right sidebar gives way first, then the left, then the bottom panel; they come back as the window grows.
- A [workspace](workspaces.md) switch points the views at the new project; the panels stay as they are. Each workspace keeps the folders Files has open and its latest search, through a restart too.

### Sidebars

| Command | View |
|---|---|
| `Sidebar: Files` | The project's folders as a tree, each changed file and its folders marked with git's state; a folder holding a repository of its own has Git's folder icon; what git ignores is hidden until `.` shows it. See [Dir](dir.md) for the full listing |
| `Sidebar: Git` | The branch and the changed files; `s` stages and `u` unstages the file under the cursor ([Git](git.md)) |
| `Sidebar: Outline` | The headings and symbols of the file you work on, nested as they are: each kind's icon, its name, its type dimmed after it where a language server gives one, and its line number at the right; `l` and `h` open and close one holding others |
| `Sidebar: Annotations` | The annotations in the PDF you read, each with its page at the right; `RET` goes to one ([PDF](pdf.md#annotating)) |
| `Sidebar: Todo` | The project's TODO comments, by file ([Todo](todo.md)) |
| `Sidebar: Debug` | The variables, watches, call stack, and breakpoints of the program being debugged ([Debugger](debugger.md#the-debug-sidebar)) |
| `Sidebar: Extensions` | Every extension, enabled or not; `RET` enables or disables one ([Extensions](extensions.md#disabling-one)) |
| `Sidebar: Sessions` | The project's managed agents and every open terminal across workspaces, by what each runs or last ran ([Agents](agents.md)) |

- A view sits in one sidebar at a time: Outline and Annotations start on the right, the rest on the left. `View: Move View to the Other Sidebar` moves the focused one across.
- An empty sidebar opens with Files on the left and Outline on the right.

### The bottom panel

| Command | View |
|---|---|
| `Bottom Panel: Sessions` | Agents and terminals as cards, to watch them work ([Agents](agents.md#the-sessions-view)) |
| `Bottom Panel: Output` | The builds run, newest first, and the end of the one under the cursor; `l` reads the whole of it there, `h` goes back, and `]` and `[` read the next and previous build ([Compile](compile.md)) |
| `Bottom Panel: Problems` | The errors and warnings the builds, the language servers, and extensions found in the project, by file; the row along its top narrows them to one of those, and `]` and `[` step through it |
| `Bottom Panel: Tests` | The project's tests as last run, what failed first ([Tests](tests.md#the-tests-view)) |
| `Bottom Panel: Search` | The latest project search or picker rows saved; a new one replaces it, and `t` keeps it as a saved list |
| `Bottom Panel: Debug Console` | What the program being debugged writes, and a line for expressions ([Debugger](debugger.md#the-debug-console)) |

- Empty, the bottom panel opens with Sessions, its first view.
- A shell has no place here: open one among the panes.

## Buffers

What a tab shows is a buffer, kept apart from the tab: an editor's contents, or a terminal's program and screen. A page, such as Settings, has none.

- Closing a tab buries its buffer instead of dropping it. A build keeps running and a file keeps its edits.
- A terminal is a special buffer: only one tab shows it at a time, since its program draws for one screen size.
- Quick Open (`C-S-z`) and `Buffer: Switch to` list every buffer, buried ones too; `Enter` brings one back.
- A Git, Dir, Diff, or Compile tab left behind another tab for 5 minutes is buried on its own, so tools do not pile up in a strip; its shortcut key brings it back as it was. A tab on screen, or with unsaved changes, stays. `tabs { bury-after 30 }` changes the minutes, and `0` turns it off.
- `Tab: Bury Hidden Tools` buries every such tab at once, without waiting.
- `C-M-S-q` (`Buffer: Kill`) lets a buffer go, asking first about unsaved edits or running work.
- A file is one buffer however many tabs show it: an edit in one tab shows in the others, and each tab keeps its own cursor.
- Opening a file that a tab in the pane already shows goes to that tab.
- A tab whose file or folder is not on disk (deleted, moved away, or never made) has its title struck through: the text editor, Dir, PDF, Image, Hex, and Markdown Preview.
- `Tab: Close Deleted Files in Pane` closes the tabs whose file or folder was deleted or moved away; `Tab: Close Deleted Files in All Panes` does so across the window. A tab with unsaved edits stays, as does a new file not saved yet. `C-S-t` brings a closed one back.
- Rest the pointer on a tab to read what kind it is and the full path it shows: `Text Editor: ~/notes.txt`, `Terminal: cargo in ~/dev/winter`.
- A tab or panel view with news you have not seen wears the accent dot until you look at it: a build ended (also on Output, and on Problems when it found any), a terminal's command finished or its program rang the bell. Its tooltip says what happened. A command's end needs the shell to report it ([shell integration](terminal.md#shell-integration)).

Closing a terminal's tab while a program runs in it (a build, a server, an editor) asks first, and `y` ends the program with the tab. A shell at its prompt just closes. An [agent](agents.md) runs in a mux session of its own, so closing its tab asks nothing: the agent keeps working, and `Buffer: Switch to` or `C-S-t` brings its tab back. A program running when you switch [workspaces](workspaces.md) keeps running too. `Buffer: Kill` ends a terminal, buried or shown, asking first when a program is running. Quitting Winter ends buried programs too, so it asks first, unless `mux-terminals` runs them in mux sessions: those keep running and come back buried. Reloading keeps them running, as it keeps the programs in your tabs. To keep a shell alive after Winter quits, run it in a [mux session](terminal.md#multiplexer).

## The Floating Editor

Some commands ask for text in a card over the window, the Floating Editor: `Agenda: New GTD Task`, `Agenda: New Calendar Event`, `Agent: Write Prompt`, and extensions' own. It edits as the text editor does, with Vim's modes, and opens in Insert mode.

| Shortcut key | Action |
|---|---|
| `C-c C-c`, `C-S-c`, or `ZZ` | Send the text |
| `C-c C-k`, `:q`, `C-S-q`, or `×` | Put the card away, keeping the text for next time |
| `ZQ` or `:q!` | Throw the text away |
| `C-TAB` | Go to the card's fields, where it has some |
| `TAB` / `S-TAB` | In a field, go to the next or previous one |
| `Esc` | In a field, go back to the text |

Some cards have fields under the text, such as a GTD task's Project; they are sent with it. In the text, `Esc` leaves Insert mode, never the card. Drag its header to move it, and its edges to size it.

## The status bar

The status bar runs along the bottom of the window: where commands run and the mode at its left, messages and running tasks in the middle, and the focused tab's details, the program being debugged, agents, extensions, and the notification bell at its right. Point at a segment to read what it means. Click a running task, or run `Tasks: Show Running`, to see every task as a card. A task that can be stopped has a `×` after it: click it to stop the task, as its card's Cancel does. That covers a tool's running command, and a language server's work when the server allows it.

`status-bar { show = false }` hides it, `status-bar { show-mode = false }` hides the mode, and `status-bar { progress-details = false }` leaves out what a running program last said; rest the pointer on the progress to read it. The right side shows every segment that has something to say; when the bar is short of room, the leftmost go first, and `status-bar { priority = [tool, agents] }` names the ones to keep longest.

The AI quotas come from extensions Winter ships: Claude Code, Antigravity, and Z.ai usage, each read the way its own tools read it. Click one to refresh it. Z.ai needs a key: `Z.ai: Set API Key` stores it in the system's secret store. A provider that cannot be reached is hidden.

The `agents` segment counts the agents in your terminals while one runs; click it to open `Sessions: Gallery` (`C-M-a`, [Agents](agents.md)).

## Notifications

Each notice names where it came from: the tool, the part of Winter, or the extension, as `Extension agenda` or `LSP`. The status bar and cards put it before the message, the Notifications tab in brackets, and an error's dialog in its title.

An error that stops what you were doing opens a dialog titled `Error in` its source: what happened, why under it, then any details. `c` copies all of it, every line of the details included; `o` or `Esc` puts it away.

- A confirmation shows in the status bar for three seconds.
- An answer you asked for, such as what `Help: Describe Key` says a key runs, stays until your next key or click.
- A warning or error shows as a card at the window's top right, under the tabs: six seconds for a warning, eight for an error. Hover to keep it; click it to open the history.
- `notifications { toasts = false }` shows warnings and errors in the status bar instead.

Unread warnings and errors light the bell. Click it, or run `Notifications: Open`, to open the Notifications tab:

| Shortcut key | Action |
|---|---|
| `Enter` | Unfold or fold a long message |
| `Tab` / `S-Tab` | Filter to errors, warnings, or the rest |
| `y` | Copy the message |
| `/` | Find a message |
| `C` | Clear all |

`Notifications: Clear` forgets all notices from anywhere.

## Common shortcut keys in every editor

- `gg` and `G` (or `C-Home` and `C-End`, or `M-S-,` and `M-S-.`) go to the top and bottom, and Page Up and Page Down move a page, in every page and editor; `H` `M` `L` and `C-d` `C-u` `C-f` `C-b` work as in Vim.
- `M-S-r` (`Tab: Read Again`) reads again what the tab or view shows: a listing, the status, a process table; many pages read again on `C-r` too. In the text editor `M-S-r` reverts the file to what is on disk, asking first when you have unsaved edits; there `C-r` is redo. In Compile, `C-r` runs the build again.
- `/` (or `?`) searches with a find box at the pane's top right; `n` and `N` step through matches. A lower-case query matches any case; a capital makes it exact, unless the box's case button says otherwise.
- `Help: Available Shortcut Keys` (`C-S-/` or `F1 h`) shows the shortcut keys that work where the keyboard is (a tab, a panel's view, the Floating Terminal), grouped under headings: the tab's own first, then those bound only there (`In Context`, such as an agent's `C-S-e`), then the window's. A key is listed once, for what it runs. It shows a page at a time: `]` and `[` (or Page Down and Page Up) turn the pages, `/` filters them as you type (Enter keeps the filter, `Esc` clears it), and `q` or `Esc` closes it.
- A right click opens the editor's own menu, each entry showing its shortcut key.
- In any menu, `j` and `k` (or the arrows) move, `Home` and `End` go to the first and last entry, Page Up and Page Down move a page, and a letter goes to the next entry starting with it.

In a listing (Dir, Git, a saved list, the monitors, Notifications), `h` `l` `w` `b` `e` `0` `$` and `f` `t` move a column cursor along the row, and `v` or `V` selects from it, so you can copy part of a listing.

## Questions

An editor asks in a panel in the middle of the window. A question with known answers shows a filtered list: type to narrow it, `Enter` to take one, `Esc` to cancel. In any answer field, `Up` and `Down` bring back earlier answers.

## Closing

Closing a tab or a pane asks first when it would end a running program; a file's unsaved edits stay in its [buffer](#buffers). Closing the window asks about both.

In any such question, `Enter` does what was asked and `Esc` cancels; each button's letter, or `y` and `n`, answers at once. When unsaved edits would be lost for good, `Enter` cancels instead.
