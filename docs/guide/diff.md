# Diff

Diff compares two texts side by side, three against the middle one, or merges two into a third, in a tab of its own. It opens from:

- the text editor's `Diff:` commands;
- `=` on two or three marked files in Dir;
- `=` on a file in Git (the last commit against your working copy);
- `Merge: Merge File`, which merges another file into the one in front;
- `Merge: Resolve Conflicts in Diff`, for a file with conflicts: each side whole, against the ancestor where git wrote it, merged back into the file.

Each text has its color: A red, B green, the third blue. The current region is marked in the gutter, with its changed words drawn louder.

| Shortcut key | Action |
|---|---|
| `n` or `] c` / `p` or `[ c` | Next, previous region |
| `J` | Jump to a region by number |
| `j` `k` `C-d` `C-u` `gg` `G` | Scroll every text together |
| `<` / `>` | Scroll sideways |
| `a` / `b` | Copy the region from A to B, from B to A (`ab`, `ac`, and so on with three) |
| `ra` / `rb` / `rc` | Put a region back as it was |
| `+` / `o` / `r` | In a merge: keep both, the ancestor's, the original |
| `$$` | Step through the conflicts left |
| `##` / `#c` | Ignore whitespace, case |
| `!` | Compare again |
| `@` / `\|` / `~` | Hide changed words, stack the texts, swap A and B |
| `ea` / `eb` / `ec` | Edit a text in place, until `C-c C-c` |
| `wa` / `wb` / `wc` | Write a text back to its file |
| `C-S-e` | [Comment on the region to an agent](agents.md#commenting-on-an-agents-work) |
| `D` | Show a unified diff |
| `q` | Quit, asking about unwritten texts |
