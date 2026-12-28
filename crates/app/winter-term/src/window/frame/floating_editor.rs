//! The Floating Editor (`docs/design/floating-editor.md`): a card over the
//! middle of the window where text is written for one purpose, with every
//! key of the text editor, and sent with `C-c C-c`. The card is misty's
//! floating panel; its body is a draft (`TextEditor::draft`) drawn as the
//! text tabs are, taking every key, so `Esc` stays Vim's and never closes
//! it. Sent, the text goes where it was asked for; kept or put away by the
//! window, it waits in its draft file for the next card of its purpose.

use std::cell::RefCell;
use std::time::Instant;

use misty::view::{
    Dismissal, Overlay as Layer, Space, button, canvas, floating, overlay, row, select_owned, text,
    text_field,
};
use misty::widgets::ButtonVariant;
use misty::{Element, Key as MistyKey, KeyCode as MistyCode, Mods, Rect};
use winter_ext_api::{Field, FieldKind, PickerId, encode_form};
use winter_field::winter_key;
use winter_model::editor::{Editor as _, EditorOutcome, Page as _};
use winter_model::input::{Key, KeyCode};
use winter_text::{DraftEnd, TextEditor};

use crate::window::App;
use crate::window::TabId;
use crate::window::agents::Comment;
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

/// The header's close button's tooltip; closed, the card keeps its text,
/// as Keep does.
const CLOSE_TIP: &str = "Close, keeping the text for next time (C-S-q)";

/// What screen readers call the card's text.
const TEXT_NAME: &str = "Text";

/// What a field's tooltip says of the keys that reach it and leave it.
const FIELD_KEYS: &str = "C-TAB from the text, Esc back";

/// The room between one field and the next, and a field's label and its
/// control, in logical pixels.
const FIELD_GAP: f32 = 12.0;
const LABEL_GAP: f32 = 6.0;

/// The id of the card's field at a place among its fields, to give it the
/// keyboard.
const FIELD_ID: &str = "floating-editor-field-";

/// The id the card's text is known by in the view tree, to give it the
/// keyboard as the card opens.
const TEXT_ID: &str = "floating-editor-text";

// ========================================================================
// Data Structures
// ========================================================================

/// The Floating Editor while it shows.
pub(in crate::window) struct FloatingEditor {
    /// What it asks for under its text, each holding its value so far.
    fields: Vec<Field>,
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

/// A field's new value, as its control reports it.
enum FieldValue {
    /// A choice's option, by its place.
    Chosen(usize),
    /// A text field's line.
    Typed(String),
}

/// What the Floating Editor's text is for.
pub(in crate::window) enum Purpose {
    /// A comment for an agent, sent after the lines it is on.
    AgentComment(Comment),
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
    /// Open the card for a prompt to the agent in the terminal tab `tab`,
    /// titled with the tab; says so when no agent runs there.
    pub(in crate::window) fn write_agent_prompt(&mut self, tab: TabId) {
        if self.tab_standing(tab).is_none() {
            return self.notify(WindowNotice::NotAnAgent);
        }
        let title = format!("Prompt for {}", self.tab_title(tab));
        let purpose = Purpose::AgentPrompt(tab);
        self.open_floating_editor(&title, "", AGENT_PROMPT_DRAFT, purpose, Vec::new());
    }

