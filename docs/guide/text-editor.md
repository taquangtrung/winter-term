# Text editor

The text editor opens a file as editable text, with Vim's shortcut keys in Normal mode and Emacs shortcut keys while typing. `Enter` on a file in Dir, Git, or a saved list opens it at the line that listing knew about, in a tab next to the listing. The file's path runs along the header; click a folder to list it in Dir.

## Shortcut keys

| Shortcut key | Action |
|---|---|
| `h` `j` `k` `l`, the arrows | Move; `h` and `l` go on to the next line at a line's ends (`line-crossing-char-motions`) |
| `w` `b` `e`, `W` `B` `E` | By words |
| `0` `^` `$` `g_` | Line start, first non-blank, end, last non-blank |
| `{` `}` / `%` | Paragraphs / the matching bracket |
| `f` `F` `t` `T`, `;` `,` | To a character on the line |
| `gg` / `G` / `20G` | First, last, twentieth line |
| `C-d` `C-u` `C-f` `C-b` | Half a screen, a screen |
| `m{a-z}` / `'{a-z}` | Set a mark, go back to it |
| `/` `?`, `n` `N`, `*` `#` | Search |
| `i` `a` `I` `A`, `o` `O` | Start typing |
| `v` / `V` | Select by character, by line |
| `M-i` | Select the paragraph, also while typing; again, add the next one |
| `R` | Type over the text |
| `x` `r` `~` | Delete, replace, flip the case of a character; `~` goes on to the next line at a line's end (`line-crossing-char-motions`) |
| `d` `c` `y` + motion or object | Delete, change, yank |
| `D` `C` `Y` | Delete, change, yank to the end of the line |
| `>>` `<<` | Indent, outdent |
| `p` / `P` | Paste after, before |
| `J` | Join the next line |
| `C-a` / `C-x` | Add one to, subtract one from the number |
| `.` / `u` / `C-r` | Repeat, undo, redo |
| `C-s` (`C-S-s` while typing) | Save; a save while typing goes back to Normal mode |
| `ZZ` / `ZQ` | Save and close, close without saving |
| `C-o` | Open the file in `$EDITOR` |
| `]b` / `[b` / `gb` | Next tab, previous tab, the buffer list |
| `C-/`, `gcc`, `gc` + motion | Comment or uncomment the line, the selected lines, the lines a motion covers |
| `M-/` | Complete the word from nearby words |
| `:` | The [command line](#the-command-line) |

Coming back to the editor (from another pane, tab, or window) puts it in Normal mode, except a commit message the first time it opens. While typing (Insert mode), the Emacs shortcut keys work: `C-a` `C-e` `C-b` `C-f` `C-n` `C-p` move, `M-b` `M-f` move by words (so do `C-Left` and `C-Right`, in Normal mode too), `C-k` kills to the line's end, `C-y` yanks, `M-y` cycles the kill ring, `C-w` deletes a word back (so do `C-DEL` and `M-DEL`, Ctrl+Backspace and Alt+Backspace), `C-Delete` deletes the word ahead, and `C-t` transposes. The desktop keys work too: Shift with an arrow, `Home`, or `End` selects (with Ctrl, by words or to the file's ends) and typing replaces the selection, `C-Up` and `C-Down` move by paragraphs, `C-/` undoes and `C-M-_` redoes, and `Insert` switches to typing over the text and back. The same keys work in every text field in Winter, plus `C-g` to cancel and `C-/` to undo. For Vim's keys while typing instead (`C-o`, `C-t` and `C-d`, `C-n` and `C-p`), set `editor-insert-mode-keys = "vim"`.

## Clipboard and registers

- `y`, `d`, `c`, and `x` put what they take on the system clipboard, and `p` pastes from it. `"+` names it too.
- `"a` to `"z` are Winter's own registers, shared with the terminals' Normal mode.
- `"_` takes nothing, so `"_dd` deletes without touching the clipboard.
- `M-y` (`Clipboard: Paste from History`) lists everything copied this session to paste one.
- `Clipboard: Copy as Rich Text` copies the selected lines, or the file, in their syntax colors, for pasting into a document.

## Search

Search is literal text (`editor-literal-search = false` makes it a regular expression). A lower-case query matches any case; a capital makes it exact. `*` and `#` search for the word under the cursor.

## The command line

`:` opens a Vim command line for changes over many lines. One `u` undoes the whole command.

