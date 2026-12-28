//! The find card: misty's [`FindCard`], the line a search is typed on, hung
//! from the top-right corner of the pane being searched, the way an
//! editor's find widget is, saying which match the search is on of how
//! many as the query is typed, as the status bar does. A terminal's `/` and
//! a page's search question are typed on the same card.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use misty::view::{Overlay as Layer, held, overlay};
use misty::widgets::{FindCard, FindCardResponse, FindCase};
use misty::{
    AccessAction, CursorIcon, Element, EventCx, FocusId, Frame, ImeInput, Input, Point, Rect,
    Widget,
};
use winter_field::misty_key;
use winter_model::input::{Action, Key, KeyCode, Mods, PendingPrefix};
use winter_model::layout::TabId;
use winter_model::mode::Mode;
use winter_model::search::{search_case, set_search_case};

use crate::window::App;
use crate::window::input::overlay::Overlay;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers know the find card as.
const FIND_ID: FocusId = FocusId::new("winter.find");

/// The question a terminal's `/` and `?` ask, whose earlier answers Up and
/// Down bring back.
pub(in crate::window) const TERMINAL_SEARCH: &str = "terminal-search";

// ========================================================================
// Data Structures
// ========================================================================

/// The window's find card, and what has been typed on it since the input
/// began.
pub(in crate::window) struct Find {
    /// The card, shared with the window's tree.
    card: Rc<RefCell<FindCard>>,
    /// The pane being searched, down to the window's foot.
    pane: Rect,
    /// What waits for the end of the input, when the card can take it with
    /// the window's context.
    typed: VecDeque<Typed>,
}

/// Something typed on the find card.
#[derive(Debug)]
enum Typed {
    Key(Key),
    /// Text pasted.
    Text(String),
}

// ========================================================================
// Find Implementations
// ========================================================================

impl Default for Find {
    fn default() -> Self {
        Self {
            card: Rc::new(RefCell::new(FindCard::new(""))),
            pane: Rect::default(),
            typed: VecDeque::new(),
        }
    }
}

impl Find {
    /// Whether the card shows, typed on or resting.
    pub(in crate::window) fn is_open(&self) -> bool {
        self.card.borrow().is_open()
    }

    /// Where the query's caret is, for an input method; `None` while nothing
    /// is typed on the card.
    pub(in crate::window) fn caret_area(&self) -> Option<Rect> {
        self.card.borrow().cursor_area()
    }

    /// The part of the card under the pointer that has something to say, and
    /// what it says.
    pub(in crate::window) fn tooltip(&self) -> Option<(Rect, String)> {
        let card = self.card.borrow();
        let (rect, text) = card.tooltip_hover()?;
        Some((rect, text.to_string()))
    }
}

// ========================================================================
// App: the find card on the window's tree
// ========================================================================

impl App {
    /// Hand the find card what the last frame worked out, before the
    /// window's tree draws it in `frame`, or put it away when no search
    /// shows.
    pub(in crate::window) fn dress_find(&mut self, frame: &Frame) {
        if self.parts.last_frame.find.is_none() {
            self.parts.find.card.borrow_mut().close();
            return;
        }
        self.open_typed_search();
        let Some(view) = &self.parts.last_frame.find else {
            return;
        };
        let (x, y, width) = view.pane;
        self.parts.find.pane = Rect::new(x, y, width, frame.bounds().height - y);
        let mut card = self.parts.find.card.borrow_mut();
        if !view.typing {
            card.show(&view.label, &view.query);
        }
        card.set_case(view.case);
        card.set_case_button(view.picks_case);
        card.set_count(view.count.as_deref());
        card.set_focused(self.input.focus.window);
    }

