# Settings

Winter's settings live in two files in `~/.config/winter-term/` (`%APPDATA%\winter-term` on Windows):

- `settings.darl` for appearance and behavior;
- `keybindings.darl` for shortcut keys (see [Shortcut keys](keys.md#rebinding-shortcut-keys)).

Both are [Darl](https://github.com/taquangtrung/darl), written `name = value`, with `name { … }` blocks and `#` comments. Anything you leave out keeps its default. Changes apply when you save the file, with no restart.

## The Settings page

`C-,` or `C-M-,` (or `Preferences: Open Settings`) opens every setting as a page, which writes the same file. Each change applies at once.

| Shortcut key | Action |
|---|---|
| `j` / `k` or `Down` / `Up` | Next, previous control |
| `h` / `l` | Change the setting |
| `SPC` | Turn a switch on or off |
| `i` or `RET` | Type into the control, until `Esc` |
| `/` | Find a setting in any section by its name or what it does |
| `Tab` | Move between the sections and the settings |
| `[` / `]` | Choose where changes go: your settings or the [workspace](workspaces.md#settings) |

With a workspace open, the header holds the choice of where changes go. Click `Preferences` in it to go to the [Shortcut Keys](finding-shortcut-keys.md) page in the same tab. The filter sits at the header's right end; while it holds text it says how many settings it keeps, and the `×` in it clears it.

The page is in Normal mode until `i`, `RET`, or `/`, or a click into a text box, so letters never type into a setting by accident. While you filter, the sidebar lists only the sections with matches, each with how many; click one to jump to it. Each setting shows its description, or its note on the workspace, under its name. The page also edits each platform's shell, which status bar segments are kept longest, completion back-ends, language servers, and colors over the theme.

## Common settings

| Setting | Meaning |
|---|---|
| `font` / `font-size` | Font family and size |
| `font-weight` / `font-weight-bold` | Weights for normal and bold text |
| `ui-font` / `ui-font-size` | Family and size of the words on pages, menus, and the bars; the desktop's interface font when `ui-font` is unset, and 13 unless set |
| `ligatures` | Draw `->` and `=>` as arrows |
| `theme` | `"dark"`, `"light"`, `"auto"`, or a theme file's name |
| `opacity` | Window opacity, `0.1` to `1.0` |
| `menu-style` | `"modern"` (a menu button) or `"classic"` (a menu bar) |
| `title-bar-style` | The system's title bar or Winter's |
| `gutter-side` | `"left"` or `"right"`: where an editor's gutter goes |
| `terminal-gutter` | A column of exit statuses beside terminals |
| `terminal { show-header }` | When a terminal shows its folder and branch across its top (see [Terminal](terminal.md)) |
| `pane-border-width` | The line between panes |
| `scrollbar` | `"auto"` shows a tab's or a panel's scrollbars while focused, hovered, or scrolling, then fades them out; `"always"` or `"never"`. A tab wider than its pane (a zoomed PDF or image, a diff's long lines) has one along its bottom too |
| `dim-inactive` | Dim panes without focus |
| `restore-session` | Reopen the last layout on launch |
| `scroll-margin` | Rows kept above and below the cursor (5) |
| `line-crossing-char-motions` | `h`, `l`, the arrows, and `~` go on to the next line at a line's ends, in the text editor and a terminal's Normal mode, as Evil's `evil-cross-lines` (on) |
| `display-line-motions` | `j` and `k` move by display lines, the screen rows a wrapped line takes, in every editor, as Vim's `gj` and `gk` do (on) |
| `scrollback-lines` | How much scrollback to keep |
| `mux-terminals` | Run every new terminal in a [mux session](terminal.md#multiplexer), so it outlives the window |
| `share-ssh-connections` | Let Winter reuse the login of an `ssh` you run in a new terminal, for its [tmux sessions](terminal.md#sharing-ssh-logins) and files (off) |
| `shell`, `shell-linux`, `shell-macos`, `shell-windows` | The shell to run |
| `window-title-template` | The window title, such as `"Winter - {{ name }}"` |
| `rainbow-parens` | Color brackets by depth |
| `editor-indent-guides` | Faint lines at each indent level |
| `editor-bracket-look` | `"border"` (the default) or `"background"`: how the bracket at the cursor and its match are lit |
| `editor-occurrence-look` | `"background"` (the default) or `"border"`: how the other uses of the word under the cursor are lit |
| `editor-insert-mode-keys` | `"emacs"` or `"vim"`: whose shortcut keys work while typing in the text editor (see [Text editor](text-editor.md)) |
| `editor-literal-search` | `/` and `?` in the text editor find the text as typed, not a regular expression (on) |
| `editor-wrap-words` / `editor-wrap-indent` | How the text editor wraps lines |
| `editor-format-on-save` | Format files on save with the language server |
| `prompt-edit-bindings` | `"emacs"` or `"none"` (see [Modes](modes.md)) |
| `cursor { … }` | Blinking and the cursor's shape in each mode |
| `status-bar { … }` | `show`, `show-mode`, `progress-details`, and which segments are kept longest (`priority`) |
| `clipboard-read` | Let programs read the clipboard |
| `option-as-alt` | On macOS, which Option key is Alt |

## Where tools open

A tool opens its tab in the pane you are in, right after the tab you are on. A few tools you often read beside your work can open in another pane instead: set them to `"beside"` in the `open` block.

```text
open {
  git = "beside"
  commit-message = "here"
  dir = "here"
  agents = "here"
  todo = "here"
}
```

| Setting | What it places |
|---|---|
| `git` | Git's status and comparisons |
| `commit-message` | The message `git commit` waits on, with what is staged |
| `dir` | A directory listing |
| `agents` | A new agent's terminal, from `Agent: New` |
| `todo` | The Todo page |

Beside picks the pane already showing the same tool, else one showing a page or an editor, else a terminal at its prompt, and a pane where an agent or a program is at work last of all: it opens on top there, and what runs keeps running. Only with no other pane open does it split one off beside yours. Pages such as Settings and Shortcut Keys always open here. Open Beside, `Markdown: Preview Beside`, and SyncTeX's other-pane shortcut key always open beside, choosing the pane the same way.

## Themes

A theme is a Darl file under `themes/`, with an optional `base = dark` or `base = light` and a `colors` block over it. A `colors` block in `settings.darl` works too. Icons switch to colors for light themes when the background is light. `section-heading` colors the headings over a picker's sections, such as Quick Open's Tabs and Files. `search-match-bg` colors a search's matches in terminals and editors, and `search-current-bg` the one the cursor is on. A `states` block sets how strongly the pointer lights what it is over, as the foreground's opacity out of 255: `states { hover = 12, press = 22 }`. Recolor syntax by TextMate scope, such as `syntax { "entity.name.function" = "#bf73df" }`; `Developer: Inspect Tokens and Scopes` shows the scopes under the cursor. A `pdf` block colors what the [PDF viewer](pdf.md) draws over its pages: `caret`, `selection`, `link`, `url`, `spelling`, `sentence-1` to `sentence-4`, and the search matches, `search-match-light` and `search-current-light` on normal pages and their `-dark` pair on inverted ones. Write a color as `#rrggbb`, or `#rrggbbaa` to see through it, its last two digits the opacity out of `ff`; CSS's `rgba(255, 122, 0, 0.5)` works too.

## Updating without losing your session

After installing a new Winter, run `winter --reload` (or `reload` in the command picker). On Linux and other Unix systems the window restarts in place: programs in terminals keep running, buried ones and the Floating Terminals too, and the layout, screens, and scrollback come back, with buried buffers still buried. On Windows, reload starts fresh shells.
