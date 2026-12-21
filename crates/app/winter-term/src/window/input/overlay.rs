//! What holds the keyboard over the panes: a palette, a question, a name being
//! typed, the settings page. At most one at a time, so which of them a key goes
//! to is a single value rather than an order of checks, and one never sits
//! unseen under another waiting for an answer it cannot get.

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

use misty::Confirmation;
use misty::picker::PickerSession;
use misty::widgets::Picker;
use winter_field::Field;
use winter_model::button::{Button, ButtonGroup};
use winter_model::editor::{OpenTarget, PromptReply};
use winter_model::layout::TabId;
use winter_model::notify::Notice;

#[cfg(feature = "wasm-extensions")]
use crate::extensions::manage::Review;
use crate::window::ActionMenuCard;
use crate::window::App;
use crate::window::WindowParts;
use crate::window::agents::overview::Overview;
use crate::window::editor::{ActivePick, ActivePrompt, PendingClose};
use crate::window::frame::date_picker::DateOverlay;
use crate::window::frame::floating_editor::FloatingEditor;
use crate::window::picker::Preview;
use crate::window::picker::WindowOutcome;
use crate::window::picker::sources::BrowserPlace;

// ========================================================================
// Constants
// ========================================================================

/// The error dialog's button that puts it away, and the letter on it.
const DISMISS_LABEL: &str = "OK";
const DISMISS_LETTER: char = 'o';

/// The error dialog's button that copies what went wrong, and the letter on it.
const COPY_LABEL: &str = "Copy";
const COPY_LETTER: char = 'c';

/// The most lines of an error's details the dialog shows; Copy copies
/// them all.
const DETAIL_LINES: usize = 12;

/// The letter every dialog takes for its no, which the error dialog's `OK`
/// answers to, so `Esc` puts it away rather than pressing another button.
const NO_LETTER: char = 'n';

// ========================================================================
// Data Structures
// ========================================================================

/// The one thing holding the keyboard over the panes, while one does.
pub(in crate::window) enum Overlay {
    /// A confirmation, asked by the window before closing what would lose
    /// something, or by an editor before an action of its own.
    Confirm(ConfirmPrompt),
    /// The picker, or a list an editor asked to be picked from.
    Picker(Box<PickerOverlay>),
    /// A tab's new name being typed.
    Rename(RenameInput),
    /// The name of the theme about to be saved, as typed so far.
    ThemeName(String),
    /// The sudo password, asked before browsing or editing as root.
    Password(PasswordInput),
    /// A question an editor asked, boxed as the largest of these.
    EditorPrompt(Box<ActivePrompt>),
    /// A secret an extension asked the user for, for the system's secret
    /// store.
    Secret(SecretInput),
    /// An error being reported, up until it is acknowledged.
    Error(ErrorDialog),
    /// Tiles to choose from over the window: `Agent: Gallery` / `Sessions: Gallery`.
    Gallery(Box<Overview>),
    /// A month's calendar an extension asked a day of.
    DatePicker(Box<DateOverlay>),
    /// Text being written for one purpose, in a card over the window.
    FloatingEditor(Box<FloatingEditor>),
}

/// An error the window reports in a dialog rather than a toast, so it is read
/// before anything else is done.
pub(in crate::window) struct ErrorDialog {
    /// `OK`, then what the poster offers to do about it, then copying the
    /// details where there are any.
    pub(in crate::window) buttons: ButtonGroup<ErrorChoice>,
    /// The whole of what went wrong, under the summary.
    pub(in crate::window) detail: Option<String>,
    /// How many times it came while waiting to be read.
    pub(in crate::window) repeats: usize,
    /// What went wrong, in a line (`git rebase main failed`).
    pub(in crate::window) summary: String,
    /// The tab whose editor posted it, which hears the action chosen;
    /// `None` for the window's own.
    pub(in crate::window) tab: Option<TabId>,
    /// Who reports it (`Git Error`), or `Error` for the window itself.
    pub(in crate::window) title: String,
}

