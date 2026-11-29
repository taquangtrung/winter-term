//! The path at the left of each Agenda view's header, `Agenda > Calendar`:
//! its first part lists the three views to go to instead, each an action
//! every view declares, with no key of its own.

use winter_ext_api::{HeaderPlace, Host, PathStep, ViewKey};

// ========================================================================
// Constants
// ========================================================================

/// The views' names among the extension's, and what their tabs are called.
pub const CALENDAR_VIEW: &str = "calendar";
pub const CALENDAR_TITLE: &str = "Calendar";
pub const GTD_VIEW: &str = "gtd";
pub const GTD_TITLE: &str = "GTD Tasks";
pub const TODAY_VIEW: &str = "today";
pub const TODAY_TITLE: &str = "Today";

/// What the path's first part is called: the group the views are in.
const AGENDA: &str = "Agenda";

/// Each view, in the order the path lists them: its name, its title, and
/// the action going to it.
const PLACES: [(&str, &str, &str); 3] = [
    (CALENDAR_VIEW, CALENDAR_TITLE, "go_calendar"),
    (GTD_VIEW, GTD_TITLE, "go_gtd"),
    (TODAY_VIEW, TODAY_TITLE, "go_today"),
];

// ========================================================================
// Functions
// ========================================================================

/// The actions going to each view, which every view declares.
pub fn keys() -> Vec<ViewKey> {
    PLACES
        .iter()
        .map(|(_, title, action)| ViewKey::new(action, &format!("Go to {title}"), &[]))
        .collect()
}

/// The path of the view named `current`: `Agenda`, listing every view, then
/// the view's title.
pub fn path(current: &str) -> Vec<PathStep> {
    let places = PLACES
        .iter()
        .map(|(view, title, action)| HeaderPlace::new(*title, *action, *view == current))
        .collect();
    let title = PLACES
        .iter()
        .find(|(view, _, _)| *view == current)
        .map_or(current, |(_, title, _)| title);
    vec![PathStep::listing(AGENDA, places), PathStep::new(title)]
}

/// Open the view `action` goes to; whether it named one.
pub fn go(host: &mut dyn Host, action: &str) -> bool {
    let place = PLACES.iter().find(|(_, _, going)| *going == action);
    if let Some((view, _, _)) = place {
        host.open_view(view);
    }
    place.is_some()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_ext_api::testing::Recorder;

    use super::*;

    #[test]
    fn test_the_path_lists_every_view_and_marks_the_one_shown() {
        let path = path(GTD_VIEW);
        assert_eq!(path[1].name, GTD_TITLE);
        let current: Vec<&str> = path[0]
            .places
            .iter()
            .filter(|place| place.current)
            .map(|place| place.name.as_str())
            .collect();
        assert_eq!(current, [GTD_TITLE]);
        assert_eq!(path[0].places.len(), keys().len(), "each place declared");
    }

    #[test]
    fn test_a_place_s_action_opens_its_view() {
        let mut host = Recorder::default();
        assert!(go(&mut host, "go_today"));
        assert!(!go(&mut host, "today"), "not a place");
        assert_eq!(host.views, [TODAY_VIEW]);
    }
}
