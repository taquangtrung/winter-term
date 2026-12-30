# Agents

Winter runs coding agents (Claude Code, Codex, Gemini, or any command-line agent) in its terminals. `Agent: New` gives each agent its own branch and folder, so several can work at once, and it keeps running when you close its tab or quit Winter.

| Command | Action |
|---|---|
| `Agent: New` | Start an agent in this repository |
| `Session: Switch to` (`C-S-a`) | A [picker](pickers.md) of every agent, terminal, background mux session, and tmux session |
| `Agent: Switch to` | A picker of the agents alone, those waiting for you first |
| `Agent: Write Prompt` (`C-S-e` in its terminal) | Write a prompt in the [Floating Editor](basics.md#the-floating-editor); `C-c C-c` pastes it and presses `Enter` |
| `Agent: Comment on Selection` (`C-S-e` in Git, Diff, or a file) | [Write to an agent about these lines](#commenting-on-an-agents-work) |
| `Sessions: Gallery` (`C-M-a`) | Every agent and terminal, background mux sessions and [tmux sessions](terminal.md#tmux-sessions) included, as tiles |
| `Agent: Show All` | The [Agents page](#the-agents-page) |
| `Agent: Review` | Show the agent's work against its starting branch |
| `Agent: Merge` | Put the agent's work on its starting branch, then remove it |
| `Agent: Discard` | Remove the agent and its work |
| `Agent: Stop` / `Stop All` | End the agent, or all, keeping their folders |
| `Agent: Install Hooks` | Let Claude Code and Codex report how they stand ([below](#how-an-agent-stands)) |
| `Agent: Manage` | Move an agent you started by hand onto its own branch |
| `Sidebar: Sessions` | The [Sessions sidebar](#the-sessions-sidebar) |
| `Bottom Panel: Sessions` | The [Sessions view](#the-sessions-view) |

`Review`, `Merge`, `Discard`, and `Stop` act on the agent in the current tab, or its row in `Session: Switch to` or `Agent: Switch to`. In a gallery, type to filter, move with the arrows or `M-h/j/k/l`, and press `Enter` to show one.

## Starting an agent

`Agent: New` asks which agent to run, then makes a branch from yours (`agent/claude-1`), checks it out in a folder beside the repository (`myapp.worktrees/agent/claude-1`), and starts the agent there. Your checkout is untouched until you merge.

The new folder has only what git tracks, so ignored files such as `.env` or build output are missing and the first build starts from scratch.

`Agent: Manage` does the same for an agent you started by typing `claude` in a terminal. It waits until the agent is idle, restarts it in the new folder, and leaves your uncommitted edits in your checkout. Claude Code starts a fresh conversation there.

## Coming back to an agent

Each agent runs in a [mux session](terminal.md) named after its branch. Closing its tab or quitting Winter leaves it running; after a reboot the mux server restarts it with its resume line.

`Agent: Switch to` shows every agent: its name, project, what it is doing, and folder. Type to filter. `Enter` shows a running agent, or restarts a stopped one with its last conversation.

If the running mux server is from another Winter version, Winter asks to restart it. That ends every session, then reopens your repository's agents.

## Commenting on an agent's work

In Git, `Agent: Review`, [Diff](diff.md), or the text editor, select lines with `v` or `V` and press `C-S-e`. Write your note in the [Floating Editor](basics.md#the-floating-editor), and `C-c C-c` sends it to the agent with the file, the line numbers, and the lines.

- With nothing selected, it is about the line under the cursor, the whole hunk from its header, or the file from its name. In Diff it is about the current region.
- With several agents running, the card's Agent field chooses one. It starts on the agent working in the file's folder.
- It is on the right-click menu too, as `Comment to an Agent…`.

## How an agent stands

| On its tab | Meaning |
|---|---|
| A warning-colored symbol | Waiting for your answer: permission, a question, a plan, or input. Point at it to see which |
| A spinner | Working |
| A teal or gray spinner and counts | Waiting on work it left running: subagents (teal) or shells (gray). Point at it to list them |
| An accent dot | Finished while out of sight, and you have not looked yet |

Without hooks, Winter guesses from the terminal: a spinner in the title or on screen means working.

Winter knows an agent runs from the terminal's processes, with or without hooks. Once the agent exits, even by crashing, its tab is a plain terminal again.

Hooks are more accurate. Run `Agent: Install Hooks` once (or `winter agent install-hooks`), then restart running agents. It adds them to Claude Code's and Codex's settings and keeps your own hooks. Run it again after updating Winter, to add any new ones. Any agent can report itself with `winter agent report working`, `waiting`, `stopped`, or `asking permission|question|plan|input`; outside Winter the command does nothing. To add Claude Code's by hand, in `~/.claude/settings.json`:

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
    "Notification": [
      { "matcher": "permission_prompt", "hooks": [{ "type": "command", "command": "winter agent report asking permission" }] }
    ],
    "PostToolUse": [{ "hooks": [{ "type": "command", "command": "winter agent report working" }] }],
    "PostToolUseFailure": [{ "hooks": [{ "type": "command", "command": "winter agent report working" }] }],
    "PermissionDenied": [{ "hooks": [{ "type": "command", "command": "winter agent report working" }] }],
    "Interrupt": [{ "hooks": [{ "type": "command", "command": "winter agent report waiting" }] }],
    "ElicitationResult": [{ "hooks": [{ "type": "command", "command": "winter agent report working" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "winter agent report waiting" }] }],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": "winter agent report stopped" }] }],
    "SessionStart": [{ "matcher": "startup|resume|clear", "hooks": [{ "type": "command", "command": "winter agent report waiting" }] }]
  }
}
```

For Codex, in `~/.codex/config.toml`: `notify = ["winter", "agent", "report", "waiting"]`. Codex reports only when its turn ends, so it never shows as asking.

## Landing an agent's work

- `Agent: Review` shows everything the agent changed, uncommitted work included.
- `Agent: Merge` replays the agent's commits onto your branch inside the agent's folder, so conflicts never reach your checkout, then removes the agent. It refuses while the agent has uncommitted changes.
- `Agent: Discard` removes the agent's folder, branch, and session, asking first if that loses work.

Both ask first if the agent is still working.

## The Sessions sidebar

`Sidebar: Sessions` lists sessions in five sections: **Agents**, **Terminals**, **Floating** ([Floating Terminal](terminal.md#floating-terminal) tabs), **Background** (mux sessions no tab shows), and **tmux** ([tmux sessions](terminal.md#tmux-sessions) no tab shows). Each card shows its number, name, project, folder, and a symbol for how it stands, in tab order. The card selected follows the tab you work in, until you move to the sidebar. A managed agent's card also shows what it is doing and its starting branch.

| Shortcut key | Action |
|---|---|
| `Enter` / click | Show its tab (a stopped agent takes a double click, since it restarts) |
| `1`–`9` / `0` | Select that card, or the last |
| `d` / `m` / `x` / `s` | Review, merge, discard, or stop it |

On a Background or tmux card, `Enter` attaches it in a tab. `x` ends a Background session; Winter never ends a tmux one.

## The Sessions view

`Bottom Panel: Sessions` shows agents and terminals as cards, to watch them while you work: **Agents** first, then **Terminals**, in tab order, with the Floating Terminal's tabs after them in the same row under **Floating**, and [tmux sessions](terminal.md#tmux-sessions) no tab shows last, under **tmux**. Each card shows its name and project, its `pane:tab`, its state (a spinner while it works), and what it is doing; point at one for its folder. The card selected follows the tab you work in, until you move to the view.

| Shortcut key | Action |
|---|---|
| `h` / `j` / `k` / `l` | Move (the arrows too) |
| `C-f` / `C-b` | The next or previous tile, on across rows |
| `g g` / `G` | First or last |
| `Enter`, or a click | Show its terminal, or attach the tmux session |
| `M-S-r` | Look again |

## The Agents page

`Agent: Show All` lists the repository's agents, one row each: branch, state, which agent, what it is doing, starting branch, and what it changed (`2 commits, 5 files`). It updates while shown.

| Shortcut key | Action |
|---|---|
| `Enter` | Show the agent, or restart a stopped one |
| `d` | Review its work |
| `m` / `x` / `s` | Merge, discard, or stop it |
| `y` / `Y` | Copy its branch, or its folder |
| `M-S-r` | Look again |

## Settings

Agents keep running when Winter quits; set `stop-on-quit = true` in the `agents` block to end them.

The `agents` block of `settings.darl` lists the agents offered, each with its start line and, optionally, its resume line:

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

Claude Code, Codex, Gemini, Antigravity, GitHub Copilot, Kiro, opencode, pi, and Summer are built in. An entry with the same name changes one; a new name adds one. `worktrees = "../{repo}.worktrees"` sets where agent folders go.