/// What a button of the error dialog does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum ErrorChoice {
    /// The poster's own action, by its id (see `NoticeAction`).
    Action(&'static str),
    /// Put the summary and the details on the clipboard.
    Copy,
    /// Put the dialog away.
    Dismiss,
}

/// A confirmation being asked, and who acts on its answer. Answered by its
/// buttons (with Tab navigation) or their letters.
pub(in crate::window) struct ConfirmPrompt {
    /// What is asked.
    pub(in crate::window) asked: Confirmation,
    /// Its yes and its Cancel, which take the keys.
    pub(in crate::window) buttons: ButtonGroup<bool>,
    /// Who acts on the answer.
    pub(in crate::window) then: Asker,
}

/// Who asked a confirmation, and so acts on its answer.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) enum Asker {
    /// An editor, which hears the answer in `on_confirm`.
    Editor {
        /// The card of the action menu whose choice asked it, which it opens
        /// on, as `(x, y, w, h)` in surface pixels.
        card: Option<(f32, f32, f32, f32)>,
        /// The editor's tab.
        tab: TabId,
    },
    /// The extension installer, which installs the component reviewed on
    /// a yes and leaves it out on a no.
    #[cfg(feature = "wasm-extensions")]
    Install(Box<Review>),
    /// The window, which carries out what waits on a yes.
    Window(PendingClose),
}

/// The picker, and the editor question it answers while it shows a list of
/// that editor's own choices.
pub(in crate::window) struct PickerOverlay {
    /// The picker, as misty's quick pick draws and drives it: shared with
    /// the window's view tree, which draws it and hands it the pointer.
    pub(in crate::window) quick: Rc<RefCell<QuickPick>>,
    /// What it is drawn on and goes with, chosen when it opened.
    pub(in crate::window) owner: Owner,
    /// The question a pick answers; `None` for the window's own pickers.
    pub(in crate::window) pick: Option<ActivePick>,
}

/// The picker's view, as misty draws and drives it.
pub(in crate::window) type QuickPick = Picker<WindowOutcome, Preview>;

impl PickerOverlay {
    /// The picker `quick`, belonging to `owner`, answering `pick` if any.
    pub(in crate::window) fn new(owner: Owner, pick: Option<ActivePick>, quick: QuickPick) -> Self {
        Self {
            owner,
            pick,
            quick: Rc::new(RefCell::new(quick)),
        }
    }

    /// Its session, to read.
    pub(in crate::window) fn session(&self) -> Ref<'_, PickerSession<WindowOutcome, Preview>> {
        Ref::map(self.quick.borrow(), Picker::picker)
    }

    /// Its session, taken back to keep: the tree holds the picker only
    /// while it draws it.
    pub(in crate::window) fn into_session(self) -> PickerSession<WindowOutcome, Preview> {
        match Rc::try_unwrap(self.quick) {
            Ok(quick) => quick.into_inner().into_picker(),
            Err(_) => unreachable!("the window's tree holds a picker only weakly"),
        }
    }
}

/// What a picker belongs to: chosen once, as it opens, so where it is drawn
/// and what it goes with never hang on what has the focus by then.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::window) enum Owner {
    /// The card of the action menu whose choice asked for it, drawn in the
    /// card's place.
    Card(ActionMenuCard),
    /// A tab, in a pane or the Floating Terminal: drawn on it, and put away
    /// when it goes or is put away.
    Tab(TabId),
    /// The window: centred on it.
    Window,
}

impl Owner {
    /// The tab it belongs to, if any.
    pub(in crate::window) fn tab(self) -> Option<TabId> {
        match self {
            Self::Card(card) => Some(card.tab),
            Self::Tab(tab) => Some(tab),
            Self::Window => None,
        }
    }
}

/// The sudo password being typed, and what opens as root once sudo takes it.
pub(in crate::window) struct PasswordInput {
    /// What is typed, shown as dots.
    pub(in crate::window) text: String,
    pub(in crate::window) then: RootTarget,
}

