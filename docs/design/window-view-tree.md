# Window view tree design

This document is the design for drawing Winter's window, not only its pages, as a misty view tree, so every popup is a misty overlay of the element it belongs to. Decided 2026-12-14. [architecture.md](../internals/architecture.md) describes the code as it stands.

## Problem

Winter's pages are misty views, but the window around them is drawn by hand. `App::render_frame` (`window/frame/compose/mod.rs`, about 1,750 lines) lays out the panes, strips, headers, the Floating Terminal and every popup itself, and the popups live in one slot, `WindowParts::overlay: Option<Overlay>`. So Winter keeps its own copy of what misty's view layer already does:

- **Where a popup goes.** Each picker records an `Owner` when it opens (`input/overlay.rs`), and `picker_placement` turns it into a rectangle. Dialogs, questions, galleries and the date picker each work out their own place.
- **What a popup goes with.** Putting the Floating Terminal away closes the picker about it because `hide_floating_terminal` checks; closing a tab drops its popup because `drop_overlay_of` checks.
- **Focus and stacking.** Which pane is drawn active, where keys go while a popup shows, and what is drawn over what are decided in `focus.rs`, `active_pane`, and the order of calls in `render_frame`.

misty's view layer has all three: an element carries `Overlay` layers (`Element::overlay`), each shown only while its element shows, drawn after the base tree in order, a modal one a focus trap that gives the focus back when it goes, tooltips over everything (`misty/src/view/store.rs`). Each fix to Winter's copy, such as Skim drawn over the wrong tab, is a fix misty already made.

## Principles

- **A popup is an overlay of what it belongs to.** A picker about a pane is an overlay of that pane's element; one asked by an action menu, of the card. When the owner stops showing, so does the popup. Nothing checks.
- **misty decides placement, stacking, focus and closing.** Winter says what owns what and how a popup sits on it.
- **Winter keeps its rules.** Answering an editor's unanswered question, the queue of waiting dialogs, and bringing back the Floating Terminal when a picker about the panes is put away are Winter's, run from misty's close events.
- **The cell grid stays Winter's.** Terminals and the text editor are drawn by Winter's renderer, embedded as custom elements. Nothing gets slower.
- **Nothing the user sees changes,** but for the bugs this removes.

## Approach

### misty: overlays placed on their element

Today every layer is laid out over the whole window (`ViewStore`'s layout runs each layer's root in `bounds = area`). A layer gains a placement over the element that carries it:

- `Overlay::over_element()`: the layer is laid out in its element's rectangle rather than the window's. Centering, docking at the foot and filling are then the layer's own content's alignment, as they are anywhere in a tree.
- A layer's element is laid out before the layer (layers are flattened breadth first, after the base tree), so its rectangle is known when the layer is laid out.

### misty: popovers that say why they closed

A non-modal layer the user puts away by clicking elsewhere or with `Esc`, as `FocusTree::open_popover` already does for widgets, reported to the app with why it went (`Esc`, a press outside, its element gone), so the app can answer what waited on it.

### Winter: the window as a tree

- **Panes** are elements of a split tree, as misty's `split` already lays out, each its strip, header, and content. A terminal's or the text editor's content is a `custom` element drawing through Winter's renderer, the way pages already embed through `ViewHost`.
- **The Floating Terminal** is an overlay of the window's root, its pickers overlays of it.
- **Popups** are overlays of their owners: pickers, dialogs, questions, galleries, the date picker, the action menus' lists. `WindowParts::overlay`, `Owner`, `picker_placement` and the placement code in `render_frame` are deleted.

### What stays as it is

The keymap and Vim modes see every key first, as now: the window hands misty only what its keymap leaves, as `ViewHost::handle` already allows. Saved sessions, keys, commands and the guide do not change.

### Fields

Decided 2026-12-14: a popup's text field is misty's `TextField`, and what Winter's field (`winter_field::Field`, a one-line Cherry document edited with Cherry's Emacs keys) does that misty's lacks is added to misty's first, so nothing is lost. Compared on 2026-12-14:

