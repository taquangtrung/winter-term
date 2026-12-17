//! The calendar view: a span of days around the selected one, from a week
//! to a year, and the selected day's agenda under it. Its header says the
//! span, with the steps back and on, the way back to today, and the spans
//! to choose from.

use std::collections::BTreeMap;
use std::fmt::Write;

use winter_date::Date;
use winter_ext_api::{HeaderItem, Host, Line, Styled, Tone, View, ViewHeader, ViewKey};

use super::model::{AgendaItem, CalendarEvent};
use super::store::CalendarStore;

// ========================================================================
// Constants
// ========================================================================

/// The calendar page's own look, in the theme's colors Winter hands it.
/// The page is the pane's height whatever the span, never scrolling: the
/// footer keeps its height, and the span's grid shares the rest evenly, every day of a week or a month the same size and every
/// month of several the same size. What a day or the footer lists past its
/// room is cut off, said by a count.
const STYLE: &str = "<style>
body { box-sizing: border-box; height: 100vh; overflow: hidden; display: flex;
  flex-direction: column; gap: 10px; }
.days { flex: 1 1 0; min-height: 0; display: grid; gap: 4px;
  grid-template-columns: repeat(7, minmax(0, 1fr)); }
.wd { color: var(--muted); font-size: 0.8em; padding: 0 8px; }
.day { box-sizing: border-box; min-height: 0; overflow: hidden; display: flex;
  flex-direction: column; gap: 3px; padding: 5px 6px; border-radius: 8px;
  border: 1px solid transparent; background: var(--tint); }
.day.other { background: transparent; color: var(--muted); }
.day.selected { border-color: var(--accent); }
.num { flex: none; align-self: flex-start; min-width: 22px; height: 22px; line-height: 22px;
  border-radius: 11px; text-align: center; font-size: 0.9em; font-weight: 600; }
.today .num { color: var(--bg); background: var(--accent); }
.ev { flex: none; font-size: 0.8em; line-height: 1.35; padding: 1px 6px; border-radius: 4px;
  border-left: 2px solid var(--info); background: var(--bg); white-space: nowrap;
  overflow: hidden; }
.ev .at { color: var(--muted); }
.more { flex: none; font-size: 0.75em; color: var(--muted); padding-left: 6px; }
.months { flex: 1 1 0; min-height: 0; display: grid; gap: 10px; }
.mini { min-height: 0; overflow: hidden; display: flex; flex-direction: column; padding: 8px;
  border-radius: 8px; background: var(--tint); }
.mini .name { flex: none; font-weight: 600; margin: 0 0 4px 4px; }
.mini .grid { flex: 1 1 0; min-height: 0; display: grid; gap: 1px; font-size: 0.85em;
  grid-template-columns: repeat(7, minmax(0, 1fr)); }
.mini .wd { padding: 0; text-align: center; }
.d { display: flex; align-items: center; justify-content: center; min-height: 0;
  border-radius: 6px; border: 1px solid transparent; }
.d.other { visibility: hidden; }
.d.busy { color: var(--info); font-weight: 600; }
.d.today { color: var(--bg); background: var(--accent); }
.d.selected { border-color: var(--accent); }
.foot { flex: none; box-sizing: border-box; height: 9.5em; overflow: hidden; padding-top: 8px;
  border-top: 1px solid var(--border); }
.foot .date { display: flex; align-items: baseline; gap: 10px; margin-bottom: 4px; }
.foot .date b { font-weight: 600; }
.foot .count { color: var(--muted); font-size: 0.9em; }
.items { display: grid; grid-auto-flow: column; grid-template-rows: repeat(4, auto);
  grid-auto-columns: minmax(0, 1fr); column-gap: 24px; }
.item { padding: 2px 0; white-space: nowrap; overflow: hidden; }
.when { display: inline-block; min-width: 104px; color: var(--muted); }
.task.done { color: var(--muted); text-decoration: line-through; }
.prio { color: var(--warning); }
.note { margin-left: 10px; color: var(--muted); }
.none { color: var(--muted); }
</style>";

/// The days of a week, as the grids head their columns.
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// The weekdays as a small month heads its columns.
const WEEKDAY_LETTERS: [&str; 7] = ["M", "T", "W", "T", "F", "S", "S"];

