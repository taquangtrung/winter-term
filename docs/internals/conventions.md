# Conventions

The full form of the rules in [`AGENTS.md`](../../AGENTS.md): the APIs each rule goes through, the reasons behind it, and the tests that hold it. Read the section for the area you change.

## Vocabulary notes

What the terms in `AGENTS.md` mean in more detail.

- **Terminal.** Its program, screen, and scrollback are its buffer, shown in one tab at a time, never two at once, since its program draws for one screen size.
- **Floating Terminal.** In no pane, and of no project. Its tabs are plain terminals; its keys are in [the terminal guide](../guide/terminal.md#floating-terminal).
- **Buffer.** An editor's is shared by every tab showing it; a terminal's is shown by one tab at a time. Buried when its last tab closes. A page has none.
- **Shown.** A tab behind another in its strip, zoomed out of sight, or buried is not shown. A panel is shown when the user has it open.
- **Header.** Made of **segments**: its **path** (never "breadcrumbs"), the names of its columns, a summary of what it shows, and the **controls** that change how it lays out, at its right end. A header with a **title** is drawn **big**, the title in large type under the rest, for a view read at a glance whose title is what it shows (the month in Calendar, the day in Today). A tool worked in (Dir, Git, an editor, a list) keeps the **thin** header. Never a toolbar, which replaces it.
- **Action menu.** Lists the actions to choose from, each with a key, and the switches that change what they do (Git's commit menu, Dir's `a`). It stays until an action is chosen or `Esc`. Never a key hint, which shows by itself after a pause, and never "transient", Magit's name.
- **Agent.** A managed agent's record is rebuilt each time from its branch, worktree, and mux session.
- **Stored names.** Names kept for compatibility, such as `tool` in the status bar segment or `editor` as the text editor's kind in `keybindings.darl`, stay as they are.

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

- **A symbol in the state's color.** A tile, a row, or a tab badges its state with a bundled symbol tinted by its theme color (`Warning` waiting, `Busy` working, `Danger` failed), never a word badge such as `waiting`. A tile whose spinner turns leaves its symbol out, since the spinner says the same.
- **A file not on disk is the exception.** Its tab's title is struck through instead, and the tooltip says `not on disk`.
- **Its words in the tooltip and to screen readers.** The symbol's name is a sentence (`Waiting, not seen`, `Exited with code 1`) that the tooltip opens with and screen readers say. `Tile::with_badge_icon` does both for a gallery tile.
- **Test it.** A test asserts each state's badge is a symbol, and that every symbol it names is bundled, as the gallery's `test_every_state_badge_names_a_bundled_symbol` does.

## Status bar segments

A tool's segment that opens with a word is capitalized (`Line 128`, `File 2/5`), to show where it starts. A position says what it counts, never bare numbers; the text editor's `12:5` is the exception.

## Colors

Every color a tool draws comes from the theme, so a theme file, `settings.darl`, and the Settings page can change all of them.

- **Read it from `Theme`.** A tool never writes a color in its code: no `[u8; 4]` of one, no `Rgb::new` of numbers, no `"#rrggbb"`. A color it needs that the theme lacks is added to `winter-theme`, under its tool's group (`pdf`, `git`) or as a scalar.
- **Name it in both built-in themes.** `dark.darl` and `light.darl` each set it, unless the tool derives it from the theme's own palette when unset, as the git views do from its ANSI colors.
- **Hex, eight digits to see through.** A built-in theme writes a solid color `#rrggbb` and a translucent one `#rrggbbaa`, its last two digits the opacity out of `ff`.
- **Allow only what no theme chooses.** A color fixed by a format (sixel's palette), by contrast (black or white text on a swatch), or by what a thing is (a blank page's white) is allowed in `winter-theme`'s `colors_come_from_the_theme` test, with why.
- **Test it.** That test fails on any other color written in code, and `test_both_presets_define_every_pdf_color` on a PDF color one preset leaves out.

## Text sizes

Text is read at full size and labeled at one small size, so a size always means the same thing.

- **Full size for what is read.** Messages, paths, descriptions, details, rows, and events. Set what matters less in `Muted`, never smaller.
- **90% for labels.** Section titles, counts in pills, weekdays, the status bar, and tooltips: `SMALL_TEXT_SCALE` in the app, `0.9em` in a page's style sheet. An `em` inside a smaller element shrinks again, so set `1em` there.
- **Larger for titles only,** such as a big header's.
- **misty sets the exceptions.** Counts on a tab's badge are sized to fit it, and subscripts and superscripts are 80%.
- **Test it.** `winter-theme`'s `text_keeps_to_two_sizes` test fails on any other smaller size written in code.

## Hover

Every clickable part lights under the pointer, so the user can see what a click will hit. Only a link gets the hand cursor.

- **One look for every state.** Hover and press are a translucent layer of the foreground over whatever is under the part, so they read on any fill, a selected row's included. misty gives anything with a press handler (`on_press`, `on_pointer_press`) the quiet role's light; give a row, a card, or a tab `Element::role(Role::Item)`. Draw a part of your own through `theme.look(role, interaction)` and `Frame::draw_look`, never a hover color or a mix of your own.
- **A part inside a part lights a step stronger.** Only the innermost part under the pointer is lit; the row around it holds the hover, and stays lit as an item does. Give an inner part its own `Interaction` rather than reusing its container's.
- **Opt out only for a field.** `Element::unlit()` is for a part that answers the pointer another way, as a text field does with its caret.
- **Test it.** Each page's test asserts `misty::testing::unlit_controls` (through `view_tests::unlit` or `control_faults_in`) is empty, next to `unnamed_controls`.

## Selection

A selected row, card, or tile dims while its pane or panel does not have the keyboard, so it stays in sight but plainly not where the keys go.

- **Draw it in the selection tokens.** A view's selected row is `ThemeToken::SelectedRow` and its selected outline `ThemeToken::SelectedBorder`, never the accent. The window draws a view without the keyboard in `render::unfocused`, which turns both gray, so the view does nothing of its own. Draw the cards around a selected one flat, on the background: a filled card beside it hides the gray.
- **On the cell grid, the cursor's row.** A page drawn on the cell grid marks its selected row as the cursor's line, which washes in `inactive_cursor_line_bg` in a pane without the keyboard.
- **Text selection stays.** Selected text keeps its color in an unfocused view.
- **Test it.** A view with a selection asserts `misty::testing::undimmed_selection` is false (through `view_tests::undimmed`); `control_faults_in` asserts it for every panel view with a row selected.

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
  - `M-S-r` reads again what the tab shows: `Tab: Read Again`, which a page answers through `Page::read_again`, never by binding the key itself.
  - `j` / `k` step to the next or previous row or control, and `Down` / `Up` always do the same: a table binding one binds the other (`test_every_vim_step_is_also_bound_to_its_arrow`).
  - In a menu, its own letter again runs its default, as `Z z` stashes everything, and `l` lists.
- **A command's id is its title's words.** The title is `Group: What It Does` in Title Case, the group the feature it belongs to (`Pane: Switch to`), with no `…` even when it asks for more. The id is snake_case, read in English order, made only of the title's words, a word's start (`prev`, `dir`), words run together (`sexp`, `fullscreen`), or a plural: `switch_to_pane`, `quick_open`, `skim_text`. It never names where the command is built (`editor_`). A title that changes renames the id with it, in every keymap at once (`test_each_command_id_is_made_of_its_title_s_words`).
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
- **One rule for case.** Match through `winter_model::search::match_spans`, or ask `ignores_case`, so the find card's case button holds for the page. A page that cannot follow it says what it does through `Page::own_search_case`.
- **`Esc` ends it everywhere.** `Page::end_search` stops showing the search and keeps its text for `n` and `N`, as Vim's `:nohlsearch` does. The window calls it for an `Esc` the page leaves alone; a page that keeps `Esc` for itself ends its search there too.
- **Test it.** A page that searches calls `winter_model::editor::test_support::assert_shows_search` after a search: it fails on a search not shown or not counted, one that changes when asked again, one still shown after it ends, and an `n` that does not bring it back.

## Passive and lazy

Winter does no work nobody can see the result of. A quiet window costs nothing.

- **Passive: never poll.** React to events: file notifications (`FileWatch` in `winter-base` for one file, Dir's `DirWatch` for a folder, the shared `TreeWatch` over a repository), a job's answer, a key. A timer that reads something again to see whether it changed is a bug; use a watch, and debounce its bursts as those two do.
- **Wake the loop from the thread.** A thread that hands the window work (a channel send, a flag) calls `wake_window()` or its `Waker` right after, and work held back for later names its deadline in `prepare_wait`. The loop has no poll to pick up what nothing woke it for.
- **Lazy: nothing not shown.** A page, editor, or panel view that is not shown sets up no watch, reads nothing, and asks for no tick. The window tells it each time it is shown or stops being shown (`Page::on_shown` and `Page::on_hidden`, once a frame from `sync_shown`), and it catches up once when shown again. `on_shown` is required, so every page says what being shown again means for it. A watch lives in a `ShownWatch`: `hide` lets it go and remembers that, and `show` watches again and answers `Freshness::Stale` when a read is due, a result the compiler will not let a page ignore. A raw `Option` of a watch fails `pages_hold_their_watches_in_a_shown_watch`. Work already running, such as a build or a search, goes on.
- **Cheap to make.** A constructor stores what it is given; the first read and the first watch wait until it is first shown.
- **Feed only what is shown.** What the window hands a view each frame (an outline, a build's lines) goes only to views shown.
- **The exceptions are live by nature.** The Process and System monitors refresh on a timer while shown, and a mux terminal reached over ssh, or one reconnecting to its server, is read every 16 ms while one is open, since its server's writes wake nothing (`MUX_POLL_INTERVAL`); one on the local server wakes the window instead. The files and folders open tabs show (the text editor's, Dir's, a viewer's) are watched for being there at all, shown or not, since a tab strip shows a file gone (`PresenceWatch`, `Editor::presence_path`): one watch over their folders, told only of files made, removed, or renamed, never of writes. A new exception needs the same reason.
- **Test it.** Anything that watches or ticks has a test that its `next_tick` is `None` while nothing changed and while not shown. Anything that watches calls `test_support::assert_catches_up_when_shown`: hidden, changed under, and shown again, it reads the change.
