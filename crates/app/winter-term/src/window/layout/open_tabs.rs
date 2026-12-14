//! Every open tab and every buffer the tabs show. A tab is a terminal's
//! view, a page Winter paints itself, or a view of an editor; an editor's
//! buffer may be shown by several tabs, a terminal's by one at a most. A
//! buffer no tab shows is buried. The layout says where a tab sits; this
//! says what it is and what it shows.

use std::cell::{Ref, RefCell, RefMut};
use std::collections::{HashMap, HashSet};

use std::time::Instant;

use winter_model::editor::{Editor, Page};
use winter_model::guard::{guard_editor, guard_page};
use winter_model::layout::TabId;
use winter_model::mode::Mode;
use winter_terminal::session::Terminal;

use crate::window::editor::EditorKind;
use crate::window::editor::buffers::{
    BufferId, Buffers, EditorBuffer, EditorTab, Owner, PageMut, PageRef, TabView,
};
use crate::window::editor::column::RowCursor;
use crate::window::terminal::prompt_edit::PromptShadow;

// ========================================================================
// Data Structures
// ========================================================================

/// The tabs of the window, by id, and the buffers they show. Asking for one
/// kind of a tab of another answers `None`; an editor is a page too, and
/// answers as one.
#[derive(Default)]
pub(in crate::window) struct OpenTabs {
    /// The editors' buffers, and the ids every buffer is numbered from.
    buffers: Buffers,
    tabs: HashMap<TabId, Tab>,
    /// The terminals' buffers.
    terminals: HashMap<BufferId, TerminalBuffer>,
}

/// What one tab holds. A page or an editor's view is boxed: each is several
/// hundred bytes or more, and a tab is only ever reached through the map.
pub(in crate::window) enum Tab {
    /// A view of an editor's buffer: a file, a listing, the git view.
    Editor(Box<EditorTab>),
    /// A page Winter paints of its own state: its settings, its keys.
    Page(Box<PageTab>),
    /// The one view of a terminal's buffer.
    Terminal(BufferId),
}

/// A page tab: the page, which goes when the tab does, and its view.
pub(in crate::window) struct PageTab {
    kind: EditorKind,
    /// Behind a cell, so the window's tree can draw it through a shared
    /// borrow of the window.
    page: RefCell<Box<dyn Page>>,
    /// The earliest tick the page has asked for since its last one, kept as
    /// a buffer's is.
    tick_at: Option<Instant>,
    view: TabView,
}

/// A terminal's buffer: the terminal, and the state Winter keeps beside it,
/// which stays while it is buried and goes when it is killed. One tab at a
/// time shows it, since its program draws for one screen size.
pub(in crate::window) struct TerminalBuffer {
    /// When it was buried, by the window's count of burials: `None` while
    /// its tab shows it.
    buried_at: Option<u64>,
    /// The blocks folded down to their first line, by index.
    pub(in crate::window) folded_blocks: HashSet<usize>,
    /// Where its keystrokes go.
    pub(in crate::window) mode: Mode,
    /// The Normal and Visual traversal cursor, while it has one.
    pub(in crate::window) nav_cursor: Option<(usize, usize)>,
    /// Whether the last key forwarded in Insert was Tab, so the shell may be
    /// mid its own completion (zsh's menu-select, say). Lets a bare Escape
    /// in Normal, with nothing of Winter's to cancel, reach the PTY and close
    /// it: see `escape_forwarded_to_pty`.
    pub(in crate::window) pending_tab_completion: bool,
    /// The model of the editable prompt line behind `C-/` undo and
    /// `C-\` redo, made on the first key typed at the prompt.
    pub(in crate::window) prompt_shadow: Option<PromptShadow>,
    pub(in crate::window) terminal: Terminal,
    /// The tab showing it, `None` while it is buried.
    viewer: Option<TabId>,
}

/// A buffer let go of, its tabs closed with it.
pub(in crate::window) enum Released {
    Editor(Box<EditorBuffer>),
    Terminal(Box<TerminalBuffer>),
}

