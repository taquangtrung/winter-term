//! Frame composition: the panes, the bars and popups, and the canvas's images, put
//! together for one frame.

use std::collections::HashMap;
use std::time::Instant;

use crate::render::renderer::{GpuRenderer, GridStrip, LinkRun, PaneView};
use crate::render::{
    CellOverlay, CompletionRow, CompletionView, DropListView, FindView, InfoView, KeyHintView,
    PickerView, StatusSearch, ToolbarColumn, ToolbarView, cell_box, grid_area,
};
use misty::Rect;
use misty::widgets::Scrollbar;
use winter_base::remote::{self, Method};
use winter_emulator::{CursorShape, Grid};
use winter_model::editor::{Header, HeaderSegment, PathPart, PickPlacement, ScrollPosition};
use winter_model::input::PendingPrefix;
use winter_model::layout::TabId;
use winter_model::list::{ViewportSettings, configure_viewports};
use winter_model::mode::Mode;
use winter_model::paint::{Frame, Gutter, Icon};
use winter_pdf::{MarkColors, PdfEditor};
use winter_text::TextEditor;
use winter_text::settings::EditorSettings;
use winter_theme::{PdfColors, Rgb};

use super::frame_grid::{build_frame_grid, build_outlined_grid, screen_row_starts};
use super::inspect::token_inspect_popup;
use super::popups::{PickerLook, card_runs, key_hint_title, key_hint_view, session_view};
use crate::window::editor::buffers::ScreenSkip;
use crate::window::frame::pane_popups::PanePopups;
use crate::window::input::sequence::KEY_HINT_DELAY;
use crate::window::layout::bands::{PaneBands, header_bar, part_button};
use crate::window::layout::open_tabs::OpenTabs;
use crate::window::picker::picker_placement;
use crate::window::picker::sources::color_live_rows;
use crate::window::status::match_count;
use crate::window::terminal::blocks::native::{image_placements, refresh_block_textures};
use crate::window::terminal::command_marks::{self, sticky_block};
use crate::window::terminal::floating::FloatingPaint;
use crate::window::terminal::navigation::search::{
    painted_match_spans, query_match_spans, visible_match_cells,
};
use crate::window::{App, Selection};

// ========================================================================
// Constants
// ========================================================================

/// Skim's picker name: while it is open, its pane lights what it matches.
const SKIM: &str = "skim";

/// What the find card says when what is typed matches nothing.
const NO_MATCHES: &str = "No results";

// ========================================================================
// Frame composition helpers
// ========================================================================

/// Each editor on screen painted into a grid of its own, so the renderer draws
/// an editor tab through exactly the path a terminal tab takes, and its gutter
/// beside it. An editor is handed its row count first, so it can window a
/// listing longer than the pane around its own cursor.
fn paint_editors(
    open_tabs: &mut OpenTabs,
    renderer: &GpuRenderer,
    (config, settings): (&crate::config::Config, &EditorSettings),
    sentences: bool,
    panes: &[(TabId, PaneBands)],
) -> (Vec<EditorPaint>, Vec<GutterPaint>) {
    let mut paints = Vec::new();
    let mut gutters = Vec::new();
    for (id, bands) in panes {
        let rect = &bands.content;
        let (cols, rows) = renderer.grid_size_for(App::layout_rect_to_pane(*rect));
        let Some(slot) = open_tabs.page_mut(id) else {
            continue;
        };
        // The settings reach the kinds they bear on, before each paint.
        slot.page
            .with_kind_mut(|text: &mut TextEditor| text.configure(settings));
        // One sentence highlight, scroll margin, and the theme's PDF colors
        // for every pane, the window's.
        let mark_colors = pdf_mark_colors(&renderer.theme().pdf);
        slot.page.with_kind_mut(|pdf: &mut PdfEditor| {
            pdf.set_sentence_wash(sentences);
            pdf.set_scroll_margin(config.scroll_margin);
            pdf.set_mark_colors(mark_colors);
        });
        let viewport_settings = ViewportSettings {
            margin: config.scroll_margin,
            display_line_motions: config.display_line_motions,
        };
        configure_viewports(&mut *slot.page, viewport_settings);
        let wrap = slot.view.wrap;
        // The editor paints its content and fills its gutter's lanes; each
        // lane is painted into a grid of its own, in its strip beside the
        // content at the side the user chose.
        let gutter = Gutter::new(slot.page.gutter_lanes(), config.gutter_side);
        let content = slot.page.content(rows, cols, wrap);
        if let Some(strip) = bands.gutter {
            let lanes = LaneSource {
                cols,
                content: &content,
                gutter: &gutter,
                wrap,
            };
            gutters.push(gutter_paint(*id, strip, lanes, renderer, rows));
        }
        let scroll = slot.page.scroll_position();
        // The view or the cursor moved since the last paint, and a key came
        // in between: the cursor's screen row is compared, since a move that
        // scrolls the view can leave it on the same one.
        let offset = scroll.map(|pos| pos.offset);
        let moved =
            offset != slot.view.painted_offset || content.cursor_line != slot.view.cursor_line;
        let key_moved = slot.view.keyed && moved;
        slot.view.painted_offset = offset;
        slot.view.keyed = false;
        // Kept on the slot rather than in the paint, so that selecting over
        // the pane after this frame reads the rows the user can see.
        slot.view.cursor_line = content.cursor_line;
        let (grid, outlines) = build_outlined_grid(&content, renderer.theme(), cols, rows, wrap);
        slot.view.painted = Some(grid);
        // A row that wrapped pushes every row after it down the pane, and
        // the icons beside them with it.
        let starts = screen_row_starts(&content, cols, wrap);
        // A click lands on the screen row it is over, which the editor counts
        // as though none of a row's screen rows were skipped.
        let skipped = content.skipped;
        slot.view.skipped = ScreenSkip::new(starts.get(skipped.row).copied(), skipped.rows);
        // An icon sits on its row's first screen row, gone with it where
        // that is scrolled past.
        let icons = content
            .icons
            .into_iter()
            .filter(|icon| skipped.rows_of(icon.row) == 0)
            .filter_map(|icon| {
                let row = *starts.get(icon.row)?;
                Some(Icon { row, ..icon })
            })
            .collect();
        let (cell_w, cell_h) = renderer.cell_size();
        let pane = App::layout_rect_to_pane(*rect);
        // What floats over a cell is placed from where the renderer draws
        // the cell (see `cell_box`), so it sits on its row.
        let pad = renderer.pane_pad();
        let cell_box = |row: usize, col: usize| cell_box(pane, (row, col), (cell_w, cell_h), pad);
        // The popup hangs under the word it completes, on the screen row the
        // cursor's line starts on.
        let popups = slot.page.popups();
        let popup = popups.completion.and_then(|popup| {
            let caret = slot.page.caret()?;
            let row = content.cursor_line?;
            let col = caret.col.saturating_sub(popup.typed);
            Some(CompletionView {
                anchor: cell_box(row, col),
                rows: popup
                    .items
                    .into_iter()
                    .map(|item| CompletionRow {
                        detail: item.detail,
                        kind: item.kind,
                        label: item.label,
                        source: item.source.to_string(),
                    })
                    .collect(),
                selected: popup.selected,
            })
        });
        let caret_cell = slot.page.caret().and_then(|caret| {
            let row = content.cursor_line?;
            Some(cell_box(row, caret.col))
        });
        // A card hangs over the word it is about: the pointer's cell, or
        // the cursor's.
        let info = popups.card.and_then(|card| {
            let (row, col) = match card.cell {
                Some(cell) => cell,
                None => {
                    let caret = slot.page.caret()?;
                    (content.cursor_line?, caret.col)
                }
            };
            let spans = match card.styles.is_empty() {
                true => Vec::new(),
                false => card
                    .text
                    .lines()
                    .zip(&card.styles)
                    .map(|(line, styles)| card_runs(line, styles, renderer.theme()))
                    .collect(),
            };
            Some(InfoView {
                anchor: cell_box(row, col),
                footer: card.footer,
                spans,
                text: card.text,
            })
        });
        let drop_list = popups.drop_list.map(|list| {
            let (left, top, _) = cell_box(list.cell.0, list.cell.1);
            DropListView {
                cell: (cell_w, cell_h),
                cols: list.cols,
                origin: (left, top),
                rows: list.rows,
                selected: list.selected,
            }
        });
        // The header is drawn as a toolbar along the top of the pane.
        let toolbar = bands.header.map(|line| {
            let line = App::layout_rect_to_pane(line);
            let header = slot.page.header();
            // Each column's name over its content columns, where the
            // renderer draws them.
            let content = App::layout_rect_to_pane(*rect);
            let col_x = |col: usize| content.x + renderer.pane_pad() + col as f32 * cell_w;
            let columns = header
                .columns()
                .iter()
                .map(|name| ToolbarColumn {
                    align: name.align,
                    button: name.action.and_then(part_button),
                    left: col_x(name.cols.start),
                    right: col_x(name.cols.end),
                    text: name.text.clone(),
                })
                .collect();
            let root = slot
                .page
                .as_editor()
                .and_then(|editor| editor.snapshot())
                .is_some_and(|target| {
                    remote::remote_of(&target.path).is_some_and(|at| at.method == Method::Sudo)
                });
            header_bar(*id, &header, Some(slot.tab_icon()), root, columns, line)
        });
        paints.push(EditorPaint {
            caret_cell,
            completion: popup,
            cursor_line: content.cursor_line,
            cursor_line_alone: content.cursor_line_alone,
            jump_target: content.jump_target,
            drop_list,
            icons,
            info,
            outlines,
            scroll,
            key_moved,
            tab: *id,
            toolbar,
        });
    }
    (paints, gutters)
}

