//! A page of Winter's written as HTML: an extension's view (the fragment its
//! [`View::page`](winter_ext_api::View::page) returns). Winter's own pages are
//! misty views instead (see `winter_model::editor::PageView`). The page's HTML
//! is wrapped in a stylesheet of the theme's colors, laid out and painted by
//! the web engine, and drawn as a picture over the tab. The element a click
//! would act on lights under the pointer, and the pointer keeps the arrow.
//! It is sealed: nothing it names is fetched, and no script runs. A click is
//! told to the page's editor only as the action the element under it names in
//! `data-action`. A page taller than the pane scrolls, its `data-current`
//! element kept in view. The page is laid out in the screen's own pixels,
//! magnified by its stylesheet: the engine rounds every box to whole pixels
//! of its own, so at a fractional scale edges and text would otherwise fall
//! between the screen's and blur.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::render::Theme;
use winter_model::editor::ScrollPosition;
use winter_model::paint::Point;
use winter_model::picture::{Blend, Content, Tile};
use winter_model::vim::motion::CursorMove;
use winter_theme::Rgb;

use winter_preview::WebPage;

// ========================================================================
// Constants
// ========================================================================

/// The palette slots the stylesheet takes its hues from.
const ANSI_RED: usize = 1;
const ANSI_GREEN: usize = 2;
const ANSI_YELLOW: usize = 3;
const ANSI_BLUE: usize = 4;
const ANSI_CYAN: usize = 6;
const ANSI_BRIGHT_MAGENTA: usize = 13;

/// How strongly the foreground tints the background for a band, a
/// border, and dim text, out of 255.
const TINT_ALPHA: u8 = 22;
const BORDER_ALPHA: u8 = 60;
const MUTED_ALPHA: u8 = 165;

/// How far apart a color's channels are, at least, for it to read as a hue
/// and not a gray.
const HUE_SPREAD: u8 = 48;

/// The scale the engine lays a page out at: a pixel of its own to one of the
/// screen, the stylesheet magnifying what the page asks for.
const LAYOUT_SCALE: f32 = 1.0;

/// The attribute marking the element a page keeps in view.
const CURRENT_MARKER: &str = "data-current";

/// The next key a painted page is uploaded under, from high in the range,
/// so it never meets a key another editor's tiles use.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1 << 62);

// ========================================================================
// Data Structures
// ========================================================================

/// A page, laid out for the pane it is drawn in.
#[derive(Default)]
pub(super) struct PageView {
    /// Whether the theme is dark, which the engine is told.
    dark: bool,
    /// The pane's rows and columns, which a click is counted in.
    grid: (usize, usize),
    /// What the page was laid out from, to lay it out again only when it
    /// changes.
    markup: Option<String>,
    page: Option<WebPage>,
    /// The pane's size, in pixels.
    pane: (f32, f32),
    /// Where the pointer is over the pane, in pixels from its top left;
    /// `None` while it is elsewhere.
    pointer: Option<(f32, f32)>,
    /// Screen pixels to a logical pixel.
    scale: f32,
    /// How far down the page the pane's top is, in pixels.
    scroll: f32,
    /// The theme's selection fill.
    selection: (u8, u8, u8),
    /// The theme as CSS, wrapped around every page.
    stylesheet: String,
    /// The page painted, as the host draws it.
    tiles: Vec<Tile>,
}

// ========================================================================
// PageView
// ========================================================================

impl PageView {
    /// Take the theme and the screen's scale, laying the page out again
    /// when either changed.
    pub(super) fn set_appearance(&mut self, theme: &Theme, scale: f32) {
        let stylesheet = stylesheet(theme, scale);
        if stylesheet == self.stylesheet {
            return;
        }
        self.stylesheet = stylesheet;
        self.scale = scale;
        self.dark = theme.background.luminance() < 0.5;
        let fill = theme.selection_bg;
        self.selection = (fill.r, fill.g, fill.b);
        self.page = None;
    }

