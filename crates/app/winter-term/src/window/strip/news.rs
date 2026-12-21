//! Which tabs have news the user has not seen: something worth coming back
//! for that happened while the tab was out of sight, such as a build ending
//! or a command finishing. Each such tab wears the attention dot on its
//! strip, a pane's or a panel's, until it is in sight with the window
//! focused. Anything can report news with [`App::note_news`]; a page
//! reports its own through [`Page::take_news`].
//!
//! [`Page::take_news`]: winter_model::editor::Page::take_news

use std::collections::HashMap;

use winter_compile::CompileEditor;
use winter_emulator::CommandBlock;
use winter_model::layout::{BottomPanelKind, TabId};

use crate::window::App;
use crate::window::editor::EditorKind;
use crate::window::editor::buffers::{BufferId, Owner};

// ========================================================================
// Constants
// ========================================================================

/// The news of a program ringing the bell.
pub(in crate::window) const BELL_NEWS: &str = "Bell rang";

/// The longest a command line runs in its news before it is cut.
const COMMAND_CHARS: usize = 40;

// ========================================================================
// Data Structures
// ========================================================================

/// The tabs with news not seen yet, each with what happened, in a few words.
#[derive(Default)]
pub(in crate::window) struct News {
    /// What happened in each tab out of sight, the latest kept.
    unseen: HashMap<TabId, String>,
}

// ========================================================================
// App: news
// ========================================================================

impl App {
    /// Note that `news` happened in `tab`: it wears the attention dot until
    /// it is seen, unless the user sees it now.
    pub(in crate::window) fn note_news(&mut self, tab: TabId, news: impl Into<String>) {
        if self.input.focus.window && self.tab_seen_now(tab) {
            return;
        }
        self.news.unseen.insert(tab, news.into());
        self.dirty = true;
    }

    /// Take what the page `owner` reports as news, and note it on its tab,
    /// `tab` where it has one; a build's news goes to the Output view too,
    /// which lists every build, and to Problems where it found any.
    pub(in crate::window) fn take_page_news(&mut self, owner: Owner, tab: Option<TabId>) {
        let Some(slot) = self.open_tabs.owner_page_mut(owner) else {
            return;
        };
        let Some(news) = slot.page.take_news() else {
            return;
        };
        let build = slot.kind() == EditorKind::Compile;
        let found = slot
            .page
            .with_kind(|editor: &CompileEditor| !editor.problems().is_empty())
            .unwrap_or(false);
        let view = |kind| self.layout().bottom_panel().tab_of(kind);
        let output = build.then(|| view(BottomPanelKind::Output)).flatten();
        let problems = found.then(|| view(BottomPanelKind::Problems)).flatten();
        for tab in [tab, output, problems].into_iter().flatten() {
            self.note_news(tab, news.clone());
        }
    }

    /// Note `news` from `terminal` on its tab. An agent's terminal is left
    /// alone: whether it waits for you says more (see
    /// [`App::note_agent_attention`]).
    pub(in crate::window) fn note_terminal_news(&mut self, terminal: BufferId, news: String) {
        if self.tabs.agents.of(terminal).is_some() {
            return;
        }
        if let Some(tab) = self.open_tabs.owner_tab(Owner::Buffer(terminal)) {
            self.note_news(tab, news);
        }
    }

    /// What happened in `tab` that the user has not seen, if anything.
    pub(in crate::window) fn unseen_news(&self, tab: TabId) -> Option<&str> {
        self.news.unseen.get(&tab).map(String::as_str)
    }

    /// Take the dot off the tabs in sight while the window has the focus,
    /// seen now, and off the tabs closed since. Called once a frame, before
    /// the strips take their marks.
    pub(in crate::window) fn mark_news_seen(&mut self) {
        if self.news.unseen.is_empty() {
            return;
        }
        let focused = self.input.focus.window;
        let seen: Vec<TabId> = self
            .news
            .unseen
            .keys()
            .copied()
            .filter(|tab| {
                self.open_tabs.owner_of(tab).is_none() || (focused && self.tab_seen_now(*tab))
            })
            .collect();
        for tab in seen {
            self.news.unseen.remove(&tab);
            self.dirty = true;
        }
    }

