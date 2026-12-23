# Calendar

Calendar (`Agenda: Calendar`) shows the events you keep in Markdown files, from a week to a year at a time, with the selected day's events and due tasks in the footer. It is part of Agenda, an extension Winter ships, with [GTD](gtd.md). `Agenda: Edit Today's Events` opens this year's file at today's heading, adding the heading if it is missing. `Agenda: New Calendar Event` opens the [Floating Editor](basics.md#the-floating-editor): its first line is the title, the lines under it the event's notes, and its Day (`today`, `tomorrow`, a weekday, or `2026-12-24`) and Time (`9:30` or `14:00-15:00`, empty for all day) fields say when. A day or time typed before the title, as in `tomorrow 14:00-15:00 Dentist`, wins over the fields. `C-c C-c` adds it under that day. `Agenda: Today` lists what the day holds: tasks past their due date, then today's events, then the tasks due today; `Enter` opens one where it is written.

| Shortcut key | Action |
|---|---|
| `h` / `l` | Previous, next day |
| `k` / `j` | Previous, next week |
| `H` / `L`, `C-b` / `C-f` | Previous, next span |
| `t` | Today |
| `w` / `2` / `m` | Show a week, 2 weeks, a month |
| `3` / `6` / `y` | Show 3 months, 6 months, a year |

The buttons in the header do the same, and `Agenda` at its left goes to [GTD Tasks](gtd.md) or Today. The page always fits the tab: when a day holds more events than its box has room for, it says how many more, and so does the footer.

An event keeps one color wherever it shows, picked from its title, so one that repeats stands out. From 3 months up, a day is shaded deeper the more events it has.

Events live in one file a year, `<year>.md`, with a `## ` heading a day and a `- ` line an event:

```markdown
## Monday, November 02, 2026
- 09:00-09:30 Team standup
- 14:00 Dentist
- Pay rent
```

A heading may also be an ISO date (`## 2026-11-02`). A line with no time is an all-day event. Indented lines under an event are its notes, shown after it in the footer.

The first time you use Agenda, Winter asks where to keep its files in the file browser, open in `~/.local/share/winter-term` with `agenda` typed in: `Enter` makes that folder and keeps it, or go anywhere and choose `./`, or type a new folder's name. The events go in its `Calendar` folder, the [GTD tasks](gtd.md) in its `GTD` folder. To move them, change `folder` in the `agenda` block of `settings.darl`:

```text
agenda {
  folder = "~/Notes"
}
```

A [GTD task](gtd.md) with a due date shows in the footer on that day. The shortcut keys are rebound with `context = "agenda.calendar"` in `keybindings.darl`.
