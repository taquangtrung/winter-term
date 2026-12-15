# Agent instructions

Rules every agent working in this repository follows.

## Vocabulary

Winter uses one set of words from the UI to the code to the docs. Use them in everything you write: code, comments, docs, commit messages, and replies.

| Term | Means |
| --- | --- |
| Window | One window on the desktop. Never a pane, as Vim and Emacs use the word. |
| Pane | One leaf of the window's split tree: a strip of tabs, one shown. A split is the divider between panes, never a pane. |
| Tab | One entry in a pane's strip. It is a terminal, a page, or an editor. |
| Terminal | A tab running a program on a PTY. Its program, screen, and scrollback are its buffer, a special one: shown in one tab at a time, never two at once, since its program draws for one screen size. |
| Floating Terminal | The window's strip of terminal tabs over the middle of the window, toggled with `C-j`, its programs running while put away. In no pane, and of no project. Its tabs are plain terminals: `New Terminal` (`C-S-n`) while it has the keyboard adds one, started in the folder of the pane's tab under it, and `Close Tab` closes the one in front; `C-]` / `C-[` step through them, and `C-1`, `C-2`, … pick one by the number its tab shows. The first `C-j` starts one; the last tab closed puts it away. |
| Page | A tab drawn by Winter showing Winter's own state (Settings, Notifications, System). One of each per window, never buried. |
| Editor | A page whose contents are a buffer: a file, a directory, a repository, a build, a picker's rows saved as a list. The one that edits files is the **text editor**. |
| Buffer | What a tab shows that outlives the tab: an editor's contents, shared by every tab showing it, or a terminal's program, screen, and scrollback, which only one tab shows at a time. Buried when its last tab closes. Never a kind of tab; a page has none. |
| Buried | A buffer whose last tab closed, kept alive out of sight: an editor's, or a terminal's with a program running. |
| Shown | Visible on screen: the front tab of a pane in sight, or the view a shown panel shows. A tab behind another in its strip, zoomed out of sight, or buried is not shown. A panel is shown when the user has it open. |
| Header | The line across the top of a tab, under its strip, for the tabs that need one, made of **segments**: its **path** (where it is, never "breadcrumbs"), the names of its columns, a summary of what it shows, and the **controls** that change how it lays out, at its right end. A header with a **title** is drawn **big**, the title in large type under the rest: for a view read at a glance whose title is what it shows (the month in Calendar, the day in Today). A tool worked in (Dir, Git, an editor, a list) keeps the **thin** header. Never a toolbar, which replaces it. |
| Footer | The area across the bottom of a page, showing the selection's details. |
| Launcher | What a new split pane opens with, offering a terminal, a file, a directory, or git. |
| Main area | The window's split tree of panes, where every tab lives. |
| Panel | A sidebar or the bottom panel: outside the split tree, never split, showing views rather than tabs. |
| Sidebar | The panel at the window's left or right, showing sidebar views (Files, Git, Outline, Todo, Extensions). |
| Bottom panel | The panel under the main area, showing bottom panel views (Output, Problems, Search, Sessions). |
| View | What a panel shows, one at a time: a list or a tile grid drawn by misty, never on the cell grid, built for its panel. Never a tab. A view belongs to a tool and shares its data, not its layout. |
| Workspace | A project the window switches to and back from. |
| Picker | A list on the picker framework (the command palette, the file picker), fed by **sources**, made of **rows** (never "candidates"), each with **actions**. One opening of a picker is a **picker session**. |
| Key hint | The dialog listing the keys that may follow a key half-typed (a prefix, a sequence's first keys) or an editor's menu, over the window. Never "which-key", the Emacs package's name. |
| Action menu | The card a tool's key opens on purpose, over its pane: the actions to choose from, each with a key, and the switches that change what they do (Git's commit menu, Dir's `a`). It stays until an action is chosen or `Esc`. Never a key hint, which shows by itself after a pause, and never "transient", Magit's name. |
| Gallery | A popup of tiles to choose from, over the window, as `Sessions: Gallery` shows the agents and terminals. Never a picker: it has no sources, and the app filters its tiles. |
| Tile | One item of a gallery or a tile grid: an icon, a title, a few lines under it, a badge, and a spinner while it works. Never a row, which is a picker's. |
| Tool | A feature with its own guide page, such as Dir, Git, or Compile. Never a kind of tab. |
| Agent | A coding agent (Claude Code, Codex, …) running in a terminal. A managed agent, started with `Agent: New`, has a branch, a worktree, and a mux session of its own; its record is rebuilt from those each time. Never a kind of tab. |

A design doc may add terms for what it plans; use its words for that work, and add them here once built. Stored names kept for compatibility, such as `tool` in the status bar segment or `editor` as the text editor's kind in `keybindings.darl`, stay as they are.

When the user, or any text you are working from, uses a term loosely, work from what is meant and write the right term. If the difference matters, say once which term you used and why ("the saved list is the buffer; its tab is an editor"). Ask only when the meaning is unclear.

## The user guide

The user guide lives in [`docs/guide/`](docs/guide/README.md), one page per tool, as Vim's help is split by topic. Keep it simple: it tells people how to use Winter, not how Winter is built.

- **One page per tool.** A new tool gets its own page, listed in `docs/guide/README.md`. Do not grow a page into a second tool's.
- **Open with what it is and how to reach it.** The first lines say what the tool is for and its key or command.
- **Keys go in a table.** One row per key, a few words for what it does. Then only the notes that change what the user does.
- **Say what people do and see.** Leave out threads, engines, file formats, timers, and other internals; they belong in [`architecture.md`](docs/internals/architecture.md).
- **Plain words, short sentences.** One idea to a bullet. Leave out edge cases unless they would surprise someone.
- **Do not repeat.** Link to the page that covers a thing instead of explaining it twice.
- **Keep it true.** When a change alters a key, a command name, or what a page shows, update its guide page in the same change.

## Tooltips

misty gives cut text its full wording as a tooltip, and drops a tooltip that only repeats its element. Each page's test asserts `misty::testing::unnamed_controls` is empty, so a control with only an icon fails until it has a name. The rest is judgement:

- **Explain what a reader can't decode.** An abbreviation (`RSS`), a bare number (`12:5`, a load average), or a glyph gets a tooltip that says it in words.
- **Say what color alone means.** A state or a level shown only by color gets a tooltip naming it.
- **Name the key.** A control a key also runs says it, in Winter's style: `New Tab (C-S-t)`.
- **Case follows what it is.** A tooltip naming a command is in Title Case, as the command is (`Zoom In`); one describing something is a sentence, with no closing period (`Changed since the last commit`).
- **Never only in a tooltip.** Keyboard users never see tooltips, so anything they need must also show on screen or be reachable another way.
- **Use the shared hooks.** `Element::tooltip` or `item(..).tooltip(..)` on pages, `Page::status_tooltip` and `Page::gutter_tooltip` for editors, `Sign::with_note` in Cherry. Do not draw a tooltip by hand.

## States

A state (asking, waiting, working, running, stopped, done, failed) shows as a symbol, never as a word. An agent's state is one for every agent (`winter agent report`) and one for every view: `App::tab_standing` decides it, and the tab, the Sessions sidebar and gallery, and the status bar all show what it says.

- **A symbol in the state's color.** A tile, a row, or a tab badges its state with a bundled symbol tinted by its theme color (`Warning` waiting, `Busy` working, `Danger` failed), never a word badge such as `waiting`.
- **Its words in the tooltip and to screen readers.** The symbol's name is a sentence (`Waiting, not seen`, `Exited with code 1`) that the tooltip opens with and screen readers say. `Tile::with_badge_icon` does both for a gallery tile.
- **Test it.** A test asserts each state's badge is a symbol, and that every symbol it names is bundled, as the gallery's `test_every_state_badge_names_a_bundled_symbol` does.

## Colors

Every color a tool draws comes from the theme, so a theme file, `settings.darl`, and the Settings page can change all of them.

- **Read it from `Theme`.** A tool never writes a color in its code: no `[u8; 4]` of one, no `Rgb::new` of numbers, no `"#rrggbb"`. A color it needs that the theme lacks is added to `winter-theme`, under its tool's group (`pdf`, `git`) or as a scalar.
- **Name it in both built-in themes.** `dark.darl` and `light.darl` each set it, unless the tool derives it from the theme's own palette when unset, as the git views do from its ANSI colors.
- **Hex, eight digits to see through.** A built-in theme writes a solid color `#rrggbb` and a translucent one `#rrggbbaa`, its last two digits the opacity out of `ff`.
- **Allow only what no theme chooses.** A color fixed by a format (sixel's palette), by contrast (black or white text on a swatch), or by what a thing is (a blank page's white) is allowed in `winter-theme`'s `colors_come_from_the_theme` test, with why.
- **Test it.** That test fails on any other color written in code, and `test_both_presets_define_every_pdf_color` on a PDF color one preset leaves out.

## Hover

Every clickable part lights under the pointer, so the user can see what a click will hit. Only a link gets the hand cursor.

- **One look for every state.** Hover and press are a translucent layer of the foreground over whatever is under the part, so they read on any fill, a selected row's included. misty gives anything with a press handler (`on_press`, `on_pointer_press`) the quiet role's light; give a row, a card, or a tab `Element::role(Role::Item)`. Draw a part of your own through `theme.look(role, interaction)` and `Frame::draw_look`, never a hover color or a mix of your own.
- **A part inside a part lights a step stronger.** Only the innermost part under the pointer is lit; the row around it holds the hover, and stays lit as an item does. Give an inner part its own `Interaction` rather than reusing its container's.
- **Opt out only for a field.** `Element::unlit()` is for a part that answers the pointer another way, as a text field does with its caret.
- **Test it.** Each page's test asserts `misty::testing::unlit_controls` (through `view_tests::unlit` or `control_faults_in`) is empty, next to `unnamed_controls`.

## Keys

A key runs its command only where that command works. Built-in keys live in `crates/base/winter-model/builtin/keybindings.darl`.

- **Bind in the command's context.** A command that works only in some files or tabs binds with a `when` condition naming them (`lang == latex`, `focus == git`), never everywhere. Several of one kind join with `|` (`lang == latex|bibtex`); other either-or is two lines.
- **Plain keys over text are Vim's.** Where text is edited or moved through (the text editor, a terminal's Normal mode, Git's message editor, Dir's rename mode), Vim's keys keep their meaning, `ZZ` and `ZQ` included. What Winter adds there (finish, cancel, save, a window command) is a chord, never a plain key, which the window would take before the text: finish is `C-c C-c` or `C-S-c`, cancel `C-c C-k`, save `C-S-s`. `q` leaves a view and never throws work away.
- **Share a key across contexts, not over them.** Commands may share a key when their contexts never overlap, as SyncTeX forward (LaTeX, BibTeX) and Markdown: Preview Beside (Markdown) share `F6` and `F7`. Outside them the key stays free.
- **Global only if it works everywhere.** A key bound without a condition must do something useful wherever it is pressed.
- **One meaning per key.** A key means the same in every tool and every menu:
  - `x` / `X` throws away what the cursor is on, and asks first: discards a change, deletes a file, a branch, or a container, ends a process, aborts an operation in progress. `X` is the harder form: for good, by force, unmerged. Never `d` or `D` for this; `d` is a diff.
  - `y` / `Y` copies: the short form, then the long one.
  - `]` / `[` steps to the next or previous thing of a kind (an entry, a card); `n` / `N` repeats a search.
  - `M-S-r` (and `C-r`) reads again what the tab shows.
  - `j` / `k` step to the next or previous row or control, and `Down` / `Up` always do the same: a table binding one binds the other (`test_every_vim_step_is_also_bound_to_its_arrow`).
  - In a menu, its own letter again runs its default, as `Z z` stashes everything, and `l` lists.
