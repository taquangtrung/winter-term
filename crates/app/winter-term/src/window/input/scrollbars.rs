//! The scrollbars of the tabs Winter draws the grid of (terminals and grid
//! pages). Each is misty's [`Scrollbar`], kept in `parts.scrollbars`, and
//! the one along the bottom of a page wider than its pane in
//! `parts.scrollbars_across`,
//! which says how it looks and what a press, a drag, or a hover does. This
//! lays each one over its tab's rows ([`App::sync_scrollbars`], before a
//! frame is drawn and before the pointer is offered to them), offers it the
//! pointer before anything under it (a split's resize zone, the text, the
//! program), and scrolls the tab to the offset it answers with, in rows
//! from the top.

use std::collections::HashMap;
use std::time::Instant;

use misty::widgets::{ScrollMetrics, Scrollbar, ScrollbarResponse};
use misty::{ButtonInput, Input, Point, PointerButton, Rect};
use winter_model::editor::ScrollPosition;
use winter_model::layout::TabId;

use crate::render::{pane_track, pane_track_across};
use crate::window::{APPROX_CELL_HEIGHT, App};

// ========================================================================
// Data Structures
// ========================================================================

/// Which of a tab's two scrollbars: the one down its right or the one
/// along its bottom.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Along {
    Across,
    Down,
}

/// Both of a tab's bars, down first.
const BOTH: [Along; 2] = [Along::Down, Along::Across];

// ========================================================================
// App: the pointer on the scrollbars
// ========================================================================

impl App {
    /// Offers the pointer `input` to the scrollbars under the pointer,
    /// only to the one dragged while one is, scrolling a tab its bar moves;
    /// says whether a bar took it, so nothing under it should.
    pub(in crate::window) fn offer_to_scrollbars(&mut self, input: &Input) -> bool {
        let now = Instant::now();
        self.sync_scrollbars(now);
        let bars: Vec<(TabId, Along)> = match self.dragged_bar() {
            Some(dragged) => vec![dragged],
            None => self
                .pointer_rects()
                .into_iter()
                .flat_map(|(tab, _)| BOTH.map(|along| (tab, along)))
                .collect(),
        };
        let mut took = None;
        for (tab, along) in bars {
            let Some(bar) = self.bars_mut(along).get_mut(&tab) else {
                continue;
            };
            match bar.handle(input, now) {
                ScrollbarResponse::ScrollTo(offset) => {
                    match along {
                        Along::Down => self.scroll_tab_to(tab, offset),
                        Along::Across => self.scroll_tab_across_to(tab, offset),
                    }
                    took = Some(tab);
                }
                ScrollbarResponse::Took => took = Some(tab),
                ScrollbarResponse::Changed => self.dirty = true,
                _ => {}
            }
            if took.is_some() && !matches!(input, Input::PointerMoved(_)) {
                break;
            }
        }
        let Some(tab) = took else {
            return false;
        };
        let pressed = matches!(input, Input::PointerButton(button) if button.pressed);
        if pressed && !self.is_floating_terminal(tab) {
            self.set_focus(tab);
        }
        self.dirty = true;
        true
    }

    /// Offers a press (`pressed`) or release of `button` at the pointer to
    /// the scrollbars; says whether a bar took it.
    pub(in crate::window) fn offer_button_to_scrollbars(
        &mut self,
        pressed: bool,
        button: PointerButton,
    ) -> bool {
        let (x, y) = self.input.pointer.cursor_pos;
        let at = Point::new(x, y);
        let button = match pressed {
            true => ButtonInput::press(button, at),
            false => ButtonInput::release(button, at),
        };
        self.offer_to_scrollbars(&Input::PointerButton(button))
    }

    /// The tab whose scrollbar's thumb is being dragged, if any.
    pub(in crate::window) fn dragged_scrollbar(&self) -> Option<TabId> {
        self.dragged_bar().map(|(tab, _)| tab)
    }

    /// The bar whose thumb is being dragged, and its tab, if any.
    fn dragged_bar(&self) -> Option<(TabId, Along)> {
        BOTH.into_iter().find_map(|along| {
            self.bars(along)
                .iter()
                .find(|(_, bar)| bar.is_dragging())
                .map(|(tab, _)| (*tab, along))
        })
    }

    /// The tabs' bars running `along`.
    fn bars(&self, along: Along) -> &HashMap<TabId, Scrollbar> {
        match along {
            Along::Down => &self.parts.scrollbars,
            Along::Across => &self.parts.scrollbars_across,
        }
    }

    /// The tabs' bars running `along`, to change.
    fn bars_mut(&mut self, along: Along) -> &mut HashMap<TabId, Scrollbar> {
        match along {
            Along::Down => &mut self.parts.scrollbars,
            Along::Across => &mut self.parts.scrollbars_across,
        }
    }

    /// The tab whose scrollbar holds `(x, y)`, or is being dragged: where
    /// the pointer is the arrow and a press scrolls.
    pub(in crate::window) fn scrollbar_at(&self, x: f32, y: f32) -> Option<TabId> {
        let point = Point::new(x, y);
        self.dragged_scrollbar().or_else(|| {
            self.pointer_rects().into_iter().find_map(|(tab, _)| {
                BOTH.into_iter()
                    .filter_map(|along| self.bars(along).get(&tab))
                    .any(|bar| bar.is_over(point))
                    .then_some(tab)
            })
        })
    }

