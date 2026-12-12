//! What terminal tabs offer over their scrollback: blocks and their native
//! text, the marks their commands leave beside the grid, modes and visual
//! selection, Vim edits on the prompt, next-error, cursor navigation and
//! search, the pointer, the flash a yank leaves, and the Floating Terminal.

pub(crate) mod blocks;
pub(in crate::window) mod broadcast;
pub(in crate::window) mod command_marks;
pub(crate) mod errors;
pub(in crate::window) mod floating;
mod floating_strip;
pub(in crate::window) mod header;
pub(crate) mod modes;
pub(crate) mod navigation;
pub(in crate::window) mod notice;
pub(crate) mod pointer;
pub(in crate::window) mod prompt_actions;
pub(in crate::window) mod prompt_edit;
pub(crate) mod visual;
pub(in crate::window) mod yank_flash;