/// What the sudo password opens once taken.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum RootTarget {
    /// The file browser, at this `sudo://` place.
    Browse(BrowserPlace),
    /// The editor, on this `sudo://` file.
    Edit(OpenTarget),
    /// The editor, on a `sudo://` file, in place of the tab that had it.
    Reopen(Reopen),
    /// The tab's text written to the `sudo://` file, then that file
    /// reopened in place of the tab, as [`RootTarget::Reopen`] does.
    Save(Reopen),
}

/// A file to open as root, and the tab of its own that it replaces.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct Reopen {
    /// The `sudo://` file, at the line the old tab was on.
    pub(in crate::window) file: OpenTarget,
    /// The tab that had the file open as its user, closed once it opens.
    pub(in crate::window) replaces: TabId,
}

/// A secret being typed, for the extension that asked for it.
pub(in crate::window) struct SecretInput {
    pub(in crate::window) extension: &'static str,
    /// What is typed, shown as dots.
    pub(in crate::window) text: String,
    /// The name the extension knows it by.
    pub(in crate::window) key: String,
    /// What the dialog asks, as the extension put it.
    pub(in crate::window) label: String,
}

/// A rename in progress: the tab it is for, fixed when it started so a click
/// moving the focus meanwhile cannot hand the name to another tab.
pub(in crate::window) struct RenameInput {
    /// The name as typed, edited with a field's Emacs keys.
    pub(in crate::window) field: Field,
    pub(in crate::window) tab: TabId,
}

// ========================================================================
// Overlay Implementations
// ========================================================================

impl Overlay {
    /// Whether this is a dialog: a question, a close to confirm, a password
    /// or a name being typed, everything drawn in the middle of the window
    /// that must be answered first. A search being typed is not one: it is
    /// typed in the find popup, over the text it searches.
    fn is_dialog(&self) -> bool {
        match self {
            Self::EditorPrompt(prompt) => prompt.typed_search().is_none(),
            Self::Confirm(_)
            | Self::Error(_)
            | Self::Password(_)
            | Self::Secret(_)
            | Self::ThemeName(_)
            | Self::FloatingEditor(_) => true,
            Self::DatePicker(_) | Self::Gallery(_) | Self::Picker(_) | Self::Rename(_) => false,
        }
    }

    /// Whether a prompt or pick of tab `tab`'s editor may take the keyboard
    /// from this one. A dialog stays up until it is answered, giving way
    /// only to the editor that asked it, asking again; the window's own
    /// confirmation gives way to none, since it waits on its answer to close
    /// anything.
    fn yields_to_editor(&self, tab: TabId) -> bool {
        match self {
            Self::Confirm(prompt) if matches!(prompt.then, Asker::Window(_)) => false,
            overlay => !overlay.is_dialog() || overlay.owner_tab() == Some(tab),
        }
    }

    /// The tab this belongs to, which it goes with.
    fn owner_tab(&self) -> Option<TabId> {
        match self {
            Self::Confirm(prompt) => match &prompt.then {
                Asker::Editor { tab, .. } => Some(*tab),
                #[cfg(feature = "wasm-extensions")]
                Asker::Install(_) => None,
                Asker::Window(pending) => pending.subject(),
            },
            Self::Picker(overlay) => overlay.owner.tab(),
            Self::Rename(input) => Some(input.tab),
            Self::EditorPrompt(prompt) => Some(prompt.tab),
            Self::Error(_)
            | Self::DatePicker(_)
            | Self::FloatingEditor(_)
            | Self::Gallery(_)
            | Self::Password(_)
            | Self::Secret(_)
            | Self::ThemeName(_) => None,
        }
    }

    /// The editor question this leaves unanswered when it goes, if any: the
    /// tab that asked, and the reply that tells it there was no answer.
    /// The tab whose editor asked this, if an editor did.
    fn editor_tab(&self) -> Option<TabId> {
        match self {
            Self::Confirm(ConfirmPrompt {
                then: Asker::Editor { tab, .. },
                ..
            }) => Some(*tab),
            overlay => overlay.unanswered().map(|(tab, _)| tab),
        }
    }

