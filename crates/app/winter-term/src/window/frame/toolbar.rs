//! The pane toolbars and headers, drawn by misty in the UI font:
//! a band matching the pane background with a subtle hairline below it,
//! rounded hover pills on clickable items, column names aligned over their
//! columns, and hit spans kept for pointer interaction and tooltips.

use misty::grid::CellColor;
use misty::view::{Overlay as Layer, canvas, overlay};
use misty::widgets::{draw_styled_label, styled_label_width};
use misty::{
    BoxStyle, ControlSize, Element, Frame, IconSet, MeasureCx, Point, Rect, Rgba, Span, StyledText,
    Svg, TextColor, TextSize, Theme, ThemeToken,
};
use winter_model::editor::HEADER_TITLE_SCALE;

use crate::icons;
use crate::render::{ColumnAlign, ToolbarItem, ToolbarTone, ToolbarView};
use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// How much of the background the band's bottom hairline mixes in, so it
/// separates quietly without reading as another full-contrast divider.
const BORDER_FADE_SHARE: f32 = 0.72;

/// What screen readers call the toolbars' layer.
const TOOLBARS_NAME: &str = "Toolbars";

/// Characters kept when shortening a dot-prefixed ancestor segment (e.g.
/// `.cargo` -> `.c`).
const DOT_SHORT_CHARS: usize = 2;

/// Horizontal padding at the band's two ends, in logical pixels.
const EDGE_PAD: f32 = 10.0;

/// What a shortened item ends with.
const ELLIPSIS: char = '…';

/// The hairline under the band, in logical pixels.
const HAIRLINE: f32 = 1.0;

/// The logical pixels under a big header's title, above its hairline.
const TITLE_BOTTOM_PAD: f32 = 6.0;

/// Horizontal gap between an item's icon and its label, in logical pixels.
const ICON_GAP: f32 = 4.0;

/// Icon side length as a share of the UI font's cell height.
const ICON_HEIGHT_SHARE: f32 = 0.85;

/// Horizontal gap between adjacent items, in logical pixels: room enough
/// that two buttons' hover pills never touch.
const ITEM_GAP: f32 = 8.0;

/// Horizontal room on each side of the divider between two groups of right
/// items, in logical pixels: wider than [`ITEM_GAP`], so a group reads as one.
const GROUP_GAP: f32 = 12.0;

/// Minimum room kept for left items before right items encroach, in logical
/// pixels.
const MIN_LEFT_WIDTH: f32 = 40.0;

/// Corner radius of a clickable item's hover pill, in logical pixels.
const PILL_RADIUS: f32 = 4.0;

/// Mix share of `theme.background` into `theme.muted` for non-button dim
/// separators (chevrons, vertical rules) so they sit quietly between items.
const SEPARATOR_FADE_SHARE: f32 = 0.45;

/// Prefix of bundled monochrome symbol icons, tinted to the text color.
const SYMBOL_PREFIX: &str = "symbols/";

// ========================================================================
// Data Structures
// ========================================================================

/// Where a toolbar's buttons were drawn: whose bar, its band's top and
/// bottom, and each button's left and right edges with what it is told back
/// as.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) struct ToolbarHits {
    /// The band's top and bottom edges.
    band: (f32, f32),
    /// Each button's left and right edges, and what it is told back as.
    buttons: Vec<(f32, f32, u16)>,
    /// Whose bar it is.
    owner: u64,
}

/// Scaled pixel geometry for laying out one toolbar band.
#[derive(Clone, Copy, Debug)]
struct BandMetrics {
    edge_pad: f32,
    gap: f32,
    group_gap: f32,
    hairline_h: f32,
    icon_gap: f32,
    icon_size: f32,
    icon_top: f32,
    label_space: f32,
    min_left: f32,
    pill_h: f32,
    pill_h_pad: f32,
    pill_radius: f32,
    pill_top: f32,
    text_top: f32,
}

