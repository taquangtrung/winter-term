//! The header the Preferences pages share, Settings and Keyboard Shortcuts:
//! the path to the page, either part listing both pages to go to, how many
//! rows the page shows, and the page's own controls at the right end.

use winter_model::editor::{
    EditorOutcome, Header, HeaderPart, HeaderPlace, HeaderSegment, PathPart,
};
use winter_model::view::ToolbarTone;

// ========================================================================
// Constants
// ========================================================================

/// The path's first part, naming the pages together.
const PREFERENCES: &str = "Preferences";

/// What each Preferences page's path calls it.
pub(super) const SETTINGS: &str = "Settings";
pub(super) const KEYBOARD_SHORTCUTS: &str = "Keyboard Shortcuts";

/// Each Preferences page, in the path's list, and the command showing it.
const PAGES: [(&str, &str); 2] = [
    (SETTINGS, "open_settings"),
    (KEYBOARD_SHORTCUTS, "keyboard_shortcuts"),
];

/// The first action a page in the path's list is told back as, past every
/// control of the page's own.
const PLACE_ACTION_BASE: u16 = 0x1000;

// ========================================================================
// Functions
// ========================================================================

/// The header of the Preferences page called `shown`: the path to it,
/// either part listing both pages, `count` as its summary, and `controls`
/// at the right end.
pub(super) fn header(shown: &str, count: String, controls: Vec<HeaderPart>) -> Header {
    let places: Vec<HeaderPlace> = PAGES
        .iter()
        .zip(PLACE_ACTION_BASE..)
        .map(|((name, _), action)| HeaderPlace {
            action,
            current: *name == shown,
            name: (*name).to_string(),
        })
        .collect();
    Header::new(vec![
        HeaderSegment::Path(vec![
            PathPart::listing(PREFERENCES, places.clone()),
            PathPart::listing(shown, places),
        ]),
        HeaderSegment::Summary(vec![HeaderPart::label(count, ToolbarTone::Dim)]),
        HeaderSegment::Controls(controls),
    ])
}

/// How many of `total` rows called `noun` a filter keeps, `found`, as a
/// header's summary says it: all of them by their number, else so many of
/// them.
pub(super) fn count(found: usize, total: usize, noun: &str) -> String {
    match found == total {
        true => format!("{total} {noun}"),
        false => format!("{found} of {total}"),
    }
}

/// What a choice of `action` in the path's list asks of the window, on the
/// page called `shown`: the other page in this one's place. `None` for the
/// page shown, or an action that is no page.
pub(super) fn place_outcome(shown: &str, action: u16) -> Option<EditorOutcome> {
    let at = usize::from(action.checked_sub(PLACE_ACTION_BASE)?);
    let (name, command) = PAGES.get(at)?;
    (*name != shown).then(|| EditorOutcome::RunActionInPlace((*command).to_string()))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_either_path_part_lists_both_pages_with_the_one_shown_marked() {
        let header = header(KEYBOARD_SHORTCUTS, count(842, 842, "commands"), Vec::new());
        let names: Vec<&str> = header
            .path()
            .iter()
            .map(|part| part.name.as_str())
            .collect();
        assert_eq!(names, [PREFERENCES, KEYBOARD_SHORTCUTS]);
        for part in header.path() {
            let marked: Vec<(&str, bool)> = part
                .places
                .iter()
                .map(|place| (place.name.as_str(), place.current))
                .collect();
            assert_eq!(marked, [(SETTINGS, false), (KEYBOARD_SHORTCUTS, true)]);
        }
        let summary: Vec<&str> = header.summary().map(|part| part.text.as_str()).collect();
        assert_eq!(summary, ["842 commands"]);
    }

    #[test]
    fn test_choosing_the_other_page_shows_it_in_place_and_the_page_shown_does_nothing() {
        let header = header(SETTINGS, count(1, 1, "settings"), Vec::new());
        let places = &header.path()[0].places;
        assert_eq!(
            place_outcome(SETTINGS, places[1].action),
            Some(EditorOutcome::RunActionInPlace("keyboard_shortcuts".into()))
        );
        assert_eq!(place_outcome(SETTINGS, places[0].action), None, "shown");
        assert_eq!(place_outcome(SETTINGS, 0), None, "a control's action");
    }

    #[test]
    fn test_the_count_says_how_many_the_filter_keeps_only_while_it_keeps_fewer() {
        assert_eq!(count(94, 94, "settings"), "94 settings");
        assert_eq!(count(12, 94, "settings"), "12 of 94");
    }
}
