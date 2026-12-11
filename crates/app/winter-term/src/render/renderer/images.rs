//! Image and rich-content uploads: decoded rasters, SVG, markdown, and
//! text, cached as GPU textures.

use std::sync::Arc;

use super::svg::{MAX_SVG_DIM, rasterize_in_box};
use super::{GpuRenderer, SceneRenderer};
use crate::render::image::BYTES_PER_PIXEL;
use crate::render::raster::Decoding;
use misty::{FontFamily, Paragraph, ParagraphMeasurer, Rgba, Span, TextColor};
use vello::kurbo::{Affine, Rect as KurboRect};
use vello::peniko::{Color, Fill};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};
use winter_model::background::Background;

// ========================================================================
// Constants
// ========================================================================

/// The thread Vello's renderer is built on.
const SCENE_RENDERER_THREAD: &str = "winter scene renderer";

/// The side, in pixels, of the scene drawn to warm the renderer up.
const WARM_UP_SIZE: u32 = 8;

// ========================================================================
// Implementation
// ========================================================================

impl GpuRenderer {
    /// Cache `encoded` image bytes (PNG/JPEG/GIF/WebP) as a GPU texture under
    /// `id`, halved `halvings` times. Decoded on a thread of its own: until
    /// it is in, `id` keeps what it had and this says to wait. Done, it says
    /// the image's own size.
    pub fn upload_image(
        &mut self,
        id: u64,
        encoded: &Arc<[u8]>,
        halvings: u32,
    ) -> Decoding<(u32, u32)> {
        let max = self.device.limits().max_texture_dimension_2d;
        match self.decoder.decode(id, encoded, halvings, max) {
            Decoding::Done(decoded) => {
                let (width, height) = decoded.rgba.dimensions();
                self.image_pass
                    .upload(&self.gpu, id, &decoded.rgba, width, height);
                Decoding::Done(decoded.natural)
            }
            Decoding::Failed => Decoding::Failed,
            Decoding::Waiting => Decoding::Waiting,
        }
    }

    /// Take in the images decoded since the last look, and the scene
    /// renderer if it is built since, and say whether one is waiting to be
    /// drawn.
    pub fn collect_decoded(&mut self) -> bool {
        let decoded = self.decoder.collect();
        decoded | self.take_scene_renderer()
    }

    /// Take in the scene renderer once its thread has built it, and say
    /// whether it came: the scenes waiting on it can be drawn now.
    fn take_scene_renderer(&mut self) -> bool {
        let SceneRenderer::Starting(building) = &self.scene_renderer else {
            return false;
        };
        if !building.is_done() {
            return false;
        }
        self.scene_renderer = match building.poll().flatten() {
            Some(renderer) => SceneRenderer::Ready(Box::new(renderer)),
            None => SceneRenderer::Failed,
        };
        true
    }

    /// Rasterize an SVG to fill a fixed pixel box, preserving its aspect ratio
    /// and centering it in whatever room is left over.
    ///
    /// Drawn at the size it is shown rather than sampled down from another:
    /// what keeps an icon, a block, or a zoomed drawing sharp.
    pub fn upload_svg_in_box(&mut self, id: u64, svg: &[u8], box_w: u32, box_h: u32) -> bool {
        let options = resvg::usvg::Options {
            fontdb: self.svg_fontdb(),
            ..Default::default()
        };
        let Some(raster) = rasterize_in_box(svg, &options, box_w, box_h) else {
            return false;
        };
        self.image_pass
            .upload(&self.gpu, id, &raster.rgba, raster.width, raster.height);
        true
    }

    /// The size an SVG document gives itself, in pixels, or `None` for one
    /// that does not parse or has no area.
    pub fn svg_size(&mut self, svg: &[u8]) -> Option<(f32, f32)> {
        let options = resvg::usvg::Options {
            fontdb: self.svg_fontdb(),
            ..Default::default()
        };
        let size = resvg::usvg::Tree::from_data(svg, &options).ok()?.size();
        (size.width() > 0.0 && size.height() > 0.0).then(|| (size.width(), size.height()))
    }

    /// The system-font database for SVG text, scanned once on first use and
    /// then reused.
    pub(super) fn svg_fontdb(&mut self) -> std::sync::Arc<resvg::usvg::fontdb::Database> {
        if let Some(db) = &self.svg_fontdb {
            return db.clone();
        }
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        let db = std::sync::Arc::new(db);
        self.svg_fontdb = Some(db.clone());
        db
    }

