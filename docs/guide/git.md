# Git

Git (`C-S-g`, or `Git: Status`) shows the repository the pane is in as foldable sections: the changes, the stashes, what the upstream has that you do not, and the recent commits. It refreshes itself when the repository changes. It opens next to the tab you are on; `open { git "beside" }` puts it in another pane instead (see [Where tools open](settings.md#where-tools-open)).

`Sidebar: Git` keeps the branch and the changed files in a sidebar, where `s` stages and `u` unstages a file; `t` there opens this page (see [Sidebars](basics.md#sidebars)).

## Shortcut keys

| Shortcut key | Action |
|---|---|
| `j` `k` / `]` `[` | Move, next or previous entry |
| `g` then a letter | Jump: `s` staged, `u` unstaged, `n` untracked, `z` stashes, `c` commits |
| `Tab` / `S-Tab` | Fold the section or file, show or hide every diff |
| `Enter` | Open the file (at the hunk's line), or read a commit or stash |
| `C-o` | Open the file in `$EDITOR` |
| `M-S-r` / `C-r` / `g r` | Read the status, or the output showing, again |
| `s` / `S` | Stage, stage everything |
| `u` / `U` | Unstage, unstage everything |
| `x` | Discard (asks first); on a stash, drop it |
| `a` / `-` | Apply, reverse the hunk |
| `.` | What can be done with the file |
| `=` | Compare the file with the last commit in [Diff](diff.md) |
| `y` | Copy: `s` the hash or path, `y` the line, `r` the branches and tags |
| `C-S-c` | Commit what is staged, or copy the text selected with the mouse |
| `C-S-s` | Stage every changed and untracked file listed |
| `C-S-M-f` | Pull with rebase, no questions |
| `+` | Show more commits, or on the last row of a long section, more files |
| `C-S-e` | [Comment on the lines to an agent](agents.md#commenting-on-an-agents-work) |
| `!` | Run any git command |
| `M-b` | Blame the file |
| `C-g` | Stop the running git command |

The status bar shows where the cursor is: `File 2/5` for the second of a section's five files, or `Line 128` on a diff or blame line, its line in the file.

`s`, `u`, and `x` act on what is under the cursor: a section, a file, a hunk, or the lines of a `v`/`V` selection.

## Menus

These shortcut keys open a menu; the next key picks from it, and a card shows the choices.

| Shortcut key | Menu |
|---|---|
| `P` or `p` | Push |
| `F` | Pull |
| `f` | Fetch |
| `b` | Branch: checkout, create, delete here or on its remote (`r`), rename, spin off |
| `c` | Commit: commit, amend, reword, fixup, squash |
| `d` | Diff: working tree, staged, a revision, a range, a branch, a commit |
| `m` | Merge |
| `r` | Rebase, including interactive from the commit under the cursor |
| `t` | Tag |
| `Z` | Stash |
| `A` | Cherry-pick |
| `B` | Bisect |
| `M` | Remotes |
| `O` | Reset, offering the commit under the cursor (never for a hard reset) |
| `_` | Revert |
| `%` | Worktrees |
| `'` | Submodules |
| `i` | Ignore this path or extension |
| `C-l` | Log: this branch, another, every branch, this file, or a search |

In a menu, `-` then a letter turns on a switch such as `--force-with-lease`. In the rebase menu, `-a` makes you the author of every commit it replays, and `-r` keeps merges in an interactive rebase's plan. Without `-r`, git leaves merges out and replays what they merged one commit at a time, so a conflict the merge settled can come back; a rebase that fails that way says so. To squash a branch with merges into one commit, skip the rebase: `O` `s` on the commit it started from, then commit.

In every menu, `x` throws away, as it does outside one: it deletes a branch or tag, drops a stash, removes a remote or worktree, or aborts a merge, rebase, cherry-pick, revert, or bisect. `X` deletes a branch even when it is not merged.

`Git: Quick Push` pushes the branch, no questions. It has no shortcut key; bind `quick_push` with `context = git` to give it one.

A commit, log, blame, or diff opens in a Git tab of its own. In it, `Enter` on a commit reads it, `y` copies the hash, and `q` goes back.

While a merge, rebase, cherry-pick, revert, or bisect is under way, a `State:` line says how far it has come and which shortcut keys finish it.

## Commit messages

In a Winter pane, `git commit` opens its message in the text editor, ready to type, with the staged diff in the next tab.

| Shortcut key | Action |
|---|---|
| `C-c C-c`, `C-S-c`, or `ZZ` | Commit |
| `C-c C-k` | Abort the commit, once you say yes |
| `ZQ` or `:q!` | Abort the commit at once |
| `C-M-p` / `C-M-n` | An earlier message from the history, back again |

An interactive rebase's plan opens the same way. In Normal mode, `p` `r` `e` `s` `f` `d` set the line's action (pick, reword, edit, squash, fixup, drop), `C-c j` and `C-c k` move the line, and `C-c C-c` or `ZZ` finishes. `C-c C-k` aborts the rebase once you say yes; closing the plan any other way (`C-S-q`, `ZQ`) aborts it at once.
