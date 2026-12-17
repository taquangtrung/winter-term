# Floating Editor design

This document is the design for the Floating Editor: a card over the middle of the window where text is written for one purpose, with the text editor's full keys, and sent with `C-c C-c`. Decided 2026-12-17. Its first uses are a new GTD task, a new calendar event, and a prompt for an agent.

## Problem

Winter asks for text in a picker's field: one line, Emacs keys. That fits a name or a search, not what people write when they capture:

- **A GTD task** has a title, and lines under it: a due date, contexts, checklist steps. The picker takes the title alone.
- **A calendar event** is read from one line (`tomorrow 14:00 Dentist`); its notes have nowhere to go.
- **An agent's prompt** is typed in the agent's own input box, which edits a long, multi-line prompt poorly.

The text editor edits all of these well, but a tab is the wrong place: capture should come and go over the work, as the Floating Terminal does.

## Principles

- **The text editor's keys, all of them.** The card is a text editor on one document: Vim's modes, Insert answering `editor-insert-mode-keys`, the same settings. Nothing is a lesser copy of it.
- **Keys as a commit message has them.** `C-c C-c` (or `C-S-c`, or `ZZ`) sends the text. `C-c C-k` (or `:q`) puts the card away and keeps the text as a draft for next time; `ZQ` or `:q!` throws it away. `Esc` stays Vim's.
- **No buffer.** What the card holds is for one purpose and goes once used. It is never buried and never listed in `Buffer: Switch to`.
- **Nothing lost without asking.** The window has one overlay at a time, so the card cannot ask before it goes; instead, only `ZQ` and `:q!` throw text away. Kept text lives in a draft file per purpose, and the next card for it opens with it.
- **Generic pieces go down the stack.** What any app would want lands in misty or `cherry-misty`, not in Winter.

## Approach

### The document

`winter-text` gains a draft: a `TextEditor` on a file under Winter's state folder (`drafts/<purpose>.md`), so Markdown highlighting and every editor setting apply. Its document binds `C-c C-c` and `C-c C-k` as host commands, as `git_files` binds a commit message's. Each way out closes the editor and says how it ended: sent with its text, kept, or thrown away. Sent or thrown away, the draft file goes; kept, it is written.

### The card

The window shows it as an overlay, `Overlay::FloatingEditor`, holding the `TextEditor` and what the text is for. It is drawn with misty's `floating`: the title in its header, the editor in its body, and a footer naming the keys (`C-c C-c Done`, `C-c C-k Cancel`) with Done and Cancel buttons. Keys go to the editor first; `Esc` reaches the card only when the editor leaves it, and the card ignores it, so it never closes the card.

What misty or `cherry-misty` lacks for this is added there, generically, as found while building: a body that takes the keyboard, a footer of key hints. Each addition gets its own misty commit.

### The extension API

`ask_text` asks for text as `ask_date` asks for a day, on the same picker plumbing:

```rust
pub fn ask_text(
    host: &mut dyn Host,
    title: &str,
    initial: &str,
    done: impl FnOnce(&mut dyn Host, String) + Send + 'static,
)
```

`Host::open_text_editor` carries it, through the WASM host and guest, and the test `Recorder` answers it with the text it is given. The draft's purpose is the extension and the title, so each capture keeps its own draft.

`ask_form` adds fields under the text: each a `Field`, a choice among options or a line of text, labelled. The card draws them in its footer with misty's `select` and `text_field`; `C-TAB` takes the keyboard from the text to them, `Esc` back. What is sent carries each field's value before the text, ended by U+001F, which `ask_form` reads back for the extension.

### The uses

| Command | First line | Lines under it | Then |
|---|---|---|---|
| `Agenda: New GTD Task` (S-F10 in your keys) | The title, with `+project`, `@context` | Written under the task: `due:`, steps | Added to its Project field's place, Inbox first |
| `Agenda: New Calendar Event` | The title, or `tomorrow 14:00 Dentist` | Notes, written under the event and shown in its footer | Added under its Day field's day, at its Time |
| `Agent: Write Prompt` (`C-S-e` in an agent's terminal) | The prompt | The prompt | Pasted into the agent's terminal and sent |

## Order of work

1. The draft document in `winter-text`, the card in the window, and `ask_text`, with GTD's New Task moved onto it.
2. New Calendar Event, with event notes.
3. `Agent: Write Prompt`.

Each is a commit once its tests pass. The guide gets a Floating Editor section in `basics.md`, and `AGENTS.md` the term once built.
