//! The date picker an extension asks for ([`winter_ext_api::Host::open_date_picker`]):
//! misty's month calendar over the window, modal as the gallery is. A day
//! chosen goes back as the extension picker's choice, the day as its
//! action (`2026-12-08`), and none chosen on purpose as an empty action;
//! put away, its link goes with it, so the extension hears it closed as a
//! picker's is.

use misty::Element;
use misty::view::{Overlay as Layer, custom, overlay};
use misty::widgets::{CalendarDate, DatePicker, DatePickerResponse};
use winter_ext_api::PickerId;

use crate::window::App;
use crate::window::input::overlay::Overlay;
use crate::window::picker::sources::{ExtensionChoice, PickerLink};

// ========================================================================
// Data Structures
// ========================================================================

/// An extension's date picker while it shows: what the window's view tree
/// makes the calendar from, which keeps it while it shows.
pub(in crate::window) struct DateOverlay {
    /// The day it opens on, if the extension gave one.
    chosen: Option<CalendarDate>,
    /// What it was asked through, held so it is not closed while it shows.
    _link: PickerLink,
    /// The extension picker it answers for.
    picker: PickerId,
    /// What it asks.
    title: String,
    /// Today, which it marks.
    today: CalendarDate,
}

// ========================================================================
// DateOverlay
// ========================================================================

impl DateOverlay {
    /// The date picker `picker`, titled `title`, on `initial` (`2026-12-08`)
    /// or else today, holding `link` while it shows.
    pub(in crate::window) fn new(
        picker: PickerId,
        title: &str,
        initial: Option<&str>,
        link: PickerLink,
    ) -> Self {
        Self {
            chosen: initial.and_then(CalendarDate::parse),
            _link: link,
            picker,
            title: title.to_string(),
            today: today(),
        }
    }

    /// The calendar as a modal layer of the window's view tree: a day
    /// chosen or cleared answers the extension, and Esc puts it away.
    pub(in crate::window) fn layer(&self) -> Layer<'_, App> {
        let calendar = custom(|| DatePicker::new(&self.title, self.today, self.chosen))
            .name(&self.title)
            .on_response(
                |_, response| match response {
                    DatePickerResponse::Chosen(day) => Some(Some(day.to_string())),
                    DatePickerResponse::Cleared => Some(Some(String::new())),
                    DatePickerResponse::Closed => Some(None),
                    // Handled or ignored; misty may add more.
                    _ => None,
                },
                |app: &mut App, answer| app.answer_date_picker(answer),
            );
        overlay(Element::from(calendar)).modal()
    }
}

// ========================================================================
// App: date picker
// ========================================================================

impl App {
    /// Put the open date picker away and send the extension that asked
    /// `answer`: the day chosen (`2026-12-08`), an empty one when it was
    /// cleared on purpose; nothing when it was put away, whose link going
    /// tells the extension it closed.
    fn answer_date_picker(&mut self, answer: Option<String>) {
        let Some(Overlay::DatePicker(open)) = &self.parts.overlay else {
            return;
        };
        let picker = open.picker;
        self.dismiss_overlay();
        self.dirty = true;
        let Some(action) = answer else {
            return;
        };
        let focused = self.layout().focused();
        let choice = ExtensionChoice {
            action,
            picker,
            row: 0,
        };
        self.tell_extension_choice(choice, focused);
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Today, by the local clock.
fn today() -> CalendarDate {
    let now = winter_date::DateTime::now_local().date();
    let (month, day) = (now.month() as u8, now.day() as u8);
    CalendarDate::new(now.year(), month, day).unwrap_or(CalendarDate {
        day: 1,
        month: 1,
        year: now.year(),
    })
}
