//! Where input goes: each key press routed through the layers that may claim
//! it, the pointer routed to what lies under it, the overlay holding the
//! keyboard, multi-key sequences and the key hint, action dispatch,
//! which tab has focus, input-method composition, and describing a key
//! rather than running it.

pub(crate) mod actions;
pub(in crate::window) mod confirm;
pub(in crate::window) mod describe;
pub(crate) mod focus;
pub(in crate::window) mod ime;
pub(in crate::window) mod key_tables;
pub(crate) mod keys;
pub(in crate::window) mod misty;
pub(in crate::window) mod mouse;
pub(crate) mod overlay;
pub(in crate::window) mod scrollbars;
pub(crate) mod sequence;
