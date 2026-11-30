//! Shared card-based UI building blocks for sidebar views with small item
//! counts (Sessions): rounded cards, the section titles above them, and
//! compact icon action buttons.

use misty::view::{Corners, Extent, Press, Space, column, row, section_header, text};
use misty::{Element, IconSet, ThemeToken};

use winter_model::paint::IconKind;

use super::{PanelView, RowIcon, art_name, icon_view};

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

/// Vertical padding around a section title, in logical pixels; across, it
/// lines up with the text inside the cards under it.
const SECTION_PAD_Y_PX: f32 = 2.0;

/// Gap above a section title that follows another section, in logical
/// pixels, on top of the group's own padding.
const SECTION_TOP_GAP_PX: f32 = 12.0;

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

/// A section's title above its cards: in the foreground at full size on
/// the panel's own background, so it reads as a label over the group and
/// not as one more card, with space instead of a rule above a later one.
pub(super) fn section_bar<'a, S: PanelView>(label: &'a str, separated: bool) -> Element<'a, S> {
    let header = section_header(label)
        .background(None)
        .title_color(ThemeToken::Foreground)
        .uppercase(false)
        .scale(1.0)
        .padding_px(LIST_PAD_PX.0 + CARD_PAD_PX.0, SECTION_PAD_Y_PX);
    let mut parts: Vec<Element<'a, S>> = Vec::new();
    if separated {
        parts.push(column(Vec::new()).height(Extent::Px(SECTION_TOP_GAP_PX)));
    }
    parts.push(Element::from(header));
    column(parts)
        .gap(Space::Px(0.0))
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
            .border(ThemeToken::SelectedBorder)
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
