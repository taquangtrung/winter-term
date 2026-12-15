# Agents

Winter runs AI coding agents (Claude Code, Codex, Gemini, or any other command-line agent) in its own terminals. An agent started with `Agent: New` gets a branch and a checkout of its own, so several can work at once without touching each other's files, and it keeps running when you close its tab or quit Winter.

| Command | Action |
|---|---|
| `Agent: New` | Start an agent in the repository you are in |
| `Agent: List` (`C-M-a`) | Every agent, the ones waiting for you first; `Enter` shows one |
| `Agent: Gallery` | Every agent as a tile over the window: how it stands, its project, what it is doing, and its folder; type to filter, arrows/`Tab`/`C-n`/`C-p`/`M-hjkl` move, `C-f`/`C-b` move the caret and then the tiles, `Enter` shows one, `Esc` closes |
| `Sessions: Gallery` (`C-S-a`) | Every agent and terminal session (including background mux sessions) as a tile over the window, each named with its project; type to filter, arrows/`Tab`/`C-n`/`C-p`/`M-hjkl` move, `C-f`/`C-b` move the caret and then the tiles, `Enter` shows or attaches one, `Esc` closes |
| `Agent: Show All` | Open the [Agents page](#the-agents-page): every agent of the repository, with keys to act on each |
| `Agent: Review` | Show the agent's work against the branch it started from |
| `Agent: Merge` | Put the agent's work on the branch it started from, then remove the agent |
| `Agent: Discard` | Remove the agent and its work |
| `Agent: Stop` | End the agent, keeping its folder to open again |
| `Agent: Stop All` | End every agent, keeping their folders |
| `Agent: Install Hooks` | Let Claude Code and Codex say how they stand ([below](#seeing-how-an-agent-stands)) |
| `Agent: Manage` | Move an agent you started by hand onto a branch of its own |
| `Sidebar: Sessions` | Keep the project's agents and open terminals in view, with how each stands |
| `Bottom Panel: Sessions` | Watch the agents and terminals work, as tiles across the bottom panel ([below](#the-sessions-view-in-the-bottom-panel)) |

`Review`, `Merge`, `Discard`, and `Stop` act on the agent in the tab you are in, or on its row in `Agent: List`.

## Starting an agent

`Agent: New` asks which agent to run, then:

- Makes a branch for it from the branch you are on, named after the agent and a number: `agent/claude-1`.
- Checks that branch out in a folder beside the repository: `myapp.worktrees/agent/claude-1` next to `myapp`.
- Opens a terminal there and starts the agent in it.

The agent works only in its own folder, so your checkout stays as it was. Its work reaches your branch only when you merge it, with git as usual.

## Moving an agent you started by hand

An agent you started yourself, by typing `claude` in a terminal, runs in your checkout. `Agent: Manage`, in its tab, gives it a branch and a folder of its own, as `Agent: New` would:

- It makes the branch and folder first, so if that fails, the agent keeps running where it was.
- It ends the agent, which leaves your terminal at its shell, and starts it again in the new folder with its resume line.
- Edits you have not committed stay in your checkout.
- An agent at work is left alone: move it once it waits for you.

Claude Code keeps its conversations by folder, so after the move it starts a fresh conversation.

## Coming back to an agent

The agent runs in a [mux session](terminal.md), named after its branch (`agent-claude-1`). Closing its tab buries it, and it goes on working; quitting Winter leaves it running too.

`Agent: List` (`C-M-a`) shows every agent, the repository's and those started by hand in a terminal, each with its icon: first those waiting for you that you have not seen yet, then the others waiting, then those working, running, and stopped. Each row shows, in columns that line up, the agent's name, the project it works in, what it is doing, and its folder; a working agent's row has a spinner at its right end. Typing filters by any of them, and the last row starts a new agent. `Enter` on a running one shows its terminal. On a stopped one, it opens a terminal in the agent's folder again and starts the agent with its resume line, so its last conversation comes back.

After a restart of your computer, the mux server starts the agents again by itself, each with its resume line, as soon as it starts. A task cut off mid-way does not carry on by itself.

If no mux server is running, Winter starts one. If the one running is from another version of Winter, after an upgrade say, Winter cannot use it and asks whether to restart it. Restarting ends every mux session, an agent at work included, then opens the agents of your repository again with their resume lines.

## Seeing how an agent stands

An agent's tab says how it stands:

| Tab | Meaning |
|---|---|
| A symbol in the warning color | Stopped until you answer it: a shield asks for permission, a question mark asks a question, a checklist wants its plan approved, a pencil asks for input. It stays while you look, and pointing at the tab says which |
| A spinner | Working on a request |
| A teal or gray spinner, then a teal and a blue number | Waiting, with work it left running in the background: the spinner is teal while subagents work for it, gray while only its shells run; the teal number counts Claude Code's subagents, the blue one its shells (Linux and macOS); a count of none is left out, and pointing at the tab names them all |
| A dot in the accent color | Finished its turn out of sight, and you have not looked since; while shells or subagents it left are still running, their spinner shows instead, and the dot comes once they end |

An agent starts waiting out of sight when its tab is behind another tab, buried, or Winter is in the background. The dot goes once the tab is in front with Winter focused, so an idle agent you have seen shows nothing.

Without hooks, Winter tells from the agent's terminal: a spinner in its title or on its screen, as Claude Code, Antigravity, and pi draw while they work, means working, and anything else waiting. An agent that shows neither reads as waiting all the time.

The agent says how it stands best itself, through its hooks. Any agent can, with the same command: `winter agent report working`, `waiting` (its turn is done), `stopped`, or `asking` and what it asks: `permission`, `question`, `plan`, or `input` (a question when it says none). Run `Agent: Install Hooks`, or `winter agent install-hooks` in a terminal, once: it adds them to Claude Code's and Codex's settings, for those you have run, keeps the hooks you have there, and takes out the ones an earlier Winter added that now say the wrong thing. Restart an agent already running for it to take them up. To add them by hand instead, for Claude Code, in `~/.claude/settings.json`:

```json
{
  "hooks": {
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "winter agent report working" }] }],
    "PermissionRequest": [{ "hooks": [{ "type": "command", "command": "winter agent report asking permission" }] }],
    "PreToolUse": [
      { "matcher": "AskUserQuestion", "hooks": [{ "type": "command", "command": "winter agent report asking question" }] },
      { "matcher": "ExitPlanMode", "hooks": [{ "type": "command", "command": "winter agent report asking plan" }] }
    ],
    "Elicitation": [{ "hooks": [{ "type": "command", "command": "winter agent report asking input" }] }],
    "PostToolUse": [{ "hooks": [{ "type": "command", "command": "winter agent report working" }] }],
    "ElicitationResult": [{ "hooks": [{ "type": "command", "command": "winter agent report working" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "winter agent report waiting" }] }],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": "winter agent report stopped" }] }],
    "SessionStart": [{ "matcher": "startup|resume|clear", "hooks": [{ "type": "command", "command": "winter agent report waiting" }] }]
  }
}
```

For Codex, in `~/.codex/config.toml`: `notify = ["winter", "agent", "report", "waiting"]`. Codex says only when its turn is done, so it never shows as asking.

Asking needs a Winter from after this change, and in an agent's mux session, its mux server too: an older one drops the report, and the agent shows as working until its turn ends.

This works for an agent in any of Winter's terminals, one `Agent: New` started included, and for a Claude Code session its own background daemon runs while the terminal shows it through a client: its report goes to the mux server, which keeps it, so a window that opens the agent later still shows how it stands. Outside Winter the command does nothing, so the hooks can stay. Once an agent has reported, a bell or a desktop notification it prints also marks it waiting, unless it is asking, which says more.

## Landing an agent's work

- `Agent: Review` opens what the agent changed since its branch left yours, what it has not committed included.
- `Agent: Merge` first replays the agent's commits on top of your branch, in the agent's own folder, so a conflict stops there, for you or the agent to sort out, and never in your checkout. Then it moves your branch to them and removes the agent's folder, branch, and session. It asks first if your checkout has changes of its own, and refuses while the agent has changes it has not committed.
- `Agent: Discard` removes the agent's folder, branch, and session, after asking when they hold work on no other branch.

Both ask first if the agent is still working.

## The Sessions sidebar

`Sidebar: Sessions` groups sessions into four sections: **Agents** (managed agents and agents you started by hand in a terminal), **Terminals** (ordinary open terminals, including those in parked workspaces), **Floating** (the [Floating Terminals](terminal.md#floating-terminal) you have started; choosing one shows it over the window), and **Background** ([mux sessions](terminal.md#multiplexer) no tab shows, such as one left running after a quit; choosing one attaches it in a tab, and `x` ends it after asking). Agents and terminals each have an icon for how they stand: working, waiting on work it left running (an orange spinner, as its tab shows), running, or stopped (pointing at the icon says which). The tab, this sidebar, `Sessions: Gallery`, and the status bar always agree. An agent waiting for you gets a dot, as its tab does, until you look at its tab. An agent is found even when it runs under other programs, as `make dev` runs one under `make` and `cargo`, on Linux, macOS, and Windows; a running terminal's spinner means only that a program runs in it. Each card starts with its number (`1:`), the key that picks it, then shows its name and the git project it works in. Under its name is the folder it works in, shortened from the left a folder at a time when the sidebar is narrow (`~/W/apps/winter-term`, then `~/W/a/winter-term`); pointing at the row shows it in full. The cards go in the order of their tabs, pane by pane. An agent waiting for you that keeps shells running in the background says how many under its folder, and Claude Code says how many subagents it runs in the background; pointing at either line lists them.

A managed agent's card also says what it is doing, as its terminal's title says, and the branch it started from. Click a card, or press `Enter`, to show its tab. A stopped agent takes a double click, since showing it starts it again.

| Key | Action |
|---|---|
| `Enter` | Show the agent's terminal, or open a stopped one again |
| `1`–`9` / `0` | Select the card of that number, or the last |
| `r` | Review its work |
| `m` | Merge it |
| `x` | Discard it |
| `s` | Stop it |

## The Sessions view in the bottom panel

`Bottom Panel: Sessions` shows the agents and the terminals as icons across the bottom panel, as a file manager shows files, to watch them work while you do something else. Two groups sit side by side, **Agents** on the left and **Terminals** on the right, each in the order of their tabs, pane by pane; one with no tab in a pane, such as a Floating Terminal's, comes after the rest. Each shows its agent's or program's icon, how it stands as a symbol on the icon's corner, a spinner while it works, and under it its name and its pane and tab (`1:2`). Rest the pointer on one to see what it is doing, its project, and its folder. Drag the panel's top edge up to see more rows.

| Key | Action |
|---|---|
| `h` / `j` / `k` / `l` | Move over a group's tiles (the arrows too) |
| `g g` / `G` | First and last tile of the group |
| `Tab` | The other group |
| `Enter` | Show the tile's terminal |

## The Agents page

`Agent: Show All` opens a page listing every agent of the repository, running or stopped, one row each: its branch, how it stands, which agent it is, and under it what it is doing, the branch it started from, and what it did since: its commits and the files it changed, what it has not committed included (`2 commits, 5 files`). The footer shows the selected agent's folder and mux session. Double click a row to show its agent.

| Key | Action |
|---|---|
| `Enter` | Show the agent's terminal, or open a stopped one again |
| `d` | Review its work |
| `m` | Merge it |
| `x` | Discard it |
| `s` | Stop it |
| `y` / `Y` | Copy its branch, or its folder |
| `r` | Look again |

The page keeps up by itself while it is shown: an agent started, ended, or changing how it stands shows at once.

## When Winter quits

Agents keep running when Winter quits, and a notification says how many. Set `stop-on-quit = true` in the `agents` block to end them instead. A session left after its folder was removed outside Winter shows in `Agent: List`, where `Enter` ends it.

## Which agents are offered

The `agents` block of `settings.darl` lists them. Each entry gives the line typed to start the agent and, if it has one, the line that opens its last conversation again:

```text
agents {
  agent.claude {
    command = "claude"
    resume = "claude --continue"
  }
  agent.aider {
    command = "aider --no-auto-commits"
  }
}
```

Claude Code, Codex, Gemini, Antigravity, GitHub Copilot, Kiro, opencode, pi, and Summer are built in; an entry with the same name changes one, and a new name adds an agent. `worktrees = "../{repo}.worktrees"` in the same block says where the agents' folders go, relative to the repository, `{repo}` standing for its folder's name.

A new folder holds only what git tracks: files git ignores, such as `.env`, installed packages, or build output, are not in it, so the first build there starts from nothing.