- **Both have:** typing, Backspace and Delete; Home, End, the arrows, and word motions; `C-a`, `C-e`, `C-b`, `C-f`, `C-d`, `C-h`, `C-k`, `C-t`, `C-u`, `C-w`, `C-y`, `M-b`, `M-f`, `M-d`, `M-y`, `C-<bs>` and `M-<bs>`, kills joined on a kill ring; the clipboard; undo.
- **Only misty's:** Shift selection, the pointer placing the caret and selecting, the primary selection, input method composition, redo, the proportional font.
- **Only Winter's, to add to misty's field:** `M-t` (transpose words); `M-u`, `M-l`, `M-c` (case to the end of the word); `M-m`, `M-<`, `M->`; `M-SPC` (one space); the region (`C-SPC` sets the mark and motions grow it, `C-w` kills it and `M-w` copies it, `C-x C-x` swaps the ends, `C-g` drops it); the prefix argument (`C-u`, `M-` and a digit) giving a count; `C-/` and `C-_` as undo; `C-v` and `C-q` typing the next key as itself.
- **Only Winter's, for the dialog or the app rather than the field:** `C-g` withdrawing the answer as Esc does; one kill ring shared by every field of the window; each copy reported (`EditOutcome::Yank`) for the window's clipboard history.

`C-u` means kill to the start in misty's field and the prefix argument in Cherry's; misty's meaning stays, as a text field's, and the prefix argument comes as `M-` and a digit only. The Rows field (wdired's names, grep's lines) is not a popup's and stays Winter's.

## Risks to check first

- **Drawing speed.** A frame of a terminal at full speed must cost what it costs today. The custom element must hand the grid to Winter's renderer whole, without per cell elements, and a rebuild of the tree must not run when only a terminal's text changed. Measure with `misty::bench` before and after the panes move.
- **Key routing.** Keys reach Winter's keymap before misty's focus order. Check that a modal overlay's trap can leave the keys Winter binds to the window (`Overlay::keys_to_app` exists for this) without misty taking `Tab` or `Esc` first where Winter means otherwise.
- **The size.** This is the largest change to the window since misty came in. Each step lands with the workspace tests passing.

## Build

Decided 2026-12-14: popups move first, then the panes, so the window is never half moved and the cell grid is touched only once the tree around it works.

1. misty: `Overlay::over_element` (done).
2. misty: `Overlay::on_dismiss` (done).
3. misty: `Overlay::over_rect`, a layer placed at a rectangle the app gives, for anchors while the panes are still drawn by hand.
4. Winter: the window's view tree, its base the panes as drawn today, an anchor layer at each pane and at the Floating Terminal, and every popup an overlay of its anchor, kind by kind (pickers, then dialogs and questions, then the gallery and the date picker), deleting each kind's slot, placement, draw call, and input step as it lands.
5. misty: `split` drawing the ratio the app gives and reporting a drag, so Winter's layout stays the one model of the panes.
6. Winter: the panes, strips, headers, and status bar move into the tree, each anchor replaced by its pane's element, the grid a custom element; measured against the baseline before it lands.
7. Winter: what is left of `draw_window` and `handle_input` is deleted.

The anchors of step 3 are scaffolding step 6 removes.

## As built

