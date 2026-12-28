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

The pointer over a link, printed or OSC 8, underlines all of it in the cursor color, in full-screen programs too. `C-click` opens it.

## Floating Terminal

The Floating Terminal (`C-j`, or `Terminal: Toggle Floating Terminal`) is a strip of terminal tabs over the middle of the window, for commands such as `make install` run beside your work without a tab in a pane.

| Shortcut key | What it does |
| --- | --- |
| `C-j` | Show it, or put it away; the first time, start a terminal in it |
| `C-S-n` | Add a tab, after the one in front |
| `C-S-w` | Close the tab in front |
| `C-]` / `C-[` | The next or previous tab, stopping at the ends |
| `C-1` … `C-9` | The tab of that number |
| `C-M-j` | In a pane's terminal, move it onto the strip; on the strip, dock the tab in front into the focused pane |

- Its tabs belong to the window, not to a project. A new tab starts in the folder of the tab in the pane under it.
- Each tab shows its number before its name, as a pane's tabs do.
- The strip's `+` adds a tab, and a tab's close button closes it. Drag a tab to move it; its number, `C-]`, and `C-[` follow the new order.
- Closing a tab with a program running asks first, as in a pane. Closing the last tab puts the Floating Terminal away.
- `C-j` again, its close button, a click outside it, or `Esc` in Normal mode when no full-screen program runs in it, puts it away. Its programs keep running, and the next `C-j` brings back the tab that was in front.
- It sits in no pane, so it never adds a tab to a pane's strip. Shortcut keys that arrange panes, their tabs, or the panels (a split, a zoom, a sidebar) put it away and act on the window under it. A build's Output shows under it without putting it away.
- A picker about the panes, such as the file picker or the tab switcher, puts the Floating Terminal away while it is open; `Esc` brings it back. Skim, the clipboard history, and the shell history work on the tab in front and open over it.
- While it shows, a command you run starts in the folder of its tab in front: the file picker, project search, Compile, Dir, Git, and the rest work where you are working in it, not in the tab under it.
- `C-M-j` runs `Terminal: Move to Floating Terminal` or `Terminal: Dock Floating Terminal`; it never moves the window's last tab. `Terminal: Kill Floating Terminal` ends the tab in front.
- When a tab's shell exits, the tab goes.
- `Sessions: Gallery` and `Sidebar: Sessions` list every Floating Terminal tab under **Floating**, with how its command went; choosing one shows it.
- A reload keeps them running, in their order, the one in front showing again if it was. Quitting ends them, unless `mux-terminals` is on: then their programs run in mux sessions, keep running after you quit, and are back, put away, when Winter starts again.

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

With `mux-terminals: true` in [`settings.darl`](settings.md) (or Settings, `Keep terminals running`), every new terminal runs as a session of its own, named `term-…`. What runs in it keeps running when Winter quits or crashes, and with `restore-session: true` its tab comes back attached next time. After a reboot the tabs come back with fresh shells. Closing a tab for good ends its session; quitting without `restore-session` ends only the sessions whose shell waits at its prompt, and leaves the rest for `winter mux list`.

`winter mux attach` works from any terminal, not only Winter's: the session runs as it does in a tab, full-screen programs included, and follows the terminal's size. `C-\` detaches and leaves it running. With its input piped, `attach` sends a line at a time instead.

## tmux sessions

`Session: Switch to` (`C-M-a`), `Sessions: Gallery` (`C-S-a`), `Sidebar: Sessions`, and `Bottom Panel: Sessions` list tmux sessions under **tmux**: this machine's, and those on every host a terminal is logged in to with `ssh`. Remote ones appear as each host answers. `Enter` attaches one in a new tab, and closing that tab detaches it.

- The host needs only tmux, not Winter.
- Winter logs in a second time, the way your `ssh` did, and never asks for a password: use a key, or [share the login](#sharing-ssh-logins). In the gallery, a host it cannot ask shows a tile saying why, and `Enter` there shows its terminal.
- The gallery asks every host as it opens. `Session: Switch to` lists the hosts that have answered, and asks the rest for the next time it opens. The sidebar and the bottom panel ask only hosts that have not answered, as they are shown: after logging in to one while they show, press `M-S-r` to ask them all again.
- Only the first host counts: Winter cannot see an `ssh` you run inside another. `ssh -J` works.
- Finding `ssh` in a terminal works on Linux only.
- Inside the tab it is plain tmux: its windows and older output are reached with tmux's own keys.

### Sharing SSH logins

With `share-ssh-connections = true` in [`settings.darl`](settings.md) (or Settings, `Share SSH connections`), Winter reuses the login of an `ssh` you type in a terminal, so a host you gave a password lists its tmux sessions too. It is off by default.

- It needs the [shell integration](#shell-integration), and works in terminals opened after you turn it on.
- A login stays open for 10 minutes after its last use, even once you log out. Any program running as you can use it meanwhile.
- It takes the place of `ControlMaster` and `ControlPath` in your `~/.ssh/config`. If those already share your logins, leave this off.
- It covers `ssh` typed at the prompt, not one a script or `git` runs. An `ssh` function of your own is left alone.
- Windows' `ssh` cannot share logins.
