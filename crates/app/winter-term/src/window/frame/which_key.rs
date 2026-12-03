//! The key-hint dialog: a large, window-centered modal listing the keys
//! that may follow a pending prefix or open an editor menu, over a dimmed
//! backdrop, with keycap badges, optional checkboxes, and a close button.

use misty::widgets::{
    Checkbox, FrameHeader, Popup, PopupFrame, draw_backdrop, draw_frame_header, draw_keycap,
    draw_styled_label, frame_header_height, frame_title, styled_label_width,
};
use misty::{
    EventCx, Frame, Input, MeasureCx, Point, PointerButton, Rect, Rgba, Span, StyledText,
    TextColor, Theme, ThemeToken, Widget,
};

use crate::render::WhichKeyView;
use crate::window::App;
use crate::window::appearance::ui_theme;

// ========================================================================
// Constants
// ========================================================================

/// Target share of the window's width the dialog spans.
const DIALOG_WIDTH_SHARE: f32 = 0.72;

/// Maximum share of the window's height the dialog spans.
const DIALOG_HEIGHT_SHARE: f32 = 0.75;

/// Minimum and maximum dialog width, in cells, before clamping to the window.
const MIN_WIDTH_CELLS: f32 = 72.0;
const MAX_WIDTH_CELLS: f32 = 120.0;

/// Minimum margin kept between the dialog and the window's edges, in cells.
const WINDOW_MARGIN_CELLS: f32 = 2.0;

/// Horizontal and vertical padding inside the dialog's body, in cells.
const BODY_PAD_X_CELLS: f32 = 2.0;
const BODY_PAD_Y_CELLS: f32 = 0.75;

/// Height of one entry row as a multiple of the cell height.
const ROW_HEIGHT_RATIO: f32 = 1.6;

/// Horizontal padding inside an entry's hover highlight, in cells.
const ROW_PAD_X_CELLS: f32 = 0.5;

/// Horizontal gap between adjacent columns, in cells.
const COLUMN_GAP_CELLS: f32 = 3.0;

/// Minimum width of one column, in cells, so descriptions stay readable.
const MIN_COLUMN_CELLS: f32 = 32.0;

/// Maximum number of entry columns across the dialog.
const MAX_COLUMNS: usize = 3;

/// Minimum number of entry rows the dialog sizes its body for, so short
/// hint lists still present as a balanced dialog.
const MIN_BODY_ROWS: usize = 4;

/// Horizontal padding on each side of a keycap label, in cells, matching
/// misty's keycap chip.
const KEYCAP_PAD_CELLS: f32 = 0.5;

/// Horizontal gap between the keycap column and the entry description, in cells.
const KEY_GAP_CELLS: f32 = 1.5;

/// Share of a cell's height a checkbox mark takes.
const CHECK_MARK_SHARE: f32 = 0.75;

/// Horizontal gap between a checkbox mark and its label, in cells.
const CHECK_GAP_CELLS: f32 = 0.75;

/// Thickness of the horizontal divider above the footer, in logical pixels.
const FOOTER_DIVIDER_PX: f32 = 1.0;

/// Footer guidance shown at the bottom of the dialog.
const FOOTER_HINT: &str = "Click an entry or press its key  ·  Esc to dismiss";

/// Option prefixes indicating a checked or unchecked toggle entry.
const CHECKED_PREFIX: &str = "[x] ";
const UNCHECKED_PREFIX: &str = "[ ] ";

// ========================================================================
// Data Structures
// ========================================================================

/// Window-centered key-hint dialog state, tracking hover and hit regions
/// between frames.
#[derive(Clone, Debug, Default)]
pub(in crate::window) struct KeyHintDialog {
    /// Geometry of the dialog as last drawn, or `None` when hidden.
    drawn: Option<DrawnDialog>,
    /// Index of the entry currently under the pointer.
    hovered: Option<usize>,
    /// Whether the header's close button is under the pointer.
    hovered_close: bool,
}

