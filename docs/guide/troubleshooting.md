# When Winter misbehaves

What to do when Winter freezes, lags, or crashes, and what to send with an issue. The `Developer:` profiling commands are in the command palette; the `winter` commands run in a terminal, outside Winter if the window is frozen.

## When the window freezes

Winter watches for this itself, with profiling on or off:

- After five seconds without answering, every thread's stack goes to `crash.log`, with the page that was drawing.
- Still frozen after a minute, Winter starts again. Programs in [mux sessions](terminal.md) keep running; those in other terminals end.
- A window that freezes again within ten minutes of such a restart is not restarted again. Close it, then open the page that froze only once it is fixed.

## Profiling

Profiling is off by default. Turn it on to have Winter record what goes wrong, then leave it on until the problem shows again.

| Command | What it does |
|---|---|
| `Developer: Toggle Window Profiling` | Turns profiling on or off for this window. |
| `winter --profile` | Opens a window with profiling on. |

While profiling is on:

- A moment the window took longer than a tenth of a second is kept, with what it was doing and the tab in front.
- Warnings and errors go to `winter.log`.
- The report says how many frames the window drew in the last ten seconds, how long they took, and which tabs' output asked for them. If Winter uses a lot of CPU while you are not typing, write a report then.
- It stays on through `Window: Reload`.

## Looking into a window

These work whether profiling is on or not; the slow moments are there only once it is on.

| Command | What it does |
|---|---|
| `Developer: Show the Window's Stacks` | Opens the recent slow moments and every thread's stack in a tab. |
| `Developer: Write a Profiling Report` | Opens a report to attach to an issue: versions, system, GPU, the programs running in your tabs, stacks, `settings.darl`, and the last lines of the logs. |
| `winter profile stacks` | Prints what `Developer: Show the Window's Stacks` shows. Works on a frozen window. |
| `winter profile report [file]` | Writes the report to a file. Works on a frozen window. |

- The window pauses for a few seconds while its stacks are read.
- Look a report over before you share it: it holds your `settings.darl` whole.
- Stacks need `gdb` installed. Without it everything else is still there.

## Where Winter writes

All of these are in Winter's state directory, `~/.local/state/winter-term` on Linux.

| File | Holds |
|---|---|
| `crash.log` | Every crash and error Winter recovered from, and while profiling is on, each freeze with stacks. |
| `winter.log` | While profiling is on, warnings and errors with the time each was said. The one before it is kept as `winter.log.old`. |
| `windows/` | The layout of each open window, for the next start to restore after a crash (with `restore-session`). |
| `recovery/` | Copies of unsaved edits, readable by you alone. One goes when its edits are saved or discarded; one left by a crash is kept for 30 days. |
| `reports/` | What the `Developer:` profiling commands wrote. |
