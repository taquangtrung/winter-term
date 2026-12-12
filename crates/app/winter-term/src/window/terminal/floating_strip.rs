//! Project tab strip for the Floating Terminal header: flat tabs, each followed
//! by a short vertical separator, with the active project marked by an accent
//! underline on the header's bottom line and an accent-tinted icon.

use std::time::Instant;

use misty::widgets::{draw_styled_label, styled_label_width};
use misty::{
    BoxStyle, EventCx, Frame, IconSet, Input, Interaction, Point, PointerButton, Rect, Rgba, Role,
    StyledText, Svg, TextColor, Theme, ThemeToken,
};

// ========================================================================
// Constants
// ========================================================================

/// Thickness of the active tab's accent underline, in logical pixels.
const ACCENT_UNDERLINE: f32 = 2.0;

/// Diameter of the unseen-attention indicator dot, in logical pixels.
const ATTENTION_DOT_SIZE: f32 = 5.0;

/// Thickness of the bottom and vertical separator hairlines, in logical pixels.
const HAIRLINE: f32 = 1.0;

/// Icon side length as a share of the cell height.
const ICON_HEIGHT_SHARE: f32 = 0.78;

/// Gap between the leading icon and the title, and between the title and the
/// trailing status mark, in logical pixels.
const ITEM_GAP: f32 = 6.0;

/// Mix share of `theme.surface` into `theme.accent` while the window is
/// unfocused.
const INACTIVE_ACCENT_SHARE: f32 = 0.45;

/// Horizontal padding inside a tab on the left and on the right, in logical
/// pixels.
const TAB_PAD_LEFT: f32 = 10.0;
const TAB_PAD_RIGHT: f32 = 10.0;

/// Preferred width bounds for one project tab, in logical pixels.
const MIN_TAB_WIDTH: f32 = 110.0;
const MAX_TAB_WIDTH: f32 = 220.0;

/// Mix share of `theme.background` into `theme.border` for vertical tab
/// separators, matching the softness of bordered strips.
const SEPARATOR_BG_SHARE: f32 = 0.2;

/// Height of a vertical tab separator as a share of the tab's height above
/// the bottom line, centered in it.
const SEPARATOR_HEIGHT_SHARE: f32 = 0.5;

/// Width reserved for a trailing status mark (spinner, badge, or dot), in
/// logical pixels.
const STATUS_MARK_WIDTH: f32 = 14.0;

// ========================================================================
// Data Structures
// ========================================================================

/// Project switcher strip drawn in the Floating Terminal's header.
#[derive(Clone, Debug, Default)]
pub(super) struct FloatingStrip {
    /// Index of the currently shown project tab, if any.
    active: Option<usize>,
    /// Last drawn strip bounds, for hit testing.
    bar: Rect,
    /// Index of the tab currently under the pointer, if any.
    hovered: Option<usize>,
    /// Bundled monochrome icons used by tabs and badges.
    icons: IconSet,
    /// Project tabs in display order.
    items: Vec<FloatingTabItem>,
    /// Last laid-out tab rectangles, parallel to `items`.
    slots: Vec<Rect>,
    /// Epoch when busy spinners began turning, if any tab is busy.
    spinner_epoch: Option<Instant>,
    /// Whether the OS window currently holds focus.
    window_focused: bool,
}

/// One project entry in a [`FloatingStrip`].
#[derive(Clone, Debug)]
pub(super) struct FloatingTabItem {
    /// Whether an agent in this terminal is waiting unseen.
    pub(super) attention: bool,
    /// Optional status badge (asking symbol or background work spinner).
    pub(super) badge: Option<FloatingBadge>,
    /// Whether this terminal is actively working.
    pub(super) busy: bool,
    /// Bundled icon name drawn before the label.
    pub(super) icon: Option<String>,
    /// Project display label.
    pub(super) label: String,
}

/// Trailing status indicator on a Floating Terminal tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum FloatingBadge {
    /// An agent is asking for input, shown as a warning-tinted symbol.
    Asking(String),
    /// An agent left background shells or subagents running, shown as a
    /// themed spinner.
    Background(ThemeToken),
}