/// Interactive hit regions recorded when the dialog was last drawn.
#[derive(Clone, Debug, PartialEq)]
struct DrawnDialog {
    /// Header close button bounds.
    close: Rect,
    /// Bounding box of each visible entry, by entry index.
    entries: Vec<Rect>,
    /// Outer dialog box bounds.
    rect: Rect,
}

/// One parsed entry ready to measure and draw.
#[derive(Clone, Debug, Eq, PartialEq)]
struct KeyHintEntry<'a> {
    /// Checkbox state for toggle options, or `None` for plain actions.
    checked: Option<bool>,
    /// Key stroke label shown in the keycap badge.
    key: &'a str,
    /// Action description with any checkbox prefix stripped.
    title: &'a str,
}

/// Multi-column grid dimensions for laying out entries in the dialog body.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct KeyHintGrid {
    /// Number of columns across the body.
    columns: usize,
    /// Number of entries omitted because the dialog reached its height cap.
    hidden: usize,
    /// Number of rows per column.
    rows: usize,
    /// Number of visible entries.
    shown: usize,
}

/// Outcome of offering a pointer event to the open key-hint dialog.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KeyHintResponse {
    /// The entry at this index was clicked.
    Activated(usize),
    /// The close button or dimmed backdrop was clicked.
    Closed,
    /// The dialog consumed the pointer event without closing or activating.
    Handled,
    /// The dialog was hidden or did not handle the event.
    Ignored,
}

// ========================================================================
// App: the key-hint dialog
// ========================================================================

impl App {
    /// Draw the key-hint dialog centered over the window, or clear it when none
    /// is active.
    pub(in crate::window) fn draw_which_key(&mut self, frame: &mut Frame) {
        let theme = ui_theme(self.renderer.as_ref());
        let Some(view) = &self.parts.drawn_which_key else {
            self.parts.which_key.reset();
            return;
        };
        let bounds = frame.bounds();
        self.parts.which_key.draw(frame, bounds, theme, view);
    }

    /// Offer pointer `input` to the open key-hint dialog; returns whether it
    /// consumed the event.
    pub(in crate::window) fn point_at_which_key(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        match self.parts.which_key.handle(input, cx) {
            KeyHintResponse::Activated(index) => {
                let key = self
                    .parts
                    .drawn_which_key
                    .as_ref()
                    .and_then(|view: &WhichKeyView| view.items.get(index))
                    .map(|(key, _)| key.clone());
                if let Some(key) = key {
                    self.click_which_key(&key);
                }
                self.dirty = true;
                true
            }
            KeyHintResponse::Closed => {
                self.dismiss_which_key_popup();
                self.dirty = true;
                true
            }
            KeyHintResponse::Handled => true,
            KeyHintResponse::Ignored => false,
        }
    }
}

// ========================================================================
// KeyHintDialog Implementations
// ========================================================================

impl KeyHintDialog {
    /// Clear recorded hit regions and hover state when the dialog hides.
    pub(in crate::window) fn reset(&mut self) {
        self.drawn = None;
        self.hovered = None;
        self.hovered_close = false;
    }

