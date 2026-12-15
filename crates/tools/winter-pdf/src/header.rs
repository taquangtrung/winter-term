//! The viewer's header: the path to the file, then the section being read,
//! which opens the outline, and the page, and at the right end the zoom and
//! the color inversion, each part a press away, the buttons bundled icons.
//!
//! The window draws it over the pane, as every tab's header, and tells a
//! press on a part back as the [`Button`] it is.

use winter_model::editor::{Header, HeaderPart, HeaderSegment, PathPart};
use winter_model::paint::IconKind;
use winter_model::view::ToolbarTone;

use super::Act;

// ========================================================================
// Constants
// ========================================================================

/// The codicons the buttons are drawn with, by their stems.
const OUTLINE_ICON: &str = "list-tree";
const ZOOM_OUT_ICON: &str = "zoom-out";
const ZOOM_IN_ICON: &str = "zoom-in";
const PREVIOUS_ICON: &str = "chevron-left";
const NEXT_ICON: &str = "chevron-right";
const INVERT_ICON: &str = "color-mode";

/// Every codicon the header names, for the window to check it bundles them.
pub const ICONS: [&str; 6] = [
    OUTLINE_ICON,
    ZOOM_OUT_ICON,
    ZOOM_IN_ICON,
    PREVIOUS_ICON,
    NEXT_ICON,
    INVERT_ICON,
];

/// What the outline button says when the reading spot is ahead of every
/// section, and when the document lists none.
const NO_SECTION: &str = "Outline";
const NO_OUTLINE: &str = "No outline";

/// How wide the outline's part always is, in text units, whatever section
/// it names: a longer title is cut short, and the tooltip has it whole. So
/// the path beside it holds still while the reading spot moves.
const OUTLINE_WIDTH: f32 = 18.0;

// ========================================================================
// Data Structures
// ========================================================================

/// A part of the header a press acts on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Button {
    /// Invert the pages' colors, or put them back.
    Invert,
    /// The page after the one being read.
    NextPage,
    /// Open or close the outline.
    Outline,
    /// Ask which page to go to.
    Page,
    /// The page before the one being read.
    PreviousPage,
    /// Open the zoom level's menu.
    Zoom,
    /// Zoom in a step.
    ZoomIn,
    /// Zoom out a step.
    ZoomOut,
}

/// What the header shows.
#[derive(Clone, Debug, PartialEq)]
pub struct State<'a> {
    /// Whether the document lists any sections.
    pub has_outline: bool,
    /// Whether the pages are drawn inverted.
    pub inverted: bool,
    /// Whether the outline is open under the header.
    pub outline_open: bool,
    /// The page being read, from one, and how many there are: none while
    /// the document is still opening.
    pub page: Option<(usize, usize)>,
    /// The section the reading spot is in.
    pub section: Option<&'a str>,
    /// The zoom, in percent of a pixel a point.
    pub zoom: u32,
}

// ========================================================================
// Button
// ========================================================================

impl Button {
    /// Every button, in the order of the actions a press comes back as.
    const ALL: [Button; 8] = [
        Button::Invert,
        Button::NextPage,
        Button::Outline,
        Button::Page,
        Button::PreviousPage,
        Button::Zoom,
        Button::ZoomIn,
        Button::ZoomOut,
    ];

    /// What a press on the button comes back as.
    pub fn id(self) -> u16 {
        Self::ALL
            .iter()
            .position(|button| *button == self)
            .unwrap_or(0) as u16
    }

    /// The button a press came back as.
    pub fn from_id(id: u16) -> Option<Self> {
        Self::ALL.get(id as usize).copied()
    }

    /// What the viewer's keys do in its place, for its tooltip to name the
    /// key; `None` for the zoom level, which opens its menu.
    pub(crate) fn act(self) -> Option<Act> {
        Some(match self {
            Self::Invert => Act::Invert,
            Self::NextPage => Act::Pages(1),
            Self::Outline => Act::Outline,
            Self::Page => Act::AskPage,
            Self::PreviousPage => Act::Pages(-1),
            Self::Zoom => return None,
            Self::ZoomIn => Act::Zoom(1),
            Self::ZoomOut => Act::Zoom(-1),
        })
    }

    /// Human-readable tooltip describing what the button does.
    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Invert => "Invert Colors",
            Self::NextPage => "Next Page",
            Self::Outline => "Table of Contents",
            Self::Page => "Go to Page",
            Self::PreviousPage => "Previous Page",
            Self::Zoom => "Zoom Level",
            Self::ZoomIn => "Zoom In",
            Self::ZoomOut => "Zoom Out",
        }
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// The header for `state` under `path`, each button's tooltip what
/// `tooltip` says of it.
pub fn header(state: &State, path: Vec<PathPart>, tooltip: impl Fn(Button) -> String) -> Header {
    let part = |button: Button, tone: ToolbarTone, text: String| {
        HeaderPart::button(text, tone, button.id(), tooltip(button))
    };
    let icon = |button: Button, tone: ToolbarTone, name: &'static str| {
        HeaderPart::icon_button(symbol(name), tone, button.id(), tooltip(button))
    };
    // Each segment is a group of its own: the outline, the pages, the zoom,
    // and the colors.
    let mut segments = vec![
        HeaderSegment::Path(path),
        HeaderSegment::Summary(vec![outline_part(state, &part)]),
    ];
    if let Some((page, pages)) = state.page {
        segments.push(HeaderSegment::Summary(vec![
            icon(Button::PreviousPage, ToolbarTone::Strong, PREVIOUS_ICON),
            part(
                Button::Page,
                ToolbarTone::Normal,
                format!("{page} / {pages}"),
            )
            .with_width(page_width(pages)),
            icon(Button::NextPage, ToolbarTone::Strong, NEXT_ICON),
        ]));
    }
    let invert_tone = match state.inverted {
        true => ToolbarTone::Accent,
        false => ToolbarTone::Strong,
    };
    segments.extend([
        HeaderSegment::Controls(vec![
            icon(Button::ZoomOut, ToolbarTone::Strong, ZOOM_OUT_ICON),
            part(
                Button::Zoom,
                ToolbarTone::Normal,
                format!("{}%", state.zoom),
            ),
            icon(Button::ZoomIn, ToolbarTone::Strong, ZOOM_IN_ICON),
        ]),
        HeaderSegment::Controls(vec![icon(Button::Invert, invert_tone, INVERT_ICON)]),
    ]);
    Header::new(segments)
}