/// Outcome of offering a pointer event to a [`FloatingStrip`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FloatingStripResponse {
    /// The tab at this index was clicked.
    Activated(usize),
    /// The strip consumed the event (hover change or click on empty bar).
    Handled,
    /// The event fell outside the strip.
    Ignored,
}

// ========================================================================
// FloatingStrip
// ========================================================================

impl FloatingStrip {
    /// An empty Floating Terminal header strip.
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Index of the active project tab, if any.
    #[cfg(test)]
    pub(super) fn active(&self) -> Option<usize> {
        self.active
    }

    /// Number of project tabs currently in the strip.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the icon `name` is loaded on this strip.
    #[cfg(test)]
    pub(super) fn has_icon(&self, name: &str) -> bool {
        self.icons.get(name).is_some()
    }

    /// Register a monochrome SVG icon under `name`.
    pub(super) fn insert_icon(&mut self, name: impl Into<String>, svg: Svg) {
        self.icons.insert(name.into(), svg);
    }

    /// Replace the strip's project tabs and mark `active` as shown.
    pub(super) fn set_items(&mut self, items: Vec<FloatingTabItem>, active: Option<usize>) {
        self.items = items;
        self.active = active.filter(|&index| index < self.items.len());
        if self.hovered.is_some_and(|index| index >= self.items.len()) {
            self.hovered = None;
        }
        self.sync_spinner_epoch();
    }

    /// Update the live standing indicators and window focus state.
    pub(super) fn sync_states(
        &mut self,
        states: impl IntoIterator<Item = (bool, bool, Option<FloatingBadge>)>,
        window_focused: bool,
    ) {
        for (item, (busy, attention, badge)) in self.items.iter_mut().zip(states) {
            item.busy = busy;
            item.attention = attention;
            item.badge = badge;
        }
        self.window_focused = window_focused;
        self.sync_spinner_epoch();
    }

    /// Draw the flat separated tab strip into `bar` and record tab bounds,
    /// over the header fill its owner draws under it.
    pub(super) fn draw(&mut self, frame: &mut Frame, bar: Rect, theme: &Theme) {
        let scale = frame.scale_factor() as f32;
        let stroke = scale_px(HAIRLINE, scale).max(1.0);
        let cell_h = frame.cell_metrics().height;
        let icon_side = (cell_h * ICON_HEIGHT_SHARE).round().max(1.0);
        let gap = scale_px(ITEM_GAP, scale);
        let pad_left = scale_px(TAB_PAD_LEFT, scale);
        let pad_right = scale_px(TAB_PAD_RIGHT, scale);
        let status_w = scale_px(STATUS_MARK_WIDTH, scale);

        let preferred: Vec<f32> = self
            .items
            .iter()
            .map(|item| {
                let label = StyledText::plain(
                    item.label.as_str(),
                    TextColor::Token(ThemeToken::Foreground),
                );
                let title_w = styled_label_width(frame, theme, &label);
                let icon_w = match item.icon.is_some() {
                    true => icon_side + gap,
                    false => 0.0,
                };
                let mark_w = match has_status_mark(item) {
                    true => gap + status_w,
                    false => 0.0,
                };
                pad_left + icon_w + title_w + mark_w + pad_right
            })
            .collect();

        self.slots = layout_tabs(bar, &preferred, scale);
        self.bar = bar;

        let accent_color = match self.window_focused {
            true => theme.accent,
            false => theme.accent.mix(theme.surface, INACTIVE_ACCENT_SHARE),
        };
        let sep_color = theme.border.mix(theme.background, SEPARATOR_BG_SHARE);

        for (index, (item, &slot)) in self.items.iter().zip(&self.slots).enumerate() {
            let is_active = self.active == Some(index);
            let is_hovered = self.hovered == Some(index);

            let state = Interaction {
                hover: f32::from(u8::from(is_hovered)),
                ..Interaction::default()
            };
            let mut look = theme.look(Role::Item, state, frame.scale_factor());
            look.corner_radius = 0.0;
            frame.draw_look(slot, &look);

            let icon_color = match (is_active, is_hovered) {
                (true, _) => accent_color,
                (false, true) => theme.foreground,
                (false, false) => theme.muted,
            };
            let text_token = match is_active || is_hovered {
                true => ThemeToken::Foreground,
                false => ThemeToken::Muted,
            };

            let mut cursor_x = slot.x + pad_left;
            let content_h = (slot.height - stroke).max(1.0);
            if let Some(name) = item.icon.as_deref() {
                let side = icon_side.min(content_h - 2.0).max(1.0);
                let icon_rect = Rect::new(
                    cursor_x.round(),
                    (slot.y + (content_h - side) / 2.0).round(),
                    side,
                    side,
                );
                frame.draw_named_icon(&self.icons, name, icon_rect, icon_color);
                cursor_x += side + gap;
            }

            let mark_space = match has_status_mark(item) {
                true => gap + status_w,
                false => 0.0,
            };
            let right_edge = (slot.x + slot.width - pad_right).max(cursor_x);
            let title_room = (right_edge - mark_space - cursor_x).max(0.0);
            let title_y = (slot.y + (content_h - cell_h) / 2.0).round();
            if title_room > 0.0 {
                let clip = Rect::new(cursor_x, slot.y, title_room, content_h);
                let label = StyledText::plain(item.label.as_str(), TextColor::Token(text_token));
                draw_styled_label(frame, theme, &label, Point::new(cursor_x, title_y), clip);
            }

            if has_status_mark(item) {
                let mark_rect = Rect::new(
                    (right_edge - status_w).round(),
                    (slot.y + (content_h - status_w) / 2.0).round(),
                    status_w,
                    status_w,
                );
                self.draw_status_mark(frame, theme, item, mark_rect, title_y, scale);
            }
        }

        // A short separator after every tab, the active one's included.
        for slot in &self.slots {
            if let Some(line) = separator_rect(*slot, bar, stroke) {
                frame.fill_rect_over_text(line, sep_color);
            }
        }

        // Continuous hairline separating the header strip from the terminal.
        let bottom = Rect::new(bar.x, bar.y + bar.height - stroke, bar.width, stroke);
        frame.fill_rect_over_text(bottom, theme.border);

        // The active tab's underline goes over that hairline.
        if let Some(slot) = self.active.and_then(|index| self.slots.get(index)) {
            let underline = active_underline_rect(*slot, scale);
            frame.fill_rect_over_text(underline, accent_color);
        }
    }