    /// The tab whose scrollbar the pointer is over or drags, if any.
    pub(in crate::window) fn scrollbar_under_pointer(&self) -> Option<TabId> {
        let (x, y) = self.input.pointer.cursor_pos;
        match self.input.pointer.in_window {
            true => self.scrollbar_at(x, y),
            false => self.dragged_scrollbar(),
        }
    }

    /// Lays each shown tab's scrollbar down the right of its pane, short of
    /// the separator beside it, over the rows it holds as of `now`, and the
    /// one along its bottom while its content is wider than it; drops the
    /// bars of tabs no longer shown.
    pub(in crate::window) fn sync_scrollbars(&mut self, now: Instant) {
        let mut tabs = self.pane_rects();
        if let Some(tab) = self.floating_terminal_shown() {
            tabs.push((tab, self.floating_terminal_text()));
        }
        let cell_height = self
            .renderer
            .as_ref()
            .map_or(APPROX_CELL_HEIGHT as f32, |renderer| renderer.cell_size().1);
        let scale_factor = f64::from(self.layout().scale());
        for along in BOTH {
            self.bars_mut(along)
                .retain(|tab, _| tabs.iter().any(|(id, _)| id == tab));
        }
        for (tab, rect) in tabs {
            let room = self.scrollbar_room(tab, Self::layout_rect_to_pane(rect));
            let down = self.scroll_metrics(tab).filter(|m| m.content > m.view);
            let across = self.scroll_metrics_across(tab);
            let across_track = pane_track_across(room, cell_height, scale_factor, down.is_some());
            let mut down_track = pane_track(room, cell_height, scale_factor);
            if across.is_some() {
                down_track.height = (down_track.height - across_track.height).max(0.0);
            }
            let bar = self
                .parts
                .scrollbars
                .entry(tab)
                .or_insert_with(Scrollbar::vertical);
            lay_bar(
                bar,
                down.map(|metrics| (down_track, metrics)),
                scale_factor,
                now,
            );
            if across.is_none() && !self.parts.scrollbars_across.contains_key(&tab) {
                continue;
            }
            let bar = self
                .parts
                .scrollbars_across
                .entry(tab)
                .or_insert_with(Scrollbar::horizontal);
            lay_bar(
                bar,
                across.map(|metrics| (across_track, metrics)),
                scale_factor,
                now,
            );
        }
    }

    /// How far `tab` is scrolled across, for a page whose content is wider
    /// than its pane; `None` for any other tab.
    fn scroll_metrics_across(&self, tab: TabId) -> Option<ScrollMetrics> {
        let position = self.open_tabs.page(&tab)?.page.scroll_position_across()?;
        Some(metrics_of(position)).filter(|m| m.content > m.view)
    }

    /// How far `tab` is scrolled, in rows: a terminal through its
    /// scrollback, a grid page through its rows; `None` for a tab Winter
    /// draws no bar for.
    fn scroll_metrics(&self, tab: TabId) -> Option<ScrollMetrics> {
        if let Some(terminal) = self.open_tabs.terminal(&tab) {
            let grid = terminal.grid();
            let (rows, back) = (grid.rows(), grid.history_len());
            let top = back.saturating_sub(grid.scroll_offset());
            return Some(ScrollMetrics::new(
                (rows + back) as f32,
                rows as f32,
                top as f32,
            ));
        }
        let position = self.open_tabs.page(&tab)?.page.scroll_position()?;
        Some(metrics_of(position))
    }

    /// Scrolls `tab` so its top row is `top` rows down from the start of
    /// what it holds: a terminal's scrollback, a page's rows.
    fn scroll_tab_to(&mut self, tab: TabId, top: f32) {
        let top = top.round().max(0.0) as usize;
        if let Some(terminal) = self.open_tabs.terminal_mut(&tab) {
            let back = terminal.grid().history_len();
            terminal
                .grid_mut()
                .set_scroll_offset(back.saturating_sub(top));
        } else if let Some(slot) = self.open_tabs.page_mut(&tab) {
            let outcome = slot.page.scroll_to(top);
            self.act_on_editor_outcome(tab, outcome);
        }
    }

    /// Scrolls page `tab` so its left edge is `left` units across what it
    /// holds.
    fn scroll_tab_across_to(&mut self, tab: TabId, left: f32) {
        let left = left.round().max(0.0) as usize;
        if let Some(slot) = self.open_tabs.page_mut(&tab) {
            let outcome = slot.page.scroll_across_to(left);
            self.act_on_editor_outcome(tab, outcome);
        }
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// Lays `bar` in its track for its metrics as of `now`, or takes it away
/// when there is nothing to scroll.
fn lay_bar(bar: &mut Scrollbar, laid: Option<(Rect, ScrollMetrics)>, scale: f64, now: Instant) {
    match laid {
        Some((track, metrics)) => bar.set(track, metrics, scale, now),
        None => bar.clear(),
    }
}

/// A page's scroll position as misty's scrollbar measures it.
fn metrics_of(position: ScrollPosition) -> ScrollMetrics {
    ScrollMetrics::new(
        position.total as f32,
        position.visible as f32,
        position.offset as f32,
    )
}