/// The weeks a month grid shows, enough for any month.
const MONTH_WEEKS: i64 = 6;

/// The days of a week.
const WEEK_DAYS: i64 = 7;

/// The agenda items the footer has room for, four to a column, two
/// columns, before it says how many more.
const FOOTER_ITEMS: usize = 8;

/// The spans the page can show, in the order its buttons list them.
/// The keys that go back to today, and step back and on a span.
const TODAY_KEY: &str = "t";
const PREVIOUS_KEY: &str = "H";

/// What stands between the header's steps and its spans.
const GROUP_SEPARATOR: &str = "\u{2502}";
const NEXT_KEY: &str = "L";

const SPANS: [Span; 6] = [
    Span::Week,
    Span::Weeks2,
    Span::Month,
    Span::Months3,
    Span::Months6,
    Span::Year,
];

// ========================================================================
// Data Structures
// ========================================================================

pub struct CalendarView {
    selected_date: Date,
    span: Span,
    store: CalendarStore,
}

/// How much of the calendar the page shows around the selected day.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Span {
    /// The selected day's month, as a grid of its weeks.
    Month,
    /// The quarter the selected day falls in, as three small months.
    Months3,
    /// The half of the year the selected day falls in, as six small months.
    Months6,
    /// The selected day's week, Monday to Sunday.
    Week,
    /// The selected day's week and the next.
    Weeks2,
    /// The selected day's year, as twelve small months.
    Year,
}

/// How far a span reaches, which is also how far a step to the next one
/// moves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Reach {
    /// Months, counted from the first of the one that starts the span.
    Months(u32),
    /// Weeks, from the Monday of the selected day's.
    Weeks(i64),
}

// ========================================================================
// Span
// ========================================================================

impl Span {
    /// The action that shows this span, as a key and its button run it.
    fn action(self) -> &'static str {
        match self {
            Self::Month => "span_month",
            Self::Months3 => "span_3_months",
            Self::Months6 => "span_6_months",
            Self::Week => "span_week",
            Self::Weeks2 => "span_2_weeks",
            Self::Year => "span_year",
        }
    }

    /// The key that shows it, as its tooltip names it.
    fn key(self) -> &'static str {
        match self {
            Self::Month => "m",
            Self::Months3 => "3",
            Self::Months6 => "6",
            Self::Week => "w",
            Self::Weeks2 => "2",
            Self::Year => "y",
        }
    }

    /// The span `action` shows, if it names one.
    fn of_action(action: &str) -> Option<Self> {
        SPANS.into_iter().find(|span| span.action() == action)
    }

    /// What its button says.
    fn label(self) -> &'static str {
        match self {
            Self::Month => "Month",
            Self::Months3 => "3 Months",
            Self::Months6 => "6 Months",
            Self::Week => "Week",
            Self::Weeks2 => "2 Weeks",
            Self::Year => "Year",
        }
    }

    /// How far it reaches.
    fn reach(self) -> Reach {
        match self {
            Self::Week => Reach::Weeks(1),
            Self::Weeks2 => Reach::Weeks(2),
            Self::Month => Reach::Months(1),
            Self::Months3 => Reach::Months(3),
            Self::Months6 => Reach::Months(6),
            Self::Year => Reach::Months(12),
        }
    }

    /// The events a day of its grid lists before saying how many more.
    fn day_events(self) -> usize {
        match self {
            Self::Week => 12,
            Self::Weeks2 => 6,
            Self::Month | Self::Months3 | Self::Months6 | Self::Year => 2,
        }
    }

    /// The small months across and down, for a span of several.
    fn layout(self) -> (usize, usize) {
        match self {
            Self::Months3 => (3, 1),
            Self::Months6 => (3, 2),
            Self::Year => (4, 3),
            Self::Month | Self::Week | Self::Weeks2 => (1, 1),
        }
    }
}

// ========================================================================
// CalendarView
// ========================================================================