    /// Handle pointer movement, leaving, and left clicks on the strip.
    pub(super) fn handle(&mut self, input: &Input, cx: &mut EventCx<'_>) -> FloatingStripResponse {
        match input {
            Input::PointerMoved(point) => {
                let hit = self.hit_test(*point);
                if self.hovered != hit {
                    self.hovered = hit;
                    cx.request_redraw();
                    return FloatingStripResponse::Handled;
                }
                match hit.is_some() {
                    true => FloatingStripResponse::Handled,
                    false => FloatingStripResponse::Ignored,
                }
            }
            Input::PointerLeft => {
                if self.hovered.take().is_some() {
                    cx.request_redraw();
                }
                FloatingStripResponse::Ignored
            }
            Input::PointerButton(button) => {
                if !button.pressed || button.button != PointerButton::Left {
                    return FloatingStripResponse::Ignored;
                }
                match self.hit_test(button.position) {
                    Some(index) => {
                        self.active = Some(index);
                        cx.request_redraw();
                        FloatingStripResponse::Activated(index)
                    }
                    None if self.bar.contains(button.position) => FloatingStripResponse::Handled,
                    None => FloatingStripResponse::Ignored,
                }
            }
            _ => FloatingStripResponse::Ignored,
        }
    }

    /// Tab index at `point`, if any.
    pub(super) fn hit_test(&self, point: Point) -> Option<usize> {
        self.slots.iter().position(|slot| slot.contains(point))
    }

    /// Last drawn bounds of tab `index`, for anchoring tooltips.
    pub(super) fn tab_rect(&self, index: usize) -> Option<Rect> {
        self.slots.get(index).copied()
    }

