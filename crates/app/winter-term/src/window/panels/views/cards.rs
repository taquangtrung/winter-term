//! Shared card-based UI building blocks for sidebar views with small item
//! counts (Sessions): rounded cards, section headers with count badges, and
//! compact icon action buttons.

use misty::layout::{Align, Justify};
use misty::view::{Corners, Extent, Press, Space, column, row, section_header, text};
use misty::{Element, IconSet, ThemeToken};

use winter_model::paint::IconKind;

use super::{
    CLOSED_MARK, FOLD_TIP, ICON_PX, OPEN_MARK, PanelView, RowIcon, UNFOLD_TIP, art_name, icon_view,
    section_band,
};

// ========================================================================
// Constants
// ========================================================================

/// Horizontal and vertical padding inside an icon action button, in logical
/// pixels.
const ACTION_PAD_PX: (f32, f32) = (5.0, 3.0);

/// Horizontal and vertical padding inside a card, in logical pixels.
const CARD_PAD_PX: (f32, f32) = (10.0, 8.0);

/// Vertical gap between elements stacked inside a card, in logical pixels.
const CARD_ROW_GAP_PX: f32 = 4.0;

/// Padding around an empty-state placeholder, in logical pixels.
const EMPTY_PAD_PX: (f32, f32) = (12.0, 16.0);

/// Horizontal gap between elements on a card's header or detail line.
const INLINE_GAP_PX: f32 = 6.0;

/// Vertical gap between cards and sections in a card list, in logical pixels.
const LIST_GAP_PX: f32 = 8.0;

/// Outer padding around a scrolling card list, in logical pixels.
const LIST_PAD_PX: (f32, f32) = (8.0, 8.0);

// ========================================================================
// Functions
// ========================================================================

/// A full-bleed scrolling vertical container for card-based sidebar views.
pub(super) fn card_list<'a, S: PanelView>(sections: Vec<Element<'a, S>>) -> Element<'a, S> {
    column(sections).gap(Space::Px(0.0)).scroll()
}

/// A padded vertical group of cards beneath an edge-to-edge section header.
pub(super) fn card_group<'a, S: PanelView>(cards: Vec<Element<'a, S>>) -> Element<'a, S> {
    column(cards)
        .gap(Space::Px(LIST_GAP_PX))
        .padding_px(LIST_PAD_PX.0, LIST_PAD_PX.1)
}

/// An empty-state message with a leading icon.
pub(super) fn empty_state<'a, S: PanelView>(
    icons: &'a IconSet,
    icon_name: &'static str,
    message: &'a str,
) -> Element<'a, S> {
    let mut parts: Vec<Element<'a, S>> = Vec::new();
    if let Some(art) = art_name(icons, &IconKind::Symbol { name: icon_name }) {
        parts.push(
            icon_view(icons, art, ThemeToken::Muted, message).id(format!("empty/{icon_name}")),
        );
    }
    parts.push(Element::from(text(message).muted()));
    row(parts)
        .gap(Space::Px(INLINE_GAP_PX))
        .padding_px(EMPTY_PAD_PX.0, EMPTY_PAD_PX.1)
}

/// A full-width section header band with an uppercase label and count pill.
pub(super) fn section_bar<'a, S: PanelView>(
    label: &'a str,
    count: usize,
    separated: bool,
) -> Element<'a, S> {
    section_band(
        section_header(label),
        Some(count.to_string().into()),
        separated,
        separated,
    )
    .id(format!("section/{label}"))
}