    fn unanswered(&self) -> Option<(TabId, PromptReply)> {
        let (tab, tag) = match self {
            Self::Picker(overlay) => {
                let pick = overlay.pick.as_ref()?;
                (pick.tab, pick.tag)
            }
            Self::EditorPrompt(prompt) => (prompt.tab, prompt.request.tag),
            Self::Confirm(_)
            | Self::Error(_)
            | Self::DatePicker(_)
            | Self::FloatingEditor(_)
            | Self::Gallery(_)
            | Self::Password(_)
            | Self::Rename(_)
            | Self::Secret(_)
            | Self::ThemeName(_) => return None,
        };
        Some((tab, PromptReply { answer: None, tag }))
    }
}

// ========================================================================
// ErrorDialog Implementations
// ========================================================================

impl ErrorDialog {
    /// The dialog reporting `notice`, titled `title`, posted by tab `tab`'s
    /// editor where one did. Each action is pressed by its label's first
    /// letter, unless another button has it.
    pub(in crate::window) fn new(tab: Option<TabId>, notice: &Notice, title: String) -> Self {
        let mut taken = vec![DISMISS_LETTER, COPY_LETTER, NO_LETTER];
        let mut buttons = vec![
            Button::new(DISMISS_LABEL, ErrorChoice::Dismiss)
                .with_shortcut(DISMISS_LETTER, DISMISS_LETTER.to_string())
                .with_alias(NO_LETTER)
                .primary(true),
        ];
        for action in &notice.actions {
            let button = Button::new(action.label.clone(), ErrorChoice::Action(action.id));
            let letter = action
                .label
                .chars()
                .next()
                .map(|c| c.to_ascii_lowercase())
                .filter(|c| c.is_ascii_alphabetic() && !taken.contains(c));
            buttons.push(match letter {
                Some(letter) => {
                    taken.push(letter);
                    button.with_shortcut(letter, letter.to_string())
                }
                None => button,
            });
        }
        buttons.push(
            Button::new(COPY_LABEL, ErrorChoice::Copy)
                .with_shortcut(COPY_LETTER, COPY_LETTER.to_string()),
        );
        Self {
            buttons: ButtonGroup::new(buttons),
            detail: notice.detail.clone(),
            repeats: 1,
            summary: notice.text.clone(),
            tab,
            title,
        }
    }

    /// What went wrong, whole, as Copy puts it on the clipboard: the
    /// title, the summary, then every line of the details.
    pub(in crate::window) fn message(&self) -> String {
        let mut said = format!("{}\n{}", self.title, self.summary);
        if let Some(detail) = &self.detail {
            said.push_str("\n\n");
            said.push_str(detail);
        }
        said
    }

    /// The details as shown, their first [`DETAIL_LINES`] lines and how
    /// many more there are; `None` without details.
    pub(in crate::window) fn shown_detail(&self) -> Option<String> {
        let detail = self.detail.as_deref()?.trim_end();
        let lines: Vec<&str> = detail.lines().collect();
        if lines.len() <= DETAIL_LINES {
            return Some(detail.to_string());
        }
        let more = lines.len() - DETAIL_LINES;
        let kept = lines[..DETAIL_LINES].join("\n");
        Some(format!("{kept}\n… {more} more lines: Copy copies them all"))
    }

    /// How many times it came, said once it came more than once.
    pub(in crate::window) fn note(&self) -> Option<String> {
        match self.repeats {
            1 => None,
            repeats => Some(format!("This happened {repeats} times")),
        }
    }

    /// Whether `other` says what this says, so it counts as a repeat.
    fn repeats(&self, other: &ErrorDialog) -> bool {
        self.title == other.title && self.summary == other.summary && self.detail == other.detail
    }
}

