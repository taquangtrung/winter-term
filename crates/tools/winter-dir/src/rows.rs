//! Painting a listing: the names of its columns for the header, one line
//! per entry, and the detail columns behind the details toggle.

use std::time::{Duration, SystemTime};

use winter_model::paint::{
    self, ColumnAlign, ColumnName, GutterMark, Icon, IconKind, SPINNER_WIDTH, Span, Style,
};
use winter_model::units::format_size;

use super::entry::{Entry, EntryKind, Meta};
use super::listing::SortKey;
use super::tree::Row;
use super::vcs::GitStatus;

// ========================================================================
// Constants
// ========================================================================

/// The columns every row leaves clear for the arrow of a directory, so a
/// file's name lines up with the directories around it.
const FOLD_ROOM: &str = "  ";

/// Columns one level of nesting indents by.
const INDENT: usize = 2;

/// The icon of an entry whose name is changed in edit mode, not yet saved.
const EDITED: IconKind = IconKind::Gutter { mark: "edited" };

/// The gutter's mark on a directory holding a Git repository.
const REPOSITORY: IconKind = IconKind::Gutter { mark: "repository" };

/// Shown where a value does not apply, such as a directory's size while
/// sizes are off.
const NO_VALUE: &str = "-";

/// Shown for a directory waiting its turn to be walked, a size pending; the
/// one being walked wears the spinner instead.
const WALKING: &str = "…";

/// Seconds in the units an age is reported in, largest first.
const AGE_UNITS: [(&str, u64); 4] = [("d", 86400), ("h", 3600), ("m", 60), ("s", 1)];

/// Header label for the size column.
const HEADER_SIZE: &str = "Size";

/// Header label for the age column.
const HEADER_AGE: &str = "Age";

/// Header label for the permissions column.
const HEADER_PERMISSIONS: &str = "Permissions";

/// Width of the permissions column: the nine `rwx` characters.
const DETAIL_PERMISSIONS_WIDTH: usize = 9;

/// Width of the size column.
const DETAIL_SIZE_WIDTH: usize = 8;

/// Width of the age column.
const DETAIL_AGE_WIDTH: usize = 5;

/// Gap between detail columns.
const DETAIL_GAP: &str = "  ";

/// What a press on the Size column's name is told back as.
pub const SORT_SIZE_ACTION: u16 = 0;

/// What a press on the Age column's name is told back as.
pub const SORT_AGE_ACTION: u16 = 1;

// ========================================================================
// Data Structures
// ========================================================================

/// Which detail columns the listing shows, which its column names follow.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HeaderFlags {
    /// Whether the detail columns are shown.
    pub show_details: bool,
    /// Whether directory sizes are being walked and shown.
    pub show_sizes: bool,
    /// What the listing is sorted by, whose column's name is marked.
    pub sort: SortKey,
    /// How many columns the pane shows, which the detail columns end at.
    pub width: usize,
}

// ========================================================================
// Functions
// ========================================================================

/// The names of the detail columns, each over its column, when details or
/// sizes are on; none when neither is.
pub fn column_names(flags: HeaderFlags) -> Vec<ColumnName> {
    let HeaderFlags {
        show_details,
        show_sizes,
        sort,
        width,
    } = flags;
    let start = width.saturating_sub(trailing_width(show_details));
    let name = |align, start: usize, width: usize, text: &str| ColumnName {
        action: None,
        align,
        cols: start..start + width,
        is_sorted: false,
        text: text.to_string(),
        tooltip: None,
    };
    // Size and Age sort by themselves when pressed, and by name again when
    // the listing is sorted by them already; the one it is sorted by is
    // marked.
    let sorting = |column: ColumnName, by: SortKey, action: u16| {
        let what = column.text.clone();
        let is_sorted = sort == by;
        let tooltip = match is_sorted {
            true => "Sort by Name".to_string(),
            false => format!("Sort by {what}"),
        };
        ColumnName {
            action: Some(action),
            is_sorted,
            tooltip: Some(tooltip),
            ..column
        }
    };
    let mut names = Vec::new();
    if show_details || show_sizes {
        let size = name(ColumnAlign::Right, start, DETAIL_SIZE_WIDTH, HEADER_SIZE);
        names.push(sorting(size, SortKey::Size, SORT_SIZE_ACTION));
    }
    if show_details {
        let at = start + DETAIL_SIZE_WIDTH + DETAIL_GAP.len();
        let age = name(ColumnAlign::Right, at, DETAIL_AGE_WIDTH, HEADER_AGE);
        names.push(sorting(age, SortKey::Modified, SORT_AGE_ACTION));
        let permissions = at + DETAIL_AGE_WIDTH + DETAIL_GAP.len();
        names.push(name(
            ColumnAlign::Left,
            permissions,
            DETAIL_PERMISSIONS_WIDTH,
            HEADER_PERMISSIONS,
        ));
    }
    names
}

