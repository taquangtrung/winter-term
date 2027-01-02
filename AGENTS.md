# Agent instructions

Rules every agent working in this repository follows. Each section links to its full form in [`docs/internals/conventions.md`](docs/internals/conventions.md); read that section before changing its area.

## Vocabulary

Use these words in code, comments, docs, commit messages, and replies. When someone uses a term loosely, write the right one, and say once which you used if the difference matters. [More](docs/internals/conventions.md#vocabulary-notes).

| Term | Means |
| --- | --- |
| Window | One window on the desktop. Never a pane. |
| Pane | One leaf of the window's split tree: a strip of tabs. A split is the divider, never a pane. |
| Tab | One entry in a pane's strip: a terminal, a page, or an editor. |
| Terminal | A tab running a program on a PTY. |
| Floating Terminal | The window's strip of terminal tabs over the middle of the window, toggled with `C-j`. |
| Floating Editor | A card over the window where text is written for one purpose (a task, a prompt), sent with `C-c C-c`. Holds no buffer. |
| Page | A tab showing Winter's own state (Settings, Notifications, System). One of each per window. |
| Editor | A page whose contents are a buffer. The one that edits files is the **text editor**. |
| Buffer | What a tab shows that outlives the tab: an editor's contents, or a terminal's program and screen. Never a kind of tab. |
| Buried | A buffer whose last tab closed, kept alive out of sight. |
| Shown | Visible on screen: the front tab of a pane in sight, or a shown panel's view. |
| Header | The line across the top of a tab, under its strip: path, column names, summary, controls. **Big** with a title, else **thin**. Never a toolbar. |
| Footer | The area across the bottom of a page, showing the selection's details. |
| Launcher | What a new split pane opens with: a terminal, a file, a directory, or git. |
| Main area | The window's split tree of panes. |
| Panel | A sidebar or the bottom panel: outside the split tree, showing views, not tabs. |
| Sidebar | The panel at the left or right (Files, Git, Outline, Annotations, Todo, Debug, Extensions). |
| Bottom panel | The panel under the main area (Sessions, Output, Problems, Tests, Search, Debug Console). |
| View | What a panel shows: a list or a tile grid drawn by misty. Never a tab. |
| Workspace | A project the window switches to and back from. |
| Picker | A list fed by **sources**, made of **rows** (never "candidates"), each with **actions**. One opening is a **picker session**. |
| Shortcut key | A key or chord that runs a command (`C-S-t`). Always written in full; a bare "key" is one on the keyboard. |
| Key hint | The dialog listing the keys that may follow a half-typed key. Never "which-key". |
| Action menu | The card a tool's key opens on purpose, listing actions and switches. Never "transient". |
| Gallery | A popup of tiles to choose from, over the window. Never a picker. |
| Tile | One item of a gallery or tile grid. Never a row. |
| Tool | A feature with its own guide page (Dir, Git, Compile). Never a kind of tab. |
| Breakpoint | A line or function a debugged program stops at. |
| Agent | A coding agent running in a terminal. A managed one (`Agent: New`) has its own branch, worktree, and mux session. |

A design doc may add terms for its plans; add them here once built.

## Docs

Write every doc short: the user guide, design docs, comments, and this file.

- **Lead with the point.** The first line says what the thing is and how to reach it.
- **One idea per sentence, one sentence per idea.** Cut a clause that does not change what the reader does.
- **Keys and commands go in tables**, a few words a row. Then only the notes that change what people do.
- **Leave out edge cases** unless they would surprise someone, and internals unless the doc is about them.
- **Say it once.** Link to the page that covers a thing instead of repeating it.
- **Cut before adding.** When a page grows, see what can go first.

The user guide lives in [`docs/guide/`](docs/guide/README.md), one page per tool, listed in its README. It says what people do and see; how Winter is built goes in [`architecture.md`](docs/internals/architecture.md). When a change alters a key, a command, or what a page shows, update its guide page in the same change.

## UI rules

- **Tooltips** explain what a reader can't decode (abbreviations, bare numbers, glyphs, color), name the key (`New Tab (C-S-t)`), and never hold the only copy of something. Tested by `misty::testing::unnamed_controls`. [More](docs/internals/conventions.md#tooltips).
- **States** show as a symbol in the state's theme color, never a word, or as a spinner while working, never both; the words go in the tooltip and to screen readers. `App::tab_standing` decides an agent's state for every view. [More](docs/internals/conventions.md#states).
- **Colors** come from `Theme`, never from code; a new one is added to `winter-theme` and set in both `dark.darl` and `light.darl`. Tested by `colors_come_from_the_theme`. [More](docs/internals/conventions.md#colors).
- **Text** has two sizes: full for what is read, made quieter with `Muted`, and `SMALL_TEXT_SCALE` (90%) for labels: section titles, counts, the status bar, tooltips. Titles may be larger. Tested by `text_keeps_to_two_sizes`. [More](docs/internals/conventions.md#text-sizes).
- **Hover** lights every clickable part through `theme.look` and `Frame::draw_look`; only links get the hand cursor. Tested by `misty::testing::unlit_controls`. [More](docs/internals/conventions.md#hover).
- **Selection** dims while its pane or panel lacks the keyboard: draw it in `SelectedRow` and `SelectedBorder`, never the accent, and the unfocused theme does the rest. Tested by `misty::testing::undimmed_selection`. [More](docs/internals/conventions.md#selection).

## Keys

Built-in keys live in `crates/base/winter-model/builtin/keybindings.darl`. [More](docs/internals/conventions.md#keys).

- **Bind in the command's context** with a `when` condition; a key bound everywhere must work everywhere.
- **Over text, plain keys are Vim's.** Winter's own commands there are chords: finish `C-c C-c`, cancel `C-c C-k`, save `C-S-s`.
- **One meaning per key:** `x` / `X` discards (asking first), `y` / `Y` copies, `]` / `[` steps, `n` / `N` repeats a search, `M-S-r` reads again, `j` / `k` always match `Down` / `Up`.
- **A command's id is its title's words:** `Pane: Switch to` is `switch_to_pane`.

## Pages, motions, and search

- **Pages** are scrolling (`page(..).scrolling`) for fixed content or filled (`page(..).filled` over a `lazy_column`) for any list; never count rows that fit. [More](docs/internals/conventions.md#pages).
- **Motions** go through `RowCursor` or `ListView::apply_motion`; the ends and paging reach a page as `Page::navigate`. [More](docs/internals/conventions.md#motions).
- **Search** lives in the tab: the page reports it through `Page::shown_search`, counts once, and ends it on `Esc`. [More](docs/internals/conventions.md#search).

Each has a test helper in `winter_model`'s `test_support`; a page that has the feature calls it.

## Builds

**Build through `make`** (`make check`, `make test`), never bare `cargo` with other flags: each new mix of packages, features, or `--config` makes Cargo keep another full copy of the build. `make test` sweeps copies unused for 3 days (`make sweep`).

## Passive and lazy

Winter does no work nobody can see. [More](docs/internals/conventions.md#passive-and-lazy).

- **Never poll.** React to events (file watches, a job's answer, a key); a thread that hands the window work wakes it.
- **Nothing not shown.** A page or view out of sight sets up no watch, reads nothing, and asks for no tick; it catches up when shown (`Page::on_shown`, required). It holds each watch in a `ShownWatch`, whose `show` says when a read is due.
- **Cheap to make.** A constructor stores what it is given; reading waits until first shown.
- Anything that watches or ticks has a test that its `next_tick` is `None` while idle and while not shown; anything that watches calls `assert_catches_up_when_shown`.
