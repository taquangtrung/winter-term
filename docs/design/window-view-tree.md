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

## Risks to check first

- **Drawing speed.** A frame of a terminal at full speed must cost what it costs today. The custom element must hand the grid to Winter's renderer whole, without per cell elements, and a rebuild of the tree must not run when only a terminal's text changed. Measure with `misty::bench` before and after the panes move.
- **Key routing.** Keys reach Winter's keymap before misty's focus order. Check that a modal overlay's trap can leave the keys Winter binds to the window (`Overlay::keys_to_app` exists for this) without misty taking `Tab` or `Esc` first where Winter means otherwise.
- **The size.** This is the largest change to the window since misty came in. Each step lands with the workspace tests passing.

## Build

1. misty: `Overlay::over_element`, with tests in misty.
2. misty: popovers reporting why they closed, with tests in misty.
3. Winter: measure a frame today; move the panes and strips into a tree with the grid as a custom element; measure again.
4. Winter: the Floating Terminal as an overlay of the root.
5. Winter: every popup as an overlay of its owner in one pass; delete the slot and the placement code.

## As built

- **Step 1** (misty `2aa2c3a`): `Overlay::over_element`.
- **Step 2** (misty `0d4583f`): `Overlay::on_dismiss`, hearing a `Dismissal` (`Escape`, `PressOutside`), for a modal layer rather than a popover. A layer's root fills the window, so a press counts as outside when it lands on none of the layer's controls and none of its boxed containers (a background or a border, as a card has). The press goes no further; a popup that passes it on, as the Floating Terminal does, needs that added.
- **Baseline for step 3,** `bench_frame_terminal_panes` in a release build on 2026-12-14: one pane still, CPU 0.74 ms (max 0.99), with the GPU 4.20 ms; four panes still, CPU 0.99 ms (max 1.20), with the GPU 3.71 ms; four panes with a line turning, CPU 0.85 ms (max 1.28), with the GPU 3.59 ms.

## Testing

- misty: a layer `over_element` lands inside its element's rectangle, nested layers inside theirs, and a layer goes when its element does.
- Winter: each popup's owner (as `test_a_picker_belongs_to_the_floating_terminal_it_is_about_and_goes_with_it` does today), and that closing an owner closes its popups and gives the focus back.

## Open questions

- Whether the status bar and the panels move in step 3 or stay hand drawn until a later pass.
