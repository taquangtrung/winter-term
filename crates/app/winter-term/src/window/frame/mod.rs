//! Composing each frame for the renderer: the panes' cell grids and view state,
//! the palette and key-hint popups, the canvas's images, and the blink clock
//! that times carets and blinking text.
//! Misty does the drawing itself, from what [`crate::render`] resolves.

pub(in crate::window) mod action_menu;
pub(crate) mod blink;
pub(crate) mod canvas;
pub(crate) mod compose;
pub(in crate::window) mod date_picker;
pub(in crate::window) mod dialog;
pub(in crate::window) mod find;
pub(in crate::window) mod floating_editor;
pub(in crate::window) mod frame_grid;
pub(in crate::window) mod inspect;
pub(in crate::window) mod key_hint;
pub(in crate::window) mod menus;
mod overlays;
pub(in crate::window) mod page_views;
pub(in crate::window) mod pane_popups;
pub(in crate::window) mod panel_focus;
pub(in crate::window) mod panes;
pub(in crate::window) mod popups;
pub(in crate::window) mod text_editors;
pub(in crate::window) mod title_bar;
pub(in crate::window) mod token_card;
pub(in crate::window) mod toolbar;
pub(in crate::window) mod view_tree;
