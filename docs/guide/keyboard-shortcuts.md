# Keyboard Shortcuts

## The Keyboard Shortcuts page

`Preferences: Keyboard Shortcuts` (`C-M-.`) lists every command and every editor's own shortcut keys: each command's name, its shortcut keys, a pencil when the shortcut keys are yours rather than built in, and its id. It reads the shortcut keys in force, so it always matches what they do.

| Shortcut key | Action |
|---|---|
| `j` / `k` | Next, previous command |
| `gg` / `G` | First, last command |
| `Enter` | Run the command |
| `/` or `i` | Filter by name, id, or shortcut key; `Esc` leaves the filter |
| `M-k` | In the filter, record shortcut keys to find what they run |
| `M-c` | Give the command new shortcut keys |
| `M-a` | Add another shortcut key |
| `M-S-c` | Give it shortcut keys on this platform only |
| `X` | Take its shortcut keys away, built-in ones too, asking first |
| `x` | Reset it to the built-in shortcut keys, asking first |

Click `Preferences` in the header to go to the [Settings](settings.md#the-settings-page) page in the same tab. The filter sits at the header's right end; while it holds text it says how many commands it keeps, and the `×` in it clears it.

The footer shows where the selected command runs, where its shortcut keys come from, and any command sharing its shortcut keys; rest the pointer on another command to see its. Right-click a command, or press its shortcut key from the table above, to run it, change or add shortcut keys, or take them away. Changing or adding shortcut keys, from the menu or with `M-c`, `M-a`, or `M-S-c`, opens a dialog asking for them: press them (a sequence like `M-g o` works, and so does a shortcut key the window uses, such as `C-,`), then `Enter` or Save to save, `BS` to take the last key back, or `Esc` or Cancel to give up. No other key opens it. A shortcut key another command in the same place already uses is shown in amber.

Every change is written to `keybindings.darl`, leaving the rest of the file as you wrote it. Vim's motions are listed for reference but are built in.

## Describe Key

`Help: Describe Key` tells you what a key does without doing it: run it, then press a key. `C-,` says `C-, runs Preferences: Open Settings`; in an editor, its own shortcut keys say what they do there.
