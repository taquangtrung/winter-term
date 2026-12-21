//! The standard navigations every page and editor answers: to its top and
//! its bottom, a page up and a page down. The window owns their keys
//! (`C-<home>`, `C-<end>`, `M-S-,`, `M-S-.`, PageUp, PageDown, bound in
//! `keybindings.darl`) and hands each to the focused tab's
//! [`Page::navigate`], so a key that reaches the ends in one tab reaches
//! them in every one. A page never binds those keys itself.

use misty::ScrollStep;

use super::{EditorOutcome, Page};
use crate::input::Key;
use crate::input::table;
use crate::vim::motion::CursorMove;

// ========================================================================
// Constants
// ========================================================================

/// The keys the window owns for the navigations, as `keybindings.darl`
/// binds them: no page, editor, or extension view binds one itself.
/// `M-<` and `M->` are `M-S-,` and `M-S-.` as some layouts report them.
pub const NAV_KEYS: [&str; 8] = [
    "C-<end>", "C-<home>", "M-<", "M->", "M-S-,", "M-S-.", "<next>", "<prior>",
];

// ========================================================================
// Data Structures
// ========================================================================

/// One of the standard navigations, as the window's keys ask for it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Nav {
    /// To the last row, line, or page.
    Bottom,
    /// Down a screen.
    PageDown,
    /// Up a screen.
    PageUp,
    /// To the first row, line, or page.
    Top,
}

// ========================================================================
// Nav
// ========================================================================

impl Nav {
    /// Every navigation, for a test to try each.
    pub const ALL: [Nav; 4] = [Nav::Top, Nav::PageDown, Nav::Bottom, Nav::PageUp];

    /// Where it takes a list's cursor from row `at` of `total`, `page`
    /// rows showing: for a list that keeps a bare index rather than a
    /// `RowCursor`.
    pub fn index(self, at: usize, total: usize, page: usize) -> usize {
        let last = total.saturating_sub(1);
        match self {
            Nav::Bottom => last,
            Nav::PageDown => at.saturating_add(page.max(1)).min(last),
            Nav::PageUp => at.saturating_sub(page.max(1)),
            Nav::Top => 0,
        }
    }

    /// The step it is through content misty scrolls, for a page
    /// scrolling a container of its view ([`PageView::navigate`]).
    ///
    /// [`PageView::navigate`]: super::PageView::navigate
    pub fn scroll_step(self) -> ScrollStep {
        match self {
            Nav::Bottom => ScrollStep::End,
            Nav::PageDown => ScrollStep::Pages(1.0),
            Nav::PageUp => ScrollStep::Pages(-1.0),
            Nav::Top => ScrollStep::Start,
        }
    }

    /// The cursor motion it is over rows, for a page that moves a
    /// `RowCursor` or a `ListView` through its `apply_motion`.
    pub fn motion(self) -> CursorMove {
        match self {
            Nav::Bottom => CursorMove::Bottom,
            Nav::PageDown => CursorMove::PageDown,
            Nav::PageUp => CursorMove::PageUp,
            Nav::Top => CursorMove::Top,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether `key` is one of the [`NAV_KEYS`], however it is spelled.
pub fn is_nav_key(key: &Key) -> bool {
    let key = key.canonical();
    NAV_KEYS
        .iter()
        .filter_map(|spec| table::keys(spec))
        .any(|keys| keys.first().is_some_and(|nav| nav.canonical() == key))
}

/// Carry out `nav` over `page`'s scroll position, for a page that has only
/// that to move through (a picture, a rendered document): the top, the
/// bottom, or a screen up or down. `Ignored` while it has nothing to
/// scroll.
pub fn navigate_by_scroll<P: Page + ?Sized>(page: &mut P, nav: Nav) -> EditorOutcome {
    let Some(at) = page.scroll_position() else {
        return EditorOutcome::Ignored;
    };
    let last = at.total.saturating_sub(at.visible);
    let offset = match nav {
        Nav::Bottom => last,
        Nav::PageDown => (at.offset + at.visible).min(last),
        Nav::PageUp => at.offset.saturating_sub(at.visible),
        Nav::Top => 0,
    };
    page.scroll_to(offset)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::ScrollPosition;
    use crate::editor::test_support::assert_navigates;
    use crate::input::KeyCode;
    use crate::paint::Frame;

    /// A page that only scrolls, a hundred units long with twenty in sight.
    struct Scrolled {
        offset: usize,
    }

    impl Page for Scrolled {
        fn on_shown(&mut self) -> EditorOutcome {
            EditorOutcome::Consumed
        }

        fn title(&self) -> String {
            "Scrolled".to_string()
        }

        fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
            Frame::new(Vec::new())
        }

        fn on_key(&mut self, _key: &Key) -> EditorOutcome {
            EditorOutcome::Ignored
        }

        fn navigate(&mut self, nav: Nav) -> EditorOutcome {
            navigate_by_scroll(self, nav)
        }

        fn scroll_position(&self) -> Option<ScrollPosition> {
            Some(ScrollPosition::new(self.offset, 20, 100))
        }

        fn scroll_to(&mut self, offset: usize) -> EditorOutcome {
            self.offset = offset;
            EditorOutcome::Consumed
        }
    }

    #[test]
    fn test_a_page_that_only_scrolls_navigates_by_its_scroll_position() {
        let mut page = Scrolled { offset: 37 };
        assert_navigates(&mut page, |page| page.offset);
        page.navigate(Nav::Bottom);
        assert_eq!(page.offset, 80, "the last screen, not past it");
        page.navigate(Nav::PageDown);
        assert_eq!(page.offset, 80, "and a page down there stays");
    }

    #[test]
    fn test_a_nav_key_is_known_however_the_layout_spells_it() {
        let alt_shift = |c: char| Key {
            shift: true,
            ..Key::with_alt(KeyCode::Char(c))
        };
        assert!(is_nav_key(&alt_shift(',')), "M-S-,");
        assert!(
            is_nav_key(&Key::with_alt(KeyCode::Char('<'))),
            "M-< unshifted"
        );
        assert!(is_nav_key(&alt_shift('>')), "M-> shifted");
        assert!(is_nav_key(&Key::with_ctrl(KeyCode::Home)));
        assert!(is_nav_key(&Key::plain(KeyCode::PageDown)));
        assert!(
            !is_nav_key(&Key::plain(KeyCode::Home)),
            "plain Home is a view's"
        );
        assert!(
            !is_nav_key(&Key::with_alt(KeyCode::Char(','))),
            "M-, is its own"
        );
        assert!(!is_nav_key(&Key::plain(KeyCode::Char('<'))), "text");
    }

    #[test]
    fn test_a_bare_index_pages_by_the_rows_shown_and_stops_at_either_end() {
        assert_eq!(Nav::PageDown.index(5, 100, 20), 25);
        assert_eq!(Nav::PageDown.index(95, 100, 20), 99, "not past the last");
        assert_eq!(Nav::PageUp.index(5, 100, 20), 0, "not before the first");
        assert_eq!(
            Nav::PageDown.index(5, 100, 0),
            6,
            "a row while none has shown"
        );
        assert_eq!(Nav::Bottom.index(5, 0, 20), 0, "an empty list");
    }
}