    /// Take the pane's size in pixels, laying the page out to it.
    pub(super) fn set_pane_size(&mut self, pane: (f32, f32)) {
        if pane == self.pane {
            return;
        }
        self.pane = pane;
        let size = self.layout_size();
        if let Some(page) = self.page.as_mut() {
            page.resize(size, LAYOUT_SCALE, self.dark);
            self.reveal_current();
            self.paint();
        }
    }

    /// Show `markup` in a pane of `grid` rows and columns: laid out again
    /// only when it, the theme, or the scale changed.
    pub(super) fn show(&mut self, markup: String, grid: (usize, usize)) {
        self.grid = grid;
        if self.page.is_some() && self.markup.as_deref() == Some(markup.as_str()) {
            return;
        }
        let html = format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><style>{}</style></head>\
             <body>{markup}</body></html>",
            self.stylesheet
        );
        self.page = Some(WebPage::sealed(
            &html,
            self.layout_size(),
            LAYOUT_SCALE,
            self.dark,
        ));
        self.markup = Some(markup);
        self.reveal_current();
        self.paint();
    }

    /// Show the view's lines again, the page put away.
    pub(super) fn hide(&mut self) {
        self.page = None;
        self.markup = None;
        self.scroll = 0.0;
        self.tiles.clear();
    }

    /// Whether a page is shown in place of the lines.
    pub(super) fn is_shown(&self) -> bool {
        self.page.is_some()
    }

    /// The page painted, for the host to draw over the pane.
    pub(super) fn tiles(&self) -> Vec<Tile> {
        self.tiles.clone()
    }

    /// Light the element under the pointer, `at` pixels from the pane's
    /// top left, or none once it left (`None`); whether that changed what
    /// is drawn.
    pub(super) fn hover(&mut self, at: Option<(f32, f32)>) -> bool {
        self.pointer = at;
        let at = at.map(|(x, y)| (x, y + self.scroll));
        let lit = self.page.as_mut().is_some_and(|page| page.hover_at(at));
        if lit {
            self.paint_scene();
        }
        lit
    }

    /// The action the element under the pointer names, else the one under
    /// pane cell `at`'s middle, if any.
    pub(super) fn action_at(&self, at: Point) -> Option<String> {
        let (rows, cols) = self.grid;
        if rows == 0 || cols == 0 {
            return None;
        }
        let (x, y) = self.pointer.unwrap_or((
            (at.col as f32 + 0.5) * self.pane.0 / cols as f32,
            (at.row as f32 + 0.5) * self.pane.1 / rows as f32,
        ));
        self.page.as_ref()?.action_at(x, y + self.scroll)
    }

    /// Scroll the page `pixels` up, positive upwards as the wheel counts.
    pub(super) fn scroll_by(&mut self, pixels: f32) {
        self.scroll_to(self.scroll - pixels);
    }

    /// Scroll the page `rows` of the pane's rows up.
    pub(super) fn scroll_rows(&mut self, rows: isize) {
        self.scroll_by(rows as f32 * self.row_height());
    }

    /// Scroll as `motion` asks, a row, half the pane, the pane less a row,
    /// or to an end of the page. Whether it is a motion that scrolls.
    pub(super) fn apply_motion(&mut self, motion: CursorMove) -> bool {
        let row = self.row_height();
        let screen = self.pane.1;
        let by = match motion {
            CursorMove::Down => row,
            CursorMove::Up => -row,
            CursorMove::HalfPageDown => screen / 2.0,
            CursorMove::HalfPageUp => -screen / 2.0,
            CursorMove::PageDown => screen - row,
            CursorMove::PageUp => row - screen,
            CursorMove::Top => -self.scroll,
            CursorMove::Bottom => self.max_scroll() - self.scroll,
            _ => return false,
        };
        self.scroll_to(self.scroll + by);
        true
    }

    /// Scroll the pane's top to `scroll`, kept on the page, and paint what
    /// shows there.
    pub(super) fn scroll_to(&mut self, scroll: f32) {
        let scroll = scroll.clamp(0.0, self.max_scroll()).round();
        if scroll != self.scroll {
            self.scroll = scroll;
            self.paint();
        }
    }

    /// Where the pane sits on the page, for its scrollbar; `None` while
    /// the page fits it.
    pub(super) fn scroll_position(&self) -> Option<ScrollPosition> {
        let max = self.max_scroll();
        let visible = self.pane.1;
        (max > 0.0 && visible > 0.0).then_some(ScrollPosition::new(
            self.scroll.round() as usize,
            visible.round() as usize,
            (max + visible).round() as usize,
        ))
    }

    /// The farthest the pane's top goes down the page, in whole pixels: a
    /// page the pane's height, give or take its rounding, does not scroll.
    fn max_scroll(&self) -> f32 {
        let height = self.page.as_ref().map_or(0.0, WebPage::height);
        (height - self.pane.1).floor().max(0.0)
    }

    /// The size the page is laid out in: the pane's before the stylesheet
    /// magnifies it, so the viewport's units, magnified too, come to the
    /// pane and no more.
    fn layout_size(&self) -> (u32, u32) {
        let magnified = magnification(self.scale);
        (
            (self.pane.0 / magnified).floor().max(1.0) as u32,
            (self.pane.1 / magnified).floor().max(1.0) as u32,
        )
    }

    /// The height of one of the pane's rows, in pixels.
    fn row_height(&self) -> f32 {
        match self.grid.0 {
            0 => 0.0,
            rows => self.pane.1 / rows as f32,
        }
    }

    /// Keep the scroll on the page, and the page's current element in the
    /// pane with a row to spare around it, scrolling no more than that
    /// takes.
    fn reveal_current(&mut self) {
        // Before the pane has a size, nothing is out of view: revealing
        // against a pane of no height would scroll past the page's top.
        if self.pane.1 <= 0.0 {
            return;
        }
        let mut scroll = self.scroll.clamp(0.0, self.max_scroll());
        let span = self
            .page
            .as_ref()
            .and_then(|page| page.span_of(CURRENT_MARKER));
        if let Some((top, bottom)) = span {
            let spare = self.row_height();
            if top - spare < scroll {
                scroll = top - spare;
            } else if bottom + spare > scroll + self.pane.1 {
                scroll = bottom + spare - self.pane.1;
            }
        }
        self.scroll = scroll.clamp(0.0, self.max_scroll()).round();
    }

    /// Paint the page the pane's size, the element under the pointer lit
    /// where it now is, as the page moved under it.
    fn paint(&mut self) {
        let at = self.pointer.map(|(x, y)| (x, y + self.scroll));
        if let Some(page) = self.page.as_mut() {
            page.hover_at(at);
        }
        self.paint_scene();
    }

    /// Paint the page as it is styled, under a key of its own, so the host
    /// uploads it once: a pixel drawn to a pixel of the pane.
    fn paint_scene(&mut self) {
        let (size, top) = (pixel_size(self.pane), self.scroll);
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let scene = page.paint(top, size, self.selection);
        self.tiles = vec![Tile {
            blend: Blend::Over,
            content: Content::Scene(Arc::new(scene)),
            height: size.1 as f32,
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            width: size.0 as f32,
            x: 0.0,
            y: 0.0,
        }];
    }
}