    /// Draw the dialog centered in `bounds` over a dimmed backdrop.
    pub(in crate::window) fn draw(
        &mut self,
        frame: &mut Frame,
        bounds: Rect,
        theme: &Theme,
        view: &WhichKeyView,
    ) {
        let entries: Vec<KeyHintEntry<'_>> = view
            .items
            .iter()
            .map(|(key, title)| parse_entry(key, title))
            .collect();
        let metrics = frame.cell_metrics();
        let scale_factor = frame.scale_factor();
        let inset = Popup::inset(&theme.shape, scale_factor);
        let border = theme.shape.border(scale_factor);

        let margin_x = (WINDOW_MARGIN_CELLS * metrics.width).round();
        let margin_y = (WINDOW_MARGIN_CELLS * metrics.height).round();
        let max_width = (bounds.width - 2.0 * margin_x).max(0.0);
        let target_width = (bounds.width * DIALOG_WIDTH_SHARE).clamp(
            MIN_WIDTH_CELLS * metrics.width,
            MAX_WIDTH_CELLS * metrics.width,
        );
        let width = target_width.min(max_width).round();

        let pad_x = (BODY_PAD_X_CELLS * metrics.width).round();
        let pad_y = (BODY_PAD_Y_CELLS * metrics.height).round();
        let content_width = (width - 2.0 * inset).max(0.0);
        let inner_width = (content_width - 2.0 * pad_x).max(0.0);

        // Every popup's header, as a picker's heading and a panel's.
        let header_height = frame_header_height(&MeasureCx::new(frame, theme));
        let footer_height = Popup::header_height(metrics);
        let row_height = (metrics.height * ROW_HEIGHT_RATIO).round();
        let col_gap = (COLUMN_GAP_CELLS * metrics.width).round();
        let min_col_width = (MIN_COLUMN_CELLS * metrics.width).round();

        let max_height =
            (bounds.height * DIALOG_HEIGHT_SHARE).min((bounds.height - 2.0 * margin_y).max(0.0));
        let body_max_height =
            (max_height - 2.0 * inset - header_height - footer_height - 2.0 * pad_y)
                .max(row_height);
        let max_rows = (body_max_height / row_height).floor().max(1.0) as usize;

        let grid =
            KeyHintGrid::compute(entries.len(), inner_width, min_col_width, col_gap, max_rows);
        let body_rows = grid.rows.max(MIN_BODY_ROWS).min(max_rows);
        let height =
            (header_height + footer_height + 2.0 * (inset + pad_y) + body_rows as f32 * row_height)
                .ceil()
                .min(max_height);

        let rect = Rect::new(
            (bounds.x + (bounds.width - width) / 2.0).round(),
            (bounds.y + (bounds.height - height) / 2.0).round(),
            width,
            height,
        );

        let key_col_width = entries
            .iter()
            .take(grid.shown)
            .map(|entry| keycap_width(frame, theme, entry.key))
            .fold(0.0_f32, f32::max);

        draw_backdrop(frame, bounds, theme);
        let popup = Popup::with_rect(rect);
        popup.draw(frame, theme);

        let parts = PopupFrame::default().parts(rect, &theme.shape, scale_factor, header_height);
        let title = frame_title(view.title.as_str(), theme);
        let mut header = FrameHeader::new(frame, theme, &title);
        header.close_lit = self.hovered_close;
        // In the overlay, as the box is: under it the header would not show.
        frame.overlay(|frame| draw_frame_header(frame, theme, &parts, &header));
        let close = parts.close.unwrap_or_default();

        let content = popup.content(&theme.shape, scale_factor);
        let body_left = content.x + pad_x;
        let body_top = rect.y + border + header_height + pad_y;
        let col_width = ((inner_width - (grid.columns.saturating_sub(1) as f32) * col_gap)
            / grid.columns as f32)
            .floor()
            .max(0.0);
        let row_pad_x = (ROW_PAD_X_CELLS * metrics.width).round();
        let key_gap = (KEY_GAP_CELLS * metrics.width).round();
        let check_size = (metrics.height * CHECK_MARK_SHARE).round();
        let check_gap = (CHECK_GAP_CELLS * metrics.width).round();

        let mut entry_rects = Vec::with_capacity(grid.shown);
        let hovered = self.hovered;

        frame.overlay(|frame| {
            for (index, entry) in entries.iter().take(grid.shown).enumerate() {
                let (column, row) = grid.position(index);
                let x = body_left + column as f32 * (col_width + col_gap);
                let y = body_top + row as f32 * row_height;
                let cell = Rect::new(x, y, col_width, row_height);
                entry_rects.push(cell);

                if hovered == Some(index) {
                    frame.draw_box(
                        theme.shape.highlight_band(cell, scale_factor),
                        &theme.shape.highlight(theme.hover, scale_factor),
                    );
                }

                let text_y = (y + (row_height - metrics.height) / 2.0).round();
                let key_x = x + row_pad_x;
                draw_keycap(frame, theme, entry.key, Point::new(key_x, text_y), cell);

                let mut title_x = key_x + key_col_width + key_gap;
                if let Some(checked) = entry.checked {
                    let mark_area = Rect::new(title_x, text_y, check_size, metrics.height);
                    let mut checkbox = Checkbox::new("").with_checked(checked);
                    checkbox.draw(frame, mark_area, theme);
                    title_x += check_size + check_gap;
                }

                let title_width = (cell.x + cell.width - row_pad_x - title_x).max(0.0);
                let title_clip = Rect::new(title_x, y, title_width, row_height);
                let title_text =
                    StyledText::plain(entry.title, ThemeToken::Foreground.into()).with_ellipsis();
                draw_styled_label(
                    frame,
                    theme,
                    &title_text,
                    Point::new(title_x, text_y),
                    title_clip,
                );
            }

            draw_footer(frame, rect, border, footer_height, grid.hidden, theme);
        });

        self.drawn = Some(DrawnDialog {
            close,
            entries: entry_rects,
            rect,
        });
    }

