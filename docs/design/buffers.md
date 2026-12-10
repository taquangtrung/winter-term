# Buffers design

This document is the design for making the buffer the window's first-class object in the code, as it already is in Winter's vocabulary and on screen. Decided 2026-12-11: a terminal is a buffer, a special one that only one tab shows at a time. Built the same day; [As built](#as-built) says where the code differs from the plan below. [architecture.md](../internals/architecture.md) describes the code as it stands.

## Problem

The vocabulary in `AGENTS.md` says a tab shows a buffer, an editor's or a terminal's, and that closing its last tab buries the buffer. Quick Open and `Buffer: Switch to` list buffers that way. The code says something else:

- **A tab is the identity.** Everything is keyed by `TabId`. A buried thing is a tab kept out of the layout (`OpenTabs::buried`, a list of tab ids), and the picker's outcomes are `ShowBuffer(TabId)` and `KillBuffer(TabId)`. A buffer is reached through a tab that shows it, or once did.
- **Only editors have buffers.** `Buffers` holds editors by `BufferId`, and an `EditorTab` is a view onto one. A terminal has no buffer: it is its `TerminalTab`, and its one-tab rule holds only because a tab id is in one place (`Layout::add_tab` and the others go to a tab already placed).
- **The Floating Terminal is a tab in no pane.** `FloatingTerminal::tab` names a terminal tab the layout does not hold, a case every walk over tabs has to know about.
- **The listings work around it.** Quick Open and `Buffer: Switch to` each dedupe the tabs showing one buffer and treat terminals apart.

Each new feature written against tabs adds to what has to be translated between the words and the code, which Winter's one-vocabulary rule forbids.

## Principles

- **The buffer is the thing; a tab is a view of it.** What outlives a tab, and what the user switches to, is a buffer. A tab says where a buffer shows and keeps that view's cursor and scroll.
- **Buried is a fact, not a list to keep.** A buffer is buried when nothing shows it. No second record can disagree with the views.
- **The terminal's limit lives in one place.** Attaching a second view to a terminal buffer is refused where views are attached, not checked by each caller.
- **A page is still no buffer.** Settings, Keys, Notifications and the other pages show Winter's own state, one per window, never buried.
- **Nothing the user sees changes.** This is a change of structure. Saved sessions, keys, commands and the guide stay as they are.

## Approach

### The buffer table

`Buffers` holds every buffer by `BufferId`, editors' and terminals' alike:

```rust
struct Buffer {
    contents: Contents,
    /// Where it shows: no views means buried.
    views: Views,
    /// The earliest tick it asked for since its last one.
    tick_at: Option<Instant>,
}

enum Contents {
    Editor(EditorBuffer),
    Terminal(TerminalBuffer),
}

enum Views {
    /// Every tab showing an editor's buffer, each with its own view state.
    Editor(Vec<TabId>),
    /// The one place a terminal shows, if any.
    Terminal(Option<Viewer>),
}

enum Viewer {
    Floating,
    Tab(TabId),
}
```

- `EditorBuffer` is today's `Buffer`: the editor, its kind, the tab whose view state it holds (`loaded`), and the view state its last tab left, so a buried buffer comes back where it was.
- `TerminalBuffer` is today's `TerminalTab`: the terminal, its mode, its traversal cursor, its folded blocks, its prompt model, and the pending completion flag. These describe the terminal, and a terminal has one view, so they live on the buffer and survive burying as they do now.
- `Views::Terminal` holding an `Option` is the one-tab rule in the type. `Buffers::attach(buffer, viewer)` refuses a second viewer for a terminal and says which one it has, so the caller goes there instead. The layout's guard (a tab id in one place) stays as a backstop.

### Tabs

`OpenTabs` maps a `TabId` to what the tab is:

```rust
enum Tab {
    /// A page Winter paints of its own state.
    Page(PageTab),
    /// A view of a buffer: an editor's, with its own view state, or a terminal's.
    View(ViewTab),
}
```

- A `ViewTab` names its buffer. An editor's view keeps its `TabView` and its saved view state, as `EditorTab` does now; a terminal's view keeps nothing else.
- `OpenTabs::terminal(&TabId)` and the other accessors resolve the tab to its buffer, so the roughly 230 call sites that reach a shown terminal through its tab keep working unchanged.

### Burying, showing, killing

- **Closing a tab** detaches its view. A buffer left with no views is buried, stamped with when, so `buried()` lists the most recently buried first by sorting on the stamp. Its tab is gone from `OpenTabs`.
- **Showing a buried buffer** makes a new tab and attaches it: an editor's view starts from the view state its last tab left, a terminal's from its own state.
- **Showing a shown terminal** goes to its viewer: its tab, or the Floating Terminal.
- **Killing** works on a `BufferId`: it closes every tab showing the buffer, then lets the buffer go, asking first as it does now.
- The picker's outcomes become `ShowBuffer(BufferId)` and `KillBuffer(BufferId)`. `FocusTab(TabId)` stays, for rows that go to a tab.

### Shown and not shown

The laziness rules in `AGENTS.md` hold per buffer: a buffer is shown when one of its viewers is in sight. `sync_shown` asks each buffer once a frame, so an editor shown in two tabs hears it is shown once, and a buried one hears it is not.

### The Floating Terminal

A Floating Terminal holds the `BufferId` of its terminal, attached as `Viewer::Floating`. Put away, it keeps its viewer, so it is not buried: it has a place, the toggle that brings it back. No tab outside the layout is left for walks over tabs to skip. Moving a terminal between a tab and the Floating Terminal becomes a detach and an attach, should it be wanted later.

### Identity: what moves to the buffer

State about a terminal is keyed by its `BufferId`, since a buried terminal has no tab. State about a place on screen stays keyed by `TabId`.

| State | Today | After |
| --- | --- | --- |
| Agent records and their links to a terminal | `TabId` | `BufferId` |
| Subagents running, and their projects (`agents/subagents.rs`) | `TabId` | `BufferId` |
| Programs seen, for notices (`seen_programs`) | `TabId` | `BufferId` |
| Image blocks (`ImageBlock::tab_id`) | `TabId` | `BufferId` |
| An agent's standing (`App::tab_standing`), Sessions sidebar and gallery rows | `TabId` | `BufferId`, and the tab when shown |
| Mux session bindings | `TabId` | `BufferId` |
| Tab labels, hide timers (`hidden_since`), scrollbars, panes seen, headers seen | `TabId` | `TabId` |
| Commit companions, extension hosts' focused and shown tabs | `TabId` | `TabId` |

The table is the inventory found while writing this design; the build checks each `TabId`-keyed store against the rule above rather than trusting the list.

### Sessions

The saved format does not change. A session keeps its tabs, each with an id the layout tree names, and the buried buffers as records with `buried: true`. A buried record's `id` stops meaning a tab and becomes a number the file uses once. Files written before this change read the same way, and a session written after it reads in a build from before.

### What stays as it is

- **Stored names:** command ids, `keybindings.darl` kinds, session JSON keys, the status bar's `tool` segment.
- **Pages:** `PageTab` is unchanged.
- **The terminal emulator, mux, and the PTY:** a `Terminal` moves into a `TerminalBuffer` whole.
- **Behaviour:** every key, command, listing and notice works as before.

## As built

The model is the one above; its shape differs in these places:

- **Two maps, one id.** `OpenTabs` keeps editor buffers (`EditorBuffer`) and terminal buffers (`TerminalBuffer`, in `terminals`) in maps of their own, both keyed by `BufferId` from one allocator, rather than one `Buffer` with a `Contents` enum. Each records `buried_at`; `buried()` merges the two by that stamp. Neither keeps a list of its views: a terminal's tab is found by `tab_of`, an editor's by `views_of_buffer`.
- **Three kinds of tab.** `Tab` is `Editor` (a view with its own state), `Page`, or `Terminal(BufferId)`. `show(buffer, tab)` is where a view is attached, and refuses a terminal's second one with `Err(viewer)`.
- **The Floating Terminal keeps a tab id.** `FloatingTerminal::tab` is still a terminal tab outside the layout: a terminal view like any other, so it holds its buffer through that tab. Put away, the tab stays, so the buffer is never buried.
- **`Owner` for work a page also does.** Jobs, tab labels, progress, and ticks are keyed by `Owner`, which is `Buffer(BufferId)` or `Page(TabId)`, since a page runs jobs and takes a name too. Labels follow the buffer, contrary to the table above: a name given to a terminal stays with it through burial. A job's answer reaches a buried buffer through its kept view (`owner_page_mut`), and `act_on_owner_outcome` carries out what makes sense with no tab: notices, builds, jobs, and writes.
- **Builds run buried.** A Compile buffer is made buried (`insert_buried_editor`), so Output keeps it with no tab, and showing it in the main area is `show_buffer`.
- **Saved ids.** A buried record in a session is saved under `TabId(next_tab_id + buffer)`, past every tab id the layout names, so the format is unchanged and no record collides with a tab. On restore the record is read back as a tab and buried again, and its id is not counted toward the tab ids handed out next.
- **Searching every buffer.** Opening a file, a PDF, a preview, or a Git view, and handing out language-server edits, look through every editor buffer, buried ones included (`any_buffer_holding`, `buffer_holding`), rather than through tabs.
- **Tests.** `held_tab_ids` and `held_buffer_ids` list every record by kind of key, and `stale_records` names any left for a tab or buffer that is gone.

## Build

One pass, built from this design rather than migrated piece by piece:

1. `Buffers` holds `Contents` and `Views`; `OpenTabs` holds `Page` and `View` tabs; burying, showing and killing move onto buffers; the picker outcomes take a `BufferId`.
2. The stores in the identity table move to `BufferId` where the table says so.
3. The Floating Terminal holds its buffer.
4. The guide and `architecture.md` are checked; the guide should need no change.

## Testing

- A terminal buffer refuses a second viewer, from a tab and from the Floating Terminal, and showing it goes to the viewer it has.
- A buffer is buried exactly when its last view closes, and `buried()` lists the most recently buried first.
- A buried editor comes back where its last tab left it; a buried terminal keeps its mode, folds and program.
- Killing a buffer shown in two tabs closes both and lets it go.
- A session saved before the change restores the same tabs and buried buffers; one saved after restores in the same build.
- An agent's terminal, buried and shown again, keeps its record, standing, subagents and image blocks.
- A Floating Terminal put away is not listed as buried, and its program runs on.
- Every test of today's behaviour passes unchanged, apart from the outcomes now taking a `BufferId`.

## Open questions

- **Quick Open and the Floating Terminals.** A Floating Terminal is a terminal buffer, so Quick Open's Buffers section could list each, hinted `floating`, choosing one showing it. Recommended, as a small change after the build; today the Sessions gallery and sidebar list them.
- **A terminal in a tab and the Floating Terminal.** The model allows moving one to the other. Whether to offer it, and on which key, is left for later.
