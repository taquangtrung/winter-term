//! What the renderer draws of the shown Floating Terminal: its grid in its
//! frame, as the focused pane's would be, without the marks a pane's
//! overlays lay on (searches, labels, a selection).

use misty::Rect;

use winter_model::layout::TabId;
use winter_model::mode::Mode;

use super::{PaneCursor, PaneFocus, cursor_line_row, effective_cursor_shape, pane_cursor};
use crate::config::Config;
use crate::render::renderer::PaneView;
use crate::window::layout::open_tabs::OpenTabs;

// ========================================================================
// Data Structures
// ========================================================================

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
) -> Option<PaneView<'a>> {
    let terminal = tabs.terminal(&tab)?;
    let grid = terminal.grid();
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
    Some(PaneView {
        area: rect,
        blink_visible: blinks.text,
        block_band: None,
        bracket_colors: &[],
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
        find_labels: &[],
        focused: true,
        grid,
        gutter: Vec::new(),
        hovered_link: 0,
        jump_target_row: None,
        labels: None,
        line_flash: None,
        nav_cursor: navigating.then(|| tabs.nav_cursor(&tab)).flatten(),
        nav_cursor_visible: unfocused || !config.cursor.blink || blinks.cursor,
        outlines: &[],
        overlay: None,
        rect,
        scroll_offset: grid.scroll_offset(),
        scrollback_len: grid.history_len(),
        scrollbar_active: false,
        scrollbar_hover: false,
        scrollbar_opacity: 0.0,
        search_current: &[],
        search_matches: &[],
        selection: None,
        selection_block: false,
        sentence_spans: &[],
        toolbar: None,
        url_underline: config.url_underline,
    })
}