/// The PDF viewer's colors from the theme's `pdf` block, as RGBA bytes; one
/// the theme leaves unset, which a built-in theme never does, draws nothing.
fn pdf_mark_colors(pdf: &PdfColors) -> MarkColors {
    let rgba = |color: Option<Rgb>| color.map_or([0; 4], |c| [c.r, c.g, c.b, c.a]);
    MarkColors {
        annotation_highlight: rgba(pdf.annotation_highlight),
        annotation_note: rgba(pdf.annotation_note),
        annotation_strike_out: rgba(pdf.annotation_strike_out),
        annotation_underline: rgba(pdf.annotation_underline),
        caret: rgba(pdf.caret),
        link: rgba(pdf.link),
        search_current_dark: rgba(pdf.search_current_dark),
        search_current_light: rgba(pdf.search_current_light),
        search_match_dark: rgba(pdf.search_match_dark),
        search_match_light: rgba(pdf.search_match_light),
        selection: rgba(pdf.selection),
        sentences: [
            pdf.sentence_1,
            pdf.sentence_2,
            pdf.sentence_3,
            pdf.sentence_4,
        ]
        .map(rgba),
        spelling: rgba(pdf.spelling),
        url: rgba(pdf.url),
    }
}

/// Each terminal on screen's gutter: its commands' marks, one row of lanes per
/// row of its grid.
fn paint_terminal_gutters(
    open_tabs: &OpenTabs,
    renderer: &GpuRenderer,
    config: &crate::config::Config,
    panes: &[(TabId, PaneBands)],
) -> Vec<GutterPaint> {
    panes
        .iter()
        .filter_map(|(id, bands)| {
            let terminal = open_tabs.terminal(id)?;
            // A terminal with a header and no gutter has a strip of no width.
            let strip = bands.gutter.filter(|_| config.terminal_gutter)?;
            let rows = terminal.grid().rows();
            let gutter = Gutter::new(command_marks::gutter_lanes(), config.gutter_side);
            let content = Frame::new(vec![Vec::new(); rows])
                .with_gutter(command_marks::gutter_marks(terminal));
            let lanes = LaneSource {
                cols: terminal.grid().cols(),
                content: &content,
                gutter: &gutter,
                wrap: false,
            };
            Some(gutter_paint(*id, strip, lanes, renderer, rows))
        })
        .collect()
}

/// Pane `tab`'s gutter, painted `rows` tall: each lane of `lanes` in its own
/// grid, in its own strip of `strip`, half a column after the last (see
/// [`Gutter::lane_places`]).
fn gutter_paint(
    tab: TabId,
    strip: Rect,
    lanes: LaneSource,
    renderer: &GpuRenderer,
    rows: usize,
) -> GutterPaint {
    let cell_w = renderer.cell_size().0;
    let pad = renderer.pane_pad();
    let frames = lanes
        .gutter
        .lane_frames(lanes.content, lanes.cols, lanes.wrap);
    let places = lanes.gutter.lane_places();
    let lanes = frames
        .into_iter()
        .zip(&places)
        .enumerate()
        .map(|(at, (frame, (start, width)))| {
            let x = strip.x + start * cell_w;
            // Each strip runs on to where the next lane starts, or the last
            // to the gutter's end: its text is clipped at its right edge less
            // the padding, so a strip only as wide as its columns would shave
            // the anti-aliased edge off its last glyph.
            let end = places
                .get(at + 1)
                .map_or(strip.x + strip.width, |(next, _)| {
                    strip.x + next * cell_w + 2.0 * pad
                });
            let tight = *width as f32 * cell_w + 2.0 * pad;
            LanePaint {
                grid: build_frame_grid(&frame, renderer.theme(), *width, rows, false),
                icons: frame.icons,
                strip: Rect::new(x, strip.y, (end - x).max(tight), strip.height),
            }
        })
        .collect();
    GutterPaint { lanes, tab }
}

/// Each terminal on screen whose sticky header shows: the command its top row's
/// output belongs to, drawn as a header's path over that row, across its gutter
/// too, since the header is the pane's.
fn sticky_headers(
    open_tabs: &OpenTabs,
    panes: &[(TabId, PaneBands)],
    cell_height: f32,
) -> Vec<(TabId, ToolbarView)> {
    panes
        .iter()
        .filter_map(|(id, bands)| {
            let terminal = open_tabs.terminal(id)?;
            let block = terminal
                .scrollback()
                .blocks()
                .get(sticky_block(terminal)?)?;
            let whole = App::layout_rect_to_pane(bands.bounds);
            let top = grid_area(App::layout_rect_to_pane(bands.content), cell_height).y;
            let row = Rect::new(whole.x, top, whole.width, cell_height);
            let command = block.command.replace('\n', " ");
            let header = Header::new(vec![HeaderSegment::Path(vec![PathPart::new(command)])]);
            Some((*id, header_bar(*id, &header, None, false, Vec::new(), row)))
        })
        .collect()
}

/// One pane's rainbow-parens marks: viewport `(row, col)` plus the resolved
/// RGB to paint that bracket glyph in.
pub(super) type BracketColors = Vec<(usize, usize, (u8, u8, u8))>;

/// One frame's per-pane overlay data, in the same order as the pane rects, so
/// a pane's entry is found by its index in that list.
pub(super) struct PaneOverlays {
    pub(super) bracket_colors: Vec<BracketColors>,
    pub(super) find_labels: Vec<(usize, usize, char)>,
    pub(super) quick_select: Vec<(usize, usize, char)>,
    pub(super) search_current: Vec<Vec<(usize, usize)>>,
    pub(super) search_matches: Vec<Vec<(usize, usize)>>,
    pub(super) sentence_spans: Vec<Vec<(usize, usize, usize, u8)>>,
}

/// Everything [`build_pane_views`] reads, taken as individual field borrows so
/// the views it returns can borrow the panes while the renderer is separately
/// held mutably for the draw.
#[derive(Clone, Copy)]
struct PaneViewInput<'a> {
    blink_phase: bool,
    /// Whether blinking text is in its shown phase.
    text_blink_visible: bool,
    /// Text an input method is composing, drawn over the focused terminal.
    preedit: Option<&'a CellOverlay>,
    config: &'a crate::config::Config,
    /// The tab whose line flashes for having just taken the keyboard, and
    /// how strongly it is lit (see [`crate::window::input::focus::FocusFlash`]).
    flash: Option<(TabId, f32)>,
    focused: TabId,
    /// The focused pane's block bands, `(abs_row, rows)` in anchor order: the
    /// reserved rows a nav cursor treats as one stop, and the span the
    /// block-as-cursor outline replaces the 1-cell cursor with.
    focused_bands: &'a [(usize, usize)],
    hovered_pane: Option<TabId>,
    hovered_scrollbar_pane: Option<TabId>,
    /// The cells of the link under the pointer, in `hovered_pane`.
    hovered_link: &'a [LinkRun],
    /// The editor the keyboard last scrolled or moved the cursor of, lit as
    /// though its scrollbar were hovered.
    keyed_scrollbar_pane: Option<TabId>,
    overlays: &'a PaneOverlays,
    editor_paints: &'a [EditorPaint],
    /// Where each editor's caret sits, and whether it is typing there.
    editor_cursors: &'a std::collections::HashMap<TabId, PaneCaret>,
    /// The pane drawn as active: the focused one, or none while a popup has
    /// the keyboard, so every pane reads as inactive under it.
    active: Option<TabId>,
    rects: &'a [(TabId, Rect)],
    /// Each pane's whole area, its strip of tabs included, which its borders
    /// run along.
    areas: &'a [(TabId, Rect)],
    selection: Option<&'a Selection>,
    /// Every pane's painted gutter, editors' and terminals' alike.
    gutters: &'a [GutterPaint],
    /// The terminals whose sticky header shows, and the header.
    sticky_headers: &'a [(TabId, ToolbarView)],
    /// Every open tab: the grid each editor last painted into, and each
    /// terminal with its mode.
    tabs: &'a OpenTabs,
    /// The terminal tab actively previewing a jump or Skim, if any.
    jumping_terminal: Option<TabId>,
    window_focused: bool,
}

