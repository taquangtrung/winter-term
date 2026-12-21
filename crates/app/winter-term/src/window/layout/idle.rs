//! Burying the tools' tabs left out of sight: a Git, Dir, Diff, or Compile
//! tab behind another in its strip for `tabs { bury-after }` leaves the
//! strip, its buffer kept for its key or `Buffer: Switch to` to bring back.
//! The event loop wakes once at the earliest hidden tool's deadline in
//! `prepare_wait` (never polling), and a tab on screen, or holding unsaved
//! changes, stays. `Tab: Bury Hidden Tools` buries them all at once.

use std::time::Instant;

use winter_model::layout::TabId;

use crate::window::App;
use crate::window::editor::EditorKind;
use crate::window::notice::WindowNotice;

// ========================================================================
// App: burying idle tabs
// ========================================================================

impl App {
    /// Note when each tab in `told` stopped being shown, or forget it when
    /// it is shown again, as `now`.
    pub(in crate::window) fn note_hidden(&mut self, told: &[(TabId, bool)], now: Instant) {
        for &(tab, shown) in told {
            match shown {
                true => self.tabs.hidden_since.remove(&tab),
                false => self.tabs.hidden_since.insert(tab, now),
            };
        }
    }

    /// Start the idle clock at `now` for any buriable tool tab already hidden
    /// in the layout without a recorded timestamp (for example, restored behind
    /// another tab at startup or opened in the background).
    pub(in crate::window) fn seed_hidden_idle_tabs(&mut self, now: Instant) {
        let missing: Vec<TabId> = self
            .layout()
            .members()
            .into_iter()
            .filter(|tab| !self.tabs.hidden_since.contains_key(tab) && self.buries_when_idle(*tab))
            .collect();
        for tab in missing {
            self.tabs.hidden_since.insert(tab, now);
        }
    }

    /// Bury every tab that may be buried idle and has been out of sight past
    /// `tabs { bury-after }` by `now`, returning the earliest moment another
    /// hidden tool tab will reach the limit (or `None` when none is waiting).
    pub(in crate::window) fn bury_idle_tabs(&mut self, now: Instant) -> Option<Instant> {
        let limit = self.config.tabs.bury_after?;
        let idle: Vec<TabId> = self
            .tabs
            .hidden_since
            .iter()
            .filter(|(_, since)| now.saturating_duration_since(**since) >= limit)
            .map(|(tab, _)| *tab)
            .filter(|tab| self.buries_when_idle(*tab))
            .collect();
        self.bury_hidden(&idle);
        self.tabs
            .hidden_since
            .iter()
            .filter(|(tab, _)| self.buries_when_idle(**tab))
            .map(|(_, since)| *since + limit)
            .min()
    }

    /// Bury every tool tab out of sight now, without waiting for
    /// `tabs { bury-after }`: `Tab: Bury Hidden Tools`. The same tabs stay as
    /// for the timer: the shown ones, and those holding unsaved changes.
    pub(in crate::window) fn bury_hidden_tools(&mut self) {
        let hidden: Vec<TabId> = self
            .layout()
            .members()
            .into_iter()
            .filter(|tab| self.buries_when_idle(*tab))
            .collect();
        self.bury_hidden(&hidden);
        self.notify(match hidden.len() {
            0 => WindowNotice::NoHiddenTools,
            count => WindowNotice::BuriedTools(count),
        });
    }

    /// Bury each of `tabs` and take it out of its strip.
    fn bury_hidden(&mut self, tabs: &[TabId]) {
        for &tab in tabs {
            self.bury_tab(tab);
            self.layout_mut().close(tab);
            self.dirty = true;
        }
    }

