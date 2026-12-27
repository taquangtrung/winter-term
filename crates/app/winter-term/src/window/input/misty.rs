//! Misty's keys, as Winter's handlers take them: a key as Winter's own
//! [`winter_model::input::Key`]. Winter's key goes back to misty's with
//! [`winter_field::misty_key`].

use misty::{AppContext, Key};

use winter_field::bound_key;

use crate::window::App;

// ========================================================================
// App: keys from misty
// ========================================================================

impl App {
    /// Route a key misty reports pressed (`pressed`) or released, quitting
    /// when the key asked to. A key held down after opening a sequence
    /// auto-repeats; the repeats are the same press, not the next chord of
    /// the sequence.
    pub(in crate::window) fn on_key(
        &mut self,
        key: Key,
        pressed: bool,
        cx: &mut AppContext<'_, crate::window::WindowMessage>,
    ) {
        let repeat = self
            .window
            .as_ref()
            .is_some_and(|window| cx.event_cx(window.id()).is_key_repeat());
        if pressed && repeat && self.input.is_sequence_pending() {
            return;
        }
        // Windows-only: drop a key that raced ahead of the window's own
        // focus-gain notification (see `is_pre_focus_key_leak`).
        #[cfg(target_os = "windows")]
        if super::keys::is_pre_focus_key_leak(pressed, self.input.focus.window) {
            return;
        }
        let Some(key) = bound_key(key) else {
            return;
        };
        if self.route_key(pressed, key) {
            self.quit(cx);
        }
    }
}