/// One editor tab's painted frame: the grid the editor rendered itself into, and
/// the row its cursor line sits on.
pub(in crate::window) struct EditorPaint {
    /// The cursor's cell, as its left edge, top edge, and bottom edge in
    /// surface pixels: what a list of what can be done there floats from.
    pub(in crate::window) caret_cell: Option<(f32, f32, f32)>,
    pub(in crate::window) cursor_line: Option<usize>,
    /// Whether the cursor line's band covers its screen row alone.
    pub(in crate::window) cursor_line_alone: bool,
    /// The target line when the editor is actively previewing a jump.
    pub(in crate::window) jump_target: Option<usize>,
    /// Icons to rasterize over the painted rows, each `row` already a screen
    /// row of the pane rather than the editor's own row index.
    pub(in crate::window) icons: Vec<Icon>,
    pub(in crate::window) tab: TabId,
    /// The bar the editor has drawn over its top rows, in the window's font.
    pub(in crate::window) toolbar: Option<ToolbarView>,
    /// The completion popup open at the editor's cursor.
    pub(in crate::window) completion: Option<CompletionView>,
    /// The info card open over the editor's text.
    pub(in crate::window) info: Option<InfoView>,
    /// The drop-down list open over the editor's pane.
    pub(in crate::window) drop_list: Option<DropListView>,
    /// The runs of cells drawn with a border: the occurrences of the word
    /// under the cursor.
    pub(in crate::window) outlines: Vec<(usize, usize, usize)>,
    /// Where the editor is scrolled to and how long its content is.
    pub(in crate::window) scroll: Option<ScrollPosition>,
    /// Whether a key scrolled the editor or moved its cursor since its last
    /// paint.
    pub(in crate::window) key_moved: bool,
}

/// One pane's gutter, painted: each of its lanes.
pub(in crate::window) struct GutterPaint {
    pub(in crate::window) lanes: Vec<LanePaint>,
    pub(in crate::window) tab: TabId,
}

/// One lane of a gutter, painted: the grid it was painted into, the icons of
/// its marks, and the strip it is drawn in.
pub(in crate::window) struct LanePaint {
    pub(in crate::window) grid: Grid,
    /// The icons of the marks, placed in the strip: each `row` a screen row
    /// and each `col` a column of the lane's own.
    pub(in crate::window) icons: Vec<Icon>,
    pub(in crate::window) strip: Rect,
}

/// What a gutter's lanes are painted from: the gutter, the content whose
/// rows they stand beside, and how that content wraps.
struct LaneSource<'a> {
    cols: usize,
    content: &'a Frame,
    gutter: &'a Gutter,
    wrap: bool,
}

/// Which pane's scrollbar is drawn undimmed, and which in the hover accent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LitScrollbars {
    active: Option<TabId>,
    hovered: Option<TabId>,
}

impl LitScrollbars {
    /// The scrollbar under the pointer first; then the focused editor's, while
    /// the keyboard is what last scrolled it or moved its cursor, so it stands out wherever the
    /// pointer rests; then the pane under the pointer, the active pane, and
    /// the focused one. `keyed` counts only while its pane has the keyboard.
    fn resolve(
        hovered_scrollbar: Option<TabId>,
        keyed: Option<TabId>,
        hovered_pane: Option<TabId>,
        active: Option<TabId>,
        focused: TabId,
    ) -> Self {
        let keyed = keyed.filter(|tab| *tab == focused);
        let hovered = hovered_scrollbar.or(keyed);
        Self {
            active: hovered.or(hovered_pane).or(active).or(Some(focused)),
            hovered,
        }
    }
}