impl CalendarView {
    /// The keys the view answers, each an action it does.
    pub fn keys() -> Vec<ViewKey> {
        vec![
            ViewKey::new("left", "Previous day", &["h", "<left>"]),
            ViewKey::new("right", "Next day", &["l", "<right>"]),
            ViewKey::new("down", "Next week", &["j", "<down>"]),
            ViewKey::new("up", "Previous week", &["k", "<up>"]),
            ViewKey::new("today", "Today", &[TODAY_KEY]),
            ViewKey::new("previous", "Previous span", &[PREVIOUS_KEY, "C-b"]),
            ViewKey::new("next", "Next span", &[NEXT_KEY, "C-f"]),
            ViewKey::new(Span::Week.action(), "Show a week", &[Span::Week.key()]),
            ViewKey::new(Span::Weeks2.action(), "Show 2 weeks", &[Span::Weeks2.key()]),
            ViewKey::new(Span::Month.action(), "Show a month", &[Span::Month.key()]),
            ViewKey::new(
                Span::Months3.action(),
                "Show 3 months",
                &[Span::Months3.key()],
            ),
            ViewKey::new(
                Span::Months6.action(),
                "Show 6 months",
                &[Span::Months6.key()],
            ),
            ViewKey::new(Span::Year.action(), "Show a year", &[Span::Year.key()]),
        ]
        .into_iter()
        .chain(crate::places::keys())
        .collect()
    }

    /// A calendar of what `store` keeps, `today` selected.
    pub fn new(store: CalendarStore, today: Date) -> Self {
        Self {
            selected_date: today,
            span: Span::Month,
            store,
        }
    }

    /// The calendar as a page: the header, the span's grid, then the
    /// selected day's agenda as the footer. The buttons run the view's own
    /// actions.
    fn calendar_page(&self) -> String {
        let (first, last) = self.shown_range();
        let events = self.events_between(first, last);
        let mut html = String::from(STYLE);
        match self.span {
            Span::Week => self.day_grid(&mut html, &events, first, 1, None),
            Span::Weeks2 => self.day_grid(&mut html, &events, first, 2, None),
            Span::Month => {
                let start = grid_start(first);
                self.day_grid(&mut html, &events, start, MONTH_WEEKS, Some(first.month()))
            }
            Span::Months3 | Span::Months6 | Span::Year => self.months_grid(&mut html, &events),
        }
        self.footer(&mut html);
        html
    }

    /// What the header says for the span shown.
    fn title(&self) -> String {
        let (first, last) = self.shown_range();
        match self.span {
            Span::Week | Span::Weeks2 => days_title(first, last),
            Span::Month => first.format("%B %Y"),
            Span::Year => first.format("%Y"),
            Span::Months3 | Span::Months6 => {
                format!("{} to {}", first.format("%B"), last.format("%B %Y"))
            }
        }
    }

    /// The first and last day of the span shown: the selected day's week
    /// from Monday and the weeks after it, or the months it falls in, a
    /// quarter, a half, or a year counted from January.
    fn shown_range(&self) -> (Date, Date) {
        let date = self.selected_date;
        match self.span.reach() {
            Reach::Weeks(weeks) => {
                let monday = grid_start(date);
                (
                    monday,
                    monday.add_days(weeks * WEEK_DAYS - 1).unwrap_or(monday),
                )
            }
            Reach::Months(months) => {
                let start_month = ((date.month() - 1) / months) * months + 1;
                let first = Date::new(date.year(), start_month, 1).unwrap_or(date);
                let last = first
                    .add_months(months as i32)
                    .and_then(|next| next.add_days(-1))
                    .unwrap_or(first);
                (first, last)
            }
        }
    }

    /// The events from `first` to `last`, by their day.
    fn events_between(&self, first: Date, last: Date) -> BTreeMap<String, Vec<CalendarEvent>> {
        let mut events: BTreeMap<String, Vec<CalendarEvent>> = BTreeMap::new();
        let (from, to) = (iso(first), iso(last));
        for year in first.year()..=last.year() {
            for event in self.store.load_year_events(year) {
                if event.date >= from && event.date <= to {
                    events.entry(event.date.clone()).or_default().push(event);
                }
            }
        }
        events
    }

    /// `weeks` weeks of days from the Monday `start`, each listing its first
    /// few events; a day outside `month`, where one is named, is another
    /// month's.
    fn day_grid(
        &self,
        html: &mut String,
        events: &BTreeMap<String, Vec<CalendarEvent>>,
        start: Date,
        weeks: i64,
        month: Option<u32>,
    ) {
        let _ = write!(
            html,
            "<div class=\"days\" style=\"grid-template-rows: auto repeat({weeks}, minmax(0, 1fr))\">"
        );
        for name in WEEKDAYS {
            let _ = write!(html, "<div class=\"wd\">{name}</div>");
        }
        for offset in 0..weeks * WEEK_DAYS {
            let date = start.add_days(offset).unwrap_or(start);
            let other = month.is_some_and(|month| date.month() != month);
            self.day_cell(html, date, events, other);
        }
        html.push_str("</div>");
    }