    /// Open the Floating Editor titled `title` for `purpose`, on the draft
    /// named `draft`: holding the text kept there, else `initial`, with
    /// `fields` under it.
    pub(in crate::window) fn open_floating_editor(
        &mut self,
        title: &str,
        initial: &str,
        draft: &str,
        purpose: Purpose,
        fields: Vec<Field>,
    ) {
        let Some(path) = crate::paths::state_file(&format!("{DRAFTS}/{draft}.md")) else {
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
        let _ = text.on_shown();
        let tick_at = text.next_tick();
        self.open_overlay(Overlay::FloatingEditor(Box::new(FloatingEditor {
            fields,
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
        let mut card = floating(&open.title, body);
        if !open.fields.is_empty() {
            card = card.footer(fields_row(&open.fields));
        }
        let card = card
            .on_close(|app: &mut App| app.dismiss_overlay())
            .close_tip(CLOSE_TIP)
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
        // Esc a field leaves goes back to the text; nothing else puts the
        // card away.
        let layer = overlay(Element::from(card))
            .modal()
            .on_dismiss(|app: &mut App, how| {
                if how == Dismissal::Escape {
                    app.focus_floating_editor(TEXT_ID.to_string());
                }
            });
        Some(layer)
    }

    /// Whether `key` closes the card while it shows, before its text or a
    /// field sees it: `C-S-q`, as it closes a tab.
    pub(in crate::window) fn floating_editor_closes_on(&self, key: &MistyKey) -> bool {
        let close = MistyKey::new(MistyCode::Char('q'), Mods::CTRL | Mods::SHIFT);
        self.parts.floating_editor().is_some() && *key == close
    }

    /// Give the keyboard to the card's part `id`, its text or a field,
    /// once the tree is back from handling the key that asked.
    fn focus_floating_editor(&mut self, id: String) {
        match self.parts.view_tree.as_mut() {
            Some(tree) => tree.focus(id),
            None => self.parts.tree_focus = Some(id),
        }
        self.dirty = true;
    }

    /// Set the field at `place` to `value`: a choice's option by its place,
    /// a text field's line.
    fn set_floating_field(&mut self, place: usize, value: FieldValue) {
        let Some(field) = self
            .parts
            .floating_editor_mut()
            .and_then(|open| open.fields.get_mut(place))
        else {
            return;
        };
        match (&mut field.kind, value) {
            (FieldKind::Choice { chosen, .. }, FieldValue::Chosen(option)) => *chosen = option,
            (FieldKind::Text(line), FieldValue::Typed(typed)) => *line = typed,
            _ => {}
        }
        self.dirty = true;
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

    /// Hand `key` to the draft; `C-TAB` takes the keyboard to the first
    /// field, where there is one.
    fn floating_editor_key(&mut self, key: MistyKey) {
        let has_fields = self
            .parts
            .floating_editor()
            .is_some_and(|open| !open.fields.is_empty());
        if has_fields && key == MistyKey::new(MistyCode::Tab, Mods::CTRL) {
            return self.focus_floating_editor(format!("{FIELD_ID}0"));
        }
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
        // Looked at before taken: another popup up is left for its own end.
        if !matches!(self.parts.overlay, Some(Overlay::FloatingEditor(_))) {
            return;
        }
        let Some(Overlay::FloatingEditor(open)) = self.parts.overlay.take() else {
            return;
        };
        let FloatingEditor {
            fields,
            purpose,
            text,
            ..
        } = *open;
        let mut text = text.into_inner();
        let end = text.take_draft_end();
        text.on_closed();
        self.dirty = true;
        let Some(DraftEnd::Sent(sent)) = end else {
            return;
        };
        match purpose {
            Purpose::AgentComment(comment) => self.send_comment(&comment, &fields, &sent),
            Purpose::AgentPrompt(tab) => {
                self.run_in_terminal(tab, &sent);
            }
            Purpose::Extension { picker, .. } => {
                let focused = self.layout().focused();
                let values: Vec<String> = fields.iter().map(field_value).collect();
                let choice = ExtensionChoice {
                    action: encode_form(&sent, &values),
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

/// The card's fields in a row, each its label and its control, the
/// keyboard reaching each by its place.
fn fields_row(fields: &[Field]) -> Element<'_, App> {
    let parts = fields.iter().enumerate().map(|(place, field)| {
        let control: Element<'_, App> = match &field.kind {
            FieldKind::Choice { chosen, options } => {
                let options = options
                    .iter()
                    .enumerate()
                    .map(|(at, option)| (at, option.as_str()))
                    .collect();
                select_owned(options, chosen)
                    .on_change(move |app: &mut App, option| {
                        app.set_floating_field(place, FieldValue::Chosen(option));
                    })
                    .into()
            }
            FieldKind::Text(line) => text_field(line)
                .on_change(move |app: &mut App, typed| {
                    app.set_floating_field(place, FieldValue::Typed(typed));
                })
                .into(),
            _ => Element::from(text("")),
        };
        let control = control
            .id(format!("{FIELD_ID}{place}"))
            .access_name(&field.label)
            .tooltip(format!("{} ({FIELD_KEYS})", field.label));
        row([Element::from(text(&field.label).muted()), control]).gap(Space::Px(LABEL_GAP))
    });
    row(parts).gap(Space::Px(FIELD_GAP))
}

/// What `field` holds: a choice's option chosen, a text field's line.
fn field_value(field: &Field) -> String {
    match &field.kind {
        FieldKind::Choice { chosen, options } => options.get(*chosen).cloned().unwrap_or_default(),
        FieldKind::Text(line) => line.clone(),
        _ => String::new(),
    }
}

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
    use crate::window::editor::EditorKind;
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

    #[test]
    fn test_a_comment_on_a_file_s_line_is_sent_to_an_agent_still_running() {
        let dir = std::env::temp_dir().join(format!("winter-comment-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one\ntwo\n").expect("written");
        let mut app = App::new();
        let agent = app.layout().focused();
        let terminal = terminal_in(&mut app, agent);
        let text = TextEditor::new(file, None).expect("opens");
        app.show_editor(EditorKind::Text, Box::new(text));
        let tab = app.layout().focused();
        let says = |app: &App, what: &str| {
            let text = app.parts.notice_text();
            assert!(
                text.as_ref().is_some_and(|text| text.contains(what)),
                "{text:?}"
            );
        };
        app.comment_on_selection(tab);
        says(&app, "no agent is running");
        let mut window = TestWindow::new(800, 600);
        for (ends, said) in [(false, "comment sent"), (true, "was not sent")] {
            app.set_agent_state(terminal, AgentState::Waiting);
            app.comment_on_selection(tab);
            let open = app.parts.floating_editor().expect("the card");
            assert!(open.title.ends_with("a.txt:1"), "{}", open.title);
            assert!(open.fields.is_empty(), "one agent leaves no choice");
            if ends {
                app.set_agent_state(terminal, AgentState::Stopped);
            }
            press(&mut app, &mut window, &["w", "h", "y", "C-c", "C-c"]);
            says(&app, said);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
