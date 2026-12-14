//! Buffers: what a window's tabs show, held apart from the tabs. An editor's
//! buffer is the editor itself, its kind, and when it next wants a tick; a
//! tab on it is a view: which buffer it shows, and what the host keeps of
//! that tab's last frame. A terminal's buffer is kept beside the tabs too
//! (`OpenTabs`), numbered from the same ids.
//!
//! Several tabs may show one buffer, each a view with its own cursor and
//! scroll. The editor holds one view's state at a time, the loaded one; the
//! others keep a copy of theirs, swapped in when their tab is next acted on.

use std::any::Any;
use std::cell::{Cell, Ref, RefCell};
use std::collections::HashMap;
use std::time::Instant;

use winter_emulator::Grid;

use winter_model::editor::{Editor, Page};
use winter_model::layout::TabId;
use winter_model::paint::{IconKind, Point};
use winter_model::path::abbreviate_home;
use winter_text::DIRTY_MARK;

use super::EditorKind;
use super::column::RowCursor;

// ========================================================================
// Data Structures
// ========================================================================

/// Which buffer, among a window's: an editor's or a terminal's.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(in crate::window) struct BufferId(pub(in crate::window) u64);

/// What runs work and hears what comes of it: a buffer, shown or buried,
/// whichever tab shows it, or a page, which has no buffer and goes with its
/// tab. Jobs, builds, a tab's name, and the busy spinner are kept by it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(in crate::window) enum Owner {
    Buffer(BufferId),
    Page(TabId),
}

/// One editor and what goes with it whichever tab shows it.
pub(in crate::window) struct EditorBuffer {
    /// When it was buried, by the window's count of burials: `None` while
    /// a tab shows it.
    pub(in crate::window) buried_at: Option<u64>,
    /// Behind a cell, so the window's tree can load a view in it and draw
    /// it through a shared borrow of the window.
    pub(in crate::window) editor: RefCell<Box<dyn Editor>>,
    /// The view its last tab left when it was buried, to come back in.
    pub(in crate::window) kept: Option<TabView>,
    pub(in crate::window) kind: EditorKind,
    /// The tab whose view state the editor holds now.
    pub(in crate::window) loaded: Cell<Option<TabId>>,
    /// The earliest tick the editor has asked for since its last one. Kept
    /// rather than asked for anew, since an editor reckons from its own clock: a
    /// tick wanted "at once" or "a moment from now", asked for again on every
    /// pass, would stay just ahead of the loop for ever.
    pub(in crate::window) tick_at: Option<Instant>,
}

/// Every editor's buffer of a window, by id, and the ids every buffer is
/// numbered from.
#[derive(Default)]
pub(in crate::window) struct Buffers {
    buffers: HashMap<BufferId, EditorBuffer>,
    /// How many buffers have been buried, the last burial's stamp.
    burials: u64,
    next_id: u64,
}

/// What an editor tab keeps of its own: the buffer it shows, and its view.
pub(in crate::window) struct EditorTab {
    pub(in crate::window) buffer: BufferId,
    /// This view's state, kept here while another view of the buffer is
    /// loaded in its editor; `None` while this one is, or before it ever was.
    pub(in crate::window) state: RefCell<Option<Box<dyn Any>>>,
    pub(in crate::window) view: TabView,
}

/// What a tab Winter draws keeps of its own, page or editor: the host's
/// state of the tab's last frame.
pub(in crate::window) struct TabView {
    /// The column cursor on the editor's cursor row.
    pub(in crate::window) column: RowCursor,
    /// The row the editor last banded as its cursor line, so a text cursor
    /// starts where the user was already looking.
    pub(in crate::window) cursor_line: Option<usize>,
    /// The screen rows the last frame skipped, which a click on the pane is
    /// counted past before the editor hears of it.
    pub(in crate::window) skipped: ScreenSkip,
    /// The grid the editor was last painted into, retained so that selecting
    /// over the tab reads what is on screen: an editor has no terminal grid of
    /// its own to resolve a selection against.
    pub(in crate::window) painted: Option<Grid>,
    /// Whether a key reached the editor since it was last painted, so a view
    /// that moved at the paint is known to have moved for the keyboard.
    pub(in crate::window) keyed: bool,
    /// Where the editor was scrolled to at its last paint, as its scrollbar
    /// counts.
    pub(in crate::window) painted_offset: Option<usize>,
    /// Whether rows wider than the pane wrap onto the next, for this tab
    /// alone: `M-z` turns it off and on again where it is pressed.
    pub(in crate::window) wrap: bool,
}