/// Puts each pane's scrollbar from `bars` on `views`, as of `now`: held in
/// full while its tab is focused or under the pointer, lit while the
/// pointer or the keys last used it, and dimmed unless it is the active
/// one.
fn show_scrollbars(
    bars: &mut HashMap<TabId, Scrollbar>,
    bars_across: &mut HashMap<TabId, Scrollbar>,
    rects: &[(TabId, Rect)],
    views: &mut [PaneView<'_>],
    hovered_pane: Option<TabId>,
    window_focused: bool,
    now: Instant,
) {
    for (tab, rect) in rects {
        let pane = App::layout_rect_to_pane(*rect);
        let Some(view) = views.iter_mut().find(|view| view.rect == pane) else {
            continue;
        };
        let held = (view.focused && window_focused) || hovered_pane == Some(*tab);
        if let Some(bar) = bars.get_mut(tab) {
            show_scrollbar(bar, view, held, now);
        }
        if let Some(bar) = bars_across.get_mut(tab) {
            light_scrollbar(bar, view, held, now);
            view.scrollbar_across = Some(*bar);
        }
    }
}

/// Puts `bar`, laid out over its tab's rows, on `view` to draw, as of
/// `now`: `held` in full while its tab is wanted.
fn show_scrollbar(bar: &mut Scrollbar, view: &mut PaneView<'_>, held: bool, now: Instant) {
    light_scrollbar(bar, view, held, now);
    view.scrollbar = Some(*bar);
}

/// Holds, lights, and dims `bar` as its pane `view` says, as of `now`.
fn light_scrollbar(bar: &mut Scrollbar, view: &PaneView<'_>, held: bool, now: Instant) {
    bar.set_held(held, now);
    bar.set_keyed(view.scrollbar_hover, now);
    bar.set_dimmed(!view.scrollbar_active || view.dim);
}

impl App {
    /// When the next frame of a scrollbar fading out is due, asking `cx`
    /// for it; `None` while none is.
    pub(in crate::window) fn scrollbars_deadline(
        &self,
        cx: &mut misty::EventCx<'_>,
    ) -> Option<Instant> {
        let now = Instant::now();
        let next = self
            .parts
            .scrollbars
            .values()
            .chain(self.parts.scrollbars_across.values())
            .filter_map(|bar| bar.next_frame(self.config.scrollbar, now))
            .min()?;
        cx.request_redraw_at(next);
        Some(next)
    }
}

/// Build one `PaneView` per laid-out pane: what the renderer should draw for
/// that pane this frame.
fn build_pane_views<'a>(input: PaneViewInput<'a>) -> Vec<PaneView<'a>> {
    let PaneViewInput {
        active,
        blink_phase,
        text_blink_visible,
        preedit,
        config,
        flash,
        focused,
        focused_bands,
        hovered_pane,
        hovered_scrollbar_pane,
        hovered_link,
        keyed_scrollbar_pane,
        overlays,
        editor_cursors,
        editor_paints,
        rects,
        areas,
        selection,
        gutters,
        sticky_headers,
        tabs,
        jumping_terminal,
        window_focused,
    } = input;
    let lit = LitScrollbars::resolve(
        hovered_scrollbar_pane,
        keyed_scrollbar_pane,
        hovered_pane,
        active,
        focused,
    );
    let mut views: Vec<PaneView> = Vec::new();
    for (i, (id, rect)) in rects.iter().enumerate() {
        let area = areas
            .iter()
            .find(|(pane, _)| pane == id)
            .map_or(*rect, |(_, area)| *area);
        let scrollbar_active = lit.active == Some(*id);
        let scrollbar_hover = lit.hovered == Some(*id);
        let gutter: Vec<GridStrip> = gutters
            .iter()
            .filter(|gutter| gutter.tab == *id)
            .flat_map(|gutter| &gutter.lanes)
            .map(|lane| GridStrip {
                grid: &lane.grid,
                rect: App::layout_rect_to_pane(lane.strip),
            })
            .collect();
        // An editor tab paints a grid of its own; every other tab drawn is a
        // terminal.
        if let Some(paint) = editor_paints.iter().find(|paint| paint.tab == *id) {
            let view = tabs.page(id).map(|slot| slot.view);
            if let Some(grid) = view.and_then(|view| view.painted.as_ref()) {
                views.push(editor_pane_view(
                    paint,
                    grid,
                    gutter,
                    *rect,
                    area,
                    active == Some(*id),
                    window_focused,
                    config,
                    blink_phase,
                    selection.filter(|s| s.tab == *id),
                    editor_cursors.get(id).copied(),
                    &overlays.search_matches[i],
                    &overlays.search_current[i],
                    flash_strength(flash, *id),
                    scrollbar_active,
                    scrollbar_hover,
                ));
            }
        } else if let Some(terminal) = tabs.terminal(id) {
            let (sel_tuple, sel_block) = match selection {
                Some(s) if s.tab == *id => (
                    Some((s.start_row, s.start_col, s.end_row, s.end_col)),
                    s.block,
                ),
                _ => (None, false),
            };
            let labels = if *id == focused && !overlays.quick_select.is_empty() {
                Some(overlays.quick_select.as_slice())
            } else {
                None
            };
            // Each terminal's cursor follows its own mode (stored per terminal), so a
            // non-focused terminal shows the configured shape for its mode rather
            // than always reverting to a stale Block the shell reported via
            // DECSCUSR.
            let pane_mode = tabs.mode(id).unwrap_or_default();
            let is_active = active == Some(*id);
            let nav_cursor = if is_active && matches!(pane_mode, Mode::Normal | Mode::Visual) {
                tabs.nav_cursor(id)
            } else {
                None
            };
            // The block-as-cursor: while the traversal cursor sits inside a
            // rich block's reserved band, the band itself is the cursor. The
            // span is clipped to the viewport so an outline never draws past
            // an edge the image itself is cropped at.
            let block_band = nav_cursor.and_then(|(nav_row, _)| {
                focused_bands.iter().find_map(|&(abs_row, band_rows)| {
                    let top = terminal.grid().to_viewport_row(abs_row);
                    let bottom = top + band_rows as isize;
                    let rows = terminal.grid().rows() as isize;
                    let (start, end) = (top.max(0), bottom.min(rows));
                    let nav = nav_row as isize;
                    (nav >= start && nav < end)
                        .then(|| (start.max(0) as usize, (end - start).max(1) as usize))
                })
            });
            // The cursor-line band is not focus-gated: a terminal left in Normal
            // mode keeps showing where its cursor is, so switching panes (and
            // back) doesn't lose your place. Only the cursor block itself is
            // drawn for the focused terminal alone.
            let raw_cursor_line = cursor_line_row(pane_mode, tabs.nav_cursor(id));
            let (cursor_line_row, jump_target_row) = if jumping_terminal == Some(*id) {
                (None, raw_cursor_line)
            } else {
                (raw_cursor_line, None)
            };
            // The line the eye goes to: the traversal cursor's while one is
            // up, else the shell's cursor's, when it is scrolled into view.
            let grid = terminal.grid();
            let looked_at = tabs
                .nav_cursor(id)
                .map(|(row, _)| row)
                .unwrap_or(grid.cursor().0 + grid.scroll_offset());
            let line_flash = flash_strength(flash, *id)
                .filter(|_| looked_at < grid.rows())
                .map(|strength| (looked_at, strength));
            let config_shape = match pane_mode {
                Mode::Insert => config.cursor.insert,
                Mode::Normal => config.cursor.normal,
                Mode::Visual => config.cursor.visual,
            };
            let cursor_shape = effective_cursor_shape(
                !terminal.is_at_prompt(),
                terminal.grid().reported_cursor_shape(),
                config_shape,
            );
            let hovered_link = match hovered_pane == Some(*id) {
                true => hovered_link,
                false => &[],
            };
            // Text being composed in an input method sits where the cursor
            // is, and stands in for it until it is committed.
            let pane_preedit = preedit.filter(|_| *id == focused);
            let PaneCursor {
                unfocused: cursor_unfocused,
                visible: cursor_visible,
            } = pane_cursor(
                PaneFocus {
                    pane: is_active,
                    window: window_focused,
                },
                !terminal.grid().cursor_visible() || pane_preedit.is_some(),
                &config.cursor,
                blink_phase,
            );
            views.push(PaneView {
                overlay: pane_preedit,
                blink_visible: text_blink_visible,
                bracket_colors: &overlays.bracket_colors[i],
                block_band,
                cursor_shape,
                cursor_unfocused,
                cursor_visible,
                dim: !is_active && config.dim_inactive,
                focused: is_active,
                grid: terminal.grid(),
                gutter,
                hovered_link,
                labels,
                find_labels: if *id == focused {
                    &overlays.find_labels
                } else {
                    &[]
                },
                nav_cursor,
                cursor_line_alone: false,
                cursor_line_row,
                jump_target_row,
                line_flash,
                // The Normal-mode cursor blinks on the same timer as the
                // shell's, so it's as easy to spot while navigating, but
                // holds steady, in its unfocused form, while the window
                // lacks focus.
                nav_cursor_visible: cursor_unfocused || !config.cursor.blink || blink_phase,
                rect: App::layout_rect_to_pane(*rect),
                area: App::layout_rect_to_pane(area),
                scroll_offset: terminal.grid().scroll_offset(),
                scrollbar_active,
                scrollbar_cover: 0.0,
                scrollbar_hover,
                // The fade is laid on once every pane is built.
                scrollbar: None,
                scrollbar_across: None,
                search_matches: &overlays.search_matches[i],
                search_current: &overlays.search_current[i],
                sentence_spans: &overlays.sentence_spans[i],
                outlines: &[],
                selection: sel_tuple,
                selection_block: sel_block,
                toolbar: sticky_headers
                    .iter()
                    .find(|(tab, _)| tab == id)
                    .map(|(_, header)| header),
                url_underline: config.url_underline,
            });
        }
    }

    views
}

/// Build the view for an editor tab.
///
/// An editor has no terminal caret of its own, so the cursor is parked out of
/// bounds (suppressing it) and the cursor line marks where the editor's own
/// selection sits. A text selection over the editor is drawn here the same way a
/// terminal draws one: the rows it names are the editor's, so it has to be
/// resolved against the grid the editor painted.
/// Where a pane's caret is drawn and how it reads: the cell it is on, and
/// whether what is happening there is typing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) struct PaneCaret {
    pub(in crate::window) col: usize,
    pub(in crate::window) insert: bool,
    pub(in crate::window) row: usize,
}

