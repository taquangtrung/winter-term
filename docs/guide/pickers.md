# Pickers

Every list Winter offers is a picker: the command palette, the file finders, project search, PDF text search, Quick Open, the buffer list, Skim, the outline, and every question with a list of answers. A picker opens at once and fills as rows arrive.

## Typing a query

The query is words separated by spaces, matched in any order: `pick rs` finds `src/picker/mod.rs`.

- A word matches anywhere, in any case.
- `/like this/` is a regular expression.
- `!test` leaves out rows holding `test`.
- `"fn main"` matches the text exactly, spaces included.

## Shortcut keys

| Shortcut key | Action |
|---|---|
| `Enter` | Run the selected row |
| `C-m` or `C-Enter` | Show the row's other actions |
| `F6` | Show or hide the preview beside the list |
| `C-S-s` | Keep the rows in the bottom panel's Search view; `t` there opens them as a saved list, kept through a restart |
| `C-n` `C-p`, `Down` `Up` | Move the selection |
| `M-p` `M-n` | An earlier, a later query |
| `Esc` or `C-g` | Close |

`Picker: Resume Last Session` brings back the last picker with its query and selection. Picker shortcut keys can be rebound with `context = picker` in `keybindings.darl`.

## Row actions

A row offers the same actions in every picker that lists its kind of thing. `Enter` runs the first; `C-m` lists them all.

| Row | Actions |
|---|---|
| A file | Open, Open Beside, Open as Root (on this machine) |
| A line or a definition in a file | Open, Open Beside |
| A folder | Open (in [Dir](dir.md)), Open Terminal Here (on this machine) |
| A buffer or a terminal | Go to, Kill Buffer |

They have no shortcut keys until you bind some in `keybindings.darl`, with `context = "picker.rows"`: `{ command = open_beside, keys = "M-RET", context = "picker.rows" }`. A shortcut key bound there works in every picker, on any row offering its action, so `open_beside` opens beside from the file finders, Quick Open, the file browser, Locate, project search, and the symbols picker. The ids are `open`, `open_beside`, `open_as_root`, `open_terminal`, `go_to`, and `kill_buffer`.

## Finding things

| Shortcut keys | Picker |
|---|---|
| `M-x` | Command palette |
| `C-M-z` | Files in the project |
| `M-S-z` | Files under the working directory |
| `C-M-g` | Search the project as you type |
| `C-S-z` | Quick Open: buffers, pages, and recent files and directories |
| `C-M-a` | Agents, terminals, and background sessions (see [Agents](agents.md)) |
| `C-S-f` | Browse files (see [Files](files.md)) |
| `C-'` | The file's headings, definitions, or a PDF's sections (see [Text editor](text-editor.md#outline)) |
| `C-M-o` | The functions, types, and sections the project defines |

The **command palette** (`M-x`) finds a command by its name or by its shortcut key: typing `C-S-n` lists what that shortcut key runs. The commands of the tab in front come first, under its name, and only those that work there: Markdown's in a Markdown file, staging and pushing in Git. Winter's own commands follow under General. Another editor's name finds a command as well: `transpose` finds `Edit: Swap Words`.

A **project** is the nearest folder at or above the tab's directory that holds a `.winter` folder or a repository of any version control tool: git, Mercurial, Jujutsu, Sapling, Subversion, Bazaar, Pijul, Darcs, or Fossil. In a git repository its files are the ones git lists, minus ignored ones; elsewhere, those ripgrep lists.

**Project search** (`C-M-g`) runs ripgrep once you pause on two or more characters.

- The pattern is searched as written; `*` stands for anything.
- Case is ignored unless the pattern has a capital.
- ` @ ` starts a file filter: `foo @ src/*.rs`.
- `M-%` replaces the pattern in every line listed, after asking what with. A line changed since the search is left alone.
- `C-S-s` keeps the results in a list; `Enter` on a line opens it there.

**PDF text search** (`PDF: Search Text`) finds text inside the project's PDFs as you type. `Enter` opens the PDF at the page.

**Quick Open** (`C-S-z`) lists what you have or had open, in any project: every [buffer](basics.md#buffers), terminals too, each with where it is (`pane 2`, `floating` for a [Floating Terminal](terminal.md#floating-terminal), or `buried`), then the open pages, then the files and directories you opened lately. It searches no project's files; `Project: Find File` (`C-M-z`) does. See [One window, any project](basics.md#one-window-any-project).

**Buffer: Switch to** lists every buffer: shown terminals, then buried buffers, then shown editors' buffers. `[+]` marks unsaved edits.

**Skim** (`Navigate: Skim Text`, or `gs` in a terminal's Normal mode) searches the tab in front as you type, showing each match in place. `Enter` goes there, `C-o` comes back, and `Esc` puts the pane back.

**Todo** (`Project: Find Todo`) lists the TODO comments across the project; see [Todo](todo.md) for the page that lists them.