- **A command's id is its title's words.** The title is `Group: What It Does` in Title Case, the group the feature it belongs to (`Pane: Go to`), with no `…` even when it asks for more. The id is snake_case, read in English order, made only of the title's words, a word's start (`prev`, `dir`), words run together (`sexp`, `fullscreen`), or a plural: `go_to_pane`, `quick_open`, `skim_text`. It never names where the command is built (`editor_`). A title that changes renames the id with it, in every keymap at once (`test_each_command_id_is_made_of_its_title_s_words`).
- **Test it.** A conditional binding has a test that its key runs the command in its context and nothing outside it, as `when.rs` does for `F6`.

## Pages

A page built on misty is one of two kinds, and says which. Neither guesses how many rows fit.

- **Scrolling** (`page(..).scrolling(content)`) for content built in full whose size the page fixes: a form, sections, a dashboard. misty scrolls it; a row the cursor is on takes `Element::keep_in_view`.
- **Filled** (`page(..).filled(content)`) for any list that grows with what the page reads (commands, files, comments, processes, hits), however few rows it holds today: the content holds a `lazy_column` over a `LazySource`, which builds only the rows that show. Its `on_shown` reports them, for the keys that go by the screen (`ListView`'s `Viewport::set_shown`).
- **Never count rows that fit.** No estimate of a row's height or of the bars around a list: misty measures what it lays out.
- **Test it.** `view_tests::drawn` fails on an element that scrolls itself inside a scrolling page (`misty::testing::nested_scrolls`). A filled page's test calls `winter_model::editor::test_support::assert_builds_only_what_shows`, which draws it over a few hundred rows and four times as many and fails when it lays out more elements the second time (`misty::testing::laid_out`). A debug build stops on any container holding more than 500 elements, a list built whole.

## Motions

A motion means the same in every editor, because every cursor over rows moves through one API. The compiler holds most of it: `winter-model` keeps placing a window around a cursor and telling a window its settings to itself.

- **One cursor type.** A cursor over rows is a `RowCursor` from `winter_model::list`, alone or inside a `ListView`. A bare `Viewport` is for a view with no cursor; it cannot be placed around one.
- **Motions through `apply_motion`.** `j`, `k`, paging, and the screen motions go through `RowCursor::apply_motion` or `ListView::apply_motion`, which step a wrapped row's screen rows when `screen-row-motions` is on. `step_rows` is for an action that goes on to the next row, such as marking one, never for a motion.
- **Hand over every viewport.** `Page::visit_viewports` gives the host each `Viewport` the editor draws rows through, an output view's too; the host's `configure_viewports` is the only way the window's settings reach one.
- **Test it.** An editor whose rows can take more than one screen row calls `winter_model::list::test_support::assert_steps_screen_rows` in its tests, with the cursor on such a row.
- **The ends and the paging are the window's.** `C-Home`, `C-End`, `M-S-,`, `M-S-.`, PageUp, and PageDown (`winter_model::editor::NAV_KEYS`) are bound once in `keybindings.darl`, outside terminals, and the window hands each to the focused tab's `Page::navigate` as a `Nav`. Every page implements it, the compiler holding it to that: over a `RowCursor` with `nav.motion()`, a misty scroll with `PageView::navigate`, its scroll with `navigate_by_scroll`, or its own commands, the text editor's being Cherry's. A page with a field or menu holding the keys answers `Ignored`, and the key goes on to it. No page, editor, or extension view binds a navigation key (`test_no_view_binds_a_navigation_key`); an extension view declares the `top`, `bottom`, `page_down`, and `page_up` actions (`NAV_TOP` and the rest) for them.
- **Test it.** A page's tests call `winter_model::editor::test_support::assert_navigates` with the place it reads (its cursor's row, its scroll offset), over more than a screen.