// ========================================================================
// RenameInput Implementations
// ========================================================================

impl RenameInput {
    /// A rename of tab `tab`, starting from the name `text` it has.
    pub(in crate::window) fn new(tab: TabId, text: &str) -> Self {
        Self {
            field: Field::line(text),
            tab,
        }
    }
}

// ========================================================================
// App: overlays
// ========================================================================

impl App {
    // --------------------------------------------------------------------
    // Reading
    // --------------------------------------------------------------------

    // --------------------------------------------------------------------
    // Opening and closing
    // --------------------------------------------------------------------

    /// Give the keyboard to `overlay`. What held it goes, an editor question it
    /// held answered with nothing, so no editor is left waiting on a question
    /// nobody can see. An editor's own question or list cannot take the keyboard
    /// from the host's: it is answered with nothing at once instead.
    pub(in crate::window) fn open_overlay(&mut self, overlay: Overlay) {
        let asker = overlay.editor_tab();
        let refused = asker.is_some_and(|tab| {
            self.parts
                .overlay
                .as_ref()
                .is_some_and(|open| !open.yields_to_editor(tab))
        });
        if refused {
            self.answer_unasked(&overlay);
            return;
        }
        // A dialog of the window's own waits its turn behind the one open,
        // rather than taking its place; an error already up or waiting is
        // counted again instead.
        if asker.is_none() && overlay.is_dialog() && self.parts.dialog_open() {
            if !self.parts.count_repeat(&overlay) {
                self.parts.held.push_back(overlay);
            }
            self.dirty = true;
            return;
        }
        // Installed before the one it replaces is told it went, so what that
        // editor does on hearing it sees the new overlay in place.
        let replaced = self.parts.overlay.replace(overlay);
        if let Some(replaced) = replaced {
            self.overlay_closed(replaced);
        }
        self.dirty = true;
    }

    /// Open the dialog held back while another was up, once nothing is.
    pub(in crate::window) fn open_held_dialog(&mut self) {
        if self.parts.overlay.is_some() {
            return;
        }
        if let Some(held) = self.parts.held.pop_front() {
            self.open_overlay(held);
        }
    }

    /// Close what holds the keyboard, saying so to whatever was waiting on
    /// it: an editor question is answered with nothing, the settings page puts
    /// back what it covered.
    pub(in crate::window) fn dismiss_overlay(&mut self) {
        if let Some(overlay) = self.parts.overlay.take() {
            self.overlay_closed(overlay);
        }
        self.dirty = true;
    }

    /// Put away the popup up whose tab no longer shows, however it went:
    /// one about a tab that is gone is dropped, nothing being left to tell;
    /// a picker about a tab out of sight (a Floating Terminal put away, a
    /// tab behind another) is put away as Esc would. Run before each input
    /// and each frame, so no popup outlives what it is about.
    pub(in crate::window) fn follow_popup_owner(&mut self) {
        let Some(overlay) = &self.parts.overlay else {
            return;
        };
        let Some(tab) = overlay.owner_tab() else {
            return;
        };
        let picker = matches!(overlay, Overlay::Picker(_));
        if !self.open_tabs.has(&tab) {
            self.drop_popup_of(tab);
        } else if picker && !self.tab_in_sight(tab) {
            self.dismiss_overlay();
        }
    }

    /// Drop the popup up if it belongs to tab `tab`, which is going, at once,
    /// so nothing in the same input answers it: nothing is told, as nothing
    /// is left to tell.
    pub(in crate::window) fn drop_popup_of(&mut self, tab: TabId) {
        let owned = self.parts.overlay.as_ref().and_then(Overlay::owner_tab) == Some(tab);
        if owned {
            self.parts.overlay = None;
            self.host.prompts.debounce = None;
            self.dirty = true;
        }
    }

    /// Whether `tab` is in sight: the front tab of a pane, or the shown
    /// Floating Terminal's.
    pub(in crate::window) fn tab_in_sight(&self, tab: TabId) -> bool {
        self.floating_terminal_shown() == Some(tab)
            || self
                .layout()
                .panes(self.viewport_rect())
                .iter()
                .any(|area| area.active == tab)
    }

