//! The panes' cells, drawn by misty: each pane, and each strip of its
//! gutter, as the renderer resolved them (glyphs and their colors, the
//! backgrounds and highlights, the cursor, lines, the scrollbar), in the
//! terminal's font; then the pictures the renderer keeps textures of
//! (images, icons, pages) where they lie. The separators between the panes
//! are drawn apart, after the pane strips, which they divide too.

use std::time::Instant;

use crate::render::{ImagePlacement, PAGE_DIM_MIX, PanePaint, mix};
use misty::grid::{Cell, CellHighlight, CellSource, Cursor};
use misty::view::{Overlay as Layer, canvas, overlay};
use misty::{Element, EventCx, Frame, GpuTexture, Point, Rect, Rgba, spinner};

use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers call the panes' layer.
const PANES_NAME: &str = "Panes";

/// What screen readers call the lines between the panes.
const SEPARATORS_NAME: &str = "Pane Separators";

// ========================================================================
// PanePaint
// ========================================================================

/// One pane's cells, as misty's grid reads them.
impl CellSource for PanePaint {
    fn cols(&self) -> usize {
        self.cols
    }

    fn rows(&self) -> usize {
        self.rows
    }

    fn cell(&self, row: usize, col: usize) -> Option<&Cell> {
        (row < self.rows && col < self.cols)
            .then(|| self.cells.get(row * self.cols + col))
            .flatten()
    }

    /// The renderer drew the cursor among the fills.
    fn cursor(&self) -> Option<Cursor> {
        None
    }

    /// The backgrounds and highlights the renderer resolved, under the
    /// glyphs.
    fn highlights(&self) -> &[CellHighlight] {
        &self.highlights
    }
}

// ========================================================================
// App: the panes misty draws
// ========================================================================

impl App {
    /// Start the editors' spinners' clock when the first shows, and stop it
    /// when the last goes, before the tree draws them.
    pub(in crate::window) fn sync_spinners(&mut self) {
        match self.parts.last_frame.spinner_slots.is_empty() {
            true => self.parts.spinner_epoch = None,
            false => {
                self.parts.spinner_epoch.get_or_insert_with(Instant::now);
            }
        }
    }

    /// When the editors' spinners on screen next turn, asking `cx` for the
    /// frame; `None` while none shows or motion is reduced.
    pub(in crate::window) fn spinners_deadline(&self, cx: &mut EventCx<'_>) -> Option<Instant> {
        if self.parts.last_frame.spinner_slots.is_empty() || cx.reduced_motion() {
            return None;
        }
        let next = spinner::next_turn(self.parts.spinner_epoch?, Instant::now());
        cx.request_redraw_at(next);
        Some(next)
    }

    /// The panes the last frame worked out, as the first layer of the
    /// window's tree, under everything else in it.
    pub(in crate::window) fn panes_layer(&self) -> Option<Layer<'_, App>> {
        self.renderer.as_ref()?;
        let panes = canvas(|frame, _, _| self.draw_panes(frame)).name(PANES_NAME);
        Some(overlay(Element::from(panes)))
    }

    /// Draw the panes over `frame`, then the renderer's pictures over them,
    /// then the panes' scrollbars over those, so a picture wider or taller
    /// than its pane never hides them.
    fn draw_panes(&self, frame: &mut Frame) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let theme = renderer.misty_theme();
        let background = renderer.theme().background;
        let alpha = renderer.theme().background_alpha;
        frame.clear(Rgba::new(background.r, background.g, background.b, alpha));
        let font = renderer.grid_font();
        let now = Instant::now();
        for paint in &self.parts.last_frame.panes {
            let origin = Point::new(paint.origin.0, paint.origin.1);
            frame.draw_cells_in(paint, origin, &font, theme);
            for fill in &paint.fills {
                frame.fill_rect(fill.rect, fill.color);
            }
        }
        let hits = renderer.hits();
        for placement in hits.pictures() {
            draw_placement(frame, placement, renderer.image_texture(placement.id));
        }
        for paint in &self.parts.last_frame.panes {
            for bar in paint.scrollbar.iter().chain(&paint.scrollbar_across) {
                bar.draw(frame, theme, now);
            }
        }
        self.draw_spinners(frame);
    }

    /// The editors' spinners over their rows, as a busy tab's is drawn, in
    /// the dim of the words beside them, turning in step from when the first
    /// showed.
    fn draw_spinners(&self, frame: &mut Frame) {
        let (Some(renderer), Some(epoch)) = (&self.renderer, self.parts.spinner_epoch) else {
            return;
        };
        let theme = renderer.theme();
        // The cell grid's dim mixes in the background's share; this the text's.
        let color = mix(theme.foreground, theme.background, 1.0 - PAGE_DIM_MIX);
        for slot in &self.parts.last_frame.spinner_slots {
            frame.draw_spinner(epoch, *slot, slot.y, color);
        }
    }
}