// ========================================================================
// App: the toolbars misty draws
// ========================================================================

impl App {
    /// Load the icons the toolbars the last frame worked out show, before
    /// the tree draws them.
    pub(in crate::window) fn sync_toolbar_icons(&mut self) {
        load_toolbar_icons(
            &mut self.parts.toolbar_icons,
            &self.parts.last_frame.toolbars,
        );
    }

    /// The toolbars the last frame worked out, as a layer of the window's
    /// tree; the window hands them the pointer.
    pub(in crate::window) fn toolbars_layer(&self) -> Option<Layer<'_, App>> {
        if self.parts.last_frame.toolbars.is_empty() {
            self.parts.last_frame.toolbar_hits.borrow_mut().clear();
            return None;
        }
        let bars = canvas(|frame, _, theme| self.draw_toolbars(frame, theme)).name(TOOLBARS_NAME);
        Some(overlay(Element::from(bars)))
    }

    /// Draw the toolbars over `frame`, keeping where their buttons went.
    fn draw_toolbars(&self, frame: &mut Frame, theme: &Theme) {
        let hovered = self.input.pointer.hovered_toolbar_button;
        let icons = &self.parts.toolbar_icons;
        let hits = self
            .parts
            .last_frame
            .toolbars
            .iter()
            .map(|bar| draw_toolbar(frame, bar, theme, icons, hovered))
            .collect();
        *self.parts.last_frame.toolbar_hits.borrow_mut() = hits;
    }

    /// Where button `button` of `owner`'s bar was last drawn, for its
    /// tooltip to hang under.
    pub(in crate::window) fn toolbar_button_rect(&self, owner: u64, button: u16) -> Option<Rect> {
        let all = self.parts.last_frame.toolbar_hits.borrow();
        let hits = all.iter().find(|hits| hits.owner == owner)?;
        let (left, right, _) = hits.buttons.iter().find(|(_, _, id)| *id == button)?;
        let (top, bottom) = hits.band;
        Some(Rect::new(*left, top, right - left, bottom - top))
    }

    /// The toolbar button at `(x, y)` as the bars were last drawn: whose bar
    /// it is, and what the button is told back as.
    pub(in crate::window) fn toolbar_button_at(&self, x: f32, y: f32) -> Option<(u64, u16)> {
        self.parts
            .last_frame
            .toolbar_hits
            .borrow()
            .iter()
            .filter(|hits| y >= hits.band.0 && y < hits.band.1)
            .find_map(|hits| {
                hits.buttons
                    .iter()
                    .find(|(left, right, _)| x >= *left && x < *right)
                    .map(|(_, _, button)| (hits.owner, *button))
            })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Draw `bar` in `frame`: a pane-matching band with a subtle hairline under
/// it, the right items against its right edge, the column names over their
/// columns, and the left items from its left edge in what room is left, a
/// shrinking item cut short to fit. Returns where its buttons landed.
fn draw_toolbar(
    frame: &mut Frame,
    bar: &ToolbarView,
    theme: &Theme,
    icons: &IconSet,
    hovered: Option<(u64, u16)>,
) -> ToolbarHits {
    let (x, y, width, height) = bar.rect;
    let band = Rect::new(x, y, width, height);
    // A big header is the thin bar with its title's row under it: the
    // bar's items lay out in the top part as a thin header's do.
    let title_h = match bar.title {
        Some(_) => title_height(&MeasureCx::new(frame, theme)).min(height),
        None => 0.0,
    };
    let metrics = band_metrics(frame, theme, y, height - title_h);

    fill(frame, band, Rgba::from(theme.background), 0.0);
    let hairline = theme.border.mix(theme.background, BORDER_FADE_SHARE);
    if width > metrics.edge_pad * 2.0 {
        fill(
            frame,
            Rect::new(
                x + metrics.edge_pad,
                y + height - metrics.hairline_h,
                width - metrics.edge_pad * 2.0,
                metrics.hairline_h,
            ),
            Rgba::from(hairline),
            0.0,
        );
    }

    let mut buttons = Vec::new();
    let mut draw_item = |frame: &mut Frame, item: &ToolbarItem, text: &str, at: f32, clip: Rect| {
        let is_hovered = item
            .button
            .is_some_and(|button| hovered == Some((bar.owner, button)));
        let room = fixed_room(item, &metrics);
        let text = match room {
            Some(room) => fitted(frame, theme, item, text, room),
            None => text.to_string(),
        };
        let text = text.as_str();
        let styled = item_styled(item, text, is_hovered, theme);
        let text_w = room.unwrap_or_else(|| styled_label_width(frame, theme, &styled));
        let icon_name = item_icon_name(item, icons);
        let icon_advance = icon_advance(icon_name.is_some(), text, &metrics);
        let h_pad = match item.button.is_some() {
            true => metrics.pill_h_pad,
            false => 0.0,
        };
        let slot_w = (icon_advance + text_w + 2.0 * h_pad).ceil();
        let pill = Rect::new(x + at, metrics.pill_top, slot_w, metrics.pill_h);
        if is_hovered {
            frame.clipped(clip, |frame| {
                frame.draw_look(pill, &pill_look(theme, metrics.pill_radius, frame));
            });
        }
        if let Some(name) = icon_name {
            let icon_rect = Rect::new(
                x + at + h_pad,
                metrics.icon_top,
                metrics.icon_size,
                metrics.icon_size,
            );
            frame.clipped(clip, |frame| {
                let tint = item_color(item, is_hovered, theme).resolve(theme);
                frame.draw_named_icon(icons, &name, icon_rect, tint);
            });
        }
        draw_styled_label(
            frame,
            theme,
            &styled,
            Point::new(x + at + h_pad + icon_advance, metrics.text_top),
            clip,
        );
        if let Some(button) = item.button {
            let hit_right = (x + at + slot_w).min(clip.x + clip.width);
            if hit_right > x + at {
                buttons.push((x + at, hit_right, button));
            }
        }
        slot_w
    };

    // The right items first: they stay whole, and the left ones fit into
    // what they leave.
    // A group after the first stands past a divider, with a wider gap each
    // side of it than between two items.
    let group_extra = 2.0 * metrics.group_gap + metrics.hairline_h - metrics.gap;
    let right_total: f32 = bar
        .right
        .iter()
        .map(|item| slot_width(frame, theme, icons, item, &item.text, &metrics))
        .sum::<f32>()
        + metrics.gap * bar.right.len().saturating_sub(1) as f32
        + group_extra * bar.right_groups.len() as f32;
    let right_edge_pad = match bar.right.last().is_some_and(|item| item.button.is_some()) {
        true => (metrics.edge_pad - metrics.pill_h_pad).max(metrics.gap),
        false => metrics.edge_pad,
    };
    let right_start =
        (width - right_edge_pad - right_total).max(metrics.edge_pad + metrics.min_left);
    let mut at = right_start;
    for (index, item) in bar.right.iter().enumerate() {
        if bar.right_groups.contains(&index) {
            let divider = Rect::new(
                x + at - metrics.gap + metrics.group_gap,
                metrics.icon_top,
                metrics.hairline_h,
                metrics.icon_size,
            );
            fill(frame, divider, Rgba::from(theme.border), 0.0);
            at += group_extra;
        }
        at += draw_item(frame, item, &item.text, at, band) + metrics.gap;
    }

    // The column names over their columns, as near their edge as the band
    // lets them, which the left items then stop short of. A name a press
    // sorts by lights under the pointer as the bar's buttons do.
    let mut left_end = right_start;
    let mut column_buttons = Vec::new();
    for column in &bar.columns {
        let is_hovered = column
            .button
            .is_some_and(|button| hovered == Some((bar.owner, button)));
        let tone = match is_hovered {
            true => ThemeToken::Foreground,
            false => ThemeToken::Muted,
        };
        let styled = StyledText::plain(column.text.as_str(), TextColor::Token(tone));
        let name_w = styled_label_width(frame, theme, &styled);
        let start = match column.align {
            ColumnAlign::Left => column.left - x,
            ColumnAlign::Right => column.right - x - name_w,
        };
        let start = start.clamp(
            metrics.edge_pad,
            (width - metrics.edge_pad - name_w).max(metrics.edge_pad),
        );
        if let Some(button) = column.button {
            let pill = Rect::new(
                x + start - metrics.pill_h_pad,
                metrics.pill_top,
                (name_w + 2.0 * metrics.pill_h_pad).ceil(),
                metrics.pill_h,
            );
            if is_hovered {
                frame.draw_look(pill, &pill_look(theme, metrics.pill_radius, frame));
            }
            column_buttons.push((pill.x, pill.x + pill.width, button));
        }
        draw_styled_label(
            frame,
            theme,
            &styled,
            Point::new(x + start, metrics.text_top),
            band,
        );
        left_end = left_end.min(start);
    }

    // Align the first path part's text with `edge_pad` even when its hover pill
    // pads to the left of the text.
    let left_start = match bar.left.first().is_some_and(|item| item.button.is_some()) {
        true => (metrics.edge_pad - metrics.pill_h_pad).max(metrics.gap),
        false => metrics.edge_pad,
    };
    let room = (left_end - metrics.gap - left_start).max(0.0);
    let gaps = metrics.gap * bar.left.len().saturating_sub(1) as f32;
    let texts = fit_left_texts(&bar.left, room, gaps, |item, text| {
        slot_width(frame, theme, icons, item, text, &metrics)
    });

    let left_clip_right = x + (left_end - metrics.gap).max(left_start);
    let mut at = left_start;
    for (item, text) in bar.left.iter().zip(&texts) {
        let remaining = left_clip_right - (x + at);
        if remaining <= 0.0 {
            break;
        }
        let clip = Rect::new(x + at, y, remaining, height);
        at += draw_item(frame, item, text, at, clip) + metrics.gap;
    }

    if let Some(title) = &bar.title {
        let styled = StyledText::from(
            Span::new(title.as_str(), TextColor::Token(ThemeToken::Foreground))
                .bold()
                .size(TextSize::Scale(HEADER_TITLE_SCALE)),
        );
        let top = y + height - title_h - metrics.hairline_h;
        draw_styled_label(
            frame,
            theme,
            &styled,
            Point::new(x + metrics.edge_pad, top),
            Rect::new(x, top, width - metrics.edge_pad, title_h),
        );
    }

    buttons.extend(column_buttons);
    ToolbarHits {
        band: (y, y + height),
        buttons,
        owner: bar.owner,
    }
}

/// Shorten shrinking items left-to-right until their widths plus `gaps` fit in
/// `room`. Leading shrinking items collapse to their short form; the last
/// shrinking item truncates with an ellipsis.
fn fit_left_texts(
    items: &[ToolbarItem],
    room: f32,
    gaps: f32,
    measure: impl Fn(&ToolbarItem, &str) -> f32,
) -> Vec<String> {
    let total = |texts: &[String]| {
        items
            .iter()
            .zip(texts)
            .map(|(item, text)| measure(item, text))
            .sum::<f32>()
    };
    let last_shrinking = items.iter().rposition(|item| item.shrinks);
    let mut texts: Vec<String> = items.iter().map(|item| item.text.clone()).collect();

    for (index, item) in items.iter().enumerate() {
        if !item.shrinks || total(&texts) + gaps <= room {
            continue;
        }
        if Some(index) != last_shrinking {
            texts[index] = short_part(&item.text);
            continue;
        }
        let chars: Vec<char> = item.text.chars().collect();
        let mut kept = chars.len();
        while kept > 0 && total(&texts) + gaps > room {
            kept -= 1;
            let head: String = chars[..kept].iter().collect();
            texts[index] = format!("{}{ELLIPSIS}", head.trim_end());
        }
    }
    texts
}

/// Short form of an ancestor segment: its first character, or two characters
/// when dot-prefixed so hidden folders stay distinguishable.
fn short_part(text: &str) -> String {
    let keep = match text.starts_with('.') {
        true => DOT_SHORT_CHARS,
        false => 1,
    };
    text.chars().take(keep).collect()
}

/// How tall a pane's header is in `cx`: a bar of misty's compact controls
/// and the hairline under it, so its pills stand as misty's own header's do.
pub(in crate::window) fn header_height(cx: &MeasureCx) -> f32 {
    cx.bar_height(ControlSize::Compact) + scale_px(HAIRLINE, cx.scale_factor as f32).max(1.0)
}

/// How much taller than [`header_height`] a big header is: its title's
/// large line, and room under it.
pub(in crate::window) fn title_height(cx: &MeasureCx) -> f32 {
    (cx.label_line * HEADER_TITLE_SCALE).ceil() + scale_px(TITLE_BOTTOM_PAD, cx.scale_factor as f32)
}

/// Scaled layout measurements for a toolbar band at `(y, height)` in
/// `theme`: its pills misty's compact controls, centered in what the
/// hairline leaves.
fn band_metrics(frame: &Frame, theme: &Theme, y: f32, height: f32) -> BandMetrics {
    let cx = MeasureCx::new(frame, theme);
    let scale = frame.scale_factor() as f32;
    let hairline_h = scale_px(HAIRLINE, scale).max(1.0);
    let inner_h = (height - hairline_h).max(0.0);
    let text_h = cx.label_line;
    let icon_size = (text_h * ICON_HEIGHT_SHARE).round().max(1.0);
    let pill_h = cx.control_height(ControlSize::Compact).min(inner_h);
    BandMetrics {
        edge_pad: scale_px(EDGE_PAD, scale),
        gap: scale_px(ITEM_GAP, scale),
        group_gap: scale_px(GROUP_GAP, scale),
        hairline_h,
        icon_gap: scale_px(ICON_GAP, scale),
        icon_size,
        icon_top: y + ((inner_h - icon_size) / 2.0).round(),
        label_space: cx.label_space,
        min_left: scale_px(MIN_LEFT_WIDTH, scale),
        pill_h,
        pill_h_pad: cx.px(cx.spacing.compact.across),
        pill_radius: scale_px(PILL_RADIUS, scale),
        pill_top: y + ((inner_h - pill_h) / 2.0).round(),
        text_top: y + ((inner_h - text_h) / 2.0).round(),
    }
}

/// Ensure every icon referenced by `bars` is loaded into `icons`.
fn load_toolbar_icons(icons: &mut IconSet, bars: &[ToolbarView]) {
    for item in bars
        .iter()
        .flat_map(|bar| bar.left.iter().chain(&bar.right))
    {
        let Some(kind) = item.icon.as_ref() else {
            continue;
        };
        let Some(name) = icons::name_for(kind) else {
            continue;
        };
        if icons.get(&name).is_some() {
            continue;
        }
        let Some(svg) = icons::named_svg(&name).and_then(|bytes| Svg::parse(&bytes).ok()) else {
            continue;
        };
        match name.starts_with(SYMBOL_PREFIX) {
            true => icons.insert(name, svg),
            false => icons.insert_colored(name, svg),
        }
    }
}

/// Bundled icon name for `item`, when it has one loaded in `icons`.
fn item_icon_name(item: &ToolbarItem, icons: &IconSet) -> Option<String> {
    let kind = item.icon.as_ref()?;
    icons::name_for(kind).filter(|name| icons.get(name).is_some())
}

/// The color `item` is drawn in, its icon and its words: dim buttons lifted
/// to foreground when `hovered`, and non-button dim separators softened.
fn item_color(item: &ToolbarItem, hovered: bool, theme: &Theme) -> TextColor {
    match (item.button.is_some(), item.tone, hovered) {
        (false, ToolbarTone::Dim, _) => TextColor::Palette(CellColor::Rgb(
            theme.muted.mix(theme.background, SEPARATOR_FADE_SHARE),
        )),
        (true, ToolbarTone::Dim, true) => TextColor::Token(ThemeToken::Foreground),
        (_, tone, _) => color(tone),
    }
}

/// How far an item's words start after its start: past its icon, when it
/// has one, and the gap after it, when words follow.
fn icon_advance(has_icon: bool, text: &str, metrics: &BandMetrics) -> f32 {
    match (has_icon, text.is_empty()) {
        (false, _) => 0.0,
        (true, true) => metrics.icon_size,
        (true, false) => metrics.icon_size + metrics.icon_gap,
    }
}

/// Styled label for `item` showing `text`, in [`item_color`].
fn item_styled(item: &ToolbarItem, text: &str, hovered: bool, theme: &Theme) -> StyledText {
    let span = Span::new(text.to_owned(), item_color(item, hovered, theme));
    let span = match item.tone == ToolbarTone::Strong {
        true => span.bold(),
        false => span,
    };
    StyledText::from(span)
}

/// Measured pixel width of `item` showing `text`, including any icon and
/// pill padding for clickable buttons.
fn slot_width(
    frame: &Frame,
    theme: &Theme,
    icons: &IconSet,
    item: &ToolbarItem,
    text: &str,
    metrics: &BandMetrics,
) -> f32 {
    let text_w = fixed_room(item, metrics).unwrap_or_else(|| {
        styled_label_width(frame, theme, &item_styled(item, text, false, theme))
    });
    let icon_advance = icon_advance(item_icon_name(item, icons).is_some(), text, metrics);
    let h_pad = match item.button.is_some() {
        true => metrics.pill_h_pad,
        false => 0.0,
    };
    (icon_advance + text_w + 2.0 * h_pad).ceil()
}

/// The room an item of a fixed width holds its text in, in pixels; `None`
/// for one as wide as what it says.
fn fixed_room(item: &ToolbarItem, metrics: &BandMetrics) -> Option<f32> {
    item.width.map(|units| (units * metrics.label_space).ceil())
}

/// `text` as an item of a fixed width shows it in `room` pixels: whole when
/// it fits, else cut short and ended with an ellipsis.
fn fitted(frame: &Frame, theme: &Theme, item: &ToolbarItem, text: &str, room: f32) -> String {
    let width =
        |text: &str| styled_label_width(frame, theme, &item_styled(item, text, false, theme));
    if width(text) <= room {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    (0..chars.len())
        .rev()
        .map(|kept| {
            let head: String = chars[..kept].iter().collect();
            format!("{}{ELLIPSIS}", head.trim_end())
        })
        .find(|cut| width(cut) <= room)
        .unwrap_or_else(|| ELLIPSIS.to_string())
}

/// The color an item of `tone` is drawn in.
fn color(tone: ToolbarTone) -> TextColor {
    match tone {
        ToolbarTone::Accent => TextColor::Token(ThemeToken::Accent),
        ToolbarTone::Danger => TextColor::Token(ThemeToken::Danger),
        ToolbarTone::Dim => TextColor::Token(ThemeToken::Muted),
        ToolbarTone::Normal | ToolbarTone::Strong => TextColor::Token(ThemeToken::Foreground),
        ToolbarTone::Warning => TextColor::Token(ThemeToken::Warning),
    }
}

/// `rect` filled with `color` and rounded by `corner_radius`.
/// The look of a toolbar's pill under the pointer: a quiet part, lit, in
/// the pill's round corners.
fn pill_look(theme: &Theme, corner_radius: f32, frame: &Frame) -> misty::Look {
    let lit = misty::Interaction {
        hover: 1.0,
        ..misty::Interaction::default()
    };
    misty::Look {
        corner_radius,
        ..theme.look(misty::Role::Quiet, lit, frame.scale_factor())
    }
}

fn fill(frame: &mut Frame, rect: Rect, color: Rgba, corner_radius: f32) {
    let style = BoxStyle {
        border: None,
        corner_radius,
        fill: color,
        shadow: None,
    };
    frame.draw_box(rect, &style);
}

/// Scale a logical pixel measurement to surface pixels, rounded to whole
/// pixels for crisp edges.
fn scale_px(logical: f32, scale: f32) -> f32 {
    (logical * scale).round()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_item_styled_lifts_hovered_dim_button_and_softens_separator() {
        let theme = Theme::dark();
        let ancestor = ToolbarItem {
            button: Some(0x8000),
            icon: None,
            shrinks: true,
            text: "src".to_string(),
            tone: ToolbarTone::Dim,
            width: None,
        };
        let separator = ToolbarItem {
            button: None,
            icon: None,
            shrinks: false,
            text: "›".to_string(),
            tone: ToolbarTone::Dim,
            width: None,
        };

        let at_rest = item_styled(&ancestor, "src", false, &theme);
        assert_eq!(
            at_rest.spans()[0].color,
            TextColor::Token(ThemeToken::Muted)
        );

        let hovered = item_styled(&ancestor, "src", true, &theme);
        assert_eq!(
            hovered.spans()[0].color,
            TextColor::Token(ThemeToken::Foreground)
        );

        let sep = item_styled(&separator, "›", false, &theme);
        assert_eq!(
            sep.spans()[0].color,
            TextColor::Palette(CellColor::Rgb(
                theme.muted.mix(theme.background, SEPARATOR_FADE_SHARE)
            ))
        );
    }

    fn part(text: &str) -> ToolbarItem {
        ToolbarItem {
            button: Some(0x8000),
            icon: None,
            shrinks: true,
            text: text.to_string(),
            tone: ToolbarTone::Dim,
            width: None,
        }
    }

    fn sep() -> ToolbarItem {
        ToolbarItem {
            button: None,
            icon: None,
            shrinks: false,
            text: "›".to_string(),
            tone: ToolbarTone::Dim,
            width: None,
        }
    }

    fn char_width(_item: &ToolbarItem, text: &str) -> f32 {
        text.chars().count() as f32
    }

    #[test]
    fn test_fit_left_texts_shortens_ancestors_to_initials_and_keeps_dot_prefix() {
        let items = vec![part("home"), sep(), part(".cargo"), sep(), part("bands.rs")];
        // Full width is 4 + 1 + 6 + 1 + 8 = 20; room 15 fits `h › .c › bands.rs` (13).
        let fitted = fit_left_texts(&items, 15.0, 0.0, char_width);
        assert_eq!(fitted, ["h", "›", ".c", "›", "bands.rs"]);
    }

    #[test]
    fn test_fit_left_texts_truncates_last_segment_with_ellipsis_when_still_tight() {
        let items = vec![part("home"), sep(), part("bands.rs")];
        // Shortened ancestor gives `h › bands.rs` (10); room 7 truncates the last segment.
        let fitted = fit_left_texts(&items, 7.0, 0.0, char_width);
        assert_eq!(fitted, ["h", "›", "band…"]);
    }

    #[test]
    fn test_fit_left_texts_truncates_single_shrinking_item_with_ellipsis() {
        let items = vec![part("Introduction")];
        let fitted = fit_left_texts(&items, 6.0, 0.0, char_width);
        assert_eq!(fitted, ["Intro…"]);
    }
}