/// One row's name as the edit mode is drawing it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditedName {
    /// The name as edited so far, without the `/` or `@` the listing decorates
    /// kinds with: the text being edited is exactly the name.
    pub text: String,
    /// Whether the name still differs from the entry's own, which draws it as
    /// marked for the rename to come.
    pub changed: bool,
}

/// How one row is drawn: what is on, and what has been measured for it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RowStyle {
    /// What git says about the entry, where it is changed, holds a change,
    /// or is ignored.
    pub git: Option<GitStatus>,
    /// Whether the entry is marked for an operation.
    pub marked: bool,
    /// Whether the detail columns are shown.
    pub show_details: bool,
    /// Whether directory sizes are being walked and shown.
    pub show_sizes: bool,
    /// The walked total for a directory, once it is known.
    pub size: Option<u64>,
    /// Whether the directory's walk is under way, which wears the spinner.
    pub walking: bool,
    /// Whether file work is on the entry now, which wears a spinner after
    /// its name.
    pub working: bool,
    /// How many columns the pane shows, which the detail columns end at.
    pub width: usize,
}

/// One entry: its fold glyph, indented name, and the detail columns when they
/// are on, with the icon the host should draw over the columns kept for it;
/// and its gutter's one mark: a pencil while its name is changed, else what
/// [`git_mark`] gives. A marked entry's row opens with an
/// empty [`Style::Marked`] span, whose band runs the row under the name's
/// own colors.
///
/// The icon's columns are left blank here: the host draws the artwork over
/// them.
pub fn entry_row(
    row: &Row,
    edit: Option<&EditedName>,
    style: RowStyle,
    now: SystemTime,
) -> (paint::Row, Vec<Icon>, Vec<Option<GutterMark>>) {
    let edited = edit.is_some_and(|edited| edited.changed);
    let name = match edit {
        Some(edited) => edited.text.clone(),
        None => kind_decorated_name(&row.entry),
    };
    // A rename about to be saved stands over a mark for an operation: what
    // the user is about to do comes first.
    let name_style = match edited {
        true => Style::Edited,
        false => name_style(row.entry.kind),
    };
    let (prefix, icon_col) = name_prefix(row);
    let icon = Icon::at(icon_col, icon_kind(row));
    let mut spans = Vec::new();
    if style.marked && !edited {
        spans.push(Span::new(Style::Marked, ""));
    }
    let mut label_len = prefix.chars().count() + name.chars().count();
    let mut icons = vec![icon];
    // `.` and `..` never open in place, so they have nothing to fold.
    if row.entry.is_dir() && !row.is_nav() {
        icons.push(Icon::fold(row.depth * INDENT, row.expanded, name_style));
    }
    // File work on the entry: a blank, and the spinner after the name.
    let working = match style.working && !row.is_nav() {
        true => {
            icons.push(Icon::at(label_len + 1, IconKind::Spinner));
            label_len += 1 + SPINNER_WIDTH;
            " ".repeat(1 + SPINNER_WIDTH)
        }
        false => String::new(),
    };
    spans.push(Span::new(name_style, format!("{prefix}{name}{working}")));
    let trailing = if row.is_nav() {
        None
    } else if style.show_details {
        Some(details(row, now, style))
    } else {
        file_or_dir_size(row, style)
    };
    if let Some(trailing) = trailing {
        // Against the pane's right edge, or one blank past a name too long
        // to leave room.
        let start = style.width.saturating_sub(trailing.chars().count());
        let gap = start.saturating_sub(label_len).max(1);
        if is_walked_now(row, style) {
            icons.push(Icon::at(
                label_len + gap + spinner_offset(style.size),
                IconKind::Spinner,
            ));
        }
        spans.push(Span::new(
            Style::Detail,
            format!("{}{}", " ".repeat(gap), trailing),
        ));
    }
    // A rename about to be saved over the git state; a mark for an
    // operation is the row's band, so the git state still shows beside it.
    let mark = match edited {
        true => Some(GutterMark::Icon(EDITED)),
        false => git_mark(&row.entry, style.git).map(GutterMark::Icon),
    };
    let marks = vec![mark];
    (spans, icons, marks)
}

