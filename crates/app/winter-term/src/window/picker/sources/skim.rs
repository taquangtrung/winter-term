//! The live pickers, about the pane they sit at the bottom of: Skim
//! (`C-M-s`, or `gs` in a terminal), which searches the tab's text as it is
//! typed and shows each match in place before going to it, and the file's
//! symbols (`C-'`, `File: Go to Symbol`): its headings, definitions, or a
//! PDF's sections.
//!
//! Skim lists a terminal's lines, an editor's own places (the text editor's
//! lines, Dir's entries), each row a line's number and its text, matched on
//! the text. Going to a row is a jump, recorded so `C-o` comes back.

use std::time::Duration;

use crate::render::{PickerView, Theme};
use misty::LabelFont;
use misty::picker::{MatchOn, PreviewKind, Resume, Row, RowKey};
use winter_model::editor::JumpTarget;
use winter_model::layout::TabId;
use winter_model::mode::Mode;
use winter_model::paint::Style;

use super::listing::{Entry, Listing};
use crate::window::App;
use crate::window::frame::frame_grid::span_rgb;
use crate::window::layout::open_tabs::OpenTabs;
use crate::window::notice::WindowNotice;
use crate::window::picker::Preview;
use crate::window::picker::WindowOutcome;
use crate::window::picker::sources::IconRow;
use crate::window::terminal::navigation;

// ========================================================================
// Constants
// ========================================================================

/// Skim's picker, by its id.
const SKIM_PICKER: &str = "skim";

/// The outline's picker, by its id.
const OUTLINE_PICKER: &str = "outline";

/// The longest a redraw of a live picker spends learning the lines above
/// the rows it shows, so they can be colored: a jump deep into a large file
/// colors over a few frames rather than holding one.
const LIVE_STYLE_BUDGET: Duration = Duration::from_millis(8);

/// How wide an outline row's line number is, in characters, so the titles
/// line up and their indents show the nesting.
const OUTLINE_NUMBER_WIDTH: usize = 5;

// ========================================================================
// Data Structures
// ========================================================================

/// The editor tab a live picker lists the lines or the outline of, and the
/// target each of its rows is, so the rows shown can be drawn in the
/// editor's syntax colors.
pub(in crate::window) struct LiveLines {
    /// How many characters of indent lead each row's text, by the row's
    /// place: the outline's nesting, left uncolored. Empty for Skim's.
    indents: Vec<usize>,
    /// The picker the rows are: Skim's lines, or the outline's entries.
    picker: &'static str,
    /// The target each row is, by the row's place in the listing.
    targets: Vec<usize>,
    tab: TabId,
}

/// Skim's listing, and the place each of its rows goes to.
struct SkimListing {
    listing: Listing,
    targets: Vec<usize>,
}

/// The outline's listing, and the lines its rows color.
struct OutlineListing {
    listing: Listing,
    lines: LiveLines,
}

// ========================================================================
// App: the live pickers
// ========================================================================

impl App {
    /// Open Skim over the tab `focused`: its lines or its places, the one
    /// the cursor is on selected.
    pub(in crate::window) fn open_skim(&mut self, focused: TabId) {
        if let Some(slot) = self.open_tabs.page_mut(&focused) {
            let Some(targets) = slot.page.jump_targets() else {
                return;
            };
            let title = format!("Skim: {}", slot.page.title());
            let cursor = slot.page.jump_cursor();
            let listing = skim_listing(title, targets);
            let start = cursor.and_then(|cursor| nearest(&listing.targets, cursor));
            self.pickers.live = Some(LiveLines {
                indents: Vec::new(),
                picker: SKIM_PICKER,
                targets: listing.targets.clone(),
                tab: focused,
            });
            self.open_live(listing.listing, start);
            return;
        }
        self.pickers.live = None;
        let Some(terminal) = self.open_tabs.terminal(&focused) else {
            return;
        };
        let grid = terminal.grid();
        let origin = self
            .nav_cursor(focused)
            .unwrap_or_else(|| (grid.to_absolute_row(grid.cursor().0), grid.cursor().1));
        let lines = navigation::skim::extract_skim_lines(grid);
        self.term.skim_origin = Some((focused, origin));
        self.open_tabs.set_mode(&focused, Mode::Normal);
        let targets = lines
            .into_iter()
            .map(|(row, line)| JumpTarget::new(row, format!("{:>5}  {line}", row + 1)))
            .collect();
        let listing = skim_listing("Skim: Terminal".to_string(), targets);
        let start = nearest(&listing.targets, origin.0);
        self.open_live(listing.listing, start);
    }