    // --------------------------------------------------------------------
    // Helpers
    // --------------------------------------------------------------------

    /// Tell whatever was waiting on `overlay` that it is gone.
    fn overlay_closed(&mut self, overlay: Overlay) {
        if matches!(overlay, Overlay::EditorPrompt(_)) {
            self.host.prompts.debounce = None;
        }
        self.answer_unasked(&overlay);
        match overlay {
            Overlay::Picker(picker) => self.picker_dismissed(*picker),
            Overlay::FloatingEditor(open) => self.floating_editor_closed(*open),
            _ => {}
        }
    }

    /// Answer the editor question `overlay` holds, if any, with nothing.
    fn answer_unasked(&mut self, overlay: &Overlay) {
        if let Overlay::Confirm(ConfirmPrompt {
            then: Asker::Editor { tab, .. },
            ..
        }) = overlay
        {
            self.answer_confirmation(
                Asker::Editor {
                    card: None,
                    tab: *tab,
                },
                false,
            );
            return;
        }
        let Some((tab, reply)) = overlay.unanswered() else {
            return;
        };
        let Some(slot) = self.open_tabs.page_mut(&tab) else {
            return;
        };
        let outcome = slot.page.on_prompt(reply);
        self.act_on_editor_outcome(tab, outcome);
    }
}

// ========================================================================
// WindowParts
// ========================================================================