impl PaneCaret {
    /// A caret on `(row, col)` that is not typing.
    pub(super) fn at(row: usize, col: usize) -> Self {
        Self {
            col,
            insert: false,
            row,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn editor_pane_view<'a>(
    paint: &'a EditorPaint,
    grid: &'a Grid,
    gutter: Vec<GridStrip<'a>>,
    rect: Rect,
    area: Rect,
    focused: bool,
    window_focused: bool,
    config: &crate::config::Config,
    blink_phase: bool,
    selection: Option<&'a Selection>,
    text_cursor: Option<PaneCaret>,
    search_matches: &'a [(usize, usize)],
    search_current: &'a [(usize, usize)],
    flash: Option<f32>,
    scrollbar_active: bool,
    scrollbar_hover: bool,
) -> PaneView<'a> {
    let (sel_tuple, sel_block) = match selection {
        Some(s) => (
            Some((s.start_row, s.start_col, s.end_row, s.end_col)),
            s.block,
        ),
        None => (None, false),
    };
    // A caret in an editor that does not have the keyboard, because another pane
    // does or because the window lost focus, is drawn hollow.
    let caret_unfocused = text_cursor.is_some() && !(focused && window_focused);
    let scroll_offset = paint
        .scroll
        .map_or(0, |pos| pos.to_scroll_params(grid.rows()).0);
    PaneView {
        overlay: None,
        // Editors draw no program output, so nothing in them blinks.
        blink_visible: true,
        bracket_colors: &[],
        block_band: None,
        // An editor's caret is a block over the cell it is on, as the traversal
        // cursor is everywhere else; an editor taking typed text takes the shape
        // the terminal's own cursor has while typing, so the two read apart at
        // a glance. Without the keyboard it is the block's hollow outline,
        // whatever it was, since that is the one unfocused form that cannot be
        // mistaken for an insert cursor.
        cursor_shape: match text_cursor.map(|caret| caret.insert) {
            Some(true) if !caret_unfocused => config.cursor.insert,
            _ => CursorShape::Block,
        },
        cursor_unfocused: caret_unfocused,
        cursor_visible: false,
        dim: !focused && config.dim_inactive,
        focused,
        grid,
        gutter,
        hovered_link: &[],
        labels: None,
        find_labels: &[],
        // Out of bounds when there is no text cursor, which suppresses it: a
        // editor has no caret of its own, so the cursor line is the only mark of
        // where the editor's own selection sits.
        nav_cursor: Some(
            text_cursor
                .map(|caret| (caret.row, caret.col))
                .unwrap_or((grid.rows(), grid.cols())),
        ),
        cursor_line_alone: paint.cursor_line_alone,
        cursor_line_row: paint.cursor_line,
        jump_target_row: paint.jump_target,
        // The caret's line while there is one, else the line the editor marks.
        line_flash: flash.and_then(|strength| {
            let row = text_cursor.map(|caret| caret.row).or(paint.cursor_line)?;
            Some((row, strength))
        }),
        // The caret blinks with the global `cursor.blink` setting, on the same
        // timer as a terminal's, and holds steady when it is drawn hollow.
        nav_cursor_visible: text_cursor.is_some()
            && (caret_unfocused || !config.cursor.blink || blink_phase),
        rect: App::layout_rect_to_pane(rect),
        area: App::layout_rect_to_pane(area),
        scroll_offset,
        scrollbar_active,
        scrollbar_cover: 0.0,
        scrollbar_hover,
        // The fade is laid on once every pane is built.
        scrollbar: None,
        scrollbar_across: None,
        search_matches,
        search_current,
        sentence_spans: &[],
        outlines: &paint.outlines,
        selection: sel_tuple,
        selection_block: sel_block,
        toolbar: paint.toolbar.as_ref(),
        url_underline: false,
    }
}

/// Whether a text caret is drawn this frame. It blinks with the terminal's
/// cursor: the same clock, shown again on every key press, steady when
/// blinking is off. In a window without the keyboard it is steady too, as the
/// blink clock is paused there and could have stopped on the dark phase.
fn is_caret_lit(blink: bool, window_focused: bool, blink_phase: bool) -> bool {
    !blink || !window_focused || blink_phase
}

/// Which of a pane and its window have the keyboard.
#[derive(Clone, Copy)]
struct PaneFocus {
    pane: bool,
    window: bool,
}

/// How a terminal pane's cursor is drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PaneCursor {
    /// Drawn as a hollow outline, whatever its shape: the pane is not
    /// receiving keystrokes.
    unfocused: bool,
    /// Drawn at all, this frame.
    visible: bool,
}

/// How to draw a terminal pane's cursor. A pane not receiving keystrokes,
/// because another pane has them or the window does not, shows a hollow
/// cursor, steady (blinking would fight that signal by hiding it half the
/// time), unless `hide-in-inactive` hides it in a pane that is not focused.
/// `hidden` is everything that takes the cursor away outright: an overlay
/// with the keyboard, a program hiding it (DECTCEM), text being composed.
fn pane_cursor(
    focus: PaneFocus,
    hidden: bool,
    cursor: &crate::config::CursorConfig,
    blink_phase: bool,
) -> PaneCursor {
    let unfocused = !focus.pane || !focus.window;
    let visible = if hidden {
        false
    } else if !focus.pane {
        !cursor.hide_in_inactive
    } else if unfocused {
        true
    } else {
        !cursor.blink || blink_phase
    };
    PaneCursor { unfocused, visible }
}

// ========================================================================
// App: rendering
// ========================================================================

/// A search the find card shows: what it searches, which way, what has been
/// typed, and where the caret is in it while it is typed.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::window) struct FindTarget {
    /// Where the caret is in the query, drawn only while it is typed.
    pub(in crate::window) caret: usize,
    /// `/` down the text, `?` back up it.
    pub(in crate::window) label: String,
    pub(in crate::window) query: String,
    /// The tab being searched, whose pane the popup hangs from.
    pub(in crate::window) tab: TabId,
    /// Whether the query is being typed, rather than stepped through with
    /// `n` and `N` once it ran.
    pub(in crate::window) typing: bool,
}

impl App {
    /// The search for the find popup at the top-right of the pane it
    /// searches: the terminal's `/` line or an editor's search question
    /// while typed, then the focused tab's search until it ends (`Esc`), so
    /// `n` and `N` show where they went. Every other question is asked in a
    /// dialog (see [`App::input_view`]), which the popup leaves alone.
    pub(in crate::window) fn find_target(&self) -> Option<FindTarget> {
        if self.input.keys.prefix == PendingPrefix::SearchInput {
            let label = match self.term.search.reverse {
                true => "?",
                false => "/",
            };
            return Some(FindTarget {
                caret: self.term.search.caret(),
                label: label.to_string(),
                query: self.term.search.query.clone().unwrap_or_default(),
                tab: self.tabs.layout.focused(),
                typing: true,
            });
        }
        if let Some(prompt) = self.parts.editor_prompt() {
            prompt.typed_search()?;
            return Some(FindTarget {
                caret: prompt.field.col(),
                label: prompt.request.label.clone(),
                query: prompt.field.text().to_string(),
                tab: prompt.tab,
                typing: true,
            });
        }
        if self.parts.overlay.is_some() {
            return None;
        }
        let shown = self.shown_search()?;
        let label = match shown.reverse {
            true => "?",
            false => "/",
        };
        Some(FindTarget {
            caret: shown.query.chars().count(),
            label: label.to_string(),
            query: shown.query,
            tab: self.tabs.layout.focused(),
            typing: false,
        })
    }

    /// The cells a search lights up in tab `id`: every match, then the one
    /// the search is on, which is drawn in a color of its own. The query is
    /// what a search question has had typed so far while one is open, and
    /// the live search otherwise, so an editor's matches stay lit after `Enter`
    /// exactly as a terminal's do. A search is of the focused tab alone: the
    /// other panes in view light nothing.
    /// While Skim is open over tab `id`, what its query matches on screen:
    /// every match, and the selected row's as the current one, as a `/`
    /// search lights them. `None` while Skim is not open.
    fn skim_highlight_cells(&self, id: TabId) -> Option<(Cells, Cells)> {
        let picker = self.parts.picker().filter(|picker| picker.id() == SKIM)?;
        let query = misty::picker::Query::parse(picker.query());
        if query.is_empty() {
            return Some(Default::default());
        }
        let (grid, current_row) = match self.open_tabs.terminal(&id) {
            Some(terminal) => {
                let grid = terminal.grid();
                let top = grid.to_absolute_row(0);
                let row = self
                    .nav_cursor(id)
                    .and_then(|(row, _)| row.checked_sub(top));
                (grid, row)
            }
            None => {
                let slot = self.open_tabs.page(&id)?;
                (slot.view.painted.as_ref()?, slot.view.cursor_line)
            }
        };
        let spans = query_match_spans(grid, &query);
        let cells =
            |&(row, start, end): &(usize, usize, usize)| (start..end).map(move |col| (row, col));
        let current = spans.iter().filter(|span| Some(span.0) == current_row);
        Some((
            spans.iter().flat_map(cells).collect(),
            current.flat_map(cells).collect(),
        ))
    }

