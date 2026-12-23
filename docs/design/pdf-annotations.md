# PDF annotations design

This document is the design for marking up a PDF in Winter's PDF viewer: highlighting, underlining and striking out text, and leaving notes, saved into the file itself so any other reader shows them. Phases 1 and 2 are built (2026-12-14 and 2026-12-23); the last is at the end.

## Principles

- **Standard annotations, in the file.** Annotations are written as the PDF standard's own (`Highlight`, `Underline`, `StrikeOut`, `Text`), so Okular, Acrobat, browsers and Winter all show them. There is no sidecar file and no database.
- **The original bytes are kept.** A save appends an incremental update to the end of the file and never rewrites what was there, so a signed PDF keeps its signature and a save that fails leaves the file as it was.
- **Drawn by the same renderer as the page.** Each annotation carries its own appearance stream, which pdfty draws with the page; a reader that makes up appearances for annotations without one is not needed.
- **Unsaved until saved.** New annotations are drawn over the pages and mark the tab modified, as unsaved text does, until `C-S-s` writes them.

## Use

With the cursor in the text (`i`), select with `v` or `V`, then press `a` for the Annotate menu. With nothing selected, the menu acts on the word under the cursor.

| Key | Action |
|---|---|
| `a` | Highlight; `a a` from the text |
| `u` | Underline |
| `s` | Strike out |
| `n` | Note: asks for its text, and pins a note icon at the start of the text |
| `e`, `c`, `x` | Edit the text of the annotation there, color it, delete it |

`g a` and `g A` step through the annotations, `x` deletes one, asking first, and the Annotations sidebar view lists them. `u` takes back the last unsaved change, and `C-S-s` saves. Closing a tab with unsaved changes asks first. Colors come from the theme's `pdf` group (`annotation-highlight`, `annotation-underline`, `annotation-strikeout`, `annotation-note`), and the color shown is the color saved.

## Changing what is saved

The keys act on the annotation selected (stepped to, clicked, or chosen in the sidebar), else on the smallest under the cursor.

- **A new annotation** is changed in place, since it is only drawn over the page.
- **A saved one** becomes an unsaved change, and so does a form field filled. The file is read again on a new worker with those changes made to it in memory, so pdfty draws the result and the file stays as it was until saved.
- **Only the pages touched** are drawn and read again; the cursor, the outline, and other pages' text and drawings stay.
- **After a rebuild**, a change that no longer fits the file is dropped, and a notice says how many were.

## Saving

The file on disk is read, the new annotations are appended as one incremental update with pdfty's `SaveMode::Incremental`, and the result is written in place, on a thread of its own so a large file does not stall the window. Each page touched is copied into the update with the new annotations added to its `/Annots`. Once written, the document is read again, so pdfty draws the saved annotations, and the unsaved ones stop being drawn over them.

Each annotation gets:

- `/QuadPoints`, one quadrilateral per line, in the order Acrobat writes them (top left, top right, bottom left, bottom right), and a `/Rect` around them.
- `/C`, its color; `/T`, the user's name; `/M` and `/CreationDate`; `/NM`, a unique name; `/Contents`, the note's text or the text marked; `/P`, its page.
- `/AP /N`, an appearance stream in user space: a highlight fills each quad multiplied over the text (blend mode `Multiply`), so the text stays readable; an underline and a strike-out stroke a line along each quad's bottom or middle; a note draws a small note icon.

The quads come from the text's character boxes, which the viewer keeps in the drawn page's space (top-left origin, crop box and rotation applied). They are turned back into user space through the inverse of the transform the page is shown with (`PlacedPage::to_shown`), so rotated and cropped pages land where the text is.

An encrypted PDF stays encrypted, the update with it, under the password it was opened with. A damaged PDF, one whose cross-reference table had to be rebuilt, could only be saved by rewriting all of it, so saving one says so and keeps the annotations unsaved.

## Later

**Phase 3.** Freehand ink, and carrying annotations over a LaTeX rebuild by matching their text, since a rebuild writes a new file without them.