    /// Whether `tab` is on screen: in front of its pane, the Floating
    /// Terminal shown, or a page or a panel's view shown.
    fn tab_seen_now(&self, tab: TabId) -> bool {
        self.is_shown(tab) || self.tab_in_sight(tab)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The news of a terminal's command ending, `block` the one it ran: its
/// line, cut short, and how it exited, as far as the shell said.
pub(in crate::window) fn command_end(block: Option<&CommandBlock>) -> String {
    let line = block.map_or("", |block| block.command.trim());
    let line = match line.chars().count() > COMMAND_CHARS {
        true => format!(
            "{}\u{2026}",
            line.chars().take(COMMAND_CHARS).collect::<String>()
        ),
        false => line.to_string(),
    };
    let name = match line.is_empty() {
        true => "Command".to_string(),
        false => line,
    };
    match block.and_then(|block| block.exit_code) {
        Some(0) | None => format!("{name} finished"),
        Some(code) => format!("{name} failed with exit code {code}"),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use winter_emulator::CommandBlock;
    use winter_model::editor::{Editor, EditorOutcome, Nav, Page};
    use winter_model::input::Key;
    use winter_model::paint::Frame;

    use super::{BELL_NEWS, command_end};
    use crate::control::AgentState;
    use crate::window::App;
    use crate::window::editor::EditorKind;
    use crate::window::test_support::terminal_in;

    /// A page that reports the news it is handed, once.
    struct Reporting(Rc<RefCell<Option<String>>>);

    impl Page for Reporting {
        fn on_shown(&mut self) -> EditorOutcome {
            EditorOutcome::Consumed
        }

        fn navigate(&mut self, _nav: Nav) -> EditorOutcome {
            EditorOutcome::Ignored
        }

        fn title(&self) -> String {
            "report".to_string()
        }

        fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
            Frame::default()
        }

        fn on_key(&mut self, _key: &Key) -> EditorOutcome {
            EditorOutcome::Ignored
        }

        fn take_news(&mut self) -> Option<String> {
            self.0.borrow_mut().take()
        }
    }

    impl Editor for Reporting {}

    /// A focused window with a reporting page behind a second tab in the
    /// same pane: the window, the page's tab, and its news to fill.
    fn behind() -> (
        App,
        winter_model::layout::TabId,
        Rc<RefCell<Option<String>>>,
    ) {
        let mut app = App::new();
        app.input.focus.window = true;
        let news = Rc::new(RefCell::new(None));
        let tab = app.show_editor(EditorKind::Text, Box::new(Reporting(Rc::clone(&news))));
        app.show_editor(EditorKind::Text, Box::new(Reporting(Rc::default())));
        assert!(!app.tab_in_sight(tab), "behind the second tab");
        (app, tab, news)
    }

    #[test]
    fn test_a_page_s_news_out_of_sight_lights_its_dot_until_it_is_seen() {
        let (mut app, tab, news) = behind();
        *news.borrow_mut() = Some("Build finished".to_string());
        app.act_on_editor_outcome(tab, EditorOutcome::Consumed);
        assert!(app.tab_marks(tab).attention);
        assert_eq!(app.unseen_news(tab), Some("Build finished"));
        app.mark_news_seen();
        assert!(app.unseen_news(tab).is_some(), "still out of sight");
        app.layout_mut().focus(tab);
        app.mark_news_seen();
        assert!(!app.tab_marks(tab).attention, "seen");
    }

    #[test]
    fn test_news_in_sight_of_a_focused_window_is_seen_at_once() {
        let (mut app, tab, _) = behind();
        app.layout_mut().focus(tab);
        app.note_news(tab, "Build finished");
        assert_eq!(app.unseen_news(tab), None);
    }

    #[test]
    fn test_news_in_a_window_without_the_focus_waits_for_it() {
        let (mut app, tab, _) = behind();
        app.layout_mut().focus(tab);
        app.input.focus.window = false;
        app.note_news(tab, "Build finished");
        app.mark_news_seen();
        assert!(
            app.unseen_news(tab).is_some(),
            "the window is in the background"
        );
        app.input.focus.window = true;
        app.mark_news_seen();
        assert_eq!(app.unseen_news(tab), None);
    }

    #[test]
    fn test_a_terminal_s_bell_is_news_but_an_agent_s_is_its_own() {
        let mut app = App::new();
        app.input.focus.window = false;
        let tab = app.layout().focused();
        let terminal = terminal_in(&mut app, tab);
        app.note_terminal_news(terminal, BELL_NEWS.to_string());
        assert_eq!(app.unseen_news(tab), Some(BELL_NEWS));
        app.input.focus.window = true;
        app.mark_news_seen();
        app.input.focus.window = false;
        app.take_hook_state(terminal, AgentState::Working);
        app.note_terminal_news(terminal, BELL_NEWS.to_string());
        assert_eq!(app.unseen_news(tab), None, "the agent's dot says it");
    }

    #[test]
    fn test_a_command_s_end_names_it_and_how_it_exited() {
        let block = |command: &str, exit_code| CommandBlock {
            command: command.to_string(),
            exit_code,
            ..CommandBlock::default()
        };
        assert_eq!(command_end(Some(&block("make", Some(0)))), "make finished");
        assert_eq!(
            command_end(Some(&block("make", Some(2)))),
            "make failed with exit code 2"
        );
        assert_eq!(command_end(None), "Command finished");
        let long = command_end(Some(&block(&"x".repeat(60), None)));
        assert!(
            long.starts_with(&format!("{}\u{2026}", "x".repeat(40))),
            "{long}"
        );
    }
}
