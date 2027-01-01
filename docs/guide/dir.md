# Dir

Dir (`C-S-d`, or `Dir: Open Working Directory`) lists a directory as a foldable tree, starting where the pane was working. The path runs along the header; click a folder to list it. `../` goes up and `./` reads the listing again. A folder holding a Git repository has an orange branch mark in the gutter.

`Sidebar: Files` keeps a lighter tree of the project in a sidebar, for opening files; `t` there opens the project in Dir (see [Sidebars](basics.md#sidebars)).

## Shortcut keys

| Shortcut key | Action |
|---|---|
| `j` `k` / `Home` `End` | Move, first or last entry |
| `Enter` | Enter a directory, or open a file |
| `C-o` | Open the file in `$EDITOR` |
| `l` / `h` | Open the directory in place, close it |
| `Backspace` | Go up to the parent |
| `M-n` / `M-p` | Next, previous entry at the same level |
| `M-S-b` / `M-S-f` | Back, forward through directories visited |
| `Tab` / `S-Tab` | Fold the entry, fold everything |
| `z u` / `z f` / `z t` | Open, close, toggle the subtree |
| `C-c 0` to `C-c 9` | Open the tree to that depth |
| `.` | Show or hide dotfiles |
| `,` | Show or hide size, age, and permissions |
| `M-S-s` | Show directory sizes |
| `s` | Sort by name, time, size |
| `M-S-r` / `C-r` | Read the listing and its directory sizes again |
| `m` / `u` | Mark, unmark |
| `t` / `U` | Mark everything, unmark everything |
| `_` / `+` | New file, new directory |
| `R` | Rename |
| `C` / `M-m` | Copy, move |
| `x` / `X` | Move to the trash, delete for good (both ask first) |
| `*` | Set permissions, in octal |
| `&` | Open with the system's application |
| `=` | Compare the two marked entries |
| `a` | The actions menu |
| `Z` / `c` | Extract or compress, compress the marked entries into one archive |
| `C-S-e` | Rename many entries by editing their names |

## Notes

- An operation acts on the entries a `v` or `V` selection covers, as a Vim operator does; else on the marked entries, or on the entry under the cursor when nothing is marked. `m` and `u` over a selection mark and unmark all of it.
- A terminal, a split, or the file browser opened from a Dir tab starts in the directory listed, not the folder under the cursor.
- Copying or moving one entry asks for its new path, the directory shown in another pane typed in. Several entries go into a folder chosen in the file browser, which opens there. While a copy, move, delete, or trash runs, a spinner marks the entry it is on, and the status bar counts the entries and the bytes copied.
- A marked entry's row is tinted in the theme's `marked` color. The gutter shows its git state; a change in a repository's folder shows in place of its branch mark. Files of a repository unfolded in the listing show their own repository's state.
- `Z` and `c` never replace an archive already there: a notice says it is, and nothing is packed.
- Click **Size** or **Age** over the columns to sort by it; click it again to sort by name. An arrow marks the column the listing is sorted by.
- Directory sizes are kept once walked, in every Dir tab, so a tab opened later shows them at once. `M-S-r` walks the ones shown again. A spinner marks the folder being walked; one walked again keeps its old size beside the spinner until the new one lands.
- A restart keeps each Dir tab's columns, sorting, and hidden entries, and the sizes walked so far, which show at once and are walked again.
- The **actions menu** (`a`) lists every action for the targets, each with one letter: `o` open, `e` open in its application, `h` open in Hex, `r` `c` `m` rename, copy, move, `d` `D` trash, delete, `p` permissions, `u` `z` extract, compress, and in a repository `M` `git mv` and `a` `git add -f`.
- **Renaming in place** (`C-S-e`) makes every name editable text with the editor's shortcut keys. A changed name shows in the renamed color with a pencil in the gutter. `C-S-s`, `ZZ`, or `C-S-e` again applies the renames (asking first for more than one); `C-c C-k` or `ZQ` throws them away. `Enter` moves on to the next name. Swapping two names works.
- `Dir: Open Two-Pane File Manager` opens two listings side by side: copy and move go to the other one, and `=` compares the two directories.