/// Where a frame left screen rows of one of its rows unpainted: from which
/// screen row of the pane the rest come up by how many. An editor counts a
/// click's row as though nothing were skipped, so the host puts them back.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::window) struct ScreenSkip {
    /// The pane's screen row the skipped row paints from.
    from: usize,
    /// How many of its screen rows are not painted.
    rows: usize,
}

/// A tab Winter draws, as read: its page (an editor's, for an editor tab),
/// its view, and the buffer an editor tab shows.
pub(in crate::window) struct PageRef<'a> {
    pub(in crate::window) buffer: Option<BufferId>,
    pub(in crate::window) kind: EditorKind,
    pub(in crate::window) page: Ref<'a, dyn Page + 'static>,
    pub(in crate::window) tick_at: Option<Instant>,
    pub(in crate::window) view: &'a TabView,
}

/// A tab Winter draws, to change.
pub(in crate::window) struct PageMut<'a> {
    pub(in crate::window) kind: EditorKind,
    pub(in crate::window) page: &'a mut (dyn Page + 'static),
    pub(in crate::window) tick_at: &'a mut Option<Instant>,
    pub(in crate::window) view: &'a mut TabView,
}

// ========================================================================
// Buffers
// ========================================================================

impl Buffers {
    /// A new buffer's id, an editor's or a terminal's.
    pub(in crate::window) fn next_id(&mut self) -> BufferId {
        let id = BufferId(self.next_id);
        self.next_id += 1;
        id
    }

    /// The stamp of a burial now, later than every one before.
    pub(in crate::window) fn burial(&mut self) -> u64 {
        self.burials += 1;
        self.burials
    }

    /// Hold `editor`, of `kind`, as a new buffer.
    pub(in crate::window) fn insert(
        &mut self,
        kind: EditorKind,
        editor: Box<dyn Editor>,
    ) -> BufferId {
        let id = self.next_id();
        let buffer = EditorBuffer {
            buried_at: None,
            editor: RefCell::new(editor),
            kept: None,
            kind,
            loaded: Cell::new(None),
            tick_at: None,
        };
        self.buffers.insert(id, buffer);
        id
    }

    pub(in crate::window) fn get(&self, id: BufferId) -> Option<&EditorBuffer> {
        self.buffers.get(&id)
    }

    pub(in crate::window) fn get_mut(&mut self, id: BufferId) -> Option<&mut EditorBuffer> {
        self.buffers.get_mut(&id)
    }

    /// Let buffer `id` go, handing it back.
    pub(in crate::window) fn remove(&mut self, id: BufferId) -> Option<EditorBuffer> {
        self.buffers.remove(&id)
    }

    /// Every buffer, in no particular order.
    pub(in crate::window) fn iter(&self) -> impl Iterator<Item = (BufferId, &EditorBuffer)> {
        self.buffers.iter().map(|(id, buffer)| (*id, buffer))
    }

    /// Every buffer, to change, in no particular order.
    pub(in crate::window) fn iter_mut(
        &mut self,
    ) -> impl Iterator<Item = (BufferId, &mut EditorBuffer)> {
        self.buffers.iter_mut().map(|(id, buffer)| (*id, buffer))
    }
}

// ========================================================================
// EditorTab
// ========================================================================

impl EditorTab {
    /// A tab showing `buffer` in `view`.
    pub(in crate::window) fn new(buffer: BufferId, view: TabView) -> Self {
        Self {
            buffer,
            state: RefCell::new(None),
            view,
        }
    }