// ========================================================================
// App: the separators misty draws
// ========================================================================

impl App {
    /// The lines between the panes the last frame worked out, as a layer of
    /// the window's tree over the strips, which each pane's runs through as
    /// well as its body, so a split divides the strips too. They only paint.
    pub(in crate::window) fn separators_layer(&self) -> Option<Layer<'_, App>> {
        if self.parts.last_frame.separators.is_empty() {
            return None;
        }
        let lines = canvas(|frame, _, _| self.draw_separators(frame)).name(SEPARATORS_NAME);
        Some(overlay(Element::from(lines)))
    }

    /// Draw the lines between the panes over `frame`, but not over the
    /// focused strip's accent, which takes its top border over.
    fn draw_separators(&self, frame: &mut Frame) {
        let accents: Vec<Rect> = self
            .parts
            .strips
            .borrow()
            .iter()
            .filter_map(|strip| strip.accent_rect())
            .collect();
        for fill in &self.parts.last_frame.separators {
            for part in uncovered(fill.rect, &accents) {
                frame.fill_rect(part, fill.color);
            }
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What of `rect` is left out of the columns of every one of `holes` that
/// crosses it, left to right.
fn uncovered(rect: Rect, holes: &[Rect]) -> Vec<Rect> {
    let mut parts = vec![rect];
    for hole in holes {
        parts = parts
            .into_iter()
            .flat_map(|part| match part.intersection(hole) {
                None => vec![part],
                Some(cut) => {
                    let right = part.x + part.width;
                    let left = Rect::new(part.x, part.y, cut.x - part.x, part.height);
                    let after = cut.x + cut.width;
                    let rest = Rect::new(after, part.y, right - after, part.height);
                    [left, rest]
                        .into_iter()
                        .filter(|side| side.width > 0.0)
                        .collect()
                }
            })
            .collect();
    }
    parts
}

/// The part of `texture` that `placement` samples, stretched over its
/// rectangle and faded by its alpha; nothing without a texture.
fn draw_placement(frame: &mut Frame, placement: &ImagePlacement, texture: Option<&GpuTexture>) {
    let Some(texture) = texture else {
        return;
    };
    let across = (placement.u_max - placement.u_min).max(f32::EPSILON);
    let down = (placement.v_max - placement.v_min).max(f32::EPSILON);
    let (width, height) = (placement.width / across, placement.height / down);
    let whole = Rect::new(
        placement.x - placement.u_min * width,
        placement.y - placement.v_min * height,
        width,
        height,
    );
    let shown = Rect::new(placement.x, placement.y, placement.width, placement.height);
    frame.with_opacity(placement.alpha, |frame| {
        frame.with_blend(placement.blend, |frame| {
            frame.clipped(shown, |frame| frame.draw_texture(texture, whole));
        });
    });
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_spinner_on_screen_asks_for_its_next_turn_and_nothing_else_does() {
        let mut app = App::new();
        let mut window = misty::testing::TestWindow::new(800, 600);
        app.sync_spinners();
        assert_eq!(app.spinners_deadline(&mut window.cx()), None, "none shows");
        let slot = Rect::new(10.0, 10.0, 9.0, 18.0);
        app.parts.last_frame.spinner_slots.push(slot);
        app.sync_spinners();
        let epoch = app.parts.spinner_epoch.expect("turning");
        let next = app.spinners_deadline(&mut window.cx()).expect("turns");
        // Regression: each turn was asked for a frame from now, so it
        // drifted, and the spinner skipped a frame now and then.
        let turned = next.duration_since(epoch).as_millis();
        assert_eq!(turned % spinner::FRAME.as_millis(), 0, "in step");
        window.set_reduced_motion(true);
        assert_eq!(app.spinners_deadline(&mut window.cx()), None, "it stands");
    }

    #[test]
    fn test_a_separator_is_cut_where_an_accent_crosses_it_and_whole_elsewhere() {
        let line = Rect::new(0.0, 39.0, 300.0, 1.0);
        let accent = Rect::new(100.0, 39.0, 50.0, 2.0);
        let apart = Rect::new(100.0, 80.0, 50.0, 2.0);
        assert_eq!(uncovered(line, &[apart]), [line]);
        assert_eq!(
            uncovered(line, &[accent, apart]),
            [
                Rect::new(0.0, 39.0, 100.0, 1.0),
                Rect::new(150.0, 39.0, 150.0, 1.0)
            ]
        );
    }
}
