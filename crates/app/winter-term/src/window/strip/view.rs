//! The pane strips, drawn by misty: one [`TabStrip`] for each pane, kept in
//! step with the layout before each frame (its tabs, their order, the one
//! shown, titles, icons, unsaved, waiting, and busy marks), and the pointer handed to
//! them. A click shows a tab, its close mark or a middle click closes it,
//! a pane's new-tab button opens one, and a tab dragged along its strip moves
//! there; dragged off it, the tab goes to the strip or pane it is let go
//! over (see [`App::drop_tab`]).

use std::time::Instant;

use misty::view::{Overlay as Layer, canvas, overlay};
use misty::widgets::{
    DropZone, TabBadge, TabClose, TabDrag, TabId as MistyTab, TabStrip, TabStripHit,
    TabStripResponse, TabStyle, TabWidth, draw_drop_target,
};
use misty::{
    AccessAction, AnyIcon, Element, EventCx, FocusId, Frame, Input, Point, Rect, SolidFill, Theme,
    ThemeToken, Widget,
};

use winter_base::remote::{self, Method};
use winter_model::layout::{FocusDir, Panel, Region, TabId};
use winter_model::paint::IconKind;

use super::sidebar::{SidebarBar, SidebarResponse};
use super::{StripHit, TabDrop};
use crate::window::App;
use crate::window::agents::model::Standing;
use crate::window::frame::view_tree::WindowPart;

// ========================================================================
// Constants
// ========================================================================

/// The fewest logical pixels wide a tab is kept when only a few are open.
pub(in crate::window) const PREFERRED_MIN_TAB_WIDTH: f32 = 240.0;

/// What screen readers call the strips' layer.
const STRIPS_NAME: &str = "Tab Strips";

/// The hard minimum width of any tab, in logical pixels, even with many open:
/// room for its icon, its number, and about thirteen characters of its title. Tabs
/// past what fits at this width scroll rather than shrink further.
pub(in crate::window) const HARD_MIN_TAB_WIDTH: f32 = 150.0;

/// How many tabs keep the full preferred minimum width before shrinking.
const FULL_WIDTH_TAB_LIMIT: usize = 3;

/// How many logical pixels the minimum tab width drops per extra tab.
const TAB_WIDTH_STEP: f32 = 30.0;

/// What a tab whose file is not on disk says of its struck-out title.
pub(in crate::window) const MISSING_NOTE: &str = "not on disk";

/// The color of the line along the top of a tab opened as root, as a root
/// prompt is red.
const ROOT_LINE: ThemeToken = ThemeToken::Danger;

/// Top corner radius for the active tab, matching `Shape::MODERN`.
const ACTIVE_TAB_RADIUS: f32 = 6.0;

/// How tall a pane strip is, in cells: the height Winter's strips have had,
/// kept whatever misty's own default becomes.
pub(in crate::window) const STRIP_HEIGHT_RATIO: f32 = 1.6;

// ========================================================================
// Data Structures
// ========================================================================

/// One pane's strip: misty's tab strip or a sidebar's flat icon switcher,
/// the Winter tab behind each entry, and where it was laid out.
pub(in crate::window) struct PaneStrip {
    /// How this strip is drawn and interacted with.
    kind: StripKind,
    /// Where the strip sits, along its pane's top.
    rect: Rect,
    /// Whether it is a pane's strip of tabs or a panel's switcher of views.
    region: Region,
    /// Each Winter tab on the strip and misty's tab for it, in strip order.
    tabs: Vec<(TabId, MistyTab)>,
}

/// Which widget backs a [`PaneStrip`].
enum StripKind {
    /// Flat icon switcher for a sidebar panel.
    Sidebar(SidebarBar),
    /// Standard tab strip for main panes and the bottom panel.
    Tabs(Box<TabStrip>),
}

/// What a strip shows of one tab.
pub(super) struct StripTab {
    /// Whether an agent in it waits for the user, unseen since it started.
    pub(super) attention: bool,
    /// The badge of the shells a waiting agent in it left running.
    pub(super) badge: Option<TabBadge>,
    /// Whether it is busy long enough to show a spinner.
    pub(super) busy: bool,
    /// The bundled icon naming what it holds.
    pub(super) icon: Option<String>,
    /// The color of a line of its own along its top, active or not: a file
    /// opened as root's.
    pub(super) line: Option<ThemeToken>,
    /// Whether its file is not on disk, which strikes its title through.
    pub(super) missing: bool,
    /// Whether it holds unsaved changes.
    pub(super) modified: bool,
    /// Winter's tab.
    pub(super) tab: TabId,
    /// Its place and title, with a rename's caret while one is typed.
    pub(super) title: String,
}

/// What a tab strip shows of a tab's standing after its title, every strip
/// alike: a pane's, a panel's, and the Floating Terminal's projects.
#[derive(Clone, Debug, Default)]
pub(in crate::window) struct TabMarks {
    /// Whether an agent in it waits for the user, unseen since it started.
    pub(in crate::window) attention: bool,
    /// The badge of what an agent in it asks, or of what it left running in
    /// the background.
    pub(in crate::window) badge: Option<TabBadge>,
    /// Whether it is busy long enough to show a spinner.
    pub(in crate::window) busy: bool,
}

/// A tab dragged off its strip, and where the pointer is.
#[derive(Clone, Copy, Debug)]
pub(in crate::window) struct TabDragging {
    /// Where the pointer is.
    point: Point,
    /// The tab dragged.
    tab: TabId,
}

// ========================================================================
// PaneStrip
// ========================================================================

impl PaneStrip {
    /// An empty strip for `region`: a sidebar gets a flat icon switcher,
    /// while main panes and the bottom panel use misty's tab strip.
    fn new(region: Region) -> Self {
        let kind = match region {
            Region::Panel(Panel::Sidebar(_)) => StripKind::Sidebar(SidebarBar::new()),
            Region::Main | Region::Panel(Panel::Bottom) => {
                let strip = tab_strip(matches!(region, Region::Main));
                StripKind::Tabs(Box::new(strip))
            }
        };
        Self {
            kind,
            rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            region,
            tabs: Vec::new(),
        }
    }

    /// Whether Winter's `tab` is on the strip.
    fn has(&self, tab: TabId) -> bool {
        match &self.kind {
            StripKind::Sidebar(bar) => bar.has(tab),
            StripKind::Tabs(_) => self.tabs.iter().any(|(winter, _)| *winter == tab),
        }
    }

