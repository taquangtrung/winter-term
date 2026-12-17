//! The Floating Editor (`docs/design/floating-editor.md`): a card over the
//! middle of the window where text is written for one purpose, with every
//! key of the text editor, and sent with `C-c C-c`. The card is misty's
//! floating panel; its body is a draft (`TextEditor::draft`) drawn as the
//! text tabs are, taking every key, so `Esc` stays Vim's and never closes
//! it. Sent, the text goes where it was asked for; kept or put away by the
//! window, it waits in its draft file for the next card of its purpose.

use std::cell::RefCell;
use std::time::Instant;

use misty::view::{Overlay as Layer, button, canvas, floating, overlay};
use misty::widgets::ButtonVariant;
use misty::{Element, Key as MistyKey, Rect};
use winter_ext_api::PickerId;
use winter_field::winter_key;
use winter_model::editor::{Editor as _, EditorOutcome, Page as _};
use winter_model::input::{Key, KeyCode};
use winter_text::{DraftEnd, TextEditor};

use crate::window::App;
use crate::window::TabId;
use crate::window::frame::text_editors::highlight_styles;
use crate::window::input::overlay::Overlay;
use crate::window::notice::WindowNotice;
use crate::window::picker::sources::{ExtensionChoice, PickerLink};

// ========================================================================
// Constants
// ========================================================================

/// The folder of the state directory the drafts are kept in.
const DRAFTS: &str = "drafts";

/// The draft every agent's prompt is written in: one, since a prompt kept
/// half-written is as likely meant for the next agent.
const AGENT_PROMPT_DRAFT: &str = "agent-prompt";

/// The card's size, in logical pixels, until the user moves or sizes it.
const WIDTH: f32 = 640.0;
const HEIGHT: f32 = 320.0;

/// The smallest the user may size it.
const MIN_WIDTH: f32 = 320.0;
const MIN_HEIGHT: f32 = 160.0;

/// The room between the card's line and the draft, in logical pixels: as
/// a popup's title sits in from its line across, and a footer's buttons
/// down.
const TEXT_INSET_X: f32 = 10.0;
const TEXT_INSET_Y: f32 = 8.0;

/// The footer's buttons, each with its tooltip naming its keys.
const KEEP_LABEL: &str = "Keep";
const KEEP_TIP: &str = "Put away, keeping the text for next time (C-c C-k)";
const SEND_LABEL: &str = "Send";
const SEND_TIP: &str = "Send (C-c C-c)";

/// What screen readers call the card's text.
const TEXT_NAME: &str = "Text";

/// The id the card's text is known by in the view tree, to give it the
/// keyboard as the card opens.
const TEXT_ID: &str = "floating-editor-text";

// ========================================================================
// Data Structures
// ========================================================================

/// The Floating Editor while it shows.
pub(in crate::window) struct FloatingEditor {
    /// Where the user moved or sized the card, if they did.
    place: Option<Rect>,
    /// What the text is for, told it once sent.
    purpose: Purpose,
    /// The draft being written, drawn in the card's body.
    text: RefCell<TextEditor>,
    /// When the draft next asked to be ticked.
    tick_at: Option<Instant>,
    /// What the card is headed by.
    title: String,
}

/// What the Floating Editor's text is for.
pub(in crate::window) enum Purpose {
    /// A prompt for the agent in this terminal tab, pasted and run there.
    AgentPrompt(TabId),
    /// An extension's `ask_text`, answered as its picker's choice.
    Extension {
        /// What it was asked through, held so it is not closed while the
        /// card shows.
        _link: PickerLink,
        /// The extension picker it answers for.
        picker: PickerId,
    },
}

// ========================================================================
// App: the Floating Editor
// ========================================================================