    /// The find card as a layer of the window's tree over the pane being
    /// searched, hung from its top right corner. Not modal: it takes only
    /// the pointer over the card, and the keys reach it through the window's
    /// own (see [`App::type_on_find`]).
    pub(in crate::window) fn find_layer(&self) -> Option<Layer<'_, App>> {
        let find = &self.parts.find;
        if !find.is_open() {
            return None;
        }
        let card = held(&find.card)
            .access(|card: &FindCard, frame, _| card.access(frame, FIND_ID))
            .on_response(
                // One left alone is not answered, or the tree would call it
                // used and keep it from the window.
                |_, response| (response != FindCardResponse::Ignored).then_some(response),
                |app: &mut App, response| app.answer_find(response),
            );
        Some(overlay(Element::from(card)).over_rect(find.pane))
    }

    /// The pointer's shape over the find card at `point`; `None` off it.
    pub(in crate::window) fn find_cursor(&self, point: Point) -> Option<CursorIcon> {
        if self.floating_terminal_shown().is_some() {
            return None;
        }
        self.parts.find.card.borrow().cursor_at(point)
    }

    /// Do what a screen reader asks of the find card; whether it was asked
    /// of the card.
    pub(in crate::window) fn find_access_action(&mut self, action: AccessAction) -> bool {
        let response = self
            .parts
            .find
            .card
            .borrow_mut()
            .access_action(FIND_ID, action);
        self.answer_find(response);
        response != FindCardResponse::Ignored
    }

    /// How the find card says a search of `tab` counts the case of letters:
    /// the page's own way, where it has one.
    pub(in crate::window) fn search_case_of(&self, tab: TabId) -> FindCase {
        self.open_tabs
            .page(&tab)
            .and_then(|slot| slot.page.own_search_case())
            .unwrap_or_else(search_case)
    }

    /// Whether the find card's case button changes a search of `tab`: not
    /// one of a page that counts case its own way.
    pub(in crate::window) fn picks_search_case(&self, tab: TabId) -> bool {
        self.open_tabs
            .page(&tab)
            .is_none_or(|slot| slot.page.own_search_case().is_none())
    }

    // --------------------------------------------------------------------
    // Typing
    // --------------------------------------------------------------------

    /// Whether a search is being typed, on the find card.
    pub(in crate::window) fn is_search_typed(&self) -> bool {
        self.find_target()
            .is_some_and(|target| target.typing.is_some())
    }

    /// Type `key` on the find card at the end of the input.
    pub(in crate::window) fn type_on_find(&mut self, key: Key) {
        self.parts.find.typed.push_back(Typed::Key(key));
        self.dirty = true;
    }

    /// Paste `line` on the find card at the end of the input.
    pub(in crate::window) fn paste_on_find(&mut self, line: &str) {
        self.parts
            .find
            .typed
            .push_back(Typed::Text(line.to_string()));
    }

    /// Hand the find card what was typed on it since the input began, with
    /// the window's context `cx` (its clipboard). What follows the key that
    /// ended the search, as a macro's keys may, goes where it would have.
    pub(in crate::window) fn type_into_find(&mut self, cx: &mut EventCx<'_>) {
        while let Some(typed) = self.parts.find.typed.pop_front() {
            if self.open_typed_search() {
                self.give_to_find(typed, cx);
                continue;
            }
            match typed {
                Typed::Key(key) => {
                    if self.route_key(true, key) {
                        self.runtime.exit.requested = true;
                    }
                    self.route_key(false, key);
                }
                Typed::Text(text) => self.paste_into_focus(&text),
            }
        }
    }

    /// Hand the find card text an input method composes while a search is
    /// typed; whether one was.
    pub(in crate::window) fn compose_on_find(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        if !matches!(input, Input::Ime(_)) || !self.open_typed_search() {
            return false;
        }
        self.offer_to_find(input, cx);
        true
    }

    /// Hand `typed` to the card, open on the search being typed. `C-g` puts
    /// the search away, as Esc does.
    fn give_to_find(&mut self, typed: Typed, cx: &mut EventCx<'_>) {
        match typed {
            // key-table: Emacs's way out of a line being typed, as Esc is.
            Typed::Key(key) if key.chord() == (Mods::CTRL, KeyCode::Char('g')) => {
                self.answer_find(FindCardResponse::Cancelled);
            }
            Typed::Key(key) => self.offer_to_find(&Input::Key(misty_key(&key)), cx),
            Typed::Text(text) => self.offer_to_find(&Input::Ime(ImeInput::Commit(text)), cx),
        }
    }

    /// Hand `input` to the card and carry out its answer.
    fn offer_to_find(&mut self, input: &Input, cx: &mut EventCx<'_>) {
        let response = {
            let mut card = self.parts.find.card.borrow_mut();
            // An input reaches the card only while the window has the
            // keyboard, though no frame may have told it so yet.
            card.set_focused(true);
            card.handle(input, cx)
        };
        for copied in cx.clipboard().take_copied() {
            self.input.remember_copy(&copied);
        }
        self.answer_find(response);
    }

    /// Open the card on the search being typed, unless it is typed on
    /// already; whether there is one.
    fn open_typed_search(&mut self) -> bool {
        let Some(target) = self.find_target() else {
            return false;
        };
        let Some(question) = target.typing else {
            return false;
        };
        let mut card = self.parts.find.card.borrow_mut();
        card.set_label(&target.label);
        // One left open by a search given up some other way holds that
        // search's query.
        if !card.is_typing() || card.query() != target.query {
            card.set_history(self.host.prompts.answered(question));
            card.open_with(&target.query);
        }
        true
    }

    // --------------------------------------------------------------------
    // What the card answers
    // --------------------------------------------------------------------

    /// Carry out what the find card answered an input with.
    fn answer_find(&mut self, response: FindCardResponse) {
        match response {
            FindCardResponse::Cancelled => self.end_typed_search(None),
            FindCardResponse::CaseChanged(case) => {
                set_search_case(case);
                self.resume_search();
                self.search_as_shown();
            }
            FindCardResponse::Changed => {
                self.resume_search();
                self.search_as_shown();
            }
            FindCardResponse::Resumed => self.resume_search(),
            FindCardResponse::Submitted => {
                let query = self.parts.find.card.borrow().query().to_string();
                self.end_typed_search(Some(query));
            }
            // The card asked for its own redraw.
            _ => {}
        }
    }

    /// End the search being typed: run it for `query`, or put it away.
    fn end_typed_search(&mut self, query: Option<String>) {
        if self.input.keys.prefix != PendingPrefix::SearchInput {
            self.answer_prompt(query);
            return;
        }
        self.input.keys.prefix = PendingPrefix::None;
        let focused = self.input_tab();
        match query {
            Some(query) => {
                self.host.prompts.record(TERMINAL_SEARCH, &query);
                self.handle_action(Action::SearchExecute, focused);
            }
            None => self.handle_action(Action::SearchCancel, focused),
        }
    }

    /// Search for what the card holds, as it is typed.
    fn search_as_shown(&mut self) {
        let query = self.parts.find.card.borrow().query().to_string();
        if self.input.keys.prefix == PendingPrefix::SearchInput {
            let focused = self.input_tab();
            self.search_as_typed(query, focused);
        } else if let Some(Overlay::EditorPrompt(prompt)) = &mut self.parts.overlay
            && prompt.typed_search().is_some()
        {
            prompt.field.set_text(&query);
            let tab = prompt.tab;
            self.host.debounce_prompt_input(tab);
            self.dirty = true;
        }
    }

    /// Have the search shown typed on again, as pressing the resting card
    /// asks. A page is asked for its search question with the key that opens
    /// it, and answers as it would the keyboard.
    fn resume_search(&mut self) {
        if self.is_search_typed() {
            return;
        }
        let Some(shown) = self.shown_search() else {
            return;
        };
        let query = self.parts.find.card.borrow().query().to_string();
        let tab = self.tabs.layout.focused();
        if self.open_tabs.is_page(&tab) {
            let opens = match shown.reverse {
                true => '?',
                false => '/',
            };
            self.offer_key_to_editor(tab, &Key::plain(KeyCode::Char(opens)));
            if let Some(Overlay::EditorPrompt(prompt)) = &mut self.parts.overlay
                && prompt.typed_search().is_some()
            {
                prompt.field.set_text(&query);
            }
        } else if self.open_tabs.mode(&tab) == Some(Mode::Normal) {
            self.set_search_origin(tab);
            self.term.search.query = Some(query);
            self.input.keys.prefix = PendingPrefix::SearchInput;
        }
        self.dirty = true;
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
pub(in crate::window) mod test_support {
    use misty::testing::TestWindow;

    use super::*;

    /// Press `key` in the search `app` has open in terminal `tab`, as the
    /// window does.
    pub(in crate::window) fn type_search_key(app: &mut App, tab: TabId, key: Key) {
        app.handle_action(Action::SearchEdit(key), tab);
        settle_find(app);
    }

    /// End an input in `app` as the window does: the find card takes what
    /// was typed on it, under the keys the app's window takes.
    pub(in crate::window) fn settle_find(app: &mut App) {
        let mut window = TestWindow::new(1000, 700);
        window.set_key_scheme(misty::Application::key_scheme(app));
        app.type_into_find(&mut window.cx());
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use misty::testing::TestWindow;

    use super::test_support::{settle_find, type_search_key};
    use super::*;
    use crate::render::FindView;
    use crate::window::editor::EditorKind;
    use crate::window::frame::view_tree::test_support::{click, draw, press};
    use crate::window::test_support::app_pane_and_id;

    fn typed(c: char) -> Key {
        Key::plain(KeyCode::Char(c))
    }

    /// `app`'s card drawn over a pane, showing a search for `query`, still
    /// `typing` or resting.
    fn dress(app: &mut App, window: &TestWindow, query: &str, typing: bool) -> Rect {
        app.parts.last_frame.find = Some(FindView {
            case: search_case(),
            count: Some("1/3".to_string()),
            label: "/".to_string(),
            picks_case: true,
            // Clear of the edges a window-less app resizes by.
            pane: (0.0, 40.0, 600.0),
            query: query.to_string(),
            typing,
        });
        app.dress_find(&window.frame());
        draw(app, window);
        app.parts.find.card.borrow().rect().expect("the card drawn")
    }

    /// An app whose terminal, in Normal mode, runs a search for `query`.
    fn searching(query: &str) -> (App, TabId) {
        let (mut app, tab) = app_pane_and_id();
        app.open_tabs.set_mode(&tab, Mode::Normal);
        app.handle_action(Action::SearchStart, tab);
        for c in query.chars() {
            type_search_key(&mut app, tab, typed(c));
        }
        (app, tab)
    }

    #[test]
    fn test_the_find_card_takes_a_press_on_it_and_leaves_the_rest_to_the_window() {
        let mut app = App::new();
        let mut window = TestWindow::new(1000, 700);
        let card = dress(&mut app, &window, "ab", false);
        let right = card.x + card.width;
        assert!(
            (560.0..600.0).contains(&right),
            "hung from the pane's right: {card:?}"
        );
        let on = Point::new(card.x + card.width / 2.0, card.y + card.height / 2.0);
        assert!(click(&mut app, &mut window, on), "the card's press");
        let beside = Point::new(card.x / 2.0, card.y + card.height / 2.0);
        assert!(!click(&mut app, &mut window, beside), "the pane's press");
        assert!(!press(&mut app, &mut window, &["a"]), "the window's key");
    }

    #[test]
    fn test_enter_runs_the_search_and_up_brings_it_back() {
        let (mut app, tab) = searching("ab");
        assert_eq!(app.term.search.query.as_deref(), Some("ab"));
        type_search_key(&mut app, tab, Key::plain(KeyCode::Enter));
        assert_eq!(
            app.input.keys.prefix,
            PendingPrefix::None,
            "no longer typed"
        );
        assert_eq!(app.term.search.query.as_deref(), Some("ab"), "still shown");

        app.handle_action(Action::SearchStart, tab);
        type_search_key(&mut app, tab, Key::plain(KeyCode::Up));
        assert_eq!(app.term.search.query.as_deref(), Some("ab"));
    }

    #[test]
    fn test_esc_and_ctrl_g_put_the_search_away() {
        for key in [
            Key::plain(KeyCode::Escape),
            Key::with_ctrl(KeyCode::Char('g')),
        ] {
            let (mut app, tab) = searching("ab");
            type_search_key(&mut app, tab, key);
            assert_eq!(app.input.keys.prefix, PendingPrefix::None);
            assert_eq!(app.term.search.query, None);
        }
    }

    #[test]
    fn test_the_keys_of_a_macro_after_the_search_reach_the_window() {
        // All queued in one input, as a macro replays them.
        let (mut app, tab) = searching("");
        for key in [
            typed('a'),
            Key::plain(KeyCode::Enter),
            typed('/'),
            typed('b'),
        ] {
            app.handle_action(Action::SearchEdit(key), tab);
        }
        settle_find(&mut app);
        assert_eq!(app.input.keys.prefix, PendingPrefix::SearchInput);
        assert_eq!(app.term.search.query.as_deref(), Some("b"));
        assert_eq!(app.term.search.last.as_deref(), Some("a"));
    }

    #[test]
    fn test_pressing_the_resting_card_types_the_search_on() {
        let (mut app, tab) = searching("ab");
        type_search_key(&mut app, tab, Key::plain(KeyCode::Enter));
        let mut window = TestWindow::new(1000, 700);
        let card = dress(&mut app, &window, "ab", false);
        let on = Point::new(card.x + card.width / 2.0, card.y + card.height / 2.0);
        click(&mut app, &mut window, on);
        assert_eq!(app.input.keys.prefix, PendingPrefix::SearchInput);
        type_search_key(&mut app, tab, Key::plain(KeyCode::End));
        type_search_key(&mut app, tab, typed('c'));
        assert_eq!(app.term.search.query.as_deref(), Some("abc"));
    }

    #[test]
    fn test_a_paste_while_searching_goes_to_the_search() {
        let (mut app, _) = searching("a");
        app.paste_into_focus("b c\nmore");
        settle_find(&mut app);
        assert_eq!(app.term.search.query.as_deref(), Some("ab c"));
    }

    #[test]
    fn test_an_editors_search_is_typed_on_the_card() {
        let mut app = App::new();
        let dir = std::env::temp_dir().join(format!("winter-find-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::write(dir.join("needle.rs"), "").expect("temp file");
        let tab = app.show_editor(
            EditorKind::Dir,
            Box::new(winter_dir::DirEditor::new(dir.clone())),
        );
        // The folder is read on a thread of its own, which a busy machine
        // may be slow to answer from.
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let page = &mut app.open_tabs.page_mut(&tab).expect("the page").page;
            page.on_tick(Instant::now());
            if page.jump_targets().is_some_and(|rows| !rows.is_empty()) {
                break;
            }
            assert!(Instant::now() < deadline, "the folder was read");
            std::thread::sleep(Duration::from_millis(5));
        }
        app.offer_key_to_editor(tab, &typed('/'));
        for c in "need".chars() {
            app.handle_prompt_key(&typed(c));
            settle_find(&mut app);
        }
        let asked = app
            .parts
            .editor_prompt()
            .and_then(|prompt| prompt.typed_search());
        assert_eq!(asked, Some(("need".to_string(), false)));

        app.handle_prompt_key(&Key::plain(KeyCode::Enter));
        settle_find(&mut app);
        assert!(app.parts.editor_prompt().is_none(), "answered");
        let shown = app.shown_search().expect("the search the page ran");
        assert_eq!((shown.query.as_str(), shown.total), ("need", 1));

        app.answer_find(FindCardResponse::Resumed);
        let asked = app
            .parts
            .editor_prompt()
            .and_then(|prompt| prompt.typed_search());
        assert_eq!(asked, Some(("need".to_string(), false)), "typed on");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_the_case_button_shows_only_where_it_changes_the_search() {
        let (mut app, tab) = searching("ab");
        assert!(app.picks_search_case(tab), "a terminal's search does");
        let hex = app.show_editor(
            EditorKind::List,
            Box::new(winter_hex::HexEditor::new("/no/such/file".into())),
        );
        assert!(!app.picks_search_case(hex), "bytes are always exact");
        app.show_tab(tab);

        let window = TestWindow::new(1000, 700);
        dress(&mut app, &window, "ab", false);
        let turns_case = |app: &mut App, picks_case: bool| {
            let view = app.parts.last_frame.find.as_mut().expect("a search");
            view.picks_case = picks_case;
            app.dress_find(&window.frame());
            draw(app, &window);
            let mut card = app.parts.find.card.borrow_mut();
            let before = card.case();
            let turned = card.cycle_case() != before;
            card.set_case(before);
            turned
        };
        assert!(!turns_case(&mut app, false), "no button, nothing to turn");
        assert!(turns_case(&mut app, true), "back with a search that has it");
    }

    #[test]
    fn test_the_case_button_changes_what_the_search_matches() {
        let (mut app, tab) = searching("ab");
        app.answer_find(FindCardResponse::CaseChanged(FindCase::Sensitive));
        assert_eq!(app.search_case_of(tab), FindCase::Sensitive);
        assert!(
            app.term.search.debounce.is_some(),
            "the search runs again under the new case"
        );
        set_search_case(FindCase::Smart);
    }
}
