# Basics

## Windows, panes, and tabs

A window is split into panes, and each pane holds a strip of tabs. A tab is one of three things:

- A **terminal** runs a shell or a program.
- A **page** shows Winter's own state: Settings, Keyboard Shortcuts, Notifications, Extensions, Processes, System, Docker, and extensions' views. A window has one of each page; opening it again goes to it.
- An **editor** shows a file, a directory, a repository, or a build.

Some tabs have a header along the top. An editor showing a file or a folder shows its path there; click a folder to list it in [Dir](dir.md). A monitor shows a summary there instead.

Splitting a pane (`M-S--` or `M-S-\`) opens a launcher in the new pane: `RET` or `t` for a terminal, `f` for a file, `d` for a directory, `g` for git, or click a choice.

All window keys work from any tab: split, zoom, close, and `M-h/j/k/l` to move between panes. See [Keys](keys.md#window-pane-and-tab-keys).

## One window, any project

A window is not opened on a folder. Each tab has a directory of its own, and its project is the repository or `.winter` folder that holds it. Tabs side by side can be in different projects, or in none.

- Commands that work on a project use the focused tab's: `Project: Find File`, project search, Todo, and the Floating Terminal.
- Commands that work on the window reach all it has, in any project: Quick Open (`C-S-z`) and `Buffer: Switch to`.
- A [workspace](workspaces.md) is optional: a project, or a few, that you mark to switch to and back from.

## Panels

Around the panes sit three panels: a left sidebar, a right sidebar, and a bottom panel. A panel shows views, one at a time, chosen from the switcher along its top. A view is a list built for its panel; it is no tab, and tabs stay among the panes.

| Key | Panel |
|---|---|
| `C-S-h` | Left sidebar |
| `C-S-l` | Right sidebar |
| `C-S-j` | Bottom panel |

- A panel's key shows it and moves the keyboard there; pressed again while the panel shows, it hides it, wherever the keyboard is. It shows the view it last showed.
- `M-h/j/k/l` moves into a panel and back out, to the pane you came from.
- In a view, `j`/`k` move, `RET` opens, `l`/`h` open and close a folder or group and `TAB` does either, `r` looks again, and `t` opens the view's tool among the panes.
- What a view opens, a file or a line, opens in the pane you last worked in.
- Every view is ready in its panel from the start, listed on the switcher along its top: click one to show it. A sidebar's switcher shows each view as an icon; point at it for its name and key. Next and previous tab move between them; closing one hides the panel.
- Drag a panel's edge to resize it. When the window is too small, the right sidebar gives way first, then the left, then the bottom panel; they come back as the window grows.
- A [workspace](workspaces.md) switch points the views at the new project; the panels stay as they are. Each workspace keeps the folders Files has open and its latest search, through a restart too.

### Sidebars

| Command | View |
|---|---|
| `Sidebar: Files` | The project's folders as a tree, each changed file and its folders marked with git's state; what git ignores is hidden until `.` shows it. See [Dir](dir.md) for the full listing |
| `Sidebar: Git` | The branch and the changed files; `s` stages and `u` unstages the file under the cursor ([Git](git.md)) |
| `Sidebar: Outline` | The headings and symbols of the file you work on, nested as they are, each line number at the right; `l` and `h` open and close one holding others |
| `Sidebar: Todo` | The project's TODO comments, by file ([Todo](todo.md)) |
| `Sidebar: Extensions` | Every extension, enabled or not; `RET` enables or disables one ([Extensions](extensions.md#disabling-one)) |
| `Sidebar: Sessions` | The project's managed agents and every open terminal across workspaces, by what each runs or last ran ([Agents](agents.md)) |

- A view sits in one sidebar at a time: Outline starts on the right, the rest on the left. `View: Move View to the Other Sidebar` moves the focused one across.
- An empty sidebar opens with Files on the left and Outline on the right.

### The bottom panel

| Command | View |
|---|---|
| `Bottom Panel: Output` | The builds run, newest first, and the end of the one under the cursor; `l` reads the whole of it there, `h` goes back, and `]` and `[` read the next and previous build ([Compile](compile.md)) |
| `Bottom Panel: Problems` | The errors and warnings the builds, the language servers, and extensions found in the project, by file; the row along its top narrows them to one of those, and `]` and `[` step through it |
| `Bottom Panel: Search` | The latest project search or picker rows saved; a new one replaces it, and `t` keeps it as a saved list |

- Empty, the bottom panel opens with Output.
- A shell has no place here: open one among the panes.

## Buffers

An editor's contents are a buffer, kept apart from the tab showing it.

- Closing an editor's tab buries its buffer instead of dropping it. A build keeps running and a file keeps its edits.
- `Buffer: Switch to` lists every buffer, buried ones too; `Enter` brings one back.
- A Git, Dir, Diff, or Compile tab left behind another tab for 10 minutes is buried on its own, so tools do not pile up in a strip; its key brings it back as it was. A tab on screen, or with unsaved changes, stays. `tabs { bury-after 30 }` changes the minutes, and `0` turns it off.
- `Tab: Bury Hidden Tools` buries every such tab at once, without waiting.
- `C-M-S-q` (`Buffer: Kill`) lets a buffer go, asking first about unsaved edits or running work.
- A file is one buffer however many tabs show it: an edit in one tab shows in the others, and each tab keeps its own cursor.
- Opening a file that a tab in the pane already shows goes to that tab.
- A tab whose file or folder is not on disk (deleted, moved away, or never made) wears a trash can ("Not on disk"): the text editor, Dir, PDF, Image, Hex, and Markdown Preview.

Closing a terminal's tab while a program runs in it (a build, a server, an editor) asks first, and `y` ends the program with the tab. A shell at its prompt just closes. An [agent](agents.md) runs in a mux session of its own, so closing its tab asks nothing: the agent keeps working, and `Buffer: Switch to` or `C-S-t` brings its tab back. A program running when you switch [workspaces](workspaces.md) keeps running too. `Buffer: Kill` ends a terminal, buried or shown, asking first when a program is running. Quitting Winter ends buried programs too, so it asks first, unless `mux-terminals` runs them in mux sessions: those keep running and come back buried. Reloading keeps them running, as it keeps the programs in your tabs. To keep a shell alive after Winter quits, run it in a [mux session](terminal.md#multiplexer).

## The status bar

The status bar runs along the bottom of the window:

- At its left: where the focused terminal's commands run (this machine, an SSH host, or a container), and the mode.
- In the middle: what the focused tab reports, and short messages such as `pushed`. Long work running, such as a `git push`, follows it: what runs, how far it has come, how many more tasks run, then what the program last said (`git push origin main 50% · Writing objects: 50% (1/2)`). Click it, or run `Tasks: Show Running`, to see every task as a card.
- At its right: the agents at work, what extensions show (such as AI quotas and the GTD tasks due), where the cursor is (`12:5  340 lines`, `page 3 / 18`), and the notification bell.

`status-bar { show: false }` hides it, `status-bar { show-mode: false }` hides the mode, and `status-bar { progress-details: false }` leaves out what a running program last said; rest the pointer on the progress to read it. The right side shows every segment that has something to say; when the bar is short of room, the leftmost go first, and `status-bar { priority: [tool, agents] }` names the ones to keep longest.

The AI quotas come from extensions Winter ships: Claude Code, Antigravity, and Z.ai usage, each read the way its own tools read it. Click one to refresh it. Z.ai needs a key: `Z.ai: Set API Key` stores it in the system's secret store. A provider that cannot be reached is hidden.

The `agents` segment sums up the agents in your terminals: a robot's head, then how many work, how many wait with shells still running in the background, and how many wait for you (`2 working · 1 on shells · 1 waiting`); pointing at it names each kind. It shows only while an agent runs; click it to open [Sidebar: Sessions](agents.md#the-sessions-sidebar).

## Notifications

- A confirmation shows in the status bar for three seconds.
- A warning or error shows as a card at the window's top right, under the tabs: six seconds for a warning, eight for an error. Hover to keep it; click it to open the history.
- `notifications { toasts: false }` shows warnings and errors in the status bar instead.

Unread warnings and errors light the bell. Click it, or run `Notifications: Open`, to open the Notifications tab:

| Key | Action |
|---|---|
| `Enter` | Unfold or fold a long message |
| `Tab` / `S-Tab` | Filter to errors, warnings, or the rest |
| `y` | Copy the message |
| `/` | Find a message |
| `C` | Clear all |

`Notifications: Clear` forgets all notices from anywhere.

## Common keys in every editor

- `gg` and `G` (or `M-S-,` and `M-S-.`) go to the top and bottom; `H` `M` `L` and `C-d` `C-u` `C-f` `C-b` work as in Vim.
- `M-S-r` (or `C-r`) reads again what the tab shows: a listing, the status, a file. In the text editor `M-S-r` reverts the file to what is on disk, asking first when you have unsaved edits; there `C-r` is redo. In Compile, `C-r` runs the build again.
- `/` (or `?`) searches with a find box at the pane's top right; `n` and `N` step through matches. A lower-case query matches any case; a capital makes it exact.
- `Help: Keys of This Tab` (`F1 h`) shows the keys of the tab in front, a page at a time: `]` and `[` (or Page Down and Page Up) turn the pages, and `q` or `Esc` closes it.
- A right click opens the editor's own menu, each entry showing its key.

In a listing (Dir, Git, a saved list, the monitors, Notifications), `h` `l` `w` `b` `e` `0` `$` and `f` `t` move a column cursor along the row, and `v` or `V` selects from it, so you can copy part of a listing.

## Questions

An editor asks in a panel in the middle of the window. A question with known answers shows a filtered list: type to narrow it, `Enter` to take one, `Esc` to cancel. In any answer field, `Up` and `Down` bring back earlier answers.

## Closing

Closing a tab, a pane, or the window asks first when a terminal has a program running or an editor has unsaved edits. Press `y` to close; any other key cancels.
