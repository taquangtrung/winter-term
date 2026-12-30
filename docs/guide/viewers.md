# Viewers

The image viewer and the hex editor are the built-in `image` and `hex` extensions, which you can [disable](extensions.md#disabling-one). With `image` disabled a picture opens as its bytes in the hex editor; with `hex` disabled too, it says it cannot open.

## Image

PNG, JPEG, GIF, WebP, BMP, ICO, and SVG files open in the image viewer, fitted to the pane.

| Shortcut key | Action |
|---|---|
| `+` / `-` | Zoom in, out |
| `=` / `1` | Fit the pane, actual size |
| `h` `j` `k` `l`, the wheel | Scroll a zoomed image |
| `]` / `[` | Next, previous image in the folder |
| `Space` / `S-Space` | Scroll a screen down, up; at the image's end, the next or previous image |
| `C-g` | Show the size and scale |

The next image opens in the same tab, in Dir's order. The header's `‹ 3 / 12 ›` shows where you are in the folder, and its arrows step too. At its right, the fit button, lit while the image fits the pane, then the zoom buttons and the scale; click the scale to choose a zoom. Stepping stops at the folder's first and last image.

A GIF shows its first frame. An SVG stays sharp at any zoom. When the file changes on disk, the viewer shows the new picture, keeping its zoom.

## Hex

Hex shows a file's bytes, as many to a row as the pane is wide for, beside the characters they read as. It opens on a binary file, and from Open With on any file. An inspector beside the rows (below them in a narrow pane) reads the bytes at the cursor: as a byte, in binary, as a UTF-8 character, and as 16-, 32-, and 64-bit numbers and floats, in the byte order you choose.

| Shortcut key | Action |
|---|---|
| `h` / `l` | The byte before, after |
| `j` `k` and the Vim motions | Move by rows |
| `0` / `$` | The row's first, last byte |
| `g o` | Go to an offset, decimal or `0x` hex |
| A click on a byte | Go to it |
| `v` | Select bytes from the cursor; `v` or `Esc` again stops |
| `y` / `Y` | Copy the selected bytes, or the cursor's, as hex, as text |
| `/` / `?` | Find bytes forward, backward |
| `n` / `N` | The next, previous match |
| `t` | Read numbers little-endian or big-endian; a click on Byte order does the same |
| `i` / `Esc` | Turn editing on, off |
| `Tab` | Type in the hex column, or the character column |
| `0`-`9`, `a`-`f` | While editing the hex, write half of the byte |
| Any character | While editing the characters, write its bytes |
| `p` | While editing, write what was copied over the bytes from the cursor |
| `u` / `C-r` | While editing, take the last edit back, make it again |
| `C-S-s` | Write the file, asking first if another program changed it |

Editing writes over the bytes, so the file keeps its size: typing or pasting stops at its end. A search, and a paste, read hex digits as the bytes they spell (`de ad be ef`, spaces optional) and anything else as text. Put text in quotes when it looks like hex: `"cafe"`.

## Markdown preview

`F6` or `F7` (or `Markdown: Preview Beside`) shows the Markdown file in front rendered in another pane, splitting one off only when there is none, with code colored, math typeset, and Mermaid diagrams drawn.

- It follows your typing, unsaved, and keeps the cursor's block in view; `f` stops following.
- `j` `k`, `C-d` `C-u`, `gg` `G`, and the wheel scroll it.
- A click on a link opens it; `RET` or a double click goes to the block's source line.
- `/` finds text.

Nothing is fetched from the network, so remote images are left out.

## Open With

`File: Open With` (`C-M-S-a`) lists where the focused tab's file can open: first Winter's other viewers and editors that can show it, such as an SVG as an image or as markup, then the apps your desktop offers for it, the one it opens by itself marked Default. The text editor is offered for every file, a PDF or a picture included; a file that turns out not to be text opens as its bytes. An app that runs in a terminal, such as Vim, opens the file in a new terminal tab. Desktop apps are listed for files on this machine, on Linux only for now.

`File: Open in External App` (`C-M-S-o`) opens the focused tab's file outside Winter, in the app your desktop opens that kind of file with. It works for files on this machine only.
