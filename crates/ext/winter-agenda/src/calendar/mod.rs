//! The calendar: the events kept in a Markdown file a year, shown a week
//! to a year at a time, and each day's agenda.

pub mod capture;
pub mod model;
pub mod store;
pub mod view;

pub use self::model::{AgendaItem, CalendarEvent};
pub use self::store::CalendarStore;
pub use self::view::CalendarView;
