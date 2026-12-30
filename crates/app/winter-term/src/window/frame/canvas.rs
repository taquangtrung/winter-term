//! The canvas: what is drawn in a pane rather than painted as cells, by
//! inline blocks and editors alike. One way to put any content into a texture
//! at the size it is shown, and the textures holding what editors show over
//! their panes, each cropped to its pane.

use std::collections::{HashMap, HashSet};

use crate::render::renderer::GpuRenderer;
use crate::render::{
    Decoding, ImagePlacement, halvings, pane_track_across, raster_size, text_area,
};

use misty::Rect;
use winter_model::editor::Appearance;
use winter_model::layout::TabId;
use winter_model::paint::Row;
use winter_model::picture::{Content, PictureClip, PictureFrame};

use crate::window::App;

use super::frame_grid::styled_html;
use crate::window::notice::WindowNotice;

// ========================================================================
// Constants
// ========================================================================

/// The longest side vectors are drawn at. Shown larger, the drawing is
/// stretched rather than drawn again, which keeps one zoom from asking for a
/// texture no GPU holds.
const MAX_VECTOR_SIDE: f32 = 4096.0;

// ========================================================================
// Data Structures
// ========================================================================

/// What the canvas keeps on the GPU between frames: icon and editor
/// textures, the palette's resolved icons, and the next free texture id.
#[derive(Default)]
pub(in crate::window) struct Textures {
    pub(in crate::window) next_image_id: u64,
    /// GPU texture ids for icons already rasterized, keyed by icon name and the
    /// pixel box they were drawn for. `None` records an icon that failed to
    /// rasterize, so a broken document is not retried every frame.
    ///
    /// Cleared when the cell size or the icons' colors change, because every
    /// entry was rasterized for the old one: see [`App::icon_texture`].
    pub(in crate::window) icons:
        HashMap<(String, Option<winter_theme::Rgb>, u32, u32), Option<u64>>,
    /// The pixel box `icons` was filled for.
    pub(in crate::window) icon_box: (u32, u32),
    /// The colors `icons` was filled in.
    pub(in crate::window) icons_light: bool,
    /// What the GPU holds for what each editor shows over its pane, by tab
    /// and the key the editor gave it.
    pub(in crate::window) editors: HashMap<(TabId, u64), EditorTexture>,
}

/// How content is drawn into its texture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Fit {
    /// At its own size: pixels already drawn.
    Natural,
    /// Decoded and halved this many times, to about the size it is shown.
    Reduced(u32),
    /// At this many pixels across and down, vectors drawn again for it.
    Size(u32, u32),
    /// Laid out to this many pixels across.
    Width(u32),
}

/// What the GPU holds for one piece of what an editor shows.
pub(in crate::window) struct EditorTexture {
    /// Set once the content failed to draw, so it is said once, not every
    /// frame.
    failed: bool,
    /// The texture it is drawn into.
    id: u64,
    /// Its own size, once known.
    natural: Option<(f32, f32)>,
    /// The renderer's theme generation it was last drawn under: Markdown
    /// and text are drawn in the theme's colors, and kept them after a
    /// switch.
    theme: u64,
    /// How it was last drawn, `None` before it is.
    uploaded: Option<Fit>,
}

// ========================================================================
// Fit
// ========================================================================

impl Fit {
    /// How `content`, `natural` pixels big, shown `shown` pixels big is
    /// drawn: laid out to that width, drawn again at that size, decoded
    /// halved down to it, or at its own.
    pub(in crate::window) fn shown(
        content: &Content,
        natural: (f32, f32),
        shown: (f32, f32),
    ) -> Self {
        match content {
            Content::Markdown(_) | Content::Text(_) => Self::Width(shown.0.floor().max(1.0) as u32),
            Content::Vector(_) => {
                let fit = (MAX_VECTOR_SIDE / shown.0.max(shown.1)).min(1.0);
                Self::Size(
                    (shown.0 * fit).round().max(1.0) as u32,
                    (shown.1 * fit).round().max(1.0) as u32,
                )
            }
            Content::Raster(_) => Self::Reduced(halvings(natural, shown)),
            Content::Pixels(_) | Content::Scene(_) => Self::Natural,
        }
    }
}

// ========================================================================
// App: editor content
// ========================================================================