impl App {
    /// Open the Floating Editor titled `title` for `purpose`, on the draft
    /// named `draft`: holding the text kept there, else `initial`.
    /// Open the card for a prompt to the agent in the terminal tab `tab`,
    /// titled with the tab; says so when no agent runs there.
    pub(in crate::window) fn write_agent_prompt(&mut self, tab: TabId) {
        if self.tab_standing(tab).is_none() {
            return self.notify(WindowNotice::NotAnAgent);
        }
        let title = format!("Prompt for {}", self.tab_title(tab));
        self.open_floating_editor(&title, "", AGENT_PROMPT_DRAFT, Purpose::AgentPrompt(tab));
    }

    pub(in crate::window) fn open_floating_editor(
        &mut self,
        title: &str,
        initial: &str,
        draft: &str,
        purpose: Purpose,
    ) {
        let Some(path) = crate::config::state_file(&format!("{DRAFTS}/{draft}.md")) else {
            return;
        };
        let mut text = match TextEditor::draft(path, initial) {
            Ok(text) => text,
            Err(error) => {
                self.notify(WindowNotice::DraftFailed(error.to_string()));
                return;
            }
        };
        text.configure(&self.editor_settings());
        text.set_shown(true);
        let tick_at = text.next_tick();
        self.open_overlay(Overlay::FloatingEditor(Box::new(FloatingEditor {
            place: None,
            purpose,
            text: RefCell::new(text),
            tick_at,
            title: title.to_string(),
        })));
        if let Some(tree) = self.parts.view_tree.as_mut() {
            tree.focus(TEXT_ID);
        }
    }