    /// Another view of the same buffer, wrapping as this one does.
    pub(in crate::window) fn another(&self) -> Self {
        Self::new(self.buffer, self.view.another())
    }
}

// ========================================================================
// TabView
// ========================================================================

impl TabView {
    /// A view that has not been painted yet.
    pub(in crate::window) fn new() -> Self {
        Self {
            column: RowCursor::default(),
            cursor_line: None,
            keyed: false,
            painted: None,
            painted_offset: None,
            skipped: ScreenSkip::default(),
            wrap: true,
        }
    }

    /// Set the view's column cursor.
    pub(in crate::window) fn with_column(mut self, column: RowCursor) -> Self {
        self.column = column;
        self
    }

    /// `at`, a cell of the pane's content, as the editor counts it: past the
    /// screen rows the frame skipped.
    pub(in crate::window) fn editor_point(&self, at: Point) -> Point {
        self.skipped.editor_point(at)
    }

    /// A fresh view, wrapping as this one does.
    fn another(&self) -> Self {
        Self {
            wrap: self.wrap,
            ..Self::new()
        }
    }
}

// ========================================================================
// ScreenSkip
// ========================================================================

impl ScreenSkip {
    /// `rows` screen rows skipped of the row painting from screen row
    /// `from`; none where that row is not painted at all.
    pub(in crate::window) fn new(from: Option<usize>, rows: usize) -> Self {
        match from {
            Some(from) => Self { from, rows },
            None => Self::default(),
        }
    }

    /// `at`, a cell of the pane, as the editor counts it.
    pub(in crate::window) fn editor_point(&self, at: Point) -> Point {
        match at.row >= self.from {
            true => Point {
                row: at.row + self.rows,
                ..at
            },
            false => at,
        }
    }
}

// ========================================================================
// PageRef
// ========================================================================

impl<'a> PageRef<'a> {
    /// Editor tab `tab`, showing `buffer`.
    pub(in crate::window) fn of_editor(tab: &'a EditorTab, buffer: &'a EditorBuffer) -> Self {
        Self::of_buffer(tab.buffer, buffer, &tab.view)
    }

    /// Buffer `id`, `buffer`, in `view`: a tab's, or the one it was buried in.
    pub(in crate::window) fn of_buffer(
        id: BufferId,
        buffer: &'a EditorBuffer,
        view: &'a TabView,
    ) -> Self {
        Self {
            buffer: Some(id),
            kind: buffer.kind,
            page: Ref::map(buffer.editor.borrow(), |editor| {
                editor.as_ref() as &dyn Page
            }),
            tick_at: buffer.tick_at,
            view,
        }
    }

    /// Page `page` of `kind`, in `view`.
    pub(in crate::window) fn of_page(
        kind: EditorKind,
        page: Ref<'a, dyn Page + 'static>,
        tick_at: Option<Instant>,
        view: &'a TabView,
    ) -> Self {
        Self {
            buffer: None,
            kind,
            page,
            tick_at,
            view,
        }
    }

    /// Which kind of editor this is.
    pub(in crate::window) fn kind(&self) -> EditorKind {
        self.kind
    }

    /// The icon a pane strip draws before the tab's title.
    pub(in crate::window) fn tab_icon(&self) -> IconKind {
        tab_icon(self.kind, &*self.page)
    }

    /// How a pane strip names the tab: just the editor's title, since the icon
    /// before it already says which kind of editor it is (an editor's file
    /// type, `dir`'s folder).
    pub(in crate::window) fn tab_label(&self) -> String {
        self.page.title()
    }
}

// ========================================================================
// PageMut
// ========================================================================

impl<'a> PageMut<'a> {
    /// Editor tab `tab`, showing `buffer`, to change.
    pub(in crate::window) fn of_editor(
        tab: &'a mut EditorTab,
        buffer: &'a mut EditorBuffer,
    ) -> Self {
        Self {
            kind: buffer.kind,
            page: buffer.editor.get_mut().as_mut(),
            tick_at: &mut buffer.tick_at,
            view: &mut tab.view,
        }
    }

