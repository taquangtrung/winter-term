//! What the renderer draws of the shown Floating Terminal: its grid in its
//! frame, as the focused pane's would be, with the marks a pane's overlays
//! lay on it (searches, labels, a selection), worked out as a pane's are.

use misty::{Rect, ScrollbarShow};

use winter_model::layout::TabId;
use winter_model::mode::Mode;

use super::{PaneCursor, PaneFocus, cursor_line_row, effective_cursor_shape, pane_cursor};
use crate::config::Config;
use crate::render::renderer::PaneView;
use crate::window::Selection;
use crate::window::layout::open_tabs::OpenTabs;

// ========================================================================
// Data Structures
// ========================================================================

/// The marks laid on the Floating Terminal, as on a pane: its entry in the
/// frame's pane overlays, and the selection, where it is the terminal's.
pub(super) struct FloatingMarks<'a> {
    /// Its brackets' rainbow colors.
    pub(super) bracket_colors: &'a [(usize, usize, (u8, u8, u8))],
    /// The `f`/`t` jump labels.
    pub(super) find_labels: &'a [(usize, usize, char)],
    /// The URL currently under the pointer, if any.
    pub(super) hovered_url: Option<&'a str>,
    /// The quick-select labels.
    pub(super) quick_labels: &'a [(usize, usize, char)],
    /// Whether the Floating Terminal's scrollbar is being dragged.
    pub(super) scrollbar_active: bool,
    /// Whether the pointer is hovering over the Floating Terminal's scrollbar.
    pub(super) scrollbar_hover: bool,
    /// The search's current match, and every match.
    pub(super) search_current: &'a [(usize, usize)],
    pub(super) search_matches: &'a [(usize, usize)],
    /// The selection, whichever tab it is in.
    pub(super) selection: Option<&'a Selection>,
    /// Its sentences' tints.
    pub(super) sentence_spans: &'a [(usize, usize, usize, u8)],
}

/// Where the cursor's and the text's blinking stand this frame.
#[derive(Clone, Copy)]
pub(super) struct Blinks {
    /// Whether the cursor is in its lit phase.
    pub(super) cursor: bool,
    /// Whether blinking text (SGR 5) shows.
    pub(super) text: bool,
}

// ========================================================================
// Functions
// ========================================================================

/// The view of the Floating Terminal `tab` among `tabs`, its text in `rect`,
/// with the keyboard, drawn as `config` says; `None` when it has no terminal.
pub(super) fn floating_pane_view<'a>(
    tabs: &'a OpenTabs,
    tab: TabId,
    rect: Rect,
    config: &Config,
    blinks: Blinks,
    window_focused: bool,
    marks: FloatingMarks<'a>,
) -> Option<PaneView<'a>> {
    let terminal = tabs.terminal(&tab)?;
    let grid = terminal.grid();
    let selection = marks.selection.filter(|selection| selection.tab == tab);
    let mode = tabs.mode(&tab).unwrap_or_default();
    let navigating = matches!(mode, Mode::Normal | Mode::Visual);
    let config_shape = match mode {
        Mode::Insert => config.cursor.insert,
        Mode::Normal => config.cursor.normal,
        Mode::Visual => config.cursor.visual,
    };
    let PaneCursor { unfocused, visible } = pane_cursor(
        PaneFocus {
            pane: true,
            window: window_focused,
        },
        !grid.cursor_visible(),
        &config.cursor,
        blinks.cursor,
    );
    let hovered_link = marks
        .hovered_url
        .map(|url| grid.find_link_id(url))
        .unwrap_or(0);
    let scrollbar_opacity = match config.scrollbar {
        ScrollbarShow::Always => 1.0,
        ScrollbarShow::Never => 0.0,
        ScrollbarShow::Auto
            if window_focused || marks.scrollbar_hover || marks.scrollbar_active =>
        {
            1.0
        }
        ScrollbarShow::Auto => 0.0,
    };
    Some(PaneView {
        area: rect,
        blink_visible: blinks.text,
        block_band: None,
        bracket_colors: marks.bracket_colors,
        cursor_line_alone: false,
        cursor_line_row: cursor_line_row(mode, tabs.nav_cursor(&tab)),
        cursor_shape: effective_cursor_shape(
            !terminal.is_at_prompt(),
            grid.reported_cursor_shape(),
            config_shape,
        ),
        cursor_unfocused: unfocused,
        cursor_visible: visible,
        dim: false,
        find_labels: marks.find_labels,
        focused: true,
        grid,
        gutter: Vec::new(),
        hovered_link,
        jump_target_row: None,
        labels: (!marks.quick_labels.is_empty()).then_some(marks.quick_labels),
        line_flash: None,
        nav_cursor: navigating.then(|| tabs.nav_cursor(&tab)).flatten(),
        nav_cursor_visible: unfocused || !config.cursor.blink || blinks.cursor,
        outlines: &[],
        overlay: None,
        rect,
        scroll_offset: grid.scroll_offset(),
        scrollback_len: grid.history_len(),
        scrollbar_active: marks.scrollbar_active,
        scrollbar_cover: 0.0,
        scrollbar_hover: marks.scrollbar_hover,
        scrollbar_opacity,
        search_current: marks.search_current,
        search_matches: marks.search_matches,
        selection: selection.map(|s| (s.start_row, s.start_col, s.end_row, s.end_col)),
        selection_block: selection.is_some_and(|s| s.block),
        sentence_spans: marks.sentence_spans,
        toolbar: None,
        url_underline: config.url_underline,
    })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::App;
    use crate::window::test_support::idle_terminal;

    #[test]
    fn test_the_floating_terminal_shows_the_marks_a_pane_would() {
        let mut app = App::new();
        app.show_floating_for(None, idle_terminal());
        let tab = app.floating_terminal_shown().expect("shown");
        let selection = |tab| Selection {
            block: true,
            end_col: 4,
            end_row: 1,
            start_col: 0,
            start_row: 0,
            tab,
        };
        let (ours, theirs) = (selection(tab), selection(TabId(tab.0 + 1)));
        let found = [(0, 2), (1, 2)];
        let labels = [(0, 1, 'a')];
        let view = |selected: &Selection| {
            let marks = FloatingMarks {
                bracket_colors: &[],
                find_labels: &labels,
                hovered_url: None,
                quick_labels: &labels,
                scrollbar_active: false,
                scrollbar_hover: false,
                search_current: &found[..1],
                search_matches: &found,
                selection: Some(selected),
                sentence_spans: &[],
            };
            let blinks = Blinks {
                cursor: true,
                text: true,
            };
            let rect = Rect::new(0.0, 0.0, 400.0, 200.0);
            let view =
                floating_pane_view(&app.open_tabs, tab, rect, &app.config, blinks, true, marks)
                    .expect("a terminal");
            (
                view.selection,
                view.selection_block,
                view.search_matches.len(),
                view.find_labels.len(),
                view.labels.is_some(),
            )
        };
        // Visual mode's selection, `/`'s matches, and the `f` and jump
        // labels all show, as on a pane.
        assert_eq!(view(&ours), (Some((0, 0, 1, 4)), true, 2, 1, true));
        // A selection in another tab is that tab's.
        assert_eq!(view(&theirs).0, None);
    }
}