/// The gutter's mark for `entry`, in the git state `git`: its state, blank
/// where it is clean, or that it holds a repository. A change found in it
/// comes before that, and the repository around it not following it after:
/// one repository inside another seldom is followed.
fn git_mark(entry: &Entry, git: Option<GitStatus>) -> Option<IconKind> {
    if entry.is_repository && git.is_none_or(GitStatus::is_unfollowed) {
        return Some(REPOSITORY);
    }
    git.map(|status| IconKind::Git {
        status: status.icon_stem().to_string(),
    })
}

/// Whether `row` is a directory whose walk is under way, its first or one
/// over a total that changed, which wears the spinner.
fn is_walked_now(row: &Row, style: RowStyle) -> bool {
    style.show_sizes && style.walking && row.entry.is_dir()
}

/// Where in the size column the spinner sits: at its end on a first walk,
/// where the total will land, and a blank short of the old total on a walk
/// again, which keeps showing until the new one lands.
fn spinner_offset(size: Option<u64>) -> usize {
    let taken = match size {
        Some(bytes) => format_size(bytes).chars().count() + 1,
        None => 0,
    };
    DETAIL_SIZE_WIDTH.saturating_sub(taken + SPINNER_WIDTH)
}

/// What leads `row`'s name: its indent, its arrow's columns, and the icon's
/// with a blank keeping the name off the artwork; and the column the icon
/// starts at.
fn name_prefix(row: &Row) -> (String, usize) {
    let indent = " ".repeat(row.depth * INDENT);
    let icon_col = indent.len() + FOLD_ROOM.len();
    (
        format!("{indent}{FOLD_ROOM}{}", " ".repeat(Icon::WIDTH + 1)),
        icon_col,
    )
}

/// The column `row`'s name starts at as [`entry_row`] paints it: where a
/// caret in the name being edited is counted from.
pub fn name_col(row: &Row) -> usize {
    name_prefix(row).0.chars().count()
}

/// The name with the suffix its kind is drawn with: the `/` a directory wears
/// and the `@` a link does are decoration, not part of the name.
/// What a row's icon depicts: a folder, open or shut as the row is, or a file
/// by its name.
pub fn icon_kind(row: &Row) -> IconKind {
    match row.entry.is_dir() {
        true => IconKind::Dir {
            expanded: row.expanded,
            name: row.entry.name.clone(),
        },
        false => IconKind::File {
            name: row.entry.name.clone(),
        },
    }
}

fn kind_decorated_name(entry: &Entry) -> String {
    match entry.kind {
        EntryKind::Dir => format!("{}/", entry.name),
        EntryKind::File => entry.name.clone(),
        EntryKind::Symlink => format!("{}@", entry.name),
    }
}