    pub(super) fn search_highlight_cells(&self, id: TabId, focused: TabId) -> (Cells, Cells) {
        if id != focused {
            return Default::default();
        }
        if let Some(cells) = self.skim_highlight_cells(id) {
            return cells;
        }
        let typed = self
            .parts
            .editor_prompt()
            .and_then(|prompt| prompt.typed_search())
            .map(|(text, _)| text);
        // A page's search is its own; a terminal's lights only the tab it
        // belongs to.
        let live = match self.open_tabs.page(&id) {
            Some(slot) => slot.page.shown_search().map(|shown| shown.query),
            None => self
                .term
                .search
                .query
                .clone()
                .filter(|_| self.term.search.tab == Some(id)),
        };
        let Some(query) = typed.or(live).filter(|query| !query.is_empty()) else {
            return Default::default();
        };
        if let Some(terminal) = self.open_tabs.terminal(&id) {
            let grid = terminal.grid();
            // The focused match's position is absolute, so it only contributes
            // cells while the row it sits on is actually on screen.
            let top = grid.to_absolute_row(0);
            let current = match self.term.search.current {
                Some((tab, (abs_row, col)))
                    if tab == id && (top..top + grid.rows()).contains(&abs_row) =>
                {
                    let len = query.chars().count().max(1);
                    (0..len).map(|k| (abs_row - top, col + k)).collect()
                }
                _ => Vec::new(),
            };
            return (visible_match_cells(grid, &query), current);
        }
        let Some(slot) = self.open_tabs.page(&id) else {
            return Default::default();
        };
        let Some(grid) = slot.view.painted.as_ref() else {
            return Default::default();
        };
        let spans = painted_match_spans(grid, &query);
        // An editor's search moves its cursor, so the match the cursor is on is
        // the current one: the one under the caret where the editor has one,
        // else the one on the cursor's row nearest it, so a caret a column
        // off its match (a row's padding the editor does not count) still
        // marks one.
        let caret = slot.page.caret().map(|caret| caret.col);
        let current = slot
            .view
            .cursor_line
            .and_then(|row| current_span(&spans, row, caret));
        let cells =
            |&(row, start, end): &(usize, usize, usize)| (start..end).map(move |col| (row, col));
        (
            spans.iter().flat_map(cells).collect(),
            current.into_iter().flat_map(cells).collect(),
        )
    }