- `:g/pattern/command` runs the command on each matching line; `:v/pattern/command` on each other line.
- `:normal keys` types the keys on each line: `:'<,'>normal I# ` comments the selected lines.
- `:d` deletes lines; `:s/pattern/replacement/g` replaces; `:w` saves.
- A range is `%` (the file), `'<,'>` (the selection), `3,8`, `.`, or `$`.
- Patterns are Rust regular expressions (`\d`, `(a|b)`, `$1`), not Vim's.

## Selecting and undoing

- `S-M-<right>` grows the selection to the next enclosing piece of code (word, string, brackets, line, function); `S-M-<left>` shrinks it back.
- Typing after an undo keeps what was undone as a branch. `g-` and `g+` step back and forward through every state the text has been in, branches included.

## Multiple cursors

Several cursors edit at once; every key that types, edits, or moves acts at each. Bind these commands in `keybindings.darl` with `context = editor`:

- `Cursors: Add Cursor at Next Match` (like VS Code's `C-d`), `Cursors: Add Cursor at Every Match`.
- `Cursors: Add Cursor Below`, `Cursors: Add Cursor Above`.
- `Cursors: Skip to Next Match`, `Cursors: Remove Last Cursor`, `Cursors: Keep Main Cursor`.

`Esc` or a click leaves only the main cursor.

`C-;` changes every occurrence of the word under the cursor at once; `Esc` or `RET` ends it. `M-n` and `M-p` step between occurrences.

## Language servers

A language server answers the editor's questions about your code. None starts by itself:

- `LSP: Start the Language Server for This File` starts one for the file in front.
- `LSP: Install a Language Server` lists the servers for the file and installs the one you choose.
- `lsp { auto-start "rust" }` starts a language's server when one of its files opens.
- `LSP: Stop`, `LSP: Restart`, and `LSP: Show Running Language Servers` do what they say.

Winter knows rust-analyzer, pyright and its relatives, gopls, clangd, typescript-language-server, texlab, marksman, and more. To add one, give it a `server` block in `settings.darl`:

```text
lsp {
  server.elixir-ls {
    languages = ["elixir"]
    extensions = ["ex", "exs"]
    roots = ["mix.exs"]
  }
}
```

While a server serves the file, in Normal mode:

| Shortcut key | Action |
|---|---|
| `M-.` | Go to the definition |
| `M-<left>` / `M-<right>` | Back, forward over jumps |
| `C-c C-/` | List the references |
| `M-F12` / `S-M-F12` | Peek at the definition, the references, in a card |
| `C-c C-[` / `C-c C-]` / `C-c C-\` | Type definition, implementation, declaration |
| `M-,`, `M-0`, or `K` | Describe the name under the cursor; its value, while [debugging](debugger.md) |
| `C-S-SPC` | Show the call's signature |
| `C-c C-r` or `F2` | Rename everywhere |
| `M-\` or `C-.` | Fixes and refactorings |
| `C-S-M-i` | Format the file |
| `S-M-n` / `S-M-p` | Next, previous problem in the file |
| `M-e`, then `M-g M-n` / `M-g M-p` | First, next, previous problem in the project |
| `M-g M-e`, then `M-g S-M-n` / `M-g S-M-p` | The same through the errors alone |

With no server, `M-.` still goes to a definition: it looks the name up among what the project's files define, by name, and lists them when there are several. `C-M-o` picks from all of them (see [Pickers](pickers.md)). `LSP: Find References` lists the places the name is written, 500 at most; the list's heading says when there are more.

`editor-format-on-save = true` formats on every save. Problems are underlined and marked in the gutter; the status bar counts them. `Editor: Toggle Inlay Hints` hides or shows the dim type and parameter hints.

## Completion

The completion popup opens with `C-SPC`, or by itself after three letters or a `\`, `/`, `{`, or `#`. `C-n` and `C-p` move through the list without typing anything. `Tab` or `RET` takes the highlighted entry, or the first when none is; `Esc` closes it. To have `RET` break the line instead, put `{ command = insert_newline, keys = "RET", context = editor, when = "completion" }` in `keybindings.darl`.

Entries come from the language server, file paths, your snippets, the words of your open files, and in LaTeX and Markdown from the project itself:

| Where | What it offers |
|---|---|
| `\cite{…}` | The keys of the project's `.bib` files, each with its title |
| `\ref{…}`, `\eqref{…}` | The project's `\label`s |
| `\begin{…}` | Environments, common ones and the project's own |
| After `\` | Commands, common ones and those the project defines |
| `[text](…)` in Markdown | Files beside the document, or after `#` its headings |

None of these needs a language server. Choose which a language uses, in order, with `completion { backends { rust = [lsp, snippets] } }`, naming an extension's by its full id (`example.markers`), and turn off the automatic popup with `completion { auto = false }`. Your own snippets go in `snippets/<language>/` beside `settings.darl`, one file per snippet, named for what you type to get it.

## GitHub Copilot

Copilot ships as an extension and is on by default; `extensions { copilot = false }` [disables it](extensions.md#disabling-one).

- `Copilot: Sign In` signs in through the browser.
- Its suggestion shows dim at the cursor. `Tab` (or `C-RET`) takes it all, `M-f` its next word, `C-.` its next line.
- `M-n` / `M-p` show other suggestions, `C-g` hides it, and `C-\` asks for one.

## Markup

The markup commands work in Markdown, LaTeX, Typst, Org, and HTML files, each writing its own markup: `Markup: Toggle Bold` writes `**word**` in Markdown and `\textbf{word}` in LaTeX. Run them from the palette, or bind them a shortcut key.

| Command | Action |
|---|---|
| `Markup: Toggle Bold`, `Italic`, `Code`, `Math`, `Strikethrough` | Wrap the selection or the word at the cursor, or unwrap the run the cursor is in |
| `Markup: Insert Link` | Make the selection or the word a link, and type its address |
| `File: Word Count` | Count the words of the selection or the file, leaving out markup, code, and math |

A style the file's markup lacks, such as strikethrough in LaTeX, says so and changes nothing.

| Markdown | Action |
|---|---|
| `Markdown: Next Heading`, `Previous Heading` | Go to the next or previous heading |
| `Markdown: Promote Heading`, `Demote Heading` | Raise or lower the heading or list item |
| `Markdown: Promote Subtree`, `Demote Subtree` | Raise or lower the heading and every heading under it |
| `Markdown: Toggle Task Box` | Tick or untick the task box |
| `Markdown: Renumber List` | Number the list again |

| LaTeX | Action |
|---|---|
| `LaTeX: Toggle Emphasis`, `Sans Serif`, `Small Caps` | `\emph`, `\textsf`, `\textsc` |
| `LaTeX: Start Environment` | Put `\begin{…}` and `\end{…}` around the selection; the name you type goes in both |
| `LaTeX: Rename Environment` | Rename the environment the cursor is in, its `\begin` and `\end` together |
| `LaTeX: Toggle Display Math` | Turn `$…$` or `\(…\)` into `\[…\]`, or back into `\(…\)` |
| `LaTeX: Extract to New Command` | Define the selection as a `\newcommand` above `\begin{document}` and use it in its place |
| `M-S-c` | Find a citation in the project's `.bib` files by key, title, author, or year, and insert it |

In a BibTeX file, `BibTeX: Sort Entries by Key Ascending` (or `Descending`) and `by Year` sort its entries, each with the comment above it; `C-M-S-s` sorts by year. `@string` and `@preamble` entries stay first.

## Lines

These commands run from the palette. Sorting, deduplicating, and reversing work on the selected lines, or on the whole file when nothing is selected.

| Command | Action |
|---|---|
| `Edit: Sort Lines Ascending`, `Descending` | Sort the lines, ignoring case |
| `Edit: Deduplicate Lines` | Keep the first of each repeated line |
| `Edit: Reverse Lines` | Put the lines in the opposite order |
| `Edit: Wrap or Join Paragraph` | Wrap a one-line paragraph to the text width, or join a paragraph's lines into one |
| `Select: Select Paragraph`, `Select Function` | Select the paragraph or the function at the cursor |
| `Fold: Next Fold`, `Previous Fold` | Go to the first line of the next or previous fold |

In Markdown and LaTeX, markup (`**`, a heading's `#`s, a link's `](url)`, `\textbf{…}`, `\section{…}`, the backslash of `\%`) is hidden and its text drawn as it reads, except where the cursor is, so you see what you edit. LaTeX's comments, math, and verbatim text keep theirs, and other formats show all their markup. `View: Toggle Always Hide Markup` hides it at the cursor too, for reading, and `View: Toggle Hide Markup Except at Cursor` goes back; either one shows all markup when you are already in its mode. The setting is `editor-hide-markup`: `"except-at-cursor"` (the default), `"always"`, or `"never"`.

## Outline

`C-'` (`File: Go to Symbol`) lists the file's headings, sections, or blocks, each with its line number, in Markdown, LaTeX, HTML, XML, reStructuredText, JSON, YAML, TOML, INI, KDL, nginx, SSH configuration, and Swift files. In code it lists the functions, types, and modules the file defines; where a language server runs, each entry's type shows dimmed at its right when its line does not already say it. The cursor follows the entry you pick and goes back if you cancel. `Sidebar: Outline` keeps the same list in a sidebar (see [Sidebars](basics.md#sidebars)).

## Spelling

Prose is checked against an American English dictionary: LaTeX, BibTeX, and Markdown text as they open, a program's comments with `M-S-i`. A word you are typing is marked only once you finish it: type a space or punctuation, move off it, or leave Insert mode.

- `]s` / `[s` go to the next, previous misspelling.
- `z=` suggests spellings; `zg` adds the word to `spelling/words.txt`.

## Merge conflicts

In a file with conflict markers, `M-n` and `M-p` step between conflicts. With the cursor in one:

| Shortcut key | Keeps |
|---|---|
| `C-c o` / `C-c t` | Ours, theirs |
| `C-c b` / `C-c r` | Both, ours first or theirs first |
| `C-c a` / `C-c d` | The ancestor, neither |
| `C-c m` | A list of every choice |

## Comparing

`Diff: Compare with Disk`, `with Clipboard`, `with Buffer`, `with File`, and `with Revision` open the [Diff](diff.md) editor, the file's own text, edits included, on the right. `with Buffer` compares with another open file, and `with Revision` with the file as a git revision has it (`HEAD` first).

## Sending code to a terminal

`C-S-e` [sends the selection, or the line, to an agent](agents.md#commenting-on-an-agents-work) with a note of yours.

`C-S-RET` runs the selection, or the line, in a terminal beside the editor, for a REPL or a shell. With nothing selected it moves on to the next line, so pressing it again walks through a script.

## Writing help

- `Edit: Insert Symbol` inserts a math or Greek symbol, picked by its TeX name.
- `Problems: First Writing Issue in Project`, `Next`, and `Previous` go to misspellings across the whole project.
- `S-M-t` looks the word up in your GoldenDict dictionary.

## Display

- **Wrapping:** long lines wrap at words; `M-z` turns it off for the tab. `editor-wrap-indent` sets the indent of wrapped rows. `j` and `k` move through a wrapped line's screen rows, and `gj` and `gk` by whole lines; `display-line-motions = false` swaps them back.
- **Sticky scroll:** the function or heading you are inside stays pinned at the top. `Editor: Toggle Sticky Scroll` turns it off.
- **Scroll margin:** `scroll-margin` rows (5 by default) stay above and below the cursor, like Vim's `scrolloff`.
- **Colors:** `#rrggbb` colors are drawn on that color. `Editor: Toggle Color Swatches` turns it off.
- **Occurrences:** the other places of the word at the cursor are lit. `Editor: Toggle Occurrence Highlights` turns it off.
- **Git changes:** the gutter marks added, changed, and deleted lines since the last commit. `Git: Blame File` shows who last changed each line.
- **Offsets:** `M-g c` shows which character the cursor is on; `M-g M-c` goes to one by its number.

## Files

- Saving keeps the file's permissions, line endings, and final newline.
- A file changed by another program is reloaded if you have no edits, your cursor staying on its line. With edits, they are kept, a notice says the file changed, and saving asks before overwriting.
- A file deleted or moved away keeps its text, and its tab's title is struck through until you save it back.
- Unsaved edits are copied to Winter's state directory every few seconds. If Winter dies, a notice says so when you next open the file, and `File: Recover Unsaved Edits` brings them back for you to save or undo. Files over 8 MB and remote files are not copied.
- `File: Revert` (`M-S-r`) reads the file again from disk. With unsaved edits it asks first; an undo brings them back.
- A file that is binary or not UTF-8 opens in [Hex](viewers.md#hex). The editor refuses files over 256 MB.
- A file over 8 MB opens once it is read, and goes without its outline, hidden markup, spelling, merge conflict bands, color swatches, and language server.
- `File: Open Scratchpad` opens a scratch file for notes.