    /// One day of a week or a month: its number, then as many of its events
    /// as the span has room for and how many more, each timed one at its
    /// time in a span of weeks; `other` for a day of another month.
    fn day_cell(
        &self,
        html: &mut String,
        date: Date,
        events: &BTreeMap<String, Vec<CalendarEvent>>,
        other: bool,
    ) {
        let (class, current) = self.day_class("day", date, other);
        let _ = write!(
            html,
            "<div class=\"{class}\"{current}><div class=\"num\">{}</div>",
            date.day()
        );
        let shown = self.span.day_events();
        let timed = matches!(self.span.reach(), Reach::Weeks(_));
        let day = events.get(&iso(date));
        for event in day.into_iter().flatten().take(shown) {
            let at = match (&event.start_time, timed) {
                (Some(start), true) => format!("<span class=\"at\">{}</span> ", escape(start)),
                _ => String::new(),
            };
            let _ = write!(html, "<div class=\"ev\">{at}{}</div>", escape(&event.title));
        }
        let more = day.map_or(0, Vec::len).saturating_sub(shown);
        if more > 0 {
            let _ = write!(html, "<div class=\"more\">+{more} more</div>");
        }
        html.push_str("</div>");
    }

    /// The months of the span as small month grids, the days with events
    /// marked.
    fn months_grid(&self, html: &mut String, events: &BTreeMap<String, Vec<CalendarEvent>>) {
        let (first, _) = self.shown_range();
        let (across, down) = self.span.layout();
        let _ = write!(
            html,
            "<div class=\"months\" style=\"grid-template-columns: repeat({across}, minmax(0, 1fr)); \
             grid-template-rows: repeat({down}, minmax(0, 1fr))\">"
        );
        for index in 0..across * down {
            let month = first.add_months(index as i32).unwrap_or(first);
            let _ = write!(
                html,
                "<div class=\"mini\"><div class=\"name\">{}</div>\
                 <div class=\"grid\" style=\"grid-template-rows: auto repeat({MONTH_WEEKS}, minmax(0, 1fr))\">",
                month.format("%B")
            );
            for letter in WEEKDAY_LETTERS {
                let _ = write!(html, "<div class=\"wd\">{letter}</div>");
            }
            let start = grid_start(month);
            for offset in 0..MONTH_WEEKS * WEEK_DAYS {
                let date = start.add_days(offset).unwrap_or(start);
                let other = date.month() != month.month();
                let (mut class, current) = self.day_class("d", date, other);
                if !other && events.contains_key(&iso(date)) {
                    class.push_str(" busy");
                }
                let _ = write!(html, "<div class=\"{class}\"{current}>{}</div>", date.day());
            }
            html.push_str("</div></div>");
        }
        html.push_str("</div>");
    }

    /// The classes of a day drawn as `base`, and the marker of the selected
    /// one; a day of another month is never marked selected, so only one
    /// day is.
    fn day_class(&self, base: &str, date: Date, other: bool) -> (String, &'static str) {
        let mut class = String::from(base);
        if other {
            class.push_str(" other");
            return (class, "");
        }
        if date == crate::today() {
            class.push_str(" today");
        }
        if date == self.selected_date {
            class.push_str(" selected");
            return (class, " data-current");
        }
        (class, "")
    }

    /// The footer: the selected day's date and how much it holds, then its
    /// events and due tasks, as many as there is room for.
    fn footer(&self, html: &mut String) {
        let agenda = self
            .store
            .load_agenda_for_date(&iso(self.selected_date), self.selected_date.year());
        let _ = write!(
            html,
            "<div class=\"foot\"><div class=\"date\"><b>{}</b><span class=\"count\">{}</span></div>",
            self.selected_date.format("%A, %B %-d, %Y"),
            agenda_count(&agenda)
        );
        if agenda.is_empty() {
            html.push_str("<div class=\"none\">No events or due tasks.</div></div>");
            return;
        }
        let more = agenda.len().saturating_sub(FOOTER_ITEMS);
        let shown = if more > 0 {
            FOOTER_ITEMS - 1
        } else {
            FOOTER_ITEMS
        };
        html.push_str("<div class=\"items\">");
        for item in agenda.iter().take(shown) {
            agenda_item(html, item);
        }
        if more > 0 {
            let _ = write!(html, "<div class=\"item none\">+{} more</div>", more + 1);
        }
        html.push_str("</div></div>");
    }