impl App {
    /// The placements of what the editors in `shown` draw over their panes
    /// this frame, each cropped to its pane, every editor told its pane's
    /// size first and a picture's own size after.
    pub(in crate::window) fn editor_canvas_placements(
        &mut self,
        shown: &[TabId],
        rects: &[(TabId, Rect)],
        ch: f32,
    ) -> Vec<ImagePlacement> {
        let focused = self.layout().focused();
        let mut placements = Vec::new();
        let mut drawn = HashSet::new();
        for tab in shown {
            let Some((_, rect)) = rects.iter().find(|(id, _)| id == tab) else {
                continue;
            };
            // Inset by the same side padding as every pane's text.
            let mut pane_rect = text_area(App::layout_rect_to_pane(*rect), ch, self.pane_pad());
            let cw = self.renderer.as_ref().map_or(0.0, |r| r.cell_size().0);
            let Some(slot) = self.open_tabs.page_mut(tab) else {
                continue;
            };
            // As wide as the content was laid out.
            if let Some(grid) = slot.view.painted.as_ref() {
                pane_rect.width = pane_rect.width.min(grid.cols() as f32 * cw);
            }
            let mut pane = (pane_rect.width, pane_rect.height);
            let origin = (pane_rect.x, pane_rect.y);
            if let Some(renderer) = self.renderer.as_ref() {
                let theme = renderer.theme();
                let styled_html = |rows: &[Row]| styled_html(rows, theme);
                slot.page.set_appearance(&Appearance {
                    scale: renderer.scale_factor() as f32,
                    styled_html: &styled_html,
                    theme,
                });
            }
            slot.page.set_pane_size(pane);
            // Content wider than the pane leaves the bottom strip to its
            // scrollbar, so the bar never covers the last of it.
            if slot.page.scroll_position_across().is_some()
                && let Some(renderer) = self.renderer.as_ref()
            {
                let pane_full = App::layout_rect_to_pane(*rect);
                let bar = pane_track_across(pane_full, ch, renderer.scale_factor(), false);
                pane.1 = (pane.1 - bar.height).max(0.0);
                slot.page.set_pane_size(pane);
            }
            let tiles = slot.page.tiles();
            // Rows the editor painted over its drawing are kept clear of it.
            let header = (slot.page.header_rows() as f32 * ch).min(pane.1);
            let bounds = (0.0, header, pane.0, pane.1 - header);
            let picture = slot.page.picture();
            // Faded with the rest of an inactive pane, as an editor's icons are.
            let alpha = match self.config.dim_inactive && *tab != focused {
                true => 1.0 - crate::render::DIM_FACTOR,
                false => 1.0,
            };
            let place = |id: u64, clip: PictureClip, blend| ImagePlacement {
                alpha,
                blend,
                height: clip.height,
                id,
                u_max: clip.u_max,
                u_min: clip.u_min,
                v_max: clip.v_max,
                v_min: clip.v_min,
                width: clip.width,
                x: pane_rect.x + clip.x,
                y: pane_rect.y + clip.y,
            };
            for tile in &tiles {
                let frame = PictureFrame::from(tile).snapped(origin);
                let Some(clip) = frame.clip(bounds) else {
                    continue;
                };
                let shown = (tile.width, tile.height);
                let fit = |natural| Fit::shown(&tile.content, natural, shown);
                // Still wanted while it decodes, or what is decoding is let go.
                drawn.insert((*tab, tile.key));
                if let Some((id, _)) = self.editor_texture(*tab, tile.key, &tile.content, fit) {
                    placements.push(place(id, clip, tile.blend));
                }
            }
            let Some(picture) = picture else {
                continue;
            };
            let vector = picture.content.is_vector();
            let view = picture.view;
            let shown_at = |natural| {
                let frame = view.frame(natural, pane, vector);
                Fit::shown(&picture.content, natural, (frame.width, frame.height))
            };
            drawn.insert((*tab, picture.key));
            let Some((id, natural)) =
                self.editor_texture(*tab, picture.key, &picture.content, shown_at)
            else {
                continue;
            };
            if let Some(slot) = self.open_tabs.page_mut(tab) {
                slot.page.set_picture_geometry(natural, pane);
            }
            if let Some(clip) = view
                .frame(natural, pane, vector)
                .snapped(origin)
                .clip(bounds)
            {
                placements.push(place(id, clip, misty::Blend::Over));
            }
        }
        self.forget_editor_textures(shown, &drawn);
        placements
    }

