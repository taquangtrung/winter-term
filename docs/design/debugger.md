# Debugger design

This document is the design for Winter's debugger: programs run under a debug adapter over the Debug Adapter Protocol (DAP), with breakpoints in the text editor, a Debug sidebar, and a Debug Console. Decided 2026-12-28. How to use it is in the [guide](../guide/debugger.md).

## Principles

- **One protocol.** Every debugger is reached over DAP. A language is a row in a table of adapters and the options it is told, never a debugger of Winter's own.
- **The editor is where debugging happens.** The program's line, the breakpoints, and the values are shown in the text. The panels hold what does not fit there.
- **The keyboard stays put.** A stop shows the file and the sidebar, and moves the focus out of nothing.
- **Nothing polled.** An adapter, a build, and a search for programs run on threads that wake the window as they answer.
- **Nothing left behind.** An adapter runs in a process group of its own, is told to disconnect, and is ended if it does not. An attached program is let go, never ended.

## Parts

| Where | What it owns |
|---|---|
| `winter-dap` | The adapters, the messages, one program being debugged (`Session`), breakpoints, and what a project has to debug |
| `winter-text` (`debugging.rs`) | The marks in the text: breakpoints, the line stopped at, values at line ends, the card `K` shows |
| `window/debug` | The programs being debugged, and what the user does to them |
| `panels/views/debug.rs`, `debug_console.rs` | The sidebar and the console |

`Session` draws nothing and starts nothing. It is given what the adapter said and returns `Change`s, which the window carries out, so its tests are written as a conversation.

## Decisions

- **Messages framed once.** DAP and the language server protocol frame messages the same way, so `winter-base` has it (`framed`) and both clients use it.
- **Breakpoints belong to the window**, not to a program: they are kept in one file, told to every program, and moved with the text as it is edited. Whether a program can stop at one is that program's to say, and shows as a hollow mark.
- **Values belong to a stop.** DAP's references die when the program goes on, so the tree of variables is read again at each stop. What was open is remembered by name and opened again, and a value that differs is marked.
- **Steps wait for the step before.** A key held down asks for one step at a time. `F11` stays the debugger's while the program runs, so a fast second press never turns into full screen.
- **The adapter's order is respected.** GDB runs a program as soon as it is told of it, so it is told last, after its breakpoints; the others are told first.
- **A jump stays in the file, from the innermost call.** Sent into another function, a native program crashes, so Winter refuses the request itself.
- **js-debug starts more programs.** It asks its client to debug each child process as well. Those are sessions with a parent, and the sidebar lists them under Programs.
- **Full debug information is asked for.** Where a project's `dev` profile leaves it out, Cargo is told to build with it for debugging alone.

## Left out

- **JavaScript over `ssh`.** js-debug is not something a machine has installed. `connect` reaches `node --inspect` through a port forwarded by hand.
- **A value under the mouse.** The text editor cannot yet tell which character the pointer is over. `K` shows the value at the cursor.
- **Going back in time with every debugger.** The commands work where the adapter offers it. GDB 15 does not over DAP, so there it is `record full` and `reverse-next` typed in the Debug Console.