impl WindowParts {
    /// The open picker, if the overlay is one.
    pub(in crate::window) fn picker(
        &self,
    ) -> Option<Ref<'_, PickerSession<WindowOutcome, Preview>>> {
        let Some(Overlay::Picker(overlay)) = &self.overlay else {
            return None;
        };
        Some(overlay.session())
    }

    /// The open picker, to change it in place.
    pub(in crate::window) fn picker_mut(
        &mut self,
    ) -> Option<RefMut<'_, PickerSession<WindowOutcome, Preview>>> {
        let Some(Overlay::Picker(overlay)) = &self.overlay else {
            return None;
        };
        Some(RefMut::map(overlay.quick.borrow_mut(), Picker::picker_mut))
    }

    /// The open picker's view, to change it.
    pub(in crate::window) fn quick_pick_mut(&self) -> Option<RefMut<'_, QuickPick>> {
        Some(self.quick_cell()?.borrow_mut())
    }

    /// The open picker's view.
    pub(in crate::window) fn quick_pick(&self) -> Option<Ref<'_, QuickPick>> {
        Some(self.quick_cell()?.borrow())
    }

    /// The open picker's view as the window's tree draws it.
    pub(in crate::window) fn quick_cell(&self) -> Option<&Rc<RefCell<QuickPick>>> {
        let Some(Overlay::Picker(overlay)) = &self.overlay else {
            return None;
        };
        Some(&overlay.quick)
    }

    /// What the open picker belongs to.
    pub(in crate::window) fn picker_owner(&self) -> Option<Owner> {
        let Some(Overlay::Picker(overlay)) = &self.overlay else {
            return None;
        };
        Some(overlay.owner)
    }

    /// The editor question the open picker is collecting an answer to.
    pub(in crate::window) fn editor_pick(&self) -> Option<&ActivePick> {
        let Some(Overlay::Picker(overlay)) = &self.overlay else {
            return None;
        };
        overlay.pick.as_ref()
    }

    /// Whether a dialog is up (see [`Overlay::is_dialog`]). While one is,
    /// nothing else in the window takes a key or the pointer (see
    /// `route_modal_key` and `handle_mouse_input`), nor closes the window.
    pub(in crate::window) fn dialog_open(&self) -> bool {
        self.overlay.as_ref().is_some_and(Overlay::is_dialog)
    }

    /// The editor question being answered, if the overlay is one.
    pub(in crate::window) fn editor_prompt(&self) -> Option<&ActivePrompt> {
        let Some(Overlay::EditorPrompt(prompt)) = &self.overlay else {
            return None;
        };
        Some(prompt)
    }

    /// The confirmation being asked, while one is.
    pub(in crate::window) fn confirm_prompt(&self) -> Option<&ConfirmPrompt> {
        let Some(Overlay::Confirm(prompt)) = &self.overlay else {
            return None;
        };
        Some(prompt)
    }

    /// Count `overlay` again if it is an error already up or waiting.
    /// Whether it was one.
    fn count_repeat(&mut self, overlay: &Overlay) -> bool {
        let Overlay::Error(error) = overlay else {
            return false;
        };
        let repeated = self
            .overlay
            .iter_mut()
            .chain(self.held.iter_mut())
            .find_map(|open| match open {
                Overlay::Error(open) if open.repeats(error) => Some(open),
                _ => None,
            });
        match repeated {
            Some(open) => {
                open.repeats += 1;
                true
            }
            None => false,
        }
    }

    /// The error being reported, while it is up.
    pub(in crate::window) fn error_dialog(&self) -> Option<&ErrorDialog> {
        let Some(Overlay::Error(dialog)) = &self.overlay else {
            return None;
        };
        Some(dialog)
    }

    /// The sudo password being typed.
    pub(in crate::window) fn password_input(&self) -> Option<&PasswordInput> {
        let Some(Overlay::Password(input)) = &self.overlay else {
            return None;
        };
        Some(input)
    }

    /// The secret an extension asked for, being typed.
    pub(in crate::window) fn secret_input(&self) -> Option<&SecretInput> {
        let Some(Overlay::Secret(input)) = &self.overlay else {
            return None;
        };
        Some(input)
    }

    /// The new theme's name being typed.
    pub(in crate::window) fn theme_name_input(&self) -> Option<&str> {
        let Some(Overlay::ThemeName(name)) = &self.overlay else {
            return None;
        };
        Some(name)
    }

    /// The gallery open over the window.
    pub(in crate::window) fn overview(&self) -> Option<&Overview> {
        let Some(Overlay::Gallery(overview)) = &self.overlay else {
            return None;
        };
        Some(overview)
    }

    /// The Floating Editor over the window.
    pub(in crate::window) fn floating_editor(&self) -> Option<&FloatingEditor> {
        let Some(Overlay::FloatingEditor(open)) = &self.overlay else {
            return None;
        };
        Some(open)
    }

    /// The Floating Editor over the window, to change.
    pub(in crate::window) fn floating_editor_mut(&mut self) -> Option<&mut FloatingEditor> {
        let Some(Overlay::FloatingEditor(open)) = &mut self.overlay else {
            return None;
        };
        Some(open)
    }

    /// The date picker an extension opened over the window.
    pub(in crate::window) fn date_picker(&self) -> Option<&DateOverlay> {
        let Some(Overlay::DatePicker(open)) = &self.overlay else {
            return None;
        };
        Some(open)
    }

    /// The gallery open over the window, to change.
    pub(in crate::window) fn overview_mut(&mut self) -> Option<&mut Overview> {
        let Some(Overlay::Gallery(overview)) = &mut self.overlay else {
            return None;
        };
        Some(overview)
    }

    /// The tab rename being typed.
    pub(in crate::window) fn rename_input(&self) -> Option<&RenameInput> {
        let Some(Overlay::Rename(input)) = &self.overlay else {
            return None;
        };
        Some(input)
    }

    /// Take the picker out to work on it while `self` is borrowed elsewhere;
    /// anything else that holds the keyboard stays where it is.
    pub(in crate::window) fn take_picker_overlay(&mut self) -> Option<PickerOverlay> {
        let Some(Overlay::Picker(overlay)) =
            self.overlay.take_if(|o| matches!(o, Overlay::Picker(_)))
        else {
            return None;
        };
        Some(*overlay)
    }
}