    /// The card as a modal layer of the window's view tree, while it
    /// shows: its text taking every key, Keep and Send in its footer.
    pub(in crate::window) fn floating_editor_layer(&self) -> Option<Layer<'_, App>> {
        let open = self.parts.floating_editor()?;
        let body = canvas(move |frame, area, _| self.draw_floating_editor(frame, area))
            .on_key(|_| true, |app: &mut App, key| app.floating_editor_key(key))
            .without_ring()
            .name(TEXT_NAME);
        let keep = button(KEEP_LABEL)
            .variant(ButtonVariant::Ghost)
            .on_click(|app: &mut App| app.floating_editor_chord('k'));
        let send = button(SEND_LABEL)
            .variant(ButtonVariant::Primary)
            .on_click(|app: &mut App| app.floating_editor_chord('c'));
        let body = Element::from(body)
            .id(TEXT_ID)
            .padding_px(TEXT_INSET_X, TEXT_INSET_Y);
        let card = floating(&open.title, body)
            .place(open.place)
            .size(WIDTH, HEIGHT)
            .min_size(MIN_WIDTH, MIN_HEIGHT)
            .on_place(|app: &mut App, place| {
                if let Some(open) = app.parts.floating_editor_mut() {
                    open.place = Some(place);
                }
            })
            .action(Element::from(keep).tooltip(KEEP_TIP))
            .action(Element::from(send).tooltip(SEND_TIP));
        Some(overlay(Element::from(card)).modal())
    }

    /// Draw the draft in `area`, the card's body.
    fn draw_floating_editor(&self, frame: &mut misty::Frame, area: Rect) {
        let (Some(renderer), Some(open)) = (&self.renderer, self.parts.floating_editor()) else {
            return;
        };
        let styles = highlight_styles(renderer.theme());
        let font = renderer.grid_font();
        let focused = self.input.focus.window;
        open.text
            .borrow_mut()
            .draw(frame, area, renderer.misty_theme(), &font, styles, focused);
    }

    /// Hand `key` to the draft.
    fn floating_editor_key(&mut self, key: MistyKey) {
        if let Some(key) = winter_key(key) {
            self.floating_editor_winter_key(&key);
        }
    }

    /// `C-c` then `C-` and `then`: the chords Keep and Send press.
    fn floating_editor_chord(&mut self, then: char) {
        for c in ['c', then] {
            self.floating_editor_winter_key(&control(c));
        }
    }

    /// Hand `key` to the draft, and act on what it asked.
    fn floating_editor_winter_key(&mut self, key: &Key) {
        let Some(open) = self.parts.floating_editor_mut() else {
            return;
        };
        let (outcome, notice) = {
            let mut text = open.text.borrow_mut();
            let outcome = text.on_key(key);
            (outcome, text.take_notice())
        };
        open.tick_at = open.text.borrow().next_tick();
        if let Some(notice) = notice {
            self.notify_from(None, notice);
        }
        if matches!(outcome, EditorOutcome::Close) {
            self.end_floating_editor();
        }
        self.dirty = true;
    }

    /// Paste `text` into the draft, as a paste into a text tab goes.
    pub(in crate::window) fn paste_into_floating_editor(&mut self, text: &str) {
        let Some(open) = self.parts.floating_editor_mut() else {
            return;
        };
        open.text.get_mut().on_paste(text.to_string());
        open.tick_at = open.text.get_mut().next_tick();
    }

    /// Put the card away, its draft ended, and send the text to what asked
    /// for it.
    fn end_floating_editor(&mut self) {
        let Some(Overlay::FloatingEditor(open)) = self.parts.overlay.take() else {
            return;
        };
        let FloatingEditor { purpose, text, .. } = *open;
        let mut text = text.into_inner();
        let end = text.take_draft_end();
        text.on_closed();
        self.dirty = true;
        let Some(DraftEnd::Sent(sent)) = end else {
            return;
        };
        match purpose {
            Purpose::AgentPrompt(tab) => {
                self.run_in_terminal(tab, &sent);
            }
            Purpose::Extension { picker, .. } => {
                let focused = self.layout().focused();
                let choice = ExtensionChoice {
                    action: sent,
                    picker,
                    row: 0,
                };
                self.tell_extension_choice(choice, focused);
            }
        }
    }

    /// The card put away by the window rather than its keys: its text kept
    /// for the next card.
    pub(in crate::window) fn floating_editor_closed(&mut self, open: FloatingEditor) {
        let mut text = open.text.into_inner();
        text.keep_draft();
        text.on_closed();
    }

    /// Tick the draft when its tick came due by `now`; when it next wants
    /// one.
    pub(in crate::window) fn tick_floating_editor(&mut self, now: Instant) -> Option<Instant> {
        let open = self.parts.floating_editor_mut()?;
        if open.tick_at.is_some_and(|at| at <= now) {
            open.text.get_mut().on_tick(now);
            self.dirty = true;
        }
        let open = self.parts.floating_editor_mut()?;
        open.tick_at = open.text.get_mut().next_tick();
        open.tick_at
    }
}

// ========================================================================
// Functions
// ========================================================================

/// `c` with Ctrl held.
fn control(c: char) -> Key {
    Key {
        alt: false,
        code: KeyCode::Char(c),
        ctrl: true,
        shift: false,
        sup: false,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::testing::TestWindow;

    use super::*;
    use crate::control::AgentState;
    use crate::window::frame::view_tree::test_support::press;
    use crate::window::test_support::terminal_in;

    #[test]
    fn test_a_prompt_is_written_for_an_agent_s_terminal_only() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let terminal = terminal_in(&mut app, tab);
        let mut window = TestWindow::new(800, 600);
        app.write_agent_prompt(tab);
        assert!(app.parts.floating_editor().is_none(), "a shell is no agent");
        assert!(
            app.parts
                .notice_text()
                .is_some_and(|text| text.contains("no agent"))
        );
        app.set_agent_state(terminal, AgentState::Working);
        app.write_agent_prompt(tab);
        let open = app.parts.floating_editor().expect("the card");
        assert!(open.title.starts_with("Prompt for "), "{}", open.title);
        press(&mut app, &mut window, &["S-h", "i", "C-c", "C-c"]);
        assert!(app.parts.overlay.is_none(), "put away once sent");
    }
}