    /// Whether `tab` may be buried for being idle: a tool's tab behind
    /// another in its strip, the only tab of its buffer, holding nothing
    /// unsaved, that its editor keeps when closed.
    fn buries_when_idle(&self, tab: TabId) -> bool {
        let layout = self.layout();
        let tucked = layout.contains(tab)
            && !layout.shown_tabs().contains(&tab)
            && !self.is_shown(tab)
            && layout.tabs_in_pane(tab).len() > 1;
        tucked
            && self.open_tabs.views_of(&tab).len() == 1
            && self.open_tabs.page(&tab).is_some_and(|slot| {
                is_idle_kind(slot.kind)
                    && slot
                        .page
                        .as_editor()
                        .is_some_and(|editor| !editor.is_dirty() && editor.is_kept_when_closed())
            })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether a tab of `kind` may be buried for being idle: a tool its key
/// brings back as it was, never a text editor or a page of Winter's own.
fn is_idle_kind(kind: EditorKind) -> bool {
    matches!(
        kind,
        EditorKind::Compile | EditorKind::Diff | EditorKind::Dir | EditorKind::Git
    )
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use winter_model::editor::{Editor, EditorOutcome, Page};
    use winter_model::input::Key;
    use winter_model::paint::Frame;

    use super::*;
    use winter_model::editor::Nav;

    /// The limit the tests set.
    const LIMIT: Duration = Duration::from_secs(15 * 60);

    /// A tool's editor, with edits not saved when `dirty`.
    struct Tool {
        dirty: bool,
    }

    impl Page for Tool {
        fn on_shown(&mut self) -> EditorOutcome {
            EditorOutcome::Consumed
        }

        fn navigate(&mut self, _nav: Nav) -> EditorOutcome {
            EditorOutcome::Ignored
        }

        fn title(&self) -> String {
            "tool".to_string()
        }

        fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
            Frame::default()
        }

        fn on_key(&mut self, _key: &Key) -> EditorOutcome {
            EditorOutcome::Ignored
        }
    }

    impl Editor for Tool {
        fn is_dirty(&self) -> bool {
            self.dirty
        }
    }

    /// An app burying idle tabs after [`LIMIT`], with a tab of `kind` opened
    /// and then hidden behind another, hidden since `since`.
    fn hidden_tab(kind: EditorKind, dirty: bool, since: Instant) -> (App, TabId) {
        let mut app = App::new();
        app.config.tabs.bury_after = Some(LIMIT);
        let tab = app.show_editor(kind, Box::new(Tool { dirty }));
        app.show_editor(EditorKind::Git, Box::new(Tool { dirty: false }));
        app.note_hidden(&[(tab, false)], since);
        (app, tab)
    }

    #[test]
    fn test_a_hidden_tool_tab_past_the_limit_is_buried_its_buffer_kept() {
        let now = Instant::now();
        let (mut app, tab) = hidden_tab(EditorKind::Git, false, now - LIMIT);
        let buffer = app.open_tabs.buffer_of(&tab).expect("a buffer");
        app.bury_idle_tabs(now);
        assert!(!app.layout().contains(tab), "gone from its strip");
        assert!(app.open_tabs.is_buried(buffer), "its buffer is kept");
        assert!(app.stale_records().is_empty(), "nothing left behind");
    }

    #[test]
    fn test_a_tab_short_of_the_limit_or_with_no_limit_stays() {
        let now = Instant::now();
        let (mut app, tab) = hidden_tab(EditorKind::Dir, false, now - LIMIT / 2);
        app.bury_idle_tabs(now);
        assert!(app.layout().contains(tab), "not idle long enough");

        app.config.tabs.bury_after = None;
        app.bury_idle_tabs(now + LIMIT);
        assert!(app.layout().contains(tab), "0 minutes buries none");
    }

    #[test]
    fn test_the_shown_tab_unsaved_changes_and_other_kinds_are_never_buried() {
        let now = Instant::now();
        let long_ago = now - 2 * LIMIT;

        let (mut app, _) = hidden_tab(EditorKind::Git, false, long_ago);
        let front = app.layout().focused();
        app.note_hidden(&[(front, false)], long_ago);
        app.bury_idle_tabs(now);
        assert!(app.layout().contains(front), "the tab on screen stays");

        let (mut app, dirty) = hidden_tab(EditorKind::Diff, true, long_ago);
        app.bury_idle_tabs(now);
        assert!(app.layout().contains(dirty), "unsaved changes stay");

        let (mut app, text) = hidden_tab(EditorKind::Text, false, long_ago);
        app.bury_idle_tabs(now);
        assert!(app.layout().contains(text), "a text editor stays");
    }

    #[test]
    fn test_shown_again_the_clock_starts_over() {
        let now = Instant::now();
        let (mut app, tab) = hidden_tab(EditorKind::Compile, false, now - 2 * LIMIT);
        app.note_hidden(&[(tab, true)], now);
        app.bury_idle_tabs(now + LIMIT / 2);
        assert!(app.layout().contains(tab));
        assert!(!app.tabs.hidden_since.contains_key(&tab));
    }

    #[test]
    fn test_already_hidden_tool_tabs_seed_their_clock_and_wake_once_at_their_deadline() {
        let now = Instant::now();
        let mut app = App::new();
        app.config.tabs.bury_after = Some(LIMIT);
        let tab = app.show_editor(EditorKind::Git, Box::new(Tool { dirty: false }));
        let buffer = app.open_tabs.buffer_of(&tab).expect("a buffer");
        app.show_editor(EditorKind::Git, Box::new(Tool { dirty: false }));
        // Never passed through `note_hidden`, as with a restored hidden tab.
        assert!(!app.tabs.hidden_since.contains_key(&tab));

        app.seed_hidden_idle_tabs(now);
        assert_eq!(app.bury_idle_tabs(now), Some(now + LIMIT));
        assert!(app.layout().contains(tab));

        assert_eq!(app.bury_idle_tabs(now + LIMIT), None);
        assert!(!app.layout().contains(tab), "buried once the deadline hits");
        assert!(app.open_tabs.is_buried(buffer));
    }

    #[test]
    fn test_bury_hidden_tools_buries_them_now_and_keeps_what_the_timer_keeps() {
        let mut app = App::new();
        app.config.tabs.bury_after = None;
        let tool = app.show_editor(EditorKind::Dir, Box::new(Tool { dirty: false }));
        let dirty = app.show_editor(EditorKind::Diff, Box::new(Tool { dirty: true }));
        let text = app.show_editor(EditorKind::Text, Box::new(Tool { dirty: false }));
        let front = app.show_editor(EditorKind::Git, Box::new(Tool { dirty: false }));
        let buffer = app.open_tabs.buffer_of(&tool).expect("a buffer");

        app.bury_hidden_tools();
        assert!(!app.layout().contains(tool), "hidden, with no limit set");
        assert!(app.open_tabs.is_buried(buffer), "its buffer is kept");
        for (tab, why) in [
            (dirty, "unsaved changes stay"),
            (text, "a text editor stays"),
            (front, "the tab on screen stays"),
        ] {
            assert!(app.layout().contains(tab), "{why}");
        }
        assert!(app.stale_records().is_empty(), "nothing left behind");
    }

    #[test]
    fn test_bury_idle_tabs_asks_for_no_wakeup_when_nothing_is_waiting() {
        let now = Instant::now();
        let mut app = App::new();
        app.config.tabs.bury_after = Some(LIMIT);
        assert_eq!(app.bury_idle_tabs(now), None);
    }
}