    /// Winter's tab behind misty's `id`.
    fn winter(&self, id: MistyTab) -> Option<TabId> {
        self.tabs
            .iter()
            .find(|(_, misty)| *misty == id)
            .map(|(winter, _)| *winter)
    }

    /// Misty's tab for Winter's `tab`.
    fn misty(&self, tab: TabId) -> Option<MistyTab> {
        self.tabs
            .iter()
            .find(|(winter, _)| *winter == tab)
            .map(|(_, misty)| *misty)
    }

    /// Whether `(x, y)` is on the strip.
    fn contains(&self, x: f32, y: f32) -> bool {
        let rect = self.rect;
        x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
    }

    /// Where the active tab's accent line was drawn, over the border along
    /// the strip's top; `None` when the strip is not the focused pane's or
    /// uses a bottom indicator.
    pub(in crate::window) fn accent_rect(&self) -> Option<Rect> {
        match &self.kind {
            StripKind::Sidebar(_) => None,
            StripKind::Tabs(strip) => strip.accent_rect(),
        }
    }

    /// Bring the strip in step with `shown`, in order, `active` the tab
    /// shown, the strip lit as the focused pane's when `focused`, and its
    /// accent dimmed unless `window_focused`.
    fn sync(&mut self, shown: &[StripTab], active: TabId, focused: bool, window_focused: bool) {
        let strip = match &mut self.kind {
            StripKind::Sidebar(bar) => {
                bar.sync(shown, active, focused, window_focused);
                return;
            }
            StripKind::Tabs(strip) => strip,
        };
        let gone: Vec<MistyTab> = self
            .tabs
            .iter()
            .filter(|(winter, _)| !shown.iter().any(|tab| tab.tab == *winter))
            .map(|(_, misty)| *misty)
            .collect();
        for id in gone {
            strip.remove(id);
        }
        self.tabs
            .retain(|(winter, _)| shown.iter().any(|tab| tab.tab == *winter));
        for (index, tab) in shown.iter().enumerate() {
            let existing = self
                .tabs
                .iter()
                .find(|(winter, _)| *winter == tab.tab)
                .map(|(_, misty)| *misty);
            let id = match existing {
                Some(id) => {
                    strip.move_tab(id, index);
                    id
                }
                None => {
                    let id = strip.insert(index, tab.title.as_str());
                    self.tabs.push((tab.tab, id));
                    id
                }
            };
            strip.set_title(id, tab.title.as_str());
            strip.set_icon(id, tab_icon(tab));
            strip.set_modified(id, tab.modified);
            strip.set_attention(id, tab.attention);
            strip.set_badge(id, tab.badge.clone());
            strip.set_line(id, tab.line);
            strip.set_struck(id, tab.missing.then(|| MISSING_NOTE.to_string()));
            strip.set_busy(id, tab.busy);
        }
        self.tabs.sort_by_key(|(winter, _)| {
            shown
                .iter()
                .position(|tab| tab.tab == *winter)
                .unwrap_or(usize::MAX)
        });
        let active_id = self
            .tabs
            .iter()
            .find(|(winter, _)| *winter == active)
            .map(|(_, misty)| *misty);
        if let Some(id) = active_id
            && strip.active() != Some(id)
        {
            strip.activate(id);
        }
        strip.set_min_tab_width(min_tab_width(shown.len()));
        strip.set_focused(focused);
        strip.set_window_active(window_focused);
    }
}

// ========================================================================
// App: the strips misty draws
// ========================================================================

impl App {
    /// Bring a strip for each pane in step with the layout, reusing the
    /// strip that held the pane's tabs last frame, so hover, scroll, and a
    /// drag under way carry over.
    pub(in crate::window) fn sync_strips(&mut self) {
        let areas = self.strip_areas();
        let focused_pane = self.active_pane();
        let mut old = std::mem::take(self.parts.strips.get_mut());
        let mut strips = Vec::with_capacity(areas.len());
        for (area, rect) in areas {
            let reuse = old
                .iter()
                .position(|strip| strip.region == area.region && strip.has(area.active))
                .or_else(|| {
                    old.iter().position(|strip| {
                        strip.region == area.region
                            && area.members.iter().any(|tab| strip.has(*tab))
                    })
                });
            let mut strip = match reuse {
                Some(index) => old.swap_remove(index),
                None => PaneStrip::new(area.region),
            };
            let shown: Vec<StripTab> = area
                .members
                .iter()
                .enumerate()
                .map(|(index, &tab)| self.strip_tab(tab, index, area.region))
                .collect();
            strip.sync(
                &shown,
                area.active,
                focused_pane == Some(area.active),
                self.input.focus.window,
            );
            // The accent takes over the border along the strip's top.
            if let StripKind::Tabs(tabs) = &mut strip.kind {
                tabs.set_accent_overhang(border_above(rect, &self.parts.last_frame.separators));
            }
            strip.rect = rect;
            strips.push(strip);
        }
        *self.parts.strips.get_mut() = strips;
    }