    /// Draw the trailing busy spinner, standing badge, or attention dot.
    fn draw_status_mark(
        &self,
        frame: &mut Frame,
        theme: &Theme,
        item: &FloatingTabItem,
        mark_rect: Rect,
        title_y: f32,
        scale: f32,
    ) {
        if item.busy {
            if let Some(epoch) = self.spinner_epoch {
                frame.draw_spinner(epoch, mark_rect, title_y, theme.color(ThemeToken::Busy));
            }
            return;
        }
        if let Some(badge) = &item.badge {
            match badge {
                FloatingBadge::Asking(symbol) => {
                    frame.draw_named_icon(
                        &self.icons,
                        symbol,
                        mark_rect,
                        theme.color(ThemeToken::Warning),
                    );
                }
                FloatingBadge::Background(color) => {
                    if let Some(epoch) = self.spinner_epoch {
                        frame.draw_spinner(epoch, mark_rect, title_y, theme.color(*color));
                    }
                }
            }
            return;
        }
        if item.attention {
            let dot_size = scale_px(ATTENTION_DOT_SIZE, scale).max(2.0);
            let dot = Rect::new(
                (mark_rect.x + (mark_rect.width - dot_size) / 2.0).round(),
                (mark_rect.y + (mark_rect.height - dot_size) / 2.0).round(),
                dot_size,
                dot_size,
            );
            let dot_style = BoxStyle {
                border: None,
                corner_radius: dot_size / 2.0,
                fill: Rgba::from(theme.accent),
                shadow: None,
            };
            frame.draw_box(dot, &dot_style);
        }
    }

