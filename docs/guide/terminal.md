# Terminal

## Shell integration

Blocks, exit codes, folding, and the working directory come from marks your shell emits. Add one line to your shell's rc file:

```bash
# bash
source /usr/share/winter-term/shell-integration/winter.bash

# zsh
source /usr/share/winter-term/shell-integration/winter.zsh

# fish
source /usr/share/winter-term/shell-integration/winter.fish
```

Without it Winter still works, but the whole session is one block: no per-command blocks, exit codes, or folding.

`terminal-gutter` adds a column beside a terminal showing each command's exit status. `Terminal: Toggle Gutter` turns it on and off.

While a full-screen program (Vim, `htop`, `less`) or an agent such as Claude Code runs in a terminal, a header across its top shows its folder and git branch. Click a folder in it to list it in [Dir](dir.md). `terminal { show-header }` chooses when: `"full-screen-and-agents"` (the default), `"agents-only"`, `"always"`, or `"never"`.

## Floating Terminal

The Floating Terminal (`C-j`, or `Terminal: Toggle Floating Terminal`) is one terminal over the middle of the window, for a command such as `make install` run beside your work without a new tab.

- Each project has its own: `C-j` shows the one for the project of the tab you are in, started at the project's root, so a build left running in one project is there when you come back. An agent's worktree counts as a project of its own; a tab in no project has the window's own.
- A header across its top shows, as tabs, the projects whose Floating Terminal is running, in the order of your tabs, pane by pane, then of workspaces put aside, the one you are in underlined in the accent color. A project's Floating Terminal starts only when you press `C-j` in it, so the header never lists one you have not opened. Click a tab, or press `C-]` and `C-[`, to switch to that project's; switching stops at the ends. Drag a tab to move it; `C-]` and `C-[` follow the new order.
- There is no new Floating Terminal by hand: each project has its one. `C-j` again, its close button, a click outside it, or `Esc` in Normal mode when no full-screen program runs in it, puts it away. Its program keeps running, and the next `C-j` brings back the same terminal.
- It sits in no pane, so it never adds a tab to a strip. Outside any project, it opens in the folder of the tab you were in.
- Keys that arrange panes or tabs (a split, a new tab) put it away and act on the pane under it. `C-S-w` in it only puts it away.
- A picker about the panes, such as the file picker or the tab switcher, puts the Floating Terminal away while it is open; `Esc` brings it back. Skim, the clipboard ring, and the shell history work on the Floating Terminal and open over it.
- While it shows, a command you run starts in its folder: the file picker, project search, Compile, Dir, Git, and the rest work where you are working in it, not in the tab under it.
- `Terminal: Dock Floating Terminal` moves the shown Floating Terminal into the focused pane as a regular tab. `Terminal: Kill Floating Terminal` ends it directly instead of putting it away.
- When its shell exits, it goes; the next `C-j` starts a fresh one.
- `Sessions: Gallery` and `Sidebar: Sessions` list every Floating Terminal you have started under **Floating**, with how its command went; choosing one shows it.
- A reload keeps it running, and showing if it was. Quitting ends it, unless `mux-terminals` is on: then its program runs in a mux session, keeps running after you quit, and is back, put away, when Winter starts again.

## Rich blocks

Programs can print images, SVG, charts, Markdown, HTML, tables, and JSON, which Winter draws inline. Every block also carries plain text, so the same program reads fine under `tmux`, `ssh`, or in CI.

| Content | Drawn as |
|---|---|
| PNG, JPEG, GIF, WebP | The image |
| SVG | The drawing, sharp at any size |
| Vega-Lite | A bar, line, area, or point chart |
| HTML, Markdown | Rich text and tables |
| CSV, JSON | A table, pretty-printed JSON |
| Plain text | The text |

Nothing in a block is run or fetched. The protocol is in [`terminal-block-protocol.md`](../reference/terminal-block-protocol.md), and client libraries are under `clients/`.

## Multiplexer

`winter mux` keeps terminal sessions running after the window closes:

```bash
winter mux serve                         # run the session server
winter mux list                          # list sessions
winter mux new <name>                    # create one
winter mux attach <name>                 # attach to one
winter mux attach --host <host> <name>   # attach to one on another machine, over ssh
winter mux kill <name>                   # end one
```

A session's size follows its smallest attached window.

With `mux-terminals: true` in [`settings.darl`](settings.md) (or Settings, `Keep terminals running`), every new terminal runs as a session of its own, named `term-…`. What runs in it keeps running when Winter quits or crashes, and with `restore-session: true` its tab comes back attached next time. Closing a tab for good ends its session; quitting without `restore-session` ends only the sessions whose shell waits at its prompt, and leaves the rest for `winter mux list`.

`winter mux attach` works from any terminal, not only Winter's: the session runs as it does in a tab, full-screen programs included, and follows the terminal's size. `C-\` detaches and leaves it running. With its input piped, `attach` sends a line at a time instead.