// ========================================================================
// OpenTabs Implementations
// ========================================================================

impl OpenTabs {
    // --------------------------------------------------------------------
    // Terminals
    // --------------------------------------------------------------------

    /// Open `terminal` as a buffer of its own, shown by tab `id`, in the
    /// default mode.
    pub(in crate::window) fn insert_terminal(&mut self, id: TabId, terminal: Terminal) -> BufferId {
        let buffer = self.buffers.next_id();
        let held = TerminalBuffer {
            buried_at: None,
            folded_blocks: HashSet::new(),
            mode: Mode::default(),
            nav_cursor: None,
            pending_tab_completion: false,
            prompt_shadow: None,
            terminal,
            viewer: Some(id),
        };
        self.terminals.insert(buffer, held);
        self.tabs.insert(id, Tab::Terminal(buffer));
        buffer
    }

    /// The terminal tab `id` shows.
    pub(in crate::window) fn terminal(&self, id: &TabId) -> Option<&Terminal> {
        self.terminal_buffer(id).map(|held| &held.terminal)
    }

    /// The terminal tab `id` shows, to change.
    pub(in crate::window) fn terminal_mut(&mut self, id: &TabId) -> Option<&mut Terminal> {
        self.terminal_buffer_mut(id).map(|held| &mut held.terminal)
    }

    /// The buffer of the terminal tab `id` shows.
    pub(in crate::window) fn terminal_buffer(&self, id: &TabId) -> Option<&TerminalBuffer> {
        match self.tabs.get(id) {
            Some(Tab::Terminal(buffer)) => self.terminals.get(buffer),
            Some(Tab::Editor(_) | Tab::Page(_)) | None => None,
        }
    }

    /// The same, to change.
    pub(in crate::window) fn terminal_buffer_mut(
        &mut self,
        id: &TabId,
    ) -> Option<&mut TerminalBuffer> {
        match self.tabs.get(id) {
            Some(Tab::Terminal(buffer)) => self.terminals.get_mut(buffer),
            Some(Tab::Editor(_) | Tab::Page(_)) | None => None,
        }
    }

    /// Terminal buffer `buffer`, shown or buried, with what is kept beside
    /// it.
    pub(in crate::window) fn terminal_buffer_of(
        &self,
        buffer: BufferId,
    ) -> Option<&TerminalBuffer> {
        self.terminals.get(&buffer)
    }

    /// Terminal buffer `buffer`'s terminal, shown or buried.
    pub(in crate::window) fn terminal_of(&self, buffer: BufferId) -> Option<&Terminal> {
        self.terminals.get(&buffer).map(|held| &held.terminal)
    }

    /// The same, to change.
    pub(in crate::window) fn terminal_of_mut(&mut self, buffer: BufferId) -> Option<&mut Terminal> {
        self.terminals
            .get_mut(&buffer)
            .map(|held| &mut held.terminal)
    }

    /// Whether tab `id` is a terminal.
    pub(in crate::window) fn is_terminal(&self, id: &TabId) -> bool {
        self.terminal_buffer(id).is_some()
    }

    /// Whether buffer `buffer` is a terminal's.
    pub(in crate::window) fn is_terminal_buffer(&self, buffer: BufferId) -> bool {
        self.terminals.contains_key(&buffer)
    }

    /// Every terminal, shown or buried, by its buffer, in no particular
    /// order.
    pub(in crate::window) fn terminals(&self) -> impl Iterator<Item = (BufferId, &Terminal)> {
        self.terminals
            .iter()
            .map(|(buffer, held)| (*buffer, &held.terminal))
    }

    /// Every terminal, to change.
    pub(in crate::window) fn terminals_mut(
        &mut self,
    ) -> impl Iterator<Item = (BufferId, &mut Terminal)> {
        self.terminals
            .iter_mut()
            .map(|(buffer, held)| (*buffer, &mut held.terminal))
    }