// ========================================================================
// Functions
// ========================================================================

/// How much a page is magnified on a screen of `scale`, as it is before the
/// window says one.
fn magnification(scale: f32) -> f32 {
    if scale > 0.0 { scale } else { 1.0 }
}

/// The color a page marks what is current in: the cursor's, or where that is
/// a gray, as a light theme's is, the one the window marks its tab in.
fn accent(theme: &Theme) -> Rgb {
    let cursor = theme.cursor_bg;
    let channels = [cursor.r, cursor.g, cursor.b];
    let spread = channels.iter().max().zip(channels.iter().min());
    match spread.is_some_and(|(most, least)| most - least >= HUE_SPREAD) {
        true => cursor,
        false => theme.active_indicator,
    }
}

/// The theme as a stylesheet for a page: its colors as CSS variables a page
/// styles itself with, a body in them, and every element a click acts on
/// lit under the pointer, as misty lights a control. The page is magnified
/// by the screen's `scale`, and as wide as the pane once it is.
fn stylesheet(theme: &Theme, scale: f32) -> String {
    let tint = |alpha: u8| {
        theme
            .foreground
            .with_alpha(alpha)
            .over(theme.background)
            .to_hex()
    };
    let (fg, bg) = (theme.foreground.to_hex(), theme.background.to_hex());
    let accent = accent(theme).to_hex();
    let info = theme.ansi[ANSI_BLUE].to_hex();
    let warning = theme.ansi[ANSI_YELLOW].to_hex();
    let error = theme.ansi[ANSI_RED].to_hex();
    let success = theme.ansi[ANSI_GREEN].to_hex();
    let purple = theme.ansi[ANSI_BRIGHT_MAGENTA].to_hex();
    let teal = theme.ansi[ANSI_CYAN].to_hex();
    let zoom = magnification(scale);
    let (band, border, muted) = (tint(TINT_ALPHA), tint(BORDER_ALPHA), tint(MUTED_ALPHA));
    format!(
        ":root {{ --fg: {fg}; --bg: {bg}; --muted: {muted}; --accent: {accent}; \
         --border: {border}; --tint: {band}; --info: {info}; --warning: {warning}; \
         --error: {error}; --success: {success}; --purple: {purple}; --teal: {teal}; }}
html {{ background: var(--bg); zoom: {zoom}; width: 100vw; }}
[data-action]:hover {{ background: var(--tint); }}
body {{ margin: 0; padding: 12px 16px; color: var(--fg); background: var(--bg);
  font-family: sans-serif; font-size: 14px; line-height: 1.4; }}"
    )
}