- **Step 1** (misty `2aa2c3a`): `Overlay::over_element`.
- **Step 2** (misty `0d4583f`): `Overlay::on_dismiss`, hearing a `Dismissal` (`Escape`, `PressOutside`), for a modal layer rather than a popover. A layer's root fills the window, so a press counts as outside when it lands on none of the layer's controls and none of its boxed containers (a background or a border, as a card has). The press goes no further; a popup that passes it on, as the Floating Terminal does, needs that added.
- **Step 3** (misty `5490909`): `Overlay::over_rect`. An anchor is an empty element in a layer over the rectangle; it takes no press, so the panes under it still get theirs, and its own layers are placed over it with `over_element`.
- **Step 4, dialogs without a field** (`38d7d427`; misty `3668d05` added `Dialog::width` and `Dialog::focus`): confirmations and error reports are a modal layer of the window's tree (`window/frame/view_tree.rs`), over the asking card with `over_rect`, else the window. Their buttons call `click_dialog_button` and Esc calls `dialog_key`, so each kind still answers as before; the overlay slot stays their state. The tree takes the input first while one is up.
- **Fields in misty** (misty `a678fcd`, `48ee95d`): misty's field has every key in the list above but `C-v` and `C-q`, which are dropped: `C-v` is misty's paste, and a one-line field keeps no control character to type. A count comes from `M-` and digits. The kill ring is one per thread, so every field of the window shares it; `SystemClipboard::take_copied` hands the window what the fields copied, for its clipboard history; a dialog's `C-g` closes it as Esc does where the app takes the Emacs keys. `Dialog::masked` hides a password.
- **Step 4, dialogs with a field:** questions (but a search, typed in the find card), the sudo password, an extension's secret, and a new theme's name are a modal layer of the tree too, misty's field editing the text in the overlay through `on_change`, with a Cancel and an OK when the question has no buttons of its own. The keys the dialog leaves go to `HostedView::key`, which answers Enter and walks a question's earlier answers with Up and Down through `dialog_key`, and takes every other key, so no chord gets past a dialog. The hand-drawn dialog (`OpenDialog`, `draw_dialog`, `point_at_dialog`) is gone, and with it the dialog view's caret and key list: `InputView::field` says what is typed and whether it is masked. The password, secret, and theme name overlays hold their text as a `String`, and each kind is answered by one function (`answer_prompt`, `answer_password`, `answer_secret`, `create_named_theme`) rather than a key handler; `handle_prompt_key` is left for a search, typed in the find card's `winter_field::Field`, and a query replace. The tree reads the dialog from the overlay again on each input, so a key that opens or answers one before the next frame meets the dialog the state now has. The question tests type through the tree (`view_tree::test_support`).
- **Step 4, the gallery and the date picker:** both are layers of the tree, built from their overlay by `App::tree_layer`, the one place that picks the popup up, so each further kind is one more arm there. The gallery's `Overview` is the overlay's state and its own `PageView` host is gone; a chosen tile opens through `open_gallery_tile`. The date picker is misty's `DatePicker` in a `custom` element, which keeps the calendar across rebuilds, answered through `answer_date_picker`. Each takes every key and every pointer event while up, but a press on the window's edge. Their own draw, input, and wake-up calls in the event loop are gone.
- **Step 4, the pickers:** the open picker is a layer of the tree too, misty's quick pick in a `held` element: the window keeps it (`PickerOverlay::quick`, shared with the tree, which holds it only weakly), so a session put away is taken back whole to resume. `dress_picker` hands it its placement, colors, icons, and panel before the tree draws; the tree hands it the pointer, a click outside putting it away. Its keys skip the tree: the window's chords come first, then the picker's own table, and `press_in_picker` goes through the tree as the window does. The window steps its session itself (`stepped_by_app`). `draw_picker` and `point_at_picker` are gone; placement by owner stays in `picker_placement` until the anchor layers land.
- **Step 4, the find card:** a layer of the tree over the pane being searched, misty's `FindCard` in a `held` element that `dress_find` fills before the tree draws. It is not modal: it takes the pointer over the card, and every other press goes on to the window. The search is typed on it: the window's keys queue for it (`type_on_find`) and reach it at the end of the input, with the window's clipboard. `draw_find` and the hand-made hit test in the pointer path are gone.
- **Step 4, the key hint:** misty's paged popup in a `held` element, a modal layer of the tree: it takes every pointer event while it shows, a click outside putting it away, and its keys go on to the window, whose keymap reads the prefix. `dress_tree` fills every popup the window keeps itself (the picker, the find card, the key hint) before the tree draws, and the tests' `view_tree::test_support::draw` does the same. A key skips the tree unless the gallery, the date picker, or a dialog is up (`keys_go_to_window`). `draw_key_hint` and `point_at_key_hint` are gone.
- **Step 4, the action menu:** its card is misty's `ActionMenu` in a `held` element, a modal layer of the tree over the pane it belongs to (`over_rect`), filled by `dress_action_menu`. A click on a row types its key, the row under the pointer is selected, and a press outside the card puts the menu away, through the card's own `Closed` inside the pane and `on_dismiss` outside it. Its keys go on to the window and the tab. `draw_action_menu` and `point_at_action_menu` are gone.
- **Step 4, the notice cards:** misty's `toasts` element in a layer over the main area under the tab strips, not modal, started from Winter's cards with their severity icons (misty `0b0db00`, `Toasts::cards`). Misty holds, dismisses, and expires the toasts on the window's notifier; a click on a card opens the history and Cancel stops a task. Winter's own cards widget, its draw, pointer, and wake-up calls are gone.
- **Step 4, the token card:** a layer of the tree, misty's `canvas` painting the card hung by the cursor; it takes no pointer, so every press goes on under it. `draw_token_card` is gone.
- **Step 4, the Floating Terminal and the pane popups:** both are paint-only layers of the tree (`canvas`), the pane popups (the completion list, the info card, a toolbar's drop list) under the Floating Terminal, which covers them as it did. The Floating Terminal's project strip and close button sit behind cells, so the layer draws them through a shared borrow; the window still hands them the pointer.
- **Step 5:** misty's `split` already draws the ratio the app gives and reports a drag (`Split::on_resize`). Winter does not use it for the panes: its layout snaps each pane to the cell grid and sizes each terminal from that, which a second split's rounding would not match. Each part is drawn where Winter's layout puts it.
- **Step 6, drawing:** every part of the window draws from the tree, as layers in the order they were drawn by hand: the panes' cells, pictures, scrollbars, and spinners first, then the text editors, the toolbars, the title bar, the strips, the page views, the status bar, the separators, the pane popups, the Floating Terminal, the popups of step 4, the menus, the tooltip, and the window's outline. A tab's page sits behind a `RefCell` (an editor's buffer too, with the view it has loaded), so `OpenTabs::page_to_draw` loads and draws one through a shared borrow; the title bar, strips, status bar, menus, tooltip, and toolbar hits sit behind cells too. `dress_tree` brings each in step with the last frame before the tree draws, and `draw_window` is left with working out the frame, `dress_tree`, and `draw_view_tree`. A page view is clipped to its pane, which ends the launcher drawing past its pane and its title over the title bar.
- **Step 6, measured** with `bench_frame_terminal_panes` in a release build on 2026-12-14, on the software GPU (lavapipe), against the commit before the parts moved (`560a5b83`), three runs each: CPU 0.90 to 1.07 ms before and 1.02 to 1.10 ms after for one pane, 0.95 to 1.18 ms and 1.11 to 1.47 ms for four panes still, with the GPU 5.5 ms against 5.4 ms and 7.9 to 8.2 ms against 7.8 to 10.6 ms. The runs overlap but for one slow first run after the change; the GPU's share is unchanged.
- **Step 7, the input** (misty `9396a65`): an element can stand for one of the app's own parts (`Element::app_region`), and `ViewHost::app_regions_at` names the parts under a point as the last frame stacked them, top first, none under a modal layer. Each window part's layer is marked as its `WindowPart` (the menus, the Floating Terminal, the status bar, the page views, the strips, the title bar, the text editors), and `offer_to_window_parts` hands them the input the tree's popups leave, in that order, through each part's own input code with the app in hand, so a part still says whether it takes an input. The hand-written order in `handle_input` is gone: the order the tree draws in is the order the input goes in. The title bar still has the pointer moving first, to light its buttons and switch the open menu, and what no part takes goes on to the window's keys and pointer as before.
- **The status bar, misty's element** (misty `c43167a`): the bar is misty's `status_bar` element, set in Winter's smaller UI font, on the terminal's background, with its icons, and a tooltip for each part (`StatusBar::tip`), built with the line each frame (`DrawnStatus`). misty lights its parts, shows their tooltips, turns the progress spinner, and hands back the clicks; Winter's own hit testing, hover state, and status tooltips are gone. It stays a window part (`WindowPart::StatusBar`) whose turn hands the input to the tree, so what stacks over it still comes first, and the tree is told the pointer left when it moves on to another part.
- **What stays:** Winter's layout is the one model of the panes, so a popup is placed over the rectangle its owner was drawn at (`over_rect`), worked out by `picker_placement` and the anchors, rather than over a pane element of misty's split; and `Owner` stays, since it says which tab a popup is about. One rule reads it (`follow_popup_owner`, before each input and each frame): a popup whose tab is gone is dropped, and a picker whose tab is out of sight (a Floating Terminal put away, a tab brought in front of it) is put away as Esc would, so no caller checks for it by hand.
- **Baseline for step 6,** `bench_frame_terminal_panes` in a release build on 2026-12-14: one pane still, CPU 0.74 ms (max 0.99), with the GPU 4.20 ms; four panes still, CPU 0.99 ms (max 1.20), with the GPU 3.71 ms; four panes with a line turning, CPU 0.85 ms (max 1.28), with the GPU 3.59 ms.

## Testing

- misty: a layer `over_element` lands inside its element's rectangle, nested layers inside theirs, and a layer goes when its element does.
- Winter: each popup's owner (as `test_a_picker_belongs_to_the_floating_terminal_it_is_about_and_goes_with_it` does today), and that closing an owner closes its popups and gives the focus back.

## Open questions

- Whether the status bar and the panels move in step 3 or stay hand drawn until a later pass.