    /// Start or clear the spinner epoch based on whether any tab animates.
    fn sync_spinner_epoch(&mut self) {
        let animating = self
            .items
            .iter()
            .any(|item| item.busy || matches!(item.badge, Some(FloatingBadge::Background(_))));
        match animating {
            true => {
                self.spinner_epoch.get_or_insert_with(Instant::now);
            }
            false => self.spinner_epoch = None,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Scale logical pixels `px` by `scale`, rounded to whole physical pixels.
fn scale_px(px: f32, scale: f32) -> f32 {
    (px * scale).round()
}

/// Whether `item` displays a trailing status mark.
fn has_status_mark(item: &FloatingTabItem) -> bool {
    item.busy || item.attention || item.badge.is_some()
}

/// Geometry of the active tab's accent underline: across the bottom of
/// `slot`, over the header's bottom hairline.
fn active_underline_rect(slot: Rect, scale: f32) -> Rect {
    let thickness = scale_px(ACCENT_UNDERLINE, scale).max(1.0);
    Rect::new(
        slot.x.round(),
        (slot.y + slot.height - thickness).round(),
        slot.width.round(),
        thickness,
    )
}

/// Geometry of the short vertical separator at the right edge of `slot`,
/// centered above the bottom hairline; `None` when it would fall outside
/// `bar`.
fn separator_rect(slot: Rect, bar: Rect, stroke: f32) -> Option<Rect> {
    let x = (slot.x + slot.width).round();
    if x <= bar.x || x + stroke > bar.x + bar.width {
        return None;
    }
    let content_h = (slot.height - stroke).max(0.0);
    let height = (content_h * SEPARATOR_HEIGHT_SHARE).round().max(stroke);
    let y = (slot.y + (content_h - height) / 2.0).round();
    Some(Rect::new(x, y, stroke, height))
}

/// Lay out project tabs left-to-right inside `bar`, clamping each to the
/// preferred range and shrinking evenly if the total exceeds `bar.width`.
fn layout_tabs(bar: Rect, preferred: &[f32], scale: f32) -> Vec<Rect> {
    let count = preferred.len();
    if count == 0 || bar.width <= 0.0 || bar.height <= 0.0 {
        return Vec::new();
    }
    let min_w = scale_px(MIN_TAB_WIDTH, scale);
    let max_w = scale_px(MAX_TAB_WIDTH, scale);
    let clamped: Vec<f32> = preferred
        .iter()
        .map(|&width| width.round().clamp(min_w, max_w))
        .collect();
    let total: f32 = clamped.iter().sum();

    let widths: Vec<f32> = if total <= bar.width {
        clamped
    } else {
        let ratio = bar.width / total;
        clamped
            .iter()
            .map(|&width| (width * ratio).floor().max(1.0))
            .collect()
    };

    let mut x = bar.x;
    let mut slots = Vec::with_capacity(count);
    for width in widths {
        let clamped_w = width.min((bar.x + bar.width - x).max(0.0));
        slots.push(Rect::new(x, bar.y, clamped_w, bar.height));
        x += clamped_w;
    }
    slots
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    use misty::{ButtonInput, Mods};

    fn sample_items() -> Vec<FloatingTabItem> {
        vec![
            FloatingTabItem {
                attention: false,
                badge: None,
                busy: false,
                icon: None,
                label: "winter-term".to_string(),
            },
            FloatingTabItem {
                attention: false,
                badge: None,
                busy: false,
                icon: None,
                label: "Window".to_string(),
            },
        ]
    }

    #[test]
    fn test_layout_shrinks_tabs_to_fit_narrow_bar_without_overlap() {
        let bar = Rect::new(10.0, 20.0, 180.0, 32.0);
        let preferred = [140.0, 160.0, 120.0];
        let slots = layout_tabs(bar, &preferred, 1.0);
        assert_eq!(slots.len(), preferred.len());
        for pair in slots.windows(2) {
            assert_eq!(
                pair[0].x + pair[0].width,
                pair[1].x,
                "adjacent tabs meet cleanly at their separator"
            );
        }
        let last = slots.last().expect("non-empty");
        assert!(
            last.x + last.width <= bar.x + bar.width,
            "tabs never overflow the strip bounds"
        );
    }

    #[test]
    fn test_active_underline_spans_the_tab_on_the_header_s_bottom_line() {
        let slot = Rect::new(20.0, 10.0, 140.0, 32.0);
        let underline = active_underline_rect(slot, 1.0);
        assert_eq!(underline.x, slot.x);
        assert_eq!(underline.width, slot.width);
        assert_eq!(underline.height, ACCENT_UNDERLINE);
        assert_eq!(
            underline.y + underline.height,
            slot.y + slot.height,
            "it sits on the bottom edge, over the hairline"
        );
    }

    #[test]
    fn test_every_tab_gets_a_short_centered_separator_inside_the_bar() {
        let bar = Rect::new(0.0, 0.0, 400.0, 33.0);
        let slots = layout_tabs(bar, &[140.0, 120.0, 130.0], 1.0);
        for slot in &slots {
            let line = separator_rect(*slot, bar, 1.0).expect("a separator after every tab");
            assert_eq!(line.x, slot.x + slot.width);
            assert!(line.y > slot.y, "short of the top");
            assert!(
                line.y + line.height < slot.y + slot.height - 1.0,
                "short of the bottom line"
            );
        }
        let past_end = Rect::new(300.0, 0.0, 100.0, 33.0);
        assert_eq!(
            separator_rect(past_end, bar, 1.0),
            None,
            "none past the bar's right edge"
        );
    }

    #[test]
    fn test_pointer_hover_and_click_activate_matching_tab() {
        let mut strip = FloatingStrip::new();
        strip.set_items(sample_items(), Some(0));
        strip.bar = Rect::new(0.0, 0.0, 300.0, 32.0);
        strip.slots = layout_tabs(strip.bar, &[140.0, 110.0], 1.0);
        let mut window = misty::testing::TestWindow::new(400, 200);

        let second_center = Point::new(
            strip.slots[1].x + strip.slots[1].width / 2.0,
            strip.slots[1].y + strip.slots[1].height / 2.0,
        );
        assert_eq!(
            strip.handle(&Input::PointerMoved(second_center), &mut window.cx()),
            FloatingStripResponse::Handled
        );
        assert_eq!(strip.hovered, Some(1));

        let click = Input::PointerButton(ButtonInput {
            button: PointerButton::Left,
            mods: Mods::NONE,
            position: second_center,
            pressed: true,
        });
        assert_eq!(
            strip.handle(&click, &mut window.cx()),
            FloatingStripResponse::Activated(1)
        );
        assert_eq!(strip.active(), Some(1));

        assert_eq!(
            strip.handle(&Input::PointerLeft, &mut window.cx()),
            FloatingStripResponse::Ignored
        );
        assert_eq!(strip.hovered, None);
    }
}