/// The size of an entry when directory/file sizes are shown on their own.
fn file_or_dir_size(row: &Row, style: RowStyle) -> Option<String> {
    if !style.show_sizes {
        return None;
    }
    let size = match (row.entry.is_dir(), style.size) {
        (true, Some(bytes)) => format_size(bytes),
        (true, None) if style.walking => " ".repeat(SPINNER_WIDTH),
        (true, None) => WALKING.to_string(),
        (false, _) => format_size(row.entry.meta.len),
    };
    Some(format!("{size:>DETAIL_SIZE_WIDTH$}"))
}

/// Unix mode bits as the nine `rwx` characters, ignoring the file-type bits the
/// entry's own kind already carries.
pub fn format_mode(mode: u32) -> String {
    const FLAGS: [(u32, char); 9] = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    FLAGS
        .iter()
        .map(|&(bit, ch)| if mode & bit != 0 { ch } else { '-' })
        .collect()
}

/// How long ago `modified` was, in the largest unit that fits. A timestamp in
/// the future reads as `0s` rather than wrapping into a huge age.
pub fn format_age(modified: SystemTime, now: SystemTime) -> String {
    let elapsed = now
        .duration_since(modified)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    for (label, seconds) in AGE_UNITS {
        if elapsed >= seconds {
            return format!("{}{label}", elapsed / seconds);
        }
    }
    format!("0{}", AGE_UNITS[AGE_UNITS.len() - 1].0)
}

fn details(row: &Row, now: SystemTime, style: RowStyle) -> String {
    let size = match (row.entry.is_dir(), style.size) {
        (true, Some(bytes)) => format_size(bytes),
        (true, None) if style.walking => " ".repeat(SPINNER_WIDTH),
        // Waiting its turn while sizes are on; not walked at all while off.
        (true, None) if style.show_sizes => WALKING.to_string(),
        (true, None) => NO_VALUE.to_string(),
        (false, _) => format_size(row.entry.meta.len),
    };
    format!(
        "{size:>DETAIL_SIZE_WIDTH$}{DETAIL_GAP}{:>DETAIL_AGE_WIDTH$}{DETAIL_GAP}{:<DETAIL_PERMISSIONS_WIDTH$}",
        age_or_placeholder(&row.entry.meta, now),
        mode_or_placeholder(&row.entry.meta),
    )
}

/// How many columns the detail columns take: the size alone, or with the
/// age and permissions when `show_details`.
fn trailing_width(show_details: bool) -> usize {
    match show_details {
        true => {
            DETAIL_SIZE_WIDTH
                + DETAIL_GAP.len()
                + DETAIL_AGE_WIDTH
                + DETAIL_GAP.len()
                + DETAIL_PERMISSIONS_WIDTH
        }
        false => DETAIL_SIZE_WIDTH,
    }
}

fn age_or_placeholder(meta: &Meta, now: SystemTime) -> String {
    meta.modified
        .map(|modified| format_age(modified, now))
        .unwrap_or_else(|| NO_VALUE.to_string())
}

fn mode_or_placeholder(meta: &Meta) -> String {
    meta.mode
        .map(format_mode)
        .unwrap_or_else(|| NO_VALUE.to_string())
}