    /// Draw the window's frame into `target`, a texture as large as the
    /// window.
    pub(in crate::window) fn render_frame(&mut self) {
        // What is about to be drawn is the current state, so the pending-repaint
        // flag is spent here. Clearing it at the top rather than the bottom keeps
        // a change made while this frame is being built from being swallowed: it
        // sets the flag again and earns its own frame.
        self.dirty = false;
        self.runtime.last_frame_at = Some(Instant::now());
        // This frame shows all the output read so far.
        self.runtime.output_frame_due = None;
        // Panels are measured in logical pixels, at the window's scale.
        if let Some(scale) = self
            .renderer
            .as_ref()
            .map(|renderer| renderer.scale_factor())
        {
            self.tabs.layout.set_scale(scale as f32);
        }
        // What came into sight or went since the last frame hears so; the
        // views shown then show the window as it is now: the outline of the
        // tab worked in, the builds.
        self.sync_shown();
        // A tab's search, read from the tab, may have shown or ended since:
        // the status bar it forces on gives the panes a row back or takes one.
        let status_bar_shown = self.status_bar_visible();
        if status_bar_shown != self.parts.status_bar_shown {
            self.parts.status_bar_shown = status_bar_shown;
            self.resize_all_panes();
        }
        self.mark_agents_seen();
        self.mark_news_seen();
        self.sync_panel_views();
        self.follow_terminal_programs();
        self.follow_terminal_headers();
        self.take_agents_page_requests();
        // A dialog held back while another was up opens once that one has
        // been answered, which every answer repaints after.
        self.open_held_dialog();
        // Notices float as misty's cards in the top-right corner, or sit in
        // the status bar after its mode; never both.
        self.sync_notice_routing();
        let notice = self.status_notice();
        // A live `/` search forces the status bar on for its duration even if
        // it's configured hidden: it's the only place search feedback (query
        // text, match position) is shown, so there'd otherwise be nowhere to
        // put it. Reverts to the configured visibility as soon as the search
        // ends (`search.query` back to `None`). Shared with `viewport_rect`/
        // `resize_all_panes` via `status_bar_visible` so pane geometry and the
        // PTY's row count always agree with what's drawn here.
        let status_enabled = self.status_bar_visible();
        // Built before the renderer is borrowed too: it fills the palette's
        // icon cache, which needs the app mutably.
        let mut palette_view = self.palette_popup();
        let mut input_view = self.input_view();
        // Read this frame's geometry and theme through a shared borrow, so the
        // per-pane data below can be built with ordinary `&self` methods. The
        // renderer is only taken mutably once that data is in hand.
        let Some(renderer) = self.renderer.as_ref() else {
            return;
        };
        let (full_cols, full_rows) = renderer.grid_size();
        let (cw, ch) = renderer.cell_size();
        let viewport = self.content_band(cw, ch, full_cols, full_rows, status_enabled);
        let panes: Vec<(TabId, PaneBands)> = self
            .pane_bounds_in(viewport)
            .into_iter()
            .map(|(id, bounds)| (id, self.pane_bands(id, bounds)))
            .collect();
        let rects: Vec<(TabId, Rect)> = panes
            .iter()
            .map(|(id, bands)| (*id, bands.content))
            .collect();
        let bounds: Vec<(TabId, Rect)> = panes
            .iter()
            .map(|(id, bands)| (*id, bands.bounds))
            .collect();
        let areas = self.layout().rects(viewport);
        let focused = self.tabs.layout.focused();
        // The status bar tells of the tab input goes to.
        let input_tab = self.input_tab();
        let mode = self.open_tabs.mode(&input_tab);
        let sentences = self.sentence_highlight();
        let settings = self.editor_settings();
        let (editor_paints, mut gutters) = paint_editors(
            &mut self.open_tabs,
            renderer,
            (&self.config, &settings),
            sentences,
            &panes,
        );
        gutters.extend(paint_terminal_gutters(
            &self.open_tabs,
            renderer,
            &self.config,
            &panes,
        ));
        let sticky = match self.config.terminal_sticky_command {
            true => sticky_headers(&self.open_tabs, &panes, ch),
            false => Vec::new(),
        };
        let terminal_headers: Vec<ToolbarView> = panes
            .iter()
            .filter_map(|(id, bands)| {
                let header = self.terminal_header(*id)?;
                let line = App::layout_rect_to_pane(bands.header?);
                Some(header_bar(*id, &header, None, false, Vec::new(), line))
            })
            .collect();
        // Painting loaded each pane's view in turn; what the status bar and
        // the caret read next is the focused tab's.
        self.open_tabs.load_view(focused);
        if let Some(paint) = editor_paints.iter().find(|paint| paint.key_moved) {
            self.input.pointer.scrollbar_keyed = Some(paint.tab);
        }
        // A list of what can be done at the cursor floats from the asking
        // editor's cursor; one whose editor is not shown is centred instead.
        if let (Some(view), Some(pick)) = (palette_view.as_mut(), self.parts.editor_pick())
            && pick.placement == PickPlacement::Cursor
            && pick.origin.is_none()
        {
            view.anchor = editor_paints
                .iter()
                .find(|paint| paint.tab == pick.tab)
                .and_then(|paint| paint.caret_cell);
        }
        // A dropdown hangs under the header part pressed to open it.
        if let (Some(view), Some(pick)) = (palette_view.as_mut(), self.parts.editor_pick())
            && pick.placement == PickPlacement::HeaderPart
        {
            view.anchor = pick.header_part;
        }
        // A picker is drawn on what it belongs to: the card of the action menu
        // that asked for it, the tab it is about, docked at its foot for a live
        // one, or the window.
        if let (Some(view), Some(picker), Some(owner)) = (
            palette_view.as_mut(),
            self.parts.picker(),
            self.parts.picker_owner(),
        ) {
            let at_bottom = picker.preview_kind() == misty::picker::PreviewKind::Live
                || self.parts.editor_pick().is_some_and(|pick| {
                    pick.placement == winter_model::editor::PickPlacement::EditorBottom
                });
            let floating = self.floating_terminal_shown().map(|tab| {
                let text = self.floating_terminal_text();
                (tab, (text.x, text.y, text.width, text.height))
            });
            let rect_of = |tab: TabId| {
                pane_rect_of(&bounds, tab).or_else(|| {
                    floating
                        .filter(|(shown, _)| *shown == tab)
                        .map(|(_, rect)| rect)
                })
            };
            view.placement = picker_placement(owner, at_bottom, rect_of);
        }
        // An editor's question opens on the editor card in its pane too,
        // where no action menu card was left for it.
        if let (Some(view), Some(prompt)) = (input_view.as_mut(), self.parts.editor_prompt()) {
            view.pane = pane_rect_of(&bounds, prompt.tab);
        }
        // The Floating Terminal's marks are worked out as a pane's are, its
        // entry after the panes'.
        let floating_text = self
            .floating_terminal_shown()
            .map(|tab| (tab, self.floating_terminal_text()));
        let overlay_rects: Vec<(TabId, Rect)> =
            rects.iter().copied().chain(floating_text).collect();
        let overlays = self.build_pane_overlays(&overlay_rects, renderer.theme());
        let floating_marks = rects.len();
        let hovered_pane = self
            .input
            .pointer
            .in_window
            .then(|| self.hovered_pane(&bounds))
            .flatten();
        let search = self.status_search();
        // Built only for a bar that shows: building it reads the disk.
        // Misty's status bar draws it over the frame.
        let _ = notice;
        self.parts.drawn_status = status_enabled
            .then(|| self.build_status_bar(mode, renderer.theme(), search, &input_tab));
        // As tall as misty draws it in its font, so the line above it lands
        // on its top edge.
        let status = status_enabled.then(|| {
            self.status_bar_height()
                .unwrap_or_else(|| crate::render::status_bar_height_px(ch))
        });
        self.parts.drawn_find = self.find_popup(&rects);
        // The key menus are sized to, and centred in, the focused pane: the
        // whole of it, its gutter and header too, not just its text.
        let focused_pane = pane_rect_of(&bounds, focused);
        // Misty draws the key menu over the frame, centred in the focused
        // pane, holding where it was dragged and the size it grew to.
        self.parts.drawn_action_menu = self
            .action_menu_popup(focused)
            .map(|tr| tr.with_anchor_rect(focused_pane));
        // Misty draws the key-hint dialog centered over the whole window.
        self.parts.drawn_key_hint = self.key_hint_popup(focused);
        self.parts.drawn_token_inspect =
            rects
                .iter()
                .find(|(id, _)| *id == focused)
                .and_then(|(_, rect)| {
                    token_inspect_popup(
                        &mut self.open_tabs,
                        self.host.editor_cursor.as_ref(),
                        self.host.token_inspect,
                        (focused, App::layout_rect_to_pane(*rect)),
                        ((cw, ch), renderer.pane_pad()),
                        renderer.theme(),
                    )
                });
        // Gathered before the renderer is held mutably: the bands read app
        // state the views below borrow alongside it.
        let focused_bands = self.term.block_bands(self.open_tabs.buffer_of(&focused));
        // Rasterized before the renderer is taken mutably below, since filling
        // the icon cache needs it mutably too.
        // Only where the keys go: a completion list in a pane typed into no
        // longer would answer nothing.
        let keyed = (self.input.focus.window).then_some(focused);
        self.parts.pane_popups = editor_paints
            .iter()
            .map(|paint| PanePopups {
                completion: paint
                    .completion
                    .clone()
                    .filter(|_| Some(paint.tab) == keyed),
                drop_list: paint.drop_list.clone(),
                info: paint.info.clone(),
            })
            .collect();
        let icon_placements = self.icon_placements(&editor_paints, &gutters, &rects, (cw, ch));
        let shown_editors: Vec<TabId> = editor_paints.iter().map(|paint| paint.tab).collect();
        let picture_placements = self.editor_canvas_placements(&shown_editors, &rects, ch);
        let editor_cursors = self.editor_carets();

        let preedit = self.preedit_overlay(focused);
        let active = self.active_pane();
        let floating = self.floating_terminal_shown().map(|tab| {
            (
                tab,
                self.floating_terminal_frame(),
                self.floating_terminal_text(),
            )
        });
        // What reads the cursor's blink clock: a field's caret over the
        // panes, the Floating Terminal's cursor, and the focused pane's
        // terminal cursor or editor caret. The clock runs only while one is
        // drawn.
        let popup_caret =
            palette_view.is_some() || input_view.is_some() || self.parts.drawn_find.is_some();
        let pane_cursor = active.is_some_and(|tab| {
            editor_cursors.contains_key(&tab) || self.open_tabs.terminal(&tab).is_some()
        });
        self.blink.set_cursor_shown(
            popup_caret || floating.is_some() || pane_cursor,
            Instant::now(),
        );

        let now = Instant::now();
        self.sync_scrollbars(now);
        let hovered_scrollbar_pane = self.scrollbar_under_pointer();
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        refresh_block_textures(
            &mut self.term.image_blocks,
            &self.open_tabs,
            &rects,
            ch,
            renderer,
        );
        let mut placements = image_placements(
            &self.term.image_blocks,
            &self.open_tabs,
            &rects,
            (ch, renderer.pane_pad()),
            &editor_paints,
        );
        placements.extend(picture_placements);
        placements.extend(icon_placements);
        let mut views = build_pane_views(PaneViewInput {
            active,
            blink_phase: self.blink.phase,
            text_blink_visible: self.blink.text.is_visible(),
            preedit: preedit.as_ref(),
            config: &self.config,
            flash: self
                .input
                .focus
                .flash
                .and_then(|flash| Some((flash.tab, flash.strength(Instant::now())?))),
            focused,
            focused_bands: &focused_bands,
            hovered_pane,
            hovered_scrollbar_pane,
            hovered_link: self
                .input
                .pointer
                .hovered_link
                .as_ref()
                .map_or(&[], |link| link.runs.as_slice()),
            keyed_scrollbar_pane: self.input.pointer.scrollbar_keyed,
            overlays: &overlays,
            editor_cursors: &editor_cursors,
            editor_paints: &editor_paints,
            rects: &rects,
            areas: &areas,
            selection: self.term.selection.span.as_ref(),
            gutters: &gutters,
            sticky_headers: &sticky,
            tabs: &self.open_tabs,
            jumping_terminal: self.term.skim_origin.map(|(tab, _)| tab),
            window_focused: self.input.focus.window,
        });
        // Misty's quick pick draws the picker over the frame.
        self.pickers.drawn = palette_view.take();
        renderer.prepare(status, &placements);
        self.parts.drawn_dialog = input_view.take();
        // Misty draws the toolbars and the panes from what the renderer
        // resolved of them.
        // Each bar runs up to the separator at its pane's right, not under it.
        let panes: Vec<Rect> = views.iter().map(|view| view.rect).collect();
        for view in &mut views {
            view.scrollbar_cover = renderer.separator_cover(view.rect, &panes);
        }
        show_scrollbars(
            &mut self.parts.scrollbars,
            &mut self.parts.scrollbars_across,
            &rects,
            &mut views,
            hovered_pane,
            self.input.focus.window,
            now,
        );
        self.parts.drawn_toolbars = views
            .iter()
            .filter_map(|view| view.toolbar.cloned())
            .chain(terminal_headers)
            .collect();
        self.parts.drawn_panes = views
            .iter()
            .flat_map(|view| renderer.paint_pane(view))
            .collect();
        self.parts.drawn_separators = renderer.paint_separators(&views);
        let blinks = floating::Blinks {
            cursor: self.blink.phase,
            text: self.blink.text.is_visible(),
        };
        self.parts.drawn_floating = floating.and_then(|(tab, frame, text)| {
            let marks = floating::FloatingMarks {
                bracket_colors: &overlays.bracket_colors[floating_marks],
                find_labels: &overlays.find_labels,
                hovered_link: self
                    .input
                    .pointer
                    .hovered_link
                    .as_ref()
                    .map_or(&[], |link| link.runs.as_slice()),
                quick_labels: &overlays.quick_select,
                search_current: &overlays.search_current[floating_marks],
                search_matches: &overlays.search_matches[floating_marks],
                selection: self.term.selection.span.as_ref(),
                sentence_spans: &overlays.sentence_spans[floating_marks],
            };
            let view = floating::floating_pane_view(
                &self.open_tabs,
                tab,
                text,
                &self.config,
                blinks,
                self.input.focus.window,
                marks,
            )?;
            let mut view = view;
            if let Some(bar) = self.parts.scrollbars.get_mut(&tab) {
                show_scrollbar(bar, &mut view, self.input.focus.window, now);
            }
            let paint = renderer.paint_pane(&view).into_iter().next()?;
            Some(FloatingPaint { frame, paint })
        });

        self.update_ime_anchor(focused);
    }

    // --------------------------------------------------------------------
    // Popups and carets
    // --------------------------------------------------------------------

    /// Whether a text caret is drawn this frame: the cursor's blink setting,
    /// the window's focus, and where the blink clock is.
    fn caret_lit(&self) -> bool {
        is_caret_lit(
            self.config.cursor.blink,
            self.input.focus.window,
            self.blink.phase,
        )
    }