    /// Lay out `markdown` in the grid's font, wrapped to `wrap_width`, draw
    /// it over the theme background, and cache it as a GPU texture under
    /// `id`. Returns the rendered pixel dimensions.
    pub fn upload_markdown(
        &mut self,
        id: u64,
        markdown: &str,
        wrap_width: f32,
    ) -> Option<(u32, u32)> {
        let theme = self.themes.winter();
        let text = text_color(theme.foreground);
        let code = text_color(theme.ansi[3]);
        let prose = match &self.fonts.font_family {
            Some(family) => FontFamily::Named(family.clone()),
            None => FontFamily::Monospace,
        };
        let paragraph = crate::render::markdown::parse(markdown).into_iter().fold(
            Paragraph::new(),
            |paragraph, md| {
                let color = match md.code {
                    true => code,
                    false => text,
                };
                let family = match md.mono {
                    true => FontFamily::Monospace,
                    false => prose.clone(),
                };
                let mut span = Span::new(md.text, color).family(family);
                if md.bold {
                    span = span.bold();
                }
                if md.italic {
                    span = span.italic();
                }
                paragraph.with(span)
            },
        );
        self.upload_paragraph(id, &paragraph, wrap_width)
    }

    /// Lay out preformatted monospace text (CSV tables, pretty-printed JSON, …)
    /// wrapped to `wrap_width` and draw it to a cached texture. Returns the
    /// rendered pixel dimensions.
    pub fn upload_text(&mut self, id: u64, text: &str, wrap_width: f32) -> Option<(u32, u32)> {
        let color = text_color(self.themes.winter().foreground);
        let paragraph = Paragraph::new().with(Span::new(text, color).family(FontFamily::Monospace));
        self.upload_paragraph(id, &paragraph, wrap_width)
    }

    /// Draw `paragraph` in the grid's font, wrapped to `wrap_width` over the
    /// opaque theme background, and cache it as a texture under `id`.
    fn upload_paragraph(
        &mut self,
        id: u64,
        paragraph: &Paragraph,
        wrap_width: f32,
    ) -> Option<(u32, u32)> {
        let width = (wrap_width.floor() as u32).clamp(1, MAX_SVG_DIM);
        let measurer = ParagraphMeasurer::for_font(&self.grid_font(), self.fonts.scale_factor);
        let background = self.themes.winter().background;
        let background = Rgba::new(background.r, background.g, background.b, u8::MAX);
        let image = measurer.render(paragraph, width as f32, self.misty_theme(), background);
        let height = image.height().min(MAX_SVG_DIM);
        let rows = (width * height) as usize * BYTES_PER_PIXEL;
        let pixels = image.pixels().get(..rows)?;
        self.image_pass.upload(&self.gpu, id, pixels, width, height);
        Some((width, height))
    }

    /// Upload pre-rasterized RGBA bytes as a GPU texture under `id`.
    pub fn upload_rgba(&mut self, id: u64, rgba: &[u8], width: u32, height: u32) {
        self.image_pass.upload(&self.gpu, id, rgba, width, height);
    }

    /// Render a Vello `scene` into a `width` x `height` texture cached under
    /// `id`, on this renderer's own device. Done with its size once drawn;
    /// waiting while the scene renderer is built (see [`SceneRenderer`]);
    /// failed when the size is past the GPU's limit or the scene renderer
    /// could not start.
    pub fn upload_scene(
        &mut self,
        id: u64,
        scene: &Scene,
        width: u32,
        height: u32,
    ) -> Decoding<(u32, u32)> {
        let max = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > max || height > max {
            return Decoding::Failed;
        }
        let renderer = match &mut self.scene_renderer {
            SceneRenderer::Ready(renderer) => renderer,
            SceneRenderer::Failed => return Decoding::Failed,
            SceneRenderer::Starting(_) => return Decoding::Waiting,
            SceneRenderer::Unstarted => {
                let (device, queue) = (self.device.clone(), self.queue.clone());
                self.scene_renderer =
                    SceneRenderer::Starting(Background::start(SCENE_RENDERER_THREAD, move |_| {
                        build_scene_renderer(&device, &queue)
                    }));
                return Decoding::Waiting;
            }
        };
        let Some(view) = self.image_pass.target(&self.gpu, id, width, height) else {
            return Decoding::Failed;
        };
        let params = RenderParams {
            antialiasing_method: AaConfig::Area,
            base_color: Color::TRANSPARENT,
            height,
            width,
        };
        match renderer.render_to_texture(&self.device, &self.queue, scene, &view, &params) {
            Ok(()) => Decoding::Done((width, height)),
            Err(error) => {
                eprintln!("winter: cannot draw a scene: {error}");
                Decoding::Failed
            }
        }
    }