/// A pane's size as whole pixels, at least one each way.
fn pixel_size(pane: (f32, f32)) -> (u32, u32) {
    (
        pane.0.round().max(1.0) as u32,
        pane.1.round().max(1.0) as u32,
    )
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of `rows` rows 40 pixels tall, the one at `current` marked.
    fn rows_page(rows: usize, current: usize) -> String {
        (0..rows)
            .map(|at| {
                let marked = if at == current { " data-current" } else { "" };
                format!("<div style=\"height: 40px\"{marked}>row {at}</div>")
            })
            .collect()
    }

    /// Two controls 15px tall, `a` over `b`, inside the body's 12px by 16px
    /// padding: both in the pane's first row, 30px tall.
    const TWO_CONTROLS: &str = "<div data-action=\"a\" style=\"height: 15px\">a</div>\
                                <div data-action=\"b\" style=\"height: 15px\">b</div>";

    #[test]
    fn test_a_press_runs_the_control_under_the_pointer_not_the_one_mid_cell() {
        let mut view = PageView::default();
        view.set_appearance(&Theme::dark(), 1.0);
        view.set_pane_size((400.0, 300.0));
        view.show(TWO_CONTROLS.to_string(), (10, 40));
        let first_row = Point {
            col: 4,
            drag: false,
            row: 0,
        };
        assert_eq!(
            view.action_at(first_row).as_deref(),
            Some("a"),
            "the row's middle"
        );
        view.hover(Some((40.0, 34.0)));
        assert_eq!(view.action_at(first_row).as_deref(), Some("b"));
    }

    #[test]
    fn test_the_control_under_the_pointer_lights_and_goes_out_as_it_leaves() {
        let mut view = PageView::default();
        view.set_appearance(&Theme::dark(), 1.0);
        view.set_pane_size((400.0, 300.0));
        view.show(TWO_CONTROLS.to_string(), (10, 40));
        let painted = view.tiles()[0].key;
        assert!(view.hover(Some((40.0, 18.0))), "lit");
        assert_ne!(view.tiles()[0].key, painted, "painted anew");
        assert!(!view.hover(Some((42.0, 19.0))), "still the same control");
        assert!(view.hover(None), "put out");
    }

    #[test]
    fn test_the_vim_motions_scroll_the_page_and_stop_at_its_ends() {
        let mut view = PageView::default();
        view.set_appearance(&Theme::dark(), 1.0);
        view.set_pane_size((400.0, 300.0));
        view.show(rows_page(30, 0), (10, 40));
        assert!(view.apply_motion(CursorMove::PageDown));
        assert_eq!(view.scroll, 270.0, "the pane less a row");
        assert!(view.apply_motion(CursorMove::HalfPageUp));
        assert_eq!(view.scroll, 120.0);
        assert!(view.apply_motion(CursorMove::Bottom));
        assert_eq!(view.scroll, view.max_scroll());
        assert!(view.apply_motion(CursorMove::PageDown));
        assert_eq!(view.scroll, view.max_scroll(), "no further than the end");
        assert!(view.apply_motion(CursorMove::Top));
        assert_eq!(view.scroll, 0.0);
        assert!(
            !view.apply_motion(CursorMove::Right),
            "a motion along a line is not a scroll"
        );
    }

    #[test]
    fn test_a_page_taller_than_the_pane_scrolls_to_keep_its_current_element_in_view() {
        let mut view = PageView::default();
        view.set_appearance(&Theme::dark(), 1.0);
        view.set_pane_size((400.0, 300.0));
        view.show(rows_page(3, 0), (10, 40));
        assert_eq!(
            view.scroll_position(),
            None,
            "a page that fits has no scrollbar"
        );

        view.show(rows_page(50, 40), (10, 40));
        let at = view.scroll_position().expect("a taller page scrolls");
        assert!(at.total > at.visible);
        let shown = at.offset as f32..at.offset as f32 + 300.0;
        let current = 12.0 + 40.0 * 40.0;
        assert!(
            shown.contains(&current) && shown.contains(&(current + 40.0)),
            "the current row is in view: {shown:?}"
        );

        view.show(rows_page(50, 0), (10, 40));
        assert_eq!(view.scroll_position().map(|at| at.offset), Some(0));
    }

    #[test]
    fn test_at_a_fractional_scale_the_page_is_drawn_pixel_for_pixel_and_magnified() {
        let mut view = PageView::default();
        view.set_appearance(&Theme::dark(), 1.5);
        view.set_pane_size((401.0, 301.0));
        view.show(rows_page(50, 40), (10, 40));
        let tile = &view.tiles()[0];
        let Content::Scene(drawn) = &tile.content else {
            panic!("a page is drawn as a scene");
        };
        assert_eq!(
            (drawn.width as f32, drawn.height as f32),
            (tile.width, tile.height),
            "nothing is stretched or shrunk on its way to the screen"
        );
        let at = view.scroll_position().expect("a taller page scrolls");
        let shown = at.offset as f32..at.offset as f32 + 301.0;
        let current = (12.0 + 40.0 * 40.0) * 1.5;
        assert!(
            shown.contains(&current) && shown.contains(&(current + 60.0)),
            "the current row is in view, counted in the pane's pixels: {shown:?}"
        );
    }

    #[test]
    fn test_a_page_the_viewport_s_height_fits_the_pane_at_every_scale() {
        for scale in [1.0, 1.0833, 1.1667, 1.25, 1.5, 2.0] {
            let mut view = PageView::default();
            view.set_appearance(&Theme::dark(), scale);
            view.set_pane_size((1001.0, 703.0));
            let page = "<style>body { box-sizing: border-box; height: 100vh; }</style>\
                        <div data-action=\"a\" style=\"margin-left: calc(100% - 9px)\">a</div>";
            view.show(page.to_string(), (10, 40));
            assert_eq!(view.scroll_position(), None, "at {scale}");
            // Its right edge, inside the body's 16px of padding.
            let edge = 1001.0 - 20.0 * scale;
            view.hover(Some((edge, 14.0 * scale)));
            let press = Point {
                col: 0,
                drag: false,
                row: 0,
            };
            assert_eq!(
                view.action_at(press).as_deref(),
                Some("a"),
                "as wide as the pane at {scale}"
            );
        }
    }

    #[test]
    fn test_a_gray_cursor_does_not_leave_a_page_without_an_accent() {
        let theme = Theme::light();
        assert_eq!(accent(&theme), theme.active_indicator);
        let theme = Theme::dark();
        assert_eq!(accent(&theme), theme.cursor_bg);
    }
}