/// A rounded card container with selection highlight, hover feedback, and
/// scroll-into-view tracking.
pub(super) fn card_shell<'a, S: PanelView>(
    id: String,
    selected: bool,
    tooltip: Option<&'a str>,
    lines: Vec<Element<'a, S>>,
    on_press: impl Fn(&mut S, Press) + 'static,
) -> Element<'a, S> {
    let mut card = column(lines)
        .gap(Space::Px(CARD_ROW_GAP_PX))
        .padding_px(CARD_PAD_PX.0, CARD_PAD_PX.1)
        .corners(Corners::Box)
        .on_pointer_press(on_press)
        .id(id);
    card = match selected {
        true => card
            .background(ThemeToken::SelectedRow)
            .border(ThemeToken::Accent)
            .keep_in_view(),
        false => card
            .background(ThemeToken::Surface)
            .border(ThemeToken::Border)
            .hover_border(ThemeToken::Accent),
    };
    match tooltip {
        Some(tip) => card.tooltip(tip),
        None => card,
    }
}

/// A leading icon for a card title or detail row, if its artwork is loaded.
pub(super) fn leading_icon<'a, S: PanelView>(
    icons: &'a IconSet,
    icon: &'a RowIcon,
) -> Option<Element<'a, S>> {
    let art = art_name(icons, &icon.kind)?;
    Some(icon_view(icons, art, icon.color, &icon.name))
}

/// A compact fold chevron button for expanding or collapsing a card's details.
fn card_fold_button<'a, S: PanelView>(
    open: bool,
    on_press: impl Fn(&mut S, Press) + 'static,
) -> Element<'a, S> {
    let (glyph, tip) = match open {
        true => (OPEN_MARK, FOLD_TIP),
        false => (CLOSED_MARK, UNFOLD_TIP),
    };
    row([Element::from(text(glyph).muted())])
        .justify(Justify::Center)
        .width(Extent::Px(ICON_PX))
        .corners(Corners::Control)
        .hover_background(ThemeToken::Hover)
        .hover_border(ThemeToken::Border)
        .tooltip(tip)
        .on_pointer_press(on_press)
}

/// A muted subtitle paired with a trailing fold toggle, aligned under the
/// header's trailing mark.
pub(super) fn subtitle_row<'a, S: PanelView>(
    subtitle: Option<&'a str>,
    open: bool,
    on_press: impl Fn(&mut S, Press) + 'static,
) -> Element<'a, S> {
    let label = match subtitle {
        Some(path) => Element::from(text(path).muted()).grow(1.0),
        None => Element::from(text("")).grow(1.0),
    };
    row([label, card_fold_button(open, on_press)])
        .gap(inline_gap())
        .align(Align::Center)
}

/// A compact icon button for an inline card action, with a key-hint tooltip.
pub(super) fn action_button<'a, S: PanelView>(
    icons: &'a IconSet,
    icon_name: &'static str,
    tooltip: &'static str,
    color: ThemeToken,
    on_press: impl Fn(&mut S, Press) + 'static,
) -> Option<Element<'a, S>> {
    let art = art_name(icons, &IconKind::Symbol { name: icon_name })?;
    let icon = icon_view(icons, art, color, tooltip);
    Some(
        row([icon])
            .width(Extent::Auto)
            .padding_px(ACTION_PAD_PX.0, ACTION_PAD_PX.1)
            .corners(Corners::Control)
            .hover_background(ThemeToken::Hover)
            .hover_border(ThemeToken::Border)
            .tooltip(tooltip)
            .on_pointer_press(on_press),
    )
}

/// A muted metadata line inside an expanded card, led by a symbol icon.
pub(super) fn detail_line<'a, S: PanelView>(
    icons: &'a IconSet,
    icon_name: &'static str,
    icon_label: &'static str,
    value: &'a str,
    tooltip: &'static str,
) -> Element<'a, S> {
    let mut parts: Vec<Element<'a, S>> = Vec::new();
    if let Some(art) = art_name(icons, &IconKind::Symbol { name: icon_name }) {
        parts.push(icon_view(icons, art, ThemeToken::Muted, icon_label));
    }
    parts.push(Element::from(text(value).muted()).grow(1.0));
    row(parts).gap(Space::Px(INLINE_GAP_PX)).tooltip(tooltip)
}

/// Inline gap for card header lines.
pub(super) fn inline_gap() -> Space {
    Space::Px(INLINE_GAP_PX)
}