    /// Every terminal a tab shows, by that tab, as a session snapshot takes
    /// them.
    pub(in crate::window) fn terminal_map(&self) -> HashMap<TabId, &Terminal> {
        self.terminals
            .values()
            .filter_map(|held| Some((held.viewer?, &held.terminal)))
            .collect()
    }

    /// Let every terminal go, with the tabs showing them, leaving the
    /// editors.
    pub(in crate::window) fn clear_terminals(&mut self) {
        self.terminals.clear();
        self.tabs.retain(|_, tab| !matches!(tab, Tab::Terminal(_)));
    }

    /// Where tab `id`'s keystrokes go, or `None` for an editor, which takes
    /// its own keys rather than being in a mode.
    pub(in crate::window) fn mode(&self, id: &TabId) -> Option<Mode> {
        self.terminal_buffer(id).map(|held| held.mode)
    }

    /// Put terminal tab `id` in `mode`. An editor has no mode to set.
    pub(in crate::window) fn set_mode(&mut self, id: &TabId, mode: Mode) {
        if let Some(held) = self.terminal_buffer_mut(id) {
            held.mode = mode;
        }
    }

    /// Terminal tab `id`'s traversal cursor, if it has one.
    pub(in crate::window) fn nav_cursor(&self, id: &TabId) -> Option<(usize, usize)> {
        self.terminal_buffer(id).and_then(|held| held.nav_cursor)
    }

    /// Set or drop terminal tab `id`'s traversal cursor. An editor keeps a
    /// cursor of its own.
    pub(in crate::window) fn set_nav_cursor(&mut self, id: &TabId, cursor: Option<(usize, usize)>) {
        if let Some(held) = self.terminal_buffer_mut(id) {
            held.nav_cursor = cursor;
        }
    }

    /// Terminal tab `id`'s prompt model, once a key has been typed there.
    pub(in crate::window) fn prompt_shadow_mut(&mut self, id: &TabId) -> Option<&mut PromptShadow> {
        self.terminal_buffer_mut(id)
            .and_then(|held| held.prompt_shadow.as_mut())
    }

    // --------------------------------------------------------------------
    // Editors
    // --------------------------------------------------------------------

    /// Open `editor`, of `kind`, as tab `id`: a buffer of its own, and the
    /// tab a view of it.
    pub(in crate::window) fn insert_editor(
        &mut self,
        id: TabId,
        kind: EditorKind,
        editor: Box<dyn Editor>,
    ) -> BufferId {
        // Run under the guard, so a panic in the editor stops it, not the
        // window.
        let view = first_view(editor.picks_rows());
        let buffer = self.buffers.insert(kind, guard_editor(editor));
        if let Some(held) = self.buffers.get_mut(buffer) {
            held.loaded.set(Some(id));
        }
        self.tabs
            .insert(id, Tab::Editor(Box::new(EditorTab::new(buffer, view))));
        buffer
    }

    /// Hold `editor`, of `kind`, as a buffer no tab shows yet: buried from
    /// the start, as a build run in the background is.
    pub(in crate::window) fn insert_buried_editor(
        &mut self,
        kind: EditorKind,
        editor: Box<dyn Editor>,
    ) -> BufferId {
        let view = first_view(editor.picks_rows());
        let buffer = self.buffers.insert(kind, guard_editor(editor));
        let stamp = self.buffers.burial();
        if let Some(held) = self.buffers.get_mut(buffer) {
            held.kept = Some(view);
            held.buried_at = Some(stamp);
        }
        buffer
    }

    /// Open `page`, of `kind`, as tab `id`.
    pub(in crate::window) fn insert_page(
        &mut self,
        id: TabId,
        kind: EditorKind,
        page: Box<dyn Page>,
    ) {
        let view = first_view(page.picks_rows());
        let tab = PageTab {
            kind,
            page: RefCell::new(guard_page(page)),
            tick_at: None,
            view,
        };
        self.tabs.insert(id, Tab::Page(Box::new(tab)));
    }