fn name_style(kind: EntryKind) -> Style {
    match kind {
        EntryKind::Dir => Style::Accent,
        EntryKind::File => Style::Normal,
        EntryKind::Symlink => Style::Dim,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    /// The spans of a row, dropping the icon these tests do not assert on.
    fn entry_row_only(row: &Row, style: RowStyle, now: SystemTime) -> paint::Row {
        entry_row(row, None, style, now).0
    }

    use super::*;
    use crate::entry::Entry;
    use crate::tree::{HERE, UP};
    use std::path::PathBuf;

    fn row(name: &str, kind: EntryKind, depth: usize, expanded: bool) -> Row {
        Row::new(
            depth,
            Entry::new(kind, Meta::default(), name.to_string(), PathBuf::from(name)),
            expanded,
        )
    }

    fn text(spans: paint::Row) -> String {
        spans.into_iter().map(|span| span.text).collect()
    }

    #[test]
    fn test_mode_bits_read_as_rwx_triples() {
        assert_eq!(format_mode(0o755), "rwxr-xr-x");
        assert_eq!(format_mode(0o640), "rw-r-----");
        assert_eq!(format_mode(0o000), "---------");
    }

    #[test]
    fn test_age_reports_the_largest_fitting_unit() {
        const BASE: u64 = 1_000_000;
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(BASE);
        let ago = |secs: u64| {
            format_age(
                SystemTime::UNIX_EPOCH + Duration::from_secs(BASE - secs),
                now,
            )
        };
        assert_eq!(ago(0), "0s");
        assert_eq!(ago(59), "59s");
        assert_eq!(ago(60), "1m");
        assert_eq!(ago(3600), "1h");
        assert_eq!(ago(86_400 * 3), "3d");
    }

    #[test]
    fn test_age_of_a_file_from_the_future_does_not_wrap() {
        // `duration_since` errors when the timestamp is ahead of the clock, and
        // an unwrapped negative would come back as a multi-billion-second age.
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
        let ahead = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        assert_eq!(format_age(ahead, now), "0s");
    }

    #[test]
    fn test_nesting_indents_and_marks_the_expanded_directory() {
        let now = SystemTime::UNIX_EPOCH;
        let open = row("src", EntryKind::Dir, 0, true);
        let (spans, icons, _) = entry_row(&open, None, RowStyle::default(), now);
        let dir = text(spans);
        assert!(
            icons.contains(&Icon::fold(0, true, name_style(EntryKind::Dir))),
            "the arrow first, the gutter apart: {icons:?}"
        );
        assert!(dir.starts_with(FOLD_ROOM), "clear under it: {dir:?}");
        assert!(dir.ends_with(" src/"), "got {dir:?}");
        let file = text(entry_row_only(
            &row("main.rs", EntryKind::File, 1, false),
            RowStyle::default(),
            now,
        ));
        assert!(
            file.starts_with("    "),
            "one indent, then the glyph column"
        );
        assert!(file.ends_with(" main.rs"), "got {file:?}");
    }

    #[test]
    fn test_a_changed_entry_wears_its_git_icon_in_the_gutter_and_a_clean_one_none() {
        let file = row("lib.rs", EntryKind::File, 1, false);
        let (_, icons, marks) = entry_row(
            &file,
            None,
            RowStyle {
                git: Some(GitStatus::Modified),
                ..RowStyle::default()
            },
            SystemTime::UNIX_EPOCH,
        );
        assert_eq!(
            marks[0],
            Some(GutterMark::Icon(IconKind::Git {
                status: "git-modified".to_string()
            })),
            "in the gutter's lane"
        );
        assert_eq!(icons.len(), 1, "the row's own icons are the entry's alone");

        let (_, _, clean) = entry_row(&file, None, RowStyle::default(), SystemTime::UNIX_EPOCH);
        assert_eq!(
            clean,
            [None],
            "a clean, unmarked entry leaves the lane blank"
        );
    }

    #[test]
    fn test_a_repository_is_marked_in_the_gutter_unless_something_in_it_changed() {
        let mut dir = row("cloned", EntryKind::Dir, 0, false);
        dir.entry = dir.entry.with_repository(true);
        let mark = |git| {
            let style = RowStyle {
                git,
                ..RowStyle::default()
            };
            let (_, _, marks) = entry_row(&dir, None, style, SystemTime::UNIX_EPOCH);
            marks
        };
        let repository = [Some(GutterMark::Icon(REPOSITORY))];
        assert_eq!(mark(None), repository);
        assert_eq!(mark(Some(GitStatus::Untracked)), repository);
        assert_eq!(mark(Some(GitStatus::Ignored)), repository);
        assert_ne!(mark(Some(GitStatus::Modified)), repository);
        let folder = IconKind::Dir {
            expanded: false,
            name: "cloned".to_string(),
        };
        assert_eq!(icon_kind(&dir), folder, "the folder's icon is its own");
    }

    #[test]
    fn test_a_marked_row_wears_the_marked_band_and_keeps_its_git_state() {
        let (spans, _, marks) = entry_row(
            &row("notes.txt", EntryKind::File, 0, false),
            None,
            RowStyle {
                git: Some(GitStatus::Modified),
                marked: true,
                ..RowStyle::default()
            },
            SystemTime::UNIX_EPOCH,
        );
        assert_eq!(spans[0].style, Style::Marked, "the band");
        assert_eq!(spans[1].style, Style::Normal, "the name in its own colors");
        assert_eq!(
            marks,
            [Some(GutterMark::Icon(IconKind::Git {
                status: "git-modified".to_string()
            }))],
            "the git state, still shown"
        );
    }

    #[test]
    fn test_a_directory_shows_its_walked_total_in_place_of_a_dash() {
        // A directory's own `len` is meaningless, so the detail column shows a
        // dash until a walk has something to put there.
        let dir = row("src", EntryKind::Dir, 0, false);
        let unwalked = text(entry_row_only(
            &dir,
            RowStyle {
                show_details: true,
                ..RowStyle::default()
            },
            SystemTime::UNIX_EPOCH,
        ));
        assert!(unwalked.contains('-'), "got {unwalked:?}");

        let walked = text(entry_row_only(
            &dir,
            RowStyle {
                show_details: true,
                size: Some(2048),
                ..RowStyle::default()
            },
            SystemTime::UNIX_EPOCH,
        ));
        assert!(walked.contains("2.0K"), "got {walked:?}");
    }

    #[test]
    fn test_a_pending_size_is_an_ellipsis_and_the_spinner_ends_its_column() {
        // A dash says a value does not apply, which a size waiting its turn
        // does; and a right-aligned column's spinner sits where its last
        // digit will, not half a cell short of it.
        let dir = row("src", EntryKind::Dir, 0, false);
        let width = 60;
        let style = |show_sizes, walking| RowStyle {
            show_details: true,
            show_sizes,
            walking,
            width,
            ..RowStyle::default()
        };
        let size_cell = |style: RowStyle| {
            let painted = text(entry_row_only(&dir, style, SystemTime::UNIX_EPOCH));
            let end = width - trailing_width(true) + DETAIL_SIZE_WIDTH;
            painted.chars().nth(end - 1).expect("the size's last cell")
        };
        assert_eq!(size_cell(style(true, false)), '…', "pending");
        assert_eq!(size_cell(style(false, false)), '-', "sizes off");

        let (_, icons, _) = entry_row(&dir, None, style(true, true), SystemTime::UNIX_EPOCH);
        let spinner = icons
            .iter()
            .find(|icon| icon.kind == IconKind::Spinner)
            .expect("the walk spins");
        let size_end = width - trailing_width(true) + DETAIL_SIZE_WIDTH;
        assert_eq!(spinner.col + SPINNER_WIDTH, size_end);
    }

    #[test]
    fn test_an_entry_under_file_work_spins_after_its_name() {
        let file = row("notes.txt", EntryKind::File, 0, false);
        for show_details in [true, false] {
            let style = RowStyle {
                show_details,
                working: true,
                width: 60,
                ..RowStyle::default()
            };
            let (spans, icons, _) = entry_row(&file, None, style, SystemTime::UNIX_EPOCH);
            let painted = text(spans);
            let end = painted.find("notes.txt").expect("the name") + "notes.txt".len();
            let after = painted[..end].chars().count();
            let spinner = icons
                .iter()
                .find(|icon| icon.kind == IconKind::Spinner)
                .expect("the work spins");
            assert_eq!(spinner.col, after + 1, "a blank after the name");
            let cells: String = painted
                .chars()
                .skip(after)
                .take(1 + SPINNER_WIDTH)
                .collect();
            assert_eq!(cells.trim(), "", "the spinner draws over blanks");
        }
    }

    #[test]
    fn test_a_directory_walked_again_spins_beside_its_old_total() {
        // Going up to a parent walks again the folders whose totals
        // changed: each shows its old total until the new one lands, and
        // the spinner says which one is being walked.
        let dir = row("src", EntryKind::Dir, 0, false);
        let width = 60;
        for show_details in [true, false] {
            let style = RowStyle {
                show_details,
                show_sizes: true,
                size: Some(2048),
                walking: true,
                width,
                ..RowStyle::default()
            };
            let (spans, icons, _) = entry_row(&dir, None, style, SystemTime::UNIX_EPOCH);
            let painted = text(spans);
            assert!(painted.contains(&format_size(2048)), "got {painted:?}");
            let spinner = icons
                .iter()
                .find(|icon| icon.kind == IconKind::Spinner)
                .expect("the walk again spins");
            let at = painted.find(&format_size(2048)).expect("the old total");
            let total = painted[..at].chars().count();
            assert_eq!(spinner.col + SPINNER_WIDTH + 1, total, "a blank before it");
            let blank = painted
                .chars()
                .nth(spinner.col)
                .expect("the spinner's cell");
            assert_eq!(blank, ' ', "the spinner draws over a blank");

            let resting = RowStyle {
                walking: false,
                ..style
            };
            let (_, icons, _) = entry_row(&dir, None, resting, SystemTime::UNIX_EPOCH);
            assert!(
                icons.iter().all(|icon| icon.kind != IconKind::Spinner),
                "done"
            );
        }
    }

    #[test]
    fn test_a_directory_being_walked_says_so_only_when_sizes_are_on() {
        let dir = row("src", EntryKind::Dir, 0, false);
        let quiet = text(entry_row_only(
            &dir,
            RowStyle::default(),
            SystemTime::UNIX_EPOCH,
        ));
        assert!(quiet.ends_with("src/"), "got {quiet:?}");

        let walking = text(entry_row_only(
            &dir,
            RowStyle {
                show_sizes: true,
                ..RowStyle::default()
            },
            SystemTime::UNIX_EPOCH,
        ));
        assert!(walking.ends_with(WALKING), "got {walking:?}");
    }

    #[test]
    fn test_a_file_shows_its_size_when_sizes_are_on() {
        let mut file = row("doc.txt", EntryKind::File, 0, false);
        file.entry.meta.len = 2048;
        let quiet = text(entry_row_only(
            &file,
            RowStyle::default(),
            SystemTime::UNIX_EPOCH,
        ));
        assert!(quiet.ends_with("doc.txt"), "got {quiet:?}");

        let with_size = text(entry_row_only(
            &file,
            RowStyle {
                show_sizes: true,
                ..RowStyle::default()
            },
            SystemTime::UNIX_EPOCH,
        ));
        assert!(with_size.ends_with("2.0K"), "got {with_size:?}");
    }

    #[test]
    fn test_the_size_and_details_end_at_the_pane_s_right_edge() {
        // At a fixed column they sat mid-pane in a wide one, far from the
        // edge the eye looks to for a number.
        let mut file = row("doc.txt", EntryKind::File, 0, false);
        file.entry.meta.len = 2048;
        let width = 60;
        for show_details in [false, true] {
            let painted = text(entry_row_only(
                &file,
                RowStyle {
                    show_details,
                    show_sizes: true,
                    width,
                    ..RowStyle::default()
                },
                SystemTime::UNIX_EPOCH,
            ));
            assert_eq!(painted.chars().count(), width, "{painted:?}");
            let size_end = painted.find("2.0K").expect("the size") + "2.0K".len();
            let expected = width - trailing_width(show_details) + DETAIL_SIZE_WIDTH;
            assert_eq!(size_end, expected, "{painted:?}");
        }
    }

    #[test]
    fn test_a_long_name_keeps_one_space_before_its_details() {
        // The detail columns are placed against the pane's right edge; a
        // name past where they start must still not run into its own size.
        let width = 40;
        let name = "a".repeat(width + 10);
        let painted = text(entry_row_only(
            &row(&name, EntryKind::File, 0, false),
            RowStyle {
                show_details: true,
                width,
                ..RowStyle::default()
            },
            SystemTime::UNIX_EPOCH,
        ));
        assert!(painted.contains(&format!("{name} ")), "got {painted:?}");
    }

    #[test]
    fn test_an_edited_name_drops_the_kind_suffix_and_draws_no_caret_of_its_own() {
        // The `/` a directory usually wears is decoration, not part of the
        // text being edited: leaving it on would put the caret a column off
        // the name and let a backspace eat a slash that was never really
        // there. The caret is the window's (see `DirEditor::caret`), so the
        // name itself is drawn whole. Regression: a `│` drawn into the name
        // took a column of its own, beside the window's block cursor.
        let dir = row("src", EntryKind::Dir, 0, false);
        let edited = EditedName {
            text: "source".to_string(),
            changed: true,
        };
        let painted = text(
            entry_row(
                &dir,
                Some(&edited),
                RowStyle::default(),
                SystemTime::UNIX_EPOCH,
            )
            .0,
        );
        assert!(
            painted.contains("source") && !painted.contains('│'),
            "got {painted:?}"
        );
        let (prefix, _) = name_prefix(&dir);
        assert_eq!(
            painted.find("source"),
            Some(prefix.len()),
            "where name_col says"
        );
        assert_eq!(name_col(&dir), prefix.chars().count());
        assert!(!painted.contains('/'), "got {painted:?}");
    }

    #[test]
    fn test_an_edited_name_wears_its_color_and_a_pencil_until_it_matches_again() {
        // A pending rename is what the user is about to do, so its color
        // and pencil stand over a mark for an operation; matching again
        // puts the mark's band back.
        let file = row("notes.txt", EntryKind::File, 0, false);
        let marked = RowStyle {
            marked: true,
            ..RowStyle::default()
        };
        let changed = EditedName {
            text: "draft.md".to_string(),
            changed: true,
        };
        let (spans, _, marks) = entry_row(&file, Some(&changed), marked, SystemTime::UNIX_EPOCH);
        assert!(
            spans.iter().any(|span| span.style == Style::Edited),
            "got {spans:?}"
        );
        assert_eq!(marks, [Some(GutterMark::Icon(EDITED))]);

        let same = EditedName {
            text: "notes.txt".to_string(),
            changed: false,
        };
        let (spans, _, marks) = entry_row(&file, Some(&same), marked, SystemTime::UNIX_EPOCH);
        assert_eq!(spans[0].style, Style::Marked, "got {spans:?}");
        assert!(
            spans.iter().all(|span| span.style != Style::Edited),
            "got {spans:?}"
        );
        assert_eq!(marks, [None]);
    }

    #[test]
    fn test_nav_rows_show_no_size_or_details() {
        for name in [HERE, UP] {
            let nav = row(name, EntryKind::Dir, 0, false);
            for (show_details, show_sizes) in [(true, false), (false, true), (true, true)] {
                let (spans, icons, _) = entry_row(
                    &nav,
                    None,
                    RowStyle {
                        show_details,
                        show_sizes,
                        size: Some(2048),
                        walking: true,
                        width: 60,
                        ..RowStyle::default()
                    },
                    SystemTime::UNIX_EPOCH,
                );
                let painted = text(spans);
                assert!(
                    painted.ends_with(&format!("{name}/")),
                    "expected no size or details for {name:?}, got {painted:?}"
                );
                assert!(
                    icons.iter().all(|icon| icon.kind != IconKind::Spinner),
                    "expected no spinner for {name:?}"
                );
            }
        }
    }
}