    /// Process pointer `input` against the drawn dialog.
    fn handle(&mut self, input: &Input, cx: &mut EventCx<'_>) -> KeyHintResponse {
        let Some(drawn) = &self.drawn else {
            return KeyHintResponse::Ignored;
        };
        match input {
            Input::PointerMoved(point) => {
                let hovered_close = drawn.close.contains(*point);
                let hovered = match hovered_close {
                    true => None,
                    false => drawn.entries.iter().position(|rect| rect.contains(*point)),
                };
                if hovered != self.hovered || hovered_close != self.hovered_close {
                    self.hovered = hovered;
                    self.hovered_close = hovered_close;
                    cx.request_redraw();
                }
                KeyHintResponse::Handled
            }
            Input::PointerLeft => {
                if self.hovered.is_some() || self.hovered_close {
                    self.hovered = None;
                    self.hovered_close = false;
                    cx.request_redraw();
                }
                KeyHintResponse::Ignored
            }
            Input::PointerButton(button)
                if button.pressed && button.button == PointerButton::Left =>
            {
                let point = button.position;
                if drawn.close.contains(point) {
                    KeyHintResponse::Closed
                } else if let Some(index) =
                    drawn.entries.iter().position(|rect| rect.contains(point))
                {
                    KeyHintResponse::Activated(index)
                } else if drawn.rect.contains(point) {
                    KeyHintResponse::Handled
                } else {
                    KeyHintResponse::Closed
                }
            }
            _ => KeyHintResponse::Ignored,
        }
    }
}

// ========================================================================
// KeyHintGrid Implementations
// ========================================================================

impl KeyHintGrid {
    /// Compute a balanced column/row grid for `count` entries inside
    /// `inner_width` and at most `max_rows` rows.
    fn compute(
        count: usize,
        inner_width: f32,
        min_col_width: f32,
        col_gap: f32,
        max_rows: usize,
    ) -> Self {
        let fitting = if min_col_width + col_gap > 0.0 {
            ((inner_width + col_gap) / (min_col_width + col_gap)).floor() as usize
        } else {
            1
        };
        let columns = fitting.clamp(1, MAX_COLUMNS).min(count.max(1));
        let rows = count.div_ceil(columns).max(1).min(max_rows.max(1));
        let shown = count.min(rows * columns);
        Self {
            columns,
            hidden: count.saturating_sub(shown),
            rows,
            shown,
        }
    }