    /// Every pane's strip, as a layer of the window's tree; the window
    /// hands them the pointer.
    pub(in crate::window) fn strips_layer(&self) -> Option<Layer<'_, App>> {
        if self.parts.strips.borrow().is_empty() {
            return None;
        }
        let strips = canvas(|frame, _, theme| self.draw_strips(frame, theme)).name(STRIPS_NAME);
        Some(overlay(
            Element::from(strips).app_region(WindowPart::Strips.key()),
        ))
    }

    /// Draw every pane's strip over `frame`, as [`Self::sync_strips`] last
    /// left them, and where a tab dragged off its strip would go.
    fn draw_strips(&self, frame: &mut Frame, theme: &Theme) {
        let dragging = self.parts.tab_drag;
        for (index, pane) in self.parts.strips.borrow_mut().iter_mut().enumerate() {
            // Nothing is dropped into a panel.
            let marker = dragging
                .filter(|_| pane.region == Region::Main)
                .filter(|drag| !pane.has(drag.tab) && pane.contains(drag.point.x, drag.point.y))
                .map(|drag| drag.point);
            match &mut pane.kind {
                StripKind::Sidebar(bar) => {
                    bar.draw(frame, pane.rect, theme);
                    bar.access(frame, strip_id(index));
                }
                StripKind::Tabs(strip) => {
                    strip.show_drop_marker(marker);
                    strip.draw(frame, pane.rect, theme);
                    // Screen readers hear each strip's tabs and buttons, and click
                    // them through `strips_access_action`.
                    strip.access(frame, strip_id(index));
                }
            }
        }
        let zone = dragging.and_then(|drag| self.drop_zone(drag));
        if let Some((pane, zone)) = zone {
            draw_drop_target(frame, zone.rect(pane), true, theme);
        }
    }

    /// Whether a strip in sight has its list of all tabs open.
    pub(in crate::window) fn tab_list_open(&self) -> bool {
        self.floating_tab_list_open() || self.strip_listing_tabs().is_some()
    }

    /// The pane's strip whose list of all tabs is open.
    fn strip_listing_tabs(&self) -> Option<usize> {
        self.parts.strips.borrow().iter().position(
            |pane| matches!(&pane.kind, StripKind::Tabs(strip) if strip.is_tab_list_open()),
        )
    }

    /// Hand `input` to the open list of a strip's tabs, ahead of the rest of
    /// the window; whether it was the list's to take. Every key and all the
    /// pointer does is, wherever it lands: a press off the list puts it away
    /// and does nothing else.
    pub(in crate::window) fn offer_to_tab_list(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        if self.floating_tab_list_open() {
            self.offer_to_floating_tab_list(input, cx);
        } else if let Some(index) = self.strip_listing_tabs() {
            let StripKind::Tabs(strip) = &mut self.parts.strips.get_mut()[index].kind else {
                return false;
            };
            let response = strip.handle(input, cx);
            self.act_on_strip(index, response, false);
        } else {
            return false;
        }
        self.dirty = true;
        matches!(
            input,
            Input::Ime(_)
                | Input::Key(_)
                | Input::PointerButton(_)
                | Input::PointerLeft
                | Input::PointerMoved(_)
                | Input::Wheel(_)
        )
    }

    /// Hand pointer `input` to the strips; whether one took it. A press on
    /// a split divider is the divider's, and the pointer moving is still
    /// Winter's too, unless it drags a tab.
    pub(in crate::window) fn offer_to_strips(
        &mut self,
        input: &Input,
        cx: &mut EventCx<'_>,
    ) -> bool {
        if self.input.pointer.divider_drag.is_some() {
            return false;
        }
        if let Input::PointerButton(button) = input {
            let (x, y) = (button.position.x, button.position.y);
            let on_divider = self
                .layout()
                .divider_at(x, y, self.viewport_rect())
                .is_some();
            if button.pressed && (on_divider || self.parts.dialog_open()) {
                return false;
            }
        }
        let moved = matches!(input, Input::PointerMoved(_) | Input::PointerLeft);
        let mut sidebar_answer = None;
        let mut tab_answer = None;
        for (index, pane) in self.parts.strips.get_mut().iter_mut().enumerate() {
            match &mut pane.kind {
                StripKind::Sidebar(bar) => {
                    let response = bar.handle(input, cx);
                    if response != SidebarResponse::Ignored && sidebar_answer.is_none() {
                        sidebar_answer = Some(response);
                    }
                }
                StripKind::Tabs(strip) => {
                    let response = strip.handle(input, cx);
                    if response != TabStripResponse::Ignored && tab_answer.is_none() {
                        tab_answer = Some((index, response));
                    }
                }
            }
        }
        let taken = if let Some(response) = sidebar_answer {
            self.act_on_sidebar(response, moved)
        } else if let Some((index, response)) = tab_answer {
            self.act_on_strip(index, response, moved)
        } else {
            false
        };
        if let Input::PointerButton(button) = input
            && !button.pressed
        {
            self.end_tab_drag();
        }
        taken
    }

    /// End a tab's drag as the button is let go, however the strip answered
    /// (a drop among its tabs, back where it was, or elsewhere).
    fn end_tab_drag(&mut self) {
        if self.parts.tab_drag.take().is_some() {
            self.dirty = true;
        }
    }

    /// Do what a screen reader's `action` on a strip asks, as a click there
    /// would; whether a strip took it.
    pub(in crate::window) fn strips_access_action(&mut self, action: AccessAction) -> bool {
        for (index, pane) in self.parts.strips.get_mut().iter_mut().enumerate() {
            match &mut pane.kind {
                StripKind::Sidebar(bar) => {
                    let response = bar.access_action(strip_id(index), action.clone());
                    if response != SidebarResponse::Ignored {
                        return self.act_on_sidebar(response, false);
                    }
                }
                StripKind::Tabs(strip) => {
                    let response = strip.access_action(strip_id(index), action.clone());
                    if response != TabStripResponse::Ignored {
                        return self.act_on_strip(index, response, false);
                    }
                }
            }
        }
        false
    }

    /// Carry out what a sidebar icon switcher answered.
    fn act_on_sidebar(&mut self, response: SidebarResponse, moved: bool) -> bool {
        match response {
            SidebarResponse::Activated(view) => {
                self.layout_mut().focus(view);
                self.after_tab_change();
            }
            SidebarResponse::Handled => {
                if moved {
                    return false;
                }
            }
            SidebarResponse::Ignored => return false,
        }
        self.dirty = true;
        !moved
    }

    /// Carry out what strip `index` answered, the pointer having `moved`
    /// for it; whether the answer was the strip's to take.
    fn act_on_strip(&mut self, index: usize, response: TabStripResponse, moved: bool) -> bool {
        // What the answer names, read off the strip before the layout
        // changes under it.
        let pane = &self.parts.strips.get_mut()[index];
        if let Region::Panel(_) = pane.region {
            return self.act_on_switcher(index, response, moved);
        }
        let StripKind::Tabs(strip) = &pane.kind else {
            return false;
        };
        let shown = strip.active().and_then(|id| pane.winter(id));
        let named = match response {
            TabStripResponse::Activated(id)
            | TabStripResponse::Close(id)
            | TabStripResponse::ContextMenu(id)
            | TabStripResponse::Moved(id) => pane.winter(id),
            _ => None,
        };
        let place = match response {
            TabStripResponse::Moved(id) => strip.ids().position(|other| other == id),
            _ => None,
        };
        match response {
            TabStripResponse::Activated(_) => {
                if let Some(tab) = named {
                    self.show_tab(tab);
                }
            }
            TabStripResponse::Close(_) => {
                if let Some(tab) = named {
                    self.close_tab(tab);
                }
            }
            TabStripResponse::ContextMenu(_) => {
                if let Some(tab) = named {
                    let (x, y) = self.input.pointer.cursor_pos;
                    self.open_tab_menu(tab, x, y);
                }
            }
            TabStripResponse::NewTab => {
                if let Some(tab) = shown {
                    self.set_focus(tab);
                }
                self.new_tab();
            }
            TabStripResponse::Moved(_) => {
                if let (Some(tab), Some(index), Some(pane_tab)) = (named, place, shown) {
                    self.drop_tab(
                        tab,
                        TabDrop::Strip {
                            index,
                            pane: pane_tab,
                        },
                    );
                }
            }
            TabStripResponse::Dragging(drag) => {
                self.parts.tab_drag = self.tab_dragging(index, drag);
                self.dirty = true;
                return true;
            }
            TabStripResponse::DroppedOutside(drag) => {
                self.parts.tab_drag = None;
                if let Some(dragging) = self.tab_dragging(index, drag) {
                    let drop = self.drop_at(dragging.point);
                    self.drop_tab(dragging.tab, drop);
                }
            }
            TabStripResponse::Handled => {
                if moved {
                    return false;
                }
            }
            TabStripResponse::Ignored => return false,
            // A response misty adds later is none the strip acts on.
            _ => return false,
        }
        self.dirty = true;
        !moved
    }

    /// Carry out what a panel's switcher, strip `index`, answered: a view
    /// chosen. Its views never close or move, so a drag only snaps back.
    fn act_on_switcher(&mut self, index: usize, response: TabStripResponse, moved: bool) -> bool {
        let pane = &self.parts.strips.get_mut()[index];
        match response {
            TabStripResponse::Activated(id) => {
                if let Some(view) = pane.winter(id) {
                    self.layout_mut().focus(view);
                    self.after_tab_change();
                }
            }
            TabStripResponse::Dragging(_) | TabStripResponse::DroppedOutside(_) => {
                self.parts.tab_drag = None;
            }
            TabStripResponse::Close(_) | TabStripResponse::Moved(_) => {}
            TabStripResponse::Handled => {
                if moved {
                    return false;
                }
            }
            TabStripResponse::Ignored => return false,
            // A response misty adds later is none the switcher acts on.
            _ => return false,
        }
        self.dirty = true;
        !moved
    }

    /// When the strips next need drawing for a spinner's turn.
    pub(in crate::window) fn strips_deadline(&mut self, cx: &mut EventCx<'_>) -> Option<Instant> {
        self.parts
            .strips
            .get_mut()
            .iter_mut()
            .filter_map(|pane| match &mut pane.kind {
                StripKind::Sidebar(_) => None,
                StripKind::Tabs(strip) => strip.about_to_wait(cx),
            })
            .min()
    }

    /// What the strips have at `(x, y)` as last drawn.
    pub(in crate::window) fn strip_hit(&self, x: f32, y: f32) -> StripHit {
        let point = Point::new(x, y);
        for pane in self.parts.strips.borrow().iter() {
            match &pane.kind {
                StripKind::Sidebar(bar) => {
                    if let Some(tab) = bar.hit_tab(point) {
                        return StripHit::Tab(tab);
                    }
                }
                StripKind::Tabs(strip) => match strip.hit_test(point) {
                    Some(TabStripHit::Close(id)) => {
                        return pane.winter(id).map_or(StripHit::None, StripHit::Close);
                    }
                    Some(TabStripHit::NewTab) => {
                        let shown = strip.active().and_then(|id| pane.winter(id));
                        return shown.map_or(StripHit::None, StripHit::NewTab);
                    }
                    Some(TabStripHit::NextTab) => return StripHit::NextTab,
                    Some(TabStripHit::PrevTab) => return StripHit::PrevTab,
                    Some(TabStripHit::TabList) => return StripHit::TabList,
                    Some(TabStripHit::Tab(id)) => {
                        return pane.winter(id).map_or(StripHit::None, StripHit::Tab);
                    }
                    None => {}
                    // A part misty adds later is no part Winter knows.
                    Some(_) => {}
                },
            }
        }
        StripHit::None
    }

    /// Where the part of a strip at `(x, y)` was last drawn: a tab, its
    /// close button, or a button.
    pub(in crate::window) fn strip_part_rect(&self, x: f32, y: f32) -> Option<Rect> {
        let point = Point::new(x, y);
        self.parts
            .strips
            .borrow()
            .iter()
            .find_map(|pane| match &pane.kind {
                StripKind::Sidebar(bar) => bar.part_rect(point),
                StripKind::Tabs(strip) => strip.part_rect(point),
            })
    }

    /// Whether `tab`'s strip cut its title short in the last frame.
    pub(in crate::window) fn strip_title_cut(&self, tab: TabId) -> bool {
        self.parts
            .strips
            .borrow()
            .iter()
            .find(|pane| pane.has(tab))
            .and_then(|pane| match &pane.kind {
                StripKind::Sidebar(_) => Some(true),
                StripKind::Tabs(strip) => Some(strip.title_cut(pane.misty(tab)?)),
            })
            .unwrap_or(false)
    }

    /// What the strip shows of `tab`, the `index`th on it in `region`: its
    /// title, led in the main area by its place, the number that switches to
    /// it. A panel's views go unnumbered, the numbers being the panes'.
    fn strip_tab(&self, tab: TabId, index: usize, region: Region) -> StripTab {
        let root = self.opened_as_root(tab);
        let TabMarks {
            attention,
            badge,
            busy,
        } = self.tab_marks(tab);
        StripTab {
            attention,
            badge,
            busy,
            icon: crate::icons::name_for(&self.tab_icon_kind(tab)),
            line: root.then_some(ROOT_LINE),
            missing: self.is_missing_on_disk(tab),
            modified: self.open_tabs.page(&tab).is_some_and(|slot| {
                slot.page
                    .as_editor()
                    .is_some_and(|editor| editor.is_dirty())
            }),
            tab,
            title: match region {
                Region::Main => format!("{}: {}", index + 1, self.strip_title(tab)),
                Region::Panel(_) => self.strip_title(tab),
            },
        }
    }

    /// What every strip shows of `tab`'s standing after its title. An agent
    /// at work spins; one waiting for you out of sight carries the accent
    /// dot until you see it, as any tab with news you have not seen does,
    /// and one waiting with shells left running in the background their
    /// badge.
    pub(in crate::window) fn tab_marks(&self, tab: TabId) -> TabMarks {
        let standing = self.tab_standing(tab);
        let asking = standing.and_then(asking_badge);
        TabMarks {
            // What an agent asks shows as its symbol, seen or not, in place
            // of the dot, which would hide it.
            attention: asking.is_none()
                && (self.tab_shows_unseen(tab)
                    || self.tab_waiting_for_password(tab)
                    || self.unseen_news(tab).is_some()),
            badge: match standing {
                Some(Standing::Asking(_)) => asking,
                Some(Standing::Background) => self.background_badge(tab),
                _ => None,
            },
            busy: self.busy.spinning.contains(&tab) || standing == Some(Standing::Working),
        }
    }

    /// Whether the file or folder `tab` shows is not on disk: its strip
    /// strikes its title through, and its tooltip says so.
    pub(in crate::window) fn is_missing_on_disk(&self, tab: TabId) -> bool {
        self.open_tabs.page(&tab).is_some_and(|slot| {
            slot.page
                .as_editor()
                .is_some_and(|editor| editor.is_missing_on_disk())
        })
    }

    /// Whether `tab`'s file is opened as root, through `sudo`: its strip
    /// draws a line of the danger color along its top, and its tooltip says
    /// so.
    pub(in crate::window) fn opened_as_root(&self, tab: TabId) -> bool {
        let path = self
            .open_tabs
            .page(&tab)
            .and_then(|slot| slot.page.as_editor()?.snapshot());
        path.is_some_and(|target| {
            remote::remote_of(&target.path).is_some_and(|at| at.method == Method::Sudo)
        })
    }

    /// The badge of what `tab`'s agent left running in the background: a
    /// calm spinner, in the subtasks color while subagents work for it and
    /// muted while only its shells run, then its subagents counted in the
    /// subtasks color and its shells in the processes one, a count of none
    /// left out; `None` with nothing running.
    pub(in crate::window) fn background_badge(&self, tab: TabId) -> Option<TabBadge> {
        let terminal = self.open_tabs.buffer_of(&tab)?;
        let shells = self
            .busy
            .background
            .get(&terminal)
            .map_or(&[][..], Vec::as_slice);
        let helpers = self.subagents.of(terminal);
        let color = match helpers.is_empty() {
            true => ThemeToken::Muted,
            false => ThemeToken::Subtasks,
        };
        let count = |items: &[String]| u32::try_from(items.len()).unwrap_or(u32::MAX);
        let counts = [
            (count(helpers), ThemeToken::Subtasks),
            (count(shells), ThemeToken::Processes),
        ];
        let note = self.background_note(terminal, shells);
        Some(TabBadge::spinner(color, note).with_counts(counts).calm())
    }

    /// The tab misty says is dragged off strip `index`.
    fn tab_dragging(&self, index: usize, drag: TabDrag) -> Option<TabDragging> {
        let tab = self.parts.strips.borrow().get(index)?.winter(drag.tab)?;
        Some(TabDragging {
            point: drag.position,
            tab,
        })
    }

    /// Where a tab let go at `point` goes: into the strip under it, at the
    /// gap there, or by the pane under it.
    fn drop_at(&self, point: Point) -> TabDrop {
        let strips = self.parts.strips.borrow();
        let strip = strips.iter().find(|pane| pane.contains(point.x, point.y));
        let target = strip.and_then(|pane| {
            let StripKind::Tabs(tabs) = &pane.kind else {
                return None;
            };
            let index = tabs.drop_index(point)?;
            let shown = pane.tabs.first()?.0;
            Some(TabDrop::Strip { index, pane: shown })
        });
        target.unwrap_or(TabDrop::At(point.x, point.y))
    }

    /// The pane a tab dragged off its strip would go by, and how: a side
    /// to split it toward, or its center to join its tabs.
    fn drop_zone(&self, drag: TabDragging) -> Option<(misty::Rect, DropZone)> {
        let (x, y) = (drag.point.x, drag.point.y);
        if self
            .parts
            .strips
            .borrow()
            .iter()
            .any(|pane| pane.contains(x, y))
        {
            return None;
        }
        let (target, rect) = self.pane_at_pixel(x, y)?;
        if self.layout().region_of(target) != Some(Region::Main) {
            return None;
        }
        let splits =
            self.layout().same_pane(drag.tab, target) || super::is_pane_edge_zone(x, y, &rect);
        let zone = match (splits, super::pane_drop_split_dir(x, y, &rect)) {
            (false, _) => DropZone::Center,
            (true, FocusDir::Up) => DropZone::Top,
            (true, FocusDir::Down) => DropZone::Bottom,
            (true, FocusDir::Left) => DropZone::Left,
            (true, FocusDir::Right) => DropZone::Right,
        };
        Some((rect, zone))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The badge of an agent standing at `standing` when it asks you something:
/// the symbol of what it asks, in the warning color, its words its meaning
/// (see [`Standing::asking_symbol`]); `None` for any other standing, or a
/// symbol not bundled.
pub(in crate::window) fn asking_badge(standing: Standing) -> Option<TabBadge> {
    symbol_badge(
        standing.asking_symbol()?,
        ThemeToken::Warning,
        standing.meaning(),
    )
}

/// The icon `tab` is drawn with, in its own colors, loaded for the next frame
/// to draw.
fn tab_icon(tab: &StripTab) -> Option<AnyIcon> {
    let name = tab.icon.as_deref()?;
    crate::icons::load(name);
    Some(AnyIcon::from(name).colored())
}

/// A badge of the bundled symbol `name` in `color`, `note` its words;
/// `None` for a symbol not bundled.
fn symbol_badge(
    name: &'static str,
    color: ThemeToken,
    note: impl Into<String>,
) -> Option<TabBadge> {
    let name = crate::icons::name_for(&IconKind::Symbol { name })?;
    Some(TabBadge::new(AnyIcon::from(name).tinted(color), note))
}

/// A strip of tabs as Winter draws every one: pill tabs of one width, the
/// widest title's, so none stands out, with a rounded active tab and no
/// vertical cell borders. A `closable` one (a pane's) has close buttons
/// under the pointer and a new-tab button; any other (a panel's, the
/// Floating Terminal's projects) has neither.
pub(in crate::window) fn tab_strip(closable: bool) -> TabStrip {
    let strip = TabStrip::new()
        .with_tab_style(TabStyle::Filled)
        .with_tab_width(TabWidth::Equal)
        .with_min_tab_width(PREFERRED_MIN_TAB_WIDTH)
        .with_shrink_min_width(HARD_MIN_TAB_WIDTH)
        .with_active_tab_radius(ACTIVE_TAB_RADIUS)
        .with_active_tab_edges(false)
        .with_tab_borders(false)
        .with_tab_list_button(true);
    let mut strip = match closable {
        true => strip.with_close_buttons(TabClose::Hovered),
        false => strip
            .with_close_buttons(TabClose::Never)
            .with_new_tab_button(false),
    };
    strip.set_height_ratio(Some(STRIP_HEIGHT_RATIO));
    strip
}

/// What screen readers know strip `index` by.
fn strip_id(index: usize) -> FocusId {
    FocusId::new("winter.strip").child(index as u64)
}

/// Minimum tab width for `tab_count` tabs: stepping down from the preferred
/// width until reaching the hard floor. A sidebar's square icons ignore it.
pub(in crate::window) fn min_tab_width(tab_count: usize) -> f32 {
    let extra = tab_count.saturating_sub(FULL_WIDTH_TAB_LIMIT) as f32;
    (PREFERRED_MIN_TAB_WIDTH - extra * TAB_WIDTH_STEP).max(HARD_MIN_TAB_WIDTH)
}

/// How many pixels of a border running across `strip`'s top lie above it,
/// among `separators`: the rows its active tab's accent rises over; none
/// where nothing borders it, at the window's top.
fn border_above(strip: Rect, separators: &[SolidFill]) -> f32 {
    separators
        .iter()
        .map(|fill| fill.rect)
        .filter(|line| {
            line.width > line.height
                && line.y < strip.y
                && line.y + line.height >= strip.y
                && line.x < strip.x + strip.width
                && line.x + line.width > strip.x
        })
        .map(|line| strip.y - line.y)
        .fold(0.0, f32::max)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::layout::Edge;

    use super::*;
    use crate::control::{AgentState, AskKind};
    use winter_model::editor::{EditorOutcome, Nav};

    /// The Winter tabs on the first strip, in order, and the one shown.
    fn first_strip(app: &App) -> (Vec<TabId>, Option<TabId>) {
        let strips = app.parts.strips.borrow();
        let pane = &strips[0];
        let StripKind::Tabs(strip) = &pane.kind else {
            panic!("expected tab strip");
        };
        let order = strip.ids().filter_map(|id| pane.winter(id)).collect();
        let shown = strip.active().and_then(|id| pane.winter(id));
        (order, shown)
    }

    #[test]
    fn test_a_strip_follows_its_pane_s_tabs_their_order_and_the_one_shown() {
        let mut app = App::new();
        let first = app.layout().focused();
        app.new_tab();
        let second = app.layout().focused();
        app.sync_strips();
        assert_eq!(first_strip(&app), (vec![first, second], Some(second)));

        app.move_tab_to(second, first);
        app.show_tab(first);
        app.sync_strips();
        assert_eq!(first_strip(&app), (vec![second, first], Some(first)));

        app.close_tab(first);
        app.sync_strips();
        assert_eq!(first_strip(&app), (vec![second], Some(second)));
    }

    #[test]
    fn test_a_panel_s_views_go_unnumbered_and_the_main_area_s_tabs_keep_their_number() {
        let mut app = App::new();
        let main = app.layout().focused();
        app.toggle_panel(Panel::Sidebar(Edge::Left));
        let panel = app.layout().focused();
        assert_eq!(
            app.strip_tab(main, 0, Region::Main).title,
            format!("1: {}", app.strip_title(main))
        );
        let region = app.layout().region_of(panel).expect("held");
        assert_eq!(
            app.strip_tab(panel, 0, region).title,
            app.strip_title(panel),
            "no number"
        );
    }

    #[test]
    fn test_an_agent_waiting_for_you_wears_the_attention_dot_not_the_unsaved_one() {
        // A terminal holds no unsaved text, so its dot must not read as such.
        let mut app = App::new();
        let tab = app.layout().focused();
        let tab_buffer = crate::window::test_support::terminal_in(&mut app, tab);
        app.input.focus.window = false;
        app.take_hook_state(tab_buffer, AgentState::Waiting);
        let waiting = app.strip_tab(tab, 0, Region::Main);
        assert!(waiting.attention && !waiting.modified);
        app.take_hook_state(tab_buffer, AgentState::Working);
        let working = app.strip_tab(tab, 0, Region::Main);
        assert!(!working.attention && working.busy);
    }

    /// An editor whose file is missing on disk when `missing`.
    struct OnDisk {
        missing: bool,
    }

    impl winter_model::editor::Page for OnDisk {
        fn on_shown(&mut self) -> EditorOutcome {
            EditorOutcome::Consumed
        }

        fn navigate(&mut self, _nav: Nav) -> EditorOutcome {
            EditorOutcome::Ignored
        }

        fn title(&self) -> String {
            "file".to_string()
        }

        fn content(
            &mut self,
            _rows: usize,
            _cols: usize,
            _wrap: bool,
        ) -> winter_model::paint::Frame {
            winter_model::paint::Frame::default()
        }

        fn on_key(
            &mut self,
            _key: &winter_model::input::Key,
        ) -> winter_model::editor::EditorOutcome {
            winter_model::editor::EditorOutcome::Ignored
        }
    }

    impl winter_model::editor::Editor for OnDisk {
        fn is_missing_on_disk(&self) -> bool {
            self.missing
        }
    }

    #[test]
    fn test_a_tab_whose_file_is_not_on_disk_is_struck_through_and_says_so() {
        let mut app = App::new();
        let kind = crate::window::editor::EditorKind::Text;
        let gone = app.show_editor(kind, Box::new(OnDisk { missing: true }));
        let struck = app.strip_tab(gone, 0, Region::Main);
        assert!(struck.missing && struck.badge.is_none());
        let said = app.strip_tab_tooltip(gone).expect("a tooltip");
        assert!(said.ends_with(MISSING_NOTE), "{said}");
        let here = app.show_editor(kind, Box::new(OnDisk { missing: false }));
        assert!(!app.strip_tab(here, 1, Region::Main).missing);
        let said = app.strip_tab_tooltip(here).unwrap_or_default();
        assert!(!said.contains(MISSING_NOTE), "{said}");
    }

    /// An editor on `path`.
    struct OnPath(&'static str);

    impl winter_model::editor::Page for OnPath {
        fn on_shown(&mut self) -> EditorOutcome {
            EditorOutcome::Consumed
        }

        fn navigate(&mut self, _nav: Nav) -> EditorOutcome {
            EditorOutcome::Ignored
        }

        fn title(&self) -> String {
            "hosts".to_string()
        }

        fn content(
            &mut self,
            _rows: usize,
            _cols: usize,
            _wrap: bool,
        ) -> winter_model::paint::Frame {
            winter_model::paint::Frame::default()
        }

        fn on_key(
            &mut self,
            _key: &winter_model::input::Key,
        ) -> winter_model::editor::EditorOutcome {
            winter_model::editor::EditorOutcome::Ignored
        }
    }

    impl winter_model::editor::Editor for OnPath {
        fn snapshot(&self) -> Option<winter_model::editor::OpenTarget> {
            Some(winter_model::editor::OpenTarget::file(self.0.into()))
        }
    }

    #[test]
    fn test_only_a_tab_opened_as_root_has_a_line_of_the_danger_color_and_no_badge() {
        let mut app = App::new();
        let kind = crate::window::editor::EditorKind::Text;
        let tab_on = |app: &mut App, path: &'static str| {
            let tab = app.show_editor(kind, Box::new(OnPath(path)));
            app.strip_tab(tab, 0, Region::Main)
        };
        let root = tab_on(&mut app, "sudo:///etc/hosts");
        assert_eq!(root.line, Some(ThemeToken::Danger));
        let said = app
            .strip_tab_tooltip(root.tab)
            .expect("its color is put in words");
        assert!(said.contains("opened as root"), "{said}");
        assert!(
            root.badge.is_none(),
            "the line alone, leaving room for the dot"
        );
        assert!(root.title.starts_with("1: "), "{}", root.title);
        let local = tab_on(&mut app, "/etc/hosts");
        assert_eq!(local.line, None, "a local file");
        assert!(local.title.starts_with("1: "), "{}", local.title);
        assert_eq!(
            tab_on(&mut app, "docker://web/etc/hosts").line,
            None,
            "a container, not root"
        );
    }

    #[test]
    fn test_an_agent_asking_wears_its_symbol_in_place_of_the_dot_seen_or_not() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let tab_buffer = crate::window::test_support::terminal_in(&mut app, tab);
        app.input.focus.window = false;
        app.take_hook_state(tab_buffer, AgentState::Asking(AskKind::Permission));
        let asking = app.strip_tab(tab, 0, Region::Main);
        assert!(asking.badge.is_some(), "its symbol is bundled");
        assert!(!asking.attention && !asking.busy, "not hidden by the dot");
        // A bell rung while it asks says no more than it did.
        app.note_agent_attention(tab_buffer);
        assert_eq!(
            app.tab_standing(tab),
            Some(Standing::Asking(AskKind::Permission))
        );
        app.take_hook_state(tab_buffer, AgentState::Working);
        assert!(app.strip_tab(tab, 0, Region::Main).badge.is_none());
    }

    #[test]
    fn test_a_question_stays_a_question_when_the_agent_asks_permission_to_ask_it() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let tab_buffer = crate::window::test_support::terminal_in(&mut app, tab);
        for asked in [AskKind::Question, AskKind::Plan] {
            app.take_hook_state(tab_buffer, AgentState::Asking(asked));
            app.take_hook_state(tab_buffer, AgentState::Asking(AskKind::Permission));
            assert_eq!(app.tab_standing(tab), Some(Standing::Asking(asked)));
            app.take_hook_state(tab_buffer, AgentState::Working);
        }
        app.take_hook_state(tab_buffer, AgentState::Asking(AskKind::Permission));
        assert_eq!(
            app.tab_standing(tab),
            Some(Standing::Asking(AskKind::Permission)),
            "a permission alone is one"
        );
    }

    #[test]
    fn test_an_unseen_agent_shows_its_running_shells_and_the_dot_only_once_they_end() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let tab_buffer = crate::window::test_support::terminal_in(&mut app, tab);
        app.input.focus.window = false;
        app.take_hook_state(tab_buffer, AgentState::Waiting);
        app.busy
            .background
            .insert(tab_buffer, vec!["npm run dev".to_string()]);
        let running = app.strip_tab(tab, 0, Region::Main);
        assert!(
            running.badge.is_some() && !running.attention,
            "the shells, not the dot"
        );
        app.busy.background.clear();
        let done = app.strip_tab(tab, 0, Region::Main);
        assert!(
            done.attention && done.badge.is_none(),
            "the dot once nothing runs"
        );
    }

    #[test]
    fn test_an_agent_waiting_on_subagents_counts_them_beside_its_shells() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let tab_buffer = crate::window::test_support::terminal_in(&mut app, tab);
        app.take_hook_state(tab_buffer, AgentState::Waiting);
        app.subagents
            .insert(tab_buffer, vec!["Draft the spec".to_string()]);
        assert_eq!(app.tab_standing(tab), Some(Standing::Background));
        let note = "Waiting, 1 subagent running: Draft the spec";
        let expected = |shells: u32, note: &str| {
            TabBadge::spinner(ThemeToken::Subtasks, note)
                .with_counts([(1, ThemeToken::Subtasks), (shells, ThemeToken::Processes)])
                .calm()
        };
        assert_eq!(
            app.strip_tab(tab, 0, Region::Main).badge,
            Some(expected(0, note))
        );
        app.busy
            .background
            .insert(tab_buffer, vec!["npm run dev".to_string()]);
        let both = "Waiting, 1 shell running: npm run dev; 1 subagent running: Draft the spec";
        assert_eq!(
            app.strip_tab(tab, 0, Region::Main).badge,
            Some(expected(1, both))
        );
    }

    #[test]
    fn test_an_agent_waiting_on_its_shells_wears_their_badge_not_the_spinner() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let tab_buffer = crate::window::test_support::terminal_in(&mut app, tab);
        app.take_hook_state(tab_buffer, AgentState::Waiting);
        let shells = vec!["npm run dev".to_string(), "cargo watch".to_string()];
        app.busy.background.insert(tab_buffer, shells);
        assert_eq!(app.tab_standing(tab), Some(Standing::Background));
        let waiting = app.strip_tab(tab, 0, Region::Main);
        let note = "Waiting, 2 shells running: npm run dev, cargo watch";
        assert_eq!(
            waiting.badge,
            Some(
                TabBadge::spinner(ThemeToken::Muted, note)
                    .with_counts([(0, ThemeToken::Subtasks), (2, ThemeToken::Processes)])
                    .calm()
            ),
            "only shells spin muted"
        );
        assert!(!waiting.busy);
        app.busy.background.clear();
        assert_eq!(app.tab_standing(tab), Some(Standing::Waiting));
        assert!(app.strip_tab(tab, 0, Region::Main).badge.is_none());
    }

    #[test]
    fn test_a_split_gives_each_pane_a_strip_of_its_own_tabs() {
        let mut app = App::new();
        let first = app.layout().focused();
        app.split_pane_with_terminal(winter_model::layout::Direction::Vertical);
        let second = app.layout().focused();
        app.sync_strips();
        let owners: Vec<Vec<TabId>> = app
            .parts
            .strips
            .borrow()
            .iter()
            .map(|pane| pane.tabs.iter().map(|(tab, _)| *tab).collect())
            .collect();
        assert_eq!(owners, [vec![first], vec![second]]);
    }

    #[test]
    fn test_an_open_tab_list_takes_every_input_until_a_tab_is_chosen_or_it_is_left() {
        let mut app = App::new();
        let first = app.layout().focused();
        for _ in 0..30 {
            app.new_tab();
        }
        let last = app.layout().focused();
        let mut window = misty::testing::TestWindow::new(800, 600);
        let open = |app: &mut App, window: &misty::testing::TestWindow| {
            app.sync_strips();
            let mut frame = window.frame();
            app.draw_strips(&mut frame, &Theme::default());
            let strips = app.parts.strips.get_mut();
            let StripKind::Tabs(strip) = &mut strips[0].kind else {
                panic!("a pane's strip");
            };
            assert!(strip.open_tab_list(), "too many tabs to fit");
        };
        let key = |spec: &str| Input::Key(misty::parse_key(spec).expect("a key"));

        open(&mut app, &window);
        assert!(app.tab_list_open());
        for spec in ["<home>", "RET"] {
            assert!(
                app.offer_to_tab_list(&key(spec), &mut window.cx()),
                "{spec}"
            );
        }
        assert!(!app.tab_list_open(), "a tab was chosen");
        assert_eq!(app.layout().focused(), first);

        app.show_tab(last);
        open(&mut app, &window);
        let outside = Input::PointerButton(misty::ButtonInput::press(
            misty::PointerButton::Left,
            Point::new(5.0, 590.0),
        ));
        assert!(
            app.offer_to_tab_list(&outside, &mut window.cx()),
            "a press off the list goes no further"
        );
        assert!(!app.tab_list_open(), "and puts it away");
        assert_eq!(app.layout().focused(), last);
        assert!(!app.offer_to_tab_list(&key("a"), &mut window.cx()));
    }

    #[test]
    fn test_letting_the_button_go_ends_a_tab_drag_whatever_the_strip_answered() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let point = Point::new(5.0, 5.0);
        app.parts.tab_drag = Some(TabDragging { point, tab });
        let release = Input::PointerButton(misty::ButtonInput {
            button: misty::PointerButton::Left,
            mods: misty::Mods::NONE,
            position: point,
            pressed: false,
        });
        let mut window = misty::testing::TestWindow::new(800, 600);
        app.offer_to_strips(&release, &mut window.cx());
        assert!(app.parts.tab_drag.is_none(), "no drag left behind");
        assert_ne!(
            app.cursor_icon_at(400.0, 300.0),
            misty::CursorIcon::Grabbing
        );
    }

    #[test]
    fn test_a_tab_dragged_over_another_pane_joins_it_in_the_middle_or_splits_it_at_an_edge() {
        let mut app = App::new();
        let first = app.layout().focused();
        app.split_pane_with_terminal(winter_model::layout::Direction::Vertical);
        let second = app.layout().focused();
        let pane = app.pane_rect(second).expect("shown");
        let over = |x: f32, y: f32| TabDragging {
            point: Point::new(x, y),
            tab: first,
        };
        let middle = over(pane.x + pane.width / 2.0, pane.y + pane.height / 2.0);
        let edge = over(pane.x + pane.width * 0.95, pane.y + pane.height / 2.0);
        assert_eq!(
            app.drop_zone(middle).map(|(_, zone)| zone),
            Some(DropZone::Center)
        );
        assert_eq!(
            app.drop_zone(edge).map(|(_, zone)| zone),
            Some(DropZone::Right)
        );
    }

    #[test]
    fn test_the_accent_rises_over_the_border_across_the_strip_s_top_not_a_divider_ending_there() {
        let strip = Rect::new(100.0, 40.0, 200.0, 24.0);
        let fill = |rect| SolidFill {
            color: misty::Rgba::new(0, 0, 0, u8::MAX),
            rect,
        };
        let across = fill(Rect::new(0.0, 38.0, 400.0, 3.0));
        let divider_above = fill(Rect::new(150.0, 0.0, 1.0, 40.0));
        let elsewhere = fill(Rect::new(400.0, 39.0, 100.0, 1.0));
        assert_eq!(border_above(strip, &[divider_above, elsewhere]), 0.0);
        assert_eq!(border_above(strip, &[across, divider_above]), 2.0);
    }

    #[test]
    fn test_min_tab_width_shrinks_with_more_tabs_down_to_hard_floor() {
        assert_eq!(min_tab_width(1), PREFERRED_MIN_TAB_WIDTH);
        assert_eq!(min_tab_width(FULL_WIDTH_TAB_LIMIT), PREFERRED_MIN_TAB_WIDTH);
        assert!(min_tab_width(FULL_WIDTH_TAB_LIMIT + 1) < PREFERRED_MIN_TAB_WIDTH);
        assert!(min_tab_width(FULL_WIDTH_TAB_LIMIT + 2) < min_tab_width(FULL_WIDTH_TAB_LIMIT + 1));
        assert_eq!(min_tab_width(50), HARD_MIN_TAB_WIDTH);
    }
}
