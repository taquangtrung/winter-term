# PDF

A `.pdf` file opens in Winter's PDF viewer wherever you open it: Dir, Git, the file browser, PDF text search, or `gx`. Winter draws the document itself, so nothing needs installing. A rebuilt PDF reloads by itself, at the same spot. The viewer is the built-in `pdf` extension; [disabled](extensions.md#disabling-one), opening a PDF shows its bytes, SyncTeX hands it to your desktop's viewer, and PDF text search finds nothing.

## Reading

| Shortcut key | Action |
|---|---|
| `j` `k` / `h` `l` | Scroll down, up / sideways |
| `C-d` `C-u` / `C-f` `C-b`, `Space` `b` | Half a screen, a screen |
| `gg` / `G`, `C-Home` / `C-End`, or `M-S-,` / `M-S-.` | First, last page |
| `5G` or `:` | Go to page five, ask for a page |
| `]` / `[` | Next, previous page |
| `+` / `-` / `=` | Zoom in, out, fit the width |
| `P` / `T` | Fit the whole page, fit the text |
| `C` | Crop pages to their text |
| `V` | Page thumbnails |
| `O` | The outline; `C-'` finds a section by name |
| `I` | Invert the colors |
| `f` / `F` | Label the links and form fields, follow or fill one / label the links, preview one |
| `C-o` / `C-i` | Back, forward over jumps |
| `/` `?`, `n` `N` | Search |
| `g a` / `g A` | Next, previous annotation |
| `M-S-i` | Mark misspelled words |
| `C-g` | Show the page and how far through |

The header along the top shows the file's path, the section you are reading (click for the outline), the page number, the zoom, and a button to invert the colors. Click the zoom to choose a fit or a percentage from a menu; its last choice, Other…, asks for any zoom.

An encrypted PDF opens once you press `RET` and type its password. Winter keeps the password only while the tab is open.

## Selecting text

Drag to select and copy text. `i` puts a cursor in the text, so Vim motions move it, `v` and `V` select, and `y` copies (`yw`, `y$`, `y/text`). `Esc` takes the cursor out.

## Annotating

With the cursor in the text, select what to mark (or leave the cursor on a word) and press `a` for the Annotate menu:

| Shortcut key | Action |
|---|---|
| `a` | Highlight |
| `u` | Underline |
| `s` | Strike out |
| `n` | Pin a note, asking for its text |

To change an annotation, put the cursor on it, step to it with `g a`, or right-click it. A click selects a note.

| Shortcut key | Action |
|---|---|
| `a` `e` | Edit its text |
| `a` `c` | Choose its color |
| `x` | Delete it, asking first |

- A selected annotation shows its text; so does one under the pointer.
- `Sidebar: Annotations` lists all of them, each with its page; `RET` goes to one.
- Texts are typed on one line, where `⏎` stands for a line break.

## Filling in forms

Click a field, or press `f` and type its label. A text field asks for its text, a list offers its choices, and a check box turns on or off. A field the document locks says so.

## Saving

Annotations and filled fields show at once and mark the tab unsaved. `u` takes back the last change, and `C-S-s` saves them into the PDF, so Okular, Acrobat, and browsers show them too.

- Saving adds to the end of the file and leaves what was there untouched.
- A damaged PDF cannot be saved.
- A LaTeX rebuild replaces the file, annotations included.

## LaTeX and SyncTeX

For a document built with `-synctex=1`, which latexmk does:

- From the PDF, `S` or a double click goes to the LaTeX source of that spot.
- From a `.tex` file, `F6` shows the cursor's line in the PDF; `S-F6` or `F7` shows it in the other pane. From a Markdown file the same shortcut keys show its [preview](viewers.md) instead.
- `s` labels the lines in view; type a label to go to that line's source.
- `M-S-s` tints each sentence for proofreading.