    /// Column and row of entry `index`, filling each column top to bottom.
    fn position(&self, index: usize) -> (usize, usize) {
        (index / self.rows, index % self.rows)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Parse a `(key, title)` pair, extracting an optional `[x] ` or `[ ] ` toggle
/// prefix into a checkbox state.
fn parse_entry<'a>(key: &'a str, title: &'a str) -> KeyHintEntry<'a> {
    let (checked, title) = match (
        title.strip_prefix(CHECKED_PREFIX),
        title.strip_prefix(UNCHECKED_PREFIX),
    ) {
        (Some(rest), _) => (Some(true), rest),
        (None, Some(rest)) => (Some(false), rest),
        (None, None) => (None, title),
    };
    KeyHintEntry {
        checked,
        key,
        title,
    }
}

/// Width of a keycap chip drawn for `key`, in pixels.
fn keycap_width(frame: &Frame, theme: &Theme, key: &str) -> f32 {
    let metrics = frame.cell_metrics();
    let pad = (KEYCAP_PAD_CELLS * metrics.width).round();
    let label = StyledText::from(Span::new(key, TextColor::Token(ThemeToken::Foreground)).bold());
    (styled_label_width(frame, theme, &label) + 2.0 * pad).ceil()
}

/// Draw the footer strip at the bottom of the dialog with dismissal guidance
/// and an optional overflow note.
fn draw_footer(
    frame: &mut Frame,
    rect: Rect,
    border: f32,
    footer_height: f32,
    hidden: usize,
    theme: &Theme,
) {
    let metrics = frame.cell_metrics();
    let divider = (FOOTER_DIVIDER_PX * frame.scale_factor() as f32)
        .round()
        .max(1.0);
    let strip = Rect::new(
        rect.x + border,
        rect.y + rect.height - border - footer_height,
        (rect.width - 2.0 * border).max(0.0),
        footer_height,
    );
    let line = Rect::new(strip.x, strip.y, strip.width, divider);
    frame.fill_rect(line, Rgba::from(theme.border));

    let pad_x = (BODY_PAD_X_CELLS * metrics.width).round();
    let text_y = (strip.y + divider + (strip.height - divider - metrics.height) / 2.0).round();
    let muted = TextColor::Token(ThemeToken::Muted);

    let overflow_width = if hidden > 0 {
        let note = StyledText::plain(format!("+{hidden} more"), muted);
        let width = styled_label_width(frame, theme, &note).ceil();
        let note_x = (strip.x + strip.width - pad_x - width).max(strip.x + pad_x);
        let note_clip = Rect::new(note_x, strip.y, width, strip.height);
        draw_styled_label(frame, theme, &note, Point::new(note_x, text_y), note_clip);
        width + metrics.width
    } else {
        0.0
    };

    let hint_width = (strip.width - 2.0 * pad_x - overflow_width).max(0.0);
    let hint_clip = Rect::new(strip.x + pad_x, strip.y, hint_width, strip.height);
    let hint = StyledText::plain(FOOTER_HINT, muted).with_ellipsis();
    draw_styled_label(
        frame,
        theme,
        &hint,
        Point::new(strip.x + pad_x, text_y),
        hint_clip,
    );
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::ButtonInput;
    use misty::testing::{TestWindow, drawn_text};

    use super::*;

    fn sample_view(items: Vec<(&str, &str)>) -> WhichKeyView {
        WhichKeyView {
            anchor_rect: None,
            items: items
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            title: "Key hints: (g) was pressed, wait for the next key stroke…".to_string(),
        }
    }

    #[test]
    fn test_parse_entry_extracts_checkbox_prefix() {
        assert_eq!(
            parse_entry("w", "[x] Wrap lines"),
            KeyHintEntry {
                checked: Some(true),
                key: "w",
                title: "Wrap lines",
            }
        );
        assert_eq!(
            parse_entry("n", "[ ] Line numbers"),
            KeyHintEntry {
                checked: Some(false),
                key: "n",
                title: "Line numbers",
            }
        );
        assert_eq!(
            parse_entry("g", "Go to top"),
            KeyHintEntry {
                checked: None,
                key: "g",
                title: "Go to top",
            }
        );
    }

    #[test]
    fn test_grid_splits_entries_into_balanced_columns_and_caps_overflow() {
        let grid = KeyHintGrid::compute(7, 1000.0, 260.0, 24.0, 10);
        assert_eq!(grid.columns, 3);
        assert_eq!(grid.rows, 3);
        assert_eq!(grid.shown, 7);
        assert_eq!(grid.hidden, 0);
        assert_eq!(grid.position(2), (0, 2));
        assert_eq!(grid.position(3), (1, 0));
        assert_eq!(grid.position(6), (2, 0));

        let capped = KeyHintGrid::compute(10, 600.0, 260.0, 24.0, 3);
        assert_eq!(capped.columns, 2);
        assert_eq!(capped.rows, 3);
        assert_eq!(capped.shown, 6);
        assert_eq!(capped.hidden, 4);
    }

    #[test]
    fn test_dialog_centers_in_window_with_generous_size() {
        let mut dialog = KeyHintDialog::default();
        let view = sample_view(vec![("g", "Go to top of file"), ("w", "[x] Wrap lines")]);
        let window = TestWindow::new(1200, 800);
        let mut frame = window.frame();
        let bounds = frame.bounds();
        dialog.draw(&mut frame, bounds, &Theme::dark(), &view);

        let drawn = dialog.drawn.as_ref().expect("dialog drawn");
        let center_x = drawn.rect.x + drawn.rect.width / 2.0;
        let center_y = drawn.rect.y + drawn.rect.height / 2.0;
        assert!((center_x - 600.0).abs() <= 1.0, "centered x: {center_x}");
        assert!((center_y - 400.0).abs() <= 1.0, "centered y: {center_y}");
        assert!(
            drawn.rect.width >= bounds.width * 0.6,
            "dialog should be wide: {:?}",
            drawn.rect
        );
        assert_eq!(drawn.entries.len(), 2);
        for entry in &drawn.entries {
            assert!(drawn.rect.contains(Point::new(entry.x, entry.y)));
            assert!(drawn.rect.contains(Point::new(
                entry.x + entry.width - 1.0,
                entry.y + entry.height - 1.0,
            )));
        }

        let text = drawn_text(&frame).join("|");
        assert!(text.contains("Go to top of file"), "{text}");
        assert!(text.contains("Wrap lines"), "{text}");
        assert!(text.contains("Esc to dismiss"), "{text}");
    }

    #[test]
    fn test_pointer_activates_entry_and_closes_on_close_button_or_backdrop() {
        let mut dialog = KeyHintDialog::default();
        let view = sample_view(vec![("g", "Go to top"), ("d", "Go to definition")]);
        let mut window = TestWindow::new(1200, 800);
        let mut frame = window.frame();
        let bounds = frame.bounds();
        dialog.draw(&mut frame, bounds, &Theme::dark(), &view);
        let drawn = dialog.drawn.clone().expect("dialog drawn");

        let click = |dialog: &mut KeyHintDialog, window: &mut TestWindow, x: f32, y: f32| {
            let input =
                Input::PointerButton(ButtonInput::press(PointerButton::Left, Point::new(x, y)));
            window.send(&input, |input, cx| dialog.handle(input, cx))
        };

        let second = drawn.entries[1];
        assert_eq!(
            click(&mut dialog, &mut window, second.x + 2.0, second.y + 2.0),
            KeyHintResponse::Activated(1)
        );
        assert_eq!(
            click(
                &mut dialog,
                &mut window,
                drawn.close.x + 2.0,
                drawn.close.y + 2.0,
            ),
            KeyHintResponse::Closed
        );
        assert_eq!(
            click(&mut dialog, &mut window, 4.0, 4.0),
            KeyHintResponse::Closed
        );
        assert_eq!(
            click(
                &mut dialog,
                &mut window,
                drawn.rect.x + 4.0,
                drawn.rect.y + drawn.rect.height - 4.0,
            ),
            KeyHintResponse::Handled
        );
    }
}
