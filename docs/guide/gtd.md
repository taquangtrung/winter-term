# GTD

GTD (`Agenda: GTD Tasks`) lists the tasks you keep in Markdown files, sorted into the Getting Things Done lists: Inbox, Next Actions, Projects, Waiting For, Someday / Maybe, and Archive. It is part of Agenda, an extension Winter ships, with the [Calendar](calendar.md).

| Key | Action |
|---|---|
| `j` / `k` | Next, previous task |
| `Tab` / `S-Tab` | Next, previous list |
| `Space` | Mark done, or open again |
| `Enter` | Open the task in its file |
| `r` | Read the files again |

| Command | Action |
|---|---|
| `Agenda: New GTD Task` | Type a title in the picker to add it to the inbox |
| `Agenda: Open GTD Inbox` | Open `Inbox.md` |
| `Agenda: Archive Done GTD Tasks` | Move done and cancelled tasks into `Archive/` |

A task is a checkbox line with a keyword (`TODO`, `NEXT`, `WAITING`, `SOMEDAY`, `DONE`, `CANCELLED`), then an optional priority, contexts, and a project. Indented lines under it add a due date, a creation date, or checklist steps:

```markdown
- [ ] NEXT [#A] Review the pull request @desk +winter
    + Due: 2026-11-05
    + [ ] Read the diff
```

The folder holds `Inbox.md`, `NextActions.md`, `WaitingFor.md`, `SomedayMaybe.md`, one file a project under `Projects/`, and `Archive/`. Set it in the `agenda` block of `settings.kdl`; it must be under `~/Notes`, the only folder Agenda may reach:

```kdl
agenda {
    gtd "~/Notes/GTD"
}
```

A task with a due date also shows on that day in the [Calendar](calendar.md). The keys are rebound in the `agenda.gtd` block of `keybindings.kdl`.