## Search

A search lives in the tab it searches, and the window only reads it, so the status bar and the find card never say what the tab no longer shows.

- **The tab owns it.** A page reports the search it shows through `Page::shown_search` (what it looks for, its direction, which match of how many), and `None` once it ends. The window keeps no copy: `App::shown_search` reads the focused tab each frame, and the status bar and the find card draw only that. A terminal's search is the window's own, since the window runs it.
- **Count once.** A page counts when its search runs or steps, or when its text or cursor moves, never in `shown_search`, which is asked every frame. A list keeps its search in `RowSearch`; the PDF viewer and the text editor keep the count they last worked out.
- **`Esc` ends it everywhere.** `Page::end_search` stops showing the search and keeps its text for `n` and `N`, as Vim's `:nohlsearch` does. The window calls it for an `Esc` the page leaves alone; a page that keeps `Esc` for itself ends its search there too.
- **Test it.** A page that searches calls `winter_model::editor::test_support::assert_shows_search` after a search: it fails on a search not shown or not counted, one that changes when asked again, one still shown after it ends, and an `n` that does not bring it back.

## Passive and lazy

Winter does no work nobody can see the result of. A quiet window costs nothing.

- **Passive: never poll.** React to events: file notifications (`FileWatch` in `winter-base` for one file, Dir's `DirWatch` for a folder, the shared `TreeWatch` over a repository), a job's answer, a key. A timer that reads something again to see whether it changed is a bug; use a watch, and debounce its bursts as those two do.
- **Wake the loop from the thread.** A thread that hands the window work (a channel send, a flag) calls `wake_window()` or its `Waker` right after, and work held back for later names its deadline in `prepare_wait`. The loop has no poll to pick up what nothing woke it for.
- **Lazy: nothing not shown.** A page, editor, or panel view that is not shown sets up no watch, reads nothing, and asks for no tick. The window tells it each time it is shown or stops being shown (`Page::set_shown`, once a frame from `sync_shown`), and it catches up once when shown again. Work already running, such as a build or a search, goes on.
- **Cheap to make.** A constructor stores what it is given; the first read and the first watch wait until it is first shown.
- **Feed only what is shown.** What the window hands a view each frame (an outline, a build's lines) goes only to views shown.
- **The exceptions are live by nature.** The Process and System monitors refresh on a timer while shown, and a mux terminal reached over ssh, or one reconnecting to its server, is read every 16 ms while one is open, since its server's writes wake nothing (`MUX_POLL_INTERVAL`); one on the local server wakes the window instead. The files and folders open tabs show (the text editor's, Dir's, a viewer's) are watched for being there at all, shown or not, since a tab strip shows a file gone (`PresenceWatch`, `Editor::presence_path`): one watch over their folders, told only of files made, removed, or renamed, never of writes. A new exception needs the same reason.
- **Test it.** Anything that watches or ticks has a test that its `next_tick` is `None` while nothing changed and while not shown.