    /// The texture holding `content`, keyed `key` by tab `tab`'s editor, and
    /// the content's own size: drawn the first time it is asked for, and
    /// again whenever `fit` asks for it drawn differently. While an image
    /// decodes, the texture drawn before stands in for it. `None` for content
    /// that cannot be drawn, which is said once, and for an image still
    /// decoding with nothing drawn yet.
    fn editor_texture(
        &mut self,
        tab: TabId,
        key: u64,
        content: &Content,
        fit: impl Fn((f32, f32)) -> Fit,
    ) -> Option<(u64, (f32, f32))> {
        if !self.textures.editors.contains_key(&(tab, key)) {
            let id = self.textures.next_image_id;
            self.textures.next_image_id += 1;
            self.textures.editors.insert(
                (tab, key),
                EditorTexture {
                    failed: false,
                    id,
                    natural: None,
                    theme: 0,
                    uploaded: None,
                },
            );
        }
        let held = self.textures.editors.get(&(tab, key))?;
        if held.failed {
            return None;
        }
        let (id, natural, uploaded, theme) = (held.id, held.natural, held.uploaded, held.theme);
        let renderer = self.renderer.as_mut()?;
        let theme_now = renderer.theme_generation();
        let natural = natural.or_else(|| own_size(renderer, content));
        // Content whose size comes from drawing it is drawn first to learn it.
        let want = fit(natural.unwrap_or((0.0, 0.0)));
        // Only text is drawn in the theme's colors, so only text is drawn
        // again for a new theme.
        let current = uploaded == Some(want) && (theme == theme_now || !content.wraps());
        let drawn = match current {
            true => natural.map_or(Decoding::Failed, Decoding::Done),
            false => upload(renderer, id, content, want),
        };
        let held = self.textures.editors.get_mut(&(tab, key))?;
        let size = match drawn {
            Decoding::Done(size) => size,
            Decoding::Waiting => {
                held.natural = natural;
                return uploaded.and(natural).map(|natural| (id, natural));
            }
            Decoding::Failed => {
                held.failed = true;
                let name = self
                    .open_tabs
                    .page(&tab)
                    .map(|slot| slot.page.title())
                    .unwrap_or_default();
                self.notify(WindowNotice::CannotDraw(name));
                return None;
            }
        };
        // A vector's own size is the one it declares, not the one it was
        // drawn at; everything else's is what drawing it came to.
        let natural = match content.is_vector() {
            true => natural.unwrap_or(size),
            false => size,
        };
        held.natural = Some(natural);
        held.theme = theme_now;
        held.uploaded = Some(want);
        Some((id, natural))
    }