    /// The page tab `id` shows: its own, or its editor's.
    pub(in crate::window) fn page(&self, id: &TabId) -> Option<PageRef<'_>> {
        match self.tabs.get(id)? {
            Tab::Editor(tab) => Some(PageRef::of_editor(tab, self.buffers.get(tab.buffer)?)),
            Tab::Page(tab) => Some(PageRef::of_page(
                tab.kind,
                Ref::map(tab.page.borrow(), |page| page.as_ref()),
                tab.tick_at,
                &tab.view,
            )),
            Tab::Terminal(_) => None,
        }
    }

    /// The same, to change, with an editor tab's view loaded in its editor.
    pub(in crate::window) fn page_mut(&mut self, id: &TabId) -> Option<PageMut<'_>> {
        self.load_view(*id);
        match self.tabs.get_mut(id)? {
            Tab::Editor(tab) => {
                let buffer = self.buffers.get_mut(tab.buffer)?;
                Some(PageMut::of_editor(tab, buffer))
            }
            Tab::Page(tab) => Some(PageMut::of_page(
                tab.kind,
                tab.page.get_mut().as_mut(),
                &mut tab.tick_at,
                &mut tab.view,
            )),
            Tab::Terminal(_) => None,
        }
    }

    /// Editor buffer `buffer` as a page: in the view of the first tab
    /// showing it, or the one it was buried in.
    pub(in crate::window) fn buffer_page(&self, buffer: BufferId) -> Option<PageRef<'_>> {
        if let Some(tab) = self.views_of_buffer(buffer).first() {
            return self.page(tab);
        }
        let held = self.buffers.get(buffer)?;
        Some(PageRef::of_buffer(buffer, held, held.kept.as_ref()?))
    }

    /// Make editor tab `id`'s view the one its buffer's editor holds, keeping
    /// a copy of the view held before in that view's own tab.
    pub(in crate::window) fn load_view(&self, id: TabId) {
        let Some(Tab::Editor(tab)) = self.tabs.get(&id) else {
            return;
        };
        let Some(buffer) = self.buffers.get(tab.buffer) else {
            return;
        };
        if buffer.loaded.get() == Some(id) {
            return;
        }
        let mut editor = buffer.editor.borrow_mut();
        if let Some(Tab::Editor(before)) = buffer.loaded.get().and_then(|tab| self.tabs.get(&tab)) {
            *before.state.borrow_mut() = editor.save_view();
        }
        if let Some(state) = tab.state.borrow_mut().take() {
            editor.restore_view(state);
        }
        buffer.loaded.set(Some(id));
    }

    /// Tab `id`'s page to draw, through a shared borrow, as the window's
    /// tree draws: an editor tab's view loaded in its editor first.
    pub(in crate::window) fn page_to_draw(&self, id: &TabId) -> Option<RefMut<'_, dyn Page>> {
        match self.tabs.get(id)? {
            Tab::Editor(tab) => {
                self.load_view(*id);
                let buffer = self.buffers.get(tab.buffer)?;
                Some(RefMut::map(buffer.editor.borrow_mut(), |editor| {
                    editor.as_mut() as &mut dyn Page
                }))
            }
            Tab::Page(tab) => Some(RefMut::map(tab.page.borrow_mut(), |page| page.as_mut())),
            Tab::Terminal(_) => None,
        }
    }

    /// Open tab `id` as another view of the buffer editor tab `of` shows,
    /// starting where that view is. Returns whether `of` was an editor tab.
    pub(in crate::window) fn add_view(&mut self, id: TabId, of: &TabId) -> bool {
        let Some(tab) = self.editor_tab(of) else {
            return false;
        };
        let tab = tab.another();
        self.tabs.insert(id, Tab::Editor(Box::new(tab)));
        true
    }

    /// Every editor tab showing the buffer tab `id` shows, `id` among them.
    pub(in crate::window) fn views_of(&self, id: &TabId) -> Vec<TabId> {
        match self.editor_tab(id) {
            Some(tab) => self.views_of_buffer(tab.buffer),
            None => Vec::new(),
        }
    }

    /// Every tab showing buffer `buffer`, oldest first.
    pub(in crate::window) fn views_of_buffer(&self, buffer: BufferId) -> Vec<TabId> {
        let mut views: Vec<TabId> = self
            .tabs
            .iter()
            .filter(|(_, tab)| tab_shows(tab, buffer))
            .map(|(tab, _)| *tab)
            .collect();
        views.sort_by_key(|tab| tab.0);
        views
    }

    /// Whether tab `id` is open, of any kind.
    pub(in crate::window) fn has(&self, id: &TabId) -> bool {
        self.tabs.contains_key(id)
    }

    /// Whether tab `id` is one Winter paints: a page or an editor.
    pub(in crate::window) fn is_page(&self, id: &TabId) -> bool {
        matches!(self.tabs.get(id), Some(Tab::Editor(_) | Tab::Page(_)))
    }

    /// Every tab Winter paints, page or editor, in no particular order.
    pub(in crate::window) fn pages(&self) -> impl Iterator<Item = (&TabId, PageRef<'_>)> {
        self.tabs.iter().filter_map(|(id, tab)| match tab {
            Tab::Editor(tab) => self
                .buffers
                .get(tab.buffer)
                .map(|buffer| (id, PageRef::of_editor(tab, buffer))),
            Tab::Page(tab) => Some((
                id,
                PageRef::of_page(
                    tab.kind,
                    Ref::map(tab.page.borrow(), |page| page.as_ref()),
                    tab.tick_at,
                    &tab.view,
                ),
            )),
            Tab::Terminal(_) => None,
        })
    }

    /// Every page tab's page, to change: those holding no buffer, which
    /// [`Self::buffers_mut`] does not reach.
    pub(in crate::window) fn own_pages_mut(&mut self) -> impl Iterator<Item = &mut Box<dyn Page>> {
        self.page_ticks_mut().map(|(page, _)| page)
    }

    /// The same, each with the tick it is kept to, as a buffer's is.
    pub(in crate::window) fn page_ticks_mut(
        &mut self,
    ) -> impl Iterator<Item = (&mut Box<dyn Page>, &mut Option<Instant>)> {
        self.tabs.values_mut().filter_map(|tab| match tab {
            Tab::Page(tab) => Some((tab.page.get_mut(), &mut tab.tick_at)),
            Tab::Editor(_) | Tab::Terminal(_) => None,
        })
    }

    /// Every editor's buffer, to change, whichever tabs show it.
    pub(in crate::window) fn buffers_mut(&mut self) -> impl Iterator<Item = &mut EditorBuffer> {
        self.buffers.iter_mut().map(|(_, buffer)| buffer)
    }

    /// Every editor's buffer by id, shown or buried.
    pub(in crate::window) fn editor_buffers(
        &self,
    ) -> impl Iterator<Item = (BufferId, &EditorBuffer)> {
        self.buffers.iter()
    }

    /// Tab `id`, when it is an editor.
    fn editor_tab(&self, id: &TabId) -> Option<&EditorTab> {
        match self.tabs.get(id) {
            Some(Tab::Editor(tab)) => Some(tab.as_ref()),
            Some(Tab::Page(_) | Tab::Terminal(_)) | None => None,
        }
    }

    // --------------------------------------------------------------------
    // Buffers: shown, buried, killed
    // --------------------------------------------------------------------

    /// The buffer tab `id` shows: an editor's or a terminal's. `None` for a
    /// page, which shows none.
    pub(in crate::window) fn buffer_of(&self, id: &TabId) -> Option<BufferId> {
        match self.tabs.get(id)? {
            Tab::Editor(tab) => Some(tab.buffer),
            Tab::Terminal(buffer) => Some(*buffer),
            Tab::Page(_) => None,
        }
    }

    /// A tab showing buffer `buffer`: a terminal's one, or the first of an
    /// editor's. `None` while it is buried.
    pub(in crate::window) fn tab_of(&self, buffer: BufferId) -> Option<TabId> {
        match self.terminals.get(&buffer) {
            Some(held) => held.viewer,
            None => self.views_of_buffer(buffer).first().copied(),
        }
    }

    /// What tab `id` runs its work as: the buffer it shows, or the page it
    /// is.
    pub(in crate::window) fn owner_of(&self, id: &TabId) -> Option<Owner> {
        match self.tabs.get(id)? {
            Tab::Page(_) => Some(Owner::Page(*id)),
            Tab::Editor(_) | Tab::Terminal(_) => self.buffer_of(id).map(Owner::Buffer),
        }
    }

    /// A tab showing `owner`: the page's own, or one showing the buffer.
    /// `None` for a buried buffer, or for something gone.
    pub(in crate::window) fn owner_tab(&self, owner: Owner) -> Option<TabId> {
        match owner {
            Owner::Page(tab) => self.tabs.contains_key(&tab).then_some(tab),
            Owner::Buffer(buffer) => self.tab_of(buffer),
        }
    }

    /// `owner` as a page: the page, or the editor of the buffer, in the
    /// view of a tab showing it or the one it was buried in. `None` for a
    /// terminal, which is no page.
    pub(in crate::window) fn owner_page(&self, owner: Owner) -> Option<PageRef<'_>> {
        match owner {
            Owner::Page(tab) => self.page(&tab),
            Owner::Buffer(buffer) => self.buffer_page(buffer),
        }
    }

    /// The same, to change, with a showing tab's view loaded in its editor.
    pub(in crate::window) fn owner_page_mut(&mut self, owner: Owner) -> Option<PageMut<'_>> {
        if let Some(tab) = self.owner_tab(owner) {
            return self.page_mut(&tab);
        }
        let Owner::Buffer(buffer) = owner else {
            return None;
        };
        let held = self.buffers.get_mut(buffer)?;
        let view = held.kept.get_or_insert_with(TabView::new);
        Some(PageMut::of_buffer(
            held.editor.get_mut(),
            held.kind,
            &mut held.tick_at,
            view,
        ))
    }

    /// Whether buffer `buffer` is buried: held, and shown by no tab.
    pub(in crate::window) fn is_buried(&self, buffer: BufferId) -> bool {
        match self.terminals.get(&buffer) {
            Some(held) => held.buried_at.is_some(),
            None => self
                .buffers
                .get(buffer)
                .is_some_and(|held| held.buried_at.is_some()),
        }
    }

    /// The buffers no tab shows, editors' and terminals', the most recently
    /// buried last.
    pub(in crate::window) fn buried(&self) -> Vec<BufferId> {
        let editors = self
            .buffers
            .iter()
            .filter_map(|(id, held)| Some((held.buried_at?, id)));
        let terminals = self
            .terminals
            .iter()
            .filter_map(|(id, held)| Some((held.buried_at?, *id)));
        let mut buried: Vec<(u64, BufferId)> = editors.chain(terminals).collect();
        buried.sort();
        buried.into_iter().map(|(_, id)| id).collect()
    }

    /// Close tab `id`, burying its buffer when no other tab shows it: an
    /// editor's lets go of what it can build again and keeps the view it was
    /// left in; a terminal's program runs on, its output still read. A page
    /// goes with its tab. Returns the buffer it showed.
    pub(in crate::window) fn bury(&mut self, id: TabId) -> Option<BufferId> {
        match self.tabs.remove(&id)? {
            Tab::Page(_) => None,
            Tab::Terminal(buffer) => {
                let stamp = self.buffers.burial();
                if let Some(held) = self.terminals.get_mut(&buffer) {
                    held.viewer = None;
                    held.buried_at = Some(stamp);
                }
                Some(buffer)
            }
            Tab::Editor(tab) => {
                let buffer = tab.buffer;
                let shown = !self.views_of_buffer(buffer).is_empty();
                let stamp = (!shown).then(|| self.buffers.burial());
                let held = self.buffers.get_mut(buffer)?;
                let loaded = held.loaded.get() == Some(id);
                if loaded {
                    held.loaded.set(None);
                }
                if let Some(stamp) = stamp {
                    let EditorTab { state, view, .. } = *tab;
                    // The buffer comes back in the view it was buried in: the
                    // one its editor holds, or this tab's own, loaded now.
                    if let Some(state) = state.into_inner().filter(|_| !loaded) {
                        held.editor.get_mut().restore_view(state);
                    }
                    held.kept = Some(TabView {
                        painted: None,
                        ..view
                    });
                    held.buried_at = Some(stamp);
                    held.editor.get_mut().shed_caches();
                }
                Some(buffer)
            }
        }
    }

    /// Show buffer `buffer` in a new tab `id`: an editor's in the view it
    /// was buried in, a terminal's as it was. A terminal a tab already shows
    /// is not shown in a second: its tab is handed back instead.
    pub(in crate::window) fn show(&mut self, buffer: BufferId, id: TabId) -> Result<(), TabId> {
        if let Some(held) = self.terminals.get_mut(&buffer) {
            if let Some(viewer) = held.viewer {
                return Err(viewer);
            }
            held.viewer = Some(id);
            held.buried_at = None;
            self.tabs.insert(id, Tab::Terminal(buffer));
            return Ok(());
        }
        let Some(held) = self.buffers.get_mut(buffer) else {
            return Ok(());
        };
        let view = held.kept.take().unwrap_or_else(TabView::new);
        held.buried_at = None;
        if held.loaded.get().is_none() {
            held.loaded.set(Some(id));
        }
        self.tabs
            .insert(id, Tab::Editor(Box::new(EditorTab::new(buffer, view))));
        Ok(())
    }

    /// Let buffer `buffer` go, with every tab showing it, and hand it back.
    pub(in crate::window) fn release(&mut self, buffer: BufferId) -> Option<Released> {
        let tabs = self.views_of_buffer(buffer);
        for tab in &tabs {
            self.tabs.remove(tab);
        }
        if let Some(held) = self.terminals.remove(&buffer) {
            return Some(Released::Terminal(Box::new(held)));
        }
        let held = self.buffers.remove(buffer)?;
        Some(Released::Editor(Box::new(held)))
    }

    /// Close tab `id`, letting its buffer go when no other tab shows it.
    /// Returns what was let go.
    pub(in crate::window) fn remove(&mut self, id: &TabId) -> Option<Released> {
        match self.tabs.get(id)? {
            Tab::Page(_) => {
                self.tabs.remove(id);
                None
            }
            Tab::Terminal(buffer) => {
                let buffer = *buffer;
                self.release(buffer)
            }
            Tab::Editor(tab) => {
                let buffer = tab.buffer;
                if self.views_of_buffer(buffer).len() > 1 {
                    self.tabs.remove(id);
                    if let Some(held) = self.buffers.get_mut(buffer)
                        && held.loaded.get() == Some(*id)
                    {
                        held.loaded.set(None);
                    }
                    return None;
                }
                self.release(buffer)
            }
        }
    }

    /// Close editor tab `id`, letting its buffer go when no other tab shows
    /// it, and hand that buffer back. A terminal's tab stays.
    pub(in crate::window) fn remove_editor(&mut self, id: &TabId) -> Option<EditorBuffer> {
        self.editor_tab(id)?;
        match self.remove(id)? {
            Released::Editor(held) => Some(*held),
            Released::Terminal(..) => None,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The view a page or an editor is first shown in: a listing's cursor at
/// the start of its rows.
fn first_view(picks_rows: bool) -> TabView {
    match picks_rows {
        true => TabView::new().with_column(RowCursor::leftmost()),
        false => TabView::new(),
    }
}

/// Whether `tab` is a view of buffer `buffer`.
fn tab_shows(tab: &Tab, buffer: BufferId) -> bool {
    match tab {
        Tab::Editor(view) => view.buffer == buffer,
        Tab::Terminal(shown) => *shown == buffer,
        Tab::Page(_) => false,
    }
}