    /// The palette as the renderer draws it.
    fn palette_popup(&mut self) -> Option<PickerView> {
        let fallback;
        let theme = match self.renderer.as_ref() {
            Some(renderer) => renderer.theme(),
            None => {
                fallback = crate::render::Theme::dark();
                &fallback
            }
        };
        let look = PickerLook {
            caret_visible: self.caret_lit(),
            match_underline: self.config.palette_match_underline,
            theme,
        };
        let session = self
            .parts
            .picker()
            .map(|picker| (picker.id(), picker.view()));
        let mut view = session
            .as_ref()
            .map(|(_, shown)| session_view(shown, &self.pickers.panel, &look));
        // Skim's and the outline's rows are drawn in their editor's syntax
        // colors, the rows shown worked out as they show; ones not reached
        // in time come on the next frame.
        if let (Some(v), Some((id, shown)), Some(live)) =
            (view.as_mut(), &session, &self.pickers.live)
        {
            let places: Vec<usize> = shown
                .rows
                .iter()
                .map(|row| row.row.key.0 as usize)
                .collect();
            if color_live_rows(&mut self.open_tabs, (live, id), &places, v, theme) {
                self.dirty = true;
            }
        }
        view
    }

    /// What the status bar shows of a search: a search question being typed,
    /// which it shows over any search already lit, else the one lit.
    fn status_search(&self) -> Option<StatusSearch> {
        self.shown_search().map(|shown| StatusSearch {
            query: shown.query,
            match_index: shown.index,
            match_total: shown.total,
            reverse: shown.reverse,
        })
    }

    /// The find bar over the pane its search runs in, when one is open.
    fn find_popup(&self, rects: &[(TabId, Rect)]) -> Option<FindView> {
        let target = self.find_target()?;
        let (_, rect) = rects.iter().find(|(id, _)| *id == target.tab)?;
        let pane = App::layout_rect_to_pane(*rect);
        let shown = self.shown_search().unwrap_or_default();
        let count = match_count(shown.index, shown.total)
            .or_else(|| (!target.query.is_empty()).then(|| NO_MATCHES.to_string()));
        Some(FindView {
            caret: target.caret,
            caret_visible: target.typing && self.caret_lit(),
            count,
            label: target.label,
            pane: (pane.x, pane.y, pane.width),
            query: target.query,
        })
    }

    /// An action menu (action commands with parameters / switches).
    pub(in crate::window) fn action_menu_popup(
        &self,
        focused: TabId,
    ) -> Option<crate::render::ActionMenuView> {
        self.open_tabs
            .page(&focused)
            .and_then(|slot| slot.page.action_menu())
    }

    /// The key-hint popup for the focused tab.
    ///
    /// An editor part-way through a multi-key command says so through the
    /// same card the terminal's own prefixes use: a key sequence once it has
    /// waited the same delay as the terminal's prefixes, else the editor's own
    /// hint, a menu at once (the menus are how the editors are learned) and
    /// a prefix's keys once it has waited that delay too, else a terminal
    /// prefix that has stalled.
    pub(in crate::window) fn key_hint_popup(&self, focused: TabId) -> Option<KeyHintView> {
        if let Some(help) = &self.parts.key_help {
            return Some(help.clone());
        }
        if self.action_menu_popup(focused).is_some() {
            return None;
        }
        let sequence_view = self
            .sequence_hint(focused)
            .filter(|_| {
                self.input
                    .keys
                    .prefix_since
                    .is_some_and(|s| s.elapsed() >= KEY_HINT_DELAY)
            })
            .map(|(keys, items)| KeyHintView {
                anchor_rect: None,
                headings: Vec::new(),
                items,
                title: key_hint_title(&keys),
            });
        sequence_view
            .or_else(|| {
                self.open_tabs
                    .page(&focused)
                    .and_then(|slot| slot.page.hint())
                    .filter(|hint| {
                        let stalled = self
                            .input
                            .keys
                            .editor_hint_since
                            .is_some_and(|since| since.elapsed() >= KEY_HINT_DELAY);
                        hint.menu || stalled
                    })
                    .map(|hint| KeyHintView {
                        anchor_rect: None,
                        headings: Vec::new(),
                        items: hint.items,
                        title: hint.title,
                    })
            })
            .or_else(|| key_hint_view(&self.input.keys.prefix, self.input.keys.prefix_since))
    }
}

impl App {
    // --------------------------------------------------------------------
    // Frame data
    // --------------------------------------------------------------------
}

// ========================================================================
// Data Structures
// ========================================================================

/// Viewport cells, as `(row, col)`, that one overlay paints over a pane.
pub(super) type Cells = Vec<(usize, usize)>;

// ========================================================================
// Functions
// ========================================================================

/// Where tab `tab`'s pane is on the surface, as `(x, y, w, h)`, when it is
/// shown among `rects`. The popups an editor opens are placed by its pane's
/// bounds, so a card or a docked list lines up with the pane's edges rather
/// than with where its gutter happens to end.
fn pane_rect_of(rects: &[(TabId, Rect)], tab: TabId) -> Option<(f32, f32, f32, f32)> {
    rects.iter().find(|(id, _)| *id == tab).map(|(_, r)| {
        let pane = App::layout_rect_to_pane(*r);
        (pane.x, pane.y, pane.width, pane.height)
    })
}

/// How strongly tab `tab`'s line is lit by `flash`, if it is the tab flashing.
fn flash_strength(flash: Option<(TabId, f32)>, tab: TabId) -> Option<f32> {
    flash
        .filter(|(flashing, _)| *flashing == tab)
        .map(|(_, strength)| strength)
}

/// The cursor shape to render for a pane: the active program's own DECSCUSR
/// report when it can be trusted, otherwise the host's configured per-mode
/// shape.
///
/// A DECSCUSR report is trusted only inside a full-screen app (`is_alt_screen`,
/// e.g. vim/nvim's block-in-normal / bar-in-insert signalling), where the
/// program owns the cursor for as long as it holds the alternate screen. At
/// the shell prompt (`is_alt_screen` false) the configured per-mode shape is
/// always authoritative: shells (notably zsh) re-emit a default Block cursor
/// (`\e[2 q`) when they redraw on a resize: e.g. after a pane is split or
/// closed, which would otherwise leak a stale Block into Insert mode and
/// clobber the user's configured Bar.
///
/// Trusting the report as soon as the alt screen is entered (rather than
/// waiting for a Bar to prove the program signals modality) matters because a
/// full-screen app's very first frame is already meaningful: vim/nvim opens
/// straight into Normal mode and reports Block immediately, before the user
/// ever presses `i`, waiting for a Bar sighting would show the host's Insert
/// shape instead for that entire opening stretch.
fn effective_cursor_shape(
    is_alt_screen: bool,
    reported: Option<CursorShape>,
    config_shape: CursorShape,
) -> CursorShape {
    if is_alt_screen {
        reported.unwrap_or(config_shape)
    } else {
        config_shape
    }
}

/// The match among `spans` (`(row, start, end)` in painted cells) an editor's
/// cursor is on, on cursor row `row`: the one under the caret at column
/// `caret`, else the one nearest it, so a caret a column off its match (a
/// row's padding the editor does not count) still marks one; with no caret,
/// the row's first.
fn current_span(
    spans: &[(usize, usize, usize)],
    row: usize,
    caret: Option<usize>,
) -> Option<&(usize, usize, usize)> {
    let on_row = spans.iter().filter(|span| span.0 == row);
    match caret {
        Some(col) => on_row
            .clone()
            .find(|&&(_, start, end)| (start..end).contains(&col))
            .or_else(|| on_row.min_by_key(|&&(_, start, _)| start.abs_diff(col))),
        None => on_row.min_by_key(|&&(_, start, _)| start),
    }
}

/// The row to band as the cursor line for a pane: wherever its traversal cursor
/// sits while it's being navigated.
///
/// Deliberately takes no notion of focus: a pane left in Normal or Visual mode
/// keeps its band while another pane is focused, so switching panes and coming
/// back doesn't hide where the cursor was. The cursor block itself stays
/// focus-only (see `PaneView::nav_cursor`).
fn cursor_line_row(mode: Mode, nav_cursor: Option<(usize, usize)>) -> Option<usize> {
    matches!(mode, Mode::Normal | Mode::Visual)
        .then(|| nav_cursor.map(|(row, _)| row))
        .flatten()
}

// ========================================================================
// Tests
// ========================================================================

mod floating;
#[cfg(test)]
mod tests;
