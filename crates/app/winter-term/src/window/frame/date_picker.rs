//! The date picker an extension asks for ([`winter_ext_api::Host::open_date_picker`]):
//! misty's month calendar over the window, modal as the gallery is. A day
//! chosen goes back as the extension picker's choice, the day as its
//! action (`2026-12-08`), and none chosen on purpose as an empty action;
//! put away, its link goes with it, so the extension hears it closed as a
//! picker's is.

use chrono::{Datelike, Local};
use misty::widgets::{CalendarDate, DatePicker, DatePickerResponse};
use misty::{EventCx, Frame, Input, Widget};
use winter_ext_api::PickerId;

use crate::window::App;
use crate::window::appearance::ui_theme;
use crate::window::input::overlay::Overlay;
use crate::window::picker::sources::{ExtensionChoice, PickerLink};

// ========================================================================
// Data Structures
// ========================================================================

/// An extension's date picker while it shows.
pub(in crate::window) struct DateOverlay {
    /// What it was asked through, held so it is not closed while it shows.
    _link: PickerLink,
    /// The extension picker it answers for.
    picker: PickerId,
    /// The calendar.
    widget: DatePicker,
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
        let chosen = initial.and_then(CalendarDate::parse);
        Self {
            _link: link,
            picker,
            widget: DatePicker::new(title, today(), chosen),
        }
    }
}

// ========================================================================
// App: date picker
// ========================================================================

impl App {
    /// Draw the open date picker over the whole of `frame`.
    pub(in crate::window) fn draw_date_picker(&mut self, frame: &mut Frame) {
        let theme = ui_theme(self.renderer.as_ref()).clone();
        if let Some(Overlay::DatePicker(open)) = &mut self.parts.overlay {
            let bounds = frame.bounds();
            open.widget.draw(frame, bounds, &theme);
        }
    }

    /// Hand `input` to the open date picker, which takes every input while
    /// it is up, and send its answer to the extension that asked; whether
    /// one was open.
    pub(in crate::window) fn offer_to_date_picker(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        let Some(Overlay::DatePicker(open)) = &mut self.parts.overlay else {
            return false;
        };
        let picker = open.picker;
        let action = match open.widget.handle(input, cx) {
            DatePickerResponse::Chosen(day) => Some(day.to_string()),
            DatePickerResponse::Cleared => Some(String::new()),
            DatePickerResponse::Closed => {
                self.dismiss_overlay();
                return true;
            }
            DatePickerResponse::Handled | DatePickerResponse::Ignored => None,
        };
        self.dirty = true;
        if let Some(action) = action {
            self.dismiss_overlay();
            let focused = self.layout().focused();
            let choice = ExtensionChoice {
                action,
                picker,
                row: 0,
            };
            self.tell_extension_choice(choice, focused);
        }
        true
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Today, by the local clock.
fn today() -> CalendarDate {
    let now = Local::now().date_naive();
    let (month, day) = (now.month() as u8, now.day() as u8);
    CalendarDate::new(now.year(), month, day).unwrap_or(CalendarDate {
        day: 1,
        month: 1,
        year: now.year(),
    })
}
