# When Winter misbehaves

What to do when Winter freezes, lags, or crashes, and what to send with an issue. The `Developer:` profiling commands are in the command palette; the `winter` commands run in a terminal, outside Winter if the window is frozen.

## When the window freezes

Winter watches for this itself, with profiling on or off:

- After five seconds without answering, every thread's stack goes to `crash.log`, with the page that was drawing.
- Still frozen after a minute, Winter starts again. Programs in [mux sessions](terminal.md) keep running; those in other terminals end.
- A window that freezes again within ten minutes of such a restart is not restarted again. Close it, then open the page that froze only once it is fixed.

## When the window feels slow

Winter always keeps count of where its time goes. Every ten minutes in which it was busy, and at each `Window: Reload`, it adds an entry to `time.log`, so a slow window can be looked into after a reload cured it.

```text
2026-12-28 09:29, 10.0 min: 21.0% busy (14.2% on a processor), 2627 turns, 23 over 16 ms, longest 81 ms; 9 tabs, 8 terminals, 1 buffers, 105 MB
   15.8%    94.80 s     1720 times,    55.0 ms at most  hand the frame to the GPU
    1.1%     6.60 s     2627 times,     5.9 ms at most  read the terminals
```

- **Busy** is the share of the time the window worked. Much of it off a processor means the machine is overloaded, not Winter.
- The lines under it are what took the longest, the longest first.
- `Developer: Write a Profiling Report` shows the time since the last entry too.

## Profiling

Profiling is off by default. Turn it on to have Winter record what goes wrong, then leave it on until the problem shows again.

| Command | What it does |
|---|---|
| `Developer: Toggle Window Profiling` | Turns profiling on or off for this window. |
| `winter --profile` | Opens a window with profiling on. |

While profiling is on:

- Warnings and errors go to `winter.log`.
- The report says how many frames the window drew in the last ten seconds, how long they took, and which tabs' output asked for them. If Winter uses a lot of CPU while you are not typing, write a report then.
- It stays on through `Window: Reload`.

## Looking into a window

These work whether profiling is on or not. The slow moments are those the window took longer than a tenth of a second, with what it was doing and the tab in front.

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
| `crash.log` | Every crash and error Winter recovered from, and each freeze with stacks. |
| `time.log` | Where the window's time went, an entry for every ten minutes it was busy in. The one before it is kept as `time.log.old`. |
| `winter.log` | While profiling is on, warnings and errors with the time each was said. The one before it is kept as `winter.log.old`. |
| `windows/` | The layout of each open window, for the next start to restore after a crash (with `restore-session`). |
| `recovery/` | Copies of unsaved edits, readable by you alone. One goes when its edits are saved or discarded; one left by a crash is kept for 30 days. |
| `reports/` | What the `Developer:` profiling commands wrote. |