    /// Open the outline of the editor in `focused`: the cursor follows the
    /// entry picked, and goes back to where it was if the outline is put
    /// away.
    pub(in crate::window) fn open_outline(&mut self, focused: TabId) {
        let Some(slot) = self.open_tabs.page_mut(&focused) else {
            self.notify(WindowNotice::NothingToOutline);
            return;
        };
        let targets = slot.page.outline_targets().unwrap_or_default();
        if targets.is_empty() {
            self.notify(WindowNotice::NothingToOutline);
            return;
        }
        let title = format!("Symbols in {}", slot.page.title());
        let cursor = slot.page.jump_cursor();
        // The entry the cursor's line falls under, not the next one below.
        let start =
            cursor.and_then(|cursor| targets.iter().rposition(|target| target.target <= cursor));
        let outline = outline_listing(title, targets, focused);
        self.pickers.live = Some(outline.lines);
        self.open_live(outline.listing, start);
    }

    /// Open a live picker over `listing`, selected on its row `start`.
    fn open_live(&mut self, listing: Listing, start: Option<usize>) {
        self.open_picker(Box::new(listing));
        if let (Some(mut picker), Some(start)) = (self.parts.picker_mut(), start) {
            picker.preselect(RowKey(start as u64));
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Skim over `targets`: a line's number as the label and its text as the
/// description, matched on the text; an entry of a listing (an icon says
/// it is one) by its name.
fn skim_listing(title: String, targets: Vec<JumpTarget>) -> SkimListing {
    let listing_rows = targets.iter().any(|target| target.icon.is_some());
    let on = match listing_rows {
        true => MatchOn::LABEL,
        false => MatchOn::DESCRIPTION,
    };
    let listing = Listing::new(SKIM_PICKER, title)
        .placeholder("Text on the line")
        .takes_word_at_point()
        .match_on(on)
        .preview(PreviewKind::Live)
        .resume(Resume::Never);
    // A file's or a terminal's lines line up on the cell grid; a listing's
    // entries (Dir's) are names, set as labels.
    let mut listing = match listing_rows {
        true => listing,
        false => listing.row_font(LabelFont::Cells),
    };
    let mut places = Vec::with_capacity(targets.len());
    for target in targets {
        let (number, text) = split_number(&target.label);
        let row = match listing_rows {
            true => Row::new(RowKey(0), text.trim_start()).with_hint(number),
            false => Row::new(RowKey(0), number).with_description(text),
        };
        let row = match target.icon {
            Some(icon) => row.with_icon_kind(icon),
            None => row,
        };
        places.push(target.target);
        let entry = Entry::new(row, WindowOutcome::Jump(target.target));
        listing.push(entry.with_preview(Preview::Target(target.target)));
    }
    SkimListing {
        listing,
        targets: places,
    }
}

/// The outline over `targets` of the tab `tab`: each entry's line number as
/// the label, its indent and title as the description, matched on the
/// title, and the type a language server gave as the hint at its right;
/// and the lines its rows color.
fn outline_listing(title: String, targets: Vec<JumpTarget>, tab: TabId) -> OutlineListing {
    let mut listing = Listing::new(OUTLINE_PICKER, title)
        .placeholder("Heading or symbol")
        .match_on(MatchOn::DESCRIPTION)
        .row_font(LabelFont::Cells)
        .preview(PreviewKind::Live)
        .resume(Resume::Never);
    let mut indents = Vec::with_capacity(targets.len());
    let mut places = Vec::with_capacity(targets.len());
    for target in targets {
        let (number, text) = split_number(&target.label);
        let label = format!("{number:>OUTLINE_NUMBER_WIDTH$}");
        let row = Row::new(RowKey(0), label).with_description(text);
        let row = match &target.detail {
            Some(detail) => row.with_hint(detail.clone()),
            None => row,
        };
        let row = match target.icon {
            Some(icon) => row.with_icon_kind(icon),
            None => row,
        };
        indents.push(text.chars().take_while(|c| *c == ' ').count());
        places.push(target.target);
        let entry = Entry::new(row, WindowOutcome::Jump(target.target));
        listing.push(entry.with_preview(Preview::Target(target.target)));
    }
    OutlineListing {
        listing,
        lines: LiveLines {
            indents,
            picker: OUTLINE_PICKER,
            targets: places,
            tab,
        },
    }
}

/// Draw the rows `view` shows of the live picker `picker`, whose places in
/// its listing are `shown`, in the colors the editor `live` lists draws
/// their text in: only those rows are colored, each redraw, and only while
/// `live` lists that picker's rows. Whether some were not reached in the
/// time a redraw gives, so the next redraw colors more.
pub(in crate::window) fn color_live_rows(
    open_tabs: &mut OpenTabs,
    (live, picker): (&LiveLines, &str),
    shown: &[usize],
    view: &mut PickerView,
    theme: &Theme,
) -> bool {
    if live.picker != picker {
        return false;
    }
    let Some(slot) = open_tabs.page_mut(&live.tab) else {
        return false;
    };
    let rows: Vec<(usize, usize)> = shown
        .iter()
        .filter_map(|&at| {
            let target = live.targets.get(at).copied()?;
            Some((target, live.indents.get(at).copied().unwrap_or(0)))
        })
        .collect();
    let targets: Vec<usize> = rows.iter().map(|&(target, _)| target).collect();
    let styles = match live.picker {
        OUTLINE_PICKER => slot.page.outline_styles(&targets, LIVE_STYLE_BUDGET),
        _ => slot.page.jump_styles(&targets, LIVE_STYLE_BUDGET),
    };
    for (item, (target, indent)) in view.items.iter_mut().zip(&rows) {
        let Some(found) = styles.styles.iter().find(|style| style.target == *target) else {
            continue;
        };
        let lead = (*indent > 0).then(|| (*indent, span_rgb(Style::default(), theme)));
        let runs = found
            .runs
            .iter()
            .map(|run| (run.chars, span_rgb(run.style, theme)));
        item.description_colors = lead.into_iter().chain(runs).collect();
    }
    styles.pending
}

/// A target's label taken apart: the line number it leads with, and the
/// rest after the two spaces that follow it.
fn split_number(label: &str) -> (&str, &str) {
    let trimmed = label.trim_start();
    match trimmed.split_once("  ") {
        Some((number, text)) if number.chars().all(|c| c.is_ascii_digit()) => (number, text),
        Some(_) | None => ("", label),
    }
}

/// The place in `targets` nearest `at`.
fn nearest(targets: &[usize], at: usize) -> Option<usize> {
    (0..targets.len()).min_by_key(|&index| targets[index].abs_diff(at))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::picker::{Matching, Source};

    use super::*;

    #[test]
    fn test_a_line_is_its_number_then_its_text_matched_on_the_text() {
        let targets = vec![JumpTarget::new(11, "   12  fn twelve() {}".to_string())];
        let mut skim = skim_listing("Skim".to_string(), targets);
        assert_eq!(
            skim.listing.matching(),
            Matching::Words(MatchOn::DESCRIPTION)
        );
        let misty::picker::Feed::Fixed(rows) = skim.listing.feed("") else {
            panic!("fixed rows");
        };
        assert_eq!(rows[0].label, "12");
        assert_eq!(rows[0].description, "fn twelve() {}");
        assert_eq!(
            Source::row_font(&skim.listing),
            Some(LabelFont::Cells),
            "code on the grid"
        );
    }

    #[test]
    fn test_an_outline_entry_is_its_number_then_its_title_matched_on_the_title() {
        let targets = vec![
            JumpTarget::new(0, "    1  Point".to_string()),
            JumpTarget::new(2, "    3    new".to_string()).with_detail("fn() -> Point".to_string()),
        ];
        let mut outline = outline_listing("Outline".to_string(), targets, TabId(7));
        assert_eq!(
            outline.listing.matching(),
            Matching::Words(MatchOn::DESCRIPTION)
        );
        let misty::picker::Feed::Fixed(rows) = outline.listing.feed("") else {
            panic!("fixed rows");
        };
        assert_eq!(
            rows[1].label, "    3",
            "numbers padded, so the titles line up"
        );
        assert_eq!(rows[1].description, "  new", "the indent shows the nesting");
        assert_eq!(rows[1].hint, "fn() -> Point", "its type at the right");
        assert_eq!(rows[0].hint, "", "none where the server gave none");
        assert_eq!(outline.lines.indents, [0, 2]);
        assert_eq!(outline.lines.targets, [0, 2]);
        assert_eq!(outline.lines.picker, OUTLINE_PICKER);
    }

    #[test]
    fn test_skim_over_a_listing_matches_the_entry_name() {
        let icon = winter_model::paint::IconKind::File {
            name: "a.rs".to_string(),
        };
        let targets = vec![JumpTarget::new(0, "    1    a.rs".to_string()).with_icon(icon)];
        let skim = skim_listing("Skim".to_string(), targets);
        assert_eq!(skim.listing.matching(), Matching::Words(MatchOn::LABEL));
        assert_eq!(
            Source::row_font(&skim.listing),
            None,
            "names, set as labels"
        );
    }

    #[test]
    fn test_skim_starts_on_the_place_nearest_the_cursor() {
        assert_eq!(nearest(&[2, 10, 30], 12), Some(1));
        assert_eq!(nearest(&[], 12), None);
    }
}
