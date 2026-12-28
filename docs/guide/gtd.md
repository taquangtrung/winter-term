# GTD

GTD (`Agenda: GTD Tasks`) lists the tasks you keep in Markdown files, sorted into the Getting Things Done lists: Inbox, Next Actions, Projects, Waiting For, Someday / Maybe, and Archive. It is part of Agenda, an extension Winter ships, with the [Calendar](calendar.md).

| Shortcut key | Action |
|---|---|
| `j` / `k` | Next, previous task |
| `l` / `h`, `Right` / `Left`, or `Tab` / `S-Tab` | Next, previous list, or column on the board |
| `L` / `H` | Move the task to the next, previous column |
| `Space` | Mark done, or open again |
| `m` | Move the task to a project |
| `t` | Set the due date, in a calendar: `Enter` chooses the day, `Delete` takes the date away |
| `b` | Show as a board, or as lists again |
| `p` | Show one project's tasks, or all again |
| `Enter` | Open the task in its file |
| `r` | Read the files again |

| Command | Action |
|---|---|
| `Agenda: New GTD Task` | Write the task in the [Floating Editor](basics.md#the-floating-editor): its title, then lines to go under it (`+ Due: 2026-12-20`, `+ [ ] A step`); its Project field says where it goes, Inbox unless changed; `C-c C-c` adds it |
| `Agenda: New GTD Project` | Type a name to make a project under `Projects/`, and open it |
| `Agenda: Open GTD Inbox` | Open `Inbox.md` |
| `Agenda: Archive Done GTD Tasks` | Move done and cancelled tasks into `Archive/` |

A task is a checkbox line with a keyword (`TODO`, `NEXT`, `WAITING`, `SOMEDAY`, `DONE`, `CANCELLED`), then an optional priority, contexts, and a project. Indented lines under it add a due date, a creation date, or checklist steps:

```markdown
- [ ] NEXT [#A] Review the pull request @desk +winter
    + Due: 2026-11-05
    + [ ] Read the diff
```

The folder holds `Inbox.md`, `NextActions.md`, `WaitingFor.md`, `SomedayMaybe.md`, one file a project under `Projects/`, and `Archive/`. It is the `GTD` folder inside the one Agenda keeps its files in, which Winter asks for the first time you use Agenda (see [Calendar](calendar.md)).

`t` opens a calendar on the task's due date, or today: the arrows or `h` `j` `k` `l` move a day or a week, `[` and `]` a month, `t` goes back to today, and `Esc` puts it away unchanged. A task with a due date also shows on that day in the [Calendar](calendar.md). The status bar counts the open tasks due in the next 3 days, overdue ones included (`3 due`), and hides when there are none; pointing at it lists them with their days, and a click opens Today. To count a week ahead instead, set `due-days: 7` in the `agenda` block of `settings.darl` (from 1, today alone, up to 31). The shortcut keys are rebound with `context = "agenda.gtd"` in `keybindings.darl`.

## Board

`b`, or Board at the header's right end, lays the tasks out as a board: a column for each state, Someday, To Do, Next, Waiting, and Done, each task a card in its keyword's column. A card shows the title, then its project, contexts, due date, and checklist progress; with one project shown, its name is left to the header. `L` moves the card to the next column and `H` to the previous one, changing its keyword in its file; Done checks its box. `L` and `H` work in the lists too. Archived tasks stay off the board. A click on a column's title moves to it, as one on a list's tab shows that list.

`p`, or the project button in the header, chooses a project to show, in the board and the lists alike. A task is in a project when it names it (`+winter`) or is in its file under `Projects/`.

The Projects list groups its tasks by project, each under its name, projects in alphabetical order.