    /// The texture cached for `id`, for a host drawing a placement of it
    /// itself.
    pub fn image_texture(&self, id: u64) -> Option<&misty::GpuTexture> {
        self.image_pass.texture(id)
    }

    /// Release the texture cached for `id`. A no-op for an unknown `id`,
    /// so callers can free on every removal path without first checking
    /// the block ever rasterized.
    pub fn free_image(&mut self, id: u64) {
        self.image_pass.remove(id);
        self.decoder.forget(id);
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Vello's renderer on `device`, its shaders compiled: `None`, said once,
/// when it cannot start, so a GPU that cannot run them is told once.
fn build_scene_renderer(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Renderer> {
    let options = RendererOptions {
        antialiasing_support: AaSupport::area_only(),
        ..Default::default()
    };
    let mut renderer = Renderer::new(device, options)
        .inspect_err(|error| eprintln!("winter: cannot start the scene renderer: {error}"))
        .ok()?;
    warm_up(&mut renderer, device, queue);
    Some(renderer)
}

/// Draw one small scene and wait for it: a GPU compiles a pipeline the
/// first time it runs, and the first scene the window drew held its thread
/// for that (80 ms on an integrated GPU, seconds on a software one).
fn warm_up(renderer: &mut Renderer, device: &wgpu::Device, queue: &wgpu::Queue) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        label: Some(SCENE_RENDERER_THREAD),
        mip_level_count: 1,
        sample_count: 1,
        size: wgpu::Extent3d {
            depth_or_array_layers: 1,
            height: WARM_UP_SIZE,
            width: WARM_UP_SIZE,
        },
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut scene = Scene::new();
    let side = f64::from(WARM_UP_SIZE);
    scene.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        Color::WHITE,
        None,
        &KurboRect::new(0.0, 0.0, side, side),
    );
    let params = RenderParams {
        antialiasing_method: AaConfig::Area,
        base_color: Color::TRANSPARENT,
        height: WARM_UP_SIZE,
        width: WARM_UP_SIZE,
    };
    // A warm-up that fails changes nothing: the first real scene compiles
    // what it needs, or says why it cannot be drawn.
    if renderer
        .render_to_texture(device, queue, &scene, &view, &params)
        .is_ok()
    {
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    }
}

/// Misty's exact text color for `color`.
fn text_color(color: winter_theme::Rgb) -> TextColor {
    TextColor::Rgba(Rgba::new(color.r, color.g, color.b, u8::MAX))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::render::FontConfig;

    /// How long the test waits for Vello's shaders to compile on a slow GPU.
    const PATIENCE: Duration = Duration::from_secs(120);

    #[test]
    fn test_the_first_scene_waits_for_its_renderer_built_off_the_window_s_thread() {
        let Some(gpu) = misty::testing::gpu() else {
            return;
        };
        let font = FontConfig {
            family: None,
            size: 13.0,
        };
        let mut renderer = GpuRenderer::new(gpu, 64, 64, 1.0, font);
        let scene = Scene::new();
        // Built on the window's thread, this call held it for seconds.
        assert_eq!(renderer.upload_scene(1, &scene, 8, 8), Decoding::Waiting);
        assert_eq!(
            renderer.upload_scene(1, &scene, 8, 8),
            Decoding::Waiting,
            "started once"
        );
        let deadline = Instant::now() + PATIENCE;
        while !renderer.collect_decoded() {
            assert!(Instant::now() < deadline, "the scene renderer never came");
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            renderer.upload_scene(1, &scene, 8, 8),
            Decoding::Done((8, 8))
        );
        assert!(!renderer.collect_decoded(), "taken in once");
    }
}