    /// A buried editor, `editor` of `kind`, in the view it was buried in.
    pub(in crate::window) fn of_buffer(
        editor: &'a mut Box<dyn Editor>,
        kind: EditorKind,
        tick_at: &'a mut Option<Instant>,
        view: &'a mut TabView,
    ) -> Self {
        Self {
            kind,
            page: editor.as_mut(),
            tick_at,
            view,
        }
    }

    /// Page `page` of `kind`, in `view`, to change.
    pub(in crate::window) fn of_page(
        kind: EditorKind,
        page: &'a mut (dyn Page + 'static),
        tick_at: &'a mut Option<Instant>,
        view: &'a mut TabView,
    ) -> Self {
        Self {
            kind,
            page,
            tick_at,
            view,
        }
    }

    /// Which kind of editor this is.
    pub(in crate::window) fn kind(&self) -> EditorKind {
        self.kind
    }

    /// The icon a pane strip or header draws for this editor.
    pub(in crate::window) fn tab_icon(&self) -> IconKind {
        tab_icon(self.kind, self.page)
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// The icon an editor's tab draws: what the editor says it is showing (an
/// editor's file), else its kind's own.
pub(in crate::window) fn tab_icon(kind: EditorKind, page: &dyn Page) -> IconKind {
    page.icon()
        .unwrap_or(IconKind::Editor { kind: kind.name() })
}

/// How a row of the buffer list names one buffer: the full path of the file
/// or directory it is showing, else its kind and what it is showing and the
/// directory it is looking at, then a mark when it is holding edits that are
/// on no disk. The path is what tells two files of the same name apart, and
/// what makes either findable by the tree it sits in.
pub(in crate::window) fn buffer_label(kind: EditorKind, editor: &dyn Editor) -> String {
    let place = shown_path(editor);
    // A saved list is named by the picker it came from, which its title
    // says whole: no kind of its own to put in front.
    let saved = (kind == EditorKind::List).then(|| editor.title());
    let mut label = place.or(saved).unwrap_or_else(|| {
        let mut label = editor_label(kind, &editor.title());
        if let Some(dir) = editor.cwd() {
            label.push_str("  ");
            label.push_str(&dir.display().to_string());
        }
        label
    });
    if editor.is_dirty() {
        label.push_str(DIRTY_MARK);
    }
    label
}

/// The full path of the file or directory `editor` is showing, the home
/// directory written `~`, as the pickers listing files and tabs show it.
/// `None` for an editor showing no place on disk.
pub(in crate::window) fn shown_path(editor: &dyn Editor) -> Option<String> {
    editor
        .snapshot()
        .map(|target| abbreviate_home(&target.path))
}

/// How an editor is named away from the editor itself: the kind it was opened
/// as and what it is showing. A title that merely restates the kind's name
/// ("Keyboard Shortcuts") is left to stand on its own rather than doubled up.
fn editor_label(kind: EditorKind, title: &str) -> String {
    let name = kind.name();
    let named = title
        .get(..name.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(name));
    match named {
        true => title.to_string(),
        false => format!("{name}: {title}"),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_click_below_skipped_screen_rows_is_counted_past_them() {
        // Two screen rows of the row painting from screen row one skipped: a
        // click on the heading above stays, one on the row or below it is
        // what the editor laid out two rows further down.
        let skip = ScreenSkip::new(Some(1), 2);
        let at = |row| Point {
            col: 3,
            drag: false,
            row,
        };
        assert_eq!(skip.editor_point(at(0)), at(0));
        assert_eq!(skip.editor_point(at(1)), at(3));
        assert_eq!(skip.editor_point(at(4)), at(6));
        assert_eq!(
            ScreenSkip::new(None, 2).editor_point(at(4)),
            at(4),
            "nothing skipped where the row is not painted"
        );
    }
}