    /// Free the textures of editors that have closed or been buried, and those
    /// an editor shown this frame has moved on from. An editor behind another
    /// in its strip keeps its own, so switching back to it draws at once
    /// rather than decoding again; a buried one is drawn again when shown.
    fn forget_editor_textures(&mut self, shown: &[TabId], drawn: &HashSet<(TabId, u64)>) {
        let gone: Vec<(TabId, u64)> = self
            .textures
            .editors
            .keys()
            .filter(|(tab, key)| {
                self.open_tabs.page(tab).is_none()
                    || (shown.contains(tab) && !drawn.contains(&(*tab, *key)))
            })
            .copied()
            .collect();
        for held in gone {
            if let (Some(texture), Some(renderer)) =
                (self.textures.editors.remove(&held), self.renderer.as_mut())
            {
                renderer.free_image(texture.id);
            }
        }
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// Draw `content` into texture `id` as `fit` says, and say what size it
/// came to: its own for pixels and images, laid out for text, drawn for
/// vectors. An image decodes off the window's thread, and says to wait
/// until it is in.
pub(in crate::window) fn upload(
    renderer: &mut GpuRenderer,
    id: u64,
    content: &Content,
    fit: Fit,
) -> Decoding<(f32, f32)> {
    let size = |(width, height): (u32, u32)| (width as f32, height as f32);
    let drawn = |size: Option<(f32, f32)>| size.map_or(Decoding::Failed, Decoding::Done);
    let sized = match (content, fit) {
        (Content::Raster(bytes), Fit::Reduced(halvings)) => {
            return renderer.upload_image(id, bytes, halvings).map(size);
        }
        (Content::Pixels(pixels), _) => {
            renderer.upload_rgba(id, &pixels.rgba, pixels.width, pixels.height);
            Some(size((pixels.width, pixels.height)))
        }
        (Content::Scene(scene), _) => {
            return renderer
                .upload_scene(id, &scene.scene, scene.width, scene.height)
                .map(size);
        }
        (Content::Vector(svg), Fit::Size(width, height)) => renderer
            .upload_svg_in_box(id, svg, width, height)
            .then(|| size((width, height))),
        (Content::Markdown(markdown), Fit::Width(width)) => renderer
            .upload_markdown(id, markdown, width as f32)
            .map(size),
        (Content::Text(text), Fit::Width(width)) => {
            renderer.upload_text(id, text, width as f32).map(size)
        }
        // A fit that does not suit the content draws nothing: images are
        // decoded at a reduction, vectors drawn at a size, text laid out to
        // a width.
        (Content::Raster(_), Fit::Natural | Fit::Size(..) | Fit::Width(_))
        | (Content::Vector(_), Fit::Natural | Fit::Reduced(_) | Fit::Width(_))
        | (
            Content::Markdown(_) | Content::Text(_),
            Fit::Natural | Fit::Reduced(_) | Fit::Size(..),
        ) => None,
    };
    drawn(sized)
}

/// The size `content` gives itself, where that is known without drawing
/// it: an SVG's declared size, an image's header, or pixels already drawn.
pub(in crate::window) fn own_size(
    renderer: &mut GpuRenderer,
    content: &Content,
) -> Option<(f32, f32)> {
    match content {
        Content::Vector(svg) => renderer.svg_size(svg),
        Content::Raster(bytes) => raster_size(bytes).map(|(w, h)| (w as f32, h as f32)),
        Content::Pixels(pixels) => Some((pixels.width as f32, pixels.height as f32)),
        Content::Scene(scene) => Some((scene.width as f32, scene.height as f32)),
        Content::Markdown(_) | Content::Text(_) => None,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::window::editor::EditorKind;

    /// A texture held for `tab`, as one drawn earlier would be.
    fn hold_texture(app: &mut App, tab: TabId) {
        let texture = EditorTexture {
            failed: false,
            id: 1,
            natural: None,
            theme: 0,
            uploaded: None,
        };
        app.textures.editors.insert((tab, 1), texture);
    }

    #[test]
    fn test_an_image_is_decoded_halved_to_its_shown_size_and_pixels_kept_whole() {
        let photo = Content::Raster(std::sync::Arc::from(&[][..]));
        let natural = (6000.0, 4000.0);
        assert_eq!(
            Fit::shown(&photo, natural, (1200.0, 800.0)),
            Fit::Reduced(2)
        );
        assert_eq!(
            Fit::shown(&photo, natural, (1300.0, 860.0)),
            Fit::Reduced(2),
            "a pane a little larger keeps the texture it has"
        );
        assert_eq!(Fit::shown(&photo, natural, natural), Fit::Reduced(0));
        let text = Content::Text("a".into());
        assert_eq!(Fit::shown(&text, natural, (300.4, 10.0)), Fit::Width(300));
    }

    #[test]
    fn test_a_picture_not_drawn_yet_keeps_its_texture_across_frames() {
        // An image still decoding draws nothing: let go each frame, it was
        // asked for again under a new id, and its decode never came back.
        let path = std::env::temp_dir().join(format!("winter-canvas-{}.png", std::process::id()));
        image::RgbaImage::new(4, 4).save(&path).expect("png");
        let mut app = App::new();
        let tab = app.show_editor(
            EditorKind::BuiltIn("image"),
            crate::built_ins::open_in("image", path.clone()),
        );
        let _ = std::fs::remove_file(&path);
        let rects = [(tab, Rect::new(0.0, 0.0, 800.0, 600.0))];
        app.editor_canvas_placements(&[tab], &rects, 16.0);
        let first = app
            .textures
            .editors
            .values()
            .map(|held| held.id)
            .collect::<Vec<_>>();
        app.editor_canvas_placements(&[tab], &rects, 16.0);
        let second = app
            .textures
            .editors
            .values()
            .map(|held| held.id)
            .collect::<Vec<_>>();
        assert_eq!(first.len(), 1, "asked for");
        assert_eq!(first, second, "the same texture, not a new one each frame");
    }

    #[test]
    fn test_a_buried_editor_lets_its_texture_go_and_one_behind_another_keeps_it() {
        let mut app = App::new();
        let image = |name: &str| crate::built_ins::open_in("image", PathBuf::from(name));
        let behind = app.show_editor(EditorKind::BuiltIn("image"), image("/nowhere/behind.png"));
        let buried = app.show_editor(EditorKind::BuiltIn("image"), image("/nowhere/buried.png"));
        app.show_editor(EditorKind::BuiltIn("image"), image("/nowhere/front.png"));
        hold_texture(&mut app, behind);
        hold_texture(&mut app, buried);
        let buffer = app.open_tabs.buffer_of(&buried).expect("a buffer");
        app.close_tab(buried);
        assert!(app.open_tabs.is_buried(buffer));

        app.forget_editor_textures(&[], &HashSet::new());
        assert!(
            app.textures.editors.contains_key(&(behind, 1)),
            "kept for a quick switch"
        );
        assert!(
            !app.textures.editors.contains_key(&(buried, 1)),
            "freed when buried"
        );
    }
}