/// The outline's part: the section being read, a press away, or a word
/// saying the document lists none.
fn outline_part(
    state: &State,
    part: &impl Fn(Button, ToolbarTone, String) -> HeaderPart,
) -> HeaderPart {
    if !state.has_outline {
        return HeaderPart::label(NO_OUTLINE, ToolbarTone::Dim).with_width(OUTLINE_WIDTH);
    }
    let title = state.section.unwrap_or(NO_SECTION).to_string();
    let tone = match state.outline_open {
        true => ToolbarTone::Accent,
        false => ToolbarTone::Strong,
    };
    part(Button::Outline, tone, title)
        .with_icon(symbol(OUTLINE_ICON))
        .with_width(OUTLINE_WIDTH)
}

/// The bundled codicon `name`.
fn symbol(name: &'static str) -> IconKind {
    IconKind::Symbol { name }
}

/// How wide the page's part always is, in text units, for a document of
/// `pages`: room for its widest, the last page of them, so the part keeps
/// its size from page 1 to the last.
fn page_width(pages: usize) -> f32 {
    format!("{pages} / {pages}").chars().count() as f32
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State<'static> {
        State {
            has_outline: true,
            inverted: false,
            outline_open: false,
            page: Some((3, 12)),
            section: Some("2.1 Ethereum Virtual Machine"),
            zoom: 125,
        }
    }

    /// The button the part saying `text`, or showing the icon `text`, is.
    fn button_of(header: &Header, text: &'static str) -> Option<Button> {
        header
            .trailing()
            .find(|part| part.text.contains(text) || part.icon == Some(symbol(text)))
            .and_then(|part| part.action)
            .and_then(Button::from_id)
    }

    #[test]
    fn test_each_button_comes_back_as_itself() {
        let header = header(&state(), Vec::new(), |button| button.tooltip().to_string());
        assert_eq!(button_of(&header, ZOOM_OUT_ICON), Some(Button::ZoomOut));
        assert_eq!(button_of(&header, "125%"), Some(Button::Zoom));
        assert_eq!(button_of(&header, ZOOM_IN_ICON), Some(Button::ZoomIn));
        assert_eq!(
            button_of(&header, PREVIOUS_ICON),
            Some(Button::PreviousPage)
        );
        assert_eq!(button_of(&header, "3 / 12"), Some(Button::Page));
        assert_eq!(button_of(&header, NEXT_ICON), Some(Button::NextPage));
        assert_eq!(button_of(&header, INVERT_ICON), Some(Button::Invert));
        assert_eq!(button_of(&header, "Ethereum"), Some(Button::Outline));
        for button in Button::ALL {
            assert_eq!(Button::from_id(button.id()), Some(button));
            assert!(button.id() <= HeaderPart::MAX_ACTION);
        }
    }

    #[test]
    fn test_the_zoom_and_the_colors_are_controls_at_the_end() {
        let header = header(&state(), Vec::new(), |button| button.tooltip().to_string());
        let controls: Vec<(Option<IconKind>, &str)> = header
            .controls()
            .map(|part| (part.icon.clone(), part.text.as_str()))
            .collect();
        assert_eq!(
            controls,
            [
                (Some(symbol(ZOOM_OUT_ICON)), ""),
                (None, "125%"),
                (Some(symbol(ZOOM_IN_ICON)), ""),
                (Some(symbol(INVERT_ICON)), ""),
            ]
        );
        for part in header.trailing().filter(|part| part.text.is_empty()) {
            assert!(part.tooltip.is_some(), "an icon alone is named");
        }
    }

    #[test]
    fn test_a_document_with_no_outline_has_no_outline_button() {
        let state = State {
            has_outline: false,
            section: None,
            ..state()
        };
        let header = header(&state, Vec::new(), |button| button.tooltip().to_string());
        let first = header.summary().next().expect("the outline's part");
        assert!(first.text.contains(NO_OUTLINE));
        assert_eq!(first.action, None);
    }

    #[test]
    fn test_the_outline_and_the_page_keep_their_width_whatever_they_say() {
        let width_of = |state: &State, text: &str| {
            let header = header(state, Vec::new(), |_| String::new());
            header
                .trailing()
                .find(|part| part.text.contains(text))
                .and_then(|part| part.width)
        };
        let short = State {
            section: Some("Intro"),
            page: Some((1, 120)),
            ..state()
        };
        let long = State {
            section: Some("A Much Longer Section Title Than The Header Shows"),
            page: Some((120, 120)),
            ..state()
        };
        assert_eq!(width_of(&short, "Intro"), Some(OUTLINE_WIDTH));
        assert_eq!(width_of(&long, "Longer"), Some(OUTLINE_WIDTH));
        assert_eq!(width_of(&short, "1 / 120"), width_of(&long, "120 / 120"));
        let no_outline = State {
            has_outline: false,
            ..short
        };
        assert_eq!(width_of(&no_outline, NO_OUTLINE), Some(OUTLINE_WIDTH));
    }
}