    /// Step the selected day to the next span (`forward`) or the previous.
    fn step(&mut self, forward: bool) {
        let date = self.selected_date;
        let stepped = match (self.span.reach(), forward) {
            (Reach::Weeks(weeks), true) => date.add_days(weeks * WEEK_DAYS),
            (Reach::Weeks(weeks), false) => date.add_days(-weeks * WEEK_DAYS),
            (Reach::Months(months), true) => date.add_months(months as i32),
            (Reach::Months(months), false) => date.add_months(-(months as i32)),
        };
        if let Some(stepped) = stepped {
            self.selected_date = stepped;
        }
    }

    /// Move the selected day by `days`, back where negative.
    fn move_days(&mut self, days: i64) {
        if let Some(moved) = self.selected_date.add_days(days) {
            self.selected_date = moved;
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The Monday on or before `date`, where a week starts.
fn grid_start(date: Date) -> Date {
    date.add_days(-i64::from(date.weekday().days_from_monday()))
        .unwrap_or(date)
}

/// `date` as the event files write it: `2026-03-18`.
fn iso(date: Date) -> String {
    date.format("%Y-%m-%d")
}

/// The days from `first` to `last` as a title, each month and year said
/// once: `March 16 to 29, 2026`, `March 30 to April 12, 2026`.
fn days_title(first: Date, last: Date) -> String {
    if first.year() != last.year() {
        return format!(
            "{} to {}",
            first.format("%B %-d, %Y"),
            last.format("%B %-d, %Y")
        );
    }
    if first.month() != last.month() {
        return format!(
            "{} to {}",
            first.format("%B %-d"),
            last.format("%B %-d, %Y")
        );
    }
    format!("{} to {}", first.format("%B %-d"), last.format("%-d, %Y"))
}

/// How many events and due tasks `agenda` holds, in words.
fn agenda_count(agenda: &[AgendaItem]) -> String {
    let events = agenda
        .iter()
        .filter(|item| matches!(item, AgendaItem::Event(_)))
        .count();
    let tasks = agenda.len() - events;
    let counted = |count: usize, one: &str| match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        _ => Some(format!("{count} {one}s")),
    };
    [counted(events, "event"), counted(tasks, "task")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

/// One event or due task of the footer.
fn agenda_item(html: &mut String, item: &AgendaItem) {
    match item {
        AgendaItem::Event(event) => {
            let when = match (&event.start_time, &event.end_time) {
                (Some(start), Some(end)) => format!("{start} to {end}"),
                (Some(start), None) => start.clone(),
                _ => "All day".to_string(),
            };
            // Its notes after it, dimmed, as far as the column goes.
            let notes = match event.notes.is_empty() {
                true => String::new(),
                false => format!(
                    "<span class=\"note\">{}</span>",
                    escape(&event.notes.join(" \u{00b7} "))
                ),
            };
            let _ = write!(
                html,
                "<div class=\"item\"><span class=\"when\">{}</span>{}{notes}</div>",
                escape(&when),
                escape(&event.title)
            );
        }
        AgendaItem::GtdTask {
            checked,
            priority,
            title,
        } => {
            let mark = if *checked { "☑" } else { "☐" };
            let priority = priority
                .as_ref()
                .map(|p| format!("<span class=\"prio\">#{}</span> ", escape(p)))
                .unwrap_or_default();
            let done = if *checked { " done" } else { "" };
            let _ = write!(
                html,
                "<div class=\"item task{done}\"><span class=\"when\">{mark}</span>{priority}{}</div>",
                escape(title)
            );
        }
    }
}

/// `text` safe to put in a page as text: its markup characters written as
/// entities.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// ========================================================================
// View Implementation
// ========================================================================

impl View for CalendarView {
    /// The selected day's month as lines, for a Winter without its web
    /// engine, and the day's agenda under it.
    fn render(&mut self, _rows: usize, _columns: usize) -> Vec<Line> {
        let first = Date::new(self.selected_date.year(), self.selected_date.month(), 1)
            .expect("a month has a first day");
        let mut lines = vec![
            vec![Styled::new(Tone::Heading, first.format(" %B %Y"))],
            vec![Styled::new(Tone::Dim, "  Mo  Tu  We  Th  Fr  Sa  Su")],
        ];
        let start = grid_start(first);
        for week in 0..MONTH_WEEKS {
            let mut line = Vec::new();
            for day in 0..WEEK_DAYS {
                let date = start.add_days(week * WEEK_DAYS + day).unwrap_or(start);
                let tone = match date {
                    _ if date.month() != first.month() => Tone::Dim,
                    _ if date == self.selected_date => Tone::Accent,
                    _ if date == crate::today() => Tone::Warning,
                    _ => Tone::Normal,
                };
                line.push(Styled::new(tone, format!("{:>4}", date.day())));
            }
            lines.push(line);
        }
        lines.push(Vec::new());
        lines.push(vec![Styled::new(
            Tone::Heading,
            self.selected_date.format(" %A, %B %-d, %Y"),
        )]);
        let agenda = self
            .store
            .load_agenda_for_date(&iso(self.selected_date), self.selected_date.year());
        if agenda.is_empty() {
            lines.push(vec![Styled::new(Tone::Dim, "   No events or due tasks.")]);
        }
        for item in agenda {
            lines.push(match item {
                AgendaItem::Event(event) => {
                    let when = event.start_time.unwrap_or_else(|| "All day".to_string());
                    vec![
                        Styled::new(Tone::Info, format!("   {when:<9}")),
                        Styled::new(Tone::Normal, event.title),
                    ]
                }
                AgendaItem::GtdTask { checked, title, .. } => {
                    let mark = if checked { "   ☑ " } else { "   ☐ " };
                    let tone = if checked { Tone::Dim } else { Tone::Normal };
                    vec![Styled::new(Tone::Dim, mark), Styled::new(tone, title)]
                }
            });
        }
        lines
    }

    fn on_action(&mut self, host: &mut dyn Host, action: &str) {
        crate::learn_offset(host);
        if crate::places::go(host, action) {
            return;
        }
        match action {
            "left" => self.move_days(-1),
            "right" => self.move_days(1),
            "down" => self.move_days(WEEK_DAYS),
            "up" => self.move_days(-WEEK_DAYS),
            "today" => self.selected_date = crate::today(),
            "previous" => self.step(false),
            "next" => self.step(true),
            other => {
                if let Some(span) = Span::of_action(other) {
                    self.span = span;
                }
            }
        }
    }

    fn page(&mut self) -> Option<String> {
        Some(self.calendar_page())
    }

    fn header(&mut self) -> Option<ViewHeader> {
        let mut controls = vec![
            HeaderItem::button(
                "\u{2190}",
                "previous",
                format!("Previous Span ({PREVIOUS_KEY})"),
            ),
            HeaderItem::button("\u{2192}", "next", format!("Next Span ({NEXT_KEY})")),
            HeaderItem::button("Today", "today", format!("Today ({TODAY_KEY})")),
            // Steps through time, apart from the spans to show.
            HeaderItem::label(GROUP_SEPARATOR, Tone::Dim),
        ];
        controls.extend(SPANS.map(|span| {
            let tooltip = format!("{} ({})", span.label(), span.key());
            HeaderItem::choice(span.label(), span == self.span, span.action(), tooltip)
        }));
        // A view read at a glance: the span it shows is its title.
        let path = crate::places::path(crate::places::CALENDAR_VIEW);
        Some(ViewHeader::new(path, Vec::new(), controls).with_title(self.title()))
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    /// A folder of its own for the test `name`, emptied.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cal-view-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    /// A view with `span` around March 18, 2026, a Wednesday, of the events
    /// in `dir`.
    fn spanning_in(dir: PathBuf, span: Span) -> CalendarView {
        let mut view = CalendarView::new(CalendarStore::new(dir, None), date(3, 18));
        view.span = span;
        view
    }

    fn spanning(span: Span) -> CalendarView {
        spanning_in(scratch("span"), span)
    }

    fn date(month: u32, day: u32) -> Date {
        Date::new(2026, month, day).expect("a date")
    }

    #[test]
    fn test_each_span_shows_the_days_around_the_selected_one() {
        let cases = [
            (Span::Week, (date(3, 16), date(3, 22))),
            (Span::Weeks2, (date(3, 16), date(3, 29))),
            (Span::Month, (date(3, 1), date(3, 31))),
            (Span::Months3, (date(1, 1), date(3, 31))),
            (Span::Months6, (date(1, 1), date(6, 30))),
            (Span::Year, (date(1, 1), date(12, 31))),
        ];
        for (span, range) in cases {
            assert_eq!(spanning(span).shown_range(), range, "{span:?}");
        }
    }

    #[test]
    fn test_stepping_moves_by_the_span_shown() {
        let mut view = spanning(Span::Weeks2);
        view.step(true);
        assert_eq!(view.selected_date, date(4, 1));
        assert_eq!(view.title(), "March 30 to April 12, 2026");
        view.span = Span::Months6;
        view.step(true);
        assert_eq!(view.selected_date, date(10, 1));
        assert_eq!(view.title(), "July to December 2026");
    }

    #[test]
    fn test_a_span_within_one_month_names_it_once() {
        assert_eq!(spanning(Span::Week).title(), "March 16 to 22, 2026");
        let turn = days_title(date(12, 28), Date::new(2027, 1, 10).expect("a date"));
        assert_eq!(turn, "December 28, 2026 to January 10, 2027");
    }

    #[test]
    fn test_every_span_marks_one_day_and_lights_its_choice() {
        for span in SPANS {
            let mut view = spanning(span);
            let page = view.calendar_page();
            assert_eq!(page.matches("data-current").count(), 1, "{span:?}");
            let header = view.header().expect("a header");
            let chosen: Vec<&str> = header
                .controls
                .iter()
                .filter(|item| item.chosen == Some(true))
                .filter_map(|item| item.action.as_deref())
                .collect();
            assert_eq!(chosen, [span.action()], "{span:?}");
        }
    }

    #[test]
    fn test_a_span_of_weeks_draws_a_row_of_days_a_week() {
        let page = spanning(Span::Weeks2).calendar_page();
        assert!(page.contains("repeat(2, minmax(0, 1fr))"));
        assert_eq!(page.matches("<div class=\"num\">").count(), 14);
        assert!(
            !page.contains("day other"),
            "no day of a span of weeks is another month's"
        );
    }

    #[test]
    fn test_the_span_keys_choose_their_spans() {
        let mut view = spanning(Span::Month);
        let mut host = winter_ext_api::testing::Recorder::default();
        view.on_action(&mut host, "span_2_weeks");
        assert_eq!(view.span, Span::Weeks2);
        view.on_action(&mut host, "span_year");
        assert_eq!(view.span, Span::Year);
    }

    #[test]
    fn test_a_crowded_day_says_how_many_more_it_holds() {
        let dir = scratch("crowded");
        fs::create_dir_all(&dir).expect("made");
        let events: String = (0..10)
            .map(|at| format!("- 0{at}:00 Event {at}\n"))
            .collect();
        fs::write(dir.join("2026.md"), format!("## 2026-03-18\n{events}")).expect("written");
        let page = spanning_in(dir.clone(), Span::Month).calendar_page();
        assert!(page.contains("+8 more"), "two of ten fit a day of a month");
        assert!(page.contains("+3 more"), "seven of ten fit the footer");
        assert!(page.contains("10 events"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_the_footer_shows_an_event_s_notes_after_it() {
        let dir = scratch("notes");
        fs::create_dir_all(&dir).expect("made");
        fs::write(
            dir.join("2026.md"),
            "## 2026-03-18\n- 09:00 Dentist\n    Bring the card\n    Room 4\n",
        )
        .expect("written");
        let page = spanning_in(dir.clone(), Span::Month).calendar_page();
        assert!(
            page.contains("Dentist<span class=\"note\">Bring the card \u{00b7} Room 4</span>"),
            "{page}"
        );
        assert!(page.contains("1 event<"), "notes are not events");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_text_from_the_files_is_never_read_as_markup() {
        assert_eq!(escape("<b>a & b</b>"), "&lt;b&gt;a &amp; b&lt;/b&gt;");
    }
}
