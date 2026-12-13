//! The viewer's header: the path to the file, then the section being read,
//! which opens the outline, and the page, and at the right end the zoom and
//! the color inversion, each part a press away.
//!
//! The window draws it over the pane, as every tab's header, and tells a
//! press on a part back as the [`Button`] it is.

use winter_model::editor::{Header, HeaderPart, HeaderSegment, PathPart};
use winter_model::view::ToolbarTone;

use super::Act;

// ========================================================================
// Constants
// ========================================================================

/// The marks the buttons are drawn with: plain text, so any font has them.
const OUTLINE_MARK: &str = "≡";
const OPEN_MARK: &str = "▾";
const ZOOM_OUT_MARK: &str = "−";
const ZOOM_IN_MARK: &str = "+";
const PREVIOUS_MARK: &str = "‹";
const NEXT_MARK: &str = "›";
const INVERT_MARK: &str = "◐";

/// What the outline button says when the reading spot is ahead of every
/// section, and when the document lists none.
const NO_SECTION: &str = "Outline";
const NO_OUTLINE: &str = "No outline";

/// The most characters of a section's title the header shows; the rest is
/// cut, and the tooltip has it whole.
const SECTION_CHARS: usize = 40;

/// What stands for the cut end of a section's title.
const CUT_MARK: char = '…';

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
    /// Ask for a zoom.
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
    /// key; `None` for the zoom level, which only shows.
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
    let mut summary = vec![outline_part(state, &part)];
    if let Some((page, pages)) = state.page {
        summary.extend([
            part(
                Button::PreviousPage,
                ToolbarTone::Strong,
                PREVIOUS_MARK.to_string(),
            ),
            part(
                Button::Page,
                ToolbarTone::Normal,
                format!("{page} / {pages}"),
            ),
            part(Button::NextPage, ToolbarTone::Strong, NEXT_MARK.to_string()),
        ]);
    }
    let invert_tone = match state.inverted {
        true => ToolbarTone::Accent,
        false => ToolbarTone::Strong,
    };
    let controls = vec![
        part(
            Button::ZoomOut,
            ToolbarTone::Strong,
            ZOOM_OUT_MARK.to_string(),
        ),
        part(
            Button::Zoom,
            ToolbarTone::Normal,
            format!("{}%", state.zoom),
        ),
        part(
            Button::ZoomIn,
            ToolbarTone::Strong,
            ZOOM_IN_MARK.to_string(),
        ),
        part(Button::Invert, invert_tone, INVERT_MARK.to_string()),
    ];
    Header::new(vec![
        HeaderSegment::Path(path),
        HeaderSegment::Summary(summary),
        HeaderSegment::Controls(controls),
    ])
}

/// The outline's part: the section being read, a press away, or a word
/// saying the document lists none.
fn outline_part(
    state: &State,
    part: &impl Fn(Button, ToolbarTone, String) -> HeaderPart,
) -> HeaderPart {
    if !state.has_outline {
        return HeaderPart::label(NO_OUTLINE, ToolbarTone::Dim);
    }
    let title = cut(state.section.unwrap_or(NO_SECTION));
    let tone = match state.outline_open {
        true => ToolbarTone::Accent,
        false => ToolbarTone::Strong,
    };
    part(
        Button::Outline,
        tone,
        format!("{OUTLINE_MARK} {title} {OPEN_MARK}"),
    )
}

/// `title` cut to [`SECTION_CHARS`], its cut end marked.
fn cut(title: &str) -> String {
    match title.chars().count() > SECTION_CHARS {
        true => {
            let kept: String = title.chars().take(SECTION_CHARS - 1).collect();
            format!("{}{CUT_MARK}", kept.trim_end())
        }
        false => title.to_string(),
    }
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

    /// The button the part saying `text` is.
    fn button_of(header: &Header, text: &str) -> Option<Button> {
        header
            .trailing()
            .find(|part| part.text.contains(text))
            .and_then(|part| part.action)
            .and_then(Button::from_id)
    }

    #[test]
    fn test_each_button_comes_back_as_itself() {
        let header = header(&state(), Vec::new(), |button| button.tooltip().to_string());
        assert_eq!(button_of(&header, "−"), Some(Button::ZoomOut));
        assert_eq!(button_of(&header, "125%"), Some(Button::Zoom));
        assert_eq!(button_of(&header, "+"), Some(Button::ZoomIn));
        assert_eq!(button_of(&header, "‹"), Some(Button::PreviousPage));
        assert_eq!(button_of(&header, "3 / 12"), Some(Button::Page));
        assert_eq!(button_of(&header, "›"), Some(Button::NextPage));
        assert_eq!(button_of(&header, "◐"), Some(Button::Invert));
        assert_eq!(button_of(&header, "Ethereum"), Some(Button::Outline));
        for button in Button::ALL {
            assert_eq!(Button::from_id(button.id()), Some(button));
            assert!(button.id() <= HeaderPart::MAX_ACTION);
        }
    }

    #[test]
    fn test_the_zoom_and_the_colors_are_controls_at_the_end() {
        let header = header(&state(), Vec::new(), |button| button.tooltip().to_string());
        let controls: Vec<&str> = header.controls().map(|part| part.text.as_str()).collect();
        assert_eq!(controls, ["−", "125%", "+", "◐"]);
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
    fn test_a_long_section_is_cut_and_marked() {
        let long = "A".repeat(SECTION_CHARS + 5);
        let shown = cut(&long);
        assert_eq!(shown.chars().count(), SECTION_CHARS);
        assert!(shown.ends_with(CUT_MARK));
        assert_eq!(cut("Short"), "Short");
    }
}
